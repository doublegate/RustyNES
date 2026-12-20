// SPDX-License-Identifier: GPL-3.0-only
//
// Provenance: mapper 185 (v1.2.0; only its CHR enable was re-derived from the wiki in v3.7.4) is recorded as ported from GeraNES (GPL-3.0-only) and Mesen2 (GPL-3.0-or-later), by this project's own documents of the time; taken at their word, at the maintainer's direction, 2026-12-19 (ADR 0054). Which board came from which is not recorded. This is why the file is GPL-3.0-only; a later "cross-referenced, not copied" or "verified against" below does not withdraw it. See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the derivation record.

//! CNROM with CHR copy protection (mapper 185).
//!
//! Electrically a stock CNROM, but the CHR-ROM's chip-select pins (CS1/CS2)
//! are tied at manufacture to one value of the CNROM latch; "if another value
//! is active, CHR-ROM is disabled, meaning that reading from the pattern
//! tables returns open bus", and the game checks for that as copy protection
//! (`https://www.nesdev.org/wiki/CNROM`). "Mapper 185 always has AND-type bus
//! conflicts." Stock CNROM is in `m003_cnrom.rs`.
//!
//! # The CHR enable (written from the wiki; v3.7.4, synthesis MP-6 / D10)
//!
//! - **Submappers 4-7** name the enabling value: CHR answers iff the latch's
//!   low two bits equal 0, 1, 2 or 3 respectively (`INES_Mapper_185`).
//! - **Submapper 0** ("CHR-ROM-enabling CS1/CS2 values unknown", every iNES
//!   1.0 image): the current `INES_Mapper_185` and `CNROM` pages recommend
//!   "Disable CHR-ROM for the first two reads from $2007 after a reset and
//!   then enable it", which "will work with all known games". It is applied
//!   literally: the bus brackets each `$2007` read
//!   (`Mapper::notify_ppu_data_read`), CHR answers open bus for the PPU's
//!   memory read inside the first two brackets since power-on or reset, and
//!   CHR is enabled at every other time, rendering fetches included. No
//!   register value disables it. (The local wiki mirror predates this text;
//!   the online pages were read on 2026-12-10.)
//! - **Disabled CHR** reads `$FF`. The wiki says the open-bus value
//!   "should" theoretically be the low byte of the address but that real
//!   behaviour varies, and lists two checks a board must pass: *Mighty Bomb
//!   Jack* (J) PRG0 needs PPU `$0000` to read other than `$00` (its board
//!   has a 10k pull-up on CHR D0) and PRG1 needs `$0001` to read other than
//!   `$3C`. `$FF` passes both.
//!
//! Until v3.7.4 this module said its register decode was "verified against
//! the `GeraNES` reference emulator (cross-referenced, not copied)" and
//! attributed the power-on enable and the per-submapper rule to "Mesen2
//! `CnromProtect`", and submapper 0 used a register heuristic
//! (`(value & $0F) != 0 && value != $13`). Under maintainer decision MD-7
//! the enable logic was re-derived from the wiki text alone; the history is
//! in `docs/originality-and-provenance.md` section 3.
//!
//! A best-effort (Tier-2) board with no commercial-oracle ROM in the tree.
//! Banking math is direct slice indexing and every bank select wraps with
//! `% count`, so a register write can never index out of bounds -- required
//! for the `#![no_std]` chip stack, which cannot afford a panic on a register
//! access.
//!
//! See `tier.rs` (`MapperTier::BestEffort`), `docs/adr/0011-mapper-tiering.md`,
//! and `docs/mappers.md` §Mapper coverage matrix.

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperError};
use alloc::{boxed::Box, vec::Vec};
use alloc::{format, vec};

const PRG_BANK_16K: usize = 0x4000;
const PRG_BANK_32K: usize = 0x8000;
const CHR_BANK_8K: usize = 0x2000;
const NAMETABLE_SIZE: usize = 0x0400;
const NAMETABLE_SIZE_U16: u16 = 0x0400;

