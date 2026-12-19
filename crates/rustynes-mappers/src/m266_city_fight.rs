// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 266: the UNL-CITYFIGHT board, a VRC4 clone with crossed address lines,
//! a 32 KiB PRG switch and a 4-bit DAC (v3.8.0).
//!
//! Written from the vendored `NESdev` page `NES_2.0_Mapper_266` and its `VRC2_and_VRC4`
//! (local mirror of 2026-06-15); no reference-emulator source was read. The chip is
//! the project's own [`Vrc4`].
//!
//! CPU A3 and A2 drive the chip's register lines as on a `VRC4e`, and CPU A13 and
//! A14 reach it exchanged. So `$9xxx`, `$8xxx`, `$Exxx` and `$Fxxx` are the chip's
//! own, and its CHR registers move: the chip's `$B00x` is at `$D00x`, its `$C00x` at
//! `$A00x` and its `$D00x` at `$B00x`, as the page's table lists them. Two registers
//! hang on the chip's `/WR9003` pin, told apart by CPU A11:
//!
//! ```text
//!   $900C (mask $F80C)  D~[.... PP..]  32 KiB PRG bank, A16-A15
//!   $980C (mask $F80C)  D~[.... DDDD]  4-bit unsigned PCM
//! ```
//!
//! "VRC4's fine-grained PRG banking is replaced with a single 32 KiB bank switch",
//! so the chip's own PRG registers and its swap mode do nothing.
//!
//! Choices the page does not make:
//!
//! - **The DAC's level.** The talk page asks how the DAC is built and has no answer.
//!   A full-scale swing is given the level of one 2A03 pulse at full volume, the
//!   step that the MMC5's and the VRC6's 4-bit pulses have here. This is a guess
//!   about loudness, not about pitch or timing.
//! - **Power-on and reset.** The PRG bank and the DAC power on at 0 and a console
//!   reset keeps them.
//!
//! `BestEffort` (ADR 0011): written from the page, booted on local dumps only
//! (`docs/mappers.md`), with no accuracy gate behind it.

#![allow(clippy::cast_possible_truncation)]

use crate::cartridge::Mirroring;
use crate::m021_vrc4::Vrc4;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_32K: usize = 0x8000;
/// Mixer units per DAC step: 15 steps are one full-volume 2A03 pulse, as for
/// the VRC6's 4-bit pulses (`m024_vrc6.rs`).
#[cfg(feature = "mapper-audio")]
const DAC_STEP: i32 = 650;
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and registers, before the VRC4's part.
const STATE_HEAD: usize = 3;

/// Mapper 266 (UNL-CITYFIGHT).
pub struct CityFight266 {
    inner: Vrc4,
    /// `$900C`: the 32 KiB PRG bank.
    prg_bank: u8,
    /// `$980C`: the 4-bit PCM level.
    dac: u8,
}

impl CityFight266 {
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
    ) -> Result<Self, MapperError> {
        Ok(Self {
            inner: Vrc4::new(prg_rom, chr_rom, 23, 2, mirroring)?,
            prg_bank: 0,
            dac: 0,
        })
    }
}

