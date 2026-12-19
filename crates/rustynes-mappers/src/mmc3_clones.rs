// SPDX-License-Identifier: GPL-3.0-or-later
//
// Provenance: several MMC3-clone boards (e.g. Waixing Mapper 253 and the `InvertPrgBits` transform) are derived from Mesen2 (GPL-3.0-or-later), `Waixing/Mapper253.h` and the MMC3-variant sources. See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the complete, audited derivation record.
//! MMC3-clone ASICs: mappers 44, 49, 52, 115, 134, 189, 205, 238, 245, 348,
//! 366 and relatives.
//!
//! Unlicensed manufacturers cloned the MMC3 more than any other Nintendo
//! ASIC, because it was the cheapest way to run existing MMC3 games off a
//! multicart. The clones keep the MMC3 register protocol and its A12-driven
//! scanline IRQ counter *exactly*, and add an outer bank register that
//! selects which 128/256/512 KiB "cartridge" the inner MMC3 sees.
//!
//! That is why this is one implementation with a board discriminant
//! ([`CloneBoard`]) rather than eleven: the shared [`Mmc3Clone`] core carries
//! the real MMC3 behaviour, and each board contributes only its outer-register
//! decode. Getting the IRQ timing right once benefits all of them.
//!
//! The genuine Nintendo MMC3 is in `m004_mmc3.rs`.
//!
//! A best-effort (Tier-2) board: register-decode correctness verified against
//! the reference emulators (`Mesen2`, `GeraNES`) and the nesdev wiki, with no
//! commercial-oracle ROM in the tree. Banking math is direct slice indexing and
//! every bank select wraps with `% count`, so a register write can never index
//! out of bounds -- required for the `#![no_std]` chip stack, which cannot
//! afford a panic on a register access.
//!
//! See `tier.rs` (`MapperTier::BestEffort`), `docs/adr/0011-mapper-tiering.md`,
//! and `docs/mappers.md` §Mapper coverage matrix.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_lossless,
    clippy::match_same_arms,
    clippy::doc_markdown,
    clippy::similar_names,
    clippy::too_many_lines,
    clippy::missing_const_for_fn,
    clippy::struct_excessive_bools,
    clippy::bool_to_int_with_if
)]

use crate::a12_filter::A12RiseFilter;
use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperError};
use alloc::{boxed::Box, format, string::String, vec, vec::Vec};

const PRG_BANK_8K: usize = 0x2000;
const CHR_BANK_1K: usize = 0x0400;
const NAMETABLE_SIZE: usize = 0x0400;
const NAMETABLE_SIZE_U16: u16 = 0x0400;

/// v2 (v2.7.2) appends the board's WRAM (mapper 245 only today); v3 (v2.9.7)
/// packs the A12 filter into the old `last_a12` byte. Only v3 loads since
/// v2.9.8 (ADR 0042); v1 used to load with the WRAM zeroed and v1/v2 with a
/// bare A12 level.
const SAVE_STATE_VERSION: u8 = 3;
/// Mapper 245's own version (v3.8.0). Its CHR-RAM is stored unbanked since then;
/// a v3 state could hold it with the pattern tables swapped, and an IRQ the board
/// cannot raise, so those are refused.
const SAVE_STATE_VERSION_M245: u8 = 4;

// ---------------------------------------------------------------------------
// Shared nametable helper (mirrors the one in the other simple-mapper modules).
// ---------------------------------------------------------------------------

const fn nametable_offset(addr: u16, mirroring: Mirroring) -> usize {
    let table = (((addr - 0x2000) / NAMETABLE_SIZE_U16) & 0x03) as u8;
    let local = (addr as usize) & (NAMETABLE_SIZE - 1);
    let physical = mirroring.physical_bank(table);
    physical * NAMETABLE_SIZE + local
}

const fn mirroring_to_byte(m: Mirroring) -> u8 {
    match m {
        Mirroring::Horizontal => 0,
        Mirroring::Vertical => 1,
        Mirroring::SingleScreenA => 2,
        Mirroring::SingleScreenB => 3,
        Mirroring::FourScreen => 4,
        Mirroring::MapperControlled => 5,
    }
}

const fn byte_to_mirroring(b: u8, fallback: Mirroring) -> Mirroring {
    match b {
        0 => Mirroring::Horizontal,
        1 => Mirroring::Vertical,
        2 => Mirroring::SingleScreenA,
        3 => Mirroring::SingleScreenB,
        4 => Mirroring::FourScreen,
        5 => Mirroring::MapperControlled,
        _ => fallback,
    }
}

// ===========================================================================
// Mmc3Clone — reusable MMC3-style core for the clone boards.
//
// The MMC3 register protocol (NES 2.0 mapper 4):
//   $8000 even : bank-select (low 3 bits = R index, bit 6 = PRG mode,
//                bit 7 = CHR mode).
//   $8001 odd  : bank-data (the value loaded into the selected R register).
//   $A000 even : mirroring (bit 0: 0 = vertical, 1 = horizontal).
//   $C000 even : IRQ latch (reload value).
//   $C001 odd  : IRQ reload (force a reload on the next A12 rise).
//   $E000 even : IRQ disable + acknowledge.
//   $E001 odd  : IRQ enable.
//
// The A12 IRQ counter clocks on every PPU A12 rising edge: if the counter is 0
// or a reload is pending, it reloads from the latch; otherwise it decrements.
// After the update, if the counter is 0 and IRQs are enabled, the IRQ asserts.
// ===========================================================================

/// A reusable MMC3-style banking + A12-IRQ core for the clone boards.
struct Mmc3Clone {
    regs: [u8; 8],
    bank_select: u8,
    prg_mode: bool,
    chr_mode: bool,
    mirroring: Mirroring,
    irq_counter: u8,
    irq_latch: u8,
    irq_reload: bool,
    irq_enabled: bool,
    irq_pending: bool,
    /// v2.9.7 — MMC3's A12 rise filter (see `a12_filter`): the counter
    /// clocks once per scanline on the eight-pulse stream the PPU reports.
    a12: A12RiseFilter,
    prg_count_8k: usize,
    chr_count_1k: usize,
}

