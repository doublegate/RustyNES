// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 190: two 74LS670 register files, a PAL and 8 KiB of work RAM
//! (v3.8.0).
//!
//! Written from the vendored `NESdev` page `INES_Mapper_190` (local mirror
//! of 2026-06-15); no reference-emulator source was read.
//!
//! ```text
//!   CPU $6000-$7FFF:  8 KiB RAM, always enabled, not battery backed
//!   CPU $8000-$BFFF: 16 KiB switchable PRG-ROM bank
//!   CPU $C000-$FFFF: 16 KiB PRG-ROM bank, fixed to the FIRST bank
//!   PPU $0000-$1FFF: four 2 KiB switchable CHR-ROM banks
//!
//!   A~[1P0. .... .... ....] D~[.... .PPP]  PRG bank at $8000, A14 is its top bit
//!   A~[101. .... .... ..bb] D~[CCCC CCCC]  2 KiB CHR bank at PPU bb * $0800
//! ```
//!
//! **Address arithmetic.** "Writing to 8000-9FFF will select bank 0-7 depending on
//! D0-D2. Writing to C000-DFFF will select bank 8-15", so the 4-bit bank is
//! CPU A14 over D2-D0. `$E000-$FFFF` has A13 set with A14, which neither register
//! decodes.
//!
//! Choices the page does not make:
//!
//! - **Mirroring** is vertical, whatever the header says. The page does not mention
//!   it and lists no register for it. The two local dumps settled it: one header
//!   says vertical and one horizontal, and under horizontal mirroring the scrolling
//!   logo wraps wrongly and the first stage screen stays black, while under
//!   vertical both dumps draw both screens.
//! - **Power-on and reset.** Every register powers on at 0 and a console reset
//!   keeps it (the trait default); the page gives neither.
//! - **A battery** bit in the header is honoured as a save, although the page says
//!   the RAM has none.
//!
//! `BestEffort` (ADR 0011): written from the page, booted on local dumps only
//! (`docs/mappers.md`), with no accuracy gate behind it.

#![allow(clippy::cast_possible_truncation)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_16K: usize = 0x4000;
const CHR_BANK_8K: usize = 0x2000;
const CHR_BANK_2K: usize = 0x0800;
const WRAM_SIZE: usize = 0x2000;
const NAMETABLE_SIZE: usize = 0x0400;
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and registers, before the RAM blocks.
const STATE_HEAD: usize = 6;

/// Mapper 190: 16 KiB PRG and 2 KiB CHR banks from two 74LS670s.
pub struct Ls670M190 {
    prg_rom: Box<[u8]>,
    chr_rom: Box<[u8]>,
    vram: Box<[u8]>,
    /// 8 KiB of RAM at `$6000-$7FFF`.
    wram: Box<[u8]>,
    /// The header's battery bit: whether `wram` is a save.
    battery: bool,
    /// The 16 KiB PRG bank at `$8000`: CPU A14 of the write, then D2-D0.
    prg_8000: u8,
    /// The four 2 KiB CHR banks.
    chr_regs: [u8; 4],
}

impl Ls670M190 {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a non-zero multiple of 16 KiB
    /// or CHR-ROM is not a non-zero multiple of 8 KiB.
    pub fn new(prg_rom: Box<[u8]>, chr_rom: Box<[u8]>, battery: bool) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_16K) {
            return Err(MapperError::Invalid(format!(
                "mapper 190 PRG-ROM size {} is not a non-zero multiple of 16 KiB",
                prg_rom.len()
            )));
        }
        if chr_rom.is_empty() || !chr_rom.len().is_multiple_of(CHR_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 190 CHR-ROM size {} is not a non-zero multiple of 8 KiB",
                chr_rom.len()
            )));
        }
        Ok(Self {
            prg_rom,
            chr_rom,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            wram: vec![0u8; WRAM_SIZE].into_boxed_slice(),
            battery,
            prg_8000: 0,
            chr_regs: [0; 4],
        })
    }

    /// The 16 KiB PRG bank for `addr`: switchable at `$8000`, bank 0 at `$C000`.
    fn prg_bank(&self, addr: u16) -> usize {
        if addr & 0x4000 == 0 {
            usize::from(self.prg_8000)
        } else {
            0
        }
    }

    /// The 2 KiB CHR bank for a pattern-table address.
    fn chr_bank(&self, addr: u16) -> usize {
        usize::from(self.chr_regs[usize::from((addr >> 11) & 3)])
    }

    fn chr_offset(&self, addr: u16) -> usize {
        let count = self.chr_rom.len() / CHR_BANK_2K;
        (self.chr_bank(addr) % count) * CHR_BANK_2K + (usize::from(addr) & (CHR_BANK_2K - 1))
    }

    fn nametable_offset(&self, addr: u16) -> usize {
        let table = ((addr >> 10) & 0x03) as u8;
        self.current_mirroring().physical_bank(table) * NAMETABLE_SIZE
            + (usize::from(addr) & (NAMETABLE_SIZE - 1))
    }
}

