// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 285: the A65AS (submapper 0) and JY-066 (submapper 1) multicart
//! boards, both UNIF BMC-A65AS (v3.8.0).
//!
//! Written from the vendored `NESdev` page `NES_2.0_Mapper_285` (local mirror
//! of 2026-06-15); no reference-emulator source was read.
//!
//! ```text
//!   CPU $8000-$FFFF write, one data latch
//!     submapper 0  D~[SPMO OBBB]   OO = bits 4-3
//!     submapper 1  D~[SPMO HBBB]   OO = bits 5-4
//!
//!     P    0 = 16 KiB mode: inner bank BBB at $8000, inner bank 7 at $C000,
//!              both within the 128 KiB outer bank OO
//!          1 = 32 KiB mode: bits 2-1 select the 32 KiB bank
//!     S    1 = single screen, page 0 or 1 by bit 5
//!          0 = vertical or horizontal, by bit 5 (submapper 0) or bit 3 (H,
//!              submapper 1)
//! ```
//!
//! **Two places where the page is read against itself.**
//!
//! - *32 KiB mode keeps the outer bank.* The page labels `OO` "in 16 KiB mode", and
//!   its 32 KiB line names bits 2-1 alone, which would reach 128 KiB of a 512 KiB
//!   board. The local submapper 0 dump settles it: its menu starts two of its games
//!   by writing `$48` and `$D0`, 32 KiB mode with `OO` = 1 and 2, and the programs
//!   it then jumps to are in 32 KiB banks 4 and 8. So the bank is `OO * 4 + BB`.
//! - *Submapper 0's horizontal/vertical bit is bit 5.* The diagram puts `M` there
//!   ("0: Vertical (bit 7=0)"), while the line under it says "selected via bit 3",
//!   which is submapper 1's bit and here belongs to `OO`. The diagram is used.
//!
//! **UNIF cannot tell the two boards apart**: "The UNIF board name for both
//! incompatible variants is BMC-A65AS". A UNIF dump is built as submapper 0; a
//! JY-066 image needs a NES 2.0 header.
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

/// Mapper 285 (BMC-A65AS, and JY-066 as submapper 1).
pub struct BmcA65as {
    prg_rom: Box<[u8]>,
    chr_ram: Box<[u8]>,
    vram: Box<[u8]>,
    /// NES 2.0 submapper 1, the JY-066 layout. Fixed by the header.
    jy066: bool,
    /// The data latch.
    latch: u8,
}

impl BmcA65as {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a non-zero multiple of 16 KiB
    /// or the image carries CHR-ROM.
    pub fn new(prg_rom: Box<[u8]>, chr_rom: &[u8], jy066: bool) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_16K) {
            return Err(MapperError::Invalid(format!(
                "mapper 285 PRG-ROM size {} is not a non-zero multiple of 16 KiB",
                prg_rom.len()
            )));
        }
        if !chr_rom.is_empty() {
            return Err(MapperError::Invalid(format!(
                "mapper 285 is a CHR-RAM board; the image carries {} bytes of CHR-ROM",
                chr_rom.len()
            )));
        }
        Ok(Self {
            prg_rom,
            chr_ram: vec![0u8; CHR_BANK_8K].into_boxed_slice(),
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            jy066,
            latch: 0,
        })
    }

    /// The 16 KiB PRG bank for `addr`, before wrapping to the image.
    fn prg_bank(&self, addr: u16) -> usize {
        let high = addr & 0x4000 != 0;
        let outer = (self.latch >> if self.jy066 { 4 } else { 3 }) & 0x03;
        let inner = match (self.latch & 0x40 != 0, high) {
            (true, _) => (self.latch & 0x06) | u8::from(high),
            (false, true) => 7,
            (false, false) => self.latch & 0x07,
        };
        (usize::from(outer) << 3) | usize::from(inner)
    }

    fn nametable_offset(&self, addr: u16) -> usize {
        let table = ((addr >> 10) & 0x03) as u8;
        self.current_mirroring().physical_bank(table) * NAMETABLE_SIZE
            + (usize::from(addr) & (NAMETABLE_SIZE - 1))
    }
}