impl Mmc3Clone {
    const SAVE_LEN: usize = 8 + 10;
    /// Where [`Self::save`] puts `irq_pending`.
    const IRQ_PENDING_AT: usize = 16;

    fn new(prg_count_8k: usize, chr_count_1k: usize, mirroring: Mirroring) -> Self {
        Self {
            regs: [0; 8],
            bank_select: 0,
            prg_mode: false,
            chr_mode: false,
            mirroring,
            irq_counter: 0,
            irq_latch: 0,
            irq_reload: false,
            irq_enabled: false,
            irq_pending: false,
            a12: A12RiseFilter::new(),
            prg_count_8k: prg_count_8k.max(1),
            chr_count_1k: chr_count_1k.max(1),
        }
    }

    /// Handle a write to the `$8000-$FFFF` MMC3 register space.
    fn write_register(&mut self, addr: u16, value: u8) {
        match addr & 0xE001 {
            0x8000 => {
                self.bank_select = value & 0x07;
                self.prg_mode = value & 0x40 != 0;
                self.chr_mode = value & 0x80 != 0;
            }
            0x8001 => {
                let idx = (self.bank_select & 0x07) as usize;
                self.regs[idx] = value;
            }
            0xA000 => {
                self.mirroring = if value & 0x01 == 0 {
                    Mirroring::Vertical
                } else {
                    Mirroring::Horizontal
                };
            }
            0xC000 => self.irq_latch = value,
            0xC001 => {
                self.irq_counter = 0;
                self.irq_reload = true;
            }
            0xE000 => {
                self.irq_enabled = false;
                self.irq_pending = false;
            }
            0xE001 => self.irq_enabled = true,
            _ => {}
        }
    }

    /// The base 8 KiB PRG bank for CPU slot 0..=3 ($8000/$A000/$C000/$E000),
    /// before any wrapper outer-bank transform. Mirrors the MMC3 PRG layout.
    fn prg_bank(&self, slot: usize) -> usize {
        let last = self.prg_count_8k - 1;
        let second_last = last.saturating_sub(1);
        let r6 = self.regs[6] as usize;
        let r7 = self.regs[7] as usize;
        match (slot, self.prg_mode) {
            (0, false) => r6,
            (0, true) => second_last,
            (1, _) => r7,
            (2, false) => second_last,
            (2, true) => r6,
            (3, _) => last,
            _ => 0,
        }
    }

    /// The base 1 KiB CHR bank for PPU 1 KiB slot 0..=7, before any wrapper
    /// outer-bank transform. Mirrors the MMC3 CHR layout (2 KiB R0/R1 +
    /// 1 KiB R2-R5, swapped by `chr_mode`).
    fn chr_bank(&self, slot: usize) -> usize {
        let banks: [usize; 8] = if self.chr_mode {
            [
                self.regs[2] as usize,
                self.regs[3] as usize,
                self.regs[4] as usize,
                self.regs[5] as usize,
                self.regs[0] as usize & !1,
                (self.regs[0] as usize & !1) | 1,
                self.regs[1] as usize & !1,
                (self.regs[1] as usize & !1) | 1,
            ]
        } else {
            [
                self.regs[0] as usize & !1,
                (self.regs[0] as usize & !1) | 1,
                self.regs[1] as usize & !1,
                (self.regs[1] as usize & !1) | 1,
                self.regs[2] as usize,
                self.regs[3] as usize,
                self.regs[4] as usize,
                self.regs[5] as usize,
            ]
        };
        banks[slot & 0x07]
    }

    /// Clock the A12 IRQ counter on a PPU A12 transition.
    fn notify_a12(&mut self, level: bool) {
        // v2.9.7 — MMC3's filter; see `a12_filter` for why a bare
        // rising-edge test is no longer enough.
        if !self.a12.edge(level) {
            return;
        }
        if self.irq_counter == 0 || self.irq_reload {
            self.irq_counter = self.irq_latch;
            self.irq_reload = false;
        } else {
            self.irq_counter = self.irq_counter.wrapping_sub(1);
        }
        if self.irq_counter == 0 && self.irq_enabled {
            self.irq_pending = true;
        }
    }

    fn save(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.regs);
        out.push(self.bank_select);
        out.push(u8::from(self.prg_mode));
        out.push(u8::from(self.chr_mode));
        out.push(mirroring_to_byte(self.mirroring));
        out.push(self.irq_counter);
        out.push(self.irq_latch);
        out.push(u8::from(self.irq_reload));
        out.push(u8::from(self.irq_enabled));
        out.push(u8::from(self.irq_pending));
        out.push(self.a12.to_byte());
    }

    fn load(&mut self, data: &[u8]) {
        self.regs.copy_from_slice(&data[0..8]);
        self.bank_select = data[8];
        self.prg_mode = data[9] != 0;
        self.chr_mode = data[10] != 0;
        self.mirroring = byte_to_mirroring(data[11], self.mirroring);
        self.irq_counter = data[12];
        self.irq_latch = data[13];
        self.irq_reload = data[14] != 0;
        self.irq_enabled = data[15] != 0;
        self.irq_pending = data[Self::IRQ_PENDING_AT] != 0;
        self.a12 = A12RiseFilter::from_byte(data[17]);
    }
}

/// Which clone board's outer-bank transform [`Mmc3CloneMapper`] applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CloneBoard {
    /// Mapper 44 — 7-block selector via `$A001`.
    M44,
    /// Mapper 49 — `$6000` outer block-select with a simplified-PRG mode bit.
    M49,
    /// Mapper 52 — `$6000` outer-block / PRG+CHR-size selector.
    M52,
    /// Mapper 115 — `$5000`/`$4100` PRG-override + CHR outer-256K register.
    M115,
    /// Mapper 134 — `$6001` PRG (bit 1) + CHR (bit 5) 256 KiB outer bank.
    M134,
    /// Mapper 189 — `$4120-$7FFF` 32 KiB PRG select (overrides MMC3 PRG).
    M189,
    /// Mapper 205 — `$6000` 2-bit block-select (PRG/CHR outer window).
    M205,
    /// Mapper 238 — `$4020-$7FFF` security register (read-back LUT).
    M238,
    /// Mapper 245 — Waixing F003: the MMC3's CHR A11 output is PRG A19, its
    /// PPU A12 input is grounded and the CHR-RAM is unbanked.
    M245,
    /// Mapper 348 — `$6800` outer-bank register (BMC-830118C).
    M348,
    /// Mapper 366 — `$6000-$7FFF` block-select (BMC-GN-45).
    M366,
}

