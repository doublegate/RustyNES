// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 389: a Caltron multicart with three address latches (v3.8.0).
//!
//! Written from the vendored `NESdev` page `NES_2.0_Mapper_389` (local mirror
//! of 2026-06-15) and its talk page, which gives the order of the bank bits; no
//! reference-emulator source was read. No relation to the 6-in-1 of `m041_caltron41.rs`, whose registers are
//! different.
//!
//! ```text
//!   $8000-$8FFF (mask $F000)  A~[1000 0000 .PPP P..M]
//!      PPPP  PRG A18..A15;  M  0 = vertical, 1 = horizontal mirroring
//!   $9000-$9FFF (mask $F000)  A~[1001 0000 ..CC C.U.]
//!      CCC   CHR A17..A15;  U  0 = NROM-256, 1 = UNROM-064
//!   $A000-$FFFF               A~[.... .... .... PPCC]
//!      CC    CHR A14..A13;  PP  PRG A15..A14 when U = 1 and CPU A14 = 0
//!
//!   Power-up value of all three: $00
//! ```
//!
//! **Address arithmetic.** NROM-256 maps the 32 KiB bank `PPPP`. UNROM-064 works
//! inside 64 KiB: "the Inner Bank register's PRG bits select one of four 16 KiB
//! PRG-ROM banks at CPU $8000-$BFFF, while CPU $C000-$FFFF is hard-wired to inner
//! bank #3". PRG A15 then has two sources, the outer register and `PP`; the talk
//! page reports from the one game that uses the mode that the inner bit is the
//! right one, so `PP` replaces it.
//!
//! A console reset keeps the registers (the trait default); the page gives only
//! their power-up value.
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

/// Mapper 389 (Caltron, address latched).
pub struct Caltron389 {
    prg_rom: Box<[u8]>,
    chr_rom: Box<[u8]>,
    vram: Box<[u8]>,
    /// A7-A0 of the last `$8000` write, masked to `.PPP P..M`.
    outer_prg: u8,
    /// A7-A0 of the last `$9000` write, masked to `..CC C.U.`.
    outer_chr: u8,
    /// A3-A0 of the last `$A000-$FFFF` write: `PPCC`.
    inner: u8,
}

