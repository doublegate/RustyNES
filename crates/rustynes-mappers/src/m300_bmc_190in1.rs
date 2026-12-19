// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 300: the BMC-190in1 multicart board (v3.8.0).
//!
//! Written from the vendored `NESdev` page `NES_2.0_Mapper_300` (local mirror
//! of 2026-06-15); no reference-emulator source was read.
//! One address latch; the page calls it "similar to INES Mapper 214
//! except that mirroring is selectable", and that mapper's own page has no
//! register description, so nothing is shared with `Multicart214`.
//!
//! ```text
//!   $8000-$FFFF write (mask $8000)  A~[1... .... ...G GG.M]
//!     GGG  16 KiB PRG-ROM bank at $8000, mirrored at $C000, and the same number
//!          as the 8 KiB CHR-ROM bank
//!     M    0 = vertical, 1 = horizontal mirroring
//! ```
//!
//! Choices the page does not make:
//!
//! - **Power-on and reset.** Every register powers on at 0 and a console reset
//!   keeps it (the trait default); the page gives neither.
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
const STATE_HEAD: usize = 2;
/// The address lines the latch keeps: A4-A2 and A0. A1 selects nothing.
const DECODED: u8 = 0x1D;

/// Mapper 300 (BMC-190in1).
pub struct Bmc190in1 {
    prg_rom: Box<[u8]>,
    chr_rom: Box<[u8]>,
    vram: Box<[u8]>,
    /// A4-A2 and A0 of the last write: `GGG.M`.
    latch: u8,
}

impl Bmc190in1 {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a non-zero multiple of 16 KiB
    /// or CHR-ROM is not a non-zero multiple of 8 KiB.
    pub fn new(prg_rom: Box<[u8]>, chr_rom: Box<[u8]>) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_16K) {
            return Err(MapperError::Invalid(format!(
                "mapper 300 PRG-ROM size {} is not a non-zero multiple of 16 KiB",
                prg_rom.len()
            )));
        }
        if chr_rom.is_empty() || !chr_rom.len().is_multiple_of(CHR_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 300 CHR-ROM size {} is not a non-zero multiple of 8 KiB",
                chr_rom.len()
            )));
        }
        Ok(Self {
            prg_rom,
            chr_rom,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            latch: 0,
        })
    }

    /// `GGG`, the game: both the PRG and the CHR bank.
    const fn game(&self) -> usize {
        (self.latch >> 2) as usize
    }

    const fn chr_bank(&self) -> usize {
        self.game()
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

impl Mapper for Bmc190in1 {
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
        let bank = self.game() % (self.prg_rom.len() / PRG_BANK_16K);
        self.prg_rom[bank * PRG_BANK_16K + (usize::from(addr) & (PRG_BANK_16K - 1))]
    }

    fn cpu_write(&mut self, addr: u16, _value: u8) {
        if addr >= 0x8000 {
            self.latch = addr as u8 & DECODED;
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
        if self.latch & 0x01 != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        }
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 300,
            name: "BMC-190in1 (300)".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        info.prg_banks
            .push(("latch".into(), format!("{:#04x}", self.latch)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(STATE_HEAD + self.vram.len());
        out.push(SAVE_STATE_VERSION);
        out.push(self.latch);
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
        if data[1] & !DECODED != 0 {
            return Err(MapperError::Invalid(format!(
                "mapper 300 register state {:02x?} is not one the board holds",
                &data[1..STATE_HEAD]
            )));
        }
        self.latch = data[1];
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

    fn board() -> Bmc190in1 {
        Bmc190in1::new(
            banked(128 * 1024, PRG_BANK_16K),
            banked(64 * 1024, CHR_BANK_8K),
        )
        .unwrap()
    }

    /// A4-A2 select one 16 KiB bank, mirrored, and the same CHR bank; the data
    /// bus is ignored.
    #[test]
    fn m300_one_number_selects_prg_and_chr() {
        let mut m = board();
        for g in 0..8u16 {
            m.cpu_write(0xFFE0 | (g << 2), 0xFF);
            let want = g as u8;
            assert_eq!(m.cpu_read(0x8000), want);
            assert_eq!(m.cpu_read(0xC000), want, "mirrored");
            assert_eq!(m.ppu_read(0x0000), want);
        }
        m.cpu_write(0x8002, 0);
        assert_eq!(m.cpu_read(0x8000), 0, "A1 selects nothing");
    }

    #[test]
    fn m300_mirroring_is_a0() {
        let mut m = board();
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        m.cpu_write(0x8001, 0);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
    }

    #[test]
    fn m300_refuses_bad_images() {
        assert!(Bmc190in1::new(Box::new([]), banked(0x2000, 0x2000)).is_err());
        assert!(Bmc190in1::new(banked(0x4000, 0x4000), Box::new([])).is_err());
    }

    #[test]
    fn m300_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0x8015, 0);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0x8000), 5);
        assert_eq!(m2.current_mirroring(), Mirroring::Horizontal);
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m2.load_state(&bad).is_err(), "another version");
        assert!(m2.load_state(&blob[..blob.len() - 1]).is_err(), "short");
        let before = m2.save_state();
        for value in [0x20, 0x02] {
            let mut bad = blob.clone();
            bad[1] = value;
            assert!(m2.load_state(&bad).is_err(), "latch {value:#04x}");
            assert_eq!(m2.save_state(), before, "a refused state changes nothing");
        }
        m.cpu_write(0x8017, 0);
        assert_eq!(m.save_state(), blob, "A1 is not kept");
    }
}
