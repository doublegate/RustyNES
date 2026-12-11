//! Konami VRC2 (mappers 22, and sub-variants of 23 / 25).
//!
//! The VRC2 and VRC4 share a register map that is *identical in decode* but
//! *rewired at the pins*: each PCB revision ties the two low register-select
//! address lines to a different pair of CPU address pins, so the same write
//! reaches a different register depending on the board. That rewiring is the
//! only real difference between the mapper numbers, and it is isolated in
//! [`vrc_a_bits`] (duplicated in `m021_vrc4.rs`, as the crate duplicates its
//! other small shared helpers rather than coupling board modules).
//!
//! VRC2 exposes a one-byte CHR latch and, unlike VRC4, has **no IRQ counter**
//! and no on-cart audio. Its siblings: `m021_vrc4.rs`, `m073_vrc3.rs`,
//! `m024_vrc6.rs`, `m085_vrc7.rs`, `m075_vrc1.rs`.
//!
//! # `$6000-$7FFF`
//!
//! `nesdev_wiki/VRC2_and_VRC4.xhtml` ("Banks", VRC2): "CPU $6000-$6FFF: 1 bit
//! latch, or CPU $6000-$7FFF: optional 8 KiB RAM". The chip's own
//! `$6000-$6FFF` port was meant as a Microwire EEPROM interface; "how it
//! works in practice" is a 1-bit read/write latch on D0, with "open bus for
//! the top 7 bits", and "Reads from $7000-7FFF only ever return open bus".
//! Only one VRC2 game carried 8 KiB of RAM, on an external decode. So a board
//! has the RAM when its header declares it (NES 2.0 PRG-RAM or PRG-NVRAM, or
//! the iNES 1.0 battery bit) and the latch otherwise; until v3.7.4 every VRC2
//! had 8 KiB of RAM there (synthesis MP-5 / D14).
//!
//! See `docs/mappers.md` §Mapper coverage matrix.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_lossless,
    clippy::missing_const_for_fn,
    clippy::needless_pass_by_ref_mut,
    clippy::manual_range_patterns,
    clippy::match_same_arms,
    clippy::struct_excessive_bools,
    clippy::doc_markdown,
    clippy::range_plus_one,
    clippy::single_match_else,
    clippy::bool_to_int_with_if,
    clippy::unnested_or_patterns,
    clippy::single_match,
    clippy::doc_lazy_continuation,
    clippy::too_long_first_doc_paragraph
)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperError};
use alloc::{boxed::Box, vec::Vec};
use alloc::{format, vec};

const PRG_BANK_8K: usize = 0x2000;
const CHR_BANK_1K: usize = 0x0400;
const CHR_BANK_8K: usize = 0x2000;
const NAMETABLE_SIZE: usize = 0x0400;
const NAMETABLE_SIZE_U16: u16 = 0x0400;

/// Version byte this board writes in its mapper save-state section.
///
/// **v1** (through v2.9.1) carried the banking and mirroring registers and
/// the 2 KiB nametable RAM -- and nothing else. The 8 KiB PRG-RAM at
/// `$6000-$7FFF` and, on a CHR-RAM cartridge, the 8 KiB CHR-RAM were left
/// out, and the `.rns` container has no other section that carries
/// cartridge RAM, so every save-state load, rewind step, run-ahead frame and
/// netplay rollback kept whatever RAM the running game held instead of the
/// saved one (core audit v2.9.2 AUD-02). **v2** appends the PRG-RAM, then the
/// CHR-RAM when present. Since v2.9.8 (ADR 0042)
/// `load_state` reads v2 only and refuses a v1 blob, which it used to load
/// with the RAM left untouched.
///
/// v2 remains the layout of a board WITH PRG-RAM, byte for byte. A board
/// without it (the `$6000-$6FFF` 1-bit latch, v3.7.4) writes
/// [`VRC2_LATCH_SECTION_VERSION`] instead.
const VRC2_SECTION_VERSION: u8 = 2;

/// v3 (v3.7.4): the layout of a latch board: v2's core and CHR-RAM, no
/// PRG-RAM block, then the latch byte. A distinct version keeps the two
/// layouts apart (a 1-byte-RAM board and a latch board would otherwise have
/// the same length) and makes a latch-board state from before v3.7.4,
/// which was written as v2 with 8 KiB of RAM, an explicit
/// `UnsupportedVersion` rather than a length error. Each board reads only
/// its own layout (ADR 0042), as VRC7 and mapper 99 already do with theirs.
const VRC2_LATCH_SECTION_VERSION: u8 = 3;

/// The largest PRG-RAM the `$6000-$7FFF` window holds.
const PRG_RAM_MAX: usize = 8 * 1024;

fn nametable_offset(addr: u16, mirroring: Mirroring) -> usize {
    let table = (((addr - 0x2000) / NAMETABLE_SIZE_U16) & 0x03) as u8;
    let local = (addr as usize) & (NAMETABLE_SIZE - 1);
    let physical = mirroring.physical_bank(table);
    physical * NAMETABLE_SIZE + local
}