impl Caltron389 {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a non-zero multiple of 16 KiB
    /// or CHR-ROM is not a non-zero multiple of 8 KiB.
    pub fn new(prg_rom: Box<[u8]>, chr_rom: Box<[u8]>) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_16K) {
            return Err(MapperError::Invalid(format!(
                "mapper 389 PRG-ROM size {} is not a non-zero multiple of 16 KiB",
                prg_rom.len()
            )));
        }
        if chr_rom.is_empty() || !chr_rom.len().is_multiple_of(CHR_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 389 CHR-ROM size {} is not a non-zero multiple of 8 KiB",
                chr_rom.len()
            )));
        }
        Ok(Self {
            prg_rom,
            chr_rom,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            outer_prg: 0,
            outer_chr: 0,
            inner: 0,
        })
    }

    /// The 16 KiB PRG bank for `addr`, before wrapping to the image.
    fn prg_bank(&self, addr: u16) -> usize {
        let high = addr & 0x4000 != 0;
        let outer = (self.outer_prg >> 3) << 1;
        usize::from(match (self.outer_chr & 0x02 != 0, high) {
            (false, _) => outer | u8::from(high),
            (true, false) => (outer & !0x03) | (self.inner >> 2),
            (true, true) => outer | 0x03,
        })
    }

    /// The 8 KiB CHR bank.
    const fn chr_bank(&self) -> usize {
        (((self.outer_chr >> 1) & 0x1C) | (self.inner & 0x03)) as usize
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

impl Mapper for Caltron389 {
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

    fn cpu_write(&mut self, addr: u16, _value: u8) {
        match addr & 0xF000 {
            0x8000 => self.outer_prg = (addr & 0x79) as u8,
            0x9000 => self.outer_chr = (addr & 0x3A) as u8,
            0xA000..=0xF000 => self.inner = (addr & 0x0F) as u8,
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

    fn current_mirroring(&self) -> Mirroring {
        if self.outer_prg & 0x01 != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        }
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 389,
            name: "Caltron address-latch multicart (389)".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        info.prg_banks
            .push(("outer_prg".into(), format!("{:#04x}", self.outer_prg)));
        info.chr_banks
            .push(("outer_chr".into(), format!("{:#04x}", self.outer_chr)));
        info.prg_banks
            .push(("inner".into(), format!("{:#04x}", self.inner)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(STATE_HEAD + self.vram.len());
        out.push(SAVE_STATE_VERSION);
        out.push(self.outer_prg);
        out.push(self.outer_chr);
        out.push(self.inner);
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
        if data[1] & !0x79 != 0 || data[2] & !0x3A != 0 || data[3] & !0x0F != 0 {
            return Err(MapperError::Invalid(format!(
                "mapper 389 register state {:02x?} is not one the board holds",
                &data[1..STATE_HEAD]
            )));
        }
        self.outer_prg = data[1];
        self.outer_chr = data[2];
        self.inner = data[3];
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

    fn board() -> Caltron389 {
        Caltron389::new(
            banked(512 * 1024, PRG_BANK_16K),
            banked(256 * 1024, CHR_BANK_8K),
        )
        .unwrap()
    }

    fn banks(m: &mut Caltron389) -> (u8, u8) {
        (m.cpu_read(0x8000), m.cpu_read(0xC000))
    }

    #[test]
    fn m389_nrom_mode() {
        let mut m = board();
        assert_eq!(banks(&mut m), (0, 1));
        m.cpu_write(0x8068, 0xFF);
        assert_eq!(banks(&mut m), (26, 27), "32 KiB bank 13");
        m.cpu_write(0xA00C, 0);
        assert_eq!(banks(&mut m), (26, 27), "the inner PRG bits are ignored");
    }

    /// UNROM-064: the inner bits at `$8000`, inner bank 3 at `$C000`.
    #[test]
    fn m389_unrom_mode() {
        let mut m = board();
        m.cpu_write(0x8068, 0); // 32 KiB bank 13: 64 KiB block 6
        m.cpu_write(0x9002, 0);
        for pp in 0..4u16 {
            m.cpu_write(0xFFF0 | (pp << 2), 0);
            assert_eq!(banks(&mut m), (24 + pp as u8, 27));
        }
    }

    #[test]
    fn m389_chr_bank_and_mirroring() {
        let mut m = board();
        m.cpu_write(0x9028, 0);
        m.cpu_write(0xC002, 0);
        assert_eq!(m.ppu_read(0), (5 << 2) | 2);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        m.cpu_write(0x8001, 0);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
    }

    #[test]
    fn m389_refuses_bad_images() {
        assert!(Caltron389::new(Box::new([]), banked(0x2000, 0x2000)).is_err());
        assert!(Caltron389::new(banked(0x4000, 0x4000), Box::new([])).is_err());
    }

    #[test]
    fn m389_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0x8011, 0);
        m.cpu_write(0x9010, 0);
        m.cpu_write(0xA003, 0);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(banks(&mut m2), (4, 5));
        assert_eq!(m2.ppu_read(0), 11);
        assert_eq!(m2.current_mirroring(), Mirroring::Horizontal);
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m2.load_state(&bad).is_err(), "another version");
        assert!(m2.load_state(&blob[..blob.len() - 1]).is_err(), "short");
        let before = m2.save_state();
        // One undecoded address bit in each latch: 0x04 and 0x01 are below the
        // largest value the masks allow.
        for (byte, value) in [(1, 0x04), (2, 0x01), (2, 0x04), (3, 0x10)] {
            let mut bad = blob.clone();
            bad[byte] = value;
            assert!(
                m2.load_state(&bad).is_err(),
                "byte {byte} = {value:#04x}: a value the latch cannot hold"
            );
            assert_eq!(m2.save_state(), before, "a refused state changes nothing");
        }
    }
}
