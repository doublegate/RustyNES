// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 512: a Sachen board, an MMC3 clone with CHR-ROM, CHR-RAM, 4 KiB of VRAM
//! and 8 KiB of battery-backed work RAM (v3.8.0).
//!
//! Written from the vendored `NESdev` page `NES_2.0_Mapper_512` (local mirror of 2026-06-15);
//! no reference-emulator source was read. The MMC3 is the project's own
//! [`Mmc3`], used as a register file and IRQ counter.
//!
//! ```text
//!   $4100 write  CHR and VRAM mode
//!     0  CHR-ROM, CIRAM with the MMC3's mirroring
//!     1  CHR-ROM, the cartridge's VRAM (four pages)
//!     2  CHR-RAM, CIRAM with the MMC3's mirroring
//!     3  "seemingly identical to 2"
//! ```
//!
//! The register's mask is "unknown, but probably $C100"; that is the one used. The
//! cartridge's VRAM and its CHR-RAM are separate chips: the page gives the game
//! board "expected to retain its content while Chinese characters are written into
//! CHR-RAM" as the reason, and counts six nametable pages in use.
//!
//! **Work RAM is always on.** The game "fails to enable it by writing $80 to $A001.
//! Apparently, the MMC3 clone does not allow disabling WRAM", so `$A001` gates
//! neither reads nor writes.
//!
//! Choices the page does not make:
//!
//! - **The CHR-RAM is 8 KiB and not banked.** The page knows "at least 4 KiB".
//! - **`$4100` reads nothing**, and powers on at 0; a console reset keeps it.
//! - **IRQ revision.** "As normal MMC3", so the project's default.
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
const CHR_RAM_8K: usize = 8 * CHR_BANK_1K;
const VRAM_4K: usize = 0x1000;
const WRAM_8K: usize = 0x2000;
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and registers, before the RAM and the MMC3.
const STATE_HEAD: usize = 2;

/// Mapper 512 (a Sachen board with CHR-RAM and cartridge VRAM).
pub struct SachenVram512 {
    /// The MMC3 clone: register file and IRQ counter.
    core: Mmc3,
    prg_rom: Box<[u8]>,
    chr_rom: Box<[u8]>,
    /// Battery-backed work RAM at `$6000-$7FFF`, always enabled.
    wram: Box<[u8]>,
    /// The pattern tables in modes 2 and 3.
    chr_ram: Box<[u8]>,
    /// The cartridge's nametables, mode 1.
    vram: Box<[u8]>,
    /// `$4100`: the CHR and VRAM mode.
    mode: u8,
}

impl SachenVram512 {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a non-zero multiple of 8 KiB
    /// or CHR-ROM is not a non-zero multiple of 1 KiB.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mirroring: Mirroring,
    ) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 512 PRG-ROM size {} is not a non-zero multiple of 8 KiB",
                prg_rom.len()
            )));
        }
        if chr_rom.is_empty() || !chr_rom.len().is_multiple_of(CHR_BANK_1K) {
            return Err(MapperError::Invalid(format!(
                "mapper 512 is a CHR-ROM board; CHR-ROM size {} is not a non-zero multiple of 1 KiB",
                chr_rom.len()
            )));
        }
        Ok(Self {
            core: Mmc3::register_core(mirroring, Mmc3Revision::Sharp),
            prg_rom,
            chr_rom,
            wram: vec![0u8; WRAM_8K].into_boxed_slice(),
            chr_ram: vec![0u8; CHR_RAM_8K].into_boxed_slice(),
            vram: vec![0u8; VRAM_4K].into_boxed_slice(),
            mode: 0,
        })
    }

    /// The 8 KiB PRG bank for `addr` (`$8000-$FFFF`), before the mirror.
    fn prg_bank(&self, addr: u16) -> usize {
        usize::from(self.core.prg_bank_raw(addr))
    }

    const fn chr_ram_on(&self) -> bool {
        self.mode >= 2
    }

    const fn vram_on(&self) -> bool {
        self.mode == 1
    }

    /// The cartridge VRAM offset of a nametable address: four separate pages.
    const fn vram_offset(addr: u16) -> usize {
        addr as usize & (VRAM_4K - 1)
    }

    fn chr_offset(&self, addr: u16) -> usize {
        let bank = mirror_bank(
            self.core.chr_bank_1k(addr),
            self.chr_rom.len() / CHR_BANK_1K,
        );
        bank * CHR_BANK_1K + (usize::from(addr) & (CHR_BANK_1K - 1))
    }
}

