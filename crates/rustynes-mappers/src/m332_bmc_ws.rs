// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 332: the BMC-WS multicart board (v3.8.0).
//!
//! Written from the vendored `NESdev` page `NES_2.0_Mapper_332` (local mirror
//! of 2026-06-15); no reference-emulator source was read.
//!
//! ```text
//!   $6000 (mask "probably $E001")  D~[.H.M BPPp]   reset value $00
//!      PPp  PRG A16..A14
//!      B    0 = PRG A14 from CPU A14 (NROM-256), 1 = from p (NROM-128)
//!      M    0 = vertical, 1 = horizontal mirroring
//!      H    PRG A17 and CHR A16
//!   $6001 (mask "probably $E001")  D~[DDMM .Cdc]   reset value $00
//!      dc   CHR A14..A13;  C  CHR A15
//!      MM   00 = CHR A14..A13 from the CNROM latch
//!           10 = CHR A13 from the latch, A14 from d
//!           11 = CHR A14..A13 from dc
//!      DD   solder pad check
//!   $8000-$FFFF  D~[.... ..CC]  the CNROM latch     reset value $00
//! ```
//!
//! **Address arithmetic.** The three listed CHR modes are one rule: bit 5 takes
//! CHR A14 from `d` instead of the latch, and bit 4 takes A13 from `c`. The model
//! applies the two bits separately.
//!
//! Choices the page does not make:
//!
//! - **CHR mode 01** is not listed; under the rule above it is A14 from the latch
//!   and A13 from `c`.
//! - **The solder pads are open.** They "connect the latch output directly to
//!   PRG-ROM /CE", and the menu shows another game count when the ROM vanishes.
//!   No header field carries them, so the `DD` bits have no effect and
//!   `$8000-$FFFF` always reads ROM.
//!
//! All three registers clear on a console reset, as the page's "Reset value" says.
//!
//! `BestEffort` (ADR 0011): written from the page, booted on local dumps only
//! (`docs/mappers.md`), with no accuracy gate behind it.

#![allow(clippy::cast_possible_truncation)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_16K: usize = 0x4000;
const CHR_BANK_8K: usize = 0x2000;
const NAMETABLE_SIZE: usize = 0x0400;
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and registers, before the RAM blocks.
const STATE_HEAD: usize = 4;

/// Mapper 332 (BMC-WS).
pub struct BmcWs {
    prg_rom: Box<[u8]>,
    chr_rom: Box<[u8]>,
    vram: Box<[u8]>,
    /// `$6000`, `.H.M BPPp`.
    prg_reg: u8,
    /// `$6001`, `DDMM .Cdc`.
    chr_reg: u8,
    /// The CNROM latch.
    cnrom: u8,
}

