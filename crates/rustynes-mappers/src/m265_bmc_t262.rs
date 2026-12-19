// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 265: the T-262 multicart board (UNIF BMC-T-262), latching both
//! address and data bits (v3.8.0).
//!
//! Written from the vendored `NESdev` page `NES_2.0_Mapper_265` (local mirror
//! of 2026-06-15); no reference-emulator source was read.
//!
//! ```text
//!   $8000-$FFFF (mask $8000)
//!     A~[1.L. ..OO POO. ..MN]
//!          |    || |||    |+- 1 = PRG A14 is CPU A14 (NROM-256 when also P = 1)
//!          |    || |||    +-- 0 = vertical, 1 = horizontal mirroring
//!          |    ++-|++------- 128 KiB outer PRG bank (A9, A8, A6, A5)
//!          |       +--------- 0 = inner bank 7 fixed at $C000 (UNROM)
//!          |                  1 = the inner bank mirrored (NROM-128)
//!          +----------------- 1 = lock the address latch
//!     D~[.... .PPP]  16 KiB inner PRG bank
//! ```
//!
//! **Address arithmetic.** The 16 KiB bank is `outer * 8 + inner`. `N` is applied
//! last, to whichever inner bank is in force, because the page words it as a
//! replacement of the PRG A14 line. The lock bit prevents "further writes from
//! changing the latched address bits"; the data latch still loads.
//!
//! Choices the page does not make:
//!
//! - **Power-on and reset.** Every register powers on at 0 and a console reset
//!   keeps it (the trait default); the page gives neither. So a
//!   locked latch stays locked until a power cycle.
//!
//! `BestEffort` (ADR 0011): written from the page, booted on local dumps only
//! (`docs/mappers.md`), with no accuracy gate behind it.

#![allow(clippy::cast_possible_truncation)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_16K: usize = 0x4000;
/// Address latch bit 13: no further write changes the address latch.
const LOCK: u16 = 0x2000;
/// The address lines the latch decodes: A13, A9-A5, A1 and A0. The rest are not
/// kept, so a save state does not depend on them.
const DECODED: u16 = 0x23E3;
const CHR_BANK_8K: usize = 0x2000;
const NAMETABLE_SIZE: usize = 0x0400;
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and registers, before the RAM blocks.
const STATE_HEAD: usize = 4;

/// Mapper 265 (BMC-T-262).
pub struct BmcT262 {
    prg_rom: Box<[u8]>,
    chr_ram: Box<[u8]>,
    vram: Box<[u8]>,
    /// The address latch, A15-A0 of the last unlocked write.
    latch: u16,
    /// The data latch: the 16 KiB inner bank.
    inner: u8,
}

impl BmcT262 {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a non-zero multiple of 16 KiB
    /// or the image carries CHR-ROM.
    pub fn new(prg_rom: Box<[u8]>, chr_rom: &[u8]) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_16K) {
            return Err(MapperError::Invalid(format!(
                "mapper 265 PRG-ROM size {} is not a non-zero multiple of 16 KiB",
                prg_rom.len()
            )));
        }
        if !chr_rom.is_empty() {
            return Err(MapperError::Invalid(format!(
                "mapper 265 is a CHR-RAM board; the image carries {} bytes of CHR-ROM",
                chr_rom.len()
            )));
        }
        Ok(Self {
            prg_rom,
            chr_ram: vec![0u8; CHR_BANK_8K].into_boxed_slice(),
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            latch: 0,
            inner: 0,
        })
    }

    /// The 16 KiB PRG bank for `addr`, before wrapping to the image.
    fn prg_bank(&self, addr: u16) -> usize {
        let high = addr & 0x4000 != 0;
        let outer = ((self.latch >> 6) & 0x0C) | ((self.latch >> 5) & 0x03);
        let mut inner = if self.latch & 0x80 == 0 && high {
            7
        } else {
            self.inner
        };
        if self.latch & 0x01 != 0 {
            inner = (inner & !1) | u8::from(high);
        }
        (usize::from(outer) << 3) | usize::from(inner)
    }

    fn nametable_offset(&self, addr: u16) -> usize {
        let table = ((addr >> 10) & 0x03) as u8;
        self.current_mirroring().physical_bank(table) * NAMETABLE_SIZE
            + (usize::from(addr) & (NAMETABLE_SIZE - 1))
    }
}

