// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 236: Realtec's 8031 / 8155 / 8099 multicart boards with CHR-ROM and
//! 8106 with CHR-RAM (UNIF BMC-70in1 and BMC-70in1B) (v3.8.0).
//!
//! Written from the vendored `NESdev` page `INES_Mapper_236` (local mirror
//! of 2026-06-15); no reference-emulator source was read.
//! Two address latches; the data bus is not used.
//!
//! ```text
//!   CHR-ROM variant (128 KiB PRG + 64 KiB CHR, twice that on the 8099)
//!     $8000-$BFFF  A~[10.. .... ..M. CCCC]  CCCC CHR A16..A13
//!     $C000-$FFFF  A~[11.. .... ..SS PPPP]  PPPP PRG A17..A14
//!
//!   CHR-RAM variant (512 KiB PRG + 8 KiB CHR-RAM)
//!     $8000-$BFFF  A~[10.. .... ..M. .PPP]  PPP PRG A19..A17
//!     $C000-$FFFF  A~[11.. .... ..SS .PPP]  PPP PRG A16..A14
//!
//!   M   0 = vertical, 1 = horizontal mirroring
//!   SS  0  UNROM: PRG A16..A14 = 111 when CPU A14 = 1
//!       1  as 0, and PRG A3..A0 = the solder pad value
//!       2  NROM-256: PRG A14 = CPU A14
//!       3  NROM-128
//! ```
//!
//! The variant is chosen by whether the image has CHR-ROM, which is how the page
//! tells the PCBs apart.
//!
//! Choices the page does not make:
//!
//! - **The solder pads read 0.** They select "one of sixteen displayed game
//!   counts"; no header field carries them.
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
/// The four solder pads, read on PRG A3-A0 in mode 1.
const SOLDER_PADS: u16 = 0;
const NAMETABLE_SIZE: usize = 0x0400;
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and registers, before the RAM blocks.
const STATE_HEAD: usize = 3;

/// Mapper 236 (Realtec 8031 / 8155 / 8099, and 8106 with CHR-RAM).
pub struct Realtec8031 {
    prg_rom: Box<[u8]>,
    /// CHR-ROM, or 8 KiB of CHR-RAM when the image has none.
    chr: Box<[u8]>,
    chr_is_ram: bool,
    vram: Box<[u8]>,
    /// A7-A0 of the last write to `$8000-$BFFF`, masked to `M` and `CCCC`.
    low: u8,
    /// A5-A0 of the last write to `$C000-$FFFF`: `SS PPPP`.
    high: u8,
}

impl Realtec8031 {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a non-zero multiple of 16 KiB
    /// or CHR-ROM is not a multiple of 8 KiB.
    pub fn new(prg_rom: Box<[u8]>, chr_rom: Box<[u8]>) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_16K) {
            return Err(MapperError::Invalid(format!(
                "mapper 236 PRG-ROM size {} is not a non-zero multiple of 16 KiB",
                prg_rom.len()
            )));
        }
        if !chr_rom.len().is_multiple_of(CHR_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 236 CHR-ROM size {} is not a multiple of 8 KiB",
                chr_rom.len()
            )));
        }
        let chr_is_ram = chr_rom.is_empty();
        Ok(Self {
            prg_rom,
            chr: if chr_is_ram {
                vec![0u8; CHR_BANK_8K].into_boxed_slice()
            } else {
                chr_rom
            },
            chr_is_ram,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            low: 0,
            high: 0,
        })
    }

    /// The 16 KiB PRG bank for `addr`, before wrapping to the image.
    fn prg_bank(&self, addr: u16) -> usize {
        let bank = if self.chr_is_ram {
            ((self.low & 0x07) << 3) | (self.high & 0x07)
        } else {
            self.high & 0x0F
        };
        let a14 = u8::from(addr & 0x4000 != 0);
        usize::from(match self.high >> 4 {
            0 | 1 => bank | (0x07 * a14),
            2 => (bank & !1) | a14,
            _ => bank,
        })
    }

    /// The 8 KiB CHR-ROM bank; the CHR-RAM variant has only one.
    fn chr_bank(&self) -> usize {
        if self.chr_is_ram {
            0
        } else {
            usize::from(self.low & 0x0F)
        }
    }

    fn chr_offset(&self, addr: u16) -> usize {
        let count = self.chr.len() / CHR_BANK_8K;
        (self.chr_bank() % count) * CHR_BANK_8K + (usize::from(addr) & (CHR_BANK_8K - 1))
    }

    fn nametable_offset(&self, addr: u16) -> usize {
        let table = ((addr >> 10) & 0x03) as u8;
        self.current_mirroring().physical_bank(table) * NAMETABLE_SIZE
            + (usize::from(addr) & (NAMETABLE_SIZE - 1))
    }
}