/// v2 (v3.7.4) appends the submapper-0 `$2007` read count and the CHR
/// enable; a v1 blob is refused (ADR 0042: only the current layout is read).
/// The enable is stored rather than recomputed from the latch because the
/// power-on state (enabled, latch 0) is not a function of the latch on
/// submappers 5-7, where a latch of 0 written by the game disables CHR.
const SAVE_STATE_VERSION: u8 = 2;

/// Submapper 0: the `$2007` reads after a reset during which CHR is disabled.
const DISABLED_DATA_READS: u8 = 2;

/// What a pattern-table read returns while CHR-ROM is disabled (see the
/// module documentation).
const CHR_DISABLED_VALUE: u8 = 0xFF;

// ---------------------------------------------------------------------------
// Shared nametable helper (mirrors the one in the other simple-mapper modules).
// ---------------------------------------------------------------------------

const fn nametable_offset(addr: u16, mirroring: Mirroring) -> usize {
    let table = (((addr - 0x2000) / NAMETABLE_SIZE_U16) & 0x03) as u8;
    let local = (addr as usize) & (NAMETABLE_SIZE - 1);
    let physical = mirroring.physical_bank(table);
    physical * NAMETABLE_SIZE + local
}

/// Mapper 185 (`CNROM` with CHR-disable copy protection).
pub struct CnRom185 {
    prg_rom: Box<[u8]>,
    chr_rom: Box<[u8]>,
    vram: Box<[u8]>,
    chr_reg_raw: u8,
    chr_bank: u8,
    /// Submappers 4-7: whether the latched value matches the board's chip
    /// select. Powers on enabled: before the first write the latch value is
    /// not a game's choice, and the wiki's submapper-0 rule likewise has CHR
    /// on outside the two disabled reads. Always `true` on submapper 0.
    chr_enabled: bool,
    sub_mapper: u8,
    /// Submapper 0: `$2007` reads begun since power-on or reset, saturating
    /// at `DISABLED_DATA_READS + 1`.
    data_reads: u8,
    /// Inside a `$2007` read's bracket (`Mapper::notify_ppu_data_read`).
    /// Never true between CPU instructions, so not part of a save state.
    in_data_read: bool,
    mirroring: Mirroring,
}

impl CnRom185 {
    /// Construct a new mapper 185 board.
    ///
    /// `sub_mapper` selects the CHR-enable pattern (0 = default heuristic,
    /// 4..=7 = exact-match `value & 0x03`).
    ///
    /// # Errors
    ///
    /// Returns [`MapperError::Invalid`] when PRG is not 16/32 KiB or CHR-ROM is
    /// empty / not a multiple of 8 KiB.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mirroring: Mirroring,
        sub_mapper: u8,
    ) -> Result<Self, MapperError> {
        if prg_rom.len() != PRG_BANK_16K && prg_rom.len() != PRG_BANK_32K {
            return Err(MapperError::Invalid(format!(
                "mapper 185 expects 16 or 32 KiB PRG, got {} bytes",
                prg_rom.len()
            )));
        }
        if chr_rom.is_empty() || !chr_rom.len().is_multiple_of(CHR_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 185 expects non-empty CHR-ROM in 8 KiB units, got {} bytes",
                chr_rom.len()
            )));
        }
        Ok(Self {
            prg_rom,
            chr_rom,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            chr_reg_raw: 0,
            chr_bank: 0,
            chr_enabled: true,
            sub_mapper: sub_mapper & 0x0F,
            data_reads: 0,
            in_data_read: false,
            mirroring,
        })
    }

    /// Whether the latched `value` enables CHR (`INES_Mapper_185`):
    /// submappers 4-7 compare its low two bits with 0-3; submapper 0 (and
    /// any other) does not disable CHR from the register.
    const fn chr_enable_for(&self, value: u8) -> bool {
        match self.sub_mapper {
            4..=7 => (value & 0x03) == self.sub_mapper - 4,
            _ => true,
        }
    }

    /// Whether a pattern-table read answers from CHR-ROM now: the register
    /// rule, and on submapper 0 not inside one of the first two `$2007`
    /// reads.
    const fn chr_visible(&self) -> bool {
        self.chr_enabled && !(self.in_data_read && self.data_reads <= DISABLED_DATA_READS)
    }

    fn chr_byte(&self, addr: u16) -> u8 {
        if self.chr_visible() {
            let count = (self.chr_rom.len() / CHR_BANK_8K).max(1);
            let bank = (self.chr_bank as usize) % count;
            self.chr_rom[bank * CHR_BANK_8K + addr as usize]
        } else {
            CHR_DISABLED_VALUE
        }
    }

    fn read_prg(&self, addr: u16) -> u8 {
        let off = (addr - 0x8000) as usize;
        if self.prg_rom.len() == PRG_BANK_16K {
            self.prg_rom[off & (PRG_BANK_16K - 1)]
        } else {
            self.prg_rom[off]
        }
    }
}

