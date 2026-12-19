// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 314: the BMC-64in1NoRepeat multicart board (v3.8.0).
//!
//! Written from the vendored `NESdev` page `NES_2.0_Mapper_314` (local mirror
//! of 2026-06-15); no reference-emulator source was read.
//!
//! ```text
//!   $5000 (mask "probably $F003")  D~[U.M. .CC.]
//!      CC  CHR A14..A13;  M  0 = vertical, 1 = horizontal;  U  0 = UNROM, 1 = NROM
//!   $5001  D~[MpPP PPPP]
//!      PPPPPP  32 KiB PRG bank;  p  PRG A14 when M = 0
//!      M  0 = NROM-128, 1 = NROM-256
//!   $5002  D~[.... CCCC]  CHR A18..A15
//!   $8000-$FFFF  D~[.... .CCC]  16 KiB bank at $8000 in UNROM mode
//!
//!   Power-on: $5000 = $80, $5001 = $43, $5002 = $00, latch = $00
//! ```
//!
//! **Address arithmetic.** `p` is the low bit of the 16 KiB bank although it sits
//! above `PPPPPP` in the register, so that bank is `PPPPPP * 2 + p`. Power-on is
//! therefore NROM-128 on 16 KiB bank 7. In UNROM mode the latch's three bits
//! replace the low three of that number, inner bank 7 is at `$C000`, and
//! `PPPPPP / 4` is the 128 KiB outer bank.
//!
//! Choices the page does not make:
//!
//! - **UNROM's fixed bank** is inner bank 7, as on UNROM; the page names only the
//!   switchable one.
//! - A console reset keeps the registers (the trait default).
//!
//! `BestEffort` (ADR 0011): written from the page, booted on local dumps only
//! (`docs/mappers.md`), with no accuracy gate behind it.

#![allow(clippy::cast_possible_truncation)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_16K: usize = 0x4000;
const CHR_BANK_8K: usize = 0x2000;
/// `$5000`, `$5001`, `$5002` at power-on.
const POWER_ON: [u8; 3] = [0x80, 0x43, 0x00];
const NAMETABLE_SIZE: usize = 0x0400;
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and registers, before the RAM blocks.
const STATE_HEAD: usize = 5;

/// Mapper 314 (BMC-64in1NoRepeat).
pub struct Bmc64in1NoRepeat {
    prg_rom: Box<[u8]>,
    /// CHR-ROM, or 8 KiB of CHR-RAM when the image has none.
    chr: Box<[u8]>,
    chr_is_ram: bool,
    vram: Box<[u8]>,
    /// `$5000`, `$5001` and `$5002` as written.
    regs: [u8; 3],
    /// The UNROM latch.
    unrom: u8,
}