/// Map a VRC2/4 register address to its (a0, a1) register-select pin pair.
///
/// Per the nesdev "VRC2 and VRC4" wiki, the iNES mapper number selects
/// which CPU address lines are wired to the chip's A0/A1 register-select
/// pins.  On real Konami boards the two candidate lines for each pin are
/// physically tied together, so a write to *either* one drives the pin —
/// the hardware ORs them.  Modelling that OR (rather than picking a single
/// bit) is what makes submapper-0 iNES-1.0 ROMs decode correctly: e.g.
/// mapper 23 games write CHR registers at both `$x002/$x003` (A1/A0) and
/// `$x008/$x00C` (A3/A2), and a single-bit decoder collapses the latter
/// set onto register 0.
///
/// Here `a0` is the chip's *high-nibble* select (register address +1) and
/// `a1` is the *next-register* select (register address +2), matching how
/// the callers consume the pair: `slot = a1 ? base+1 : base` and
/// `low = !a0`.  Mapped to CPU address lines per mapper:
///
/// | Mapper | a0 (high) driven by | a1 (reg-sel) driven by |
/// |--------|---------------------|------------------------|
/// | 21     | A1, A6              | A2, A7                 |  (VRC4a/c)
/// | 22     | A1                  | A0                     |  (VRC2a — A0/A1 SWAPPED)
/// | 23     | A0, A2              | A1, A3                 |  (VRC4e/f, VRC2b)
/// | 25     | A1, A3              | A0, A2                 |  (VRC4b/d, VRC2c — swapped)
///
/// VRC2a (mapper 22) and VRC2c (mapper 25) both wire the chip's A0 register
/// pin to CPU A1 and A1 to CPU A0 (the swap); VRC2b (mapper 23) is straight.
/// The v2.4.0 fix swapped 25 but left 22 straight, leaving TwinBee 3's BG
/// tiles scrambled (the sprite slots happened to land right); v2.4.1 swaps 22.
///
/// Verified against the per-game register-write traces (Crisis Force /
/// Akumajou = mapper 23 use offsets $0/$4/$8/$C; Wai Wai World 2 = mapper
/// 21 use $0/$2/$4/$6; TwinBee 3 = mapper 22 and Goemon Gaiden = mapper 25
/// use $0/$1/$2/$3).  NES 2.0 submappers, when present, pin a single line;
/// OR-ing the candidate lines is a superset that decodes those correctly
/// because a given ROM only toggles one of the board-tied lines.
fn vrc_a_bits(mapper_id: u16, _submapper: u8, addr: u16) -> (bool, bool) {
    let bit = |n: u16| (addr >> n) & 1 != 0;
    match mapper_id {
        21 => (bit(1) | bit(6), bit(2) | bit(7)),
        22 => (bit(1), bit(0)), // VRC2a: A0/A1 SWAPPED (chip A0<-CPU A1)
        25 => (bit(1) | bit(3), bit(0) | bit(2)), // VRC2c/VRC4b/d: swapped
        // Mapper 23 (and any other VRC2/4 fallback).
        _ => (bit(0) | bit(2), bit(1) | bit(3)),
    }
}

/// VRC2 (Mapper 22 + sub-variants of 23/25).
pub struct Vrc2 {
    prg_rom: Box<[u8]>,
    chr_rom: Box<[u8]>,
    vram: Box<[u8]>,
    chr_is_ram: bool,
    prg_lo: u8,
    prg_mid: u8,
    chr: [u8; 8],
    mirroring: Mirroring,
    mapper_id: u16,
    submapper: u8,
    /// WRAM at $6000-$7FFF on a board whose header declares it (T-60-003b,
    /// 2026-05-17; header-gated since v3.7.4). Empty on a latch board.
    prg_ram: Box<[u8]>,
    /// The `$6000-$6FFF` 1-bit latch (D0), on a board without `prg_ram`.
    latch: u8,
}

