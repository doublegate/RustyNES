// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 558: the Yànchéng **YC-03-09** and its Wàixīng-compatible board
//! (NES 2.0).
//!
//! Written from the NESdev page
//! [NES 2.0 Mapper 558](https://www.nesdev.org/wiki/NES_2.0_Mapper_558)
//! (fetched 2026-12-08). Yànchéng's YC-03-09 is used for `口袋精靈: 水晶`
//! (*Pokémon: Crystal Edition*) and `大話三國` (*Dàhuà Sānguó*); a compatible
//! board with an unknown PCB code carries the Wàixīng originals (`宠物大家族`,
//! `宠物进化史`, `口袋妖怪: 鑽石版`, `口袋精靈: 紅`, `数码暴龙 4`,
//! `盟军敢死队`). The two variants differ only in their save hardware: the
//! Yànchéng games save to a 512-byte 93C66 serial EEPROM (ORG pin grounded, so
//! 8-bit words), the Wàixīng games to 8 KiB battery-backed WRAM.
//!
//! ```text
//! CPU $6000-$7FFF  up to 8 KiB unbanked PRG-RAM, can be battery-backed
//! CPU $8000-$FFFF  32 KiB switchable PRG-ROM bank
//! PPU $0000-$1FFF   8 KiB unbanked CHR-RAM
//! Nametable mirroring: hard-wired
//! ```
//!
//! # Registers
//!
//! All registers are initialized to $00 **on reset** (the page's wording), so
//! a console RESET -- not just a power cycle -- returns the board to the
//! documented power-on bank #3 ([Yc0309::reset]). The $5000/$5100 values are
//! *latched after* the mode register's D0/D1 swap is applied, so a later change
//! of the swap bit does not alter banks already selected (the page says so
//! explicitly).
//!
//! ```text
//! $5000 (mask $FF00)  .... PPPP   PRG A18..A15
//! $5100 (mask $FB00)  .... ..PP   PRG A20..A19
//! $5200 (mask $FF00)  .... .SDC   93C66 Microwire: S = CS, D/C = DAT/CLK
//! $5300 (mask $FF00)  .... .Ab.   bit0 = D0/D1 swap, bit2 = A15/A16 force
//!                                (bit1 is documented only by the diagram)
//! $5500 (mask $FF00, read)  .... .A..   93C66 DAT input (not inverted)
//! ```
//!
//! ## The mode register ($5300)
//!
//! * **bit 0 — D0/D1 swap.** 0 swaps D0 and D1 of every value written to
//!   $5000-$5200 before it is latched; 1 leaves the value unmodified. Every
//!   prose statement on the page names bit 0 (see "The diagram conflict"
//!   below), and the mode register itself is exempt from its own swap.
//! * **bit 2 — PRG A15/A16 force.** 0 holds A15 and A16 high regardless of
//!   $5000; 1 takes them from $5000. Because it powers up at 0, the board boots
//!   in 32 KiB PRG-ROM bank **#3**.
//!
//! ## The diagram conflict, recorded
//!
//! The page disagrees with itself about which bit swaps. Its `$5300` diagram
//! is `.... .AB.` with the swap legend (`|+-  0: Swap D0,D1 ...`) under `B`,
//! which is **bit 1**, and the force legend under `A`, bit 2. Its prose names
//! **bit 0** six times, in six different places:
//!
//! 1. `$5000` note: "if $5300.0 is 0, the two lowest bits are swapped";
//! 2. `$5100` note: the same sentence;
//! 3. `$5200` diagram: "CLK ($5300.0=0)/DAT ($5300.0=1)", and the reverse
//!    for the other bit, i.e. the Microwire lines trade places with bit 0;
//! 4. `$5300` note: "the register is not affected by its own bit 0";
//! 5. `$5300` note: "Changing the value of $5300.0 without writing to
//!    $5000-$5200 afterwards does not change the latched bits";
//! 6. Notes: "setting $5300.0 to 0, not to 1, will effectively swap PRG
//!    A15/A16 and PRG A19/A20".
//!
//! The bit-2 force is not in dispute: the prose ("initialized to $00 on
//! reset, thus clearing bit 2 which causes PRG A15/A16 to be held high") and
//! the diagram's `A` agree. The vendored page has no hardware or PCB analysis
//! section that settles the swap; its "PCB images and analysis" entry is a
//! bare external link with no content in the copy. With six explicit prose
//! statements against one diagram column, the swap is implemented on **bit
//! 0**, and the conflict stays documented here and in `docs/mappers.md`
//! rather than silently resolved. The dumping recipe (`$5300=$07`, bits 0-2
//! all set) cannot tell the two readings apart. Bit 1's own function is not
//! described in the prose, so bit 1 is ignored and saved verbatim; a game
//! that depends on an effect the page does not document would not reproduce
//! here.
//!
//! The page also says nothing about CPU A10 reaching the ASIC's R/W pin or
//! about reads of `$5000-$53FF` latching: its registers are listed as
//! "(write)" at `$5000`/`$5100`/`$5200`/`$5300` and "(read)" at `$5500`, and
//! `$5100`'s "Mask: $FB00" is the only A10 statement (a write to `$5500`
//! therefore lands in `$5100`). The model follows exactly that.
//!
//! ## Bank composition
//!
//! The 32 KiB window is built from the six documented address lines,
//! A15-A20:
//!
//! ```text
//! A15/A16 = force ? 1 : $5000.bit0/.bit1   (post-swap)
//! A17     = $5000.bit2
//! A18     = $5000.bit3
//! A19     = $5100.bit0
//! A20     = $5100.bit1
//! bank    = A15 | A16<<1 | A17<<2 | A18<<3 | A19<<4 | A20<<5
//! ```
//!
//! Reset is $00 everywhere, so A15=A16=1 and the rest 0: bank #3.
//!
//! # The two save variants (v3.7.4, `T-BESTEFFORT-217-BOARDS`)
//!
//! "The NES 2.0 Header's PRG-NVRAM field distinguishes between the two board
//! variants." The page gives the two sizes and not the field values, so the
//! loader reads them the only way the sizes allow: a PRG-NVRAM field of
//! exactly **512 bytes**, the 93C66's capacity, builds the Yànchéng board
//! ([`Yc0309::new_eeprom`]); every other value, 8 KiB included, builds the
//! Wàixīng board ([`Yc0309::new`]), the behaviour every v3.7.2-v3.7.3 image
//! had, so no existing image changes.
//!
//! * **Wàixīng (WRAM).** The 8 KiB at $6000-$7FFF is the save: `sram()` and
//!   `save_data()` are that RAM. $5500 has no chip behind it and floats: the
//!   trait's default [Mapper::cpu_read_unmapped] reports the whole
//!   $4020-$5FFF window as undriven (pinned by `the_5500_read_is_open_bus`).
//! * **Yànchéng (93C66).** The save is the EEPROM's 512 bytes
//!   (`save_data()`, erased to $FF when cleared, ERASE's state); the 8 KiB at
//!   $6000 is still there as `sram()`, the page's "up to 8 KiB unbanked
//!   PRG-RAM", but is volatile. The $5200 latch, **after** the D0/D1 swap,
//!   drives the chip: bit 0 is DAT (the EEPROM's DI), bit 1 CLK, bit 2 CS.
//!   That is the page's legend read through the swap: "CLK ($5300.0=0)/DAT
//!   ($5300.0=1)" on CPU D0 means the swap moves CPU D0 to latch bit 1 when
//!   it is on, so the latch itself always holds DAT in bit 0 and CLK in bit 1.
//!   A $5500-$55FF read drives **bit 2 only** with the EEPROM's DO ("Unlike
//!   INES Mapper 164, the EEPROM input is not inverted"); the other seven
//!   bits float ([Mapper::cpu_read_driven_mask]). The chip itself, and the
//!   choices its datasheet leaves open, are in `eeprom_93c66.rs`. A console
//!   RESET clears $5200 (so CS falls and any instruction is abandoned) but
//!   not the chip: the EEPROM keeps its data and its write-enable latch, which
//!   only "VCC power ... removed" clears. The loader reports the cartridge as
//!   battery-backed whatever byte 6 says, because an EEPROM needs no battery
//!   to keep its save (the rule already applied to the self-flashing boards).
//!
//! # Not modelled
//!
//! * **93C66 word size.** The page fixes ORG to GND (8-bit words); no other
//!   width is selectable, so there is nothing to model.
//! * **The 93C66's programming time.** A write completes at once, so its
//!   Ready/Busy check always reads ready (`eeprom_93c66.rs`, choice 3).
//!
//! # Tier
//!
//! **BestEffort** (`tier.rs`): page-only evidence, a chosen power-on value (the
//! page's own statement makes bank #3 a fact, but no dump is staged), the
//! diagram conflict above, and an EEPROM written from the page plus the part's
//! datasheet with no Yànchéng dump to boot against. Unit tests and a
//! Microwire round-trip integration test (`tests/yc0309_93c66_eeprom.rs`);
//! not accuracy-gated.
//!
//! See `docs/mappers.md` §Mapper coverage matrix and
//! `docs/adr/0011-mapper-tiering.md`.

