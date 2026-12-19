// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 530: the UNL-AX5705 board, a VRC4 clone with two pairs of ROM address
//! lines swapped (v3.8.0).
//!
//! Written from the vendored `NESdev` page `NES_2.0_Mapper_530` and its `VRC2_and_VRC4`
//! (local mirror of 2026-06-15); no reference-emulator source was read. The chip is
//! the project's own [`Vrc4`].
//!
//! "It's a VRC4 clone (A0/A1, `VRC4f`) with the PRG and CHR address lines scrambled:
//! PRG A14 is swapped with PRG A16, and CHR A15 is swapped with CHR A16." In an
//! 8 KiB PRG bank number those lines are bits 1 and 3; in a 1 KiB CHR bank number,
//! bits 5 and 6, which the game writes as bits 1 and 2 of the high nibble. Swapping
//! them on the way into the bank registers is the same as swapping them on the way
//! to the ROM, and it leaves the VRC4's two fixed banks, whose bits are equal, alone.
//!
//! **CPU A3 is the chip's A12.** The page does not say so, but the local dump
//! shows it: it writes its first two CHR pairs to `$A008-$A00B`, then
//! `$C000-$C003`, `$C008-$C00B` and `$E000-$E003`, its mirroring to `$8008`, its swap
//! mode to `$800A` and its IRQ registers to `$E008-$E00B`. Those are the VRC4's
//! `$B000`, `$C000`, `$D000`, `$E000`, `$9000`, `$9002` and `$F000` with A3 in place of
//! A12. With A12 itself decoded, half of the CHR registers are never written and the
//! picture is garbage. CPU A12 is taken as not connected.
//!
//! `BestEffort` (ADR 0011): written from the page, booted on local dumps only
//! (`docs/mappers.md`), with no accuracy gate behind it.

#![allow(clippy::cast_possible_truncation)]

use crate::cartridge::Mirroring;
use crate::m021_vrc4::Vrc4;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, vec, vec::Vec};

const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte, before the VRC4's part.
const STATE_HEAD: usize = 1;

/// `value` with bits `i` and `j` exchanged.
const fn swap_bits(value: u8, i: u8, j: u8) -> u8 {
    let x = ((value >> i) ^ (value >> j)) & 1;
    value ^ (x << i) ^ (x << j)
}

/// Mapper 530 (UNL-AX5705).
pub struct Ax5705 {
    inner: Vrc4,
}

impl Ax5705 {
    /// Construct the board around a VRC4 wired as `VRC4f`.
    ///
    /// # Errors
    ///
    /// As [`Vrc4::new`]: PRG a non-zero multiple of 8 KiB, CHR-ROM a multiple
    /// of 1 KiB.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mirroring: Mirroring,
    ) -> Result<Self, MapperError> {
        Ok(Self {
            inner: Vrc4::new(prg_rom, chr_rom, 23, 1, mirroring)?,
        })
    }
}

