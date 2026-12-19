// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 302: Kaiser's KS7057 (UNIF UNL-KS7057), an FDS-to-cartridge
//! conversion with eight 2 KiB PRG windows (v3.8.0).
//!
//! Written from the vendored `NESdev` page `NES_2.0_Mapper_302` (local mirror
//! of 2026-06-15); no reference-emulator source was read.
//! It is kept out of `kaiser.rs`, whose header
//! records a derivation this board does not share.
//!
//! ```text
//!   CPU $6000-$7FFF: four 2 KiB switchable PRG-ROM banks
//!   CPU $8000-$9FFF: four 2 KiB switchable PRG-ROM banks
//!   CPU $A000-$BFFF:  8 KiB PRG-ROM bank $0D
//!   CPU $C000-$FFFF: 16 KiB PRG-ROM bank $07
//!   PPU $0000-$1FFF:  8 KiB unbanked CHR-RAM
//!
//!   $8000-$9FFF (mask "probably $E000")  D~[.... ...M]  0 = vertical, 1 = horizontal
//!   $B000-$E003 (mask "probably $F003")  A~[1RRR .... .... ..RN]
//!      N  0 = the bank's low nibble, 1 = its high nibble
//!      $B000 -> $8000   $B002 -> $8800   $C000 -> $9000   $C002 -> $9800
//!      $D000 -> $6000   $D002 -> $6800   $E000 -> $7000   $E002 -> $7800
//! ```
//!
//! **Address arithmetic.** The register number is `(A15..A12 - $B) * 2 + A1`, and
//! registers 0-3 serve `$8000`, 4-7 `$6000`. The page's "probably" masks are used
//! as given.
//!
//! Choices the page does not make:
//!
//! - **The data nibble** is D3-D0 for both halves; the page does not draw it.
//! - **Power-on and reset.** Every register powers on at 0 and a console reset
//!   keeps it (the trait default); the page gives neither.
//!
//! `BestEffort` (ADR 0011): written from the page, booted on local dumps only
//! (`docs/mappers.md`), with no accuracy gate behind it.

#![allow(clippy::cast_possible_truncation)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_2K: usize = 0x0800;
const PRG_BANK_8K: usize = 0x2000;
/// `$A000-$BFFF` is 8 KiB bank `$0D`.
const FIXED_A000: usize = 0x0D * PRG_BANK_8K;
/// `$C000-$FFFF` is 16 KiB bank `$07`.
const FIXED_C000: usize = 0x07 * 2 * PRG_BANK_8K;
const CHR_BANK_8K: usize = 0x2000;
const NAMETABLE_SIZE: usize = 0x0400;
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and registers, before the RAM blocks.
const STATE_HEAD: usize = 10;

/// Mapper 302 (Kaiser KS7057).
pub struct KaiserKs7057 {
    prg_rom: Box<[u8]>,
    chr_ram: Box<[u8]>,
    vram: Box<[u8]>,
    /// The 2 KiB banks in register order: `$8000`, `$8800`, `$9000`, `$9800`,
    /// `$6000`, `$6800`, `$7000`, `$7800`.
    banks: [u8; 8],
    /// `$8000` bit 0.
    horizontal: bool,
}

impl KaiserKs7057 {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a multiple of 8 KiB of at least
    /// 128 KiB, or the image carries CHR-ROM.
    pub fn new(prg_rom: Box<[u8]>, chr_rom: &[u8]) -> Result<Self, MapperError> {
        if prg_rom.len() < 128 * 1024 || !prg_rom.len().is_multiple_of(PRG_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 302 PRG-ROM size {} is not a multiple of 8 KiB of at least 128 KiB",
                prg_rom.len()
            )));
        }
        if !chr_rom.is_empty() {
            return Err(MapperError::Invalid(format!(
                "mapper 302 is a CHR-RAM board; the image carries {} bytes of CHR-ROM",
                chr_rom.len()
            )));
        }
        Ok(Self {
            prg_rom,
            chr_ram: vec![0u8; CHR_BANK_8K].into_boxed_slice(),
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            banks: [0; 8],
            horizontal: false,
        })
    }

    /// The register behind a 2 KiB window in `$6000-$9FFF`.
    const fn slot(addr: u16) -> usize {
        let window = ((addr >> 11) & 3) as usize;
        if addr >= 0x8000 { window } else { window + 4 }
    }

    fn nametable_offset(&self, addr: u16) -> usize {
        let table = ((addr >> 10) & 0x03) as u8;
        self.current_mirroring().physical_bank(table) * NAMETABLE_SIZE
            + (usize::from(addr) & (NAMETABLE_SIZE - 1))
    }
}

