// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 106: a board "made entirely from discrete chips" that replaces an MMC3
//! with register files and a 16-bit CPU-cycle counter (v3.8.0).
//!
//! Written from the vendored `NESdev` page `INES_Mapper_106` (local mirror of 2026-06-15);
//! no reference-emulator source was read.
//!
//! Sixteen registers at `$8000-$800F` (mask `$800F`), no bus conflicts:
//!
//! ```text
//!   $8000-$8003  1 KiB CHR bank at $0000-$0FFF, bit 0 wired to 0, 1, 0, 1
//!   $8004-$8007  1 KiB CHR bank at $1000-$1FFF; seven bits, D7 is not connected
//!   $8008  D3-D0  8 KiB PRG bank at $8000, in the second 128 KiB chip
//!   $8009  D4-D0  8 KiB PRG bank at $A000, D4 the chip
//!   $800A  D4-D0  8 KiB PRG bank at $C000, D4 the chip
//!   $800B  D3-D0  8 KiB PRG bank at $E000, in the second chip
//!   $800C  D0     mirroring (0: vertical, 1: horizontal)
//!   $800D         counter = 0, interrupts off
//!   $800E / $800F counter low / high; $800F also turns interrupts on
//! ```
//!
//! The counter "increments at end of each CPU cycle" and "will count every cycle
//! that it's not equal to $FFFF"; "while the counter is $FFFF, if the IRQ is enabled,
//! /IRQ is asserted". So it stops at `$FFFF` and the line holds until a register
//! write moves it.
//!
//! Choices the page does not make:
//!
//! - **Power-on.** The bank registers power on with every bit 1: the page says that
//!   the 74LS670 "seems to reliably power up containing all $F", and the reset vector
//!   needs `$800B` to do so. The counter powers on at 0 with interrupts off. A
//!   console reset keeps all of it.
//!
//! `BestEffort` (ADR 0011): written from the page, booted on local dumps only
//! (`docs/mappers.md`), with no accuracy gate behind it.

#![allow(clippy::cast_possible_truncation)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_8K: usize = 0x2000;
const CHR_BANK_1K: usize = 0x0400;
const WRAM_8K: usize = 0x2000;
/// The second PRG chip, which `$8008` and `$800B` always select.
const CHIP_2: u8 = 0x10;
const NAMETABLE_SIZE: usize = 0x0400;
const SAVE_STATE_VERSION: u8 = 1;
/// Register bytes in the save state, after the version byte.
const STATE_REGS: usize = 16;

/// Mapper 106 (discrete board with a 16-bit IRQ counter).
pub struct DiscreteIrq106 {
    prg_rom: Box<[u8]>,
    chr_rom: Box<[u8]>,
    vram: Box<[u8]>,
    /// PRG-RAM at `$6000-$7FFF`.
    wram: Box<[u8]>,
    /// The header's battery bit: whether `wram` is a save.
    battery: bool,
    /// `$8000-$8007`: CHR banks, as wired.
    chr: [u8; 8],
    /// `$8008-$800B`: PRG banks, as 5-bit numbers.
    prg: [u8; 4],
    /// `$800C`: horizontal mirroring.
    horizontal: bool,
    counter: u16,
    irq_enabled: bool,
}