// The module docs quote the page's register names ($5000, $5300.0, ...) and
// the boards' romanised names as prose, the way the page writes them;
// backticking every one would bury the text. This is the only lint the module
// needs: the other nine the first draft allowed never fired, so they are gone.
#![allow(clippy::doc_markdown)]

use crate::cartridge::Mirroring;
use crate::eeprom_93c66::{EEPROM_93C66_LEN, Eeprom93c66, Organisation};
use crate::mapper::{Mapper, MapperCaps, MapperError};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_32K: usize = 0x8000;
const CHR_BANK_8K: usize = 0x2000;
const PRG_RAM_8K: usize = 0x2000;
const NAMETABLE_SIZE: usize = 0x0400;
const NAMETABLE_SIZE_U16: u16 = 0x0400;

const SAVE_STATE_VERSION: u8 = 1;

/// Swap CPU D0 and D1, the transformation the mode register's bit 0 enables on
/// writes to $5000-$5200.
const fn swap_d0_d1(value: u8) -> u8 {
    (value & 0xFC) | ((value & 0x01) << 1) | ((value >> 1) & 0x01)
}

const fn nametable_offset(addr: u16, mirroring: Mirroring) -> usize {
    let table = (((addr - 0x2000) / NAMETABLE_SIZE_U16) & 0x03) as u8;
    let local = (addr as usize) & (NAMETABLE_SIZE - 1);
    let physical = mirroring.physical_bank(table);
    physical * NAMETABLE_SIZE + local
}

/// Mapper 558: Yànchéng YC-03-09 / Wàixīng-compatible board.
pub struct Yc0309 {
    prg_rom: Box<[u8]>,
    /// 8 KiB unbanked CHR-RAM at PPU $0000-$1FFF.
    chr_ram: Box<[u8]>,
    /// Two physical nametables; the header's hard-wired mirroring maps them.
    vram: Box<[u8]>,
    /// 8 KiB PRG-RAM at CPU $6000-$7FFF (the Wàixīng save; volatile on the
    /// Yànchéng board, whose save is [`Self::eeprom`]).
    prg_ram: Box<[u8]>,
    /// The Yànchéng board's 93C66, `None` on the Wàixīng board. Fixed when
    /// the board is built (the header's PRG-NVRAM field picks it).
    eeprom: Option<Eeprom93c66>,
    /// $5000 latched, **post-swap**: PRG A18..A15 in bits 3..0.
    low: u8,
    /// $5100 latched, **post-swap**: PRG A20..A19 in bits 1..0.
    high: u8,
    /// $5200 latched, **post-swap**: the 93C66 Microwire lines, bit 0 DAT,
    /// bit 1 CLK, bit 2 CS. They drive [`Self::eeprom`] when one is fitted.
    microwire: u8,
    /// $5300, stored verbatim (the mode register is exempt from its own swap).
    mode: u8,
    /// Hard-wired nametable layout from the header.
    mirroring: Mirroring,
}