impl Mapper for CnRom185 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr_rom, true)
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::NONE
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        if (0x8000..=0xFFFF).contains(&addr) {
            self.read_prg(addr)
        } else {
            0
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        if (0x8000..=0xFFFF).contains(&addr) {
            // Bus conflict (mapper 185 always has AND-type bus conflicts).
            let effective = value & self.read_prg(addr);
            self.chr_reg_raw = effective;
            self.chr_enabled = self.chr_enable_for(effective);
            let count = (self.chr_rom.len() / CHR_BANK_8K).max(1);
            let mask = u8::try_from((count - 1) | 0x03).unwrap_or(u8::MAX);
            self.chr_bank = effective & mask;
        }
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => self.chr_byte(addr),
            0x2000..=0x3EFF => self.vram[nametable_offset(addr, self.mirroring)],
            _ => 0,
        }
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => self.chr_byte(addr),
            0x2000..=0x3EFF => self.vram[nametable_offset(addr, self.mirroring)],
            _ => 0,
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        if let 0x2000..=0x3EFF = addr {
            let off = nametable_offset(addr, self.mirroring);
            self.vram[off] = value;
        }
    }

    fn notify_ppu_data_read(&mut self, active: bool) {
        // Only submapper 0 counts; on 4-7 the register alone decides.
        if self.sub_mapper == 0 {
            if active {
                self.data_reads = self
                    .data_reads
                    .saturating_add(1)
                    .min(DISABLED_DATA_READS + 1);
            }
            self.in_data_read = active;
        }
    }

    // "Disable CHR-ROM for the first two reads from $2007 after a reset":
    // the count starts again. The latch itself keeps its value, as CNROM's
    // does.
    fn reset(&mut self) {
        self.data_reads = 0;
        self.in_data_read = false;
    }

    fn current_mirroring(&self) -> Mirroring {
        self.mirroring
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(6 + self.vram.len());
        out.push(SAVE_STATE_VERSION);
        out.push(self.chr_reg_raw);
        out.push(self.chr_bank);
        out.push(self.sub_mapper);
        out.extend_from_slice(&self.vram);
        out.push(self.data_reads);
        out.push(u8::from(self.chr_enabled));
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        if let Some(&v) = data.first()
            && v != SAVE_STATE_VERSION
        {
            return Err(MapperError::UnsupportedVersion(v));
        }
        let expected = 6 + self.vram.len();
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        // Validated before the first field is written.
        let data_reads = data[expected - 2];
        if data_reads > DISABLED_DATA_READS + 1 {
            return Err(MapperError::Invalid(format!(
                "mapper 185 $2007 read count {data_reads}"
            )));
        }
        let chr_enabled = match data[expected - 1] {
            0 => false,
            1 => true,
            other => {
                return Err(MapperError::Invalid(format!(
                    "mapper 185 CHR enable {other}"
                )));
            }
        };
        // Outside submappers 4-7 the register never disables CHR, so a
        // disabled enable there is a state the board cannot reach.
        if !chr_enabled && !matches!(data[3] & 0x0F, 4..=7) {
            return Err(MapperError::Invalid(format!(
                "mapper 185 submapper {} with CHR disabled",
                data[3] & 0x0F
            )));
        }

        self.chr_reg_raw = data[1];
        self.chr_bank = data[2];
        self.sub_mapper = data[3] & 0x0F;
        self.chr_enabled = chr_enabled;
        self.vram.copy_from_slice(&data[4..4 + self.vram.len()]);
        self.data_reads = data_reads;
        self.in_data_read = false;
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation)]
mod tests {
    use super::*;

