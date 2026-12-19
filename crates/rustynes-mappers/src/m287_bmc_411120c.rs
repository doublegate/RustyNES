// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 287: the 4-in-1 multicart boards BMC-411120-C and BMC-K-3088, an MMC3
//! behind an outer bank register (v3.8.0).
//!
//! Written from the vendored `NESdev` page `NES_2.0_Mapper_287` (local mirror of 2026-06-15);
//! no reference-emulator source was read. The MMC3 is the project's own
//! [`Mmc3`], used as a register file and IRQ counter.
//!
//! ```text
//!   $6000-$7FFF write (mask $E000)  A~[011. .... ..II MmOO]
//!     OO  128 KiB outer PRG-ROM and CHR-ROM bank
//!     M   0: the MMC3's 8 KiB banks; 1: the 32 KiB bank II at $8000-$FFFF
//!     m   as M while the DIP switch is 1, else nothing
//! ```
//!
//! "Because the outer bank register is connected to where WRAM would normally be,
//! WRAM needs to be enabled via bit 7 of MMC3 register $A001 before accessing" it.
//!
//! **The value is on the address bus.** The page draws the register as `D~`, but
//! the local dump's menu starts its games with `$00` stored at `$6802` and at
//! `$680B`, and tests the DIP switch by storing `$04` at `$6804` and then `$A9` at
//! `$6800`. Read from the data bus, every one of those returns to the menu or lands
//! in an empty bank; read from A5-A0, each game starts.
//!
//! **The page contradicts itself on M.** Its table says that 1 is the 32 KiB mode,
//! while the line for `II` says the bits count "if Bit 3==0". The table is followed:
//! a 32 KiB bank number with no effect in the 32 KiB mode would have no use.
//!
//! Choices the page does not make:
//!
//! - **The write protect.** It asks for `$A001` bit 7 alone, so bit 6 is not
//!   checked.
//! - **The DIP switch** reads 0. [`Bmc411120C::set_dip`] changes it.
//! - **Power-on and reset.** The register powers on at 0 and a console reset
//!   clears it, as a multicart must to return to its menu.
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
/// The outer register's bits, A5-A0 of the write address.
const OUTER_MASK: u8 = 0x3F;
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and registers, before the RAM and the MMC3.
const STATE_HEAD: usize = 2;

/// Mapper 287 (BMC-411120-C, BMC-K-3088).
pub struct Bmc411120C {
    /// The MMC3 clone: register file and IRQ counter.
    core: Mmc3,
    prg_rom: Box<[u8]>,
    /// CHR-ROM, or 8 KiB of CHR-RAM when the image has none.
    chr: Box<[u8]>,
    chr_is_ram: bool,
    /// The DIP switch or jumper: bit 2 works as bit 3 while it is 1.
    dip: bool,
    /// The outer bank register at `$6000-$7FFF`.
    outer: u8,
}

impl Bmc411120C {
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
                "mapper 287 PRG-ROM size {} is not a non-zero multiple of 8 KiB",
                prg_rom.len()
            )));
        }
        if !chr_rom.len().is_multiple_of(CHR_BANK_1K) {
            return Err(MapperError::Invalid(format!(
                "mapper 287 CHR-ROM size {} is not a multiple of 1 KiB",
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
            dip: false,
            outer: 0,
        })
    }

    /// Set the DIP switch (0 or 1) that makes register bit 2 a mode bit.
    pub const fn set_dip(&mut self, on: bool) {
        self.dip = on;
    }

    /// The 8 KiB PRG bank for `addr` (`$8000-$FFFF`), before the mirror.
    fn prg_bank(&self, addr: u16) -> usize {
        let inner = if self.outer & 0x08 != 0 || (self.dip && self.outer & 0x04 != 0) {
            usize::from(((self.outer >> 2) & 0x0C) | ((addr >> 13) & 3) as u8)
        } else {
            usize::from(self.core.prg_bank_raw(addr) & 0x0F)
        };
        inner | (usize::from(self.outer & 3) << 4)
    }

    /// The 1 KiB CHR bank: 128 KiB of the MMC3's, then the outer bank.
    fn chr_bank(&self, addr: u16) -> usize {
        (self.core.chr_bank_1k(addr) & 0x7F) | (usize::from(self.outer & 3) << 7)
    }

    fn chr_offset(&self, addr: u16) -> usize {
        let bank = mirror_bank(self.chr_bank(addr), self.chr.len() / CHR_BANK_1K);
        bank * CHR_BANK_1K + (usize::from(addr) & (CHR_BANK_1K - 1))
    }
}