impl Mapper for BmcA65as {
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
            self.latch = value;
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
        let bit5 = self.latch & 0x20 != 0;
        let horizontal = if self.jy066 {
            self.latch & 0x08 != 0
        } else {
            bit5
        };
        match (self.latch & 0x80 != 0, bit5) {
            (true, false) => Mirroring::SingleScreenA,
            (true, true) => Mirroring::SingleScreenB,
            (false, _) if horizontal => Mirroring::Horizontal,
            (false, _) => Mirroring::Vertical,
        }
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 285,
            name: "BMC-A65AS / JY-066 (285)".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        info.prg_banks
            .push(("latch".into(), format!("{:#04x}", self.latch)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(STATE_HEAD + self.vram.len() + self.chr_ram.len());
        out.push(SAVE_STATE_VERSION);
        out.push(self.latch);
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
        self.latch = data[1];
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

    fn sub(jy066: bool) -> BmcA65as {
        BmcA65as::new(banked(512 * 1024, PRG_BANK_16K), &[], jy066).unwrap()
    }

    fn board() -> BmcA65as {
        sub(false)
    }

    fn after(m: &mut BmcA65as, latch: u8) -> (u8, u8) {
        m.cpu_write(0x8000, latch);
        (m.cpu_read(0x8000), m.cpu_read(0xC000))
    }

    /// 16 KiB mode: inner bank at `$8000`, inner bank 7 at `$C000`, outer bank
    /// from bits 4-3 (A65AS) or 5-4 (JY-066).
    #[test]
    fn m285_16k_mode() {
        let mut a = sub(false);
        assert_eq!(after(&mut a, 0b0001_0101), (2 * 8 + 5, 2 * 8 + 7));
        assert_eq!(after(&mut a, 0b0000_1010), (8 + 2, 8 + 7));
        let mut j = sub(true);
        assert_eq!(after(&mut j, 0b0010_0101), (2 * 8 + 5, 2 * 8 + 7));
        assert_eq!(after(&mut j, 0b0000_1010), (2, 7), "bit 3 is mirroring");
    }

    /// 32 KiB mode: bits 2-1 within the outer bank. `$48` and `$D0` are the
    /// values the local submapper 0 dump's menu writes.
    #[test]
    fn m285_32k_mode_keeps_the_outer_bank() {
        let mut a = sub(false);
        assert_eq!(after(&mut a, 0x48), (8, 9), "32 KiB bank 4");
        assert_eq!(after(&mut a, 0xD0), (16, 17), "32 KiB bank 8");
        assert_eq!(after(&mut a, 0x47), (6, 7), "bit 0 is not a bank bit");
        assert_eq!(after(&mut sub(true), 0x54), (12, 13));
    }

    #[test]
    fn m285_mirroring() {
        let cases = [
            (false, 0x00, Mirroring::Vertical),
            (false, 0x08, Mirroring::Vertical),
            (false, 0x20, Mirroring::Horizontal),
            (true, 0x20, Mirroring::Vertical),
            (true, 0x08, Mirroring::Horizontal),
            (false, 0x80, Mirroring::SingleScreenA),
            (true, 0x88, Mirroring::SingleScreenA),
            (false, 0xA0, Mirroring::SingleScreenB),
        ];
        for (jy066, latch, want) in cases {
            let mut m = sub(jy066);
            m.cpu_write(0xFFFF, latch);
            assert_eq!(m.current_mirroring(), want, "jy066={jy066} {latch:#04x}");
        }
    }

    #[test]
    fn m285_refuses_bad_images() {
        assert!(BmcA65as::new(Box::new([]), &[], false).is_err());
        assert!(BmcA65as::new(banked(0x4000, 0x4000), &[0; 0x2000], false).is_err());
    }

    #[test]
    fn m285_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0x8000, 0x13);
        m.ppu_write(0x0007, 0x42);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0x8000), 19);
        assert_eq!(m2.ppu_read(0x0007), 0x42);
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m2.load_state(&bad).is_err(), "another version");
        assert!(m2.load_state(&blob[..blob.len() - 1]).is_err(), "short");
    }
}
