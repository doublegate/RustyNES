// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 117: Future Media's board, with 8 KiB PRG and 1 KiB CHR banks and a
//! scanline IRQ (v3.8.0).
//!
//! Written from the vendored `NESdev` page `INES_Mapper_117` (local mirror of 2026-06-15);
//! no reference-emulator source was read.
//!
//! ```text
//!   $8000-$8002  8 KiB PRG bank at $8000, $A000, $C000 ($E000 is the last bank)
//!   $A000-$A007  1 KiB CHR bank at PPU $0000-$1FFF
//!   $A008-$A00F  "unknown, writes should be ignored"
//!   $C001        IRQ latch
//!   $C002        IRQ acknowledge
//!   $C003        load the counter from the latch and start it
//!   $D000        D0: mirroring (0: vertical, 1: horizontal)
//!   $E000        D0: IRQ enable; any write acknowledges the IRQ (v3.8.3)
//! ```
//!
//! **The IRQ registers and `$D000` come from the local dumps.** The page gives one
//! line for `$C000-$C002`, "any write to these registers sets the IRQ counter AND
//! latch to the value written", and does not have `$C003` or `$D000`. Both dumps use
//! them another way, always the same one: their interrupt handler writes whatever is
//! in A to `$C002` first, then, only where another split follows, the same count to
//! `$C001` and `$C003`. So `$C002` acknowledges, and the count takes effect at
//! `$C003`. `$D000` gets 0 or 1 as each screen is set up.
//!
//! **The count is of PPU A12 rises**, filtered as on the MMC3
//! (`a12_filter.rs`): the counter goes down once per rendered line, raises the IRQ at
//! zero and stops ("the counter is set to zero", and a latched 0 never fires). The
//! page's "value selects PPU scanline MINUS $14 (?)" would instead fit a counter that
//! also runs through vertical blank. That was tried on 2e22147f, with the VRC chips'
//! 341-dot prescaler: its title split came more than seven lines early and cut
//! through the text, while the A12 count puts every split of both dumps on a tile
//! boundary.
//!
//! Choices the page does not make:
//!
//! - **Power-on and reset.** Every register powers on at 0 and a console reset
//!   keeps it.
//! - **No work RAM**, since the page mentions none.
//!
//! `BestEffort` (ADR 0011): written from the page, booted on local dumps only
//! (`docs/mappers.md`), with no accuracy gate behind it.

#![allow(clippy::cast_possible_truncation)]

use crate::a12_filter::A12RiseFilter;
use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_8K: usize = 0x2000;
const CHR_BANK_1K: usize = 0x0400;
const NAMETABLE_SIZE: usize = 0x0400;
const SAVE_STATE_VERSION: u8 = 1;
/// Register bytes in the save state, after the version byte.
const STATE_REGS: usize = 16;

/// Mapper 117 (Future Media).
pub struct FutureMedia117 {
    prg_rom: Box<[u8]>,
    chr_rom: Box<[u8]>,
    vram: Box<[u8]>,
    /// `$8000-$8002`.
    prg: [u8; 3],
    /// `$A000-$A007`.
    chr: [u8; 8],
    /// `$D000` bit 0: horizontal mirroring.
    horizontal: bool,
    irq_latch: u8,
    /// Scanlines left; 0 is stopped.
    irq_counter: u8,
    irq_enabled: bool,
    irq_pending: bool,
    a12: A12RiseFilter,
}

