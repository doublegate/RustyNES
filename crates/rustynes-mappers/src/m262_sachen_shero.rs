// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 262: Sachen's UNL-SHERO board, an MMC3 clone with CHR-ROM, 8 KiB of
//! CHR-RAM and four-screen VRAM (v3.8.0).
//!
//! Written from the vendored `NESdev` page `NES_2.0_Mapper_262` (local mirror of 2026-06-15);
//! no reference-emulator source was read. The MMC3 is the project's own
//! [`Mmc3`], used as a register file and IRQ counter.
//!
//! ```text
//!   $4100 write  D~[.M.. 8421]
//!     8421  CHR A18 for PPU $0000 (8), $0800 (4), $1800 (2) and $1000 (1), 2 KiB each
//!     M     0: CHR-ROM; 1: CHR-RAM
//!   $4100 read   D~[J... ....]   the title jumper
//! ```
//!
//! The register's mask is "unknown, but probably $C100"; that is the one used, in
//! `$4100-$5FFF`. Taken literally it would also decode in `$6000-$7FFF`, where the
//! page has nothing and an empty cartridge floats. The
//! nametables are always four separate pages ("4 KiB of additional VRAM for
//! four-screen mirroring"), so `$A000` and the header's bit change nothing.
//!
//! Choices the page does not make:
//!
//! - **The CHR-RAM is not banked.** It is 8 KiB, one pattern-table pair.
//! - **The jumper is open and reads 0**, the first of the two titles; the other
//!   seven bits are left to the open bus.
//! - **IRQ revision.** The page says "as normal MMC3", so the project's default.
//! - **Power-on and reset.** `$4100` powers on at 0 and a console reset keeps it.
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
/// `$4100`'s decoded bits.
const CHR_CTRL_MASK: u8 = 0x4F;
/// `$4100` bit 6: CHR-RAM instead of CHR-ROM.
const CHR_RAM_ON: u8 = 0x40;
/// The `$4100` bit that is CHR A18 for each 2 KiB of the pattern tables.
const A18_BIT: [u8; 4] = [3, 2, 0, 1];
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and registers, before the RAM and the MMC3.
const STATE_HEAD: usize = 2;

/// Mapper 262 (Sachen, UNL-SHERO).
pub struct SachenShero {
    /// The MMC3 clone: register file and IRQ counter.
    core: Mmc3,
    prg_rom: Box<[u8]>,
    chr_rom: Box<[u8]>,
    /// The pattern tables while `$4100` bit 6 is set.
    chr_ram: Box<[u8]>,
    /// `$4100`: the CHR A18 bits and the CHR-RAM select.
    chr_ctrl: u8,
}

impl SachenShero {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a non-zero multiple of 8 KiB
    /// or CHR-ROM is not a non-zero multiple of 1 KiB.
    pub fn new(prg_rom: Box<[u8]>, chr_rom: Box<[u8]>) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 262 PRG-ROM size {} is not a non-zero multiple of 8 KiB",
                prg_rom.len()
            )));
        }
        if chr_rom.is_empty() || !chr_rom.len().is_multiple_of(CHR_BANK_1K) {
            return Err(MapperError::Invalid(format!(
                "mapper 262 is a CHR-ROM board; CHR-ROM size {} is not a non-zero multiple of 1 KiB",
                chr_rom.len()
            )));
        }
        Ok(Self {
            core: Mmc3::register_core(Mirroring::FourScreen, Mmc3Revision::Sharp),
            prg_rom,
            chr_rom,
            chr_ram: vec![0u8; CHR_RAM_8K].into_boxed_slice(),
            chr_ctrl: 0,
        })
    }

    /// `$4100` under the page's probable mask `$C100`, below `$6000` only.
    const fn is_register(addr: u16) -> bool {
        addr >= 0x4100 && addr < 0x6000 && addr & 0x0100 != 0
    }

    /// The 8 KiB PRG bank for `addr` (`$8000-$FFFF`), before the mirror.
    fn prg_bank(&self, addr: u16) -> usize {
        usize::from(self.core.prg_bank_raw(addr))
    }

    const fn chr_ram_on(&self) -> bool {
        self.chr_ctrl & CHR_RAM_ON != 0
    }

    /// The 1 KiB CHR-ROM bank: the MMC3's, with A18 from `$4100`.
    fn chr_bank(&self, addr: u16) -> usize {
        let a18 = (self.chr_ctrl >> A18_BIT[usize::from((addr >> 11) & 3)]) & 1;
        (self.core.chr_bank_1k(addr) & 0xFF) | (usize::from(a18) << 8)
    }

    fn chr_offset(&self, addr: u16) -> usize {
        let bank = mirror_bank(self.chr_bank(addr), self.chr_rom.len() / CHR_BANK_1K);
        bank * CHR_BANK_1K + (usize::from(addr) & (CHR_BANK_1K - 1))
    }
}

