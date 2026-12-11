// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 59: the BMC-T3H53 / BMC-D1038 multicart.
//!
//! Written from the NESdev page
//! [iNES Mapper 059](https://www.nesdev.org/wiki/INES_Mapper_059) (fetched
//! 2026-12-08). The page names the UNIF boards **BMC-T3H53** and **BMC-D1038**
//! and gives them one shared register table; it documents no difference between
//! the two, so one implementation serves both. No IRQ and no on-cart audio.
//!
//! # The latch latches the address, not the data
//!
//! A single **address latch** responds to any write in $8000-$FFFF
//! (mask $8000). The page's write table is headed A~FEDC BA98 7654 3210, so its
//! fields are the **address bus** lines, not the write data -- the data byte is
//! ignored. That is the only reading under which bits 8 and 9 (the jumper
//! control and the lock, which have no data-bus equivalent in a byte-wide
//! register) can exist at all.
//!
//! For a write in $8000-$FFFF (mask $8000):
//!
//! * A15 = 1 (the mask); A14-A12 and A11-A10 are don't care.
//! * A9 = the lock bit: 1 ignores further latch writes until reset.
//! * A8 = jumper-read control: 0 returns PRG-ROM, 1 returns the jumper/DIP
//!   value.
//! * A7 = PRG A14 behavior: 0 replaces p with CPU A14 (NROM-256, 32 KiB);
//!   1 leaves p unchanged (NROM-128, 16 KiB).
//! * A6-A4 = the 16 KiB PRG bank (A4 is the p the mode bit replaces).
//! * A3 = mirroring: 0 vertical, 1 horizontal.
//! * A2-A0 = the 8 KiB CHR bank (three bits: up to eight 8 KiB banks).
//!
//! The NROM mode is the page's "Select PRG A14 behavior". In NROM-256 the bank
//! field's low bit p (A4) is replaced by CPU A14, so A6:A5 select a 32 KiB
//! region and $8000/$C000 show its two 16 KiB halves. In NROM-128 p is kept, so
//! the same 16 KiB bank is mirrored into both windows.
//!
//! # Jumper read
//!
//! With A8 set, a read in $8000-$FFFF returns OOOO OOJJ: D1-D0 are the board's
//! jumper/DIP value and D7-D2 are open bus. The page does not state the jumper
//! value (it selects menu variants on the physical cartridge), so this model
//! defaults it to 0 and exposes [T3h53::with_jumper] for a host or a test that
//! knows the populated value.
//!
//! The board drives only D1-D0 of such a read. It returns just the jumper bits
//! and reports [Mapper::cpu_read_driven_mask] $03 for the window, and declares
//! [Mapper::may_drive_partial_prg] so the CPU bus composes D7-D2 from its own
//! latch -- exactly as it already does for $4020-$5FFF. The latch is whatever
//! the last CPU bus cycle drove, so a read executed from console RAM (whose
//! address-high fetch put `$80` on the bus) composes correctly; a mapper-local
//! shadow that only moved on $8000-$FFFF reads would be one cycle stale there.
//!
//! # Power-on, reset and the lock
//!
//! The page is silent on power-on. This model clears the latch (register 0):
//! CHR bank 0, vertical mirroring, NROM-256 with the $8000/$C000 windows on PRG
//! banks 0 and 1, jumper read off, unlocked.
//!
//! **RESET is an assumption, stated with its consequence.** The page's only
//! word on reset is the lock bit's "Ignore further writes to the latch until
//! reset". It does not say what RESET does to the rest of the latch (the PRG
//! bank, mode, mirroring, CHR bank or jumper-read bit), and no other NESdev
//! page describes BMC-T3H53 or BMC-D1038. So this model's console RESET
//! (Mapper::reset) clears **only** the lock -- the one effect the page
//! states -- and leaves the latch as it was. Consequence: a menu that locks
//! the latch on a sub-game keeps that sub-game mapped across RESET, so the
//! game restarts from its own reset vector instead of returning to the menu,
//! until the next latch write. A board whose RESET also clears the latch
//! would return to the menu; the page gives no basis for choosing that, so it
//! is not invented. Pinned by `lock_freezes_writes_until_reset`.
//!
//! # Mapper 60 is a different board
//!
//! The page's Errata records that some emulators, starting with FCEUX, put T3H53
//! at iNES mapper **60**, displacing that number's reset-based NROM-128 4-in-1
//! board. In this crate mapper 60 is that reset-based board (Multicart60,
//! multicart_discrete.rs); this module neither reuses nor extends it. A
//! mapper-59 image is T3H53/D1038, and a non-reset-based image headed mapper 60
//! is an image of this board whose header was written under the old convention.
//!
//! # Not modelled
//!
//! * Bus conflicts. The page does not mention them, so none are added.
//! * PRG-RAM / battery saves. The page describes PRG-ROM and CHR-ROM only;
//!   $4020-$7FFF is open bus.
//! * A D1038-specific difference. The page gives none; if one is documented
//!   later it gets its own board implementation.
//! * The exact jumper population. A board input, not board logic; see above.
//!
//! See docs/mappers.md section "Mapper coverage matrix".