impl Yc0309 {
    /// Construct a new mapper 558 board.
    ///
    /// `chr_rom` is the image's CHR-ROM and must be empty: the board's
    /// pattern tables are 8 KiB of unbanked CHR-RAM, and the page mentions no
    /// dump that carries CHR-ROM, so a header that declares some describes
    /// another cartridge (the rule mapper 108 applies to its CHR-RAM PCBs).
    ///
    /// # Errors
    ///
    /// Returns [`MapperError::Invalid`] when `prg_rom` is empty or not a
    /// multiple of 32 KiB (the window is one 32 KiB bank); when `mirroring`
    /// is anything but [`Mirroring::Horizontal`] or [`Mirroring::Vertical`];
    /// or when `chr_rom` is not empty. The page says the mirroring is
    /// hard-wired and lists no nametable RAM among the board's memories, so
    /// the board has the console's two 1 KiB nametables in one of the two
    /// layouts an iNES header can name: four-screen needs RAM it lacks,
    /// `MapperControlled` is the opposite of hard-wired, and the page names
    /// no single-screen wiring (nor can a header express one). The same
    /// allowlist as mapper 108.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: &[u8],
        mirroring: Mirroring,
    ) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_32K) {
            return Err(MapperError::Invalid(format!(
                "mapper 558 PRG-ROM size {} is not a non-zero multiple of 32 KiB",
                prg_rom.len()
            )));
        }
        // An allowlist, not a FourScreen denylist: without it the board would
        // report `FourScreen` or `MapperControlled` from `current_mirroring`
        // while `Mirroring::physical_bank` silently folded the logical tables
        // onto the two 1 KiB banks as vertical (its documented fallback, so
        // never an out-of-bounds index): a layout the board claims but does
        // not produce.
        if !matches!(mirroring, Mirroring::Horizontal | Mirroring::Vertical) {
            return Err(MapperError::Invalid(format!(
                "mapper 558 hard-wires horizontal or vertical mirroring over two \
                 nametables; {mirroring:?} is not this board"
            )));
        }
        if !chr_rom.is_empty() {
            return Err(MapperError::Invalid(format!(
                "mapper 558 has 8 KiB of unbanked CHR-RAM only, but the image carries \
                 {} bytes of CHR-ROM",
                chr_rom.len()
            )));
        }
        Ok(Self {
            prg_rom,
            chr_ram: vec![0u8; CHR_BANK_8K].into_boxed_slice(),
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            prg_ram: vec![0u8; PRG_RAM_8K].into_boxed_slice(),
            eeprom: None,
            low: 0,
            high: 0,
            microwire: 0,
            mode: 0,
            mirroring,
        })
    }

    /// Construct the Yànchéng YC-03-09 board, whose save is a 93C66 serial
    /// EEPROM behind the $5200 / $5500 Microwire ports. The loader builds it
    /// for a PRG-NVRAM field of 512 bytes (module docs, "The two save
    /// variants"); the chip powers up erased and write-disabled.
    ///
    /// # Errors
    ///
    /// As [`Self::new`].
    pub fn new_eeprom(
        prg_rom: Box<[u8]>,
        chr_rom: &[u8],
        mirroring: Mirroring,
    ) -> Result<Self, MapperError> {
        let mut board = Self::new(prg_rom, chr_rom, mirroring)?;
        board.eeprom = Some(Eeprom93c66::new());
        Ok(board)
    }

    /// Whether a header's PRG-NVRAM size names the Yànchéng board: exactly
    /// the 93C66's capacity. The one predicate both the loader's constructor
    /// choice and its battery flag use, so the two cannot diverge.
    #[must_use]
    pub(crate) const fn nvram_selects_eeprom(prg_nvram_size: u32) -> bool {
        // Compared as `u32`, the header's own width, rather than casting the
        // header value to `usize`; the assertion keeps the two constants equal.
        const LEN_U32: u32 = 512;
        const _: () = assert!(LEN_U32 as usize == EEPROM_93C66_LEN);
        prg_nvram_size == LEN_U32
    }

    /// Whether this is the Yànchéng board, with the 93C66 fitted.
    #[must_use]
    pub const fn has_eeprom(&self) -> bool {
        self.eeprom.is_some()
    }

    /// Present the post-swap $5200 latch to the EEPROM, if fitted.
    fn drive_eeprom(&mut self) {
        let lines = self.microwire;
        if let Some(chip) = self.eeprom.as_mut() {
            chip.set_lines(lines & 0x04 != 0, lines & 0x02 != 0, lines & 0x01 != 0);
        }
    }

    /// The save-state length: the v1 board layout, plus the chip's state on
    /// the Yànchéng board.
    fn state_len(&self) -> usize {
        5 + self.prg_ram.len()
            + self.vram.len()
            + self.chr_ram.len()
            + self.eeprom.as_ref().map_or(0, Eeprom93c66::state_len)
    }

    /// Whether `addr` is the $5500 DAT read page (mask $FF00).
    const fn is_dat_read(addr: u16) -> bool {
        addr & 0xFF00 == 0x5500
    }

    /// Apply the mode register's D0/D1 swap to a value being latched into
    /// $5000-$5200. Bit 0 = 0 swaps, bit 0 = 1 leaves the value alone.
    const fn latch(&self, value: u8) -> u8 {
        if self.mode & 0x01 == 0 {
            swap_d0_d1(value)
        } else {
            value
        }
    }

    /// The composed 32 KiB PRG bank (A20..A15). See the module docs for the
    /// bit layout; reset composes bank #3.
    const fn prg_bank(&self) -> usize {
        // Bit 2 of the mode register forces A15/A16 high when clear.
        let forced = self.mode & 0x04 == 0;
        let a15 = if forced {
            1
        } else {
            (self.low & 0x01) as usize
        };
        let a16 = if forced {
            1
        } else {
            ((self.low >> 1) & 0x01) as usize
        };
        let a17 = ((self.low >> 2) & 0x01) as usize;
        let a18 = ((self.low >> 3) & 0x01) as usize;
        let a19 = (self.high & 0x01) as usize;
        let a20 = ((self.high >> 1) & 0x01) as usize;
        a15 | (a16 << 1) | (a17 << 2) | (a18 << 3) | (a19 << 4) | (a20 << 5)
    }
}