impl Mapper for Bmc411120C {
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
            0x6000..=0x7FFF if self.core.prg_ram_enabled() => self.outer = addr as u8 & OUTER_MASK,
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

    fn reset(&mut self) {
        self.outer = 0;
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
        info.mapper_id = 287;
        info.name = "BMC-411120-C (287)".to_string();
        info.extra
            .push(("outer".to_string(), format!("{:#04x}", self.outer)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = vec![SAVE_STATE_VERSION];
        out.extend_from_slice(&[self.outer]);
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
        if data[1] & !OUTER_MASK != 0 {
            return Err(MapperError::Invalid(format!(
                "mapper 287 register state {:02x?} is not one the board holds",
                &data[1..STATE_HEAD]
            )));
        }
        // The MMC3 part is the remainder; it checks its own length and content
        // before it writes anything.
        self.core
            .load_state_pinned_revision(&data[fixed..], Mmc3Revision::Sharp)?;
        self.outer = data[1];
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

    fn board() -> Bmc411120C {
        Bmc411120C::new(
            banked(512 * 1024, PRG_BANK_8K),
            banked(512 * 1024, CHR_BANK_1K),
            Mirroring::Vertical,
        )
        .unwrap()
    }

    /// The outer bank moves the MMC3's 128 KiB of PRG and of CHR.
    #[test]
    fn m287_outer_bank() {
        let mut m = board();
        m.cpu_write(0x8000, 6);
        m.cpu_write(0x8001, 0x13);
        m.cpu_write(0x8000, 2);
        m.cpu_write(0x8001, 0x85);
        for outer in 0..4u8 {
            m.cpu_write(0x7FC0 | u16::from(outer), 0xFF);
            assert_eq!(m.cpu_read(0x8000), outer * 16 + 3);
            assert_eq!(m.cpu_read(0xE000), outer * 16 + 15);
            let bank = usize::from(m.ppu_read(0x1000)) | usize::from(m.ppu_read(0x1001)) << 8;
            assert_eq!(bank, usize::from(outer) * 128 + 5);
        }
        m.reset();
        assert_eq!(m.cpu_read(0xE000), 15, "a reset returns to the menu");
    }

    /// Bit 3 gives a 32 KiB bank; bit 2 does so only with the DIP switch on.
    #[test]
    fn m287_32k_mode_and_dip() {
        let mut m = board();
        for (i, a) in [0x8000u16, 0xA000, 0xC000, 0xE000].into_iter().enumerate() {
            m.cpu_write(0x602A, 0);
            assert_eq!(usize::from(m.cpu_read(a)), 32 + 8 + i);
            m.cpu_write(0x6026, 0);
            m.set_dip(true);
            assert_eq!(usize::from(m.cpu_read(a)), 32 + 8 + i);
            m.set_dip(false);
        }
        assert_eq!(m.cpu_read(0xC000), 32 + 14, "bit 2 alone: the MMC3's banks");
    }

    /// The register sits on the MMC3's WRAM interface.
    #[test]
    fn m287_register_needs_the_wram_enable() {
        let mut m = board();
        m.cpu_write(0xA001, 0);
        m.cpu_write(0x6001, 0);
        assert_eq!(m.cpu_read(0xE000), 15);
        m.cpu_write(0xA001, 0x80);
        m.cpu_write(0x6001, 0);
        assert_eq!(m.cpu_read(0xE000), 31);
    }

    /// The MMC3's A12 counter, its acknowledge and `$A000` reach the board.
    #[test]
    fn m287_mmc3_irq_and_mirroring_are_wired() {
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
    fn m287_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0x602A, 0);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0x8000), 40);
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
        bad[1] = 0x40;
        assert!(
            m3.load_state(&bad).is_err(),
            "a value the register cannot hold"
        );
        assert_eq!(m3.save_state(), before, "a refused state changes nothing");
    }
}