// ===========================================================================
// Mmc3CloneMapper — wraps `Mmc3Clone` + a `CloneBoard` outer transform.
// ===========================================================================

/// An MMC3-clone board: the shared MMC3-style core plus a board-specific
/// outer-bank register and PRG/CHR transform.
pub struct Mmc3CloneMapper {
    board: CloneBoard,
    core: Mmc3Clone,
    prg_rom: Box<[u8]>,
    chr: Box<[u8]>,
    chr_is_ram: bool,
    vram: Box<[u8]>,
    /// Board-specific outer register (semantics per `CloneBoard`).
    outer: u8,
    /// A second board register where needed (115 CHR-hi / protection read).
    outer2: u8,
    /// Battery-backed WRAM at `$6000-$7FFF`, on boards that have it. Only
    /// mapper 245 today: "an MMC3 clone with 8 KiB of battery-backed WRAM"
    /// (`nesdev_wiki/INES_Mapper_245.xhtml`); empty for the others. The other
    /// clones that document WRAM (mapper 52's 7-in-1) put board registers in
    /// the same window, which needs its own per-board decode (core ledger).
    wram: Box<[u8]>,
    /// The work RAM has no battery, so it is not a save. Mapper 52 only.
    wram_volatile: bool,
}

impl Mmc3CloneMapper {
    fn new(
        board: CloneBoard,
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mirroring: Mirroring,
        mapper_id: u16,
    ) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper {mapper_id} PRG-ROM size {} is not a non-zero multiple of 8 KiB",
                prg_rom.len()
            )));
        }
        let chr_is_ram = chr_rom.is_empty();
        let chr: Box<[u8]> = if chr_is_ram {
            vec![0u8; 0x8000].into_boxed_slice() // 32 KiB CHR-RAM (245 needs >8K).
        } else {
            if !chr_rom.len().is_multiple_of(CHR_BANK_1K) {
                return Err(MapperError::Invalid(format!(
                    "mapper {mapper_id} CHR-ROM size {} is not a multiple of 1 KiB",
                    chr_rom.len()
                )));
            }
            chr_rom
        };
        let prg_count_8k = prg_rom.len() / PRG_BANK_8K;
        let chr_count_1k = (chr.len() / CHR_BANK_1K).max(1);
        Ok(Self {
            board,
            core: Mmc3Clone::new(prg_count_8k, chr_count_1k, mirroring),
            prg_rom,
            chr,
            chr_is_ram,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            outer: 0,
            outer2: 0,
            wram: if matches!(board, CloneBoard::M245) {
                vec![0u8; 0x2000].into_boxed_slice()
            } else {
                Box::new([])
            },
            wram_volatile: false,
        })
    }

    /// The save-state version this board writes and reads.
    const fn state_version(&self) -> u8 {
        match self.board {
            CloneBoard::M245 => SAVE_STATE_VERSION_M245,
            _ => SAVE_STATE_VERSION,
        }
    }

    /// Resolve the final 8 KiB PRG bank for a CPU slot after the board outer
    /// transform.
    fn resolve_prg(&self, slot: usize) -> usize {
        let base = self.core.prg_bank(slot);
        let count = self.core.prg_count_8k;
        let bank = match self.board {
            CloneBoard::M44 => {
                let block = (self.outer & 0x07).min(6) as usize;
                let mask = if block <= 5 { 0x0F } else { 0x1F };
                (base & mask) | (block * 0x10)
            }
            CloneBoard::M49 => {
                let block = ((self.outer >> 6) & 0x03) as usize;
                if self.outer & 0x01 != 0 {
                    (base & 0x0F) | (block * 0x10)
                } else {
                    ((self.outer >> 4) & 0x03) as usize * 4 + slot
                }
            }
            CloneBoard::M52 => {
                if self.outer & 0x08 != 0 {
                    (base & 0x0F) | ((self.outer as usize & 0x07) << 4)
                } else {
                    (base & 0x1F) | ((self.outer as usize & 0x06) << 4)
                }
            }
            CloneBoard::M115 => {
                if self.outer & 0x80 != 0 {
                    if self.outer & 0x20 != 0 {
                        ((self.outer as usize & 0x0F) >> 1) * 4 + slot
                    } else {
                        let b16 = (self.outer as usize & 0x0F) * 2;
                        b16 + (slot & 0x01)
                    }
                } else {
                    base
                }
            }
            CloneBoard::M134 => (base & 0x1F) | ((self.outer as usize & 0x02) << 4),
            CloneBoard::M189 => {
                let page = ((self.outer as usize) | (self.outer as usize >> 4)) & 0x07;
                page * 4 + slot
            }
            CloneBoard::M205 => {
                let block = self.outer as usize & 0x03;
                let mask = if block <= 1 { 0x1F } else { 0x0F };
                (base & mask) | (block * 0x10)
            }
            CloneBoard::M238 => base,
            CloneBoard::M245 => {
                // "bit 1 (bit value $02) of the currently active MMC3 CHR bank
                // register selects the 512 KiB PRG-ROM bank". With PPU A12
                // grounded, the MMC3 always sees the low pattern table: R0/R1,
                // or R2-R5 while `$8000` bit 7 inverts the CHR layout. The page
                // requires the registers of a set to agree (the bank would
                // otherwise follow the rendering), so the first one stands for
                // the set.
                let active = if self.core.chr_mode { 2 } else { 0 };
                (base & 0x3F) | ((self.core.regs[active] as usize & 0x02) << 5)
            }
            CloneBoard::M348 => (base & 0x0F) | ((self.outer as usize & 0x0C) << 2),
            CloneBoard::M366 => (base & 0x0F) | (self.outer as usize & 0x30),
        };
        bank % count
    }

    /// Resolve the final 1 KiB CHR bank for a PPU slot after the board outer
    /// transform.
    fn resolve_chr(&self, slot: usize) -> usize {
        let base = self.core.chr_bank(slot);
        let count = self.core.chr_count_1k;
        let bank = match self.board {
            CloneBoard::M44 => {
                let block = (self.outer & 0x07).min(6) as usize;
                let mask = if block <= 5 { 0x7F } else { 0xFF };
                (base & mask) | (block * 0x80)
            }
            CloneBoard::M49 => {
                let block = ((self.outer >> 6) & 0x03) as usize;
                (base & 0x7F) | (block * 0x80)
            }
            CloneBoard::M52 => {
                if self.outer & 0x40 != 0 {
                    (base & 0x7F)
                        | (((self.outer as usize & 0x04) | ((self.outer as usize >> 4) & 0x03))
                            << 7)
                } else {
                    (base & 0xFF)
                        | (((self.outer as usize & 0x04) | ((self.outer as usize >> 4) & 0x02))
                            << 7)
                }
            }
            CloneBoard::M115 => base | ((self.outer2 as usize & 0x01) << 8),
            CloneBoard::M134 => (base & 0xFF) | ((self.outer as usize & 0x20) << 3),
            CloneBoard::M189 => base,
            CloneBoard::M205 => {
                let block = self.outer as usize & 0x03;
                // `INES_Mapper_205`'s table: CHR-OR is $000, $080, $100, $180.
                // Block 3 had block 2's $100 until v3.8.0.
                if block >= 2 {
                    (base & 0x7F) | (block << 7)
                } else {
                    base | (block << 7)
                }
            }
            CloneBoard::M238 => base,
            CloneBoard::M245 => base, // CHR-RAM; handled in ppu_read.
            CloneBoard::M348 => (base & 0x7F) | ((self.outer as usize & 0x0C) << 5),
            CloneBoard::M366 => (base & 0x7F) | ((self.outer as usize & 0x30) << 3),
        };
        bank % count
    }
}