impl Mapper for Yc0309 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn sram(&self) -> &[u8] {
        &self.prg_ram
    }

    fn sram_mut(&mut self) -> &mut [u8] {
        &mut self.prg_ram
    }

    /// The Yànchéng board's save is the EEPROM; the Wàixīng board's is the
    /// WRAM (the trait default).
    fn save_data(&self) -> &[u8] {
        match &self.eeprom {
            Some(chip) => chip.data(),
            None => &self.prg_ram,
        }
    }

    fn save_data_mut(&mut self) -> &mut [u8] {
        match &mut self.eeprom {
            Some(chip) => chip.data_mut(),
            None => &mut self.prg_ram,
        }
    }

    /// A never-saved 93C66 is erased: every bit `1`, the state ERASE leaves.
    /// The WRAM board keeps the default, zeroed RAM.
    fn clear_save_data(&mut self) {
        match &mut self.eeprom {
            Some(chip) => chip.data_mut().fill(0xFF),
            None => self.prg_ram.fill(0),
        }
    }

    /// The default ($4020-$5FFF undriven, $6000-$7FFF driven by the WRAM),
    /// except the $5500 DAT page on the Yànchéng board, which the EEPROM's
    /// DO drives.
    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        match addr {
            _ if Self::is_dat_read(addr) => self.eeprom.is_none(),
            0x4020..=0x5FFF => true,
            _ => false,
        }
    }

    /// "$5500 ... .... .A.." -- only bit 2 is the EEPROM's; the rest float.
    fn cpu_read_driven_mask(&self, addr: u16) -> u8 {
        // Only the Yànchéng board has a DO to drive; the Wàixīng board's
        // $5500 is unmapped altogether.
        if self.eeprom.is_some() && Self::is_dat_read(addr) {
            0x04
        } else {
            0xFF
        }
    }

    fn caps(&self) -> MapperCaps {
        MapperCaps::NONE
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            _ if Self::is_dat_read(addr) => self
                .eeprom
                .as_ref()
                .map_or(0, |chip| u8::from(chip.data_out()) << 2),
            0x6000..=0x7FFF => self.prg_ram[(addr - 0x6000) as usize],
            0x8000..=0xFFFF => {
                let count = (self.prg_rom.len() / PRG_BANK_32K).max(1);
                let bank = self.prg_bank() % count;
                self.prg_rom[bank * PRG_BANK_32K + (addr as usize & 0x7FFF)]
            }
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        if (0x6000..=0x7FFF).contains(&addr) {
            self.prg_ram[(addr - 0x6000) as usize] = value;
        } else {
            // The page's masks, literally: $5000/$5200/$5300 compare
            // A15..A8 ($FF00), and $5100 clears A10 ($FB00), so its page
            // $5100-$51FF and its A10 alias $5500-$55FF both land in the
            // high-bank latch. The mode register is latched verbatim; the
            // others go through the D0/D1 swap. Every other page ($4020-$4FFF,
            // $5400-$54FF, $5600-$5FFF, $8000-$FFFF) has no register.
            match addr & 0xFF00 {
                0x5000 => self.low = self.latch(value),
                0x5100 | 0x5500 => self.high = self.latch(value),
                0x5200 => {
                    self.microwire = self.latch(value);
                    self.drive_eeprom();
                }
                // Not subject to its own bit-0 swap.
                0x5300 => self.mode = value,
                _ => {}
            }
        }
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => self.chr_ram[addr as usize],
            0x2000..=0x3EFF => self.vram[nametable_offset(addr, self.mirroring)],
            _ => 0,
        }
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => self.chr_ram[addr as usize],
            0x2000..=0x3EFF => self.vram[nametable_offset(addr, self.mirroring)],
            _ => 0,
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => self.chr_ram[addr as usize] = value,
            0x2000..=0x3EFF => {
                let off = nametable_offset(addr, self.mirroring);
                self.vram[off] = value;
            }
            _ => {}
        }
    }

    /// "All registers are initialized to $00 on reset."
    ///
    /// A console RESET therefore restores the documented power-on banking: the
    /// mode register's bit 2 returns to 0, which holds PRG A15/A16 high and
    /// selects 32 KiB PRG-ROM bank #3, the bank the board boots in. Only the
    /// registers are cleared; CHR-RAM, PRG-RAM and the nametables are memory,
    /// not registers, and survive as they do on the console. Clearing $5200
    /// drops the EEPROM's CS, which abandons any instruction under way; the
    /// chip's array and write-enable latch are not registers of the ASIC and
    /// survive too (only removing power clears the latch).
    fn reset(&mut self) {
        self.low = 0;
        self.high = 0;
        self.microwire = 0;
        self.mode = 0;
        self.drive_eeprom();
    }

    fn current_mirroring(&self) -> Mirroring {
        self.mirroring
    }

    fn has_hardwired_mirroring(&self) -> bool {
        true
    }

    fn debug_info(&self) -> crate::mapper::MapperDebugInfo {
        let mut info = crate::mapper::MapperDebugInfo {
            mapper_id: 558,
            name: "Yànchéng YC-03-09 (mapper 558)".into(),
            mirroring: crate::mapper::mirroring_name(self.mirroring),
            ..Default::default()
        };
        // Values in the crate's `{:#04x}` debug convention (as mappers 4, 59,
        // 196 and 199 print them).
        info.prg_banks.push((
            "$8000-$FFFF".into(),
            format!("32K bank {:#04x}", self.prg_bank()),
        ));
        info.prg_banks
            .push(("$5000".into(), format!("{:#04x}", self.low)));
        info.prg_banks
            .push(("$5100".into(), format!("{:#04x}", self.high)));
        info.chr_banks
            .push(("$0000-$1FFF".into(), "8K CHR-RAM, unbanked".into()));
        info.extra
            .push(("$5300 mode".into(), format!("{:#04x}", self.mode)));
        info.extra
            .push(("$5200 microwire".into(), format!("{:#04x}", self.microwire)));
        info.extra.push((
            "save".into(),
            self.eeprom.as_ref().map_or_else(
                || "8 KiB WRAM".into(),
                |chip| {
                    format!(
                        "93C66 EEPROM (512 B), {}",
                        if chip.write_enabled() {
                            "write-enabled"
                        } else {
                            "write-disabled"
                        }
                    )
                },
            ),
        ));
        info
    }

    /// Layout v1: version, `$5000`, `$5100`, `$5200`, `$5300`, PRG-RAM,
    /// nametables, CHR-RAM; the Yànchéng board appends the 93C66's state. A
    /// blob from the other variant has the other length and is refused.
    ///
    /// The version stays 1 because the WRAM board's layout is unchanged. A
    /// state that a v3.7.3 build wrote for a 512-byte PRG-NVRAM image (a WRAM
    /// board then) is refused as `WrongLength`, not `UnsupportedVersion`:
    /// the board it describes no longer exists for that header.
    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.state_len());
        out.push(SAVE_STATE_VERSION);
        out.push(self.low);
        out.push(self.high);
        out.push(self.microwire);
        out.push(self.mode);
        out.extend_from_slice(&self.prg_ram);
        out.extend_from_slice(&self.vram);
        out.extend_from_slice(&self.chr_ram);
        if let Some(chip) = &self.eeprom {
            chip.save_state(&mut out);
        }
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let expected = self.state_len();
        // The version first: a later layout is likely to be another length
        // too, and is then reported as the version it is rather than as a
        // length mismatch. An empty blob has no version byte, so it is a
        // length error.
        match data.first() {
            Some(&v) if v != SAVE_STATE_VERSION => {
                return Err(MapperError::UnsupportedVersion(v));
            }
            _ => {}
        }
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        // Validate the chip's part before assigning anything, so a refused
        // blob leaves the board untouched.
        if let Some(chip) = &self.eeprom {
            let board_len = expected - chip.state_len();
            let Some(probe) = Eeprom93c66::from_state(Organisation::X8Of93c66, &data[board_len..])
            else {
                return Err(MapperError::Invalid(
                    "mapper 558: the 93C66 state is not one the chip can reach".into(),
                ));
            };
            // The chip's CS and SK are the $5200 latch's bits 2 and 1; a
            // blob where they disagree was not written by this board.
            let latch = data[3];
            if probe.pins() != (latch & 0x04 != 0, latch & 0x02 != 0) {
                return Err(MapperError::Invalid(
                    "mapper 558: the 93C66's CS/CLK differ from the $5200 latch".into(),
                ));
            }
            self.eeprom = Some(probe);
        }
        self.low = data[1];
        self.high = data[2];
        self.microwire = data[3];
        self.mode = data[4];
        let mut cursor = 5;
        self.prg_ram
            .copy_from_slice(&data[cursor..cursor + self.prg_ram.len()]);
        cursor += self.prg_ram.len();
        self.vram
            .copy_from_slice(&data[cursor..cursor + self.vram.len()]);
        cursor += self.vram.len();
        self.chr_ram
            .copy_from_slice(&data[cursor..cursor + self.chr_ram.len()]);
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation)]
mod tests {
    use super::*;

    /// Four 32 KiB banks; byte 0 of each bank holds its index, so
    /// `cpu_read(0x8000)` names the selected bank.
    fn synth_prg_32k(banks: usize) -> Box<[u8]> {
        let mut v = vec![0xFFu8; banks * PRG_BANK_32K];
        for b in 0..banks {
            v[b * PRG_BANK_32K] = b as u8;
        }
        v.into_boxed_slice()
    }

    #[test]
    fn reset_boots_in_bank_three_and_the_vector_comes_from_it() {
        // 4 x 32 KiB: bank #3 is the last bank, so a vector written at the end
        // of the image lands in the bank reset selects. This is the boot-sweep
        // fixture's shape for mapper 558, and it pins that the power-on bank
        // is #3 (not #0, which is the usual pirate-board default).
        let mut prg = vec![0u8; 4 * PRG_BANK_32K];
        // Bank 0's reset vector differs from bank 3's, so a read of $FFFC can
        // only return bank 3's bytes if the right bank is mapped.
        prg[0x7FFC] = 0xAA;
        prg[3 * PRG_BANK_32K + 0x7FFC] = 0x12;
        prg[3 * PRG_BANK_32K + 0x7FFD] = 0x80;
        let mut m = Yc0309::new(prg.into_boxed_slice(), &[], Mirroring::Vertical).unwrap();

        assert_eq!(m.prg_bank(), 3, "reset mode must select bank #3");
        assert_eq!(m.cpu_read(0x8000), 0x00); // bank 3's base byte is 0 here
        assert_eq!(
            (m.cpu_read(0xFFFC), m.cpu_read(0xFFFD)),
            (0x12, 0x80),
            "the reset vector must be read from bank #3"
        );

        // Force A15/A16 from $5000 with no swap and select bank 0: the vector
        // read now comes from bank 0, proving the two banks are distinguishable.
        m.cpu_write(0x5300, 0x05);
        m.cpu_write(0x5000, 0x00);
        assert_eq!(m.prg_bank(), 0);
        assert_eq!(m.cpu_read(0xFFFC), 0xAA);
    }

