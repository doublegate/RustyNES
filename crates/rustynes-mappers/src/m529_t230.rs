// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 529: the T-230, YY0807 and J-2148 boards, a VRC4 clone with a 16 KiB
//! PRG switch and a serial EEPROM (v3.8.0).
//!
//! Written from the vendored `NESdev` page `NES_2.0_Mapper_529` and its `VRC2_and_VRC4`
//! (local mirror of 2026-06-15); no reference-emulator source was read. The chip is
//! the project's own [`Vrc4`].
//!
//! "It's a VRC4 clone (A2/A3, `VRC4e`) connected such that the $800x register has no
//! effect, and the $A00x register selects a 16 KiB PRG-ROM bank, similar to the
//! games' original Bandai mappers": that bank is at `$8000-$BFFF`, and
//! `$C000-$FFFF` is the last 16 KiB, which is the Bandai boards' layout.
//!
//! ```text
//!   $5000 read  (mask $F000)  D~[.... ...D]  data out of the EEPROM
//!   $8800 write (mask $8800)  D~[.... .ECD]  E chip select, C clock, D data in
//! ```
//!
//! The EEPROM register "overlaps with the VRC4's", so a write with A11 set reaches
//! both. The chip is a 93C56 whose `ORG` pin is unconnected, "indicating a 16-bit
//! word length" (`eeprom_93c66.rs`). Its presence "is denoted via the NES 2.0
//! header's PRG-NVRAM field"; an iNES 1.0 or UNIF image says it with the battery.
//!
//! Choices the page does not make:
//!
//! - **The save file's byte order** is high byte first, the order the chip shifts a
//!   word in.
//! - **Without an EEPROM** `$5000` is open bus. With one, D7-D1 are.
//!
//! `BestEffort` (ADR 0011): written from the page, booted on local dumps only
//! (`docs/mappers.md`), with no accuracy gate behind it.

#![allow(clippy::cast_possible_truncation)]

use crate::cartridge::Mirroring;
use crate::eeprom_93c66::{Eeprom93c66, Organisation};
use crate::m021_vrc4::Vrc4;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use crate::mmc3_boards::mirror_bank;
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_16K: usize = 0x4000;
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and registers, before the VRC4's part.
const STATE_HEAD: usize = 2;

/// Mapper 529 (T-230, YY0807 and J-2148).
pub struct T230M529 {
    inner: Vrc4,
    /// `$A00x`: the 16 KiB bank at `$8000`.
    prg_bank: u8,
    /// The serial EEPROM, where the header declares one.
    eeprom: Option<Eeprom93c66>,
}

impl T230M529 {
    /// Construct the board around a VRC4 wired as `VRC4e`.
    ///
    /// # Errors
    ///
    /// As [`Vrc4::new`]: PRG a non-zero multiple of 8 KiB, CHR-ROM a multiple
    /// of 1 KiB.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mirroring: Mirroring,
        eeprom: bool,
    ) -> Result<Self, MapperError> {
        Ok(Self {
            inner: Vrc4::new(prg_rom, chr_rom, 23, 2, mirroring)?,
            prg_bank: 0,
            eeprom: eeprom.then(|| Eeprom93c66::with_organisation(Organisation::X16Of93c56)),
        })
    }

    /// The 16 KiB bank fixed at `$C000`.
    fn last_prg_bank(&self) -> usize {
        self.inner.prg_rom().len().div_ceil(PRG_BANK_16K) - 1
    }
}