impl Mapper for CityFight266 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        self.inner.debug_prg_rom_mut()
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        self.inner.debug_chr_rom_mut()
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps {
            audio: cfg!(feature = "mapper-audio"),
            ..self.inner.caps()
        }
    }

    #[cfg(feature = "mapper-audio")]
    fn mix_audio(&mut self) -> i32 {
        i32::from(self.dac) * DAC_STEP
    }

    /// The page gives the board no work RAM, so nothing answers below `$8000`.
    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        addr < 0x8000
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        if addr < 0x8000 {
            return 0;
        }
        let prg = self.inner.prg_rom();
        let at = usize::from(self.prg_bank) * PRG_BANK_32K + usize::from(addr & 0x7FFF);
        prg[at % prg.len()]
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr & 0xF80C {
            0x900C => self.prg_bank = (value >> 2) & 0x03,
            0x980C => self.dac = value & 0x0F,
            _ if addr >= 0x8000 => {
                // CPU A13 and A14 reach the chip exchanged.
                let chip = (addr & 0x9FFF) | ((addr & 0x2000) << 1) | ((addr & 0x4000) >> 1);
                self.inner.cpu_write(chip, value);
            }
            _ => {}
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
        info.mapper_id = 266;
        info.name = "UNL-CITYFIGHT (266)".into();
        info.extra
            .push(("prg_bank".into(), format!("{:#04x}", self.prg_bank)));
        info.extra
            .push(("dac".into(), format!("{:#04x}", self.dac)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = vec![SAVE_STATE_VERSION];
        out.extend_from_slice(&[self.prg_bank, self.dac]);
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
        // Checked before the first assignment, so a refused state leaves the
        // board as it was.
        if data[1] & !0x03 != 0 || data[2] & !0x0F != 0 {
            return Err(MapperError::Invalid(format!(
                "mapper 266 register state {:02x?} is not one the board holds",
                &data[1..STATE_HEAD]
            )));
        }
        // The VRC4 checks its whole part before it writes anything.
        self.inner.load_state(&data[STATE_HEAD..])?;
        self.prg_bank = data[1];
        self.dac = data[2];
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

    fn board() -> CityFight266 {
        CityFight266::new(
            banked(128 * 1024, 0x8000),
            banked(128 * 1024, 0x0400),
            Mirroring::Vertical,
        )
        .unwrap()
    }

    /// The page's CHR table: each register pair and the 1 KiB it banks.
    #[test]
    fn m266_chr_registers() {
        let mut m = board();
        for (i, reg) in [
            0xD000u16, 0xD008, 0xA000, 0xA008, 0xB000, 0xB008, 0xE000, 0xE008,
        ]
        .into_iter()
        .enumerate()
        {
            m.cpu_write(reg, i as u8);
            m.cpu_write(reg + 4, 4);
        }
        for i in 0..8u16 {
            assert_eq!(m.ppu_read(i << 10), 0x40 | i as u8);
        }
    }

    /// `$900C` banks 32 KiB; the chip's own PRG registers do not.
    #[test]
    fn m266_prg_bank() {
        let mut m = board();
        for bank in 0..4u8 {
            m.cpu_write(0x97FF, bank << 2 | 3);
            assert_eq!(m.cpu_read(0x8000), bank);
        }
        m.cpu_write(0x8000, 1);
        m.cpu_write(0xC000, 1);
        m.cpu_write(0x9008, 2);
        m.cpu_write(0x980C, 0);
        assert_eq!(m.cpu_read(0x8000), 3);
    }

    /// `$9000` is the mirroring, `$F00x` the IRQ.
    #[test]
    fn m266_mirroring_and_irq() {
        let mut m = board();
        m.cpu_write(0x9000, 1);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        m.cpu_write(0x900C, 0);
        m.cpu_write(0x980C, 2);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        m.cpu_write(0xF000, 0x0F);
        m.cpu_write(0xF004, 0x0F);
        m.cpu_write(0xF008, 0x06);
        m.notify_cpu_cycle();
        assert!(m.irq_pending());
        m.cpu_write(0xF00C, 0);
        assert!(!m.irq_pending());
    }

    /// Four bits of unsigned PCM, silent at 0 and even in its steps.
    #[cfg(feature = "mapper-audio")]
    #[test]
    fn m266_dac() {
        let mut m = board();
        assert!(m.caps().audio && m.caps().irq_source);
        assert_eq!(m.mix_audio(), 0);
        m.cpu_write(0x9FFF, 0xF1);
        let step = m.mix_audio();
        assert!(step > 0);
        m.cpu_write(0x980C, 0x0F);
        assert_eq!(m.mix_audio(), 15 * step);
        m.cpu_write(0x900C, 0x00);
        assert_eq!(m.mix_audio(), 15 * step, "the PRG register is another one");
    }

    #[test]
    fn m266_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0x900C, 0x08);
        m.cpu_write(0x980C, 0x09);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0x8000), 2);
        assert_eq!(m2.dac, 9);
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
        bad[2] = 0x10;
        assert!(
            m3.load_state(&bad).is_err(),
            "a value the register cannot hold"
        );
        assert_eq!(m3.save_state(), before, "a refused state changes nothing");
    }
}