    #[test]
    fn console_reset_restores_the_power_on_bank_three() {
        // "All registers are initialized to $00 on reset." Bank 0's reset
        // vector differs from bank 3's, so $FFFC names the bank that is mapped;
        // 128 KiB is exactly four 32 KiB banks, so the image's last bank is the
        // one a reset must select.
        let mut prg = vec![0u8; 4 * PRG_BANK_32K];
        prg[0x7FFC] = 0xAA;
        prg[0x7FFD] = 0xBB;
        prg[3 * PRG_BANK_32K + 0x7FFC] = 0x12;
        prg[3 * PRG_BANK_32K + 0x7FFD] = 0x80;
        let mut m = Yc0309::new(prg.into_boxed_slice(), &[], Mirroring::Vertical).unwrap();
        assert_eq!(m.prg_bank(), 3, "power-on state is bank #3");

        // Move the board off its power-on state: no swap, A15/A16 from $5000,
        // and both bank registers cleared so the window selects bank 0.
        m.cpu_write(0x5300, 0x05);
        m.cpu_write(0x5000, 0x00);
        m.cpu_write(0x5100, 0x00);
        m.cpu_write(0x5200, 0x6A);
        assert_eq!(m.prg_bank(), 0);
        assert_eq!(
            (m.cpu_read(0xFFFC), m.cpu_read(0xFFFD)),
            (0xAA, 0xBB),
            "bank 0 is the one mapped before the reset"
        );

        m.reset();

        assert_eq!(m.mode, 0, "RESET must clear $5300 to its reset value");
        assert_eq!(m.microwire, 0, "RESET must clear $5200 to its reset value");
        assert_eq!(
            m.prg_bank(),
            3,
            "RESET must clear bit 2, which forces A15/A16 high -> bank #3"
        );
        assert_eq!(
            (m.cpu_read(0xFFFC), m.cpu_read(0xFFFD)),
            (0x12, 0x80),
            "the reset vector must come from bank #3 after a console reset"
        );
        // The reset cleared $5300 bit 0, so the D0/D1 swap is ON again. Turn
        // it off ($5300 = $05, which also stops forcing A15/A16) and write
        // $5000 literally: the window moves to bank 0, proving the registers
        // are live after the reset rather than frozen.
        m.cpu_write(0x5300, 0x05);
        m.cpu_write(0x5000, 0x00);
        assert_eq!(m.prg_bank(), 0);
    }

    #[test]
    fn window_decode_and_register_aliases() {
        let mut m = Yc0309::new(synth_prg_32k(64), &[], Mirroring::Vertical).unwrap();
        // No swap, A15/A16 from $5000.
        m.cpu_write(0x5300, 0x05);
        m.cpu_write(0x5000, 0x00);
        assert_eq!(m.cpu_read(0x8000), 0, "low bank cleared");

        // $5500 write aliases $5100 through the $FB00 mask: A19 -> bank 16.
        m.cpu_write(0x5500, 0x01);
        assert_eq!(
            m.cpu_read(0x8000),
            16,
            "$5500 write must reach the high bank"
        );
        // $5100's own page alias ($5100-$51FF).
        m.cpu_write(0x51FF, 0x02);
        assert_eq!(m.cpu_read(0x8000), 32, "$51FF must decode as $5100");
        // $5000's page alias ($5000-$50FF): A15+A16 -> +3.
        m.cpu_write(0x50FF, 0x03);
        assert_eq!(m.cpu_read(0x8000), 3 + 32, "$50FF must decode as $5000");
        // $5200 is the Microwire latch, not a bank: writing $FF there must not
        // move the bank, and the latch is stored (post-swap).
        m.cpu_write(0x5200, 0xFF);
        assert_eq!(m.cpu_read(0x8000), 3 + 32, "$5200 must not bank PRG");
        assert_eq!(m.microwire, 0xFF, "$5200 must latch its value");
        // $5300's page alias ($5300-$53FF): force A15/A16 high -> +3 again,
        // and the mode is stored raw.
        m.cpu_write(0x53FE, 0x00);
        assert_eq!(m.mode, 0x00, "$53FE must decode as $5300");
        assert_eq!(m.cpu_read(0x8000), 3 + 32);
    }

    #[test]
    fn address_lines_a15_through_a20_compose() {
        let mut m = Yc0309::new(synth_prg_32k(64), &[], Mirroring::Vertical).unwrap();
        // No swap, A15/A16 from $5000 (mode bit 2 set, bit 0 set).
        m.cpu_write(0x5300, 0x05);
        let cases: [(u8, u8, u8); 8] = [
            (0x00, 0x00, 0),
            (0x01, 0x00, 1 << 0),
            (0x02, 0x00, 1 << 1),
            (0x04, 0x00, 1 << 2),
            (0x08, 0x00, 1 << 3),
            (0x00, 0x01, 1 << 4),
            (0x00, 0x02, 1 << 5),
            (0x0F, 0x03, 0b0011_1111),
        ];
        for (low, high, bank) in cases {
            m.cpu_write(0x5000, low);
            m.cpu_write(0x5100, high);
            assert_eq!(m.cpu_read(0x8000), bank, "low={low:#04x} high={high:#04x}");
        }
    }

    #[test]
    fn mode_bit_two_forces_a15_and_a16_high() {
        let mut m = Yc0309::new(synth_prg_32k(64), &[], Mirroring::Vertical).unwrap();
        m.cpu_write(0x5300, 0x05); // no swap, force OFF: A15/A16 from $5000
        m.cpu_write(0x5000, 0x00);
        assert_eq!(m.cpu_read(0x8000), 0);
        // Clear bit 2: A15/A16 are now forced high -> bank 3.
        m.cpu_write(0x5300, 0x01);
        assert_eq!(m.cpu_read(0x8000), 3);
    }

    #[test]
    fn mode_bit_zero_swaps_d0_d1_on_latched_writes() {
        let mut m = Yc0309::new(synth_prg_32k(64), &[], Mirroring::Vertical).unwrap();
        // Swap ON (bit 0 = 0), force OFF (bit 2 = 1): mode = 0x04.
        m.cpu_write(0x5300, 0x04);
        m.cpu_write(0x5000, 0x01); // swapped to 0x02 -> A16 = 1 -> bank 2
        assert_eq!(m.cpu_read(0x8000), 2);
        m.cpu_write(0x5000, 0x02); // swapped to 0x01 -> A15 = 1 -> bank 1
        assert_eq!(m.cpu_read(0x8000), 1);
        // Turning the swap OFF does not change already-latched bits.
        m.cpu_write(0x5300, 0x05);
        assert_eq!(
            m.cpu_read(0x8000),
            1,
            "latched bank must survive a swap change"
        );
        // A fresh write with the swap off is literal.
        m.cpu_write(0x5000, 0x02);
        assert_eq!(m.cpu_read(0x8000), 2);
    }