impl Mapper for T230M529 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        self.inner.debug_prg_rom_mut()
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        self.inner.debug_chr_rom_mut()
    }

    fn caps(&self) -> MapperCaps {
        self.inner.caps()
    }

    fn save_data(&self) -> &[u8] {
        self.eeprom.as_ref().map_or(&[], Eeprom93c66::data)
    }

    fn save_data_mut(&mut self) -> &mut [u8] {
        self.eeprom.as_mut().map_or(&mut [], Eeprom93c66::data_mut)
    }

    /// A never-saved EEPROM is erased: every bit 1.
    fn clear_save_data(&mut self) {
        self.save_data_mut().fill(0xFF);
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        addr < 0x8000 && !(self.eeprom.is_some() && addr & 0xF000 == 0x5000)
    }

    /// The EEPROM drives D0 alone.
    fn cpu_read_driven_mask(&self, addr: u16) -> u8 {
        if addr < 0x8000 { 0x01 } else { 0xFF }
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        if addr < 0x8000 {
            let chip = self.eeprom.as_ref();
            return chip.map_or(0, |c| u8::from(c.data_out()));
        }
        let prg = self.inner.prg_rom();
        let bank = if addr & 0x4000 == 0 {
            let count = prg.len().div_ceil(PRG_BANK_16K);
            mirror_bank(usize::from(self.prg_bank), count)
        } else {
            self.last_prg_bank()
        };
        prg[(bank * PRG_BANK_16K + usize::from(addr & 0x3FFF)) % prg.len()]
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        if addr < 0x8000 {
            return;
        }
        if addr & 0x0800 != 0
            && let Some(chip) = self.eeprom.as_mut()
        {
            chip.set_lines(value & 0x04 != 0, value & 0x02 != 0, value & 0x01 != 0);
        }
        match addr & 0xF000 {
            0x8000 => {}
            0xA000 => self.prg_bank = value & 0x1F,
            _ => self.inner.cpu_write(addr, value),
        }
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
        info.mapper_id = 529;
        info.name = "UNL-T-230 (529)".into();
        // The VRC4's own PRG registers drive nothing on this board.
        info.prg_banks = vec![
            ("$8000".into(), format!("{:#04x}", self.prg_bank)),
            ("$C000".into(), format!("{:#04x}", self.last_prg_bank())),
        ];
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = vec![SAVE_STATE_VERSION];
        out.extend_from_slice(&[self.prg_bank]);
        if let Some(chip) = &self.eeprom {
            chip.save_state(&mut out);
        }
        out.extend_from_slice(&self.inner.save_state());
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let chip_len = self.eeprom.as_ref().map_or(0, Eeprom93c66::state_len);
        let fixed = STATE_HEAD + chip_len;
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
        if data[1] & !0x1F != 0 {
            return Err(MapperError::Invalid(format!(
                "mapper 529 register state {:02x?} is not one the board holds",
                &data[1..STATE_HEAD]
            )));
        }
        let chip = if self.eeprom.is_some() {
            let chip = Eeprom93c66::from_state(Organisation::X16Of93c56, &data[STATE_HEAD..fixed]);
            if chip.is_none() {
                return Err(MapperError::Invalid(
                    "mapper 529: the 93C56 state is not one the chip can reach".into(),
                ));
            }
            chip
        } else {
            None
        };
        // The VRC4 checks its whole part before it writes anything.
        self.inner.load_state(&data[fixed..])?;
        self.prg_bank = data[1];
        self.eeprom = chip;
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

    fn board() -> T230M529 {
        T230M529::new(
            banked(256 * 1024, PRG_BANK_16K),
            Box::new([]),
            Mirroring::Vertical,
            true,
        )
        .unwrap()
    }

    /// Shift `n` bits of `value`, MSB first, into the EEPROM through `$FFFx`.
    fn shift(m: &mut T230M529, value: u32, n: u32) {
        for i in (0..n).rev() {
            let d = ((value >> i) & 1) as u8;
            m.cpu_write(0xFFF0, 4 | d);
            m.cpu_write(0xFFF0, 6 | d);
        }
    }

    fn select(m: &mut T230M529) {
        m.cpu_write(0xFFF0, 0);
        m.cpu_write(0xFFF0, 4);
    }

    /// `$A00x` is a 16 KiB bank, `$800x` nothing, and `$C000` the last bank.
    #[test]
    fn m529_prg() {
        let mut m = board();
        m.cpu_write(0x8000, 3);
        assert_eq!((m.cpu_read(0x8000), m.cpu_read(0xC000)), (0, 15));
        m.cpu_write(0xA00C, 9);
        assert_eq!((m.cpu_read(0x8000), m.cpu_read(0xC000)), (9, 15));
    }

    /// The `VRC4e` wiring still banks CHR, here the 8 KiB of CHR-RAM.
    #[test]
    fn m529_chr_is_the_vrc4s() {
        let mut m = board();
        m.ppu_write(0x0000, 0xAB);
        m.cpu_write(0xB008, 0);
        assert_eq!(m.ppu_read(0x0400), 0xAB, "slot 1 on bank 0");
        m.cpu_write(0x9000, 1);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
    }

    /// EWEN, WRITE and READ of a 16-bit word through the two registers.
    #[test]
    fn m529_eeprom_words() {
        let mut m = board();
        select(&mut m);
        shift(&mut m, 0b100 << 8 | 0xC0, 11);
        select(&mut m);
        shift(&mut m, 0b101 << 8 | 3, 11);
        shift(&mut m, 0xBEEF, 16);
        assert_eq!(&m.save_data()[6..8], &[0xBE, 0xEF], "word 3");
        select(&mut m);
        shift(&mut m, 0b110 << 8 | 3, 11);
        assert_eq!(m.cpu_read(0x5FFF) & 1, 0, "the dummy bit");
        let mut word = 0u16;
        for _ in 0..16 {
            m.cpu_write(0xFFF0, 4);
            m.cpu_write(0xFFF0, 6);
            word = word << 1 | u16::from(m.cpu_read(0x5000) & 1);
        }
        assert_eq!(word, 0xBEEF);
        assert_eq!(m.cpu_read_driven_mask(0x5000), 1);
        assert!(!m.cpu_read_unmapped(0x5000) && m.cpu_read_unmapped(0x6000));
    }

    /// An A11 = 0 write is not the EEPROM's; without one `$5000` floats.
    #[test]
    fn m529_eeprom_decode() {
        let mut m = board();
        m.cpu_write(0xF000, 4);
        assert_eq!(m.eeprom.as_ref().unwrap().pins(), (false, false));
        m.cpu_write(0x8800, 4);
        assert_eq!(m.eeprom.as_ref().unwrap().pins(), (true, false));
        assert_eq!(m.save_data().len(), 256);
        let plain = T230M529::new(
            banked(0x8000, PRG_BANK_16K),
            Box::new([]),
            Mirroring::Vertical,
            false,
        )
        .unwrap();
        assert!(plain.cpu_read_unmapped(0x5000) && plain.save_data().is_empty());
    }

    #[test]
    fn m529_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0xA000, 5);
        select(&mut m);
        shift(&mut m, 0b1_1001, 5);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0x8000), 5);
        assert_eq!(m2.eeprom.as_ref().unwrap().pins(), (true, true));
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut m3 = board();
        let before = m3.save_state();
        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m3.load_state(&bad).is_err(), "another version");
        assert!(m3.load_state(&blob[..blob.len() - 1]).is_err(), "short");
        assert!(m3.load_state(&[]).is_err(), "empty");
        let mut bad = blob.clone();
        bad[1] = 0x20;
        assert!(
            m3.load_state(&bad).is_err(),
            "a value the register cannot hold"
        );
        let mut bad = blob.clone();
        bad[STATE_HEAD + 1] = 9;
        assert!(
            m3.load_state(&bad).is_err(),
            "an EEPROM phase that does not exist"
        );
        assert_eq!(m3.save_state(), before, "a refused state changes nothing");
    }

    /// The debugger lists this board's two 16 KiB windows, not the VRC4's 8 KiB
    /// registers, which drive nothing here (PR #781 review).
    #[test]
    fn m529_debug_info_shows_the_real_prg_banks() {
        let mut m = board();
        m.cpu_write(0xA000, 9);
        assert_eq!(
            m.debug_info().prg_banks,
            [
                ("$8000".into(), "0x09".into()),
                ("$C000".into(), format!("{:#04x}", m.last_prg_bank()))
            ]
        );
        assert_eq!(m.cpu_read(0xC000), m.last_prg_bank() as u8);
    }
}
