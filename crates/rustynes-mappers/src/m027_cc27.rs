// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 27: the CC-27 board (v3.8.0).
//!
//! Written from the vendored `NESdev` page `INES_Mapper_027` (local mirror of
//! 2026-06-15); no reference-emulator source was read. The page gives the number
//! two lives. This module is the second, "a very simple (if conflated) mapper":
//!
//! ```text
//!   $8000: [.... ...X]  4 KiB CHR-ROM bank, "mirrored across both PPU $0xxx
//!                       and $1xxx", and single-screen page A or B
//!   $8001-$FFFF: A~[1... .... .... ...X]  the same
//! ```
//!
//! so `$8000` takes the bit from the data bus and every other address from CPU
//! A0. PRG-ROM is 32 KiB, not banked. The other life is a fighting game on a
//! `VRC4f` with nine CHR bank bits, which the page's talk page proposes to call
//! mapper 23 submapper 1; `parse` builds that one from [`crate::Vrc4`] when the
//! image is larger than this board.
//!
//! **UNIF.** Two local dumps carry the board name `UNL-CC-21`, which the wiki
//! does not list. They are 32 + 16 KiB, their CHR-ROM is two 4 KiB banks each
//! stored twice, which is the page's "mirrored across both" in file form, and
//! they run on this register. The name resolves here on that evidence.
//!
//! **Address arithmetic.** X picks one half of the CHR-ROM: 4 KiB of an 8 KiB
//! image, mirrored, or 8 KiB of a 16 KiB one.
//!
//! Choices the page does not make:
//!
//! - **Power-on and reset.** X powers on at 0 and a console reset keeps it.
//! - **No bus conflicts**, since the page mentions none.
//!
//! `BestEffort` (ADR 0011): written from the page, booted on local dumps only
//! (`docs/mappers.md`), with no accuracy gate behind it.

#![allow(clippy::cast_possible_truncation)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_32K: usize = 0x8000;
const CHR_8K: usize = 0x2000;
const NAMETABLE_SIZE: usize = 0x0400;
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and register, before the nametable RAM.
const STATE_HEAD: usize = 2;

/// Mapper 27 (CC-27).
pub struct Cc27 {
    prg_rom: Box<[u8]>,
    chr_rom: Box<[u8]>,
    vram: Box<[u8]>,
    /// X: the CHR half and the single-screen page.
    bank: u8,
}

impl Cc27 {
    /// Whether an image has this board's sizes, as against the VRC4 board that
    /// shares the number.
    #[must_use]
    pub const fn fits(prg_len: usize, chr_len: usize) -> bool {
        prg_len == PRG_32K && (chr_len == CHR_8K || chr_len == 2 * CHR_8K)
    }

    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not 32 KiB, or CHR-ROM is neither
    /// 8 nor 16 KiB.
    pub fn new(prg_rom: Box<[u8]>, chr_rom: Box<[u8]>) -> Result<Self, MapperError> {
        if !Self::fits(prg_rom.len(), chr_rom.len()) {
            return Err(MapperError::Invalid(format!(
                "mapper 27 (CC-27) has 32 KiB of PRG-ROM and 8 or 16 KiB of CHR-ROM, not {} and {} bytes",
                prg_rom.len(),
                chr_rom.len()
            )));
        }
        Ok(Self {
            prg_rom,
            chr_rom,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            bank: 0,
        })
    }

    fn chr_offset(&self, addr: u16) -> usize {
        let half = self.chr_rom.len() / 2;
        usize::from(self.bank) * half + (usize::from(addr) & (half - 1))
    }

    fn nametable_offset(&self, addr: u16) -> usize {
        usize::from(self.bank) * NAMETABLE_SIZE + (usize::from(addr) & (NAMETABLE_SIZE - 1))
    }
}

impl Mapper for Cc27 {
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
        self.prg_rom[usize::from(addr & 0x7FFF)]
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            0x8000 => self.bank = value & 1,
            0x8001..=0xFFFF => self.bank = addr as u8 & 1,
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