impl Mapper for Ax5705 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        self.inner.debug_prg_rom_mut()
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        self.inner.debug_chr_rom_mut()
    }

    fn caps(&self) -> MapperCaps {
        self.inner.caps()
    }

    /// The page gives the board no work RAM, so nothing answers below `$8000`.
    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        addr < 0x8000
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        if addr < 0x8000 {
            return 0;
        }
        self.inner.cpu_read(addr)
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        if addr < 0x8000 {
            return;
        }
        // CPU A3 drives the chip's A12.
        let chip = (addr & 0xE003) | ((addr & 0x0008) << 9);
        let value = match chip & 0xF000 {
            // PRG A14 and A16.
            0x8000 | 0xA000 => swap_bits(value, 1, 3),
            // CHR A15 and A16, both in the high nibble (CPU A0 = 1).
            0xB000..=0xE000 if chip & 1 != 0 => swap_bits(value, 1, 2),
            _ => value,
        };
        self.inner.cpu_write(chip, value);
    }

    fn chr_phys(&self, addr: u16) -> Option<u32> {
        self.inner.chr_rom_offset(addr)
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        self.inner.ppu_read(addr)
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        self.inner.ppu_peek(addr)
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        self.inner.ppu_write(addr, value);
    }

    fn notify_cpu_cycle(&mut self) {
        self.inner.notify_cpu_cycle();
    }

    fn irq_pending(&self) -> bool {
        self.inner.irq_pending()
    }

    fn irq_acknowledge(&mut self) {
        self.inner.irq_acknowledge();
    }

    fn current_mirroring(&self) -> Mirroring {
        self.inner.current_mirroring()
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = self.inner.debug_info();
        info.mapper_id = 530;
        info.name = "UNL-AX5705 (530)".into();
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = vec![SAVE_STATE_VERSION];
        out.extend_from_slice(&self.inner.save_state());
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        if data.len() < STATE_HEAD {
            return Err(MapperError::WrongLength {
                expected: STATE_HEAD,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        // The VRC4 checks its whole part before it writes anything.
        self.inner.load_state(&data[STATE_HEAD..])?;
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

    fn board() -> Ax5705 {
        Ax5705::new(
            banked(128 * 1024, 0x2000),
            banked(128 * 1024, 0x0400),
            Mirroring::Vertical,
        )
        .unwrap()
    }

    /// PRG A14 and A16 trade places in both switchable windows, not in the fixed.
    #[test]
    fn m530_prg_lines() {
        let mut m = board();
        for (written, bank) in [(0u8, 0u8), (1, 1), (2, 8), (4, 4), (8, 2), (10, 10)] {
            m.cpu_write(0x8000, written);
            m.cpu_write(0xA003, written);
            assert_eq!(
                (m.cpu_read(0x8000), m.cpu_read(0xA000)),
                (bank, bank),
                "{written}"
            );
        }
        assert_eq!((m.cpu_read(0xC000), m.cpu_read(0xE000)), (14, 15));
    }

    /// CHR A15 and A16 trade places in every slot; the low nibble is untouched.
    #[test]
    fn m530_chr_lines() {
        let mut m = board();
        for slot in 0..8u16 {
            let reg =
                [0xA008u16, 0xC000, 0xC008, 0xE000][usize::from(slot >> 1)] + ((slot & 1) << 1);
            for (high, bank) in [(1u8, 0x10u8), (2, 0x40), (4, 0x20), (6, 0x60)] {
                m.cpu_write(reg, 0x06);
                m.cpu_write(reg + 1, high);
                assert_eq!(m.ppu_read(slot << 10), bank | 6, "slot {slot} high {high}");
            }
        }
    }

    /// CPU A3 is the chip's A12 for the mirroring and IRQ groups, and CPU A12
    /// is not connected.
    #[test]
    fn m530_a3_is_the_chips_a12() {
        let mut m = board();
        m.cpu_write(0x8008, 2);
        assert_eq!(m.current_mirroring(), Mirroring::SingleScreenA);
        m.cpu_write(0x9000, 5);
        assert_eq!(m.current_mirroring(), Mirroring::SingleScreenA);
        assert_eq!(m.cpu_read(0x8000), 5, "$9000 is $8000");
        m.cpu_write(0x800A, 2);
        assert_eq!(m.cpu_read(0xC000), 5, "the swap mode");
        m.cpu_write(0xE008, 0x0E);
        m.cpu_write(0xE009, 0x0F);
        m.cpu_write(0xE00A, 0x06);
        m.notify_cpu_cycle();
        assert!(!m.irq_pending());
        m.notify_cpu_cycle();
        assert!(m.irq_pending(), "latch $FE");
        assert!(m.cpu_read_unmapped(0x6000) && m.sram().is_empty());
    }

    #[test]
    fn m530_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0x8000, 2);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0x8000), 8);
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut m3 = board();
        let before = m3.save_state();
        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m3.load_state(&bad).is_err(), "another version");
        assert!(m3.load_state(&blob[..blob.len() - 1]).is_err(), "short");
        assert!(m3.load_state(&[]).is_err(), "empty");

        assert_eq!(m3.save_state(), before, "a refused state changes nothing");
    }
}