impl DiscreteIrq106 {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a non-zero multiple of 8 KiB or
    /// CHR-ROM not a non-zero multiple of 1 KiB.
    pub fn new(prg_rom: Box<[u8]>, chr_rom: Box<[u8]>, battery: bool) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 106 PRG-ROM size {} is not a non-zero multiple of 8 KiB",
                prg_rom.len()
            )));
        }
        if chr_rom.is_empty() || !chr_rom.len().is_multiple_of(CHR_BANK_1K) {
            return Err(MapperError::Invalid(format!(
                "mapper 106 is a CHR-ROM board; CHR-ROM size {} is not a non-zero multiple of 1 KiB",
                chr_rom.len()
            )));
        }
        Ok(Self {
            prg_rom,
            chr_rom,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            wram: vec![0u8; WRAM_8K].into_boxed_slice(),
            battery,
            chr: [0x7E, 0x7F, 0x7E, 0x7F, 0x7F, 0x7F, 0x7F, 0x7F],
            prg: [0x1F; 4],
            horizontal: false,
            counter: 0,
            irq_enabled: false,
        })
    }

    fn chr_offset(&self, addr: u16) -> usize {
        let bank = usize::from(self.chr[usize::from((addr >> 10) & 7)]);
        (bank * CHR_BANK_1K + (usize::from(addr) & (CHR_BANK_1K - 1))) % self.chr_rom.len()
    }

    fn nametable_offset(&self, addr: u16) -> usize {
        let table = ((addr >> 10) & 0x03) as u8;
        self.current_mirroring().physical_bank(table) * NAMETABLE_SIZE
            + (usize::from(addr) & (NAMETABLE_SIZE - 1))
    }

    /// The registers as the save state holds them.
    fn registers(&self) -> [u8; STATE_REGS] {
        let mut r = [0; STATE_REGS];
        r[..8].copy_from_slice(&self.chr);
        r[8..12].copy_from_slice(&self.prg);
        r[12] = u8::from(self.horizontal);
        r[13..15].copy_from_slice(&self.counter.to_le_bytes());
        r[15] = u8::from(self.irq_enabled);
        r
    }

    fn registers_valid(r: &[u8]) -> bool {
        r[..8].iter().all(|&b| b < 0x80)
            && r[..4].iter().zip([0, 1, 0, 1]).all(|(b, a0)| b & 1 == a0)
            && r[8..12].iter().all(|&b| b < 0x20)
            && (r[8] & r[11] & CHIP_2) != 0
            && r[12] < 2
            && r[15] < 2
    }

    fn set_registers(&mut self, r: &[u8]) {
        self.chr.copy_from_slice(&r[..8]);
        self.prg.copy_from_slice(&r[8..12]);
        self.horizontal = r[12] != 0;
        self.counter = u16::from_le_bytes([r[13], r[14]]);
        self.irq_enabled = r[15] != 0;
    }
}