// The module docs quote the page's register fields and address ranges
// ($8000-$FFFF, A9-A0, D1-D0, OOOO OOJJ) and the UNIF board names as prose,
// as the page writes them; backticking each would bury the text. This is the
// one lint the module needs: `cast_possible_truncation` never fired outside
// the test module (which keeps its own allow), and the helpers
// `missing_const_for_fn` flagged are now `const fn`.
#![allow(clippy::doc_markdown)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError, mirroring_name};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_16K: usize = 0x4000;
const CHR_BANK_8K: usize = 0x2000;
const NAMETABLE_SIZE: usize = 0x0400;
const NAMETABLE_SIZE_U16: u16 = 0x0400;

const SAVE_STATE_VERSION: u8 = 1;

/// The latch keeps address bits A9-A0. A15 is always 1 on a write; A14-A10
/// (and A15's fixed value) do not reach the fields.
const REG_MASK: u16 = 0x03FF;

/// BMC-T3H53 / BMC-D1038 multicart (iNES mapper 59). See the module docs.
pub struct T3h53 {
    prg_rom: Box<[u8]>,
    chr_rom: Box<[u8]>,
    vram: Box<[u8]>,
    /// Latched address bits A9-A0 (addr & REG_MASK).
    reg: u16,
    /// The A9 lock flip-flop. Set by a write whose A9 is 1, cleared by RESET.
    locked: bool,
    /// The board's jumper/DIP input on D1-D0. A hardware constant, not state.
    jumper: u8,
}