    fn synth_chr_8k(banks: usize) -> Box<[u8]> {
        let mut v = vec![0u8; banks * CHR_BANK_8K];
        for b in 0..banks {
            v[b * CHR_BANK_8K] = b as u8;
        }
        v.into_boxed_slice()
    }

    fn synth_prg(bytes: usize, fill: u8) -> Box<[u8]> {
        vec![fill; bytes].into_boxed_slice()
    }

    /// CHR answers from power-on, before any register write or `$2007`
    /// read, on every submapper (a rendering fetch is never disabled on
    /// submapper 0).
    #[test]
    fn m185_chr_enabled_at_power_on() {
        for sub in [0u8, 4, 5, 6, 7] {
            let m = CnRom185::new(
                synth_prg(PRG_BANK_32K, 0xFF),
                synth_chr_8k(4),
                Mirroring::Vertical,
                sub,
            )
            .unwrap();
            assert_eq!(m.ppu_peek(0x0000), 0, "submapper {sub}");
        }
    }

    /// One `$2007` read as the bus brackets it: the PPU's memory read at
    /// `addr` happens between the two notifications.
    fn data_read(m: &mut CnRom185, addr: u16) -> u8 {
        m.notify_ppu_data_read(true);
        let v = m.ppu_read(addr);
        assert_eq!(m.ppu_peek(addr), v, "peek agrees inside the read");
        m.notify_ppu_data_read(false);
        v
    }

    /// MP-6 (D10), re-derived from the wiki (MD-7). The current
    /// `INES_Mapper_185` / `CNROM` pages, for submapper 0 ("CHR-ROM-enabling
    /// CS1/CS2 values unknown"): "Disable CHR-ROM for the first two reads
    /// from $2007 after a reset and then enable it." No register value
    /// disables CHR on submapper 0, and rendering fetches are not `$2007`
    /// reads. Until v3.7.4 submapper 0 disabled CHR on a register heuristic
    /// (`(value & $0F) != 0 && value != $13`).
    #[test]
    fn m185_submapper_0_disables_chr_for_the_first_two_2007_reads() {
        let mut m = CnRom185::new(
            synth_prg(PRG_BANK_32K, 0xFF),
            synth_chr_8k(4),
            Mirroring::Vertical,
            0,
        )
        .unwrap();
        m.cpu_write(0x8000, 0x01);
        assert_eq!(
            m.ppu_read(0x0000),
            1,
            "a rendering fetch before any $2007 read"
        );
        assert_eq!(
            data_read(&mut m, 0x0000),
            0xFF,
            "1st $2007 read: CHR disabled"
        );
        assert_eq!(m.ppu_read(0x0000), 1, "between the reads, CHR is there");
        assert_eq!(
            data_read(&mut m, 0x0000),
            0xFF,
            "2nd $2007 read: CHR disabled"
        );
        assert_eq!(data_read(&mut m, 0x0000), 1, "3rd $2007 read: CHR enabled");
        // No register value disables CHR on submapper 0.
        for v in [0x00u8, 0x13, 0x10, 0x20] {
            m.cpu_write(0x8000, v);
            assert_eq!(m.ppu_read(0x0000), v & 0x03, "value {v:#04x} leaves CHR on");
            assert_eq!(data_read(&mut m, 0x0000), v & 0x03);
        }
        // A save state mid-count carries the count.
        let mut m = CnRom185::new(
            synth_prg(PRG_BANK_32K, 0xFF),
            synth_chr_8k(4),
            Mirroring::Vertical,
            0,
        )
        .unwrap();
        assert_eq!(data_read(&mut m, 0x0000), 0xFF);
        let blob = m.save_state();
        let mut m2 = CnRom185::new(
            synth_prg(PRG_BANK_32K, 0xFF),
            synth_chr_8k(4),
            Mirroring::Vertical,
            0,
        )
        .unwrap();
        m2.load_state(&blob).unwrap();
        assert_eq!(data_read(&mut m2, 0x0000), 0xFF, "restored: one read left");
        assert_eq!(data_read(&mut m2, 0x0000), 0, "restored: then enabled");
        // "after a reset": the count starts again.
        m2.reset();
        assert_eq!(
            data_read(&mut m2, 0x0000),
            0xFF,
            "after reset: disabled again"
        );
        assert_eq!(data_read(&mut m2, 0x0000), 0xFF);
        assert_eq!(data_read(&mut m2, 0x0000), 0);
    }