impl Mapper for BmcT262 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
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
        if addr >= 0x8000 {
            if self.latch & LOCK == 0 {
                self.latch = addr & DECODED;
            }
            self.inner = value & 0x07;
        }
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        self.ppu_peek(addr)
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => self.chr_ram[usize::from(addr)],
            0x2000..=0x3EFF => self.vram[self.nametable_offset(addr)],
            _ => 0,
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => self.chr_ram[usize::from(addr)] = value,
            0x2000..=0x3EFF => {
                let off = self.nametable_offset(addr);
                self.vram[off] = value;
            }
            _ => {}
        }
    }

    fn current_mirroring(&self) -> Mirroring {
        if self.latch & 0x02 != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        }
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 265,
            name: "BMC-T-262 (265)".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        info.prg_banks
            .push(("latch".into(), format!("{:#06x}", self.latch)));
        info.prg_banks
            .push(("inner".into(), format!("{:#04x}", self.inner)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(STATE_HEAD + self.vram.len() + self.chr_ram.len());
        out.push(SAVE_STATE_VERSION);
        out.extend_from_slice(&self.latch.to_le_bytes());
        out.push(self.inner);
        out.extend_from_slice(&self.vram);
        out.extend_from_slice(&self.chr_ram);
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let expected = STATE_HEAD + self.vram.len() + self.chr_ram.len();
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
        let latch = u16::from_le_bytes([data[1], data[2]]);
        if latch & !DECODED != 0 || data[3] > 0x07 {
            return Err(MapperError::Invalid(format!(
                "mapper 265 register state {:02x?} is not one the board holds",
                &data[1..STATE_HEAD]
            )));
        }
        self.latch = latch;
        self.inner = data[3];
        let mut rest = &data[STATE_HEAD..];
        let (head, tail) = rest.split_at(self.vram.len());
        self.vram.copy_from_slice(head);
        rest = tail;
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
        }
        v.into_boxed_slice()
    }

    fn board() -> BmcT262 {
        BmcT262::new(banked(2048 * 1024, PRG_BANK_16K), &[]).unwrap()
    }

    fn banks(m: &mut BmcT262) -> (u8, u8) {
        (m.cpu_read(0x8000), m.cpu_read(0xC000))
    }

    /// P = 0 fixes inner bank 7 at `$C000`; P = 1 mirrors the inner bank.
    #[test]
    fn m265_unrom_and_nrom_modes() {
        let mut m = board();
        m.cpu_write(0x8000, 0xFA);
        assert_eq!(banks(&mut m), (2, 7));
        m.cpu_write(0x8080, 3);
        assert_eq!(banks(&mut m), (3, 3));
        m.cpu_write(0x8081, 3);
        assert_eq!(banks(&mut m), (2, 3), "N: PRG A14 = CPU A14");
    }

    /// The outer bank is A9, A8, A6, A5, with P (A7) between its halves.
    #[test]
    fn m265_outer_bank_bits() {
        let mut m = board();
        for (bit, outer) in [(0x0020u16, 1u8), (0x0040, 2), (0x0100, 4), (0x0200, 8)] {
            m.cpu_write(0x8000 | bit, 1);
            assert_eq!(banks(&mut m), (outer * 8 + 1, outer * 8 + 7), "A{bit:04x}");
        }
    }

    /// The lock holds the address latch; the data latch stays live.
    #[test]
    fn m265_lock_holds_only_the_address_latch() {
        let mut m = board();
        m.cpu_write(0x8000 | LOCK | 0x22, 1);
        assert_eq!(banks(&mut m), (9, 15));
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        m.cpu_write(0x8040, 4);
        assert_eq!(banks(&mut m), (12, 15));
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
    }

    #[test]
    fn m265_refuses_bad_images() {
        assert!(BmcT262::new(Box::new([]), &[]).is_err());
        assert!(BmcT262::new(banked(0x4000, 0x4000), &[0; 0x2000]).is_err());
    }

    #[test]
    fn m265_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0x80A2, 5);
        m.ppu_write(0x0007, 0x42);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(banks(&mut m2), (13, 13));
        assert_eq!(m2.ppu_read(0x0007), 0x42);
        assert_eq!(m2.current_mirroring(), Mirroring::Horizontal);
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m2.load_state(&bad).is_err(), "another version");
        assert!(m2.load_state(&blob[..blob.len() - 1]).is_err(), "short");
        let before = m2.save_state();
        // The inner latch is three bits; A2 and A10 of the address are not kept.
        for (at, value) in [(3, 0x08), (1, blob[1] | 0x04), (2, blob[2] | 0x04)] {
            let mut bad = blob.clone();
            bad[at] = value;
            assert!(m2.load_state(&bad).is_err(), "byte {at} = {value:#04x}");
            assert_eq!(m2.save_state(), before, "a refused state changes nothing");
        }
        // The same write with every undecoded line high is the same state.
        m.cpu_write(0x80A2 | (0x7FFF & !DECODED), 5);
        assert_eq!(m.save_state(), blob);
    }
}
