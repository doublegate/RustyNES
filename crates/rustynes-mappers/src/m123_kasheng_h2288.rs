// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 123: Kasheng's H2288 board, an MMC3 clone with scrambled register
//! indices and an NROM override (v3.8.0).
//!
//! Written from the vendored `NESdev` page `INES_Mapper_123` (local mirror of 2026-06-15);
//! no reference-emulator source was read. The MMC3 is the project's own
//! [`Mmc3`], used as a register file and IRQ counter.
//!
//! ```text
//!   $5800 write (mask $F800)  D~[.M31 .2S0]
//!     M     0: PRG banks from the MMC3; 1: the 16 KiB bank `3210` at both halves
//!     S     replace bank bit 0 with CPU A14 (NROM-256)
//!
//!   $8000 index written   0 1 2 3 4 5 6 7
//!   MMC3 register meant   0 3 1 5 6 7 2 4
//! ```
//!
//! "Notice the bit order" of `$5800`: bank bit 1 is D4, bit 2 is D2, bit 3 is D5.
//! "Bits 6 and 7 of the value written to $8000 are unchanged", and so are the
//! register addresses.
//!
//! Choices the page does not make:
//!
//! - **IRQ revision.** The page names an MMC3 clone without one, so the project's
//!   default applies.
//! - **Power-on and reset.** `$5800` powers on at 0 and a console reset keeps it.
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
/// `$5800`'s decoded bits; bits 7 and 3 do nothing.
const NROM_MASK: u8 = 0x77;
/// The MMC3 register each written `$8000` index means.
const INDEX: [u8; 8] = [0, 3, 1, 5, 6, 7, 2, 4];
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and registers, before the RAM and the MMC3.
const STATE_HEAD: usize = 2;

/// Mapper 123 (Kasheng H2288).
pub struct KashengH2288 {
    /// The MMC3 clone: register file and IRQ counter.
    core: Mmc3,
    prg_rom: Box<[u8]>,
    /// CHR-ROM, or 8 KiB of CHR-RAM when the image has none.
    chr: Box<[u8]>,
    chr_is_ram: bool,
    /// `$5800`: the NROM override.
    nrom: u8,
}

impl KashengH2288 {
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
                "mapper 123 PRG-ROM size {} is not a non-zero multiple of 8 KiB",
                prg_rom.len()
            )));
        }
        if !chr_rom.len().is_multiple_of(CHR_BANK_1K) {
            return Err(MapperError::Invalid(format!(
                "mapper 123 CHR-ROM size {} is not a multiple of 1 KiB",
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
        let r = usize::from(self.nrom);
        if r & 0x40 == 0 {
            return usize::from(self.core.prg_bank_raw(addr));
        }
        let mut bank16 = (r & 0x05) | ((r >> 3) & 0x02) | ((r >> 2) & 0x08);
        if r & 0x02 != 0 {
            bank16 = (bank16 & !1) | usize::from((addr >> 14) & 1);
        }
        (bank16 << 1) | usize::from((addr >> 13) & 1)
    }

    fn chr_offset(&self, addr: u16) -> usize {
        let bank = mirror_bank(self.core.chr_bank_1k(addr), self.chr.len() / CHR_BANK_1K);
        bank * CHR_BANK_1K + (usize::from(addr) & (CHR_BANK_1K - 1))
    }
}

impl Mapper for KashengH2288 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr, !self.chr_is_ram)
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::CYCLE_IRQ
    }

    /// Nothing on the board answers a read below `$8000`.
    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        addr < 0x8000
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        if addr < 0x8000 {
            return 0;
        }
        let bank = mirror_bank(self.prg_bank(addr), self.prg_rom.len() / PRG_BANK_8K);
        self.prg_rom[bank * PRG_BANK_8K + (usize::from(addr) & (PRG_BANK_8K - 1))]
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            0x5800..=0x5FFF => self.nrom = value & NROM_MASK,
            0x8000..=0xFFFF => {
                let value = if addr & 0xE001 == 0x8000 {
                    (value & 0xF8) | INDEX[usize::from(value & 7)]
                } else {
                    value
                };
                self.core.cpu_write(addr, value);
            }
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
        info.mapper_id = 123;
        info.name = "Kasheng H2288 (123)".to_string();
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
                "mapper 123 register state {:02x?} is not one the board holds",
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

    fn board() -> KashengH2288 {
        KashengH2288::new(
            banked(512 * 1024, PRG_BANK_8K),
            banked(256 * 1024, CHR_BANK_1K),
            Mirroring::Vertical,
        )
        .unwrap()
    }

    /// Every index of the page's table reaches the MMC3 register it names.
    #[test]
    fn m123_indices_are_scrambled() {
        let mut m = board();
        // Written index, then where the register it means shows.
        for (index, chr) in [
            (0u8, Some(0x0000u16)),
            (2, Some(0x0800)),
            (6, Some(0x1000)),
            (1, Some(0x1400)),
            (7, Some(0x1800)),
            (3, Some(0x1C00)),
            (4, None),
            (5, None),
        ] {
            let bank = 0x10 + index * 2;
            m.cpu_write(0x8000, index);
            m.cpu_write(0x8001, bank);
            match (chr, index) {
                (Some(at), _) => assert_eq!(m.ppu_read(at), bank, "index {index}"),
                (None, 4) => assert_eq!(m.cpu_read(0x8000), bank, "R6"),
                _ => assert_eq!(m.cpu_read(0xA000), bank, "R7"),
            }
        }
    }

    /// `$8000` bits 6 and 7 pass through: the PRG and CHR swaps still work.
    #[test]
    fn m123_layout_bits_are_not_scrambled() {
        let mut m = board();
        m.cpu_write(0x8000, 4 | 0x40);
        m.cpu_write(0x8001, 9);
        assert_eq!(m.cpu_read(0xC000), 9);
        m.cpu_write(0x8000, 0x80);
        m.cpu_write(0x8001, 12);
        assert_eq!(m.ppu_read(0x1000), 12);
    }

    /// `$5800`: each bank bit in the page's order, NROM-128 and NROM-256.
    #[test]
    fn m123_nrom_override() {
        let mut m = board();
        for (value, bank16) in [(0x40u8, 0u8), (0x41, 1), (0x50, 2), (0x44, 4), (0x60, 8)] {
            m.cpu_write(0x5800, value);
            for (a, b) in [(0x8000u16, 0), (0xA000, 1), (0xC000, 0), (0xE000, 1)] {
                assert_eq!(m.cpu_read(a), bank16 * 2 + b, "{value:#04x} at {a:#06x}");
            }
        }
        m.cpu_write(0x5FFF, 0x43);
        assert_eq!(m.cpu_read(0x8000), 0, "S replaces bit 0 with A14");
        assert_eq!(m.cpu_read(0xC000), 2);
        m.cpu_write(0x5800, 0x37);
        assert_eq!(m.cpu_read(0xE000), 63, "M clear: the MMC3's banks");
        m.cpu_write(0x5000, 0x40);
        assert_eq!(m.cpu_read(0xE000), 63, "outside mask $F800");
    }

    /// The MMC3's A12 counter, its acknowledge and `$A000` reach the board.
    #[test]
    fn m123_mmc3_irq_and_mirroring_are_wired() {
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
    fn m123_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0x5800, 0x45);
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
        bad[1] = 0x80;
        assert!(
            m3.load_state(&bad).is_err(),
            "a value the register cannot hold"
        );
        assert_eq!(m3.save_state(), before, "a refused state changes nothing");
    }
}
