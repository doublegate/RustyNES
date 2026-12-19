// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 168: the `RacerMate` board, "a hybrid of UNROM and CPROM" with 64 KiB of
//! CHR-RAM and a free-running IRQ counter (v3.8.0).
//!
//! Written from the vendored `NESdev` page `INES_Mapper_168` (local mirror of 2026-06-15);
//! no reference-emulator source was read.
//!
//! ```text
//!   $8000-$BFFF write  D~[PPxx CCCC]
//!     CCCC  4 KiB CHR-RAM bank at PPU $1000-$1FFF ($0000-$0FFF is bank 0)
//!     PP    16 KiB PRG bank at $8000-$BFFF ($C000-$FFFF is the last)
//!   $C000-$FFFF write  D2: 1 acknowledges the IRQ and holds the counter at 0;
//!                          0 lets it count M2 cycles
//!                      D2 going from 1 to 0 also lifts the CHR-RAM protection
//! ```
//!
//! The program writes `$FF` to `$F080` and `$00` to `$F000` because it cannot know
//! which of two wirings it has; "all delivered boards were reworked to instead use
//! the bit labeled "Z" (D2)", which is the one modelled. The counter is a 74HCT4040,
//! twelve bits, and "the 2A03's IRQ line is asserted while the counter's 1024s bit is
//! set", so an unattended IRQ ends by itself after another 1,024 cycles.
//!
//! **CHR-RAM.** Banks 8-15 are the second 32 KiB chip, "always protected and
//! battery-backed"; banks 0-7 are not backed on any of the page's five boards. While
//! protected, the second chip "can neither be read nor written". The save is that chip
//! alone. The page's note that the chips are really addressed with complemented and
//! reordered bank lines "is invisible to the software".
//!
//! Mirroring is vertical, hard-wired.
//!
//! Choices the page does not make:
//!
//! - **A protected read** returns the low byte of the address, which is what the
//!   PPU's own multiplexed bus holds.
//! - **The exercise bike** is not modelled, and without it the program only shows
//!   its menus.
//! - **Reset.** A console reset keeps every register; the page ties the power-on
//!   values (D2 clear, protection on) to the loss of power.
//!
//! `BestEffort` (ADR 0011): written from the page, booted on local dumps only
//! (`docs/mappers.md`), with no accuracy gate behind it.

#![allow(clippy::cast_possible_truncation)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_16K: usize = 0x4000;
const CHR_BANK_4K: usize = 0x1000;
const CHR_RAM_64K: usize = 0x1_0000;
/// Where the battery-backed chip starts: CHR-RAM banks 8-15.
const BACKED: usize = 0x8000;
/// The 74HCT4040's twelve bits, and the one that drives /IRQ.
const COUNTER_MASK: u16 = 0x0FFF;
const IRQ_BIT: u16 = 0x0400;
const NAMETABLE_SIZE: usize = 0x0400;
const SAVE_STATE_VERSION: u8 = 1;
/// Register bytes in the save state, after the version byte.
const STATE_REGS: usize = 4;

/// Mapper 168 (the `RacerMate` board).
pub struct RacerMate168 {
    prg_rom: Box<[u8]>,
    /// Two 32 KiB chips; the second is the save.
    chr_ram: Box<[u8]>,
    vram: Box<[u8]>,
    /// The last `$8000-$BFFF` write, `[PPxx CCCC]`.
    bank: u8,
    /// D2 of the last `$C000-$FFFF` write: the counter is held at 0.
    hold: bool,
    /// The second CHR-RAM chip is cut off.
    protected: bool,
    counter: u16,
}

