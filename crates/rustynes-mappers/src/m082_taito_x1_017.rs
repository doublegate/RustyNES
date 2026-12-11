//! Taito X1-017 (iNES mapper 82 and NES 2.0 mapper 552) implementation.
//!
//! A Taito ASIC board (Kyuukyoku Harikiri Koushien, Kyuukyoku Harikiri Stadium
//! III, SD Keiji - Blader). Like the X1-005 it exposes a register window high
//! in `$6000-$7FFF`, but with three protectable 8 KiB PRG-RAM regions, a CHR
//! A12-inversion mode bit, and a distinct CHR-bank-to-PPU mapping. The chip
//! has an IRQ surface ($7EFD-$7EFF) that the licensed games do not use; it is
//! modelled as register storage only (no counter clock), which is sufficient
//! for those titles.
//!
//! Register map (nesdev `INES_Mapper_082.xhtml`):
//!
//! ```text
//!   $7EF0 [CCCC CCC.]  2 KiB CHR bank 0 (value >> 1)
//!   $7EF1 [CCCC CCC.]  2 KiB CHR bank 1 (value >> 1)
//!   $7EF2 [CCCC CCCC]  1 KiB CHR bank 2
//!   $7EF3 [CCCC CCCC]  1 KiB CHR bank 3
//!   $7EF4 [CCCC CCCC]  1 KiB CHR bank 4
//!   $7EF5 [CCCC CCCC]  1 KiB CHR bank 5
//!   $7EF6 [.... ..IM]  I = CHR A12 inversion (bit 1), M = mirroring (bit 0;
//!                      0 = Horizontal, 1 = Vertical)
//!   $7EF7 [VVVV VVVV]  PRG-RAM enable $6000-$67FF (write $CA)
//!   $7EF8 [VVVV VVVV]  PRG-RAM enable $6800-$6FFF (write $69)
//!   $7EF9 [VVVV VVVV]  PRG-RAM enable $7000-$73FF (write $84)
//!   $7EFA [..DC BA..]  8 KiB PRG bank -> $8000 (value >> 2)
//!   $7EFB [..DC BA..]  8 KiB PRG bank -> $A000 (value >> 2)
//!   $7EFC [..DC BA..]  8 KiB PRG bank -> $C000 (value >> 2)
//! ```
//!
//! **CHR mapping (the X1-017 quirk).** When `$7EF6` bit 1 is clear (mode 0) the
//! two 2 KiB banks occupy PPU `$0000-$0FFF` and the four 1 KiB banks
//! `$1000-$1FFF`; when set (mode 1) the layout inverts so the 1 KiB banks land
//! at `$0000-$0FFF` and the 2 KiB banks at `$1000-$1FFF`. The 2 KiB selects are
//! 7-bit and shift right by one during address calculation.
//!
//! The last 8 KiB PRG bank ($E000) is fixed to the final bank.
//!
//! **Mapper 552: the same chip, its PRG bank bits in the order the board
//! wires them (v3.7.4).** Written from `nesdev_wiki/NES_2_0_Mapper_552.xhtml`
//! (a redirect to the "Taito X1-017" page, section "PRG Select 0/1/2"); no
//! reference-emulator source was read. The page draws the two readings of
//! `$7EFA-$7EFC` side by side:
//!
//! ```text
//!   iNES 082:     [xxDC BAxx]  bit 2 = PRG A13, bit 3 = A14, bit 4 = A15, bit 5 = A16
//!   NES 2.0 552:  [xxAB CDxx]  bit 5 = PRG A13, bit 4 = A14, bit 3 = A15,
//!                              bit 2 = A16, bit 1 = A17, bit 0 = A18
//! ```
//!
//! and says "NES 2.0 Mapper 552 represents the actual way the mask ROM is
//! connected and is thus the correct bank order, while iNES Mapper 082
//! represents the bank order as it was understood before January 2020" --
//! "the PRG mask ROM address lines A13-A18 are connected in reverse order".
//! So under 552 the 8 KiB bank number is the low six register bits reversed,
//! `(value & $3F).reverse_bits() >> 2`, and up to 512 KiB is addressable.
//! The page says 82's reading "does not support more than 128 KiB of PRG" on
//! hardware, and that the "bit 6 denotes PRG A17" translation cannot work
//! because bit 6 "is not connected to any ASIC pin". This model's 82 path
//! applies `value >> 2` unmasked, so on an 82 image larger than 128 KiB bits
//! 7-6 do reach further banks (a register write of `$80` selects bank 32 of
//! 64). It is left exactly as it was, so no existing 82 dump moves. The two numbers describe one cartridge
//! dumped in two orders: a 128 KiB 82 image whose 8 KiB bank `b` is moved to
//! bank `rev4(b)` is a 552 image that the same register writes run
//! identically, which `m552_runs_an_82_image_with_its_banks_reordered` pins.
//! Everything else on the page (CHR, mirroring, RAM enables, the unused IRQ)
//! is the shared model below. [`PrgBitOrder`] carries the difference.
//!
//! See `docs/mappers.md` §Mapper coverage matrix.

