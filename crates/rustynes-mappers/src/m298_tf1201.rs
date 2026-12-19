// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 298: the UNL-TF1201 board, a VRC4 clone with a different IRQ
//! acknowledge (v3.8.0).
//!
//! Written from the vendored `NESdev` page `NES_2.0_Mapper_298` and its `VRC2_and_VRC4`
//! (local mirror of 2026-06-15); no reference-emulator source was read. The chip is
//! the project's own [`Vrc4`].
//!
//! It is wired as a `VRC4b` ("CPU 0x02s to VRC4 A0, CPU 0x01s to VRC4 A1"), and "the
//! only difference is that register $F003 is implemented differently than on the
//! original ASIC: writing to $F003 only acknowledges a pending IRQ, but it does not
//! move the 'A' control bit to the 'E' control bit". The game "writes to $F003
//! immediately after enabling the IRQ by writing $02 to $F002", which on a real VRC4
//! would turn the IRQ straight off again.
//!
//! The page also says that one level "will shake greatly on real hardware, and
//! therefore is not an emulation fault".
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

/// Mapper 298 (UNL-TF1201).
pub struct Tf1201 {
    inner: Vrc4,
}

impl Tf1201 {
    /// Construct the board around a VRC4 wired as `VRC4b`.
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
            inner: Vrc4::new(prg_rom, chr_rom, 25, 1, mirroring)?,
        })
    }
}

impl Mapper for Tf1201 {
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
        match addr & 0xF003 {
            // Acknowledge only: E keeps its value.
            0xF003 => self.inner.acknowledge_irq_only(),
            _ if addr >= 0x8000 => self.inner.cpu_write(addr, value),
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
        info.mapper_id = 298;
        info.name = "UNL-TF1201 (298)".into();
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

    fn board() -> Tf1201 {
        Tf1201::new(
            banked(128 * 1024, 0x2000),
            banked(128 * 1024, 0x0400),
            Mirroring::Vertical,
        )
        .unwrap()
    }

    /// `VRC4b`: CPU A1 is the chip's A0 (high nibble), CPU A0 its A1 (next slot).
    #[test]
    fn m298_wiring_is_vrc4b() {
        let mut m = board();
        m.cpu_write(0xB000, 0x05);
        m.cpu_write(0xB002, 0x01);
        m.cpu_write(0xB001, 0x07);
        assert_eq!(m.ppu_read(0x0000), 0x15);
        assert_eq!(m.ppu_read(0x0400), 0x07);
        m.cpu_write(0x8000, 9);
        assert_eq!((m.cpu_read(0x8000), m.cpu_read(0xE000)), (9, 15));
        m.cpu_write(0x9000, 1);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        assert!(m.cpu_read_unmapped(0x6000) && m.sram().is_empty());
    }

    /// `$F003` right after the enable leaves the counter running, and clears a
    /// pending IRQ without turning the next one off.
    #[test]
    fn m298_f003_only_acknowledges() {
        let mut m = board();
        m.cpu_write(0xF000, 0x0E);
        m.cpu_write(0xF002, 0x0F);
        m.cpu_write(0xF001, 0x06); // E and cycle mode, A clear
        m.cpu_write(0xF003, 0);
        for round in 0..2 {
            assert!(!m.irq_pending());
            for _ in 0..2 {
                m.notify_cpu_cycle();
            }
            assert!(m.irq_pending(), "round {round}");
            m.cpu_write(0xF003, 0);
        }
        m.cpu_write(0xF001, 0);
        for _ in 0..4 {
            m.notify_cpu_cycle();
        }
        assert!(!m.irq_pending(), "E clear still stops it");
    }

    #[test]
    fn m298_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0x8000, 6);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0x8000), 6);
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
