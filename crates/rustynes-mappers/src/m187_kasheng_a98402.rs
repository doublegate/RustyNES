// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 187: Kasheng's A98402 and similar boards, an MMC3 clone with an NROM
//! override and a protection read (v3.8.0).
//!
//! Written from the vendored `NESdev` page `INES_Mapper_187` (local mirror of 2026-06-15);
//! no reference-emulator source was read. The MMC3 is the project's own
//! [`Mmc3`], used as a register file and IRQ counter.
//!
//! ```text
//!   $5000 write (mask $F001)  D~[M.NB BBb.]
//!     M     0: PRG banks from the MMC3; 1: the 16 KiB bank `BBBb` at both halves
//!     N     replace bank bit 0 (`b`) with CPU A14 (NROM-256)
//!   $5000-$5FFF read          protection: bit 7 set
//! ```
//!
//! **CHR.** On the one game with 512 KiB, "CHR A18 ... is directly selected by PPU
//! A12, regardless of what the MMC3 is set to do", so the left pattern table uses the
//! first 256 KiB and the right one the second. A smaller image has no A18 and the
//! line falls away in the bank mirror.
//!
//! Choices the page does not make:
//!
//! - **The protection value.** "The actual values that are returned are unknown";
//!   the game "only expects bit 7 of the value being returned to be set". Bit 7
//!   reads 1 and the other seven bits are left to the open bus.
//! - **IRQ revision.** The page names none, so the project's default applies.
//! - **Power-on and reset.** `$5000` powers on at 0 and a console reset keeps it.
//! - **No work RAM**, since the page mentions none.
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
/// `$5000`'s decoded bits; bits 6 and 0 do nothing.
const NROM_MASK: u8 = 0xBE;
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and registers, before the RAM and the MMC3.
const STATE_HEAD: usize = 2;

/// Mapper 187 (Kasheng A98402).
pub struct KashengA98402 {
    /// The MMC3 clone: register file and IRQ counter.
    core: Mmc3,
    prg_rom: Box<[u8]>,
    /// CHR-ROM, or 8 KiB of CHR-RAM when the image has none.
    chr: Box<[u8]>,
    chr_is_ram: bool,
    /// `$5000`: the NROM override.
    nrom: u8,
}

impl KashengA98402 {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a non-zero multiple of 8 KiB
    /// or CHR is not a multiple of 1 KiB.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mirroring: Mirroring,
    ) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 187 PRG-ROM size {} is not a non-zero multiple of 8 KiB",
                prg_rom.len()
            )));
        }
        if !chr_rom.len().is_multiple_of(CHR_BANK_1K) {
            return Err(MapperError::Invalid(format!(
                "mapper 187 CHR-ROM size {} is not a multiple of 1 KiB",
                chr_rom.len()
            )));
        }
        let chr_is_ram = chr_rom.is_empty();
        let chr = if chr_is_ram {
            vec![0u8; 8 * CHR_BANK_1K].into_boxed_slice()
        } else {
            chr_rom
        };
        Ok(Self {
            core: Mmc3::register_core(mirroring, Mmc3Revision::Sharp),
            prg_rom,
            chr,
            chr_is_ram,
            nrom: 0,
        })
    }

    /// The 8 KiB PRG bank for `addr` (`$8000-$FFFF`), before the mirror.
    fn prg_bank(&self, addr: u16) -> usize {
        if self.nrom & 0x80 == 0 {
            return usize::from(self.core.prg_bank_raw(addr));
        }
        let mut bank16 = usize::from((self.nrom >> 1) & 0x0F);
        if self.nrom & 0x20 != 0 {
            bank16 = (bank16 & !1) | usize::from((addr >> 14) & 1);
        }
        (bank16 << 1) | usize::from((addr >> 13) & 1)
    }

    /// The 1 KiB CHR bank, with PPU A12 as CHR A18.
    fn chr_bank(&self, addr: u16) -> usize {
        (self.core.chr_bank_1k(addr) & 0xFF) | (usize::from((addr >> 12) & 1) << 8)
    }

    fn chr_offset(&self, addr: u16) -> usize {
        let bank = mirror_bank(self.chr_bank(addr), self.chr.len() / CHR_BANK_1K);
        bank * CHR_BANK_1K + (usize::from(addr) & (CHR_BANK_1K - 1))
    }
}