impl Mapper for Realtec8031 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr, !self.chr_is_ram)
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
        let bank = self.prg_bank(addr) % (self.prg_rom.len() / PRG_BANK_16K);
        let addr = if self.high >> 4 == 1 {
            (addr & !0x0F) | SOLDER_PADS
        } else {
            addr
        };
        self.prg_rom[bank * PRG_BANK_16K + (usize::from(addr) & (PRG_BANK_16K - 1))]
    }

    fn cpu_write(&mut self, addr: u16, _value: u8) {
        match addr & 0xC000 {
            0x8000 => self.low = (addr & 0x2F) as u8,
            0xC000 => self.high = (addr & 0x3F) as u8,
            _ => {}
        }
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        self.ppu_peek(addr)
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => self.chr[self.chr_offset(addr)],
            0x2000..=0x3EFF => self.vram[self.nametable_offset(addr)],
            _ => 0,
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF if self.chr_is_ram => {
                let off = self.chr_offset(addr);
                self.chr[off] = value;
            }
            0x2000..=0x3EFF => {
                let off = self.nametable_offset(addr);
                self.vram[off] = value;
            }
            _ => {}
        }
    }

    fn chr_phys(&self, addr: u16) -> Option<u32> {
        if self.chr_is_ram {
            return None;
        }
        u32::try_from(self.chr_offset(addr)).ok()
    }

    fn current_mirroring(&self) -> Mirroring {
        if self.low & 0x20 != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        }
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 236,
            name: "Realtec 8031/8155/8106 (236)".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        info.prg_banks
            .push(("low".into(), format!("{:#04x}", self.low)));
        info.prg_banks
            .push(("high".into(), format!("{:#04x}", self.high)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(STATE_HEAD + self.vram.len() + self.chr_ram_len());
        out.push(SAVE_STATE_VERSION);
        out.push(self.low);
        out.push(self.high);
        out.extend_from_slice(&self.vram);
        if self.chr_is_ram {
            out.extend_from_slice(&self.chr);
        }
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let expected = STATE_HEAD + self.vram.len() + self.chr_ram_len();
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
        if data[1] & !0x2F != 0 || data[2] & !0x3F != 0 {
            return Err(MapperError::Invalid(format!(
                "mapper 236 register state {:02x?} is not one the board holds",
                &data[1..STATE_HEAD]
            )));
        }
        self.low = data[1];
        self.high = data[2];
        let mut rest = &data[STATE_HEAD..];
        let (head, tail) = rest.split_at(self.vram.len());
        self.vram.copy_from_slice(head);
        rest = tail;
        if self.chr_is_ram {
            self.chr.copy_from_slice(rest);
        }
        Ok(())
    }
}