impl Mapper for DiscreteIrq106 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr_rom, true)
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::CYCLE_IRQ
    }

    fn sram(&self) -> &[u8] {
        &self.wram
    }

    fn sram_mut(&mut self) -> &mut [u8] {
        &mut self.wram
    }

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

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        addr < 0x6000
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x6000..=0x7FFF => self.wram[usize::from(addr) & (WRAM_8K - 1)],
            0x8000..=0xFFFF => {
                let bank = usize::from(self.prg[usize::from((addr >> 13) & 3)]);
                let at = bank * PRG_BANK_8K + (usize::from(addr) & (PRG_BANK_8K - 1));
                self.prg_rom[at % self.prg_rom.len()]
            }
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        if (0x6000..=0x7FFF).contains(&addr) {
            self.wram[usize::from(addr) & (WRAM_8K - 1)] = value;
        }
        if addr < 0x8000 {
            return;
        }
        let reg = usize::from(addr & 0x0F);
        match reg {
            0..=3 => self.chr[reg] = (value & 0x7E) | (reg & 1) as u8,
            4..=7 => self.chr[reg] = value & 0x7F,
            0x8 | 0xB => self.prg[reg - 8] = (value & 0x0F) | CHIP_2,
            0x9 | 0xA => self.prg[reg - 8] = value & 0x1F,
            0xC => self.horizontal = value & 1 != 0,
            0xD => {
                self.counter = 0;
                self.irq_enabled = false;
            }
            0xE => self.counter = (self.counter & 0xFF00) | u16::from(value),
            _ => {
                self.counter = (self.counter & 0x00FF) | (u16::from(value) << 8);
                self.irq_enabled = true;
            }
        }
    }

    fn chr_phys(&self, addr: u16) -> Option<u32> {
        u32::try_from(self.chr_offset(addr & 0x1FFF)).ok()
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

    /// The counter runs to `$FFFF` and stays there.
    fn notify_cpu_cycle(&mut self) {
        self.counter = self.counter.saturating_add(1);
    }

    fn irq_pending(&self) -> bool {
        self.irq_enabled && self.counter == 0xFFFF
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
            mapper_id: 106,
            name: "Discrete, 16-bit IRQ (106)".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        for (i, b) in self.prg.iter().enumerate() {
            info.prg_banks
                .push((format!("PRG{i}"), format!("{b:#04x}")));
        }
        for (i, b) in self.chr.iter().enumerate() {
            info.chr_banks
                .push((format!("CHR{i}"), format!("{b:#04x}")));
        }
        info.irq_state
            .push(("counter".into(), format!("{:#06x}", self.counter)));
        info.irq_state
            .push(("enabled".into(), format!("{}", self.irq_enabled)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = vec![SAVE_STATE_VERSION];
        out.extend_from_slice(&self.registers());
        out.extend_from_slice(&self.vram);
        out.extend_from_slice(&self.wram);
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let expected = 1 + STATE_REGS + self.vram.len() + self.wram.len();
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
                "mapper 106 register state {regs:02x?} is not one the board holds"
            )));
        }
        self.set_registers(regs);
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
            bank[1] = (i >> 8) as u8;
        }
        v.into_boxed_slice()
    }

    fn board() -> DiscreteIrq106 {
        DiscreteIrq106::new(
            banked(256 * 1024, PRG_BANK_8K),
            banked(128 * 1024, CHR_BANK_1K),
            true,
        )
        .unwrap()
    }

    /// `$8008` and `$800B` stay in the second chip; `$8009` and `$800A` reach both.
    #[test]
    fn m106_prg_banks() {
        let mut m = board();
        assert_eq!(m.cpu_read(0xE000), 31, "every bit 1 at power-on");
        for v in [0u8, 5, 0x1F, 0xE3] {
            for r in 0..4u16 {
                m.cpu_write(0x8008 + r, v);
            }
            let outer = (v & 0x0F) | 0x10;
            let both = v & 0x1F;
            assert_eq!(
                [0x8000, 0xA000, 0xC000, 0xE000].map(|a| m.cpu_read(a)),
                [outer, both, both, outer]
            );
        }
    }

    /// Bit 0 of the first four CHR banks is wired, and bit 7 never connected.
    #[test]
    fn m106_chr_banks() {
        let mut m = board();
        for r in 0..8u16 {
            m.cpu_write(0xFFF0 | r, 0x90 | r as u8);
        }
        let seen: Vec<u8> = (0..8u16).map(|i| m.ppu_read(i << 10)).collect();
        assert_eq!(seen, [0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17]);
        m.cpu_write(0x8000, 0x21);
        m.cpu_write(0x8001, 0x20);
        m.cpu_write(0x8004, 0x21);
        assert_eq!(
            [0x0000, 0x0400, 0x1000].map(|a| m.ppu_read(a)),
            [0x20, 0x21, 0x21]
        );
    }

    /// The counter runs whether or not interrupts are on, stops at `$FFFF`, and
    /// holds the line until `$800D`.
    #[test]
    fn m106_counter() {
        let mut m = board();
        m.cpu_write(0x800E, 0xFD);
        m.cpu_write(0x800F, 0xFF);
        for _ in 0..2 {
            assert!(!m.irq_pending());
            m.notify_cpu_cycle();
        }
        for _ in 0..3 {
            assert!(m.irq_pending());
            m.notify_cpu_cycle();
        }
        m.cpu_write(0x800D, 0xFF);
        assert!(!m.irq_pending());
        assert_eq!((m.counter, m.irq_enabled), (0, false));
        m.notify_cpu_cycle();
        assert_eq!(m.counter, 1, "it counts with interrupts off");
    }

    /// `$800C`, and the 8 KiB of RAM, a save only with the battery bit.
    #[test]
    fn m106_mirroring_and_ram() {
        let mut m = board();
        m.cpu_write(0x800C, 1);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        m.cpu_write(0x800C, 0xFE);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        m.cpu_write(0x7FFF, 0x5A);
        assert_eq!(m.cpu_read(0x7FFF), 0x5A);
        assert_eq!(m.save_data().len(), WRAM_8K);
        let plain = DiscreteIrq106::new(
            banked(0x8000, PRG_BANK_8K),
            banked(0x2000, CHR_BANK_1K),
            false,
        );
        assert_eq!(plain.unwrap().save_data().len(), 0);
    }

    #[test]
    fn m106_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0x8009, 7);
        m.cpu_write(0x800E, 0x34);
        m.cpu_write(0x800F, 0x12);
        m.cpu_write(0x6001, 0x22);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!((m2.cpu_read(0xA000), m2.cpu_read(0x6001)), (7, 0x22));
        assert_eq!((m2.counter, m2.irq_enabled), (0x1234, true));
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut m3 = board();
        let before = m3.save_state();
        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m3.load_state(&bad).is_err(), "another version");
        assert!(m3.load_state(&blob[..blob.len() - 1]).is_err(), "short");
        let mut bad = blob.clone();
        bad[1] = 0x7F;
        assert!(
            m3.load_state(&bad).is_err(),
            "a value the register cannot hold"
        );
        assert_eq!(m3.save_state(), before, "a refused state changes nothing");
    }
}