#![allow(clippy::cast_possible_truncation, clippy::doc_markdown)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperError};
use alloc::{boxed::Box, vec::Vec};
use alloc::{format, vec};

const PRG_BANK_8K: usize = 0x2000;
const CHR_BANK_1K: usize = 0x0400;
const NAMETABLE_SIZE: usize = 0x0400;
const NAMETABLE_SIZE_U16: u16 = 0x0400;
const PRG_RAM_LEN: usize = 0x2000; // one contiguous 8 KiB WRAM window $6000-$7FFF

const RAM_MAGIC0: u8 = 0xCA;
const RAM_MAGIC1: u8 = 0x69;
const RAM_MAGIC2: u8 = 0x84;

const SAVE_STATE_VERSION: u8 = 1;

/// How `$7EFA-$7EFC` map onto PRG A13-A18: the only difference between iNES
/// mapper 82 and NES 2.0 mapper 552 (`NES_2_0_Mapper_552`, "PRG Select
/// 0/1/2").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrgBitOrder {
    /// iNES 82, the pre-2020 reading: `[xxDC BAxx]`, bank = `value >> 2`.
    Mapper82,
    /// NES 2.0 552, the board's wiring: `[xxAB CDxx]` with A13 at bit 5 down
    /// to A18 at bit 0, bank = the low six bits reversed.
    Mapper552,
}

impl PrgBitOrder {
    /// The 8 KiB PRG bank number a `$7EFA-$7EFC` write selects.
    #[must_use]
    pub const fn bank(self, value: u8) -> u8 {
        match self {
            Self::Mapper82 => value >> 2,
            // Reverse D5..D0: D5 -> bank bit 0 (A13) ... D0 -> bank bit 5
            // (A18). `reverse_bits` moves D5 to D2, so shift the two
            // reversed-in D7/D6 positions back out.
            Self::Mapper552 => (value & 0x3F).reverse_bits() >> 2,
        }
    }

    /// The iNES / NES 2.0 mapper number this order belongs to.
    #[must_use]
    pub const fn mapper_id(self) -> u16 {
        match self {
            Self::Mapper82 => 82,
            Self::Mapper552 => 552,
        }
    }
}

/// Taito X1-017 mapper (iNES mapper 82, NES 2.0 mapper 552).
pub struct TaitoX1017 {
    prg_rom: Box<[u8]>,
    chr: Box<[u8]>,
    vram: Box<[u8]>,
    prg_ram: Box<[u8]>,
    chr_is_ram: bool,
    /// 2 KiB CHR bank registers ($7EF0/$7EF1), stored as the 1 KiB-resolution
    /// base (`value >> 1` shifted to 1 KiB units = `(value >> 1) << 1`).
    chr_2k: [u8; 2],
    /// 1 KiB CHR bank registers ($7EF2-$7EF5).
    chr_1k: [u8; 4],
    /// CHR A12 inversion ($7EF6 bit 1).
    chr_invert: bool,
    /// 8 KiB PRG banks for $8000 / $A000 / $C000.
    prg_bank: [u8; 3],
    mirroring: Mirroring,
    /// Per-region PRG-RAM enable latches ($7EF7/$7EF8/$7EF9).
    ram_enable: [u8; 3],
    /// IRQ register surface (latch / control / acknowledge) — stored but the
    /// counter is not clocked (the licensed games never enable it).
    irq_regs: [u8; 2],
    /// Mapper 82 or 552 PRG bit order. Board identity, fixed at construction,
    /// so not part of the save state (a state is only ever loaded into the
    /// same ROM, checked by the `.rns` hash tag).
    prg_order: PrgBitOrder,
}

