// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 263: Rex Soft's UNL-KOF97 board, an MMC3 clone with scrambled address
//! and data lines (v3.8.0).
//!
//! Written from the vendored `NESdev` page `NES_2.0_Mapper_263` (local mirror of 2026-06-15);
//! no reference-emulator source was read. The MMC3 is the project's own
//! [`Mmc3`], used as a register file and IRQ counter.
//!
//! "A12 is used for the MMC3's A0" (mask `$F000`), so `$9000`, `$B000`, `$D000` and
//! `$F000` are `$8001`, `$A001`, `$C001` and `$E001`. Every value written is permuted
//! on its way to the chip:
//!
//! ```text
//!   Written bit 76543210
//!   Actual bit  76243051
//! ```
//!
//! that is, the chip's bit 5 is the written bit 2, its bit 2 the written bit 0, its
//! bit 1 the written bit 5 and its bit 0 the written bit 1.
//!
//! Choices the page does not make:
//!
//! - **IRQ revision.** The page names an MMC3 clone without one, so the project's
//!   default applies.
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
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and registers, before the RAM and the MMC3.
const STATE_HEAD: usize = 1;

/// The value the MMC3 receives for `value` on the CPU data bus.
const fn unscramble(value: u8) -> u8 {
    (value & 0xD8)
        | ((value & 0x04) << 3)
        | ((value & 0x01) << 2)
        | ((value & 0x20) >> 4)
        | ((value & 0x02) >> 1)
}

/// Mapper 263 (Rex Soft, UNL-KOF97).
pub struct RexKof97 {
    /// The MMC3 clone: register file and IRQ counter.
    core: Mmc3,
    prg_rom: Box<[u8]>,
    /// CHR-ROM, or 8 KiB of CHR-RAM when the image has none.
    chr: Box<[u8]>,
    chr_is_ram: bool,
}

impl RexKof97 {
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
                "mapper 263 PRG-ROM size {} is not a non-zero multiple of 8 KiB",
                prg_rom.len()
            )));
        }
        if !chr_rom.len().is_multiple_of(CHR_BANK_1K) {
            return Err(MapperError::Invalid(format!(
                "mapper 263 CHR-ROM size {} is not a multiple of 1 KiB",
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
        })
    }

    /// The 8 KiB PRG bank for `addr` (`$8000-$FFFF`), before the mirror.
    fn prg_bank(&self, addr: u16) -> usize {
        usize::from(self.core.prg_bank_raw(addr))
    }

    fn chr_offset(&self, addr: u16) -> usize {
        let bank = mirror_bank(self.core.chr_bank_1k(addr), self.chr.len() / CHR_BANK_1K);
        bank * CHR_BANK_1K + (usize::from(addr) & (CHR_BANK_1K - 1))
    }
}

impl Mapper for RexKof97 {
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
        if addr >= 0x8000 {
            let real = (addr & 0xE000) | ((addr >> 12) & 1);
            self.core.cpu_write(real, unscramble(value));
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
        info.mapper_id = 263;
        info.name = "Rex Soft UNL-KOF97 (263)".to_string();
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = vec![SAVE_STATE_VERSION];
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
        // The MMC3 part is the remainder; it checks its own length and content
        // before it writes anything.
        self.core
            .load_state_pinned_revision(&data[fixed..], Mmc3Revision::Sharp)?;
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

    fn board() -> RexKof97 {
        RexKof97::new(
            banked(256 * 1024, PRG_BANK_8K),
            banked(256 * 1024, CHR_BANK_1K),
            Mirroring::Vertical,
        )
        .unwrap()
    }

    /// What to write so that the MMC3 receives `want`.
    fn scrambled(want: u8) -> u8 {
        (0..=255u8).find(|&v| unscramble(v) == want).unwrap()
    }

    /// The page's row of actual bits, one written bit at a time.
    #[test]
    fn m263_data_lines() {
        for (written, actual) in [
            (7u8, 7u8),
            (6, 6),
            (5, 1),
            (4, 4),
            (3, 3),
            (2, 5),
            (1, 0),
            (0, 2),
        ] {
            assert_eq!(
                unscramble(1 << written),
                1 << actual,
                "written bit {written}"
            );
        }
    }

    /// CPU A12 is the MMC3's A0, and CPU A0 is not connected.
    #[test]
    fn m263_address_lines() {
        let mut m = board();
        m.cpu_write(0x8001, scrambled(6));
        m.cpu_write(0x9000, scrambled(0x13));
        assert_eq!(m.cpu_read(0x8000), 0x13);
        m.cpu_write(0x8FFF, scrambled(0x40 | 7));
        m.cpu_write(0x9FFE, scrambled(0x0A));
        assert_eq!(m.cpu_read(0xA000), 0x0A);
        assert_eq!(m.cpu_read(0xC000), 0x13, "PRG swap through bit 6");
        m.cpu_write(0x8000, scrambled(0x82));
        m.cpu_write(0x9000, scrambled(0x77));
        assert_eq!(m.ppu_read(0x0000), 0x77, "CHR swap through bit 7");
    }

    /// The MMC3's A12 counter, its acknowledge and `$A000` reach the board.
    #[test]
    fn m263_mmc3_irq_and_mirroring_are_wired() {
        let mut m = board();
        m.cpu_write(0xC000, scrambled(2));
        m.cpu_write(0xD000, 0);
        m.cpu_write(0xF000, 0);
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
        m.cpu_write(0xA000, scrambled(1));
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        m.cpu_write(0xA000, scrambled(0));
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
    }

    #[test]
    fn m263_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0x8000, scrambled(6));
        m.cpu_write(0x9000, scrambled(3));
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0x8000), 3);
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