impl Mapper for Mmc3CloneMapper {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr, !self.chr_is_ram)
    }

    // Mapper 245's WRAM is battery-backed, and mapper 52 may have some
    // (`with_work_ram`); empty on the other clones.
    fn sram(&self) -> &[u8] {
        &self.wram
    }
    fn sram_mut(&mut self) -> &mut [u8] {
        &mut self.wram
    }

    /// The same RAM, unless the header of a mapper 52 image makes it volatile.
    fn save_data(&self) -> &[u8] {
        if self.wram_volatile { &[] } else { &self.wram }
    }

    fn save_data_mut(&mut self) -> &mut [u8] {
        if self.wram_volatile {
            &mut []
        } else {
            &mut self.wram
        }
    }

    fn caps(&self) -> MapperCaps {
        // 245's A12 input is grounded (see `notify_a12`): nothing to clock and
        // no IRQ to poll.
        if matches!(self.board, CloneBoard::M245) {
            return MapperCaps::NONE;
        }
        MapperCaps {
            // v2.9.7: the A12 filter's clock (`notify_cpu_cycle`); the bus
            // calls it only on boards that declare this.
            cpu_cycle_hook: true,
            audio: false,
            frame_event_hook: false,
            irq_source: true,
        }
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x8000..=0x9FFF => {
                let bank = self.resolve_prg(0);
                self.prg_rom[bank * PRG_BANK_8K + (addr as usize & 0x1FFF)]
            }
            0xA000..=0xBFFF => {
                let bank = self.resolve_prg(1);
                self.prg_rom[bank * PRG_BANK_8K + (addr as usize & 0x1FFF)]
            }
            0xC000..=0xDFFF => {
                let bank = self.resolve_prg(2);
                self.prg_rom[bank * PRG_BANK_8K + (addr as usize & 0x1FFF)]
            }
            0xE000..=0xFFFF => {
                let bank = self.resolve_prg(3);
                self.prg_rom[bank * PRG_BANK_8K + (addr as usize & 0x1FFF)]
            }
            // 115 protection read-back at $5000-$5FFF.
            0x5000..=0x5FFF if matches!(self.board, CloneBoard::M115) => self.outer2,
            // 238 security read-back at $4020-$7FFF.
            0x4020..=0x7FFF if matches!(self.board, CloneBoard::M238) => self.outer2,
            0x6000..=0x7FFF if !self.wram.is_empty() => self.wram[usize::from(addr - 0x6000)],
            _ => 0,
        }
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        match self.board {
            // v2.7.2 (core audit §5.5): with no save RAM, `$6000-$7FFF`
            // floats; see `Mapper::cpu_read_unmapped`. Not for M238, whose
            // security register answers across the whole window.
            CloneBoard::M115 => {
                (0x4020..=0x4FFF).contains(&addr)
                    || (matches!(addr, 0x6000..=0x7FFF) && self.sram().is_empty())
            }
            CloneBoard::M238 => false, // $4020-$7FFF is all mapped (security reg).
            _ => {
                (0x4020..=0x5FFF).contains(&addr)
                    || (matches!(addr, 0x6000..=0x7FFF) && self.sram().is_empty())
            }
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match self.board {
            CloneBoard::M115 => match addr {
                0x5080 => self.outer2 = value,
                0x4100..=0x7FFF => {
                    if addr & 0x01 == 0 {
                        self.outer = value; // PRG override reg.
                    } else {
                        self.outer2 = value; // CHR-hi reg (bit 0 used).
                    }
                }
                0x8000..=0xFFFF => self.core.write_register(addr, value),
                _ => {}
            },
            CloneBoard::M134 => {
                if addr == 0x6001 {
                    self.outer = value;
                } else if (0x8000..=0xFFFF).contains(&addr) {
                    self.core.write_register(addr, value);
                }
            }
            CloneBoard::M189 => {
                if (0x4120..=0x7FFF).contains(&addr) {
                    self.outer = value;
                } else if (0x8000..=0xFFFF).contains(&addr) {
                    self.core.write_register(addr, value);
                }
            }
            CloneBoard::M238 => {
                if (0x4020..=0x7FFF).contains(&addr) {
                    const LUT: [u8; 4] = [0x00, 0x02, 0x02, 0x03];
                    self.outer2 = LUT[(value & 0x03) as usize];
                } else if (0x8000..=0xFFFF).contains(&addr) {
                    self.core.write_register(addr, value);
                }
            }
            CloneBoard::M44 => {
                if (0x8000..=0xFFFF).contains(&addr) {
                    if addr & 0xE001 == 0xA001 {
                        self.outer = value & 0x07;
                    }
                    self.core.write_register(addr, value);
                }
            }
            CloneBoard::M348 => {
                if (0x6800..=0x68FF).contains(&addr) {
                    self.outer = value;
                } else if (0x8000..=0xFFFF).contains(&addr) {
                    self.core.write_register(addr, value);
                }
            }
            CloneBoard::M366 => {
                if (0x6000..=0x7FFF).contains(&addr) {
                    self.outer = if addr < 0x7000 {
                        (addr as u8) & 0x30
                    } else {
                        value & 0x30
                    };
                } else if (0x8000..=0xFFFF).contains(&addr) {
                    self.core.write_register(addr, value);
                }
            }
            CloneBoard::M52 => match addr {
                // `INES_Mapper_052` (v3.8.0): bit 7 is "Lock Outer Bank register
                // until next reset", and the register "overlaps any actual PRG
                // RAM that may be present", so a write reaches both.
                0x6000..=0x7FFF => {
                    if self.outer & 0x80 == 0 {
                        self.outer = value;
                    }
                    if !self.wram.is_empty() {
                        self.wram[usize::from(addr - 0x6000)] = value;
                    }
                }
                0x8000..=0xFFFF => self.core.write_register(addr, value),
                _ => {}
            },
            CloneBoard::M49 | CloneBoard::M205 => {
                if (0x6000..=0x7FFF).contains(&addr) {
                    self.outer = value;
                } else if (0x8000..=0xFFFF).contains(&addr) {
                    self.core.write_register(addr, value);
                }
            }
            CloneBoard::M245 => {
                if (0x6000..=0x7FFF).contains(&addr) {
                    self.wram[usize::from(addr - 0x6000)] = value;
                } else if (0x8000..=0xFFFF).contains(&addr) {
                    self.core.write_register(addr, value);
                }
            }
        }
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => {
                if self.chr_is_ram {
                    return self.chr[addr as usize & (self.chr.len() - 1)];
                }
                let slot = (addr as usize) / CHR_BANK_1K;
                let bank = self.resolve_chr(slot);
                self.chr[bank * CHR_BANK_1K + (addr as usize & 0x3FF)]
            }
            0x2000..=0x3EFF => self.vram[nametable_offset(addr, self.core.mirroring)],
            _ => 0,
        }
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => {
                if self.chr_is_ram {
                    return self.chr[addr as usize & (self.chr.len() - 1)];
                }
                let slot = (addr as usize) / CHR_BANK_1K;
                let bank = self.resolve_chr(slot);
                self.chr[bank * CHR_BANK_1K + (addr as usize & 0x3FF)]
            }
            0x2000..=0x3EFF => self.vram[nametable_offset(addr, self.core.mirroring)],
            _ => 0,
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF if self.chr_is_ram => {
                let off = addr as usize & (self.chr.len() - 1);
                self.chr[off] = value;
            }
            0x2000..=0x3EFF => {
                let off = nametable_offset(addr, self.core.mirroring);
                self.vram[off] = value;
            }
            _ => {}
        }
    }

    fn notify_a12(&mut self, level: bool) {
        // 245: "The MMC3's PPU A12 input is connected to GND", so its scanline
        // counter never sees an edge (`INES_Mapper_245`).
        if !matches!(self.board, CloneBoard::M245) {
            self.core.notify_a12(level);
        }
    }

    fn notify_cpu_cycle(&mut self) {
        self.core.a12.tick();
    }

    /// Mapper 52's outer bank register: "Value on reset: $00", which is also
    /// the only way past its lock bit (v3.8.0).
    fn reset(&mut self) {
        if matches!(self.board, CloneBoard::M52) {
            self.outer = 0;
        }
    }

    fn irq_pending(&self) -> bool {
        self.core.irq_pending
    }

    fn irq_acknowledge(&mut self) {
        self.core.irq_pending = false;
    }

    fn current_mirroring(&self) -> Mirroring {
        self.core.mirroring
    }

    fn save_state(&self) -> Vec<u8> {
        let chr_ram = if self.chr_is_ram { self.chr.len() } else { 0 };
        let mut out = Vec::with_capacity(3 + Mmc3Clone::SAVE_LEN + self.vram.len() + chr_ram);
        out.push(self.state_version());
        out.push(self.outer);
        out.push(self.outer2);
        self.core.save(&mut out);
        out.extend_from_slice(&self.vram);
        if self.chr_is_ram {
            out.extend_from_slice(&self.chr);
        }
        out.extend_from_slice(&self.wram);
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let chr_ram = if self.chr_is_ram { self.chr.len() } else { 0 };
        let version = *data.first().ok_or(MapperError::WrongLength {
            expected: 1,
            got: 0,
        })?;
        if version != self.state_version() {
            return Err(MapperError::UnsupportedVersion(version));
        }
        let wram_len = self.wram.len();
        let expected = 3 + Mmc3Clone::SAVE_LEN + self.vram.len() + chr_ram + wram_len;
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        // 245 has no scanline counter input, so no state it wrote can hold a
        // pending IRQ. The bus does not poll this board for one (`caps`); the
        // refusal is the rule that a board takes only values it can produce.
        if matches!(self.board, CloneBoard::M245) && data[3 + Mmc3Clone::IRQ_PENDING_AT] != 0 {
            return Err(MapperError::Invalid(String::from(
                "mapper 245 state holds an IRQ the board cannot raise",
            )));
        }
        self.outer = data[1];
        self.outer2 = data[2];
        let mut cursor = 3;
        self.core.load(&data[cursor..cursor + Mmc3Clone::SAVE_LEN]);
        cursor += Mmc3Clone::SAVE_LEN;
        self.vram
            .copy_from_slice(&data[cursor..cursor + self.vram.len()]);
        cursor += self.vram.len();
        if self.chr_is_ram {
            self.chr
                .copy_from_slice(&data[cursor..cursor + self.chr.len()]);
            cursor += self.chr.len();
        }
        self.wram.copy_from_slice(&data[cursor..cursor + wram_len]);
        Ok(())
    }
}