impl T3h53 {
    /// Construct a mapper 59 board.
    ///
    /// The latch powers up cleared and the jumper input reads 0; see the module
    /// docs. Use [Self::with_jumper] to supply the populated board value.
    ///
    /// # Errors
    ///
    /// [MapperError::Invalid] when PRG-ROM is empty or not a multiple of 16 KiB,
    /// or CHR-ROM is empty or not a multiple of 8 KiB. The board has CHR-ROM
    /// only.
    pub fn new(prg_rom: Box<[u8]>, chr_rom: Box<[u8]>) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_16K) {
            return Err(MapperError::Invalid(format!(
                "mapper 59 PRG-ROM size {} is not a non-zero multiple of 16 KiB",
                prg_rom.len()
            )));
        }
        if chr_rom.is_empty() || !chr_rom.len().is_multiple_of(CHR_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 59 CHR-ROM size {} is not a non-zero multiple of 8 KiB",
                chr_rom.len()
            )));
        }
        Ok(Self {
            prg_rom,
            chr_rom,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            reg: 0,
            locked: false,
            jumper: 0,
        })
    }

    /// Set the board's jumper/DIP input (only D1-D0 are read).
    ///
    /// The page does not state the factory value, so the constructor uses 0;
    /// this lets a test or a host model the populated cartridge.
    #[must_use]
    pub const fn with_jumper(mut self, jumper: u8) -> Self {
        self.jumper = jumper & 0x03;
        self
    }

    /// Whether A8 asks reads in $8000-$FFFF for the jumper value.
    const fn jumper_read_enabled(&self) -> bool {
        self.reg & 0x0100 != 0
    }

    /// The 16 KiB PRG bank selected for addr (before wrapping).
    ///
    /// Bank = A6 A5 (CPU A14 in NROM-256, else A4). A4 is the page's p.
    fn prg_bank(&self, addr: u16) -> usize {
        let high = usize::from((self.reg >> 5) & 0x03);
        let low = if self.reg & 0x0080 != 0 {
            usize::from((self.reg >> 4) & 0x01)
        } else {
            usize::from((addr >> 14) & 0x01)
        };
        (high << 1) | low
    }

    /// The 8 KiB CHR bank from A2-A0.
    fn chr_bank(&self) -> usize {
        usize::from(self.reg & 0x0007)
    }

    /// The absolute CHR-ROM offset a pattern-table address resolves to: the
    /// A2-A0 bank, wrapped onto the installed image (a smaller CHR-ROM is
    /// mirrored the way its missing address lines leave it), plus PPU A12-A0.
    /// Shared by the PPU read path and [`Mapper::chr_phys`], so the HD-pack
    /// tile key is by construction the byte the PPU fetched.
    fn chr_offset(&self, addr: u16) -> usize {
        let count = (self.chr_rom.len() / CHR_BANK_8K).max(1);
        let bank = self.chr_bank() % count;
        bank * CHR_BANK_8K + usize::from(addr & 0x1FFF)
    }

    /// Live mirroring from A3 (0 = vertical, 1 = horizontal).
    const fn mirroring(&self) -> Mirroring {
        if self.reg & 0x0008 != 0 {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        }
    }

    /// The PRG-ROM byte for addr.
    fn prg_byte(&self, addr: u16) -> u8 {
        let count = (self.prg_rom.len() / PRG_BANK_16K).max(1);
        let bank = self.prg_bank(addr) % count;
        self.prg_rom[bank * PRG_BANK_16K + usize::from(addr & 0x3FFF)]
    }

    /// The byte a read of addr returns, without side effects.
    ///
    /// A jumper read returns only the two bits the board drives; the bus keeps
    /// D7-D2 from its own latch (see [Mapper::cpu_read_driven_mask]).
    fn read_byte(&self, addr: u16) -> u8 {
        if (0x8000..=0xFFFF).contains(&addr) {
            if self.jumper_read_enabled() {
                self.jumper
            } else {
                self.prg_byte(addr)
            }
        } else {
            0
        }
    }

    fn nametable_offset(&self, addr: u16) -> usize {
        let table = ((addr - 0x2000) / NAMETABLE_SIZE_U16) & 0x03;
        let local = usize::from(addr) & (NAMETABLE_SIZE - 1);
        let physical = self.mirroring().physical_bank(table as u8);
        physical * NAMETABLE_SIZE + local
    }
}