impl TaitoX1017 {
    /// Construct a new Taito X1-017 mapper with the iNES mapper 82 PRG order.
    ///
    /// # Errors
    ///
    /// Returns [`MapperError::Invalid`] when sizes don't match the constraints.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mirroring: Mirroring,
    ) -> Result<Self, MapperError> {
        Self::with_prg_order(prg_rom, chr_rom, mirroring, PrgBitOrder::Mapper82)
    }

    /// Construct a NES 2.0 mapper 552 board: the X1-017 with its PRG bank
    /// bits in wired order (see the module docs).
    ///
    /// # Errors
    ///
    /// As [`Self::new`].
    pub fn new_m552(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mirroring: Mirroring,
    ) -> Result<Self, MapperError> {
        Self::with_prg_order(prg_rom, chr_rom, mirroring, PrgBitOrder::Mapper552)
    }

    /// Construct either variant.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG is not a non-zero multiple of 8 KiB
    /// or CHR-ROM is not a multiple of 1 KiB.
    pub fn with_prg_order(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mirroring: Mirroring,
        prg_order: PrgBitOrder,
    ) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "Taito-X1-017 PRG-ROM size {} is not a non-zero multiple of 8 KiB",
                prg_rom.len()
            )));
        }
        let chr_is_ram = chr_rom.is_empty();
        let chr: Box<[u8]> = if chr_is_ram {
            vec![0u8; 8 * CHR_BANK_1K].into_boxed_slice()
        } else if chr_rom.len().is_multiple_of(CHR_BANK_1K) {
            chr_rom
        } else {
            return Err(MapperError::Invalid(format!(
                "Taito-X1-017 expects a 1 KiB multiple of CHR; got {} bytes",
                chr_rom.len()
            )));
        };
        Ok(Self {
            prg_rom,
            chr,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            prg_ram: vec![0u8; PRG_RAM_LEN].into_boxed_slice(),
            chr_is_ram,
            chr_2k: [0, 0],
            chr_1k: [0, 0, 0, 0],
            chr_invert: false,
            prg_bank: [0, 1, 2],
            mirroring,
            ram_enable: [0, 0, 0],
            irq_regs: [0, 0],
            prg_order,
        })
    }

    /// Whether the PRG-RAM byte at `addr` ($6000-$73FF) is enabled. The chip
    /// gates three sub-regions independently; the upper $7400-$7DFF is not
    /// RAM-mapped (and $7EF0+ is the register window). We gate the whole
    /// $6000-$7FFF window on the union for read/write simplicity, but honor the
    /// per-region unlock value for each access.
    const fn ram_enabled_for(&self, addr: u16) -> bool {
        match addr {
            0x6000..=0x67FF => self.ram_enable[0] == RAM_MAGIC0,
            0x6800..=0x6FFF => self.ram_enable[1] == RAM_MAGIC1,
            0x7000..=0x73FF => self.ram_enable[2] == RAM_MAGIC2,
            _ => false,
        }
    }

    const fn nametable_offset(&self, addr: u16) -> usize {
        let table = (((addr - 0x2000) / NAMETABLE_SIZE_U16) & 0x03) as u8;
        let local = (addr as usize) & (NAMETABLE_SIZE - 1);
        let physical = self.mirroring.physical_bank(table);
        physical * NAMETABLE_SIZE + local
    }

    fn read_prg(&self, addr: u16) -> u8 {
        let bank_count = (self.prg_rom.len() / PRG_BANK_8K).max(1);
        let slot = (addr >> 13) & 0x03; // 0=$8000,1=$A000,2=$C000,3=$E000
        let bank = match slot {
            0 => self.prg_bank[0] as usize,
            1 => self.prg_bank[1] as usize,
            2 => self.prg_bank[2] as usize,
            _ => bank_count - 1,
        } % bank_count;
        let off = (addr as usize) & (PRG_BANK_8K - 1);
        self.prg_rom[bank * PRG_BANK_8K + off]
    }

    /// Resolve the 1 KiB CHR bank index for one of the eight PPU `$0000-$1FFF`
    /// 1 KiB windows, honoring the A12-inversion mode.
    const fn chr_bank_for_window(&self, window: usize) -> usize {
        // `window` is 0..=7 (PPU addr >> 10). In mode 0 the 2 KiB banks occupy
        // the low half ($0000-$0FFF = windows 0-3) and the 1 KiB banks the high
        // half ($1000-$1FFF = windows 4-7). Mode 1 swaps the halves.
        let low_half = window < 4;
        let use_2k_for_low = !self.chr_invert; // mode 0 -> 2K low; mode 1 -> 1K low
        let in_2k_region = low_half == use_2k_for_low;
        let local = window & 0x03; // 0..=3 within the 4 KiB half
        if in_2k_region {
            // Two 2 KiB banks span this 4 KiB half (windows pair up).
            let base = (self.chr_2k[(local >> 1) & 1] as usize) << 1; // 1K base
            base + (local & 1)
        } else {
            self.chr_1k[local] as usize
        }
    }

    fn chr_offset(&self, addr: u16) -> usize {
        let len = self.chr.len().max(1);
        let window = ((addr >> 10) & 0x07) as usize;
        let base = self.chr_bank_for_window(window) * CHR_BANK_1K;
        (base + (addr as usize & (CHR_BANK_1K - 1))) % len
    }
}