impl Mmc3CloneMapper {
    /// Fit 8 KiB of work RAM at `$6000-$7FFF`, for a mapper 52 image whose
    /// header declares one (v3.8.0). `battery` says whether it is also the save.
    /// Call it once, on a board fresh from its constructor; an image without the
    /// declaration keeps the state layout it had.
    #[must_use]
    pub fn with_work_ram(mut self, battery: bool) -> Self {
        self.wram = vec![0u8; 0x2000].into_boxed_slice();
        self.wram_volatile = !battery;
        self
    }
}

macro_rules! clone_ctor {
    ($fn_name:ident, $board:expr, $id:expr, $doc:expr) => {
        #[doc = $doc]
        ///
        /// # Errors
        /// [`MapperError::Invalid`] on a bad PRG/CHR size.
        pub fn $fn_name(
            prg_rom: Box<[u8]>,
            chr_rom: Box<[u8]>,
            mirroring: Mirroring,
        ) -> Result<Mmc3CloneMapper, MapperError> {
            Mmc3CloneMapper::new($board, prg_rom, chr_rom, mirroring, $id)
        }
    };
}

clone_ctor!(
    new_m44,
    CloneBoard::M44,
    44,
    "Mapper 44 (BMC SuperBig 7-in-1 MMC3 multicart)."
);
clone_ctor!(
    new_m49,
    CloneBoard::M49,
    49,
    "Mapper 49 (BMC 4-in-1 MMC3 multicart)."
);
clone_ctor!(
    new_m52,
    CloneBoard::M52,
    52,
    "Mapper 52 (BMC Mario 7-in-1 MMC3 multicart)."
);
clone_ctor!(
    new_m115,
    CloneBoard::M115,
    115,
    "Mapper 115 (Kasheng SFC-02B/-03/-004 MMC3 clone)."
);
clone_ctor!(
    new_m134,
    CloneBoard::M134,
    134,
    "Mapper 134 (T4A54A / WX-KB4K MMC3-clone multicart)."
);
clone_ctor!(
    new_m189,
    CloneBoard::M189,
    189,
    "Mapper 189 (TXC 32 KiB-PRG MMC3 clone)."
);
clone_ctor!(
    new_m205,
    CloneBoard::M205,
    205,
    "Mapper 205 (BMC 3-in-1 / 15-in-1 MMC3 multicart)."
);
clone_ctor!(
    new_m238,
    CloneBoard::M238,
    238,
    "Mapper 238 (MMC3 clone + $4020-$7FFF security LUT)."
);
clone_ctor!(
    new_m245,
    CloneBoard::M245,
    245,
    "Mapper 245 (Waixing F003: MMC3 clone, unbanked CHR-RAM, PRG A19 from CHR A11)."
);
clone_ctor!(
    new_m348,
    CloneBoard::M348,
    348,
    "Mapper 348 (BMC-830118C MMC3 multicart)."
);
clone_ctor!(
    new_m366,
    CloneBoard::M366,
    366,
    "Mapper 366 (BMC-GN-45 MMC3 multicart)."
);