impl Bmc64in1NoRepeat {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a non-zero multiple of 16 KiB
    /// or CHR-ROM is not a multiple of 8 KiB.
    pub fn new(prg_rom: Box<[u8]>, chr_rom: Box<[u8]>) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_16K) {
            return Err(MapperError::Invalid(format!(
                "mapper 314 PRG-ROM size {} is not a non-zero multiple of 16 KiB",
                prg_rom.len()
            )));
        }
        if !chr_rom.len().is_multiple_of(CHR_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 314 CHR-ROM size {} is not a multiple of 8 KiB",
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
            regs: POWER_ON,
            unrom: 0,
        })
    }

    /// The 16 KiB PRG bank for `addr`, before wrapping to the image.
    fn prg_bank(&self, addr: u16) -> usize {
        let high = addr & 0x4000 != 0;
        let [mode, prg, _] = self.regs;
        let bank = ((prg & 0x3F) << 1) | ((prg >> 6) & 1);
        usize::from(match (mode & 0x80 == 0, prg & 0x80 == 0) {
            (true, _) if high => bank | 0x07,
            (true, _) => (bank & !0x07) | self.unrom,
            (false, true) => bank,
            (false, false) => (bank & !1) | u8::from(high),
        })
    }

    /// The 8 KiB CHR bank: `$5002` over `$5000` bits 2-1.
    const fn chr_bank(&self) -> usize {
        (((self.regs[2] & 0x0F) << 2) | ((self.regs[0] >> 1) & 0x03)) as usize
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

impl Mapper for Bmc64in1NoRepeat {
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
        match addr {
            0x8000..=0xFFFF => self.unrom = value & 0x07,
            0x5000..=0x5FFF if addr & 0x03 != 3 => {
                self.regs[usize::from(addr & 0x03)] = value;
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
        if self.regs[0] & 0x20 != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        }
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 314,
            name: "BMC-64in1NoRepeat (314)".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        for (i, r) in self.regs.iter().enumerate() {
            info.prg_banks
                .push((format!("regs{i}"), format!("{r:#04x}")));
        }
        info.prg_banks
            .push(("unrom".into(), format!("{:#04x}", self.unrom)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(STATE_HEAD + self.vram.len() + self.chr_ram_len());
        out.push(SAVE_STATE_VERSION);
        out.extend_from_slice(&self.regs);
        out.push(self.unrom);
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
        if data[4] > 0x07 {
            return Err(MapperError::Invalid(format!(
                "mapper 314 register state {:02x?} is not one the board holds",
                &data[1..STATE_HEAD]
            )));
        }
        self.regs.copy_from_slice(&data[1..4]);
        self.unrom = data[4];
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

impl Bmc64in1NoRepeat {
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

    fn board() -> Bmc64in1NoRepeat {
        Bmc64in1NoRepeat::new(
            banked(1024 * 1024, PRG_BANK_16K),
            banked(512 * 1024, CHR_BANK_8K),
        )
        .unwrap()
    }

    fn banks(m: &mut Bmc64in1NoRepeat) -> (u8, u8) {
        (m.cpu_read(0x8000), m.cpu_read(0xC000))
    }

    /// Power-on `$80` / `$43` / `$00`: NROM-128, 16 KiB bank 3 * 2 + 1.
    #[test]
    fn m314_power_on() {
        let mut m = board();
        assert_eq!(banks(&mut m), (7, 7));
        assert_eq!(m.ppu_read(0), 0);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
    }

    #[test]
    fn m314_nrom_modes() {
        let mut m = board();
        m.cpu_write(0x5001, 0x05);
        assert_eq!(banks(&mut m), (10, 10), "p = 0");
        m.cpu_write(0x5FFD, 0x45);
        assert_eq!(banks(&mut m), (11, 11), "p = 1, mask $F003");
        m.cpu_write(0x5001, 0xC5);
        assert_eq!(banks(&mut m), (10, 11), "NROM-256 ignores p");
        m.cpu_write(0x5003, 0xFF);
        assert_eq!(banks(&mut m), (10, 11), "$5003 is no register");
    }

    /// UNROM mode: the latch at `$8000`, inner bank 7 at `$C000`, in the 128 KiB
    /// `$5001` names.
    #[test]
    fn m314_unrom_mode() {
        let mut m = board();
        m.cpu_write(0x5000, 0x00);
        m.cpu_write(0x5001, 0x09);
        m.cpu_write(0xFFFF, 0xFA);
        assert_eq!(banks(&mut m), (16 + 2, 16 + 7));
    }

    #[test]
    fn m314_chr_bank_and_mirroring() {
        let mut m = board();
        m.cpu_write(0x5000, 0xA6);
        m.cpu_write(0x5002, 0xF9);
        assert_eq!(m.ppu_read(0), (9 << 2) | 3);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        let mut ram = Bmc64in1NoRepeat::new(banked(0x2_0000, 0x4000), Box::new([])).unwrap();
        ram.cpu_write(0x5002, 5);
        ram.ppu_write(0x1234, 0x5A);
        assert_eq!(
            ram.ppu_read(0x1234),
            0x5A,
            "the CHR-RAM variant is unbanked"
        );
    }

    #[test]
    fn m314_refuses_wrong_sizes() {
        let new = |prg: usize, chr: usize| {
            Bmc64in1NoRepeat::new(
                vec![0u8; prg].into_boxed_slice(),
                vec![0u8; chr].into_boxed_slice(),
            )
        };
        for (prg, chr) in [
            (0, CHR_BANK_8K),
            (PRG_BANK_16K / 2, CHR_BANK_8K),
            (PRG_BANK_16K + 1, CHR_BANK_8K),
            (PRG_BANK_16K, CHR_BANK_8K / 2),
            (PRG_BANK_16K, CHR_BANK_8K + 1),
        ] {
            assert!(
                matches!(new(prg, chr), Err(MapperError::Invalid(_))),
                "PRG {prg}, CHR {chr}"
            );
        }
        assert!(new(PRG_BANK_16K, 0).is_ok(), "no CHR-ROM is CHR-RAM");
        assert!(new(PRG_BANK_16K, CHR_BANK_8K).is_ok());
    }

    #[test]
    fn m314_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0x5000, 0x24);
        m.cpu_write(0x8000, 3);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(banks(&mut m2), (3, 7));
        assert_eq!(m2.ppu_read(0), 2);
        assert_eq!(m2.current_mirroring(), Mirroring::Horizontal);
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m2.load_state(&bad).is_err(), "another version");
        assert!(m2.load_state(&blob[..blob.len() - 1]).is_err(), "short");
        let mut bad = blob.clone();
        bad[4] = 8;
        let before = m2.save_state();
        assert!(
            m2.load_state(&bad).is_err(),
            "a value the latch cannot hold"
        );
        assert_eq!(m2.save_state(), before, "a refused state changes nothing");
    }
}