impl Mapper for TaitoX1017 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr, !self.chr_is_ram)
    }

    fn sram(&self) -> &[u8] {
        &self.prg_ram
    }
    fn sram_mut(&mut self) -> &mut [u8] {
        &mut self.prg_ram
    }
    // v2.8.0 Phase 4 — no per-cycle hooks (no IRQ, no audio): the bus
    // skips all four per-CPU-cycle dispatches for this board.
    fn caps(&self) -> MapperCaps {
        MapperCaps::NONE
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x6000..=0x73FF => {
                if self.ram_enabled_for(addr) {
                    self.prg_ram[(addr as usize) - 0x6000]
                } else {
                    0
                }
            }
            0x8000..=0xFFFF => self.read_prg(addr),
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            0x6000..=0x73FF => {
                if self.ram_enabled_for(addr) {
                    self.prg_ram[(addr as usize) - 0x6000] = value;
                }
            }
            0x7EF0 => self.chr_2k[0] = value >> 1,
            0x7EF1 => self.chr_2k[1] = value >> 1,
            0x7EF2 => self.chr_1k[0] = value,
            0x7EF3 => self.chr_1k[1] = value,
            0x7EF4 => self.chr_1k[2] = value,
            0x7EF5 => self.chr_1k[3] = value,
            0x7EF6 => {
                self.chr_invert = (value & 0x02) != 0;
                self.mirroring = if (value & 0x01) != 0 {
                    Mirroring::Vertical
                } else {
                    Mirroring::Horizontal
                };
            }
            0x7EF7 => self.ram_enable[0] = value,
            0x7EF8 => self.ram_enable[1] = value,
            0x7EF9 => self.ram_enable[2] = value,
            0x7EFA => self.prg_bank[0] = self.prg_order.bank(value),
            0x7EFB => self.prg_bank[1] = self.prg_order.bank(value),
            0x7EFC => self.prg_bank[2] = self.prg_order.bank(value),
            0x7EFD => self.irq_regs[0] = value,
            0x7EFE => self.irq_regs[1] = value,
            _ => {}
        }
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => self.chr[self.chr_offset(addr)],
            0x2000..=0x3EFF => self.vram[self.nametable_offset(addr)],
            _ => 0,
        }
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
            0x0000..=0x1FFF => {
                if self.chr_is_ram {
                    let off = self.chr_offset(addr);
                    self.chr[off] = value;
                }
            }
            0x2000..=0x3EFF => {
                let off = self.nametable_offset(addr);
                self.vram[off] = value;
            }
            _ => {}
        }
    }

    fn current_mirroring(&self) -> Mirroring {
        self.mirroring
    }

    fn debug_info(&self) -> crate::mapper::MapperDebugInfo {
        let mut info = crate::mapper::MapperDebugInfo {
            mapper_id: self.prg_order.mapper_id(),
            name: format!("Taito X1-017 ({})", self.prg_order.mapper_id()),
            mirroring: crate::mapper::mirroring_name(self.mirroring),
            ..Default::default()
        };
        info.prg_banks
            .push(("chr_inv".into(), format!("{}", u8::from(self.chr_invert))));
        for (i, b) in self.prg_bank.iter().enumerate() {
            info.prg_banks
                .push((format!("PRG{i}"), format!("{b:#04x}")));
        }
        for (i, b) in self.chr_2k.iter().enumerate() {
            info.chr_banks
                .push((format!("CHR2K{i}"), format!("{b:#04x}")));
        }
        for (i, b) in self.chr_1k.iter().enumerate() {
            info.chr_banks
                .push((format!("CHR1K{i}"), format!("{b:#04x}")));
        }
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(
            17 + PRG_RAM_LEN + self.vram.len() + if self.chr_is_ram { self.chr.len() } else { 0 },
        );
        out.push(SAVE_STATE_VERSION);
        out.extend_from_slice(&self.chr_2k);
        out.extend_from_slice(&self.chr_1k);
        out.push(u8::from(self.chr_invert));
        out.extend_from_slice(&self.prg_bank);
        out.push(match self.mirroring {
            Mirroring::Vertical => 1,
            _ => 0,
        });
        out.extend_from_slice(&self.ram_enable);
        out.extend_from_slice(&self.irq_regs);
        out.extend_from_slice(&self.prg_ram);
        out.extend_from_slice(&self.vram);
        if self.chr_is_ram {
            out.extend_from_slice(&self.chr);
        }
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let need_chr = if self.chr_is_ram { self.chr.len() } else { 0 };
        let expected = 17 + PRG_RAM_LEN + self.vram.len() + need_chr;
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        self.chr_2k.copy_from_slice(&data[1..3]);
        self.chr_1k.copy_from_slice(&data[3..7]);
        self.chr_invert = data[7] != 0;
        self.prg_bank.copy_from_slice(&data[8..11]);
        self.mirroring = if data[11] == 1 {
            Mirroring::Vertical
        } else {
            Mirroring::Horizontal
        };
        self.ram_enable.copy_from_slice(&data[12..15]);
        self.irq_regs.copy_from_slice(&data[15..17]);
        let mut cursor = 17;
        self.prg_ram
            .copy_from_slice(&data[cursor..cursor + PRG_RAM_LEN]);
        cursor += PRG_RAM_LEN;
        self.vram
            .copy_from_slice(&data[cursor..cursor + self.vram.len()]);
        cursor += self.vram.len();
        if self.chr_is_ram {
            self.chr
                .copy_from_slice(&data[cursor..cursor + self.chr.len()]);
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation)]
mod tests {
    use super::*;