impl Mapper for Ls670M190 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr_rom, true)
    }

    /// The work RAM, with or without a battery: a host's memory map shows it.
    fn sram(&self) -> &[u8] {
        &self.wram
    }

    fn sram_mut(&mut self) -> &mut [u8] {
        &mut self.wram
    }

    /// The same RAM, when the header says a battery keeps it.
    fn save_data(&self) -> &[u8] {
        if self.battery { &self.wram } else { &[] }
    }

    fn save_data_mut(&mut self) -> &mut [u8] {
        if self.battery {
            &mut self.wram
        } else {
            &mut []
        }
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::NONE
    }

    /// Nothing answers below the work RAM; the registers are write-only.
    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        addr < 0x6000
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x6000..=0x7FFF => self.wram[usize::from(addr) & (WRAM_SIZE - 1)],
            0x8000..=0xFFFF => {
                let count = self.prg_rom.len() / PRG_BANK_16K;
                let bank = self.prg_bank(addr) % count;
                self.prg_rom[bank * PRG_BANK_16K + (usize::from(addr) & (PRG_BANK_16K - 1))]
            }
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr & 0xE000 {
            0x6000 => self.wram[usize::from(addr) & (WRAM_SIZE - 1)] = value,
            0x8000 => self.prg_8000 = value & 0x07,
            0xC000 => self.prg_8000 = 0x08 | (value & 0x07),
            0xA000 => self.chr_regs[usize::from(addr & 3)] = value,
            _ => {}
        }
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        self.ppu_peek(addr)
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => self.chr_rom[self.chr_offset(addr)],
            0x2000..=0x3EFF => self.vram[self.nametable_offset(addr)],
            _ => 0,
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        if (0x2000..=0x3EFF).contains(&addr) {
            let off = self.nametable_offset(addr);
            self.vram[off] = value;
        }
    }

    fn chr_phys(&self, addr: u16) -> Option<u32> {
        u32::try_from(self.chr_offset(addr)).ok()
    }

    fn current_mirroring(&self) -> Mirroring {
        Mirroring::Vertical
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 190,
            name: "74LS670 board (190)".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        info.prg_banks
            .push(("prg_8000".into(), format!("{:#04x}", self.prg_8000)));
        for (i, r) in self.chr_regs.iter().enumerate() {
            info.chr_banks
                .push((format!("chr_regs{i}"), format!("{r:#04x}")));
        }
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(STATE_HEAD + self.vram.len() + self.wram.len());
        out.push(SAVE_STATE_VERSION);
        out.push(self.prg_8000);
        out.extend_from_slice(&self.chr_regs);
        out.extend_from_slice(&self.vram);
        out.extend_from_slice(&self.wram);
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let expected = STATE_HEAD + self.vram.len() + self.wram.len();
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
        if data[1] > 0x0F {
            return Err(MapperError::Invalid(format!(
                "mapper 190 register state {:02x?} is not one the board holds",
                &data[1..STATE_HEAD]
            )));
        }
        self.prg_8000 = data[1];
        self.chr_regs.copy_from_slice(&data[2..6]);
        let mut rest = &data[STATE_HEAD..];
        let (head, tail) = rest.split_at(self.vram.len());
        self.vram.copy_from_slice(head);
        rest = tail;
        self.wram.copy_from_slice(rest);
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

    fn board() -> Ls670M190 {
        Ls670M190::new(
            banked(256 * 1024, PRG_BANK_16K),
            banked(128 * 1024, CHR_BANK_2K),
            false,
        )
        .unwrap()
    }

    /// "A14, D2, D1, D0 (highest bit to lowest bit)"; `$C000` is the first bank.
    #[test]
    fn m190_prg_bank_takes_its_top_bit_from_a14() {
        let mut m = board();
        m.cpu_write(0x8000, 0xF5);
        assert_eq!((m.cpu_read(0x8000), m.cpu_read(0xC000)), (5, 0));
        m.cpu_write(0xDFFF, 0x05);
        assert_eq!((m.cpu_read(0x8000), m.cpu_read(0xC000)), (13, 0));
        m.cpu_write(0xE000, 0x02);
        assert_eq!(m.cpu_read(0x8000), 13, "$E000 is not decoded");
    }

    /// `101x xxxx xxxx xxbb`: four 2 KiB banks, mirrored every four addresses.
    #[test]
    fn m190_chr_banks() {
        let mut m = board();
        for (i, addr) in [0xA000u16, 0xA005, 0xBFFA, 0xBFFF].into_iter().enumerate() {
            m.cpu_write(addr, 10 + i as u8);
        }
        for i in 0..4u16 {
            assert_eq!(m.ppu_read(i * 0x800), 10 + i as u8, "slot {i}");
        }
        assert_eq!(m.chr_phys(0x0801), Some(11 * 0x800 + 1));
    }

    #[test]
    fn m190_ram_fixed_mirroring_and_refusals() {
        let mut m = board();
        m.cpu_write(0x7FFF, 0x5A);
        assert_eq!(m.cpu_read(0x7FFF), 0x5A);
        assert!(m.save_data().is_empty(), "not battery backed");
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        let mut img = vec![0u8; 16 + 0x4000 + 0x2000];
        img[..8].copy_from_slice(&[0x4E, 0x45, 0x53, 0x1A, 1, 1, 0xE0, 0xB0]);
        let (_cart, parsed) = crate::parse(&img).unwrap();
        assert_eq!(
            parsed.current_mirroring(),
            Mirroring::Vertical,
            "a horizontal header"
        );
        let r = Ls670M190::new(banked(0x4000, 0x4000), Box::new([]), false);
        assert!(r.is_err(), "the board has CHR-ROM");
    }

    #[test]
    fn m190_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0xC000, 3);
        m.cpu_write(0xA002, 40);
        m.cpu_write(0x6001, 0xA5);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0x8000), 11);
        assert_eq!(m2.ppu_read(0x1000), 40);
        assert_eq!(m2.cpu_read(0x6001), 0xA5);
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m2.load_state(&bad).is_err(), "another version");
        assert!(m2.load_state(&blob[..blob.len() - 1]).is_err(), "short");
        let mut bad = blob.clone();
        bad[1] = 0x10;
        let before = m2.save_state();
        assert!(
            m2.load_state(&bad).is_err(),
            "a value the latch cannot hold"
        );
        assert_eq!(m2.save_state(), before, "a refused state changes nothing");
    }
}