impl Mapper for KaiserKs7057 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::NONE
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        addr < 0x6000
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x6000..=0x9FFF => {
                let count = self.prg_rom.len() / PRG_BANK_2K;
                let bank = usize::from(self.banks[Self::slot(addr)]) % count;
                self.prg_rom[bank * PRG_BANK_2K + (usize::from(addr) & (PRG_BANK_2K - 1))]
            }
            0xA000..=0xBFFF => self.prg_rom[FIXED_A000 + usize::from(addr - 0xA000)],
            0xC000..=0xFFFF => self.prg_rom[FIXED_C000 + usize::from(addr - 0xC000)],
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            0x8000..=0x9FFF => self.horizontal = value & 0x01 != 0,
            0xB000..=0xEFFF => {
                let reg = usize::from((((addr >> 12) - 0xB) << 1) | ((addr >> 1) & 1));
                let bank = &mut self.banks[reg];
                *bank = if addr & 1 == 0 {
                    (*bank & 0xF0) | (value & 0x0F)
                } else {
                    (*bank & 0x0F) | (value << 4)
                };
            }
            _ => {}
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
        if self.horizontal {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        }
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 302,
            name: "Kaiser KS7057 (302)".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        for (i, r) in self.banks.iter().enumerate() {
            info.prg_banks
                .push((format!("banks{i}"), format!("{r:#04x}")));
        }
        info.extra
            .push(("horizontal".into(), format!("{}", self.horizontal)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(STATE_HEAD + self.vram.len() + self.chr_ram.len());
        out.push(SAVE_STATE_VERSION);
        out.extend_from_slice(&self.banks);
        out.push(u8::from(self.horizontal));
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
        if data[9] > 1 {
            return Err(MapperError::Invalid(format!(
                "mapper 302 register state {:02x?} is not one the board holds",
                &data[1..STATE_HEAD]
            )));
        }
        self.banks.copy_from_slice(&data[1..9]);
        self.horizontal = data[9] != 0;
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

    fn board() -> KaiserKs7057 {
        KaiserKs7057::new(banked(128 * 1024, PRG_BANK_2K), &[]).unwrap()
    }

    /// The page's register-to-window table, each bank written as two nibbles.
    #[test]
    fn m302_register_table() {
        let table = [
            (0xB000u16, 0x8000u16),
            (0xB002, 0x8800),
            (0xC000, 0x9000),
            (0xC002, 0x9800),
            (0xD000, 0x6000),
            (0xD002, 0x6800),
            (0xE000, 0x7000),
            (0xE002, 0x7800),
        ];
        let mut m = board();
        for (i, (reg, _)) in table.into_iter().enumerate() {
            let bank = 0x21 + i as u8;
            m.cpu_write(reg, bank);
            m.cpu_write(reg | 1, bank >> 4);
        }
        for (i, (_, window)) in table.into_iter().enumerate() {
            assert_eq!(m.cpu_read(window), 0x21 + i as u8, "{window:#06x}");
        }
        m.cpu_write(0xBFFC, 0x0F);
        assert_eq!(m.cpu_read(0x8000), 0x2F, "mask $F003: the low nibble only");
    }

    #[test]
    fn m302_fixed_banks_and_mirroring() {
        let mut m = board();
        assert_eq!(m.cpu_read(0xA000), 0x0D * 4);
        assert_eq!(m.cpu_read(0xC000), 7 * 8);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        m.cpu_write(0x9FFF, 1);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        m.cpu_write(0xA000, 0);
        m.cpu_write(0xF000, 0);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
    }

    #[test]
    fn m302_refuses_bad_images() {
        assert!(KaiserKs7057::new(banked(0x1_E000, 0x800), &[]).is_err());
        assert!(KaiserKs7057::new(banked(0x2_0000, 0x800), &[0; 0x2000]).is_err());
    }

    #[test]
    fn m302_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0xD000, 9);
        m.cpu_write(0x8000, 1);
        m.ppu_write(0x0007, 0x42);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0x6000), 9);
        assert_eq!(m2.ppu_read(0x0007), 0x42);
        assert_eq!(m2.current_mirroring(), Mirroring::Horizontal);
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m2.load_state(&bad).is_err(), "another version");
        assert!(m2.load_state(&blob[..blob.len() - 1]).is_err(), "short");
        let mut bad = blob.clone();
        bad[9] = 2;
        let before = m2.save_state();
        assert!(
            m2.load_state(&bad).is_err(),
            "a value the latch cannot hold"
        );
        assert_eq!(m2.save_state(), before, "a refused state changes nothing");
    }
}