    fn synth_prg(banks_8k: usize) -> Box<[u8]> {
        let mut v = vec![0u8; banks_8k * PRG_BANK_8K];
        for b in 0..banks_8k {
            v[b * PRG_BANK_8K] = b as u8;
        }
        v.into_boxed_slice()
    }

    fn synth_chr_1k(banks: usize) -> Box<[u8]> {
        let mut v = vec![0u8; banks * CHR_BANK_1K];
        for b in 0..banks {
            v[b * CHR_BANK_1K] = b as u8;
        }
        v.into_boxed_slice()
    }

    #[test]
    fn prg_banks_value_shifted_and_fixed_tail() {
        let mut m = TaitoX1017::new(synth_prg(16), synth_chr_1k(8), Mirroring::Horizontal).unwrap();
        // PRG bank value is value >> 2. Write 0x0C -> bank 3.
        m.cpu_write(0x7EFA, 0x0C);
        assert_eq!(m.cpu_read(0x8000), 3);
        m.cpu_write(0x7EFB, 0x10); // bank 4
        assert_eq!(m.cpu_read(0xA000), 4);
        m.cpu_write(0x7EFC, 0x14); // bank 5
        assert_eq!(m.cpu_read(0xC000), 5);
        // $E000 fixed to last bank (16 banks -> bank 15).
        assert_eq!(m.cpu_read(0xE000), 15);
    }

    #[test]
    fn chr_2k_value_shifted_mode0() {
        let mut m = TaitoX1017::new(synth_prg(8), synth_chr_1k(16), Mirroring::Horizontal).unwrap();
        // Mode 0 (default): 2K banks at $0000-$0FFF, 1K banks at $1000-$1FFF.
        // $7EF0 value 8 -> chr_2k base = 8>>1 = 4 -> 1K base 8; window 0 = bank 8.
        m.cpu_write(0x7EF0, 8);
        assert_eq!(m.ppu_read(0x0000), 8);
        assert_eq!(m.ppu_read(0x0400), 9); // second 1K of the 2K bank
        m.cpu_write(0x7EF1, 10); // base = 5 -> 1K base 10
        assert_eq!(m.ppu_read(0x0800), 10);
        assert_eq!(m.ppu_read(0x0C00), 11);
        // 1K banks in the high half.
        m.cpu_write(0x7EF2, 12);
        assert_eq!(m.ppu_read(0x1000), 12);
        m.cpu_write(0x7EF5, 15);
        assert_eq!(m.ppu_read(0x1C00), 15);
    }