impl BmcWs {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a non-zero multiple of 16 KiB
    /// or CHR-ROM is not a non-zero multiple of 8 KiB.
    pub fn new(prg_rom: Box<[u8]>, chr_rom: Box<[u8]>) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_16K) {
            return Err(MapperError::Invalid(format!(
                "mapper 332 PRG-ROM size {} is not a non-zero multiple of 16 KiB",
                prg_rom.len()
            )));
        }
        if chr_rom.is_empty() || !chr_rom.len().is_multiple_of(CHR_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 332 CHR-ROM size {} is not a non-zero multiple of 8 KiB",
                chr_rom.len()
            )));
        }
        Ok(Self {
            prg_rom,
            chr_rom,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            prg_reg: 0,
            chr_reg: 0,
            cnrom: 0,
        })
    }

    /// The 16 KiB PRG bank for `addr`, before wrapping to the image.
    fn prg_bank(&self, addr: u16) -> usize {
        let bank = ((self.prg_reg >> 3) & 0x08) | (self.prg_reg & 0x07);
        usize::from(if self.prg_reg & 0x08 == 0 {
            (bank & !1) | u8::from(addr & 0x4000 != 0)
        } else {
            bank
        })
    }

    /// The 8 KiB CHR bank.
    const fn chr_bank(&self) -> usize {
        let a14 = if self.chr_reg & 0x20 != 0 {
            self.chr_reg
        } else {
            self.cnrom
        } & 0x02;
        let a13 = if self.chr_reg & 0x10 != 0 {
            self.chr_reg
        } else {
            self.cnrom
        } & 0x01;
        (((self.prg_reg >> 3) & 0x08) | (self.chr_reg & 0x04) | a14 | a13) as usize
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

impl Mapper for BmcWs {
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
        match addr {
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
            0x6000..=0x7FFF if addr & 1 == 0 => self.prg_reg = value,
            0x6000..=0x7FFF => self.chr_reg = value,
            0x8000..=0xFFFF => self.cnrom = value & 0x03,
            _ => {}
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

    fn reset(&mut self) {
        // "Reset value: $00" on each of the three registers.
        self.prg_reg = 0;
        self.chr_reg = 0;
        self.cnrom = 0;
    }

    fn current_mirroring(&self) -> Mirroring {
        if self.prg_reg & 0x10 != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        }
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 332,
            name: "BMC-WS (332)".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        info.prg_banks
            .push(("prg_reg".into(), format!("{:#04x}", self.prg_reg)));
        info.chr_banks
            .push(("chr_reg".into(), format!("{:#04x}", self.chr_reg)));
        info.chr_banks
            .push(("cnrom".into(), format!("{:#04x}", self.cnrom)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(STATE_HEAD + self.vram.len());
        out.push(SAVE_STATE_VERSION);
        out.push(self.prg_reg);
        out.push(self.chr_reg);
        out.push(self.cnrom);
        out.extend_from_slice(&self.vram);
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let expected = STATE_HEAD + self.vram.len();
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        // Checked before the first assignment, so a refused state leaves the
        // board as it was.
        if data[3] > 0x03 {
            return Err(MapperError::Invalid(format!(
                "mapper 332 register state {:02x?} is not one the board holds",
                &data[1..STATE_HEAD]
            )));
        }
        self.prg_reg = data[1];
        self.chr_reg = data[2];
        self.cnrom = data[3];
        self.vram.copy_from_slice(&data[STATE_HEAD..]);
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

    fn board() -> BmcWs {
        BmcWs::new(
            banked(256 * 1024, PRG_BANK_16K),
            banked(128 * 1024, CHR_BANK_8K),
        )
        .unwrap()
    }

    fn banks(m: &mut BmcWs) -> (u8, u8) {
        (m.cpu_read(0x8000), m.cpu_read(0xC000))
    }

    #[test]
    fn m332_prg_modes_and_the_h_bit() {
        let mut m = board();
        assert_eq!(banks(&mut m), (0, 1), "NROM-256 at reset");
        m.cpu_write(0x6000, 0x0D);
        assert_eq!(banks(&mut m), (5, 5), "NROM-128");
        m.cpu_write(0x7FFE, 0x45);
        assert_eq!(banks(&mut m), (12, 13), "H is A17, p is ignored");
        assert_eq!(m.ppu_read(0), 8, "H is also CHR A16");
    }

    /// The page's three CHR modes, and the fourth under the same rule.
    #[test]
    fn m332_chr_modes() {
        let mut m = board();
        m.cpu_write(0x8000, 0xFE); // latch 10
        for (reg, want) in [(0x05u8, 4 | 2), (0x25, 4), (0x35, 4 | 1), (0x15, 4 | 2 | 1)] {
            m.cpu_write(0x6001, reg);
            assert_eq!(m.ppu_read(0), want, "{reg:#04x}");
        }
    }

    #[test]
    fn m332_mirroring_and_reset() {
        let mut m = board();
        m.cpu_write(0x6000, 0x5F);
        m.cpu_write(0x6001, 0xF7);
        m.cpu_write(0x8000, 3);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        assert!(!m.cpu_read_unmapped(0x8000), "the solder pads are open");
        m.reset();
        assert_eq!((m.prg_reg, m.chr_reg, m.cnrom), (0, 0, 0));
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
    }

    #[test]
    fn m332_refuses_bad_images() {
        assert!(BmcWs::new(Box::new([]), banked(0x2000, 0x2000)).is_err());
        assert!(BmcWs::new(banked(0x4000, 0x4000), Box::new([])).is_err());
    }

    #[test]
    fn m332_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0x6000, 0x1D);
        m.cpu_write(0x6001, 0x04);
        m.cpu_write(0x8000, 2);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(banks(&mut m2), (5, 5));
        assert_eq!(m2.ppu_read(0), 6);
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m2.load_state(&bad).is_err(), "another version");
        assert!(m2.load_state(&blob[..blob.len() - 1]).is_err(), "short");
        let mut bad = blob.clone();
        bad[3] = 4;
        let before = m2.save_state();
        assert!(
            m2.load_state(&bad).is_err(),
            "a value the latch cannot hold"
        );
        assert_eq!(m2.save_state(), before, "a refused state changes nothing");
    }
}
