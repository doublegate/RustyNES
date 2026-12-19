// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 331: the multicart board BMC-12-IN-1 (v3.8.0).
//!
//! Written from the vendored `NESdev` page `NES_2.0_Mapper_331` (local mirror of 2026-06-15);
//! no reference-emulator source was read.
//!
//! ```text
//!   $A000-$BFFF  D~[CCCC CPPP]  register A
//!     CCCCC  4 KiB CHR-ROM bank at PPU $0000-$0FFF
//!     PPP    16 KiB PRG bank while the PPU fetches from $0000-$0FFF
//!   $C000-$DFFF  D~[CCCC CPPP]  register B, the same for PPU $1000-$1FFF
//!   $E000-$FFFF  D~[.... PMOO]
//!     OO  128 KiB outer PRG-ROM and CHR-ROM bank
//!     M   0: vertical mirroring, 1: horizontal
//!     P   0: PRG A14-A16 are 1 while CPU A14 is 1 (UNROM-like);
//!         1: PRG A14 is CPU A14 (NROM-256)
//! ```
//!
//! **The PRG bank follows PPU A12**, as the page warns ("to prevent the PRG-ROM bank
//! at $8000-$BFFF from changing back and forth as the PPU is rendering"), so the board
//! keeps the last A12 level the PPU reported. A program that gives both registers the
//! same `PPP` never sees it.
//!
//! Choices the page does not make:
//!
//! - **The masks** are "probably $E000"; that is the one used.
//! - **Power-on and reset.** Every register powers on at 0, and a console reset
//!   clears them so that the cartridge returns to its menu.
//!
//! `BestEffort` (ADR 0011): written from the page, booted on local dumps only
//! (`docs/mappers.md`), with no accuracy gate behind it.

#![allow(clippy::cast_possible_truncation)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_16K: usize = 0x4000;
const CHR_BANK_4K: usize = 0x1000;
const NAMETABLE_SIZE: usize = 0x0400;
const SAVE_STATE_VERSION: u8 = 1;
/// Register bytes in the save state, after the version byte.
const STATE_REGS: usize = 4;

/// Mapper 331 (BMC-12-IN-1).
pub struct Bmc12in1M331 {
    prg_rom: Box<[u8]>,
    chr_rom: Box<[u8]>,
    vram: Box<[u8]>,
    /// Registers A and B, `[CCCC CPPP]`.
    inner: [u8; 2],
    /// `$E000`: `[PMOO]`.
    outer: u8,
    /// The last PPU A12 level: which inner register drives PRG.
    a12: bool,
}

impl Bmc12in1M331 {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a non-zero multiple of 16 KiB or
    /// CHR-ROM not a non-zero multiple of 4 KiB.
    pub fn new(prg_rom: Box<[u8]>, chr_rom: Box<[u8]>) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_16K) {
            return Err(MapperError::Invalid(format!(
                "mapper 331 PRG-ROM size {} is not a non-zero multiple of 16 KiB",
                prg_rom.len()
            )));
        }
        if chr_rom.is_empty() || !chr_rom.len().is_multiple_of(CHR_BANK_4K) {
            return Err(MapperError::Invalid(format!(
                "mapper 331 is a CHR-ROM board; CHR-ROM size {} is not a non-zero multiple of 4 KiB",
                chr_rom.len()
            )));
        }
        Ok(Self {
            prg_rom,
            chr_rom,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            inner: [0; 2],
            outer: 0,
            a12: false,
        })
    }

    /// The 128 KiB outer bank.
    fn block(&self) -> usize {
        usize::from(self.outer & 3)
    }

    fn prg_bank(&self, addr: u16) -> usize {
        let inner = usize::from(self.inner[usize::from(self.a12)] & 7);
        let a14 = usize::from((addr >> 14) & 1);
        let inner = if self.outer & 0x08 != 0 {
            (inner & !1) | a14
        } else if a14 != 0 {
            7
        } else {
            inner
        };
        (self.block() << 3) | inner
    }

    fn chr_offset(&self, addr: u16) -> usize {
        let reg = self.inner[usize::from((addr >> 12) & 1)];
        let bank = (self.block() << 5) | usize::from(reg >> 3);
        (bank * CHR_BANK_4K + (usize::from(addr) & (CHR_BANK_4K - 1))) % self.chr_rom.len()
    }

    fn nametable_offset(&self, addr: u16) -> usize {
        let table = ((addr >> 10) & 0x03) as u8;
        self.current_mirroring().physical_bank(table) * NAMETABLE_SIZE
            + (usize::from(addr) & (NAMETABLE_SIZE - 1))
    }

    /// The registers as the save state holds them.
    fn registers(&self) -> [u8; STATE_REGS] {
        [self.inner[0], self.inner[1], self.outer, u8::from(self.a12)]
    }

    const fn registers_valid(r: &[u8]) -> bool {
        r[2] < 0x10 && r[3] < 2
    }

    const fn set_registers(&mut self, r: &[u8]) {
        self.inner = [r[0], r[1]];
        self.outer = r[2];
        self.a12 = r[3] != 0;
    }
}