    #[test]
    fn chr_a12_inversion_swaps_halves() {
        let mut m = TaitoX1017::new(synth_prg(8), synth_chr_1k(16), Mirroring::Horizontal).unwrap();
        m.cpu_write(0x7EF0, 8); // 2K bank -> base 8
        m.cpu_write(0x7EF2, 12); // 1K bank
        // Mode 1: 1K banks at low half, 2K banks at high half.
        m.cpu_write(0x7EF6, 0x02);
        assert_eq!(m.ppu_read(0x0000), 12); // 1K bank now at $0000
        assert_eq!(m.ppu_read(0x1000), 8); // 2K bank now at $1000
        assert_eq!(m.ppu_read(0x1400), 9);
    }

    #[test]
    fn mirroring_register_bit0() {
        let mut m = TaitoX1017::new(synth_prg(4), synth_chr_1k(8), Mirroring::Horizontal).unwrap();
        m.cpu_write(0x7EF6, 0x01); // bit 0 set -> Vertical
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        m.cpu_write(0x7EF6, 0x00); // -> Horizontal
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
    }

    #[test]
    fn prg_ram_per_region_unlock() {
        let mut m = TaitoX1017::new(synth_prg(4), synth_chr_1k(8), Mirroring::Horizontal).unwrap();
        // Region 0 ($6000-$67FF) needs $CA.
        m.cpu_write(0x6000, 0x55);
        assert_eq!(m.cpu_read(0x6000), 0);
        m.cpu_write(0x7EF7, RAM_MAGIC0);
        m.cpu_write(0x6000, 0x55);
        assert_eq!(m.cpu_read(0x6000), 0x55);
        // Region 2 ($7000-$73FF) needs $84, not $CA.
        m.cpu_write(0x7EF7, RAM_MAGIC2);
        m.cpu_write(0x7000, 0x66);
        assert_eq!(m.cpu_read(0x7000), 0);
        m.cpu_write(0x7EF9, RAM_MAGIC2);
        m.cpu_write(0x7000, 0x66);
        assert_eq!(m.cpu_read(0x7000), 0x66);
    }

    /// `NES_2_0_Mapper_552`, "PRG Select 0/1/2": `[xxAB CDxx]`, bit 5 = PRG
    /// A13, bit 4 = A14, bit 3 = A15, bit 2 = A16, bit 1 = A17, bit 0 = A18.
    /// Each register bit alone selects the bank with that one address line
    /// high, in all three windows; `$E000` stays the last bank.
    #[test]
    fn m552_prg_register_bits_are_wired_in_reverse() {
        let mut m =
            TaitoX1017::new_m552(synth_prg(64), synth_chr_1k(8), Mirroring::Horizontal).unwrap();
        // (register value, bank): D5 -> A13 (bank 1) ... D0 -> A18 (bank 32).
        let cases = [
            (0x20u8, 1u8),
            (0x10, 2),
            (0x08, 4),
            (0x04, 8),
            (0x02, 16),
            (0x01, 32),
            (0x3F, 63),
            (0x00, 0),
        ];
        for (value, bank) in cases {
            for (reg, window) in [(0x7EFAu16, 0x8000u16), (0x7EFB, 0xA000), (0x7EFC, 0xC000)] {
                m.cpu_write(reg, value);
                assert_eq!(
                    m.cpu_read(window),
                    bank,
                    "552: {value:#04x} at {reg:#06x} must map bank {bank} at {window:#06x}"
                );
            }
        }
        // D7-D6 are not connected: they select nothing.
        m.cpu_write(0x7EFA, 0xE0);
        assert_eq!(m.cpu_read(0x8000), 1);
        assert_eq!(m.cpu_read(0xE000), 63);
    }

    /// Mapper 82 keeps its `value >> 2` reading: the same writes that select
    /// banks 1/2/4/8 under 82 are D2/D3/D4/D5, the reverse of 552's.
    #[test]
    fn m082_order_is_unchanged_by_the_552_variant() {
        let mut m = TaitoX1017::new(synth_prg(16), synth_chr_1k(8), Mirroring::Horizontal).unwrap();
        for (value, bank) in [(0x04u8, 1u8), (0x08, 2), (0x10, 4), (0x20, 8), (0x3C, 15)] {
            m.cpu_write(0x7EFA, value);
            assert_eq!(m.cpu_read(0x8000), bank, "82: {value:#04x}");
        }
        assert_eq!(PrgBitOrder::Mapper82.mapper_id(), 82);
        assert_eq!(m.debug_info().mapper_id, 82);
    }