impl Mapper for KashengA98402 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr, !self.chr_is_ram)
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::CYCLE_IRQ
    }

    /// Only the protection window answers below `$8000`.
    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        addr < 0x8000 && !(0x5000..=0x5FFF).contains(&addr)
    }

    /// The protection read drives bit 7 alone.
    fn cpu_read_driven_mask(&self, addr: u16) -> u8 {
        if addr < 0x6000 { 0x80 } else { 0xFF }
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x5000..=0x5FFF => 0x80,
            0x8000..=0xFFFF => {
                let bank = mirror_bank(self.prg_bank(addr), self.prg_rom.len() / PRG_BANK_8K);
                self.prg_rom[bank * PRG_BANK_8K + (usize::from(addr) & (PRG_BANK_8K - 1))]
            }
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            0x5000..=0x5FFF if addr & 1 == 0 => self.nrom = value & NROM_MASK,
            0x8000..=0xFFFF => self.core.cpu_write(addr, value),
            _ => {}
        }
    }

    fn chr_phys(&self, addr: u16) -> Option<u32> {
        if self.chr_is_ram {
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
            return self.core.ppu_peek(addr);
        }
        self.chr[self.chr_offset(addr)]
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        if addr >= 0x2000 {
            self.core.ppu_write(addr, value);
        } else if self.chr_is_ram {
            let off = self.chr_offset(addr);
            self.chr[off] = value;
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
        info.mapper_id = 187;
        info.name = "Kasheng A98402 (187)".to_string();
        info.extra
            .push(("nrom".to_string(), format!("{:#04x}", self.nrom)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = vec![SAVE_STATE_VERSION];
        out.extend_from_slice(&[self.nrom]);
        if self.chr_is_ram {
            out.extend_from_slice(&self.chr);
        }
        out.extend_from_slice(&self.core.save_state());
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let chr = if self.chr_is_ram { self.chr.len() } else { 0 };
        let fixed = STATE_HEAD + chr;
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
        if data[1] & !NROM_MASK != 0 {
            return Err(MapperError::Invalid(format!(
                "mapper 187 register state {:02x?} is not one the board holds",
                &data[1..STATE_HEAD]
            )));
        }
        // The MMC3 part is the remainder; it checks its own length and content
        // before it writes anything.
        self.core
            .load_state_pinned_revision(&data[fixed..], Mmc3Revision::Sharp)?;
        self.nrom = data[1];
        if self.chr_is_ram {
            self.chr.copy_from_slice(&data[STATE_HEAD..fixed]);
        }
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

    fn board() -> KashengA98402 {
        KashengA98402::new(
            banked(256 * 1024, PRG_BANK_8K),
            banked(512 * 1024, CHR_BANK_1K),
            Mirroring::Vertical,
        )
        .unwrap()
    }

    /// `$5000`: bank bits 4-1, the A14 substitution, and the MMC3 when M is clear.
    #[test]
    fn m187_nrom_override() {
        let mut m = board();
        for bank16 in 0..16u8 {
            m.cpu_write(0x5000, 0x80 | (bank16 << 1));
            for (a, b) in [(0x8000u16, 0), (0xA000, 1), (0xC000, 0), (0xE000, 1)] {
                assert_eq!(m.cpu_read(a), bank16 * 2 + b);
            }
        }
        m.cpu_write(0x5FFE, 0xA6);
        assert_eq!(m.cpu_read(0x8000), 4, "N replaces b with A14");
        assert_eq!(m.cpu_read(0xC000), 6);
        m.cpu_write(0x5001, 0x00);
        assert_eq!(m.cpu_read(0x8000), 4, "A0 = 1 is not the register");
        m.cpu_write(0x5000, 0x1E);
        m.cpu_write(0x8000, 6);
        m.cpu_write(0x8001, 5);
        assert_eq!(m.cpu_read(0x8000), 5);
        assert_eq!(m.cpu_read(0xE000), 31);
    }

    /// CHR A18 is PPU A12, whatever the MMC3's CHR layout.
    #[test]
    fn m187_chr_a18_is_ppu_a12() {
        let mut m = board();
        for layout in [0u8, 0x80] {
            for r in 0..6 {
                m.cpu_write(0x8000, layout | r);
                m.cpu_write(0x8001, 0x20);
            }
            assert_eq!((m.ppu_read(0x0000), m.ppu_read(0x0001)), (0x20, 0));
            assert_eq!((m.ppu_read(0x1000), m.ppu_read(0x1001)), (0x20, 1));
        }
    }

    /// The protection read drives bit 7 and nothing else.
    #[test]
    fn m187_protection_read() {
        let mut m = board();
        for a in [0x5000u16, 0x5001, 0x5FFF] {
            assert!(!m.cpu_read_unmapped(a));
            assert_eq!(m.cpu_read(a) & m.cpu_read_driven_mask(a), 0x80);
            assert_eq!(m.cpu_read_driven_mask(a), 0x80);
        }
        assert!(m.cpu_read_unmapped(0x4FFF) && m.cpu_read_unmapped(0x6000));
    }

    /// The MMC3's A12 counter, its acknowledge and `$A000` reach the board.
    #[test]
    fn m187_mmc3_irq_and_mirroring_are_wired() {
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
    fn m187_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0x5000, 0x8A);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0x8000), 10);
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
        bad[1] = 0x41;
        assert!(
            m3.load_state(&bad).is_err(),
            "a value the register cannot hold"
        );
        assert_eq!(m3.save_state(), before, "a refused state changes nothing");
    }
}
