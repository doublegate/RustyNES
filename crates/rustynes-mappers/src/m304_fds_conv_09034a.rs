// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 304: an FDS-to-cartridge conversion board with a CPU-cycle IRQ,
//! UNIF UNL-SMB2J (PCB 09-034A according to the page) (v3.8.0).
//!
//! Written from the vendored `NESdev` page `NES_2.0_Mapper_304` (local mirror
//! of 2026-06-15); no reference-emulator source was read.
//!
//! ```text
//!   CPU $6000-$7FFF:  8 KiB switchable PRG-ROM bank, #4 or #5
//!   CPU $8000-$FFFF: 32 KiB PRG-ROM bank #0
//!   PPU $0000-$1FFF:  8 KiB unbanked CHR-ROM or CHR-RAM
//!
//!   $4042-$4055 read   $FF ("rather than open bus")
//!   $4027 write        D~[.... ...B]  0 = bank 4, 1 = bank 5 at $6000
//!   $4068 write        D~[.... ...I]  0 = disable, acknowledge, reset counter
//!                                     1 = enable
//! ```
//!
//! **Address arithmetic.** "On games with only 32 KiB ROM, $6000-$7FFF will (as
//! usual) wrap to banks #0 and #1", so the bank number is taken modulo the image's
//! 8 KiB count. A 40 KiB image has only bank 4, its own 8 KiB chip, which answers
//! for bank 5 too: `unif.rs` repeats the chip of a UNIF file, and the read does the
//! same for a NES 2.0 file of that size.
//!
//! **IRQ.** "When enabled, IRQ counter increases on every M2 cycle until it reaches
//! 5750, upon which an IRQ is fired." The line stays asserted until `$4068` is
//! written with bit 0 clear, the only documented acknowledge. The page adds that
//! it attributes the figure to an emulator and that a hardware recording suggests
//! the real board's counter may not work at all; the documented counter is what
//! runs here.
//!
//! **The board name is ambiguous.** The page says UNL-SMB2J is used "along with the
//! entirely-different INES Mapper 043 and NES 2.0 Mapper 311". Those images are
//! larger than the 48 KiB this board can address and are refused.
//!
//! Choices the page does not make:
//!
//! - **Address masks** are "unknown", so only the listed addresses answer.
//! - **Mirroring** is the header's; the page documents no register.
//! - **Power-on and reset.** Every register powers on at 0 and a console reset
//!   keeps it (the trait default); the page gives neither.
//!
//! `BestEffort` (ADR 0011): written from the page, booted on local dumps only
//! (`docs/mappers.md`), with no accuracy gate behind it.

// `struct_excessive_bools`: three register bits and the CHR-RAM flag are
// independent lines, not one state.
#![allow(clippy::cast_possible_truncation, clippy::struct_excessive_bools)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_8K: usize = 0x2000;
const CHR_BANK_8K: usize = 0x2000;
/// M2 cycles from enabling the counter to the IRQ.
const IRQ_CYCLES: u16 = 5750;
const NAMETABLE_SIZE: usize = 0x0400;
const SAVE_STATE_VERSION: u8 = 1;
/// The save state's version byte and registers, before the RAM blocks.
const STATE_HEAD: usize = 6;

/// Mapper 304 (UNL-SMB2J).
pub struct FdsConv09034a {
    prg_rom: Box<[u8]>,
    /// CHR-ROM, or 8 KiB of CHR-RAM when the image has none.
    chr: Box<[u8]>,
    chr_is_ram: bool,
    vram: Box<[u8]>,
    /// The header's mirroring; no register changes it.
    mirroring: Mirroring,
    /// `$4027` bit 0: bank 5, not 4, at `$6000`.
    bank5: bool,
    /// `$4068` bit 0.
    irq_enabled: bool,
    /// Counts M2 cycles up to [`IRQ_CYCLES`] while enabled.
    irq_counter: u16,
    /// The IRQ line.
    irq_pending: bool,
}