impl Vrc2 {
    /// Construct a VRC2 board with 8 KiB of PRG-RAM at `$6000-$7FFF`.
    ///
    /// The ROM loader uses [`Self::with_prg_ram`], which picks the RAM or the
    /// 1-bit latch from the header.
    ///
    /// # Errors
    ///
    /// Returns [`MapperError::Invalid`] on size mismatch.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mapper_id: u16,
        submapper: u8,
        mirroring: Mirroring,
    ) -> Result<Self, MapperError> {
        Self::with_prg_ram(
            prg_rom,
            chr_rom,
            mapper_id,
            submapper,
            mirroring,
            PRG_RAM_MAX,
        )
    }

    /// Construct a VRC2 board with `prg_ram_bytes` of PRG-RAM at
    /// `$6000-$7FFF`, or, when it is 0, the `$6000-$6FFF` 1-bit latch
    /// (`VRC2_and_VRC4`, "Banks"). A size above the 8 KiB window is clamped
    /// to it; a smaller one repeats through the window (`$6000 + i` is cell
    /// `i % size`), whether or not it is a power of two. The ROM loader only
    /// passes header sizes (NES 2.0 sizes are `64 << n`).
    ///
    /// # Errors
    ///
    /// Returns [`MapperError::Invalid`] on size mismatch.
    pub fn with_prg_ram(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mapper_id: u16,
        submapper: u8,
        mirroring: Mirroring,
        prg_ram_bytes: usize,
    ) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "VRC2 PRG-ROM size {} is not a non-zero multiple of 8 KiB",
                prg_rom.len()
            )));
        }
        let chr_is_ram = chr_rom.is_empty();
        let chr: Box<[u8]> = if chr_is_ram {
            vec![0u8; CHR_BANK_8K].into_boxed_slice()
        } else if chr_rom.len().is_multiple_of(CHR_BANK_1K) {
            chr_rom
        } else {
            return Err(MapperError::Invalid(format!(
                "VRC2 CHR-ROM size {} is not a multiple of 1 KiB",
                chr_rom.len()
            )));
        };
        Ok(Self {
            prg_rom,
            chr_rom: chr,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            chr_is_ram,
            prg_lo: 0,
            prg_mid: 1,
            chr: [0; 8],
            mirroring,
            mapper_id,
            submapper,
            // WRAM at $6000-$7FFF (T-60-003b) only where the board has it.
            prg_ram: vec![0u8; prg_ram_bytes.min(PRG_RAM_MAX)].into_boxed_slice(),
            latch: 0,
        })
    }

    /// Whether `$6000-$6FFF` is the 1-bit latch (no PRG-RAM on the board).
    fn has_latch(&self) -> bool {
        self.prg_ram.is_empty()
    }

    fn prg_offset(&self, addr: u16) -> usize {
        let total_8k = (self.prg_rom.len() / PRG_BANK_8K).max(1);
        let last1 = total_8k - 1;
        let last2 = total_8k.saturating_sub(2);
        let bank = match addr & 0xE000 {
            0x8000 => (self.prg_lo as usize) % total_8k,
            0xA000 => (self.prg_mid as usize) % total_8k,
            0xC000 => last2,
            0xE000 => last1,
            _ => 0,
        };
        bank * PRG_BANK_8K + (addr as usize & 0x1FFF)
    }

    fn chr_offset(&self, addr: u16) -> usize {
        let addr = (addr & 0x1FFF) as usize;
        let total_1k = (self.chr_rom.len() / CHR_BANK_1K).max(1);
        let slot = addr / CHR_BANK_1K;
        // VRC2a (mapper 22) does not connect the low bit of the CHR bank
        // value: the effective 1 KiB bank is `register >> 1`.  Real ROMs
        // rely on this — e.g. TwinBee 3 writes bank $A8 (168) to a slot of
        // a 128 KiB (128-bank) CHR-ROM, which is only in range as $54 (84)
        // after the shift.  CHR-RAM carts (chr_is_ram) address linearly,
        // and only mapper 22 has the dropped-low-bit wiring (mappers 23/25
        // are routed to the Vrc4 type, but guard on the id regardless).
        let raw = if self.mapper_id == 22 && !self.chr_is_ram {
            self.chr[slot] as usize >> 1
        } else {
            self.chr[slot] as usize
        };
        let bank = raw % total_1k;
        bank * CHR_BANK_1K + (addr & (CHR_BANK_1K - 1))
    }

    fn write_chr_reg(&mut self, slot: usize, low: bool, value: u8) {
        let cur = self.chr[slot];
        let v = if low {
            (cur & 0xF0) | (value & 0x0F)
        } else {
            (cur & 0x0F) | ((value & 0x1F) << 4)
        };
        self.chr[slot] = v;
    }
}