    /// Submappers 4-7 are unaffected by `$2007` reads: the register alone
    /// selects whether CHR answers.
    #[test]
    fn m185_submapper_4_ignores_2007_reads() {
        let mut m = CnRom185::new(
            synth_prg(PRG_BANK_32K, 0xFF),
            synth_chr_8k(4),
            Mirroring::Vertical,
            4,
        )
        .unwrap();
        m.cpu_write(0x8000, 0);
        assert_eq!(
            data_read(&mut m, 0x0000),
            0,
            "enabled value: CHR on the 1st read"
        );
    }

    /// Review on #706: the power-on enable survives a save state on
    /// submappers 5-7 (latch 0 would recompute to disabled), and the v2
    /// layout refuses v1 blobs and values it cannot hold, before writing.
    #[test]
    fn m185_save_state_keeps_the_enable_and_refuses_bad_blobs() {
        for sub in [5u8, 6, 7] {
            let m = CnRom185::new(
                synth_prg(PRG_BANK_32K, 0xFF),
                synth_chr_8k(4),
                Mirroring::Vertical,
                sub,
            )
            .unwrap();
            let blob = m.save_state();
            let mut m2 = CnRom185::new(
                synth_prg(PRG_BANK_32K, 0xFF),
                synth_chr_8k(4),
                Mirroring::Vertical,
                sub,
            )
            .unwrap();
            m2.cpu_write(0x8000, 0x00); // a game's latch of 0: disabled on 5-7
            assert_eq!(m2.ppu_peek(0x0000), 0xFF);
            m2.load_state(&blob).unwrap();
            assert_eq!(
                m2.ppu_peek(0x0000),
                0,
                "submapper {sub}: power-on enable restored"
            );
        }
        let mut m = CnRom185::new(
            synth_prg(PRG_BANK_32K, 0xFF),
            synth_chr_8k(4),
            Mirroring::Vertical,
            0,
        )
        .unwrap();
        let good = m.save_state();
        let mut v1 = good.clone();
        v1[0] = 1;
        assert!(matches!(
            m.load_state(&v1),
            Err(MapperError::UnsupportedVersion(1))
        ));
        let n = good.len();
        // A count of 4, an enable of 2, and (submapper 0) a disabled enable,
        // which submapper 0 cannot reach.
        for (at, value) in [(n - 2, 4u8), (n - 1, 2u8), (n - 1, 0u8)] {
            let mut bad = good.clone();
            bad[at] = value;
            m.cpu_write(0x8000, 0x02);
            let before = m.save_state();
            assert!(
                matches!(m.load_state(&bad), Err(MapperError::Invalid(_))),
                "byte {at} = {value}"
            );
            assert_eq!(m.save_state(), before, "nothing written on refusal");
        }
    }

    #[test]
    fn m185_submapper_exact_match() {
        let mut m = CnRom185::new(
            synth_prg(PRG_BANK_32K, 0xFF),
            synth_chr_8k(4),
            Mirroring::Vertical,
            4, // enabled iff (value & 3) == 0
        )
        .unwrap();
        m.cpu_write(0x8000, 0); // (0 & 3) == 0 -> enabled, bank 0
        assert_eq!(m.ppu_read(0x0000), 0);
        m.cpu_write(0x8000, 1); // (1 & 3) == 1 != 0 -> disabled
        assert_eq!(m.ppu_read(0x0000), 0xFF);
    }
}