// ===========================================================================
// Sachen 8259 (A/B/C) — the 2 KiB-CHR variants of the protection ASIC.
//
// $4100 (addr & 0xC101 == 0x4100) : command — selects internal reg 0..=7.
// $4101 (addr & 0xC101 == 0x4101) : data    — writes the selected reg (& 0x07).
// 32 KiB fixed PRG ($8000), four 2 KiB CHR banks. The variants differ only by a
// CHR left-shift and three per-slot OR constants:
//   8259A: shift 1, chrOr [1,0,1]   (mapper 141)
//   8259B: shift 0, chrOr [0,0,0]   (mapper 138)
//   8259C: shift 2, chrOr [1,2,3]   (mapper 139)
// reg7 bits 1-2 select mirroring (reg7 bit 0 = "simple mode" override).
// reg5 selects the 32 KiB PRG bank; reg4 supplies the CHR high bits.
// Register map per the NESdev wiki Sachen 8259 (mappers 138/139/141)
// documentation; the implementation is derived from Mesen2's `Sachen/Sachen8259.h`
// (GPL-3.0-or-later). See NOTICE + docs/originality-and-provenance.md §1.
// ===========================================================================

#[cfg(test)]
#[allow(clippy::cast_possible_truncation)]
mod tests {

    /// v2.9.7 — the IRQ counter clocks once per scanline on the A12 stream the
    /// PPU now reports (eight pulses per line), through MMC3's filter. Before,
    /// it clocked on every rise and depended on the PPU delivering only one.
    #[test]
    fn irq_counts_scanlines_not_raw_a12_pulses() {
        let mut m = new_m44(synth_prg_8k(16), synth_chr_1k(128), Mirroring::Vertical).unwrap();
        assert_eq!(crate::a12_filter::irqs_over_scanlines(&mut m, 16), 2);
    }

    use super::*;