impl FutureMedia117 {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a non-zero multiple of 8 KiB or
    /// CHR-ROM not a non-zero multiple of 1 KiB.
    pub fn new(prg_rom: Box<[u8]>, chr_rom: Box<[u8]>) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 117 PRG-ROM size {} is not a non-zero multiple of 8 KiB",
                prg_rom.len()
            )));
        }
        if chr_rom.is_empty() || !chr_rom.len().is_multiple_of(CHR_BANK_1K) {
            return Err(MapperError::Invalid(format!(
                "mapper 117 is a CHR-ROM board; CHR-ROM size {} is not a non-zero multiple of 1 KiB",
                chr_rom.len()
            )));
        }
        Ok(Self {
            prg_rom,
            chr_rom,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            prg: [0; 3],
            chr: [0; 8],
            horizontal: false,
            irq_latch: 0,
            irq_counter: 0,
            irq_enabled: false,
            irq_pending: false,
            a12: A12RiseFilter::new(),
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
        r[..3].copy_from_slice(&self.prg);
        r[3..11].copy_from_slice(&self.chr);
        r[11] = self.irq_latch;
        r[12] = self.irq_counter;
        r[13] = self.a12.to_byte();
        r[14] = u8::from(self.irq_enabled) | u8::from(self.irq_pending) << 1;
        r[15] = u8::from(self.horizontal);
        r
    }

    /// Whether the board can hold these. Disabling the IRQ drops a pending one,
    /// so flags 2, pending but disabled, are never reached.
    const fn registers_valid(r: &[u8]) -> bool {
        r[14] < 4 && r[14] != 2 && r[15] < 2
    }

    fn set_registers(&mut self, r: &[u8]) {
        self.prg.copy_from_slice(&r[..3]);
        self.chr.copy_from_slice(&r[3..11]);
        self.irq_latch = r[11];
        self.irq_counter = r[12];
        self.a12 = A12RiseFilter::from_byte(r[13]);
        self.irq_enabled = r[14] & 1 != 0;
        self.irq_pending = r[14] & 2 != 0;
        self.horizontal = r[15] != 0;
    }
}