    fn current_mirroring(&self) -> Mirroring {
        if self.bank == 0 {
            Mirroring::SingleScreenA
        } else {
            Mirroring::SingleScreenB
        }
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 27,
            name: "CC-27 (27)".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        info.chr_banks.push(("X".into(), format!("{}", self.bank)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = vec![SAVE_STATE_VERSION, self.bank];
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
        if data[1] > 1 {
            return Err(MapperError::Invalid(format!(
                "mapper 27 bank {:#04x} is wider than the one-bit latch",
                data[1]
            )));
        }
        self.bank = data[1];
        self.vram.copy_from_slice(&data[STATE_HEAD..]);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An image of `len` bytes whose every 4 KiB open with their index.
    fn banked(len: usize) -> Box<[u8]> {
        let mut v = vec![0u8; len];
        for (i, bank) in v.chunks_mut(0x1000).enumerate() {
            bank[0] = i as u8;
        }
        v.into_boxed_slice()
    }

    fn board(chr: usize) -> Cc27 {
        Cc27::new(banked(PRG_32K), banked(chr)).unwrap()
    }

    /// `$8000` takes the data, every other address its own A0.
    #[test]
    fn m027_latch_source() {
        let mut m = board(CHR_8K);
        for (addr, value, want) in [
            (0x8000u16, 1u8, 1u8),
            (0x8000, 0xFE, 0),
            (0x8001, 0, 1),
            (0x8002, 1, 0),
            (0xFFFF, 0, 1),
            (0x9000, 1, 0),
        ] {
            m.cpu_write(addr, value);
            assert_eq!(m.ppu_read(0), want, "{addr:#06x} <- {value:#04x}");
        }
        m.cpu_write(0x7FFF, 1);
        assert_eq!(m.ppu_read(0), 0, "below $8000");
    }

    /// One 4 KiB bank on both pattern tables, in either file form.
    #[test]
    fn m027_chr_is_mirrored() {
        let mut m = board(CHR_8K);
        m.cpu_write(0x8001, 0);
        assert_eq!((m.ppu_read(0x0000), m.ppu_read(0x1000)), (1, 1));
        let mut m = board(2 * CHR_8K);
        m.cpu_write(0x8001, 0);
        assert_eq!((m.ppu_read(0x0000), m.ppu_read(0x1000)), (2, 3));
        m.ppu_write(0x0000, 0x55);
        assert_eq!(m.ppu_read(0x0000), 2, "CHR-ROM");
    }

    /// The same bit is the single-screen page.
    #[test]
    fn m027_single_screen_page() {
        let mut m = board(CHR_8K);
        m.ppu_write(0x2000, 0x11);
        assert_eq!(m.current_mirroring(), Mirroring::SingleScreenA);
        m.cpu_write(0x8001, 0);
        assert_eq!(m.current_mirroring(), Mirroring::SingleScreenB);
        assert_eq!(m.ppu_read(0x2C00), 0);
        m.cpu_write(0x8002, 0);
        assert_eq!(m.ppu_read(0x2C00), 0x11);
    }

    /// Other sizes are the VRC4 board's.
    #[test]
    fn m027_sizes() {
        for (prg, chr, ok) in [
            (PRG_32K, CHR_8K, true),
            (PRG_32K, 2 * CHR_8K, true),
            (PRG_32K, 0, false),
            (PRG_32K, 4 * CHR_8K, false),
            (4 * PRG_32K, 2 * CHR_8K, false),
        ] {
            assert_eq!(Cc27::new(banked(prg), banked(chr)).is_ok(), ok);
        }
    }

    #[test]
    fn m027_state_round_trips_and_refuses_bad_data() {
        let mut m = board(CHR_8K);
        m.cpu_write(0x8001, 0);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board(CHR_8K);
        m2.load_state(&blob).unwrap();
        assert_eq!((m2.ppu_read(0x0000), m2.ppu_read(0x2001)), (1, 0x77));
        assert_eq!(m2.save_state(), blob);

        let mut m3 = board(CHR_8K);
        let before = m3.save_state();
        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m3.load_state(&bad).is_err(), "another version");
        assert!(m3.load_state(&blob[..blob.len() - 1]).is_err(), "short");
        let mut bad = blob;
        bad[1] = 2;
        assert!(m3.load_state(&bad).is_err(), "a bank that does not exist");
        assert_eq!(m3.save_state(), before, "a refused state changes nothing");
    }
}