    fn synth_prg_8k(banks: usize) -> Box<[u8]> {
        let mut v = vec![0xFFu8; banks * PRG_BANK_8K];
        for b in 0..banks {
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
    fn mmc3_clone_prg_layout_and_a12_irq() {
        let mut m = new_m44(synth_prg_8k(16), synth_chr_1k(128), Mirroring::Vertical).unwrap();
        m.cpu_write(0x8000, 0x06); // bank-select R6
        m.cpu_write(0x8001, 5);
        m.cpu_write(0x8000, 0x07); // bank-select R7
        m.cpu_write(0x8001, 6);
        assert_eq!(m.cpu_read(0x8000), 5); // R6 @ $8000
        assert_eq!(m.cpu_read(0xA000), 6); // R7 @ $A000
        assert_eq!(m.cpu_read(0xE000), 15); // last @ $E000

        m.cpu_write(0xC000, 2); // latch
        m.cpu_write(0xC001, 0); // reload
        m.cpu_write(0xE001, 0); // enable
        assert!(!m.irq_pending());
        for _ in 0..3 {
            m.notify_a12(false);
            // v2.9.7: three CPU cycles low, as MMC3's A12 filter requires.
            for _ in 0..3 {
                m.notify_cpu_cycle();
            }
            m.notify_a12(true);
        }
        assert!(m.irq_pending());
        m.cpu_write(0xE000, 0); // disable + ack
        assert!(!m.irq_pending());
    }

    #[test]
    fn m245_prg_outer_bank_from_reg0_bit1() {
        let mut m = new_m245(synth_prg_8k(128), Box::new([]), Mirroring::Vertical).unwrap();
        // m245: the PRG-A18 outer bit is R0 bit 1 (select reg 0, write value).
        m.cpu_write(0x8000, 0x00); // select R0
        m.cpu_write(0x8001, 0x02); // R0 bit 1 set -> PRG OR 0x40
        m.cpu_write(0x8000, 0x06); // select R6
        m.cpu_write(0x8001, 5); // R6 = 5
        // R6 base 5 -> (5 & 0x3F) | 0x40 = 69.
        assert_eq!(m.cpu_read(0x8000), 69);
    }

    /// `INES_Mapper_245`: registers 0/1 pick the 512 KiB half while `$8000`
    /// bit 7 is clear, registers 2-5 while it is set, and the half "applies to
    /// the entire CPU $8000-$FFFF address range".
    #[test]
    fn m245_the_active_chr_register_picks_the_prg_half() {
        let mut m = new_m245(synth_prg_8k(128), Box::new([]), Mirroring::Vertical).unwrap();
        let mut set = |select: u8, value: u8| {
            m.cpu_write(0x8000, select);
            m.cpu_write(0x8001, value);
            (m.cpu_read(0x8000), m.cpu_read(0xE000))
        };
        for r in 2..6 {
            set(r, 0x02);
        }
        assert_eq!(set(6, 5), (5, 63), "R2-R5 are idle while bit 7 is clear");
        assert_eq!(
            set(0x86, 5),
            (69, 127),
            "and select the half while it is set"
        );
        set(0x80, 0x02);
        for r in 2..6 {
            set(0x80 | r, 0x00);
        }
        assert_eq!(set(0x86, 5), (5, 63), "R0 is idle while bit 7 is set");
        assert_eq!(set(6, 5), (69, 127));
    }

    /// "CHR-RAM's A10-A12 inputs are connected directly to PPU A10-A12 ... the
    /// MMC3's CHR bank registers have no effect at all on pattern tables", and
    /// neither does `$8000` bit 7.
    #[test]
    fn m245_chr_ram_is_unbanked() {
        let mut m = new_m245(synth_prg_8k(16), Box::new([]), Mirroring::Vertical).unwrap();
        m.ppu_write(0x0010, 0x11);
        m.ppu_write(0x1010, 0x22);
        for select in 0..6 {
            m.cpu_write(0x8000, 0x80 | select);
            m.cpu_write(0x8001, 0x1F);
            let seen = (m.ppu_read(0x0010), m.ppu_read(0x1010));
            assert_eq!(seen, (0x11, 0x22), "register {select}");
            assert_eq!(m.ppu_peek(0x1010), 0x22);
        }
        m.ppu_write(0x0020, 0x33);
        m.cpu_write(0x8000, 0x00);
        assert_eq!(m.ppu_read(0x0020), 0x33, "a write is not swapped either");
    }

    /// "The MMC3's PPU A12 input is connected to GND": no scanline IRQ.
    ///
    /// Driven by hand, clock included: `irqs_over_scanlines` is for boards that
    /// declare the filter's clock, and 245 does not.
    #[test]
    fn m245_has_no_scanline_irq() {
        let mut m = new_m245(synth_prg_8k(16), Box::new([]), Mirroring::Vertical).unwrap();
        m.cpu_write(0xC000, 7);
        m.cpu_write(0xC001, 0);
        m.cpu_write(0xE001, 0);
        for _ in 0..64 {
            for _ in 0..85 {
                m.notify_cpu_cycle();
            }
            m.notify_a12(true);
            m.notify_cpu_cycle();
            m.notify_a12(false);
            assert!(!m.irq_pending());
        }
    }

    /// The bus polls `irq_pending` and clocks the A12 filter only on boards that
    /// declare them; 245 has neither, the other clones have both.
    #[test]
    fn m245_declares_no_irq() {
        let m = new_m245(synth_prg_8k(16), Box::new([]), Mirroring::Vertical).unwrap();
        assert_eq!(m.caps(), MapperCaps::NONE);
        let m = new_m115(synth_prg_8k(32), synth_chr_1k(256), Mirroring::Vertical).unwrap();
        assert!(m.caps().irq_source && m.caps().cpu_cycle_hook);
    }

    /// Through v3.7.6 the CHR-RAM in a 245 state was laid out through the
    /// `$8000` bit 7 swap and the IRQ line could be up, so such a state (version
    /// 3) is refused; the other clones still read theirs.
    #[test]
    fn m245_refuses_a_state_from_before_its_chr_ram_was_unbanked() {
        let mut m = new_m245(synth_prg_8k(16), Box::new([]), Mirroring::Vertical).unwrap();
        m.ppu_write(0x0010, 0x42);
        let before = m.save_state();
        let mut old = before.clone();
        old[0] = 3;
        assert!(matches!(
            m.load_state(&old),
            Err(MapperError::UnsupportedVersion(3))
        ));
        assert_eq!(m.save_state(), before, "a refused state changes nothing");
        let mut m = new_m115(synth_prg_8k(32), synth_chr_1k(256), Mirroring::Vertical).unwrap();
        let blob = m.save_state();
        assert_eq!(blob[0], 3, "unaffected clones keep their version");
        m.load_state(&blob).unwrap();
    }

    #[test]
    fn m115_chr_outer_and_protection_read() {
        let mut m = new_m115(synth_prg_8k(32), synth_chr_1k(512), Mirroring::Vertical).unwrap();
        m.cpu_write(0x4101, 0x01); // CHR-hi reg bit 0 -> +0x100.
        assert_eq!(m.ppu_read(0x0000), 0); // bank 256 % 512 -> stored index 0.
        m.cpu_write(0x5080, 0xAB);
        assert_eq!(m.cpu_read(0x5000), 0xAB);
    }

    #[test]
    fn m189_prg_32k_select_overrides_mmc3() {
        let mut m = new_m189(synth_prg_8k(32), synth_chr_1k(64), Mirroring::Vertical).unwrap();
        m.cpu_write(0x4120, 0x33); // (3|3) = 3 -> page 3 -> bank 12.
        assert_eq!(m.cpu_read(0x8000), 12);
        assert_eq!(m.cpu_read(0xA000), 13);
    }

    #[test]
    fn mmc3_clone_save_state_round_trip() {
        let mut m = new_m115(synth_prg_8k(32), synth_chr_1k(256), Mirroring::Vertical).unwrap();
        m.cpu_write(0x8000, 0x06);
        m.cpu_write(0x8001, 4);
        m.cpu_write(0x4101, 0x01);
        m.cpu_write(0xC000, 7);
        m.ppu_write(0x2005, 0x5A);
        let blob = m.save_state();
        let mut m2 = new_m115(synth_prg_8k(32), synth_chr_1k(256), Mirroring::Vertical).unwrap();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0x8000), m.cpu_read(0x8000));
        assert_eq!(m2.ppu_read(0x2005), 0x5A);
    }