impl Mapper for Vrc2 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr_rom, !self.chr_is_ram)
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

    // A latch board drives `$6000-$6FFF` (D0 only) and nothing at
    // `$7000-$7FFF`; a RAM board drives the whole window (the default rule:
    // `sram()` is non-empty).
    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        match addr {
            0x4020..=0x5FFF => true,
            0x6000..=0x6FFF => false,
            0x7000..=0x7FFF => self.has_latch(),
            _ => false,
        }
    }

    // "Reads from $6000-6FFF return open bus for the top 7 bits."
    fn cpu_read_driven_mask(&self, addr: u16) -> u8 {
        if self.has_latch() && (0x6000..=0x6FFF).contains(&addr) {
            0x01
        } else {
            0xFF
        }
    }

    // Board identity, fixed at construction: only a latch board drives part
    // of a byte in `$6000-$FFFF`.
    fn may_drive_partial_prg(&self) -> bool {
        self.has_latch()
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x6000..=0x6FFF if self.has_latch() => self.latch,
            0x7000..=0x7FFF if self.has_latch() => 0,
            // T-60-003b (2026-05-17): Konami's VRC2 carts include 8KB
            // battery-backed WRAM at $6000-$7FFF (e.g., Ganbare Goemon 2
            // reads its save magic from $7E14 area at boot). Pre-fix
            // returned 0 here; the games' save-validation paths got
            // stuck-at-uniform-gray as a result. Now reads the
            // allocated `prg_ram` byte.
            0x6000..=0x7FFF => self.prg_ram[(addr - 0x6000) as usize % self.prg_ram.len()],
            0x8000..=0xFFFF => {
                let off = self.prg_offset(addr);
                self.prg_rom[off % self.prg_rom.len()]
            }
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        // T-60-003b (2026-05-17): WRAM at $6000-$7FFF (paired with the
        // read fix above). Without the write path, save data written by
        // the game is silently dropped on the floor.
        if (0x6000..=0x7FFF).contains(&addr) {
            if self.has_latch() {
                // The latch takes D0 at `$6000-$6FFF`; `$7000-$7FFF` holds
                // nothing on a latch board.
                if addr < 0x7000 {
                    self.latch = value & 0x01;
                }
            } else {
                let len = self.prg_ram.len();
                self.prg_ram[(addr - 0x6000) as usize % len] = value;
            }
            return;
        }
        let (a0, a1) = vrc_a_bits(self.mapper_id, self.submapper, addr);
        match addr & 0xF000 {
            0x8000 => self.prg_lo = value & 0x1F,
            0x9000 => {
                // NESdev "VRC2 and VRC4", Mirroring Control: "VRC2 supports
                // only vertical or horizontal mirroring. Bit 1 is ignored."
                // (The one-screen values 2 / 3 are VRC4-only.) Until v3.2.0
                // this decoded all four, like the VRC4.
                self.mirroring = if (value & 1) == 0 {
                    Mirroring::Vertical
                } else {
                    Mirroring::Horizontal
                };
            }
            0xA000 => self.prg_mid = value & 0x1F,
            0xB000 => {
                let slot = if a1 { 1 } else { 0 };
                self.write_chr_reg(slot, !a0, value);
            }
            0xC000 => {
                let slot = if a1 { 3 } else { 2 };
                self.write_chr_reg(slot, !a0, value);
            }
            0xD000 => {
                let slot = if a1 { 5 } else { 4 };
                self.write_chr_reg(slot, !a0, value);
            }
            0xE000 => {
                let slot = if a1 { 7 } else { 6 };
                self.write_chr_reg(slot, !a0, value);
            }
            _ => {}
        }
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => {
                let off = self.chr_offset(addr);
                self.chr_rom[off % self.chr_rom.len()]
            }
            0x2000..=0x3EFF => self.vram[nametable_offset(addr, self.mirroring) % self.vram.len()],
            _ => 0,
        }
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => {
                let off = self.chr_offset(addr);
                self.chr_rom[off % self.chr_rom.len()]
            }
            0x2000..=0x3EFF => self.vram[nametable_offset(addr, self.mirroring) % self.vram.len()],
            _ => 0,
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => {
                // The chip's CHR bank outputs address whatever sits on the
                // CHR bus, so a CHR-RAM image is written through the same
                // banking it is read through (`T-VRC4-CHRRAM-BANKING`,
                // v3.3.0; writes went to `addr % len` before, and a game
                // could not read back what it wrote).
                if self.chr_is_ram {
                    let off = self.chr_offset(addr);
                    self.chr_rom[off] = value;
                }
            }
            0x2000..=0x3EFF => {
                let off = nametable_offset(addr, self.mirroring) % self.vram.len();
                self.vram[off] = value;
            }
            _ => {}
        }
    }

    fn current_mirroring(&self) -> Mirroring {
        self.mirroring
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(20 + self.vram.len() + self.ram_block_len());
        out.push(self.section_version());
        out.push(self.prg_lo);
        out.push(self.prg_mid);
        out.extend_from_slice(&self.chr);
        out.push(self.mirroring as u8);
        out.extend_from_slice(&self.vram);
        // --- v2 tail: the on-cart RAM (see `VRC2_SECTION_VERSION`) ---
        out.extend_from_slice(&self.prg_ram);
        if self.chr_is_ram {
            out.extend_from_slice(&self.chr_rom);
        }
        // v3.7.4: a latch board (no PRG-RAM) appends its latch byte under
        // version 3; a RAM board's v2 layout is unchanged.
        if self.has_latch() {
            out.push(self.latch);
        }
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let version = data.first().copied().unwrap_or(0);
        // Only the current layout is read (v2.9.8, ADR 0042). A v1 blob, which
        // stopped before the RAM block, is refused rather than loaded with the
        // RAM left as it was; so is the other board kind's layout (v2 on a
        // latch board, v3 on a RAM board). Checked before the length.
        if version != self.section_version() {
            return Err(MapperError::UnsupportedVersion(version));
        }
        let ram_len = self.ram_block_len();
        // The whole length is validated before the first field is written.
        let core_len = 12 + self.vram.len();
        let expected = core_len + ram_len;
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        let latch = if self.has_latch() {
            // The latch is one bit; any other value is a state this board
            // cannot reach, refused before anything is written.
            let v = data[expected - 1];
            if v > 1 {
                return Err(MapperError::Invalid(format!("VRC2 latch {v}")));
            }
            Some(v)
        } else {
            None
        };
        // Decoded before any field is written, so a bad blob changes nothing.
        let mirroring = match data[11] {
            0 => Mirroring::Horizontal,
            1 => Mirroring::Vertical,
            2 => Mirroring::SingleScreenA,
            3 => Mirroring::SingleScreenB,
            4 => Mirroring::FourScreen,
            5 => Mirroring::MapperControlled,
            other => return Err(MapperError::Invalid(format!("mirroring {other}"))),
        };
        self.prg_lo = data[1];
        self.prg_mid = data[2];
        self.chr.copy_from_slice(&data[3..11]);
        self.mirroring = mirroring;
        self.vram.copy_from_slice(&data[12..core_len]);
        let (prg, rest) = data[core_len..].split_at(self.prg_ram.len());
        self.prg_ram.copy_from_slice(prg);
        if self.chr_is_ram {
            self.chr_rom.copy_from_slice(&rest[..self.chr_rom.len()]);
        }
        if let Some(v) = latch {
            self.latch = v;
        }
        Ok(())
    }
}