impl Mapper for SachenVram512 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr_rom, true)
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
        addr < 0x6000
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x6000..=0x7FFF => self.wram[usize::from(addr) & (WRAM_8K - 1)],
            0x8000..=0xFFFF => {
                let bank = mirror_bank(self.prg_bank(addr), self.prg_rom.len() / PRG_BANK_8K);
                self.prg_rom[bank * PRG_BANK_8K + (usize::from(addr) & (PRG_BANK_8K - 1))]
            }
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            0x8000..=0xFFFF => self.core.cpu_write(addr, value),
            0x6000..=0x7FFF => self.wram[usize::from(addr) & (WRAM_8K - 1)] = value,
            0x4100..=0x5FFF if addr & 0x0100 != 0 => self.mode = value & 0x03,
            _ => {}
        }
    }

    fn chr_phys(&self, addr: u16) -> Option<u32> {
        if self.chr_ram_on() {
            return None;
        }
        u32::try_from(self.chr_offset(addr & 0x1FFF)).ok()
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        self.ppu_peek(addr)
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        if addr >= 0x2000 {
            return if self.vram_on() {
                self.vram[Self::vram_offset(addr)]
            } else {
                self.core.ppu_peek(addr)
            };
        }
        if self.chr_ram_on() {
            self.chr_ram[usize::from(addr)]
        } else {
            self.chr_rom[self.chr_offset(addr)]
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        if addr >= 0x2000 {
            if self.vram_on() {
                self.vram[Self::vram_offset(addr)] = value;
            } else {
                self.core.ppu_write(addr, value);
            }
        } else if self.chr_ram_on() {
            self.chr_ram[usize::from(addr)] = value;
        }
    }

    fn serves_nametables(&self) -> bool {
        true
    }

    /// Mode 1's nametables come from the cartridge, not from CIRAM.
    fn nametable_fetch(&mut self, addr: u16) -> Option<u8> {
        self.vram_on().then(|| self.vram[Self::vram_offset(addr)])
    }

    fn nametable_write(&mut self, addr: u16, value: u8) -> bool {
        if self.vram_on() {
            self.vram[Self::vram_offset(addr)] = value;
        }
        self.vram_on()
    }

    fn nametable_address(&self, addr: u16) -> u16 {
        self.core.nametable_address(addr)
    }

    fn current_mirroring(&self) -> Mirroring {
        if self.vram_on() {
            Mirroring::FourScreen
        } else {
            self.core.current_mirroring()
        }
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
        info.mapper_id = 512;
        info.name = "Sachen (512)".to_string();
        info.mirroring = crate::mapper::mirroring_name(self.current_mirroring());
        info.extra
            .push(("mode".to_string(), format!("{:#04x}", self.mode)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = vec![SAVE_STATE_VERSION];
        out.extend_from_slice(&[self.mode]);
        out.extend_from_slice(&self.wram);
        out.extend_from_slice(&self.chr_ram);
        out.extend_from_slice(&self.vram);
        out.extend_from_slice(&self.core.save_state());
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let fixed = STATE_HEAD + self.wram.len() + self.chr_ram.len() + self.vram.len();
        if data.len() < fixed {
            return Err(MapperError::WrongLength {
                expected: fixed,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        // Checked before the first assignment, so a refused state leaves the
        // board as it was.
        if data[1] & !0x03 != 0 {
            return Err(MapperError::Invalid(format!(
                "mapper 512 register state {:02x?} is not one the board holds",
                &data[1..STATE_HEAD]
            )));
        }
        // The MMC3 part is the remainder; it checks its own length and content
        // before it writes anything.
        self.core
            .load_state_pinned_revision(&data[fixed..], Mmc3Revision::Sharp)?;
        self.mode = data[1];
        let mut rest = &data[STATE_HEAD..fixed];
        let (head, tail) = rest.split_at(self.wram.len());
        self.wram.copy_from_slice(head);
        rest = tail;
        let (head, tail) = rest.split_at(self.chr_ram.len());
        self.chr_ram.copy_from_slice(head);
        rest = tail;
        self.vram.copy_from_slice(rest);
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

    fn board() -> SachenVram512 {
        SachenVram512::new(
            banked(256 * 1024, PRG_BANK_8K),
            banked(128 * 1024, CHR_BANK_1K),
            Mirroring::Vertical,
        )
        .unwrap()
    }

    /// Modes 2 and 3 put CHR-RAM under the pattern tables, 0 and 1 CHR-ROM.
    #[test]
    fn m512_chr_modes() {
        let mut m = board();
        m.cpu_write(0x8000, 2);
        m.cpu_write(0x8001, 9);
        for mode in 0..4u8 {
            m.cpu_write(0x4100, mode);
            m.ppu_write(0x1000, 0xA0 | mode);
            let want = if mode < 2 { 9 } else { 0xA0 | mode };
            assert_eq!(m.ppu_read(0x1000), want, "mode {mode}");
            assert_eq!(m.chr_phys(0x1000).is_some(), mode < 2);
        }
        m.cpu_write(0x5000, 0);
        assert_eq!(m.ppu_read(0x1000), 0xA3, "$5000 is outside mask $C100");
    }

    /// Mode 1 swaps in four more pages and leaves CIRAM as it was.
    #[test]
    fn m512_six_nametable_pages() {
        let mut m = board();
        assert_eq!(m.nametable_fetch(0x2000), None);
        assert!(!m.nametable_write(0x2000, 1));
        m.cpu_write(0x4100, 1);
        for (i, a) in [0x2000u16, 0x2400, 0x2800, 0x2C00].into_iter().enumerate() {
            assert!(m.nametable_write(a, i as u8 + 1));
        }
        for (i, a) in [0x2000u16, 0x2400, 0x2800, 0x2C00].into_iter().enumerate() {
            assert_eq!(m.nametable_fetch(a), Some(i as u8 + 1));
        }
        assert_eq!(m.current_mirroring(), Mirroring::FourScreen);
        // Not the CHR-RAM's chip: writing there keeps the pages.
        m.cpu_write(0x4100, 2);
        for a in 0..0x2000 {
            m.ppu_write(a, 0xEE);
        }
        assert_eq!(m.nametable_fetch(0x2000), None);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        m.cpu_write(0x4100, 1);
        assert_eq!(m.nametable_fetch(0x2C00), Some(4));
    }

    /// `$A001` cannot turn the work RAM off.
    #[test]
    fn m512_work_ram_is_always_on() {
        let mut m = board();
        m.cpu_write(0xA001, 0);
        m.cpu_write(0x6000, 0x42);
        assert_eq!(m.cpu_read(0x6000), 0x42);
        assert!(!m.cpu_read_unmapped(0x7FFF) && m.cpu_read_unmapped(0x4100));
        assert_eq!(m.sram()[0], 0x42);
    }

    /// The MMC3's A12 counter, its acknowledge and `$A000` reach the board.
    #[test]
    fn m512_mmc3_irq_and_mirroring_are_wired() {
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
    fn m512_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0x4100, 1);
        m.cpu_write(0x6001, 0x22);
        m.nametable_write(0x2C05, 0x44);
        m.cpu_write(0x4100, 2);
        m.ppu_write(0x0007, 0x33);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!((m2.cpu_read(0x6001), m2.ppu_read(0x0007)), (0x22, 0x33));
        m2.cpu_write(0x4100, 1);
        assert_eq!(m2.nametable_fetch(0x2C05), Some(0x44));
        m2.cpu_write(0x4100, 2);
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut m3 = board();
        let before = m3.save_state();
        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m3.load_state(&bad).is_err(), "another version");
        assert!(m3.load_state(&blob[..blob.len() - 1]).is_err(), "short");
        assert!(m3.load_state(&blob[..STATE_HEAD - 1]).is_err(), "no head");
        let mut bad = blob.clone();
        bad[1] = 4;
        assert!(
            m3.load_state(&bad).is_err(),
            "a value the register cannot hold"
        );
        assert_eq!(m3.save_state(), before, "a refused state changes nothing");
    }
}
