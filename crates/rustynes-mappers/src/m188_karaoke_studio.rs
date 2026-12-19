// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 188: the Karaoke Studio board, with a microphone and a socket for
//! an expansion ROM (v3.8.0).
//!
//! Written from the vendored `NESdev` page `INES_Mapper_188` (local mirror of 2026-06-15);
//! no reference-emulator source was read.
//!
//! ```text
//!   $8000-$FFFF write (bus conflicts)  D~[.LXR BBBB]
//!     BBBB  16 KiB bank at $8000-$BFFF;  R  0: expansion ROM, 1: internal ROM
//!     X     0: vertical mirroring, 1: horizontal;  L  "present but unused"
//!   $6000-$7FFF read  D~[.... .MBA]  A and B: 0 while pressed;  M: microphone
//! ```
//!
//! "The bank from $C000-$FFFF is fixed to the last bank of the internal ROM."
//!
//! **Images.** "The 256 KiB iNES dumps under this mapper are actually the 128KiB
//! internal ROM followed by a 128KiB expansion ROM." Any other size is the internal
//! ROM alone. With nothing in the socket `$8000-$BFFF` floats while R is 0, as the page
//! asks ("Properly implementing open bus is more accurate").
//!
//! Choices the page does not make:
//!
//! - **The microphone is silent and its buttons are up**, so `$6000-$7FFF` reads
//!   `011` on D2-D0 and floats on the rest. There is no input device for them, so
//!   nothing that needs the microphone can be reached.
//! - **Power-on and reset.** The latch powers on at 0 and a console reset keeps it.
//!
//! `BestEffort` (ADR 0011): written from the page, booted on local dumps only
//! (`docs/mappers.md`), with no accuracy gate behind it.

#![allow(clippy::cast_possible_truncation)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_16K: usize = 0x4000;
const CHR_BANK_8K: usize = 0x2000;
/// The internal ROM in a dump that also holds an expansion ROM.
const INTERNAL_128K: usize = 0x2_0000;
/// The latch's connected bits; L is "present but unused".
const LATCH_MASK: u8 = 0x3F;
/// Both buttons up and a silent microphone.
const MIC_IDLE: u8 = 0x03;
const NAMETABLE_SIZE: usize = 0x0400;
const SAVE_STATE_VERSION: u8 = 1;
/// Register bytes in the save state, after the version byte.
const STATE_REGS: usize = 1;

/// Mapper 188 (Karaoke Studio).
pub struct KaraokeStudio188 {
    prg_rom: Box<[u8]>,
    /// The pattern tables, not banked.
    chr_ram: Box<[u8]>,
    vram: Box<[u8]>,
    /// `[.XR BBBB]`.
    latch: u8,
}

impl KaraokeStudio188 {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a non-zero multiple of 16 KiB or
    /// the image carries CHR-ROM.
    pub fn new(prg_rom: Box<[u8]>, chr_rom: &[u8]) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_16K) {
            return Err(MapperError::Invalid(format!(
                "mapper 188 PRG-ROM size {} is not a non-zero multiple of 16 KiB",
                prg_rom.len()
            )));
        }
        if !chr_rom.is_empty() {
            return Err(MapperError::Invalid(format!(
                "mapper 188 is a CHR-RAM board; the image carries {} bytes of CHR-ROM",
                chr_rom.len()
            )));
        }
        Ok(Self {
            prg_rom,
            chr_ram: vec![0u8; CHR_BANK_8K].into_boxed_slice(),
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            latch: 0,
        })
    }

    fn chr_offset(&self, addr: u16) -> usize {
        usize::from(addr) & (self.chr_ram.len() - 1)
    }

    /// Bytes of internal ROM at the start of the image.
    fn internal_len(&self) -> usize {
        if self.prg_rom.len() == 2 * INTERNAL_128K {
            INTERNAL_128K
        } else {
            self.prg_rom.len()
        }
    }

    /// The image offset for `addr` (`$8000-$FFFF`), or `None` for the empty
    /// socket.
    fn prg_offset(&self, addr: u16) -> Option<usize> {
        let internal = self.internal_len();
        let within = usize::from(addr) & (PRG_BANK_16K - 1);
        if addr & 0x4000 != 0 {
            return Some(internal - PRG_BANK_16K + within);
        }
        let bank = usize::from(self.latch & 0x0F) * PRG_BANK_16K;
        if self.latch & 0x10 != 0 {
            return Some(bank % internal + within);
        }
        let expansion = self.prg_rom.len() - internal;
        (expansion != 0).then(|| internal + bank % expansion + within)
    }

    fn nametable_offset(&self, addr: u16) -> usize {
        let table = ((addr >> 10) & 0x03) as u8;
        self.current_mirroring().physical_bank(table) * NAMETABLE_SIZE
            + (usize::from(addr) & (NAMETABLE_SIZE - 1))
    }

    /// The registers as the save state holds them.
    const fn registers(&self) -> [u8; STATE_REGS] {
        [self.latch]
    }

    const fn registers_valid(r: &[u8]) -> bool {
        r[0] & !LATCH_MASK == 0
    }

    const fn set_registers(&mut self, r: &[u8]) {
        self.latch = r[0];
    }
}