    /// The page's point, as a property: a 128 KiB cartridge dumped in mapper
    /// 82's order and in its wired (552) order differ by the permutation
    /// `rev4` on the 8 KiB bank number, and the same register writes read the
    /// same bytes from both. Every value a 128 KiB 82 game can write
    /// (`b << 2`, `b` in 0..16) is checked in every window.
    #[test]
    fn m552_runs_an_82_image_with_its_banks_reordered() {
        const fn rev4(b: usize) -> usize {
            ((b & 1) << 3) | ((b & 2) << 1) | ((b & 4) >> 1) | ((b & 8) >> 3)
        }
        let mut image_82 = vec![0u8; 16 * PRG_BANK_8K];
        for (i, byte) in image_82.iter_mut().enumerate() {
            *byte = (i.wrapping_mul(31) ^ (i >> 13)) as u8;
        }
        let mut image_552 = vec![0u8; image_82.len()];
        for b in 0..16 {
            let p = rev4(b);
            image_552[p * PRG_BANK_8K..(p + 1) * PRG_BANK_8K]
                .copy_from_slice(&image_82[b * PRG_BANK_8K..(b + 1) * PRG_BANK_8K]);
        }
        let mut m82 = TaitoX1017::new(
            image_82.into_boxed_slice(),
            synth_chr_1k(8),
            Mirroring::Horizontal,
        )
        .unwrap();
        let mut m552 = TaitoX1017::new_m552(
            image_552.into_boxed_slice(),
            synth_chr_1k(8),
            Mirroring::Horizontal,
        )
        .unwrap();
        for b in 0..16u8 {
            for reg in [0x7EFAu16, 0x7EFB, 0x7EFC] {
                m82.cpu_write(reg, b << 2);
                m552.cpu_write(reg, b << 2);
            }
            for addr in (0x8000u16..=0xFFFF).step_by(0x0101) {
                assert_eq!(
                    m82.cpu_read(addr),
                    m552.cpu_read(addr),
                    "bank value {b} at {addr:#06x}"
                );
            }
        }
    }

    #[test]
    fn m552_save_state_round_trip_and_identity() {
        let mut m =
            TaitoX1017::new_m552(synth_prg(64), synth_chr_1k(16), Mirroring::Horizontal).unwrap();
        m.cpu_write(0x7EFA, 0x01); // bank 32
        m.cpu_write(0x7EFB, 0x22); // A13 + A17 = bank 17
        m.cpu_write(0x7EF6, 0x01);
        let blob = m.save_state();
        let mut m2 =
            TaitoX1017::new_m552(synth_prg(64), synth_chr_1k(16), Mirroring::Horizontal).unwrap();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0x8000), 32);
        assert_eq!(m2.cpu_read(0xA000), 17);
        assert_eq!(m2.current_mirroring(), Mirroring::Vertical);
        let info = m2.debug_info();
        assert_eq!(info.mapper_id, 552);
        assert_eq!(info.name, "Taito X1-017 (552)");
    }

    #[test]
    fn save_state_round_trip() {
        let mut m =
            TaitoX1017::new(synth_prg(16), synth_chr_1k(16), Mirroring::Horizontal).unwrap();
        m.cpu_write(0x7EFA, 0x10);
        m.cpu_write(0x7EF0, 8);
        m.cpu_write(0x7EF6, 0x03); // invert + vertical
        m.cpu_write(0x7EF7, RAM_MAGIC0);
        m.cpu_write(0x6010, 0x99);
        let blob = m.save_state();
        let mut m2 =
            TaitoX1017::new(synth_prg(16), synth_chr_1k(16), Mirroring::Horizontal).unwrap();
        m2.load_state(&blob).unwrap();
        assert_eq!(m.cpu_read(0x8000), m2.cpu_read(0x8000));
        assert_eq!(m.ppu_read(0x1000), m2.ppu_read(0x1000));
        assert_eq!(m.current_mirroring(), m2.current_mirroring());
        assert_eq!(m2.cpu_read(0x6010), 0x99);
    }
}