impl Realtec8031 {
    /// Bytes of CHR-RAM in the save state: none on a CHR-ROM image.
    fn chr_ram_len(&self) -> usize {
        if self.chr_is_ram { self.chr.len() } else { 0 }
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

    fn board() -> Realtec8031 {
        Realtec8031::new(
            banked(256 * 1024, PRG_BANK_16K),
            banked(128 * 1024, CHR_BANK_8K),
        )
        .unwrap()
    }

    fn ram_board() -> Realtec8031 {
        Realtec8031::new(banked(512 * 1024, PRG_BANK_16K), Box::new([])).unwrap()
    }

    fn prg(m: &mut Realtec8031) -> (u8, u8) {
        (m.cpu_read(0x8000), m.cpu_read(0xC000))
    }

    /// The CHR-ROM variant: PRG A17..A14 in the upper latch, four modes.
    #[test]
    fn m236_chr_rom_variant_prg_modes() {
        let mut m = board();
        assert_eq!(prg(&mut m), (0, 7), "power-on: UNROM, bank 0");
        m.cpu_write(0xC00A, 0xFF);
        assert_eq!(prg(&mut m), (10, 15), "only A16..A14 are forced");
        m.cpu_write(0xC02B, 0);
        assert_eq!(prg(&mut m), (10, 11), "NROM-256");
        m.cpu_write(0xC03B, 0);
        assert_eq!(prg(&mut m), (11, 11), "NROM-128");
    }

    /// Mode 1 reads the solder pad value on PRG A3-A0.
    #[test]
    fn m236_mode_1_reads_the_solder_pads() {
        let mut rom = vec![0u8; 8 * PRG_BANK_16K];
        rom[0x1230] = 0xAA;
        rom[0x1235] = 0x55;
        let mut m = Realtec8031::new(rom.into_boxed_slice(), Box::new([])).unwrap();
        assert_eq!(m.cpu_read(0x9235), 0x55);
        m.cpu_write(0xC010, 0);
        assert_eq!(m.cpu_read(0x9235), 0xAA, "pads 0: A3-A0 = 0");
    }

    /// The lower latch: CHR A16..A13 and the mirroring bit.
    #[test]
    fn m236_chr_bank_and_mirroring() {
        let mut m = board();
        m.cpu_write(0x800D, 0);
        assert_eq!(m.ppu_read(0x0000), 13);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        m.cpu_write(0xBFE1, 0);
        assert_eq!(m.ppu_read(0x0000), 1);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        m.ppu_write(0x0000, 0x99);
        assert_eq!(m.ppu_read(0x0000), 1, "CHR-ROM is not writable");
    }

    /// The CHR-RAM variant: the lower latch carries PRG A19..A17 instead.
    #[test]
    fn m236_chr_ram_variant_outer_bank() {
        let mut m = ram_board();
        m.cpu_write(0x8003, 0);
        m.cpu_write(0xC00A, 0);
        assert_eq!(prg(&mut m), (3 * 8 + 2, 3 * 8 + 7), "A3 is not a bank bit");
        m.ppu_write(0x0000, 0x99);
        assert_eq!(m.ppu_read(0x0000), 0x99);
        assert_eq!(m.chr_phys(0), None);
    }

    #[test]
    fn m236_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0x8025, 0);
        m.cpu_write(0xC03B, 0);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(prg(&mut m2), (11, 11));
        assert_eq!(m2.ppu_read(0x0000), 5);
        assert_eq!(m2.current_mirroring(), Mirroring::Horizontal);
        let mut r = ram_board();
        r.ppu_write(0x1234, 0x42);
        let mut r2 = ram_board();
        r2.load_state(&r.save_state()).unwrap();
        assert_eq!(r2.ppu_read(0x1234), 0x42, "CHR-RAM is in the state");
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m2.load_state(&bad).is_err(), "another version");
        assert!(m2.load_state(&blob[..blob.len() - 1]).is_err(), "short");
        let before = m2.save_state();
        // 0x10 is the undecoded A4 of the `$8000` latch, below its largest
        // value, 0x2F.
        for (byte, value) in [(1, 0x10), (2, 0x40)] {
            let mut bad = blob.clone();
            bad[byte] = value;
            assert!(
                m2.load_state(&bad).is_err(),
                "byte {byte} = {value:#04x}: a value the latch cannot hold"
            );
            assert_eq!(m2.save_state(), before, "a refused state changes nothing");
        }
    }
}