impl Mapper for FutureMedia117 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr_rom, true)
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::CYCLE_IRQ
    }

    /// Nothing on the board answers a read below `$8000`.
    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        addr < 0x8000
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        if addr < 0x8000 {
            return 0;
        }
        let count = self.prg_rom.len() / PRG_BANK_8K;
        let slot = usize::from((addr >> 13) & 3);
        let bank = self
            .prg
            .get(slot)
            .map_or(count - 1, |&b| usize::from(b) % count);
        self.prg_rom[bank * PRG_BANK_8K + (usize::from(addr) & (PRG_BANK_8K - 1))]
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            0x8000..=0x8002 => self.prg[usize::from(addr & 3)] = value,
            0xA000..=0xA007 => self.chr[usize::from(addr & 7)] = value,
            0xC001 => self.irq_latch = value,
            0xC002 => self.irq_pending = false,
            0xC003 => self.irq_counter = self.irq_latch,
            0xD000 => self.horizontal = value & 1 != 0,
            0xE000 => {
                self.irq_enabled = value & 1 != 0;
                // "Writing to this register also acknowledges the current pending IRQ."
                self.irq_pending = false;
            }
            _ => {}
        }
    }

    fn chr_phys(&self, addr: u16) -> Option<u32> {
        u32::try_from(self.chr_offset(addr & 0x1FFF)).ok()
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

    fn notify_cpu_cycle(&mut self) {
        self.a12.tick();
    }

    fn notify_a12(&mut self, level: bool) {
        if self.a12.edge(level) && self.irq_counter != 0 {
            self.irq_counter -= 1;
            if self.irq_counter == 0 {
                self.irq_pending = self.irq_enabled;
            }
        }
    }

    fn irq_pending(&self) -> bool {
        self.irq_pending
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
            mapper_id: 117,
            name: "Future Media (117)".into(),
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
            .push(("latch".into(), format!("{:#04x}", self.irq_latch)));
        info.irq_state
            .push(("counter".into(), format!("{:#04x}", self.irq_counter)));
        info.irq_state
            .push(("enabled".into(), format!("{}", self.irq_enabled)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = vec![SAVE_STATE_VERSION];
        out.extend_from_slice(&self.registers());
        out.extend_from_slice(&self.vram);
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let expected = 1 + STATE_REGS + self.vram.len();
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        let (regs, rest) = data[1..].split_at(STATE_REGS);
        // Checked before the first assignment, so a refused state leaves the
        // board as it was.
        if !Self::registers_valid(regs) {
            return Err(MapperError::Invalid(format!(
                "mapper 117 register state {regs:02x?} is not one the board holds"
            )));
        }
        self.set_registers(regs);
        self.vram.copy_from_slice(rest);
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

    fn board() -> FutureMedia117 {
        FutureMedia117::new(
            banked(256 * 1024, PRG_BANK_8K),
            banked(256 * 1024, CHR_BANK_1K),
        )
        .unwrap()
    }

    /// Lines until the IRQ line rises, at most `limit`. Each has the eight A12
    /// rises of a sprite fetch, of which only the first follows a long low.
    fn lines_to_irq(m: &mut FutureMedia117, limit: u32) -> Option<u32> {
        (1..=limit).find(|_| {
            for _ in 0..100 {
                m.notify_cpu_cycle();
            }
            for _ in 0..8 {
                m.notify_a12(true);
                m.notify_cpu_cycle();
                m.notify_a12(false);
                m.notify_cpu_cycle();
            }
            m.irq_pending()
        })
    }

    #[test]
    fn m117_banks() {
        let mut m = board();
        for i in 0..3u16 {
            m.cpu_write(0x8000 + i, 9 + i as u8);
        }
        assert_eq!(
            [0x8000, 0xA000, 0xC000, 0xE000].map(|a| m.cpu_read(a)),
            [9, 10, 11, 31]
        );
        for i in 0..16u16 {
            m.cpu_write(0xA000 + i, 0x80 + i as u8);
        }
        for i in 0..8u16 {
            assert_eq!(
                m.ppu_read(i << 10),
                0x80 + i as u8,
                "$A008-$A00F are ignored"
            );
        }
        m.cpu_write(0xD000, 1);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        m.cpu_write(0xD000, 0);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
    }

    /// The dumps' sequence: enable, `$C001` and `$C003`, N lines, then `$C002`,
    /// after which nothing fires until the next `$C003`.
    #[test]
    fn m117_irq() {
        let mut m = board();
        m.cpu_write(0xE000, 7);
        m.cpu_write(0xC001, 3);
        assert_eq!(
            lines_to_irq(&mut m, 300),
            None,
            "the latch alone starts nothing"
        );
        m.cpu_write(0xC003, 0x55);
        assert_eq!(
            lines_to_irq(&mut m, 300),
            Some(3),
            "the value written is ignored"
        );
        m.cpu_write(0xC002, 9);
        assert!(!m.irq_pending());
        assert_eq!(lines_to_irq(&mut m, 300), None, "one shot");
        m.cpu_write(0xC001, 0);
        m.cpu_write(0xC003, 0);
        assert_eq!(lines_to_irq(&mut m, 300), None, "a count of 0 never fires");
    }

    /// `$E000` bit 0 gates the IRQ and drops a pending one.
    #[test]
    fn m117_irq_enable() {
        let mut m = board();
        m.cpu_write(0xE000, 6);
        m.cpu_write(0xC001, 1);
        m.cpu_write(0xC003, 1);
        assert_eq!(lines_to_irq(&mut m, 5), None);
        m.cpu_write(0xE000, 7);
        m.cpu_write(0xC003, 1);
        assert_eq!(lines_to_irq(&mut m, 5), Some(1));
        m.cpu_write(0xE000, 6);
        assert!(!m.irq_pending());
        // "Writing to this register also acknowledges the current pending IRQ", with the
        // IRQ left on too.
        m.cpu_write(0xE000, 7);
        m.cpu_write(0xC003, 1);
        assert_eq!(lines_to_irq(&mut m, 5), Some(1));
        m.cpu_write(0xE000, 7);
        assert!(!m.irq_pending());
        m.cpu_write(0xC003, 1);
        assert_eq!(lines_to_irq(&mut m, 5), Some(1), "and it is still on");
    }

    #[test]
    fn m117_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0x8001, 7);
        m.cpu_write(0xA003, 8);
        m.cpu_write(0xE000, 1);
        m.cpu_write(0xC001, 3);
        m.cpu_write(0xC003, 3);
        assert_eq!(lines_to_irq(&mut m, 1), None);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!((m2.cpu_read(0xA000), m2.ppu_read(0x0C00)), (7, 8));
        assert_eq!(m2.irq_counter, 2);
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut m3 = board();
        let before = m3.save_state();
        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m3.load_state(&bad).is_err(), "another version");
        assert!(m3.load_state(&blob[..blob.len() - 1]).is_err(), "short");
        // No such bit, and an IRQ pending while it is disabled.
        for flags in [0x04, 0x02] {
            let mut bad = blob.clone();
            bad[15] = flags;
            assert!(m3.load_state(&bad).is_err(), "IRQ flags {flags:#04x}");
        }
        assert_eq!(m3.save_state(), before, "a refused state changes nothing");
    }
}