    /// The board cannot raise an IRQ, so a state that holds one is refused and
    /// changes nothing.
    #[test]
    fn m245_refuses_a_state_with_a_pending_irq() {
        let mut m = new_m245(synth_prg_8k(16), Box::new([]), Mirroring::Vertical).unwrap();
        let good = m.save_state();
        let mut bad = good.clone();
        bad[1] = 0x55; // the outer register, so a partial load would show
        bad[3 + Mmc3Clone::IRQ_PENDING_AT] = 1;
        assert!(matches!(m.load_state(&bad), Err(MapperError::Invalid(_))));
        assert!(!m.irq_pending());
        assert_eq!(m.save_state(), good);
        m.load_state(&good).unwrap();
    }

    #[test]
    fn m245_chr_ram_round_trip() {
        let mut m = new_m245(synth_prg_8k(16), Box::new([]), Mirroring::Vertical).unwrap();
        m.ppu_write(0x0010, 0x42);
        let blob = m.save_state();
        let mut m2 = new_m245(synth_prg_8k(16), Box::new([]), Mirroring::Vertical).unwrap();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.ppu_read(0x0010), 0x42);
    }

    /// `INES_Mapper_205`'s CHR column: `$000`, `$080`, `$100`, `$180`.
    #[test]
    fn m205_chr_block_bases() {
        let mut chr = vec![0u8; 512 * CHR_BANK_1K];
        for (i, page) in chr.chunks_mut(CHR_BANK_1K).enumerate() {
            page[0] = i as u8;
            page[1] = (i >> 8) as u8;
        }
        let prg = vec![0u8; 64 * PRG_BANK_8K].into_boxed_slice();
        let mut m = new_m205(prg, chr.into_boxed_slice(), Mirroring::Vertical).unwrap();
        m.cpu_write(0x8000, 2);
        m.cpu_write(0x8001, 5);
        for block in 0..4u8 {
            m.cpu_write(0x6000, block);
            let bank = usize::from(m.ppu_read(0x1000)) | usize::from(m.ppu_read(0x1001)) << 8;
            assert_eq!(bank, usize::from(block) * 0x80 + 5);
        }
    }

    /// `INES_Mapper_052`: bit 7 locks the register until a reset, and work RAM
    /// under it is written whether it is locked or not.
    #[test]
    fn m052_lock_reset_and_work_ram() {
        let mut prg = vec![0u8; 128 * PRG_BANK_8K];
        for (i, bank) in prg.chunks_mut(PRG_BANK_8K).enumerate() {
            bank[0] = i as u8;
        }
        let build = || {
            new_m52(
                prg.clone().into_boxed_slice(),
                vec![0u8; 128 * CHR_BANK_1K].into_boxed_slice(),
                Mirroring::Vertical,
            )
            .unwrap()
        };
        let mut m = build().with_work_ram(true);
        m.cpu_write(0x6000, 0x82);
        assert_eq!(m.cpu_read(0xE000), 63);
        m.cpu_write(0x6000, 0x04);
        assert_eq!(m.cpu_read(0xE000), 63, "locked");
        assert_eq!(m.cpu_read(0x6000), 0x04, "the RAM took it");
        let blob = m.save_state();
        let mut n = build().with_work_ram(true);
        n.load_state(&blob).unwrap();
        assert_eq!((n.cpu_read(0xE000), n.cpu_read(0x6000)), (63, 0x04));
        n.cpu_write(0x6000, 0);
        assert_eq!(n.cpu_read(0xE000), 63, "still locked");
        m.reset();
        assert_eq!(m.cpu_read(0xE000), 31);

        let plain = build();
        assert!(plain.cpu_read_unmapped(0x6000));
        assert_eq!(plain.save_state().len() + 0x2000, blob.len());
    }
}