impl Mapper for SachenShero {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr_rom, true)
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::CYCLE_IRQ
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        addr < 0x8000 && !Self::is_register(addr)
    }

    /// The jumper drives bit 7 alone.
    fn cpu_read_driven_mask(&self, addr: u16) -> u8 {
        if addr < 0x8000 { 0x80 } else { 0xFF }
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
            0x8000..=0xFFFF => self.core.cpu_write(addr, value),
            _ if Self::is_register(addr) => self.chr_ctrl = value & CHR_CTRL_MASK,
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
            return self.core.ppu_peek(addr);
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
            self.core.ppu_write(addr, value);
        } else if self.chr_ram_on() {
            self.chr_ram[usize::from(addr)] = value;
        }
    }

    fn serves_nametables(&self) -> bool {
        true
    }

    /// The four pages are on the cartridge (the MMC3 core holds them), so the PPU
    /// never uses its own.
    fn nametable_fetch(&mut self, addr: u16) -> Option<u8> {
        Some(self.core.ppu_peek(addr))
    }

    fn nametable_write(&mut self, addr: u16, value: u8) -> bool {
        self.core.ppu_write(addr, value);
        true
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
        info.mapper_id = 262;
        info.name = "Sachen UNL-SHERO (262)".to_string();
        info.extra
            .push(("chr_ctrl".to_string(), format!("{:#04x}", self.chr_ctrl)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = vec![SAVE_STATE_VERSION];
        out.extend_from_slice(&[self.chr_ctrl]);
        out.extend_from_slice(&self.chr_ram);
        out.extend_from_slice(&self.core.save_state());
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let fixed = STATE_HEAD + self.chr_ram.len();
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
        if data[1] & !CHR_CTRL_MASK != 0 {
            return Err(MapperError::Invalid(format!(
                "mapper 262 register state {:02x?} is not one the board holds",
                &data[1..STATE_HEAD]
            )));
        }
        // The MMC3 part is the remainder; it checks its own length and content
        // before it writes anything.
        self.core
            .load_state_pinned_revision(&data[fixed..], Mmc3Revision::Sharp)?;
        self.chr_ctrl = data[1];
        let rest = &data[STATE_HEAD..fixed];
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

    fn board() -> SachenShero {
        SachenShero::new(
            banked(512 * 1024, PRG_BANK_8K),
            banked(512 * 1024, CHR_BANK_1K),
        )
        .unwrap()
    }

    /// Each `$4100` bit is CHR A18 for its own 2 KiB.
    #[test]
    fn m262_chr_a18_per_window() {
        let mut m = board();
        for (bit, window) in [(8u8, 0x0000u16), (4, 0x0800), (1, 0x1000), (2, 0x1800)] {
            m.cpu_write(0x4100, bit);
            for at in [0x0000u16, 0x0800, 0x1000, 0x1800] {
                assert_eq!(
                    m.ppu_read(at + 1),
                    u8::from(at == window),
                    "{bit} at {at:#06x}"
                );
            }
        }
    }

    /// `$4100` under mask `$C100`, and the jumper on bit 7 alone.
    #[test]
    fn m262_register_decode_and_jumper() {
        let mut m = board();
        m.cpu_write(0x5FFF, 8);
        assert_eq!(m.ppu_read(0x0001), 1, "a mirror");
        // `$6100` is the first address past the limit whose bit 8 is set, so a
        // limit moved anywhere above `$6000` decodes it (the `$7FFF` entry
        // alone let a limit of `$7000` pass; `T-MAPPERS-B-FOLLOWUPS`).
        for a in [0x4200u16, 0x5000, 0x6000, 0x6100, 0x7100, 0x7FFF] {
            m.cpu_write(a, 0);
            assert_eq!(m.ppu_read(0x0001), 1, "{a:#06x} is not decoded");
            assert!(m.cpu_read_unmapped(a));
        }
        assert!(!m.cpu_read_unmapped(0x4100));
        assert_eq!(m.cpu_read(0x4100), 0);
        assert_eq!(m.cpu_read_driven_mask(0x4100), 0x80);
        assert_eq!(m.cpu_read_driven_mask(0x8000), 0xFF);
    }

    /// Bit 6 puts CHR-RAM under both pattern tables; ROM ignores writes.
    #[test]
    fn m262_chr_ram_and_four_screens() {
        let mut m = board();
        m.ppu_write(0x0000, 0x99);
        assert_eq!(m.ppu_read(0x0000), 0, "CHR-ROM");
        m.cpu_write(0x4100, 0x40);
        m.ppu_write(0x1FFF, 0x5A);
        assert_eq!(m.ppu_read(0x1FFF), 0x5A);
        assert_eq!(m.chr_phys(0), None);
        m.cpu_write(0xA000, 1);
        for (i, a) in [0x2000u16, 0x2400, 0x2800, 0x2C00].into_iter().enumerate() {
            m.ppu_write(a, i as u8 + 1);
        }
        for (i, a) in [0x2000u16, 0x2400, 0x2800, 0x2C00].into_iter().enumerate() {
            assert_eq!(m.ppu_read(a), i as u8 + 1, "four separate pages");
        }
        assert_eq!(m.current_mirroring(), Mirroring::FourScreen);
    }

    /// The MMC3's A12 counter, its acknowledge and `$A000` reach the board.
    #[test]
    fn m262_mmc3_irq_and_mirroring_are_wired() {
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
        assert_eq!(m.current_mirroring(), Mirroring::FourScreen);
    }

    #[test]
    fn m262_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0x4100, 0x48);
        m.ppu_write(0x0007, 0x33);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.ppu_read(0x0007), 0x33);
        m2.cpu_write(0x4100, 0x08);
        assert_eq!(m2.ppu_read(0x0001), 1);
        m2.cpu_write(0x4100, 0x48);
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