    #[test]
    fn chr_ram_is_unbanked_and_writable() {
        let mut m = Yc0309::new(synth_prg_32k(16), &[], Mirroring::Vertical).unwrap();
        m.ppu_write(0x0000, 0x5E);
        m.ppu_write(0x0123, 0x3C);
        m.ppu_write(0x1FFF, 0xA5);
        // Banking writes must not remap the pattern tables (they are RAM).
        m.cpu_write(0x5300, 0x05);
        m.cpu_write(0x5000, 0x0F);
        m.cpu_write(0x5100, 0x03);
        assert_eq!(m.ppu_read(0x0000), 0x5E);
        assert_eq!(m.ppu_read(0x0123), 0x3C);
        assert_eq!(m.ppu_read(0x1FFF), 0xA5);
        assert_eq!(m.ppu_peek(0x1FFF), 0xA5);
    }

    #[test]
    fn prg_ram_window_and_hardwired_mirroring() {
        let mut m = Yc0309::new(synth_prg_32k(4), &[], Mirroring::Vertical).unwrap();
        m.cpu_write(0x6000, 0x11);
        m.cpu_write(0x7FFF, 0x22);
        assert_eq!(m.cpu_read(0x6000), 0x11);
        assert_eq!(m.cpu_read(0x7FFF), 0x22);
        assert_eq!(m.sram().len(), 0x2000);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        assert!(m.has_hardwired_mirroring());

        // Nametable mirroring: vertical folds table 0 into table 2, so $2000
        // and $2800 are the same byte while $2400 is a distinct table.
        m.ppu_write(0x2000, 0x77);
        assert_eq!(m.ppu_read(0x2800), 0x77);
        assert_eq!(m.ppu_read(0x2400), 0x00);
        // Horizontal folds table 0 into table 1 instead, proving the layout is
        // the header's, not a fixed one.
        let mut h = Yc0309::new(synth_prg_32k(4), &[], Mirroring::Horizontal).unwrap();
        h.ppu_write(0x2000, 0x33);
        assert_eq!(h.ppu_read(0x2400), 0x33);
        assert_eq!(h.ppu_read(0x2800), 0x00);
        assert_eq!(h.current_mirroring(), Mirroring::Horizontal);
    }