impl Mapper for KaraokeStudio188 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::NONE
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        match addr {
            0x6000..=0x7FFF => false,
            0x8000..=0xFFFF => self.prg_offset(addr).is_none(),
            _ => true,
        }
    }

    /// The empty expansion socket.
    fn may_unmap_prg_rom(&self) -> bool {
        true
    }

    /// The microphone port drives D2-D0.
    fn cpu_read_driven_mask(&self, addr: u16) -> u8 {
        if (0x6000..0x8000).contains(&addr) {
            0x07
        } else {
            0xFF
        }
    }

    fn may_drive_partial_prg(&self) -> bool {
        true
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x6000..=0x7FFF => MIC_IDLE,
            0x8000..=0xFFFF => self.prg_offset(addr).map_or(0, |at| self.prg_rom[at]),
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        if addr >= 0x8000 {
            // With the socket empty nothing fights the CPU.
            let rom = self.prg_offset(addr).map_or(0xFF, |at| self.prg_rom[at]);
            self.latch = value & rom & LATCH_MASK;
        }
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        self.ppu_peek(addr)
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => self.chr_ram[self.chr_offset(addr)],
            0x2000..=0x3EFF => self.vram[self.nametable_offset(addr)],
            _ => 0,
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => {
                let off = self.chr_offset(addr);
                self.chr_ram[off] = value;
            }
            0x2000..=0x3EFF => {
                let off = self.nametable_offset(addr);
                self.vram[off] = value;
            }
            _ => {}
        }
    }

    fn current_mirroring(&self) -> Mirroring {
        if self.latch & 0x20 == 0 {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        }
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 188,
            name: "Karaoke Studio (188)".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        info.prg_banks
            .push(("latch".into(), format!("{:#04x}", self.latch)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = vec![SAVE_STATE_VERSION];
        out.extend_from_slice(&self.registers());
        out.extend_from_slice(&self.vram);
        out.extend_from_slice(&self.chr_ram);
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let expected = 1 + STATE_REGS + self.vram.len() + self.chr_ram.len();
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        let (regs, mut rest) = data[1..].split_at(STATE_REGS);
        // Checked before the first assignment, so a refused state leaves the
        // board as it was.
        if !Self::registers_valid(regs) {
            return Err(MapperError::Invalid(format!(
                "mapper 188 register state {regs:02x?} is not one the board holds"
            )));
        }
        self.set_registers(regs);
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
            bank[1] = (i >> 8) as u8;
        }
        v.into_boxed_slice()
    }

    /// Banks open with their index; the rest is `$FF`, so a write there has no
    /// conflict.
    fn image(len: usize) -> Box<[u8]> {
        let mut v = banked(len, PRG_BANK_16K);
        for bank in v.chunks_mut(PRG_BANK_16K) {
            bank[2..].fill(0xFF);
        }
        v
    }

    fn board() -> KaraokeStudio188 {
        KaraokeStudio188::new(image(256 * 1024), &[]).unwrap()
    }

    /// R picks the ROM; `$C000` is the internal ROM's last bank, not the image's.
    #[test]
    fn m188_internal_and_expansion() {
        let mut m = board();
        assert_eq!(m.cpu_read(0xC000), 7);
        for bank in 0..8u8 {
            m.cpu_write(0x8002, 0x10 | bank);
            assert_eq!(m.cpu_read(0x8000), bank);
            m.cpu_write(0x8002, bank);
            assert_eq!(m.cpu_read(0x8000), 8 + bank);
            assert_eq!(m.cpu_read(0xC000), 7);
        }
    }

    /// With no expansion ROM the window floats and a write has no conflict.
    #[test]
    fn m188_empty_socket() {
        let mut m = KaraokeStudio188::new(image(128 * 1024), &[]).unwrap();
        assert!(m.cpu_read_unmapped(0x8000) && !m.cpu_read_unmapped(0xC000));
        m.cpu_write(0x8000, 0x13);
        assert!(!m.cpu_read_unmapped(0x8000));
        assert_eq!(m.cpu_read(0x8000), 3);
        assert!(m.may_unmap_prg_rom());
    }

    /// The ROM byte under the write ANDs with it.
    #[test]
    fn m188_bus_conflict() {
        let mut m = board();
        m.cpu_write(0xC000, 0x15); // the ROM holds 7 there
        assert_eq!(m.latch, 0x05);
    }

    #[test]
    fn m188_mirroring_and_microphone() {
        let mut m = board();
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        m.cpu_write(0xC002, 0x20);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        for a in [0x6000u16, 0x7FFF] {
            assert!(!m.cpu_read_unmapped(a));
            assert_eq!((m.cpu_read(a), m.cpu_read_driven_mask(a)), (3, 7));
        }
        assert!(m.cpu_read_unmapped(0x5FFF));
        assert!(KaraokeStudio188::new(image(0x8000), &[0; 8]).is_err());
    }

    #[test]
    fn m188_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0xC002, 0x14);
        m.ppu_write(0x0007, 0x33);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!((m2.cpu_read(0x8000), m2.ppu_read(0x0007)), (4, 0x33));
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut m3 = board();
        let before = m3.save_state();
        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m3.load_state(&bad).is_err(), "another version");
        assert!(m3.load_state(&blob[..blob.len() - 1]).is_err(), "short");
        let mut bad = blob.clone();
        bad[1] = 0x40;
        assert!(
            m3.load_state(&bad).is_err(),
            "a value the register cannot hold"
        );
        assert_eq!(m3.save_state(), before, "a refused state changes nothing");
    }
}