impl Mapper for Bmc12in1M331 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr_rom, true)
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::NONE
    }

    /// Nothing on the board answers a read below `$8000`.
    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        addr < 0x8000
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        if addr < 0x8000 {
            return 0;
        }
        let at = self.prg_bank(addr) * PRG_BANK_16K + (usize::from(addr) & (PRG_BANK_16K - 1));
        self.prg_rom[at % self.prg_rom.len()]
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr & 0xE000 {
            0xA000 => self.inner[0] = value,
            0xC000 => self.inner[1] = value,
            0xE000 => self.outer = value & 0x0F,
            _ => {}
        }
    }

    fn chr_phys(&self, addr: u16) -> Option<u32> {
        u32::try_from(self.chr_offset(addr & 0x1FFF)).ok()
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

    /// The PPU reports every A12 change here, `$2007` accesses included.
    fn notify_a12(&mut self, level: bool) {
        self.a12 = level;
    }

    fn reset(&mut self) {
        self.inner = [0; 2];
        self.outer = 0;
    }

    fn current_mirroring(&self) -> Mirroring {
        if self.outer & 0x04 == 0 {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        }
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 331,
            name: "BMC-12-IN-1 (331)".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        info.prg_banks
            .push(("A".into(), format!("{:#04x}", self.inner[0])));
        info.prg_banks
            .push(("B".into(), format!("{:#04x}", self.inner[1])));
        info.prg_banks
            .push(("outer".into(), format!("{:#04x}", self.outer)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = vec![SAVE_STATE_VERSION];
        out.extend_from_slice(&self.registers());
        out.extend_from_slice(&self.vram);
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let expected = 1 + STATE_REGS + self.vram.len();
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        let (regs, rest) = data[1..].split_at(STATE_REGS);
        // Checked before the first assignment, so a refused state leaves the
        // board as it was.
        if !Self::registers_valid(regs) {
            return Err(MapperError::Invalid(format!(
                "mapper 331 register state {regs:02x?} is not one the board holds"
            )));
        }
        self.set_registers(regs);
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

    fn board() -> Bmc12in1M331 {
        Bmc12in1M331::new(
            banked(512 * 1024, PRG_BANK_16K),
            banked(512 * 1024, CHR_BANK_4K),
        )
        .unwrap()
    }

    /// Each register banks its own pattern table, inside the outer bank.
    #[test]
    fn m331_chr() {
        let mut m = board();
        for outer in 0..4u8 {
            m.cpu_write(0xFFFF, outer);
            m.cpu_write(0xBFFF, 5 << 3);
            m.cpu_write(0xDFFF, 31 << 3);
            assert_eq!(
                (m.ppu_read(0x0000), m.ppu_read(0x1000)),
                (outer * 32 + 5, outer * 32 + 31)
            );
        }
    }

    /// UNROM-like with bank 7 fixed, or NROM-256, inside the outer bank.
    #[test]
    fn m331_prg_modes() {
        let mut m = board();
        for outer in 0..4u8 {
            m.cpu_write(0xE000, outer);
            m.cpu_write(0xA000, 5);
            assert_eq!(
                (m.cpu_read(0x8000), m.cpu_read(0xC000)),
                (outer * 8 + 5, outer * 8 + 7)
            );
            m.cpu_write(0xE000, 8 | outer);
            assert_eq!(
                (m.cpu_read(0x8000), m.cpu_read(0xC000)),
                (outer * 8 + 4, outer * 8 + 5)
            );
        }
        m.cpu_write(0x8000, 0xFF);
        assert_eq!(m.cpu_read(0x8000), 28, "$8000 is not a register");
    }

    /// PPU A12 chooses whose `PPP` the CPU sees.
    #[test]
    fn m331_prg_follows_a12() {
        let mut m = board();
        m.cpu_write(0xA000, 2);
        m.cpu_write(0xC000, 6);
        assert_eq!(m.cpu_read(0x8000), 2);
        m.notify_a12(true);
        assert_eq!(m.cpu_read(0x8000), 6);
        m.notify_a12(false);
        assert_eq!(m.cpu_read(0x8000), 2);
    }

    #[test]
    fn m331_mirroring_and_reset() {
        let mut m = board();
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        m.cpu_write(0xE000, 7);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        m.reset();
        assert_eq!((m.cpu_read(0x8000), m.cpu_read(0xC000)), (0, 7));
    }

    #[test]
    fn m331_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0xA000, 0x1B);
        m.cpu_write(0xC000, 0x25);
        m.cpu_write(0xE000, 2);
        m.notify_a12(true);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!((m2.cpu_read(0x8000), m2.ppu_read(0x0000)), (21, 67));
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut m3 = board();
        let before = m3.save_state();
        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m3.load_state(&bad).is_err(), "another version");
        assert!(m3.load_state(&blob[..blob.len() - 1]).is_err(), "short");
        let mut bad = blob.clone();
        bad[3] = 0x10;
        assert!(
            m3.load_state(&bad).is_err(),
            "a value the register cannot hold"
        );
        assert_eq!(m3.save_state(), before, "a refused state changes nothing");
    }
}