    #[test]
    fn save_state_round_trips_the_banking_state() {
        let mut m = Yc0309::new(synth_prg_32k(64), &[], Mirroring::Vertical).unwrap();
        m.cpu_write(0x5300, 0x05);
        m.cpu_write(0x5000, 0x03);
        m.cpu_write(0x5100, 0x02);
        m.cpu_write(0x5200, 0x6A);
        m.cpu_write(0x6000, 0x99);
        m.ppu_write(0x0123, 0x44);
        let bank = m.cpu_read(0x8000);
        let blob = m.save_state();

        let mut m2 = Yc0309::new(synth_prg_32k(64), &[], Mirroring::Vertical).unwrap();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0x8000), bank);
        assert_eq!(m2.cpu_read(0x6000), 0x99);
        assert_eq!(m2.ppu_read(0x0123), 0x44);
        assert_eq!(m2.mode, 0x05);
        assert_eq!(m2.microwire, 0x6A);
        assert_eq!(m2.prg_bank(), m.prg_bank());
    }

    #[test]
    fn sweep_fixture_reset_vector_is_reachable_in_bank_three() {
        // Reproduce `v21_best_effort_sweep::synth_for(558)` (8 x 16 KiB PRG):
        // the board's own synth_rom puts `JMP $C000` at every 16 KiB bank base
        // and the tri-vector in the last six bytes of the image. Because reset
        // maps 32 KiB bank #3 and 128 KiB is exactly four 32 KiB banks, bank #3
        // is the last bank, so that vector is in the bank reset selects. If the
        // arm were left at the default 256 KiB, the vector would sit in bank #7
        // -- a bank this board never maps at power-on -- and the CPU would BRK
        // in RAM while the sweep still saw a valid framebuffer. This pins the
        // shape the sweep relies on.
        let mut prg = vec![0u8; 8 * 0x4000];
        for block in 0..prg.len() / 0x1000 {
            let base = block * 0x1000;
            prg[base] = 0x4C; // JMP abs
            prg[base + 1] = 0x00;
            prg[base + 2] = 0xC0;
        }
        let len = prg.len();
        prg[len - 6] = 0x00; // NMI
        prg[len - 5] = 0xC0;
        prg[len - 4] = 0x00; // RESET
        prg[len - 3] = 0xC0;
        prg[len - 2] = 0x00; // IRQ
        prg[len - 1] = 0xC0;
        let mut m = Yc0309::new(prg.into_boxed_slice(), &[], Mirroring::Vertical).unwrap();

        assert_eq!(m.prg_bank() % 4, 3, "reset must map 32 KiB bank #3");
        assert_eq!(
            (m.cpu_read(0xFFFC), m.cpu_read(0xFFFD)),
            (0x00, 0xC0),
            "the fixture's reset vector must be reachable through bank #3"
        );
        assert_eq!(
            m.cpu_read(0xC000),
            0x4C,
            "the fixture's JMP must be at $C000"
        );
    }

    /// The page's prose puts the swap on `$5300` bit 0 ("if $5300.0 is 0, the
    /// two lowest bits are swapped"; "0: Swap D0,D1 on all register writes to
    /// $5000-$5200") and exempts `$5300` itself ("not subject to D0/D1
    /// bit-swapping"). `$5000` is covered by
    /// `mode_bit_zero_swaps_d0_d1_on_latched_writes`; this pins the other two
    /// swapped registers and the exempt one.
    #[test]
    fn the_swap_reaches_5100_and_5200_but_not_5300() {
        let mut m = Yc0309::new(synth_prg_32k(64), &[], Mirroring::Vertical).unwrap();
        // Swap ON (bit 0 = 0), A15/A16 from $5000 (bit 2 = 1), low bank 0.
        m.cpu_write(0x5300, 0x04);
        m.cpu_write(0x5000, 0x00);

        // $5100: D0 written lands on D1 -> A20 -> bank 32, not A19 (16).
        m.cpu_write(0x5100, 0x01);
        assert_eq!(m.high, 0x02, "$5100 latches the swapped value");
        assert_eq!(m.cpu_read(0x8000), 32, "swapped $5100 D0 selects A20");
        // ...and D1 written lands on D0 -> A19 -> bank 16.
        m.cpu_write(0x5100, 0x02);
        assert_eq!(m.cpu_read(0x8000), 16, "swapped $5100 D1 selects A19");

        // $5200: the Microwire latch swaps the same way (CLK and DAT trade
        // places, the page's "CLK ($5300.0=0)/DAT ($5300.0=1)").
        m.cpu_write(0x5200, 0x05); // CS + D0
        assert_eq!(m.microwire, 0x06, "$5200 latches D0 on D1 with the swap on");
        m.cpu_write(0x5200, 0x02);
        assert_eq!(m.microwire, 0x01, "$5200 latches D1 on D0 with the swap on");

        // $5300 is exempt: writing $06 (bit 0 clear, bit 1 set) must store $06,
        // not the swapped $05 (which would turn the swap OFF).
        m.cpu_write(0x5300, 0x06);
        assert_eq!(m.mode, 0x06, "$5300 is not subject to its own swap");
        m.cpu_write(0x5000, 0x01); // still swapped: -> $02 -> A16 -> bank 2
        assert_eq!(m.low, 0x02, "the swap is still on after the $5300 write");

        // Swap OFF: the same writes are literal on all three.
        m.cpu_write(0x5300, 0x05);
        assert_eq!(m.mode, 0x05);
        m.cpu_write(0x5100, 0x01);
        assert_eq!(m.high, 0x01, "$5100 literal with the swap off");
        m.cpu_write(0x5200, 0x05);
        assert_eq!(m.microwire, 0x05, "$5200 literal with the swap off");
    }

    /// On the Wàixīng board no EEPROM is fitted, so `$5500` has nothing to
    /// drive it: the read floats to the CPU bus's open-bus latch, like the rest
    /// of the window that has no readable register. (The Yànchéng board's
    /// `$5500` is `the_yancheng_5500_read_drives_bit_2_only`.)
    #[test]
    fn the_5500_read_is_open_bus() {
        let m = Yc0309::new(synth_prg_32k(4), &[], Mirroring::Vertical).unwrap();
        assert!(m.cpu_read_unmapped(0x5500), "$5500 (93C66 DAT) floats");
        for addr in [0x4020u16, 0x5000, 0x5100, 0x5300, 0x55FF, 0x5FFF] {
            assert!(
                m.cpu_read_unmapped(addr),
                "${addr:04X} has no readable register"
            );
        }
        assert!(!m.cpu_read_unmapped(0x6000), "the WRAM drives $6000-$7FFF");
        assert!(!m.cpu_read_unmapped(0x8000), "PRG-ROM drives $8000-$FFFF");
    }

    #[test]
    fn load_state_refuses_a_wrong_length_or_version_and_changes_nothing() {
        let mut source = Yc0309::new(synth_prg_32k(64), &[], Mirroring::Vertical).unwrap();
        source.cpu_write(0x5300, 0x05);
        source.cpu_write(0x5000, 0x03);
        source.cpu_write(0x6000, 0x99);
        let blob = source.save_state();

        let mut live = Yc0309::new(synth_prg_32k(64), &[], Mirroring::Vertical).unwrap();
        live.cpu_write(0x6001, 0x42);
        let before = live.save_state();

        let mut short = blob.clone();
        short.pop();
        let mut long = blob.clone();
        long.push(0);
        for (bad, what) in [
            (&short[..], "short"),
            (&long[..], "long"),
            (&[][..], "empty"),
        ] {
            assert!(
                matches!(live.load_state(bad), Err(MapperError::WrongLength { .. })),
                "{what} blob must be WrongLength"
            );
            assert_eq!(
                live.save_state(),
                before,
                "{what}: a refused load changed the board"
            );
        }
        let mut bad_version = blob.clone();
        bad_version[0] = SAVE_STATE_VERSION.wrapping_add(1);
        assert!(matches!(
            live.load_state(&bad_version),
            Err(MapperError::UnsupportedVersion(v)) if v == SAVE_STATE_VERSION.wrapping_add(1)
        ));
        // A future layout is likely to change the length too: the version is
        // read first, so such a blob is reported as the version it is, not as
        // a length mismatch (#744's final Antigravity round,
        // `T-BESTEFFORT-217-BOARDS`).
        let mut future = blob.clone();
        future[0] = SAVE_STATE_VERSION.wrapping_add(1);
        future.extend_from_slice(&[0; 16]);
        assert!(
            matches!(
                live.load_state(&future),
                Err(MapperError::UnsupportedVersion(v)) if v == SAVE_STATE_VERSION.wrapping_add(1)
            ),
            "a longer blob of a newer version must be UnsupportedVersion, got {:?}",
            live.load_state(&future)
        );
        assert_eq!(
            live.save_state(),
            before,
            "future: a refused load changed the board"
        );
        assert_eq!(
            live.save_state(),
            before,
            "version: a refused load changed the board"
        );

        live.load_state(&blob).unwrap();
        assert_eq!(live.save_state(), blob);
    }

    #[test]
    fn mirroring_is_an_allowlist_of_horizontal_and_vertical() {
        // Everything but the two hard-wired layouts the page and an iNES
        // header can name is refused: four-screen (no nametable RAM),
        // mapper-controlled (the opposite of hard-wired) and the two
        // single-screen wirings (the page names neither).
        for mirroring in [
            Mirroring::FourScreen,
            Mirroring::MapperControlled,
            Mirroring::SingleScreenA,
            Mirroring::SingleScreenB,
        ] {
            assert!(
                matches!(
                    Yc0309::new(synth_prg_32k(4), &[], mirroring),
                    Err(MapperError::Invalid(_))
                ),
                "{mirroring:?} must be refused"
            );
        }
        // H and V are accepted, and the hard-wired one is what the board
        // reports.
        for mirroring in [Mirroring::Horizontal, Mirroring::Vertical] {
            let m = Yc0309::new(synth_prg_32k(4), &[], mirroring).unwrap();
            assert_eq!(m.current_mirroring(), mirroring);
        }
    }

    /// The page gives the board 8 KiB of CHR-RAM and mentions no dump with
    /// CHR-ROM, so an image that carries some is refused rather than having
    /// its CHR bytes silently dropped.
    #[test]
    fn rejects_an_image_that_carries_chr_rom() {
        let chr = vec![0x55u8; CHR_BANK_8K];
        assert!(matches!(
            Yc0309::new(synth_prg_32k(4), &chr, Mirroring::Vertical),
            Err(MapperError::Invalid(_))
        ));
        assert!(Yc0309::new(synth_prg_32k(4), &[], Mirroring::Vertical).is_ok());
    }

    /// The debug view follows the crate's conventions: the unbanked CHR-RAM
    /// is reported as one window (as on mapper 199), and register values are
    /// printed `{:#04x}`.
    #[test]
    fn debug_info_reports_the_unbanked_chr_window_in_hex() {
        let mut m = Yc0309::new(synth_prg_32k(64), &[], Mirroring::Vertical).unwrap();
        m.cpu_write(0x5300, 0x05);
        m.cpu_write(0x5000, 0x03);
        let info = m.debug_info();
        assert_eq!(
            info.chr_banks,
            vec![("$0000-$1FFF".into(), "8K CHR-RAM, unbanked".into())]
        );
        assert!(
            info.prg_banks
                .iter()
                .any(|(k, v)| k == "$8000-$FFFF" && v == "32K bank 0x03"),
            "{:?}",
            info.prg_banks
        );
        assert!(
            info.extra
                .iter()
                .any(|(k, v)| k == "$5300 mode" && v == "0x05"),
            "{:?}",
            info.extra
        );
    }

    #[test]
    fn rejects_a_non_multiple_of_32k_prg() {
        assert!(
            Yc0309::new(
                vec![0u8; PRG_BANK_32K - 1].into_boxed_slice(),
                &[],
                Mirroring::Vertical
            )
            .is_err()
        );
        assert!(
            Yc0309::new(
                vec![0u8; PRG_BANK_32K].into_boxed_slice(),
                &[],
                Mirroring::Vertical
            )
            .is_ok()
        );
    }

    // --- v3.7.4: the Yànchéng board's 93C66 (`T-BESTEFFORT-217-BOARDS`) ---

    /// `$5200` with the swap off (`$5300 = $07`): bit 0 DAT, bit 1 CLK,
    /// bit 2 CS.
    fn clock_in(m: &mut Yc0309, bits: &[bool]) {
        for &b in bits {
            m.cpu_write(0x5200, 0x04 | u8::from(b));
            m.cpu_write(0x5200, 0x06 | u8::from(b));
        }
    }

    /// Start bit, opcode, nine address bits.
    fn command(m: &mut Yc0309, opcode: u8, address: u16) {
        m.cpu_write(0x5200, 0x04);
        let mut bits = vec![true, opcode & 2 != 0, opcode & 1 != 0];
        bits.extend((0..9).rev().map(|i| address >> i & 1 != 0));
        clock_in(m, &bits);
    }

    fn byte_bits(value: u8) -> Vec<bool> {
        (0..8).rev().map(|i| value >> i & 1 != 0).collect()
    }

    fn eeprom_board() -> Yc0309 {
        let mut m = Yc0309::new_eeprom(synth_prg_32k(4), &[], Mirroring::Vertical).unwrap();
        m.cpu_write(0x5300, 0x07);
        m
    }

    /// "$5500 (read) `.... .A..`: 93C66 EEPROM DAT input", "not inverted":
    /// bit 2 is DO and nothing else is driven.
    #[test]
    fn the_yancheng_5500_read_drives_bit_2_only() {
        let mut m = eeprom_board();
        assert!(!m.cpu_read_unmapped(0x5500));
        assert!(!m.cpu_read_unmapped(0x55FF));
        assert!(m.cpu_read_unmapped(0x5400), "only the $55xx page is DAT");
        assert_eq!(m.cpu_read_driven_mask(0x5500), 0x04);
        m.eeprom.as_mut().unwrap().data_mut()[0x003] = 0x80;
        command(&mut m, 0b10, 0x003);
        assert_eq!(m.cpu_read(0x5500), 0x00, "READ's dummy 0 on bit 2");
        clock_in(&mut m, &[false]);
        assert_eq!(m.cpu_read(0x5520), 0x04, "D7 = 1 on bit 2, not inverted");
    }

    /// The page's "All registers are initialized to $00 on reset" clears
    /// `$5200`, so CS falls and a half-sent WRITE is abandoned; the chip's
    /// write-enable latch is not an ASIC register and survives.
    #[test]
    fn reset_drops_cs_but_keeps_the_eeprom_and_its_write_enable() {
        let mut m = eeprom_board();
        command(&mut m, 0b00, 0b11 << 7); // EWEN
        m.cpu_write(0x5200, 0x00);
        command(&mut m, 0b01, 0x010);
        clock_in(&mut m, &byte_bits(0x42)[..4]);
        m.reset();
        assert_eq!(m.save_data()[0x010], 0xFF, "the half-sent WRITE is gone");
        m.cpu_write(0x5300, 0x07);
        command(&mut m, 0b01, 0x010);
        clock_in(&mut m, &byte_bits(0x42));
        m.cpu_write(0x5200, 0x00);
        assert_eq!(m.save_data()[0x010], 0x42, "EWEN survived the reset");
    }

    /// The latch and the chip's pins must agree in a restored state, and the
    /// Wàixīng board reports no partially driven `$5500`.
    #[test]
    fn a_latch_that_disagrees_with_the_chip_pins_is_refused() {
        let mut m = eeprom_board();
        m.cpu_write(0x5200, 0x04); // CS high, CLK low
        let blob = m.save_state();
        let mut bad = blob.clone();
        bad[3] = 0x00; // the latch says CS low; the chip saw it high
        let before = m.save_state();
        assert!(matches!(m.load_state(&bad), Err(MapperError::Invalid(_))));
        assert_eq!(m.save_state(), before, "a refused load changes nothing");
        let mut bad_clk = blob.clone();
        bad_clk[3] = 0x06; // CLK high in the latch only
        assert!(matches!(
            m.load_state(&bad_clk),
            Err(MapperError::Invalid(_))
        ));
        m.load_state(&blob).unwrap();

        let w = Yc0309::new(synth_prg_32k(4), &[], Mirroring::Vertical).unwrap();
        assert_eq!(w.cpu_read_driven_mask(0x5500), 0xFF);
    }

    #[test]
    fn the_eeprom_board_saves_its_array_and_clears_to_erased() {
        let mut m = eeprom_board();
        assert!(m.has_eeprom());
        assert_eq!(m.save_data().len(), 512);
        assert_eq!(m.sram().len(), PRG_RAM_8K, "the $6000 RAM is still sram()");
        m.save_data_mut()[7] = 0x00;
        m.clear_save_data();
        assert!(m.save_data().iter().all(|&b| b == 0xFF));
        let mut w = Yc0309::new(synth_prg_32k(4), &[], Mirroring::Vertical).unwrap();
        w.cpu_write(0x6000, 0x55);
        w.clear_save_data();
        assert_eq!(w.save_data()[0], 0, "the WRAM board still clears to 0");
    }

    #[test]
    fn eeprom_state_round_trips_and_the_variants_refuse_each_other() {
        let mut m = eeprom_board();
        command(&mut m, 0b00, 0b11 << 7);
        m.cpu_write(0x5200, 0x00);
        command(&mut m, 0b01, 0x1F0);
        clock_in(&mut m, &byte_bits(0x3C));
        m.cpu_write(0x5200, 0x00);
        command(&mut m, 0b10, 0x1F0);
        clock_in(&mut m, &[false, false, false]);
        let blob = m.save_state();

        let mut n = eeprom_board();
        n.load_state(&blob).unwrap();
        assert_eq!(n.save_state(), blob);
        assert_eq!(n.save_data()[0x1F0], 0x3C);
        // Three of 0x3C's bits are out (0, 0, 1); the next is 1.
        clock_in(&mut n, &[false]);
        assert_eq!(n.cpu_read(0x5500), 0x04);

        let mut w = Yc0309::new(synth_prg_32k(4), &[], Mirroring::Vertical).unwrap();
        let w_before = w.save_state();
        assert!(matches!(
            w.load_state(&blob),
            Err(MapperError::WrongLength { .. })
        ));
        assert_eq!(w.save_state(), w_before);
        assert!(matches!(
            n.load_state(&w_before),
            Err(MapperError::WrongLength { .. })
        ));

        // A chip state no line sequence reaches is refused before anything
        // is assigned.
        let mut bad = blob.clone();
        let phase_at = blob.len() - Eeprom93c66::new().state_len() + 1;
        bad[phase_at] = 9;
        let before = n.save_state();
        assert!(matches!(n.load_state(&bad), Err(MapperError::Invalid(_))));
        assert_eq!(n.save_state(), before);
    }
}