impl Mapper for T3h53 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr_rom, true)
    }

    // No IRQ, no audio, no per-CPU-cycle state.
    fn caps(&self) -> MapperCaps {
        MapperCaps::NONE
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        self.read_byte(addr)
    }

    fn cpu_peek(&mut self, addr: u16) -> u8 {
        self.read_byte(addr)
    }

    fn cpu_write(&mut self, addr: u16, _value: u8) {
        // Mask: $8000; the written DATA is ignored (the fields are address
        // lines). A locked latch ignores every further write until RESET.
        if !(0x8000..=0xFFFF).contains(&addr) || self.locked {
            return;
        }
        self.reg = addr & REG_MASK;
        if addr & 0x0200 != 0 {
            self.locked = true;
        }
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        // No PRG-RAM and no readable register; the latch is write-only. The PRG
        // window always drives the bus (ROM or the jumper bits).
        matches!(addr, 0x4020..=0x7FFF)
    }

    /// A jumper read drives D1-D0 and leaves D7-D2 open bus.
    ///
    /// The bus merges this mask for `$6000-$FFFF` only because the board
    /// declares [Mapper::may_drive_partial_prg] (it merges `$4020-$5FFF`
    /// always); `$6000-$7FFF` reads here keep all 8 bits. It composes D7-D2
    /// from the CPU bus latch, which is what a RAM-executed read of the
    /// window needs.
    fn cpu_read_driven_mask(&self, addr: u16) -> u8 {
        if (0x8000..=0xFFFF).contains(&addr) && self.jumper_read_enabled() {
            0x03
        } else {
            0xFF
        }
    }

    fn may_drive_partial_prg(&self) -> bool {
        true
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

    /// HD-pack tile identity: the CHR-ROM offset the pattern fetch at `addr`
    /// reads. The board is CHR-ROM only, so every pattern address has one,
    /// and it is computed by `Self::chr_offset`, the same function
    /// [`Mapper::ppu_peek`] indexes with, so the two cannot disagree.
    fn chr_phys(&self, addr: u16) -> Option<u32> {
        u32::try_from(self.chr_offset(addr)).ok()
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        if let 0x2000..=0x3EFF = addr {
            let off = self.nametable_offset(addr);
            self.vram[off] = value;
        }
        // CHR is ROM: pattern writes have no effect.
    }

    fn reset(&mut self) {
        // "Ignore further writes to the latch until reset": RESET clears the
        // lock. The page says nothing about the rest of the latch, so it is
        // kept (an assumption; module docs, "Power-on, reset and the lock").
        self.locked = false;
    }

    fn current_mirroring(&self) -> Mirroring {
        self.mirroring()
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 59,
            name: "BMC-T3H53 / BMC-D1038 (59)".into(),
            mirroring: mirroring_name(self.mirroring()),
            ..Default::default()
        };
        info.prg_banks
            .push(("$8000".into(), format!("{:#04x}", self.prg_bank(0x8000))));
        info.prg_banks
            .push(("$C000".into(), format!("{:#04x}", self.prg_bank(0xC000))));
        info.chr_banks
            .push(("CHR".into(), format!("{:#04x}", self.chr_bank())));
        info.extra.push((
            "mode".into(),
            if self.reg & 0x0080 != 0 {
                "NROM-128"
            } else {
                "NROM-256"
            }
            .into(),
        ));
        info.extra
            .push(("locked".into(), format!("{}", u8::from(self.locked))));
        info.extra.push((
            "jumper_read".into(),
            format!("{}", u8::from(self.jumper_read_enabled())),
        ));
        info.extra
            .push(("jumper".into(), format!("{:#04x}", self.jumper)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        // Version 1, the only layout this board has shipped with (it is new
        // in v3.7.2): the latch, the lock and the nametable VRAM. There is no
        // open-bus shadow -- the CPU bus supplies the undriven bits of a
        // jumper read.
        let mut out = Vec::with_capacity(4 + self.vram.len());
        out.push(SAVE_STATE_VERSION);
        out.extend_from_slice(&self.reg.to_le_bytes());
        out.push(u8::from(self.locked));
        out.extend_from_slice(&self.vram);
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let expected = 4 + self.vram.len();
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        let reg = u16::from_le_bytes([data[1], data[2]]);
        // The lock is a flip-flop saved as one boolean byte; any other value
        // is a corrupt blob, refused like the latch's out-of-mask bits below
        // rather than read as "locked".
        let locked = match data[3] {
            0 => false,
            1 => true,
            other => {
                return Err(MapperError::Invalid(format!(
                    "mapper 59 lock byte {other} is not 0 or 1"
                )));
            }
        };
        // The latch only ever holds A9-A0 (`addr & REG_MASK`): every write in
        // $8000-$FFFF masks the address with it.
        if reg & !REG_MASK != 0 {
            return Err(MapperError::Invalid(format!(
                "mapper 59 latch {reg:#06x} has bits outside REG_MASK {REG_MASK:#06x}"
            )));
        }
        // A locked latch is only reachable from a write whose A9 is set; the
        // lock and the latch are loaded by the same address. (The opposite
        // pair, *unlocked* with A9 set, is reachable and accepted: a RESET
        // clears only the lock and leaves the latched A9 in place.)
        if locked && reg & 0x0200 == 0 {
            return Err(MapperError::Invalid(format!(
                "mapper 59 latch {reg:#06x} is locked but A9 is clear: no write sets the lock without it"
            )));
        }
        self.reg = reg;
        self.locked = locked;
        self.vram.copy_from_slice(&data[4..]);
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation)]
mod tests {
    use super::*;

    /// Every 16 KiB bank opens and closes with its index, so a wrong bank shows
    /// at either end of the window.
    fn synth_prg(banks: usize) -> Box<[u8]> {
        let mut v = vec![0u8; banks * PRG_BANK_16K];
        for b in 0..banks {
            v[b * PRG_BANK_16K] = b as u8;
            v[b * PRG_BANK_16K + PRG_BANK_16K - 1] = b as u8;
        }
        v.into_boxed_slice()
    }

    /// Every 8 KiB CHR bank opens and closes with its index.
    fn synth_chr(banks: usize) -> Box<[u8]> {
        let mut v = vec![0u8; banks * CHR_BANK_8K];
        for b in 0..banks {
            v[b * CHR_BANK_8K] = b as u8;
            v[b * CHR_BANK_8K + CHR_BANK_8K - 1] = b as u8;
        }
        v.into_boxed_slice()
    }

    fn board() -> T3h53 {
        T3h53::new(synth_prg(8), synth_chr(4)).unwrap()
    }

    /// A plain iNES 1.0 image declaring mapper 59, 16 x 16 KiB PRG and 4 x 8 KiB
    /// CHR.
    fn synth_rom_59() -> Vec<u8> {
        let mut v = vec![0u8; 16];
        v[0..4].copy_from_slice(b"NES\x1A");
        v[4] = 16; // 16 x 16 KiB PRG
        v[5] = 4; // 4 x 8 KiB CHR
        v[6] = 0xB1; // mapper low nibble 11 (0xB), vertical mirroring
        v[7] = 0x30; // mapper mid nibble 3 -> 59
        for b in 0..16u8 {
            let mut page = vec![0u8; PRG_BANK_16K];
            page[0] = b;
            page[PRG_BANK_16K - 1] = b;
            v.extend_from_slice(&page);
        }
        for b in 0..4u8 {
            let mut bank = vec![0u8; CHR_BANK_8K];
            bank[0] = b;
            bank[CHR_BANK_8K - 1] = b;
            v.extend_from_slice(&bank);
        }
        v
    }

    #[test]
    fn power_on_is_register_zero() {
        let mut m = board();
        // Latch 0: CHR bank 0, vertical, NROM-256, PRG banks 0/1, ROM reads.
        assert_eq!(m.ppu_read(0x0000), 0);
        assert_eq!(m.ppu_read(0x1FFF), 0);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        assert_eq!(m.cpu_read(0x8000), 0);
        assert_eq!(m.cpu_read(0xC000), 1, "NROM-256: high half is bank 1");
        assert_eq!(m.cpu_read(0xBFFF), 0);
        assert_eq!(m.cpu_read(0xFFFF), 1);
        // A8 clear: the window is ROM, not the jumper.
        assert_eq!(m.cpu_read_driven_mask(0x8000), 0xFF);
        assert!(!m.cpu_read_unmapped(0x8000));
    }

    #[test]
    fn latch_decodes_prg_bank_and_nrom_modes_from_the_address() {
        let mut m = board();

        // NROM-128 (A7 = 1), PRG field A6:A4 = 101 -> bank 5 in both windows.
        m.cpu_write(0x8000 | 0x0080 | 0x0050, 0x00);
        assert_eq!(m.cpu_read(0x8000), 5);
        assert_eq!(m.cpu_read(0xC000), 5);
        assert_eq!(m.cpu_read(0xBFFF), 5);
        assert_eq!(m.cpu_read(0xFFFF), 5);

        // NROM-256 (A7 = 0), A6:A5 = 10 -> 32 KiB region 2, halves 4 / 5.
        m.cpu_write(0x8000 | 0x0040, 0xFF);
        assert_eq!(m.cpu_read(0x8000), 4);
        assert_eq!(m.cpu_read(0xC000), 5);

        // A4 is replaced by CPU A14, so changing it must not move the pair.
        m.cpu_write(0x8000 | 0x0040 | 0x0010, 0x00);
        assert_eq!(m.cpu_read(0x8000), 4);
        assert_eq!(m.cpu_read(0xC000), 5);
    }

    #[test]
    fn nrom_128_mirrors_one_bank_and_nrom_256_splits_a_pair() {
        let mut m = board();
        // A7 = 1, PRG field 010 -> bank 2 everywhere.
        m.cpu_write(0x8000 | 0x0080 | 0x0020, 0x00);
        assert_eq!(m.cpu_read(0x8000), 2);
        assert_eq!(m.cpu_read(0xC000), 2);

        // A7 = 0, the same low bits -> NROM-256 halves 4 / 5.
        m.cpu_write(0x8000 | 0x0040, 0x00);
        assert_eq!(m.cpu_read(0x8000), 4);
        assert_eq!(m.cpu_read(0xC000), 5);
    }

    #[test]
    fn chr_bank_is_three_bits_and_wraps() {
        let mut m = board();
        m.cpu_write(0x8000 | 0x0003, 0x00);
        assert_eq!(m.ppu_read(0x0000), 3);
        assert_eq!(m.ppu_read(0x1FFF), 3);

        // Bits above A2 are not part of the CHR bank: A6 is PRG, A3 mirroring.
        m.cpu_write(0x8000 | 0x0043, 0x00);
        assert_eq!(m.ppu_read(0x0000), 3);

        // Out-of-range values wrap modulo the CHR bank count.
        m.cpu_write(0x8000 | 0x0007, 0x00); // 7 % 4 = 3
        assert_eq!(m.ppu_read(0x0000), 3);
    }

    #[test]
    fn mirroring_is_address_bit_three() {
        let mut m = board();
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        m.cpu_write(0x8000 | 0x0008, 0x00);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        m.cpu_write(0x8000, 0x00);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
    }

    #[test]
    fn the_write_data_is_ignored() {
        let mut m = board();
        // Same address, opposite data: the decode is the address either way.
        m.cpu_write(0x8000 | 0x0080 | 0x0050, 0x00);
        assert_eq!(m.cpu_read(0x8000), 5);
        m.cpu_write(0x8000 | 0x0080 | 0x0050, 0xFF);
        assert_eq!(m.cpu_read(0x8000), 5);
    }

    #[test]
    fn the_register_aliases_across_the_whole_window() {
        let mut m = board();
        // A14-A10 are don't-care: the same A9-A0 reaches the latch.
        m.cpu_write(0x804B, 0x00);
        let first = (m.cpu_read(0x8000), m.cpu_read(0xC000), m.ppu_read(0x0000));
        assert_eq!(first, (4, 5, 3));
        for addr in [0x844B, 0x904B, 0xFC4B] {
            m.cpu_write(addr, 0x00);
            assert_eq!(
                (m.cpu_read(0x8000), m.cpu_read(0xC000), m.ppu_read(0x0000)),
                first,
                "address {addr:#06x} must alias"
            );
        }
    }

    #[test]
    fn lock_freezes_writes_until_reset() {
        let mut m = board();
        // A9 = 1 locks after latching NROM-128 bank 2, horizontal, CHR 0.
        m.cpu_write(0x8200 | 0x0080 | 0x0020 | 0x0008, 0x00);
        assert_eq!(m.cpu_read(0x8000), 2);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);

        // Every later write, lock-clearing or not, is ignored.
        m.cpu_write(0x8000 | 0x0040, 0x00);
        m.cpu_write(0x8000, 0x00);
        assert_eq!(m.cpu_read(0x8000), 2);
        assert_eq!(m.cpu_read(0xC000), 2);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);

        // RESET clears the lock; the bank/mirroring latch stays (an
        // assumption, module docs): the locked sub-game stays mapped, so it
        // restarts rather than returning to the menu.
        m.reset();
        assert_eq!(m.cpu_read(0x8000), 2);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        m.cpu_write(0x8000 | 0x0040, 0x00);
        assert_eq!(m.cpu_read(0x8000), 4);
        assert_eq!(m.cpu_read(0xC000), 5);
    }

    #[test]
    fn jumper_read_drives_only_the_low_two_bits() {
        let mut m = board().with_jumper(0b10);
        // A8 = 1: the window now answers with the jumper value.
        m.cpu_write(0x8000 | 0x0100, 0x00);

        // The board drives D1-D0 and nothing else. The bus composes D7-D2 from
        // its own latch, so the mapper returns just the jumper bits -- no local
        // shadow of what it last drove (which only moved on $8000-$FFFF reads).
        let v = m.cpu_read(0x8000);
        assert_eq!(v, 0b10, "only D1-D0 are the board's to drive");
        assert_eq!(
            m.cpu_read(0xFFFF),
            0b10,
            "no shadow: the value does not drift"
        );
        assert_eq!(m.cpu_read_driven_mask(0x8000), 0x03, "D7-D2 float");
        assert_eq!(m.cpu_read_driven_mask(0xFFFF), 0x03);
        assert!(
            m.may_drive_partial_prg(),
            "the bus must merge the mask for $8000-$FFFF on this board"
        );
        assert!(!m.cpu_read_unmapped(0x8000), "the read drives D1-D0");

        // A peek agrees with the read and, like it, keeps no state.
        assert_eq!(m.cpu_peek(0x8000), 0b10);

        // Turning A8 off restores PRG-ROM and the full-byte mask.
        m.cpu_write(0x8000, 0x00);
        assert_eq!(m.cpu_read(0x8000), 0);
        assert_eq!(m.cpu_read_driven_mask(0x8000), 0xFF);
    }

    #[test]
    fn jumper_defaults_to_zero_and_is_only_two_bits() {
        let mut m = board();
        m.cpu_write(0x8000 | 0x0100, 0x00);
        assert_eq!(m.cpu_read(0x8000) & 0x03, 0);

        let mut m2 = board().with_jumper(0xFF);
        m2.cpu_write(0x8000 | 0x0100, 0x00);
        assert_eq!(m2.cpu_read(0x8000) & 0x03, 0x03);
    }

    #[test]
    fn open_bus_region_reads_float() {
        let m = board();
        assert!(m.cpu_read_unmapped(0x4020));
        assert!(m.cpu_read_unmapped(0x5FFF));
        assert!(m.cpu_read_unmapped(0x6000));
        assert!(m.cpu_read_unmapped(0x7FFF));
        assert!(!m.cpu_read_unmapped(0x8000));
        assert!(!m.cpu_read_unmapped(0xFFFF));
    }

    #[test]
    fn save_state_round_trips_and_rejects_bad_blobs() {
        let mut a = board();
        a.cpu_write(0x8000 | 0x0080 | 0x0050 | 0x0008 | 0x0002, 0x00);
        a.ppu_write(0x2400, 0x5A);
        let blob = a.save_state();
        assert_eq!(blob[0], 1, "the board ships with save-state version 1");

        let mut b = board();
        b.load_state(&blob).unwrap();
        assert_eq!(b.save_state(), blob);
        assert_eq!(b.cpu_read(0x8000), 5);
        assert_eq!(b.cpu_read(0xC000), 5);
        assert_eq!(b.ppu_read(0x0000), 2);
        assert_eq!(b.ppu_read(0x2400), 0x5A);
        assert_eq!(b.current_mirroring(), Mirroring::Horizontal);

        let mut c = board();
        assert!(matches!(
            c.load_state(&blob[..blob.len() - 1]),
            Err(MapperError::WrongLength { .. })
        ));
        let mut wrong_version = blob.clone();
        wrong_version[0] = 0xFF;
        assert!(matches!(
            c.load_state(&wrong_version),
            Err(MapperError::UnsupportedVersion(0xFF))
        ));
        // The pre-release draft's version 2 is not a shipped layout either.
        wrong_version[0] = 2;
        assert!(matches!(
            c.load_state(&wrong_version),
            Err(MapperError::UnsupportedVersion(2))
        ));
    }

    /// A save state must name a latch state some write sequence can produce.
    /// Two are unreachable: a latch with bits above A9 (every write masks with
    /// `REG_MASK`), and a locked latch with A9 clear (the lock and the latch are
    /// loaded by the same address, so the lock write always sets A9). `A9` set
    /// with the lock clear *is* reachable -- a lock write followed by RESET,
    /// which clears only the lock -- and must keep loading.
    #[test]
    fn load_state_rejects_unreachable_latch_states() {
        // A reachable state to edit: NROM-128, PRG bank 5, horizontal.
        let mut source = board();
        source.cpu_write(0x8000 | 0x0080 | 0x0050 | 0x0008, 0x00);
        source.ppu_write(0x2400, 0x5A);
        let blob = source.save_state();
        assert_eq!(source.reg, 0x00D8);

        // The same state loads into a fresh board.
        let mut target = board();
        target.load_state(&blob).unwrap();
        assert_eq!(target.reg, 0x00D8);
        assert_eq!(target.cpu_read(0x8000), 5);
        assert_eq!(target.ppu_read(0x2400), 0x5A);

        // A different live state, to prove a refused load changes nothing.
        let mut live = board();
        live.cpu_write(0x8000 | 0x0020, 0x00); // NROM-256, banks 2/3
        live.ppu_write(0x2400, 0x11);
        let before = (live.cpu_read(0x8000), live.ppu_read(0x2400), live.reg);

        // Locked with A9 clear: no write produces it.
        let mut locked_without_a9 = blob.clone();
        locked_without_a9[1] = 0x00;
        locked_without_a9[2] = 0x00;
        locked_without_a9[3] = 1;
        assert!(matches!(
            live.load_state(&locked_without_a9),
            Err(MapperError::Invalid(_))
        ));
        assert_eq!(
            (live.cpu_read(0x8000), live.ppu_read(0x2400), live.reg),
            before,
            "a refused load must leave the latch and the memories alone"
        );

        // Bits above A9 are outside REG_MASK: no write can latch them.
        let mut wide = blob.clone();
        wide[2] = 0x04; // reg = 0x0400
        assert!(matches!(
            live.load_state(&wide),
            Err(MapperError::Invalid(_))
        ));
        assert_eq!(live.reg, before.2);

        // A9 set, lock clear: the state after a lock write and a RESET. Reachable.
        let mut after_reset = blob.clone();
        after_reset[1] = 0x00;
        after_reset[2] = 0x02; // reg = 0x0200 (A9 = 1, A8 = 0)
        after_reset[3] = 0;
        live.load_state(&after_reset).unwrap();
        assert_eq!(live.reg, 0x0200);
        assert!(!live.locked, "the saved lock is what is restored");
        assert!(!live.jumper_read_enabled(), "A8 is clear in this latch");
        assert_eq!(
            live.cpu_read(0x8000),
            0,
            "NROM-256 with A6:A5 = 0 -> banks 0/1"
        );
    }

    /// The lock byte is a boolean: a blob with 2..=255 there is corrupt, not
    /// "locked", and is refused whole like the other unreachable latches.
    #[test]
    fn load_state_refuses_a_non_boolean_lock_byte() {
        // A9 set so that a lock value of 1 would be reachable and load.
        let mut source = board();
        source.cpu_write(0x8000 | 0x0200 | 0x0003, 0x00);
        assert!(source.locked);
        let blob = source.save_state();

        let mut live = board();
        live.cpu_write(0x8000 | 0x0020, 0x00);
        let before = live.save_state();
        for lock in [2u8, 0x7F, 0xFF] {
            let mut bad = blob.clone();
            bad[3] = lock;
            assert!(
                matches!(live.load_state(&bad), Err(MapperError::Invalid(_))),
                "lock byte {lock} must be refused"
            );
            assert_eq!(
                live.save_state(),
                before,
                "a refused load changed the board"
            );
        }
        live.load_state(&blob).unwrap();
        assert!(live.locked, "1 is the locked value and loads");
    }

    /// HD-pack tile identity: `chr_phys` names the CHR-ROM byte the PPU
    /// fetches, for every bank A2-A0 can select, including the wrap onto a
    /// smaller image, and is never `None` (the board has no CHR-RAM).
    #[test]
    fn chr_phys_follows_the_latched_chr_bank() {
        // Four 8 KiB banks: A2-A0 = 4..=7 wrap onto banks 0..=3.
        let mut m = board();
        for latch in 0u16..8 {
            m.cpu_write(0x8000 | latch, 0x00);
            let bank = usize::from(latch) % 4;
            for addr in [0x0000u16, 0x0010, 0x0FFF, 0x1000, 0x1FFF] {
                let want = (bank * CHR_BANK_8K + usize::from(addr)) as u32;
                assert_eq!(m.chr_phys(addr), Some(want), "latch {latch}, ${addr:04X}");
                assert_eq!(
                    m.ppu_peek(addr),
                    m.chr_rom[want as usize],
                    "chr_phys must name the byte the PPU fetched"
                );
            }
        }
    }

    #[test]
    fn rejects_invalid_geometry() {
        assert!(T3h53::new(synth_prg(0), synth_chr(1)).is_err());
        assert!(
            T3h53::new(vec![0u8; 0x2000].into_boxed_slice(), synth_chr(1)).is_err(),
            "PRG must be a multiple of 16 KiB"
        );
        assert!(
            T3h53::new(synth_prg(1), Box::new([])).is_err(),
            "the board has CHR-ROM only"
        );
        assert!(
            T3h53::new(synth_prg(1), vec![0u8; 0x1000].into_boxed_slice()).is_err(),
            "CHR must be a multiple of 8 KiB"
        );
    }

    #[test]
    fn parses_a_mapper_59_image_and_decodes_the_latch() {
        let rom = synth_rom_59();
        let (cart, mut m) = crate::parse(&rom).unwrap();
        assert_eq!(cart.mapper_id, 59);
        assert_eq!(cart.chr_rom.len(), 4 * CHR_BANK_8K);

        assert_eq!(m.cpu_read(0x8000), 0);
        assert_eq!(m.cpu_read(0xC000), 1);
        m.cpu_write(0x8000 | 0x0080 | 0x0060 | 0x0001, 0x00);
        assert_eq!(m.cpu_read(0x8000), 6);
        assert_eq!(m.cpu_read(0xC000), 6);
        assert_eq!(m.ppu_read(0x0000), 1);
    }
}