impl RacerMate168 {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a non-zero multiple of 16 KiB or
    /// the image carries CHR-ROM.
    pub fn new(prg_rom: Box<[u8]>, chr_rom: &[u8]) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_16K) {
            return Err(MapperError::Invalid(format!(
                "mapper 168 PRG-ROM size {} is not a non-zero multiple of 16 KiB",
                prg_rom.len()
            )));
        }
        if !chr_rom.is_empty() {
            return Err(MapperError::Invalid(format!(
                "mapper 168 is a CHR-RAM board; the image carries {} bytes of CHR-ROM",
                chr_rom.len()
            )));
        }
        Ok(Self {
            prg_rom,
            chr_ram: vec![0u8; CHR_RAM_64K].into_boxed_slice(),
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            bank: 0,
            hold: false,
            protected: true,
            counter: 0,
        })
    }

    fn chr_offset(&self, addr: u16) -> usize {
        let bank = if addr & 0x1000 == 0 {
            0
        } else {
            usize::from(self.bank & 0x0F)
        };
        bank * CHR_BANK_4K + (usize::from(addr) & (CHR_BANK_4K - 1))
    }

    /// Whether a CHR-RAM offset is cut off by the protection.
    const fn blocked(&self, offset: usize) -> bool {
        self.protected && offset >= BACKED
    }

    fn nametable_offset(&self, addr: u16) -> usize {
        let table = ((addr >> 10) & 0x03) as u8;
        self.current_mirroring().physical_bank(table) * NAMETABLE_SIZE
            + (usize::from(addr) & (NAMETABLE_SIZE - 1))
    }

    /// The registers as the save state holds them.
    fn registers(&self) -> [u8; STATE_REGS] {
        let [low, high] = self.counter.to_le_bytes();
        [
            self.bank,
            u8::from(self.hold) | u8::from(self.protected) << 1,
            low,
            high,
        ]
    }

    /// Whether the board can hold these. A held counter is always 0.
    const fn registers_valid(r: &[u8]) -> bool {
        let held = r[1] & 1 != 0;
        r[0] & 0x30 == 0 && r[1] < 4 && r[3] < 0x10 && !(held && (r[2] | r[3]) != 0)
    }

    const fn set_registers(&mut self, r: &[u8]) {
        self.bank = r[0];
        self.hold = r[1] & 1 != 0;
        self.protected = r[1] & 2 != 0;
        self.counter = u16::from_le_bytes([r[2], r[3]]);
    }
}