impl Vrc2 {
    /// The save-state layout this board writes and reads: v2 with PRG-RAM,
    /// v3 for the latch board.
    fn section_version(&self) -> u8 {
        if self.has_latch() {
            VRC2_LATCH_SECTION_VERSION
        } else {
            VRC2_SECTION_VERSION
        }
    }

    /// Bytes after the core: the PRG-RAM (whatever size the header gave;
    /// none on a latch board), the 8 KiB CHR-RAM when the cartridge has no
    /// CHR-ROM, and on a latch board (v3) the latch byte. Derived from the
    /// loaded ROM, so a save and its load (same ROM, checked by the `.rns`
    /// hash tag) agree.
    fn ram_block_len(&self) -> usize {
        self.prg_ram.len()
            + if self.chr_is_ram {
                self.chr_rom.len()
            } else {
                0
            }
            + usize::from(self.has_latch())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synth(banks_8k: usize) -> Box<[u8]> {
        let mut v = vec![0u8; banks_8k * PRG_BANK_8K];
        for b in 0..banks_8k {
            v[b * PRG_BANK_8K] = b as u8;
        }
        v.into_boxed_slice()
    }

    fn synth_chr(banks_1k: usize) -> Box<[u8]> {
        let mut v = vec![0u8; banks_1k * CHR_BANK_1K];
        for b in 0..banks_1k {
            v[b * CHR_BANK_1K] = b as u8;
        }
        v.into_boxed_slice()
    }

    #[test]
    fn vrc24_a_bits_per_board_pin_rewiring() {
        // The a0 (high-nibble) and a1 (register-select) pins are wired to
        // different CPU address lines per mapper number. On real Konami
        // boards the two candidate lines for each pin are tied together, so
        // the decode ORs them. Confirmed against per-game register-write
        // traces (see vrc_a_bits doc comment). Base $8000; only the low
        // decode bits matter. `(a0, a1)`.
        //
        // Mapper 21: a0 = A1|A6, a1 = A2|A7.
        assert_eq!(vrc_a_bits(21, 0, 0x8000 | (1 << 1)), (true, false));
        assert_eq!(vrc_a_bits(21, 0, 0x8000 | (1 << 6)), (true, false));
        assert_eq!(vrc_a_bits(21, 0, 0x8000 | (1 << 2)), (false, true));
        assert_eq!(vrc_a_bits(21, 0, 0x8000 | (1 << 7)), (false, true));
        // Mapper 22 (VRC2a): a0 = A1, a1 = A0 (SWAPPED, like VRC2c/m25).
        assert_eq!(vrc_a_bits(22, 0, 0x8000 | (1 << 1)), (true, false));
        assert_eq!(vrc_a_bits(22, 0, 0x8000 | (1 << 0)), (false, true));
        // Mapper 23: a0 = A0|A2, a1 = A1|A3 (Crisis Force uses A2/A3).
        assert_eq!(vrc_a_bits(23, 0, 0x8000 | (1 << 0)), (true, false));
        assert_eq!(vrc_a_bits(23, 0, 0x8000 | (1 << 2)), (true, false));
        assert_eq!(vrc_a_bits(23, 0, 0x8000 | (1 << 1)), (false, true));
        assert_eq!(vrc_a_bits(23, 0, 0x8000 | (1 << 3)), (false, true));
        // Mapper 25: a0 = A1|A3, a1 = A0|A2 (swapped).
        assert_eq!(vrc_a_bits(25, 0, 0x8000 | (1 << 1)), (true, false));
        assert_eq!(vrc_a_bits(25, 0, 0x8000 | (1 << 3)), (true, false));
        assert_eq!(vrc_a_bits(25, 0, 0x8000 | (1 << 0)), (false, true));
        assert_eq!(vrc_a_bits(25, 0, 0x8000 | (1 << 2)), (false, true));
    }

    #[test]
    fn vrc2_prg_bank_registers_and_fixed_banks() {
        // 8 PRG banks (each tagged with its index byte at the bank base).
        let mut m = Vrc2::new(synth(8), synth_chr(8), 22, 0, Mirroring::Vertical).unwrap();
        // $8000 selects the $8000-$9FFF bank (prg_lo); $A000 selects the
        // $A000-$BFFF bank (prg_mid). $C000/$E000 are fixed to last-2/last-1.
        m.cpu_write(0x8000, 3);
        m.cpu_write(0xA000, 5);
        assert_eq!(m.cpu_read(0x8000), 3, "prg_lo -> bank 3");
        assert_eq!(m.cpu_read(0xA000), 5, "prg_mid -> bank 5");
        assert_eq!(m.cpu_read(0xC000), 6, "fixed -> last-2 (bank 6 of 8)");
        assert_eq!(m.cpu_read(0xE000), 7, "fixed -> last-1 (bank 7 of 8)");
        // The 5-bit bank field masks high bits.
        m.cpu_write(0x8000, 0xE0 | 2);
        assert_eq!(m.cpu_read(0x8000), 2, "high bits above 5-bit field ignored");
    }

    /// NES 2.0 submapper 3 on mappers 23 and 25 is the VRC2 (VRC2b / VRC2c),
    /// which "should not implement VRC4-only capabilities" (nesdev "NES 2.0
    /// submappers"): it is built as [`Vrc2`] -- no IRQ, H/V mirroring only --
    /// while submapper 0 stays the VRC4 superset. Until v3.2.0 every 23 / 25
    /// image was built as VRC4.
    #[test]
    fn mappers_23_and_25_submapper_3_build_the_vrc2() {
        fn rom(mapper: u8, sub: u8) -> Vec<u8> {
            let mut r = vec![0u8; 16 + 128 * 1024 + 128 * 1024];
            r[..4].copy_from_slice(b"NES\x1A");
            r[4] = 8;
            r[5] = 16;
            r[6] = (mapper & 0x0F) << 4;
            r[7] = (mapper & 0xF0) | 0x08; // NES 2.0
            r[8] = sub << 4;
            r
        }
        for mapper in [23u8, 25] {
            let (_c, mut vrc2) = crate::parse(&rom(mapper, 3)).expect("parses");
            assert!(!vrc2.caps().irq_source, "mapper {mapper} sub 3: no IRQ");
            vrc2.cpu_write(0x9000, 2);
            assert_eq!(
                vrc2.current_mirroring(),
                Mirroring::Vertical,
                "mapper {mapper} sub 3"
            );
            let (_c, mut vrc4) = crate::parse(&rom(mapper, 0)).expect("parses");
            assert!(vrc4.caps().irq_source, "mapper {mapper} sub 0: VRC4 IRQ");
            vrc4.cpu_write(0x9000, 2);
            assert_eq!(
                vrc4.current_mirroring(),
                Mirroring::SingleScreenA,
                "mapper {mapper} sub 0"
            );
        }
    }

    #[test]
    fn vrc2_mirroring_control_register() {
        let mut m = Vrc2::new(synth(8), synth_chr(8), 22, 0, Mirroring::Vertical).unwrap();
        m.cpu_write(0x9000, 0);
        assert_eq!(m.mirroring, Mirroring::Vertical);
        m.cpu_write(0x9000, 1);
        assert_eq!(m.mirroring, Mirroring::Horizontal);
        m.cpu_write(0x9000, 2);
        assert_eq!(m.mirroring, Mirroring::Vertical);
        m.cpu_write(0x9000, 3);
        assert_eq!(m.mirroring, Mirroring::Horizontal);
    }

    #[test]
    fn vrc2_chr_bank_low_high_nibble_split() {
        // CHR registers are written as low/high nibbles selected by a0, with
        // the bank slot pair selected by a1. Using VRC2b default wiring
        // (a0=bit0, a1=bit1), $B000 writes CHR slot 0 (a1=0): low nibble at
        // a0=0, high nibble at a0=1. Assemble bank 0x12 into slot 0 and read
        // CHR byte 0 (each CHR bank base is tagged with its index byte).
        let mut m = Vrc2::new(synth(8), synth_chr(0x20), 23, 3, Mirroring::Vertical).unwrap();
        // $B000 (a0=0): low nibble = 0x2.
        m.cpu_write(0xB000, 0x2);
        // $B001 (a0=1): high nibble = 0x1 -> bank = 0x12.
        m.cpu_write(0xB001, 0x1);
        assert_eq!(m.ppu_read(0x0000), 0x12, "CHR slot 0 -> bank 0x12");
    }

    /// `T-VRC4-CHRRAM-BANKING`: on a CHR-RAM image the chip's CHR bank
    /// outputs address the RAM exactly as they would a ROM, so a pattern byte
    /// written through a banked slot must be read back through it, and through
    /// any other slot selecting the same 1 KiB bank. Until v3.3.0 writes went
    /// to `addr % len`, unbanked, while reads were banked, so a game could not
    /// read back what it wrote.
    #[test]
    fn vrc2_chr_ram_writes_are_banked_like_reads() {
        let mut m = Vrc2::new(synth(8), Box::new([]), 22, 0, Mirroring::Vertical).unwrap();
        m.cpu_write(0xB000, 3); // slot 0 -> 1 KiB bank 3
        m.cpu_write(0xC000, 3); // slot 2 -> 1 KiB bank 3
        m.ppu_write(0x0005, 0x77);
        assert_eq!(m.ppu_read(0x0005), 0x77, "read back through the same slot");
        assert_eq!(m.ppu_read(0x0805), 0x77, "and through slot 2, also bank 3");
        assert_eq!(m.ppu_read(0x0405), 0x00, "slot 1 is bank 0, untouched");
    }

    /// Core audit v2.9.2 AUD-02: the section carries the 8 KiB PRG-RAM and,
    /// on a CHR-RAM board, the 8 KiB CHR-RAM. The core-level pin is
    /// `rustynes_core::nes::tests::every_board_snapshot_carries_cartridge_ram`.
    /// An iNES image for the VRC2 tests: 32 KiB PRG, 8 KiB CHR-ROM.
    /// `nes2_prg_ram` (`Some(shift)`) writes an NES 2.0 header whose byte 10
    /// low nibble is `shift` (0 = no volatile PRG-RAM); `battery` sets byte 6
    /// bit 1.
    fn vrc2_image(mapper: u8, submapper: u8, nes2_prg_ram: Option<u8>, battery: bool) -> Vec<u8> {
        let mut rom = vec![0u8; 16 + 32 * 1024 + 8 * 1024];
        rom[..4].copy_from_slice(b"NES\x1A");
        rom[4] = 2;
        rom[5] = 1;
        rom[6] = (mapper << 4) | (u8::from(battery) << 1);
        rom[7] = mapper & 0xF0;
        if let Some(shift) = nes2_prg_ram {
            rom[7] |= 0x08;
            rom[8] = submapper << 4;
            rom[10] = shift;
        }
        rom
    }

    /// MP-5 (D14). `nesdev_wiki/VRC2_and_VRC4.xhtml`, "Banks / VRC2": "CPU
    /// $6000-$6FFF: 1 bit latch, or CPU $6000-$7FFF: optional 8 KiB RAM";
    /// "Microwire interface ($6000-$6FFF) VRC2": "How it works in practice:
    /// `.... ...L` 1-bit latch value (r/w)", and "Reads from $6000-6FFF return
    /// open bus for the top 7 bits. Reads from $7000-7FFF only ever return
    /// open bus." A board with no RAM in its header has the latch; until
    /// v3.7.4 every VRC2 had 8 KiB of RAM there.
    #[test]
    fn vrc2_without_prg_ram_has_the_one_bit_latch() {
        for (what, rom) in [
            (
                "iNES 1.0 mapper 22, no battery",
                vrc2_image(22, 0, None, false),
            ),
            (
                "NES 2.0 mapper 23/3, no PRG-RAM",
                vrc2_image(23, 3, Some(0), false),
            ),
            (
                "NES 2.0 mapper 25/3, no PRG-RAM",
                vrc2_image(25, 3, Some(0), false),
            ),
        ] {
            let (_cart, mut m) = crate::parse(&rom).expect("parses");
            assert!(m.sram().is_empty(), "{what}: no save RAM");
            assert!(!m.cpu_read_unmapped(0x6000), "{what}: latch decoded");
            assert!(!m.cpu_read_unmapped(0x6FFF), "{what}: latch decoded");
            assert!(m.cpu_read_unmapped(0x7000), "{what}: $7000 floats");
            assert!(m.cpu_read_unmapped(0x7FFF), "{what}: $7FFF floats");
            assert!(m.may_drive_partial_prg(), "{what}: bus merges the mask");
            assert_eq!(m.cpu_read_driven_mask(0x6ABC), 0x01, "{what}: D0 only");
            assert_eq!(
                m.cpu_read_driven_mask(0x8000),
                0xFF,
                "{what}: PRG-ROM whole"
            );
            m.cpu_write(0x6000, 0xFF);
            assert_eq!(m.cpu_read(0x6800) & 0x01, 1, "{what}: latch set");
            m.cpu_write(0x6FFF, 0xFE);
            assert_eq!(m.cpu_read(0x6000) & 0x01, 0, "{what}: latch takes D0");
            m.cpu_write(0x6000, 0x01);
            m.cpu_write(0x7000, 0x00); // $7000-$7FFF: nothing there
            assert_eq!(
                m.cpu_read(0x6000) & 0x01,
                1,
                "{what}: $7000 is not the latch"
            );
            // The latch survives a save-state round trip.
            let blob = m.save_state();
            let (_c2, mut m2) = crate::parse(&rom).expect("parses");
            m2.load_state(&blob).unwrap();
            assert_eq!(m2.cpu_read(0x6000) & 0x01, 1, "{what}: latch restored");
        }
    }

    /// The two layouts are kept apart (review on #706): a RAM board reads v2
    /// only and a latch board v3 only, the version checked before the
    /// length; a latch value above 1 is refused before anything is written.
    #[test]
    fn vrc2_save_state_layouts_refuse_each_other() {
        let latch_rom = vrc2_image(22, 0, None, false);
        let ram_rom = vrc2_image(22, 0, None, true);
        let (_c, mut latch) = crate::parse(&latch_rom).unwrap();
        let (_c, mut ram) = crate::parse(&ram_rom).unwrap();
        let latch_blob = latch.save_state();
        let ram_blob = ram.save_state();
        assert_eq!(latch_blob[0], 3, "latch board writes v3");
        assert_eq!(ram_blob[0], 2, "RAM board keeps v2");
        // A pre-v3.7.4 latch-board state was a v2 RAM-board blob.
        assert!(matches!(
            latch.load_state(&ram_blob),
            Err(MapperError::UnsupportedVersion(2))
        ));
        assert!(matches!(
            ram.load_state(&latch_blob),
            Err(MapperError::UnsupportedVersion(3))
        ));
        let mut bad = latch_blob;
        *bad.last_mut().unwrap() = 2;
        latch.cpu_write(0x6000, 1);
        let before = latch.save_state();
        assert!(matches!(
            latch.load_state(&bad),
            Err(MapperError::Invalid(_))
        ));
        assert_eq!(latch.save_state(), before, "nothing written on refusal");
    }

    /// The boards that have RAM keep it, unchanged: the battery bit on an
    /// iNES 1.0 header, or PRG-RAM / PRG-NVRAM in an NES 2.0 header.
    #[test]
    fn vrc2_with_prg_ram_keeps_it() {
        for (what, rom) in [
            ("iNES 1.0 mapper 22, battery", vrc2_image(22, 0, None, true)),
            (
                "NES 2.0 mapper 23/3, 8 KiB PRG-RAM",
                vrc2_image(23, 3, Some(7), false),
            ),
            (
                "NES 2.0 mapper 25/3, 8 KiB PRG-NVRAM",
                vrc2_image(25, 3, Some(0x70), true),
            ),
        ] {
            let (_cart, mut m) = crate::parse(&rom).expect("parses");
            assert_eq!(m.sram().len(), 8 * 1024, "{what}: 8 KiB");
            assert!(!m.may_drive_partial_prg(), "{what}: no partial drive");
            assert!(!m.cpu_read_unmapped(0x7E14), "{what}: RAM decoded");
            m.cpu_write(0x7E14, 0xA5);
            m.cpu_write(0x6000, 0x5A);
            assert_eq!(m.cpu_read(0x7E14), 0xA5, "{what}");
            assert_eq!(m.cpu_read(0x6000), 0x5A, "{what}");
        }
    }

    /// A header smaller than the window repeats through it: NES 2.0 byte 10
    /// low nibble 5 is `64 << 5` = 2 KiB, so `$6800` is `$6000`'s cell.
    #[test]
    fn vrc2_small_prg_ram_repeats_through_the_window() {
        let (_c, mut m) = crate::parse(&vrc2_image(23, 3, Some(5), false)).unwrap();
        assert_eq!(m.sram().len(), 2 * 1024);
        m.cpu_write(0x6000, 0x3C);
        assert_eq!(m.cpu_read(0x6800), 0x3C);
        assert_eq!(m.cpu_read(0x7800), 0x3C);
    }

    /// A latch board with CHR-RAM: the v3 layout carries the CHR-RAM, then
    /// the latch (review on #706).
    #[test]
    fn vrc2_latch_board_with_chr_ram_round_trips() {
        let mut rom = vrc2_image(22, 0, None, false);
        rom[5] = 0; // CHR-RAM
        rom.truncate(16 + 32 * 1024);
        let (_c, mut m) = crate::parse(&rom).unwrap();
        m.cpu_write(0x6000, 0x01);
        m.ppu_write(0x0123, 0xA7);
        let blob = m.save_state();
        assert_eq!(blob[0], 3);
        let (_c, mut m2) = crate::parse(&rom).unwrap();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0x6000) & 0x01, 1, "latch restored");
        assert_eq!(m2.ppu_read(0x0123), 0xA7, "CHR-RAM restored");
    }

    #[test]
    fn vrc2_save_state_carries_prg_ram_and_chr_ram() {
        let mut m = Vrc2::new(synth(8), Box::new([]), 22, 0, Mirroring::Vertical).unwrap();
        m.cpu_write(0x6000, 0x5A);
        m.cpu_write(0x7FFF, 0xA5);
        m.ppu_write(0x0000, 0x11);
        // Inside 1 KiB slot 0, which selects bank 0 at power-on.
        m.ppu_write(0x03FF, 0x22);
        let blob = m.save_state();
        let mut m2 = Vrc2::new(synth(8), Box::new([]), 22, 0, Mirroring::Vertical).unwrap();
        m2.load_state(&blob).expect("round-trip");
        assert_eq!(m2.cpu_read(0x6000), 0x5A);
        assert_eq!(m2.cpu_read(0x7FFF), 0xA5);
        assert_eq!(m2.ppu_read(0x0000), 0x11);
        assert_eq!(m2.ppu_read(0x03FF), 0x22);
    }

    /// v2.9.8 (ADR 0042): a v1 blob (no RAM tail, written through v2.9.1)
    /// is refused. Until then it loaded and left the RAM as it was.
    #[test]
    fn vrc2_v1_blob_is_refused() {
        let mut m = Vrc2::new(synth(8), synth_chr(8), 22, 0, Mirroring::Vertical).unwrap();
        m.cpu_write(0x8000, 3);
        let core_len = 12 + m.vram.len();
        let mut v1 = m.save_state()[..core_len].to_vec();
        v1[0] = 1;
        let mut m2 = Vrc2::new(synth(8), synth_chr(8), 22, 0, Mirroring::Vertical).unwrap();
        assert!(matches!(
            m2.load_state(&v1),
            Err(MapperError::UnsupportedVersion(1))
        ));
    }

    /// A v2 blob one byte short (inside the RAM tail) is rejected.
    #[test]
    fn vrc2_truncated_ram_tail_is_rejected() {
        let m = Vrc2::new(synth(8), synth_chr(8), 22, 0, Mirroring::Vertical).unwrap();
        let blob = m.save_state();
        let mut m2 = Vrc2::new(synth(8), synth_chr(8), 22, 0, Mirroring::Vertical).unwrap();
        let err = m2
            .load_state(&blob[..blob.len() - 1])
            .expect_err("a truncated v2 blob must be rejected");
        assert!(matches!(err, MapperError::WrongLength { .. }), "{err:?}");
    }
}