impl FdsConv09034a {
    /// Construct the board.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a multiple of 8 KiB from 32 to
    /// 48 KiB, or CHR-ROM is not a multiple of 8 KiB.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mirroring: Mirroring,
    ) -> Result<Self, MapperError> {
        if !(4 * PRG_BANK_8K..=6 * PRG_BANK_8K).contains(&prg_rom.len())
            || !prg_rom.len().is_multiple_of(PRG_BANK_8K)
        {
            return Err(MapperError::Invalid(format!(
                "mapper 304 PRG-ROM size {} is not a multiple of 8 KiB from 32 to 48 KiB",
                prg_rom.len()
            )));
        }
        if !chr_rom.len().is_multiple_of(CHR_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 304 CHR-ROM size {} is not a multiple of 8 KiB",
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
            mirroring,
            bank5: false,
            irq_enabled: false,
            irq_counter: 0,
            irq_pending: false,
        })
    }

    /// CHR is unbanked.
    #[allow(clippy::unused_self)]
    const fn chr_bank(&self) -> usize {
        0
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

impl Mapper for FdsConv09034a {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr, !self.chr_is_ram)
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::CYCLE_IRQ
    }

    /// No mirroring register is documented, so a per-game correction of a
    /// wrong header bit is safe.
    fn has_hardwired_mirroring(&self) -> bool {
        true
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        addr < 0x6000 && !(0x4042..=0x4055).contains(&addr)
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x4042..=0x4055 => 0xFF,
            0x6000..=0x7FFF => {
                let bank = match self.prg_rom.len() / PRG_BANK_8K {
                    5 => 4,
                    count => (4 | usize::from(self.bank5)) % count,
                };
                self.prg_rom[bank * PRG_BANK_8K + usize::from(addr - 0x6000)]
            }
            0x8000..=0xFFFF => self.prg_rom[usize::from(addr - 0x8000)],
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            0x4027 => self.bank5 = value & 0x01 != 0,
            0x4068 => {
                self.irq_enabled = value & 0x01 != 0;
                if !self.irq_enabled {
                    self.irq_counter = 0;
                    self.irq_pending = false;
                }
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

    fn notify_cpu_cycle(&mut self) {
        if self.irq_enabled && self.irq_counter < IRQ_CYCLES {
            self.irq_counter += 1;
            if self.irq_counter == IRQ_CYCLES {
                self.irq_pending = true;
            }
        }
    }

    fn irq_pending(&self) -> bool {
        self.irq_pending
    }

    fn current_mirroring(&self) -> Mirroring {
        self.mirroring
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 304,
            name: "UNL-SMB2J, PCB 09-034A (304)".into(),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        info.prg_banks
            .push(("bank5".into(), format!("{}", self.bank5)));
        info.irq_state
            .push(("irq_enabled".into(), format!("{}", self.irq_enabled)));
        info.irq_state
            .push(("irq_counter".into(), format!("{}", self.irq_counter)));
        info.irq_state
            .push(("irq_pending".into(), format!("{}", self.irq_pending)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(STATE_HEAD + self.vram.len() + self.chr_ram_len());
        out.push(SAVE_STATE_VERSION);
        out.push(u8::from(self.bank5));
        out.push(u8::from(self.irq_enabled));
        out.extend_from_slice(&self.irq_counter.to_le_bytes());
        out.push(u8::from(self.irq_pending));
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
        let irq_counter = u16::from_le_bytes([data[3], data[4]]);
        if data[1] > 1 || data[2] > 1 || irq_counter > IRQ_CYCLES || data[5] > 1 {
            return Err(MapperError::Invalid(format!(
                "mapper 304 register state {:02x?} is not one the board holds",
                &data[1..STATE_HEAD]
            )));
        }
        self.bank5 = data[1] != 0;
        self.irq_enabled = data[2] != 0;
        self.irq_counter = irq_counter;
        self.irq_pending = data[5] != 0;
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

impl FdsConv09034a {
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

    fn with(len: usize) -> FdsConv09034a {
        FdsConv09034a::new(banked(len, PRG_BANK_8K), Box::new([]), Mirroring::Vertical).unwrap()
    }

    fn board() -> FdsConv09034a {
        with(48 * 1024)
    }

    #[test]
    fn m304_prg_windows() {
        let mut m = board();
        assert_eq!(
            (m.cpu_read(0x6000), m.cpu_read(0x8000), m.cpu_read(0xE000)),
            (4, 0, 3)
        );
        m.cpu_write(0x4027, 0xFF);
        assert_eq!((m.cpu_read(0x6000), m.cpu_read(0x8000)), (5, 0));
        m.cpu_write(0x4027, 0xFE);
        assert_eq!(m.cpu_read(0x6000), 4);
        // 40 KiB: the 8 KiB chip answers for both banks, whether the image is a
        // UNIF file (`unif.rs` repeats the chip) or a NES 2.0 file of that size.
        let mut one_chip = with(40 * 1024);
        assert_eq!(one_chip.cpu_read(0x6000), 4);
        one_chip.cpu_write(0x4027, 1);
        assert_eq!(one_chip.cpu_read(0x6000), 4, "bank 5 repeats bank 4");
        let mut small = with(32 * 1024);
        assert_eq!(small.cpu_read(0x6000), 0, "32 KiB wraps to banks 0 and 1");
        small.cpu_write(0x4027, 1);
        assert_eq!(small.cpu_read(0x6000), 1);
    }

    /// "Reading from these addresses must return $FF rather than open bus."
    #[test]
    fn m304_unknown_registers_read_ff() {
        let mut m = board();
        for a in 0x4042..=0x4055u16 {
            assert!(!m.cpu_read_unmapped(a));
            assert_eq!(m.cpu_read(a), 0xFF, "{a:#06x}");
        }
        assert!(m.cpu_read_unmapped(0x4041) && m.cpu_read_unmapped(0x4056));
    }

    /// The IRQ rises on the 5,750th cycle and holds until bit 0 is cleared.
    #[test]
    fn m304_irq_counts_5750_cycles() {
        let mut m = board();
        for _ in 0..6000 {
            m.notify_cpu_cycle();
        }
        assert!(!m.irq_pending(), "disabled at power-on");
        m.cpu_write(0x4068, 1);
        for _ in 0..5749 {
            m.notify_cpu_cycle();
        }
        assert!(!m.irq_pending());
        m.notify_cpu_cycle();
        assert!(m.irq_pending());
        m.notify_cpu_cycle();
        assert!(m.irq_pending(), "held until acknowledged");
        m.cpu_write(0x4068, 0);
        assert!(!m.irq_pending());
        assert_eq!(m.irq_counter, 0, "disabling resets the counter");
    }

    /// CHR-ROM is fixed and read-only; the larger images that share the UNIF
    /// name are refused.
    #[test]
    fn m304_chr_variants_and_refusals() {
        let new =
            |len, chr| FdsConv09034a::new(banked(len, PRG_BANK_8K), chr, Mirroring::Horizontal);
        let mut m = new(0x8000, vec![0x5A; 0x2000].into_boxed_slice()).unwrap();
        m.ppu_write(0, 0);
        assert_eq!(m.ppu_read(0), 0x5A);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        assert!(new(80 * 1024, Box::new([])).is_err());
        assert!(new(16 * 1024, Box::new([])).is_err());
    }

    #[test]
    fn m304_state_round_trips_and_refuses_bad_data() {
        let mut m = board();
        m.cpu_write(0x4027, 1);
        m.cpu_write(0x4068, 1);
        for _ in 0..5750 {
            m.notify_cpu_cycle();
        }
        m.ppu_write(0x0007, 0x42);
        m.ppu_write(0x2001, 0x77);
        let blob = m.save_state();
        let mut m2 = board();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0x6000), 5);
        assert!(m2.irq_pending());
        assert_eq!(m2.ppu_read(0x0007), 0x42);
        assert_eq!(m2.ppu_read(0x2001), 0x77);
        assert_eq!(m2.save_state(), blob);

        let mut bad = blob.clone();
        bad[0] = SAVE_STATE_VERSION + 1;
        assert!(m2.load_state(&bad).is_err(), "another version");
        assert!(m2.load_state(&blob[..blob.len() - 1]).is_err(), "short");
        let mut bad = blob.clone();
        bad[4] = 0xFF;
        let before = m2.save_state();
        assert!(
            m2.load_state(&bad).is_err(),
            "a value the latch cannot hold"
        );
        assert_eq!(m2.save_state(), before, "a refused state changes nothing");
    }
}