impl Mapper for RacerMate168 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::CYCLE_IRQ
    }

    /// Nothing on the board answers a read below `$8000`.
    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        addr < 0x8000
    }

    /// The save is the second CHR-RAM chip; nothing of it is in CPU space.
    fn save_data(&self) -> &[u8] {
        &self.chr_ram[BACKED..]
    }

    fn save_data_mut(&mut self) -> &mut [u8] {
        &mut self.chr_ram[BACKED..]
    }

    fn has_hardwired_mirroring(&self) -> bool {
        true
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        if addr < 0x8000 {
            return 0;
        }
        let count = self.prg_rom.len() / PRG_BANK_16K;
        let bank = if addr & 0x4000 == 0 {
            usize::from(self.bank >> 6) % count
        } else {
            count - 1
        };
        self.prg_rom[bank * PRG_BANK_16K + (usize::from(addr) & (PRG_BANK_16K - 1))]
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            0x8000..=0xBFFF => self.bank = value & 0xCF,
            0xC000..=0xFFFF => {
                let hold = value & 0x04 != 0;
                if self.hold && !hold {
                    self.protected = false;
                }
                if hold {
                    self.counter = 0;
                }
                self.hold = hold;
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
            0x0000..=0x1FFF => {
                let off = self.chr_offset(addr);
                if self.blocked(off) {
                    addr as u8
                } else {
                    self.chr_ram[off]
                }
            }
            0x2000..=0x3EFF => self.vram[self.nametable_offset(addr)],
            _ => 0,
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => {
                let off = self.chr_offset(addr);
                if !self.blocked(off) {
                    self.chr_ram[off] = value;
                }
            }
            0x2000..=0x3EFF => {
                let off = self.nametable_offset(addr);
                self.vram[off] = value;
            }
            _ => {}
        }
    }

    fn notify_cpu_cycle(&mut self) {
        if !self.hold {
            self.counter = (self.counter + 1) & COUNTER_MASK;
        }
    }

    fn irq_pending(&self) -> bool {
        self.counter & IRQ_BIT != 0
    }

    fn current_mirroring(&self) -> Mirroring {
        Mirroring::Vertical
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 168,
            name: "RacerMate (168)".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        info.prg_banks
            .push(("PRG".into(), format!("{}", self.bank >> 6)));
        info.chr_banks
            .push(("CHR".into(), format!("{}", self.bank & 0x0F)));
        info.irq_state
            .push(("counter".into(), format!("{:#05x}", self.counter)));
        info.irq_state
            .push(("hold".into(), format!("{}", self.hold)));
        info.extra
            .push(("protected".into(), format!("{}", self.protected)));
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
                "mapper 168 register state {regs:02x?} is not one the board holds"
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

    fn board() -> RacerMate168 {
        RacerMate168::new(banked(64 * 1024, PRG_BANK_16K), &[]).unwrap()
    }

    /// The program's acknowledge, at both addresses it uses.
    fn acknowledge(m: &mut RacerMate168) {
        m.cpu_write(0xF080, 0xFF);
        m.cpu_write(0xF000, 0x00);
    }

    /// PRG from D7-D6, CHR from D3-D0, with the first 4 KiB and last 16 KiB fixed.
    #[test]
    fn m168_banks() {
        let mut m = board();
        acknowledge(&mut m);
        for bank in 0..16u8 {
            m.cpu_write(0xB000, bank | 0x30);
            m.ppu_write(0x1000, 0x40 | bank);
        }
        assert_eq!(m.ppu_read(0x0000), 0x40, "$0000 is bank 0");
        for bank in 0..16u8 {
            m.cpu_write(0x8000, (bank & 3) << 6 | bank);
            assert_eq!(m.ppu_read(0x1000), 0x40 | bank);
            assert_eq!((m.cpu_read(0x8000), m.cpu_read(0xC000)), (bank & 3, 3));
        }
    }

    /// /IRQ follows the 1024s bit: low for 1,024 cycles, then high again.
    #[test]
    fn m168_irq_counter() {
        let mut m = board();
        acknowledge(&mut m);
        for cycle in 1..=4096u32 {
            m.notify_cpu_cycle();
            assert_eq!(m.irq_pending(), cycle & 1024 != 0, "{cycle}");
        }
        for _ in 0..1030 {
            m.notify_cpu_cycle();
        }
        assert!(m.irq_pending());
        m.cpu_write(0xC000, 0x04);
        assert!(!m.irq_pending());
        for _ in 0..2000 {
            m.notify_cpu_cycle();
        }
        assert!(!m.irq_pending(), "held at 0");
        m.cpu_write(0xC000, 0xFB);
        m.notify_cpu_cycle();
        assert_eq!(m.counter, 1, "only D2 counts");
    }

    /// Banks 8-15 are cut off from power-on until D2 falls; they are the save.
    #[test]
    fn m168_protection_and_save() {
        let mut m = board();
        m.cpu_write(0x8000, 9);
        m.ppu_write(0x1034, 0x55);
        assert_eq!(m.ppu_read(0x1034), 0x34, "the PPU bus, not the RAM");
        m.cpu_write(0xF000, 0x00);
        assert!(m.protected, "D2 was not 1 before");
        m.cpu_write(0xF080, 0xFF);
        assert!(m.protected, "the falling edge, not the level");
        m.cpu_write(0xF000, 0x00);
        assert_eq!(m.ppu_read(0x1034), 0, "the blocked write was lost");
        m.ppu_write(0x1034, 0x55);
        assert_eq!(m.save_data()[0x1034], 0x55);
        assert_eq!(m.save_data().len(), 0x8000);
        m.cpu_write(0x8000, 7);
        m.ppu_write(0x1000, 0x66);
        assert!(!m.save_data().contains(&0x66), "bank 7 is the other chip");
        assert!(RacerMate168::new(banked(0x4000, PRG_BANK_16K), &[0; 8]).is_err());
    }

    #[test]
    fn m168_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        acknowledge(&mut m);
        m.cpu_write(0x8000, 0x8A);
        m.ppu_write(0x1003, 0x31);
        for _ in 0..1500 {
            m.notify_cpu_cycle();
        }
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!((m2.cpu_read(0x8000), m2.ppu_read(0x1003)), (2, 0x31));
        assert!(m2.irq_pending());
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut m3 = board();
        let before = m3.save_state();
        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m3.load_state(&bad).is_err(), "another version");
        assert!(m3.load_state(&blob[..blob.len() - 1]).is_err(), "short");
        // Bits the bank register lacks, and a held counter that is not 0.
        for (at, value) in [(1, 0x10), (2, 0x01)] {
            let mut bad = blob.clone();
            bad[at] = value;
            assert!(m3.load_state(&bad).is_err(), "byte {at} = {value:#04x}");
        }
        assert_eq!(m3.save_state(), before, "a refused state changes nothing");
    }
}
