// SPDX-License-Identifier: GPL-3.0-or-later
//! Mapper 108 -- Famicom Disk System to cartridge conversions (DH-08, UNL-BB,
//! *Falsion*, *Meikyuu Jiin Dababa*, *Pro Wrestling*).
//!
//! Source: <https://www.nesdev.org/wiki/INES_Mapper_108> (fetched 2026-12-08).
//! The page calls mapper 108 "at least four different PCBs used for
//! FDS-to-cartridge conversions". Only that page and this crate's own code were
//! consulted: no reference emulator's source, no HDL, and no ROM.
//!
//! # The shared shape
//!
//! ```text
//! CPU $6000-$7FFF   one 8 KiB PRG-ROM bank (submapper 4: the last 8 KiB, fixed)
//! CPU $8000-$FFFF   the last 32 KiB of PRG-ROM, fixed on every PCB
//! PPU $0000-$1FFF   8 KiB CHR-RAM (submappers 1 and 3) or one 8 KiB CHR-ROM
//!                   bank (submappers 2 and 4)
//! ```
//!
//! Nametable mirroring is hard-wired by the cartridge on all four boards, so
//! the header's bit is reported unchanged and
//! [`Mapper::has_hardwired_mirroring`](crate::Mapper::has_hardwired_mirroring)
//! is `true`. There is no IRQ, no timer, no on-cart audio and no work RAM:
//! these are cartridges made to run a disk game, and the conversion patches out
//! the BIOS' timer rather than reproducing it (unlike mappers 42 and 50, which
//! carry a stand-in CPU-cycle counter).
//!
//! # Registers (one window per PCB)
//!
//! | Submapper | PCB | Write window | What a write changes |
//! |---|---|---|---|
//! | 1 | DH-08 (Whirlwind Manu's first *Bubble Bobble* LH31) | `$F000-$FFFF` | the `$6000` PRG bank |
//! | 2 | UNL-BB (the later *Bubble Bobble* LH31, CHR-ROM) | `$E000-$FFFF` | the `$6000` PRG bank **and** the 8 KiB CHR bank |
//! | 3 | PCB 1, register across the full PRG window (*Falsion* LH54, *Meikyuu Jiin Dababa* LH28) | `$8000-$FFFF` | the `$6000` PRG bank |
//! | 4 | PCB 2, CHR only at `$8000-$FFFF` and PRG fixed (*Pro Wrestling* LE05) | `$8000-$FFFF` | the 8 KiB CHR bank |
//!
//! Writes outside a PCB's window must be *ignored*, not merely unused: the page
//! notes that the games "retain writes outside this address range, which must be
//! ignored for the game not to crash" (each game was written for one PCB and
//! keeps poking the other PCBs' addresses). Every address inside a window
//! aliases -- the decode is a plain range compare, and the page names no
//! further address lines.
//!
//! # Which PCB an image gets
//!
//! An NES 2.0 header names the PCB in the submapper (1-4). **iNES 1.0 has no
//! submapper field**, and neither does NES 2.0 submapper 0 ("actual variant
//! unknown"), so those images take the page's own disambiguation rule, which
//! needs only the header's CHR size and mirroring bit:
//!
//! * CHR-RAM (the image carries no CHR-ROM) -> **submapper 1** when the header
//!   says horizontal, **submapper 3** otherwise;
//! * CHR-ROM -> **submapper 2** when the image has more than 16 KiB of it,
//!   **submapper 4** otherwise (so exactly 16 KiB is PCB 4, as the page's
//!   "otherwise" says).
//!
//! That is "To disambiguate the four different PCBs in advance" implemented as
//! written, and it is a *header* heuristic: a dump whose header misdescribes
//! its CHR size or mirroring gets the wrong window, which no iNES 1.0 header
//! can rule out. An NES 2.0 submapper above 4 is not defined by the page; it
//! takes the same heuristic, because inventing a fifth PCB would be a guess.
//! That is also the crate's convention for an undefined NES 2.0 submapper:
//! the dispatch falls back to the board's default reading instead of refusing
//! the image (mapper 4 runs an unknown submapper as the standard MMC3, mapper
//! 16 as the combined FCG/LZ93D50 board, mapper 196 as its submapper 0).
//!
//! The page also prints FCEUX's and Mesen's write-address snippet, which runs
//! all four PCBs without disambiguating:
//!
//! ```text
//! if ((addr & 0x9000) == 0x8000 || addr >= 0xF000) {
//!     PRG = CHR = value;      // shared PRG/CHR latch
//! } else {
//!     CHR = value & 0x01;     // CHR latch only
//! }
//! ```
//!
//! `(addr & $9000) == $8000` holds at `$8000-$8FFF`, `$A000-$AFFF`,
//! `$C000-$CFFF` **and `$E000-$EFFF`**, and `addr >= $F000` adds
//! `$F000-$FFFF`, so the shared branch covers every address in `$8000-$FFFF`
//! except `$9000-$9FFF`, `$B000-$BFFF` and `$D000-$DFFF`; those three, and only
//! those, take the CHR-only branch. That snippet is deliberately **not** the
//! register decode here. It does not say what the fixed-PRG Pro Wrestling board
//! does with the `$6000` window its shared branch still loads, and it disagrees
//! with the PCB descriptions: a submapper-1 write at `$8000-$8FFF`,
//! `$A000-$AFFF`, `$C000-$CFFF` or `$E000-$EFFF` loads a PRG bank under the
//! snippet, but PCB 1 has no register below `$F000` and the page says those
//! writes "must be ignored"; a submapper-3 write at `$9000-$9FFF`,
//! `$B000-$BFFF` or `$D000-$DFFF` loads no PRG bank under the snippet, but PCB 3
//! answers the whole `$8000-$FFFF` range; and a submapper-4 write at a
//! shared-branch address also loads a PRG latch that PCB does not have.
//! Submapper 2's own `$E000-$FFFF` window is the one the snippet reproduces
//! exactly. The page's next section gives a complete disambiguation, after which
//! every image can use its PCB's exact window, so that is what this model does;
//! the snippet remains the compatibility fallback for emulators that cannot
//! disambiguate.
//!
//! # Assumptions (the page does not state these; each is pinned by a test)
//!
//! 1. **Power-on registers are 0**, so submappers 1-3 show PRG bank 0 in
//!    `$6000-$7FFF` and CHR bank 0. Submapper 4's `$6000` window is the fixed
//!    last 8 KiB whatever its (unused) PRG register holds. Every other bank
//!    register in this crate powers on at 0 and the page names no reset value.
//! 2. **Both bank numbers wrap modulo the image's bank count.** The page does
//!    not say which address lines each register drives, so no address-line mask
//!    is invented; wrapping is the safe reading (a register write can never
//!    index out of bounds) and is the identity for the power-of-two images
//!    these boards carry. A submapper-2 write therefore selects PRG bank
//!    `value % prg_banks` and CHR bank `value % chr_banks` from the same byte.
//! 3. **Submapper 4's CHR register keeps all eight bits.** The page's heuristic
//!    loads it with `value & 1` for Pro Wrestling, a board the same page caps at
//!    16 KiB of CHR-ROM (two banks), so both readings are identical there. The
//!    exact register description prints no mask, so none is invented; the bank
//!    count does the masking.
//! 4. **A header that contradicts its submapper is refused.** Submappers 1 and 3
//!    are CHR-RAM boards and 2 and 4 are CHR-ROM boards. An image carrying
//!    CHR-ROM data for 1/3, or none for 2/4, is self-contradictory; the
//!    constructor returns `MapperError::Invalid`, which `parse` turns into
//!    `RomError::InvalidConfig`, as the CHR-ROM-only NTDEC boards 81/174 already
//!    do. The iNES 1.0 heuristic cannot produce such an image because it reads
//!    the CHR size to choose. A **four-screen** header is refused the same way:
//!    the page says all four PCBs hard-wire their mirroring, the PPU supplies
//!    two physical nametables, and no PCB description names four-screen wiring,
//!    so such a header describes a board that does not exist here.
//! 5. **PRG-ROM is at least 32 KiB.** The page fixes the last 32 KiB of PRG at
//!    `$8000-$FFFF`, so a smaller image is not this board and is refused rather
//!    than mapped as something the page does not describe.
//! 6. **Submapper 4 decodes no PRG register.** The page says PCB 4 has "PRG-ROM
//!    banks being fixed", and its register list for that PCB names only the CHR
//!    select at `$8000-$FFFF`. A write there therefore changes the CHR bank and
//!    nothing else, and `$6000-$7FFF` is the last 8 KiB from power-on. Whether
//!    the board also latches a PRG value that no chip reads is unobservable and
//!    is not modelled: `prg_bank` stays 0 and `window_bank` ignores it on this
//!    PCB.
//!
//! # Not modelled
//!
//! * **The FDS itself** (BIOS, disk, timer, audio). These are cartridges; the
//!   disk medium is `fds.rs`.
//! * **Bus conflicts.** The page mentions none, so none are added speculatively.
//! * **PRG-RAM / battery saves.** The page describes none; `$4020-$5FFF` is open
//!   bus and `$6000-$7FFF` is ROM on every PCB, including the fixed bank of
//!   PCB 4.
//! * **The write-address snippet's exact mixed behaviour** (see above); this
//!   model disambiguates instead, as the page's own next section describes.
//!
//! See `docs/mappers.md` "Mapper coverage matrix" and `tier.rs`
//! (`MapperTier::BestEffort`).

#![allow(
    clippy::cast_possible_truncation,
    clippy::doc_markdown,
    clippy::missing_const_for_fn,
    clippy::similar_names
)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError, mirroring_name};
use alloc::{boxed::Box, format, vec, vec::Vec};

/// A PRG bank: 8 KiB on this board.
const PRG_BANK_8K: usize = 0x2000;
/// A CHR bank: 8 KiB on this board.
const CHR_BANK_8K: usize = 0x2000;
const NAMETABLE_SIZE: usize = 0x0400;
const NAMETABLE_SIZE_U16: u16 = 0x0400;
/// The fixed tail covers four 8 KiB banks.
const FIXED_TAIL_BANKS: usize = 4;
/// The page's CHR-ROM cut-off for submapper 2 vs 4.
const CHR_ROM_SPLIT: usize = 16 * 1024;

const SAVE_STATE_VERSION: u8 = 1;

/// One of the four FDS-conversion PCBs that share iNES mapper 108.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FdsConvSubmapper {
    /// PCB 1, DH-08: CHR-RAM, PRG register at `$F000-$FFFF`.
    Submapper1,
    /// PCB 2 (UNL-BB): CHR-ROM, `$E000-$FFFF` selects PRG and CHR together.
    Submapper2,
    /// PCB 3: CHR-RAM, PRG register across the full `$8000-$FFFF`.
    Submapper3,
    /// PCB 4 (UNL-BB): CHR-ROM selected at `$8000-$FFFF`, PRG fixed.
    Submapper4,
}

impl FdsConvSubmapper {
    /// Map a NES 2.0 submapper id to its PCB, or `None` for any value the page
    /// does not define.
    #[must_use]
    pub const fn from_submapper(submapper: u8) -> Option<Self> {
        match submapper {
            1 => Some(Self::Submapper1),
            2 => Some(Self::Submapper2),
            3 => Some(Self::Submapper3),
            4 => Some(Self::Submapper4),
            _ => None,
        }
    }

    /// The page's disambiguation rule for an image whose header cannot name a
    /// submapper (iNES 1.0, or NES 2.0 submapper 0 / undefined).
    ///
    /// `chr_rom_len` is the image's CHR-ROM size in bytes; 0 means the board
    /// has CHR-RAM (the iNES/NES 2.0 header's CHR count of zero). See the
    /// module docs for the exact rule and its boundaries.
    #[must_use]
    pub const fn heuristic(chr_rom_len: usize, mirroring: Mirroring) -> Self {
        if chr_rom_len == 0 {
            if matches!(mirroring, Mirroring::Horizontal) {
                Self::Submapper1
            } else {
                Self::Submapper3
            }
        } else if chr_rom_len > CHR_ROM_SPLIT {
            Self::Submapper2
        } else {
            Self::Submapper4
        }
    }

    /// The NES 2.0 submapper id this PCB is.
    #[must_use]
    pub const fn id(self) -> u8 {
        match self {
            Self::Submapper1 => 1,
            Self::Submapper2 => 2,
            Self::Submapper3 => 3,
            Self::Submapper4 => 4,
        }
    }

    /// Whether PPU `$0000-$1FFF` is CHR-RAM on this PCB.
    #[must_use]
    pub const fn chr_is_ram(self) -> bool {
        matches!(self, Self::Submapper1 | Self::Submapper3)
    }

    /// The first write address (inclusive) that this PCB's PRG register
    /// answers, or `None` when the PCB has no PRG register.
    const fn prg_window_start(self) -> Option<u16> {
        match self {
            Self::Submapper1 => Some(0xF000),
            Self::Submapper2 => Some(0xE000),
            Self::Submapper3 => Some(0x8000),
            Self::Submapper4 => None,
        }
    }

    /// The first write address (inclusive) that this PCB's CHR register
    /// answers, or `None` when the PCB has no CHR register.
    const fn chr_window_start(self) -> Option<u16> {
        match self {
            Self::Submapper2 => Some(0xE000),
            Self::Submapper4 => Some(0x8000),
            Self::Submapper1 | Self::Submapper3 => None,
        }
    }

    /// The name shown in the debugger's `variant` row.
    const fn debug_name(self) -> &'static str {
        match self {
            Self::Submapper1 => "submapper 1 (DH-08, CHR-RAM, $F000-$FFFF)",
            Self::Submapper2 => "submapper 2 (CHR-ROM, $E000-$FFFF PRG+CHR)",
            Self::Submapper3 => "submapper 3 (CHR-RAM, $8000-$FFFF PRG)",
            Self::Submapper4 => "submapper 4 (CHR-ROM at $8000-$FFFF, fixed PRG)",
        }
    }

    /// The save-state tag for this PCB.
    const fn save_code(self) -> u8 {
        self.id()
    }

    /// Decode a save-state tag; `None` for an unknown one.
    const fn from_save_code(code: u8) -> Option<Self> {
        Self::from_submapper(code)
    }
}

/// A mapper-108 FDS-to-cartridge conversion board. See the module docs.
pub struct FdsConv108 {
    prg_rom: Box<[u8]>,
    /// CHR-ROM for submappers 2 and 4, an 8 KiB CHR-RAM buffer for 1 and 3.
    chr: Box<[u8]>,
    chr_is_ram: bool,
    vram: Box<[u8]>,
    variant: FdsConvSubmapper,
    /// The `$6000-$7FFF` bank register (unused on submapper 4).
    prg_bank: u8,
    /// The 8 KiB CHR bank register (unused on submappers 1 and 3).
    chr_bank: u8,
    /// Hard-wired by the cartridge; the header's bit, never written.
    mirroring: Mirroring,
}

impl FdsConv108 {
    /// Construct a mapper 108 board.
    ///
    /// `variant` is the NES 2.0 submapper, or the heuristic's choice for an
    /// image whose header cannot name one.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when PRG-ROM is empty, smaller than 32 KiB, or
    /// not a multiple of 8 KiB; when `mirroring` is anything but
    /// [`Mirroring::Horizontal`] or [`Mirroring::Vertical`] (every PCB
    /// hard-wires the console's two nametables in one of those); when a CHR-ROM
    /// PCB is given no CHR-ROM; when a CHR-RAM PCB is given CHR-ROM; or when
    /// CHR-ROM is not a multiple of 8 KiB.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mirroring: Mirroring,
        variant: FdsConvSubmapper,
    ) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 108 PRG-ROM size {} is not a non-zero multiple of 8 KiB",
                prg_rom.len()
            )));
        }
        if prg_rom.len() < FIXED_TAIL_BANKS * PRG_BANK_8K {
            return Err(MapperError::Invalid(format!(
                "mapper 108 fixes the last 32 KiB of PRG-ROM at $8000-$FFFF; \
                 a {} byte image is smaller than that",
                prg_rom.len()
            )));
        }
        // "All have nametable mirroring hard-wired." The board has the PPU's
        // two physical nametables in a layout an iNES header names: horizontal
        // or vertical (the page's own heuristic keys on exactly that bit). An
        // allowlist, not a four-screen denylist: four-screen needs nametable
        // RAM no PCB has, `MapperControlled` is the opposite of hard-wired,
        // and the page names no single-screen PCB. Refuse the rest rather than
        // report a layout the board cannot produce (the same rule as a CHR
        // backing that contradicts its submapper).
        if !matches!(mirroring, Mirroring::Horizontal | Mirroring::Vertical) {
            return Err(MapperError::Invalid(format!(
                "mapper 108 hard-wires horizontal or vertical mirroring over two \
                 nametables; {mirroring:?} is not one of its PCBs"
            )));
        }
        let (chr, chr_is_ram) = if variant.chr_is_ram() {
            if !chr_rom.is_empty() {
                return Err(MapperError::Invalid(format!(
                    "mapper 108 submapper {} is a CHR-RAM board but the image \
                     carries {} bytes of CHR-ROM",
                    variant.id(),
                    chr_rom.len()
                )));
            }
            (vec![0u8; CHR_BANK_8K].into_boxed_slice(), true)
        } else {
            if chr_rom.is_empty() || !chr_rom.len().is_multiple_of(CHR_BANK_8K) {
                return Err(MapperError::Invalid(format!(
                    "mapper 108 submapper {} is a CHR-ROM board; a {} byte \
                     CHR-ROM is not a non-zero multiple of 8 KiB",
                    variant.id(),
                    chr_rom.len()
                )));
            }
            (chr_rom, false)
        };
        Ok(Self {
            prg_rom,
            chr,
            chr_is_ram,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            variant,
            prg_bank: 0,
            chr_bank: 0,
            mirroring,
        })
    }

    /// The PCB this image was built as (NES 2.0 submapper, or the heuristic's
    /// choice).
    #[must_use]
    pub const fn variant(&self) -> FdsConvSubmapper {
        self.variant
    }

    /// The value of the `$6000-$7FFF` bank register.
    #[must_use]
    pub const fn prg_bank(&self) -> u8 {
        self.prg_bank
    }

    /// The value of the 8 KiB CHR bank register.
    #[must_use]
    pub const fn chr_bank(&self) -> u8 {
        self.chr_bank
    }

    /// The number of 8 KiB PRG banks in the image.
    fn prg_banks(&self) -> usize {
        (self.prg_rom.len() / PRG_BANK_8K).max(1)
    }

    /// The number of 8 KiB CHR banks (1 for the CHR-RAM PCBs).
    fn chr_banks(&self) -> usize {
        (self.chr.len() / CHR_BANK_8K).max(1)
    }

    /// Read one byte of PRG bank `bank` at `addr`; the bank wraps.
    fn prg_8k(&self, bank: usize, addr: u16) -> u8 {
        let bank = bank % self.prg_banks();
        self.prg_rom[bank * PRG_BANK_8K + usize::from(addr & 0x1FFF)]
    }

    /// The bank shown in `$6000-$7FFF`: the register, or the fixed last 8 KiB
    /// on submapper 4 (whose register does not exist).
    fn window_bank(&self) -> usize {
        if self.variant == FdsConvSubmapper::Submapper4 {
            self.prg_banks() - 1
        } else {
            usize::from(self.prg_bank) % self.prg_banks()
        }
    }

    /// The fixed tail's bank for the CPU address: `$8000` is bank
    /// `count - 4`, `$E000` bank `count - 1`.
    fn fixed_bank(&self, addr: u16) -> usize {
        let count = self.prg_banks();
        let slot = usize::from((addr >> 13) & 0x03); // 0 = $8000 … 3 = $E000
        count.saturating_sub(FIXED_TAIL_BANKS) + slot
    }

    /// The CHR bank the pattern tables read, or `None` for CHR-RAM.
    fn chr_window_bank(&self) -> Option<usize> {
        if self.chr_is_ram {
            None
        } else {
            Some(usize::from(self.chr_bank) % self.chr_banks())
        }
    }

    const fn nametable_offset(&self, addr: u16) -> usize {
        let table = ((addr - 0x2000) / NAMETABLE_SIZE_U16) & 0x03;
        let local = (addr as usize) & (NAMETABLE_SIZE - 1);
        let physical = self.mirroring.physical_bank(table as u8);
        physical * NAMETABLE_SIZE + local
    }

    /// Whether `addr` is inside this PCB's PRG-register window.
    fn prg_register_hit(&self, addr: u16) -> bool {
        self.variant
            .prg_window_start()
            .is_some_and(|start| addr >= start)
    }

    /// Whether `addr` is inside this PCB's CHR-register window.
    fn chr_register_hit(&self, addr: u16) -> bool {
        self.variant
            .chr_window_start()
            .is_some_and(|start| addr >= start)
    }
}

impl Mapper for FdsConv108 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr, !self.chr_is_ram)
    }

    // No IRQ, no audio, no per-CPU-cycle state: the bus skips all four
    // per-cycle dispatches for this board.
    fn caps(&self) -> MapperCaps {
        MapperCaps::NONE
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x6000..=0x7FFF => self.prg_8k(self.window_bank(), addr),
            0x8000..=0xFFFF => self.prg_8k(self.fixed_bank(addr), addr),
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        // The page: writes outside the PCB's own window "must be ignored for
        // the game not to crash". Both registers are in $8000-$FFFF, so a
        // lower address cannot be a register.
        if addr < 0x8000 {
            return;
        }
        if self.prg_register_hit(addr) {
            self.prg_bank = value;
        }
        if self.chr_register_hit(addr) {
            self.chr_bank = value;
        }
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        // $6000-$7FFF is PRG-ROM on every PCB (never RAM), so it stays mapped;
        // only the expansion area is open bus.
        (0x4020..=0x5FFF).contains(&addr)
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        self.ppu_peek(addr)
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => self.chr_window_bank().map_or_else(
                || self.chr[usize::from(addr)],
                |bank| self.chr[bank * CHR_BANK_8K + usize::from(addr)],
            ),
            0x2000..=0x3EFF => self.vram[self.nametable_offset(addr)],
            _ => 0,
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF if self.chr_is_ram => {
                self.chr[usize::from(addr)] = value;
            }
            0x2000..=0x3EFF => {
                let off = self.nametable_offset(addr);
                self.vram[off] = value;
            }
            // CHR-ROM: pattern writes have no effect.
            _ => {}
        }
    }

    fn chr_phys(&self, addr: u16) -> Option<u32> {
        // CHR-RAM is content-hashed by the HD-pack path; CHR-ROM has a real
        // image offset behind the bank register.
        let bank = self.chr_window_bank()?;
        Some((bank * CHR_BANK_8K + usize::from(addr & 0x1FFF)) as u32)
    }

    fn current_mirroring(&self) -> Mirroring {
        self.mirroring
    }

    fn has_hardwired_mirroring(&self) -> bool {
        // "All have nametable mirroring hard-wired." (page)
        true
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let count = self.prg_banks();
        let mut info = MapperDebugInfo {
            mapper_id: 108,
            name: "FDS-to-cartridge conversion (108)".into(),
            mirroring: mirroring_name(self.mirroring),
            ..Default::default()
        };
        info.prg_banks
            .push(("$6000".into(), format!("{:#04x}", self.window_bank())));
        info.prg_banks.push((
            "$8000-$FFFF".into(),
            format!(
                "{:#04x}-{:#04x} (fixed)",
                count.saturating_sub(FIXED_TAIL_BANKS),
                count - 1
            ),
        ));
        info.chr_banks.push((
            "CHR".into(),
            self.chr_window_bank()
                .map_or_else(|| "RAM".into(), |bank| format!("{bank:#04x}")),
        ));
        info.extra
            .push(("variant".into(), self.variant.debug_name().into()));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let chr_ram = if self.chr_is_ram { self.chr.len() } else { 0 };
        let mut out = Vec::with_capacity(5 + self.vram.len() + chr_ram);
        out.push(SAVE_STATE_VERSION);
        out.push(self.variant.save_code());
        out.push(self.prg_bank);
        out.push(self.chr_bank);
        out.push(mirroring_to_byte(self.mirroring));
        out.extend_from_slice(&self.vram);
        if self.chr_is_ram {
            out.extend_from_slice(&self.chr);
        }
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let chr_ram = if self.chr_is_ram { self.chr.len() } else { 0 };
        let expected = 5 + self.vram.len() + chr_ram;
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        // A state from another PCB is not this board's state: the register
        // windows and the CHR backing differ, so refuse rather than load
        // banks that mean something else.
        let variant = FdsConvSubmapper::from_save_code(data[1])
            .ok_or_else(|| MapperError::Invalid(format!("mapper 108 submapper tag {}", data[1])))?;
        if variant != self.variant {
            return Err(MapperError::Invalid(format!(
                "mapper 108 state is for submapper {}, this board is {}",
                variant.id(),
                self.variant.id()
            )));
        }
        // Mirroring is hard-wired and constant for the board, so the saved
        // byte must name this board's layout. An edited byte (or an unknown
        // value such as 255) is not this board's state.
        if data[4] != mirroring_to_byte(self.mirroring) {
            return Err(MapperError::Invalid(format!(
                "mapper 108 state mirroring {} does not match this board's {}",
                data[4],
                mirroring_to_byte(self.mirroring)
            )));
        }
        // Only some (PRG, CHR) pairs are reachable: PCB 2 loads both latches
        // from the same write, so they always agree; PCBs 1 and 3 have no CHR
        // register (it stays 0); PCB 4 has no PRG register (it stays 0).
        let reachable = match self.variant {
            FdsConvSubmapper::Submapper1 | FdsConvSubmapper::Submapper3 => data[3] == 0,
            FdsConvSubmapper::Submapper2 => data[2] == data[3],
            FdsConvSubmapper::Submapper4 => data[2] == 0,
        };
        if !reachable {
            return Err(MapperError::Invalid(format!(
                "mapper 108 submapper {} cannot reach PRG bank {} / CHR bank {}",
                self.variant.id(),
                data[2],
                data[3]
            )));
        }
        self.prg_bank = data[2];
        self.chr_bank = data[3];
        let mut cursor = 5;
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

#[cfg(test)]
#[allow(clippy::cast_possible_truncation)]
mod tests {
    use super::*;
    use crate::parse;

    const ALL: [FdsConvSubmapper; 4] = [
        FdsConvSubmapper::Submapper1,
        FdsConvSubmapper::Submapper2,
        FdsConvSubmapper::Submapper3,
        FdsConvSubmapper::Submapper4,
    ];

    /// Every 8 KiB PRG bank opens and closes with its own index, so a wrong
    /// bank is visible at either end of a window.
    fn synth_prg(banks: usize) -> Box<[u8]> {
        let mut v = vec![0u8; banks * PRG_BANK_8K];
        for b in 0..banks {
            v[b * PRG_BANK_8K] = b as u8;
            v[b * PRG_BANK_8K + PRG_BANK_8K - 1] = b as u8;
        }
        v.into_boxed_slice()
    }

    /// The same, plus a reset vector ($1234) in the last 8 KiB bank.
    fn synth_prg_with_vector(banks: usize) -> Box<[u8]> {
        let mut v = synth_prg(banks);
        let last = banks - 1;
        // $FFFC/$FFFD, the CPU RESET vector (not the NMI vector at $FFFA).
        v[last * PRG_BANK_8K + 0x1FFC] = 0x34;
        v[last * PRG_BANK_8K + 0x1FFD] = 0x12;
        v
    }

    /// Every 8 KiB CHR bank opens and closes with its own index.
    fn synth_chr(banks: usize) -> Box<[u8]> {
        let mut v = vec![0u8; banks * CHR_BANK_8K];
        for b in 0..banks {
            v[b * CHR_BANK_8K] = b as u8;
            v[b * CHR_BANK_8K + CHR_BANK_8K - 1] = b as u8;
        }
        v.into_boxed_slice()
    }

    /// 64 KiB PRG (8 banks, fixed tail = banks 4-7) and an 8 KiB CHR-RAM.
    fn ram_board(variant: FdsConvSubmapper) -> FdsConv108 {
        FdsConv108::new(
            synth_prg(8),
            vec![].into_boxed_slice(),
            Mirroring::Vertical,
            variant,
        )
        .unwrap()
    }

    /// The same PRG with `chr_banks` 8 KiB CHR-ROM banks.
    fn rom_board(variant: FdsConvSubmapper, chr_banks: usize) -> FdsConv108 {
        FdsConv108::new(
            synth_prg(8),
            synth_chr(chr_banks),
            Mirroring::Vertical,
            variant,
        )
        .unwrap()
    }

    // --- The registers, one PCB at a time ---------------------------------

    #[test]
    fn submapper_1_switches_prg_only_at_f000_and_up() {
        let mut m = ram_board(FdsConvSubmapper::Submapper1);
        assert_eq!(m.cpu_read(0x6000), 0, "power-on bank 0");
        // Every game keeps writing the other PCBs' addresses; on this one they
        // must not move the PRG register.
        for addr in [0x8000, 0x9000, 0xC000, 0xE000, 0xEFFF] {
            m.cpu_write(addr, 5);
        }
        assert_eq!(m.cpu_read(0x6000), 0, "writes below $F000 are ignored");
        m.cpu_write(0xF000, 3);
        assert_eq!(m.cpu_read(0x6000), 3);
        assert_eq!(m.cpu_read(0x7FFF), 3);
        m.cpu_write(0xFFFF, 6);
        assert_eq!(m.cpu_read(0x6000), 6, "the whole window aliases");
        m.cpu_write(0xF000, 0x0A);
        assert_eq!(m.cpu_read(0x6000), 2, "out-of-range bank wraps (10 % 8)");
        // This PCB has no CHR register.
        assert_eq!(m.chr_bank(), 0);
    }

    #[test]
    fn submapper_2_switches_prg_and_chr_together_at_e000_and_up() {
        let mut m = rom_board(FdsConvSubmapper::Submapper2, 4);
        assert_eq!(m.cpu_read(0x6000), 0);
        assert_eq!(m.ppu_read(0x0000), 0);
        for addr in [0x8000, 0xC000, 0xDFFF] {
            m.cpu_write(addr, 5);
        }
        assert_eq!(m.cpu_read(0x6000), 0, "writes below $E000 are ignored");
        assert_eq!(m.ppu_read(0x0000), 0);
        m.cpu_write(0xE000, 5);
        assert_eq!(m.cpu_read(0x6000), 5, "the same write loads the PRG bank");
        assert_eq!(m.ppu_read(0x0000), 1, "and the CHR bank (5 % 4)");
        assert_eq!(m.ppu_read(0x1FFF), 1);
        m.cpu_write(0xFFFF, 6);
        assert_eq!(m.cpu_read(0x6000), 6);
        assert_eq!(m.ppu_read(0x0000), 2, "6 % 4");
        // CHR-ROM ignores pattern writes.
        m.ppu_write(0x0000, 0xAA);
        assert_eq!(m.ppu_read(0x0000), 2);
    }

    #[test]
    fn submapper_3_answers_across_the_full_8000_ffff_window() {
        let mut m = ram_board(FdsConvSubmapper::Submapper3);
        m.cpu_write(0x7FFF, 3);
        assert_eq!(m.cpu_read(0x6000), 0, "$6000-$7FFF is not a register");
        m.cpu_write(0x8000, 3);
        assert_eq!(m.cpu_read(0x6000), 3);
        m.cpu_write(0xC000, 6);
        assert_eq!(m.cpu_read(0x6000), 6);
        m.cpu_write(0xFFFF, 1);
        assert_eq!(m.cpu_read(0x6000), 1);
        // Unlike submapper 1, this board needs the full window.
        assert_eq!(m.variant().id(), 3);
    }

    #[test]
    fn submapper_4_switches_chr_only_and_keeps_prg_fixed() {
        let mut m = rom_board(FdsConvSubmapper::Submapper4, 2);
        assert_eq!(m.cpu_read(0x6000), 7, "$6000 is the last 8 KiB, fixed");
        assert_eq!(m.cpu_read(0x7FFF), 7);
        assert_eq!(m.ppu_read(0x0000), 0);
        m.cpu_write(0x8000, 1);
        assert_eq!(m.ppu_read(0x0000), 1, "the write selects CHR bank 1");
        assert_eq!(m.cpu_read(0x6000), 7, "PRG did not move");
        m.cpu_write(0x7FFF, 0);
        assert_eq!(m.ppu_read(0x0000), 1, "$6000-$7FFF is not a register");
        m.cpu_write(0xE000, 0x0E);
        assert_eq!(m.ppu_read(0x0000), 0, "14 % 2 = 0");
        m.cpu_write(0xFFFF, 0x0F);
        assert_eq!(m.ppu_read(0x0000), 1, "15 % 2 = 1");
    }

    // --- The fixed tail, and the reset vector it serves --------------------

    #[test]
    fn the_fixed_tail_is_the_last_32k_in_every_variant() {
        for variant in ALL {
            let mut m = match variant {
                FdsConvSubmapper::Submapper1 | FdsConvSubmapper::Submapper3 => ram_board(variant),
                FdsConvSubmapper::Submapper2 | FdsConvSubmapper::Submapper4 => {
                    rom_board(variant, 4)
                }
            };
            let expected = [
                (0x8000, 4),
                (0x9FFF, 4),
                (0xA000, 5),
                (0xC000, 6),
                (0xE000, 7),
                (0xFFFF, 7),
            ];
            for (addr, bank) in expected {
                assert_eq!(
                    m.cpu_read(addr),
                    bank,
                    "{variant:?}: ${addr:04X} must be fixed bank {bank}"
                );
            }
            // A register write that would select a tail bank must not move the
            // tail itself.
            let window = variant.prg_window_start().unwrap_or(0x8000);
            m.cpu_write(window, 0xFE);
            for (addr, bank) in expected {
                assert_eq!(
                    m.cpu_read(addr),
                    bank,
                    "{variant:?}: the tail moved after a register write"
                );
            }
        }
    }

    /// The sweep builds one synthetic ROM and assumes each board can boot it.
    /// Mapper 108 fixes the last 32 KiB at `$8000-$FFFF` on every PCB, so the
    /// reset vector written in the last 8 KiB bank is reached whatever the
    /// `$6000` bank holds -- including submapper 4, whose `$6000` window is a
    /// different bank entirely. This test proves that from the mapper, not
    /// from the sweep's 60-frame no-panic check.
    #[test]
    fn the_reset_vector_always_comes_from_the_fixed_tail() {
        for variant in ALL {
            let mut m = FdsConv108::new(
                synth_prg_with_vector(8),
                if variant.chr_is_ram() {
                    vec![].into_boxed_slice()
                } else {
                    synth_chr(2)
                },
                Mirroring::Vertical,
                variant,
            )
            .unwrap();
            assert_eq!(m.cpu_read(0xFFFC), 0x34, "{variant:?}: RESET low byte");
            assert_eq!(m.cpu_read(0xFFFD), 0x12, "{variant:?}: RESET high byte");
            // Move the $6000 window (on 1-3) to every bank in turn; the vector
            // must not move, because only the tail is fixed at $8000-$FFFF.
            if let Some(window) = variant.prg_window_start() {
                for bank in 0..8u8 {
                    m.cpu_write(window, bank);
                    assert_eq!(m.cpu_read(0xFFFC), 0x34, "{variant:?} bank {bank}");
                    assert_eq!(m.cpu_read(0xFFFD), 0x12, "{variant:?} bank {bank}");
                }
            }
        }
    }

    // --- CHR-RAM vs CHR-ROM ------------------------------------------------

    #[test]
    fn chr_ram_is_unbanked_and_writable() {
        for variant in [FdsConvSubmapper::Submapper1, FdsConvSubmapper::Submapper3] {
            let mut m = ram_board(variant);
            for addr in [0x0000u16, 0x0123, 0x1FFF] {
                let v = (addr as u8) ^ 0x5A;
                m.ppu_write(addr, v);
                assert_eq!(m.ppu_read(addr), v, "{variant:?}");
            }
            // A register write cannot move an unbanked CHR-RAM board.
            m.cpu_write(0x8000, 0xFF);
            m.cpu_write(0xF000, 0xFF);
            assert_eq!(m.ppu_read(0x0123), 0x79, "{variant:?}");
            assert_eq!(m.chr_phys(0x0000), None, "CHR-RAM has no ROM offset");
        }
    }

    #[test]
    fn chr_rom_is_banked_read_only_and_has_a_phys_offset() {
        let mut m = rom_board(FdsConvSubmapper::Submapper2, 4);
        m.cpu_write(0xE000, 5); // PRG 5, CHR 1
        assert_eq!(m.ppu_read(0x0000), 1);
        assert_eq!(m.chr_phys(0x0000), Some(0x2000));
        assert_eq!(m.chr_phys(0x1FFF), Some(0x3FFF));
        m.ppu_write(0x1FFF, 0x00);
        assert_eq!(m.ppu_read(0x1FFF), 1, "CHR-ROM ignores pattern writes");
    }

    // --- The iNES 1.0 heuristic ------------------------------------------

    #[test]
    fn the_heuristic_follows_the_page() {
        // CHR-RAM: horizontal is PCB 1, anything else PCB 3.
        assert_eq!(
            FdsConvSubmapper::heuristic(0, Mirroring::Horizontal),
            FdsConvSubmapper::Submapper1
        );
        for mirroring in [
            Mirroring::Vertical,
            Mirroring::SingleScreenA,
            Mirroring::SingleScreenB,
            Mirroring::FourScreen,
            Mirroring::MapperControlled,
        ] {
            assert_eq!(
                FdsConvSubmapper::heuristic(0, mirroring),
                FdsConvSubmapper::Submapper3,
                "{mirroring:?} is not horizontal"
            );
        }
        // CHR-ROM: more than 16 KiB is PCB 2, at most 16 KiB is PCB 4.
        assert_eq!(
            FdsConvSubmapper::heuristic(8 * 1024, Mirroring::Horizontal),
            FdsConvSubmapper::Submapper4
        );
        assert_eq!(
            FdsConvSubmapper::heuristic(16 * 1024, Mirroring::Vertical),
            FdsConvSubmapper::Submapper4,
            "exactly 16 KiB is the page's 'otherwise'"
        );
        assert_eq!(
            FdsConvSubmapper::heuristic(16 * 1024 + 1, Mirroring::Vertical),
            FdsConvSubmapper::Submapper2
        );
        assert_eq!(
            FdsConvSubmapper::heuristic(128 * 1024, Mirroring::Horizontal),
            FdsConvSubmapper::Submapper2
        );
    }

    #[test]
    fn parse_dispatches_the_heuristic_on_a_real_ines_1_0_image() {
        // CHR-RAM + horizontal -> PCB 1: the $F000 register works, $E000 does
        // not.
        let (_, mut m) = parse(&ines_108(0, true, Mirroring::Horizontal)).unwrap();
        m.cpu_write(0xE000, 3);
        assert_eq!(m.cpu_read(0x6000), 0);
        m.cpu_write(0xF000, 3);
        assert_eq!(m.cpu_read(0x6000), 3);
        // CHR-RAM + vertical -> PCB 3: the full window answers.
        let (_, mut m) = parse(&ines_108(0, true, Mirroring::Vertical)).unwrap();
        m.cpu_write(0x8000, 3);
        assert_eq!(m.cpu_read(0x6000), 3);
        // 16 KiB CHR-ROM (two banks) -> PCB 4: CHR switches at $8000, PRG
        // stays fixed.
        let (_, mut m) = parse(&ines_108(16, false, Mirroring::Vertical)).unwrap();
        m.cpu_write(0x8000, 1);
        assert_eq!(m.ppu_read(0x0000), 1);
        assert_eq!(m.cpu_read(0x6000), 7);
        // 32 KiB CHR-ROM -> PCB 2: $E000 switches PRG and CHR.
        let (_, mut m) = parse(&ines_108(32, false, Mirroring::Vertical)).unwrap();
        m.cpu_write(0xE000, 3);
        assert_eq!(m.cpu_read(0x6000), 3);
        assert_eq!(m.ppu_read(0x0000), 3);
    }

    /// An iNES 1.0 image of mapper 108: 64 KiB PRG, `chr_kib` of CHR-ROM (0 =
    /// CHR-RAM), with the requested mirroring.
    fn ines_108(chr_kib: usize, chr_ram: bool, mirroring: Mirroring) -> Vec<u8> {
        let mut h = [0u8; 16];
        h[0..4].copy_from_slice(b"NES\x1A");
        h[4] = 4; // 4 x 16 KiB = 64 KiB PRG
        h[5] = (chr_kib / 8) as u8;
        h[6] = 0xC0 | u8::from(mirroring == Mirroring::Vertical);
        h[7] = 0x60; // mapper 108 = 0x6C
        let mut v = h.to_vec();
        v.extend(synth_prg(8));
        if !chr_ram {
            v.extend(synth_chr(chr_kib / 8));
        }
        v
    }

    // --- Registers, mirroring, construction, save state --------------------

    #[test]
    fn writes_outside_the_window_are_ignored() {
        // The page's reason: every game keeps writing the addresses of the
        // other PCBs and must not crash. One marker per address, then the
        // registers must still be at power-on.
        for variant in ALL {
            let mut m = match variant {
                FdsConvSubmapper::Submapper1 | FdsConvSubmapper::Submapper3 => ram_board(variant),
                FdsConvSubmapper::Submapper2 | FdsConvSubmapper::Submapper4 => {
                    rom_board(variant, 4)
                }
            };
            for addr in [0x4020u16, 0x5000, 0x6000, 0x7FFF] {
                m.cpu_write(addr, 0x77);
            }
            if variant.prg_window_start().is_some_and(|s| s > 0x8000) {
                for addr in [0x8000u16, 0x9000, 0xDFFF] {
                    m.cpu_write(addr, 0x77);
                }
            }
            assert_eq!(m.prg_bank(), 0, "{variant:?}");
            assert_eq!(m.chr_bank(), 0, "{variant:?}");
        }
    }

    #[test]
    fn mirroring_is_hardwired_from_the_header() {
        let m = FdsConv108::new(
            synth_prg(8),
            vec![].into_boxed_slice(),
            Mirroring::Horizontal,
            FdsConvSubmapper::Submapper1,
        )
        .unwrap();
        assert!(m.has_hardwired_mirroring());
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        let mut m = FdsConv108::new(
            synth_prg(8),
            vec![].into_boxed_slice(),
            Mirroring::Vertical,
            FdsConvSubmapper::Submapper3,
        )
        .unwrap();
        m.ppu_write(0x2000, 0x42);
        assert_eq!(m.ppu_read(0x2400), 0, "vertical: $2000 and $2400 differ");
        assert_eq!(m.ppu_read(0x2800), 0x42, "vertical: $2000 and $2800 alias");
        m.cpu_write(0x8000, 5); // no mirroring register exists
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
    }

    #[test]
    fn constructors_refuse_shapes_the_page_does_not_describe() {
        let invalid = |prg_len: usize, chr: Box<[u8]>, variant| {
            FdsConv108::new(
                vec![0u8; prg_len].into_boxed_slice(),
                chr,
                Mirroring::Vertical,
                variant,
            )
            .is_err()
        };
        // PRG: non-zero, a multiple of 8 KiB, at least the fixed 32 KiB.
        assert!(invalid(
            0,
            vec![].into_boxed_slice(),
            FdsConvSubmapper::Submapper1
        ));
        assert!(invalid(
            24 * 1024,
            vec![].into_boxed_slice(),
            FdsConvSubmapper::Submapper1
        ));
        assert!(invalid(
            32 * 1024 + 1,
            vec![].into_boxed_slice(),
            FdsConvSubmapper::Submapper1
        ));
        // CHR-RAM PCB without CHR is fine; with CHR-ROM is a contradiction.
        assert!(!invalid(
            32 * 1024,
            vec![].into_boxed_slice(),
            FdsConvSubmapper::Submapper1
        ));
        assert!(invalid(
            32 * 1024,
            synth_chr(1),
            FdsConvSubmapper::Submapper1
        ));
        // CHR-ROM PCB needs a non-zero multiple of 8 KiB.
        assert!(invalid(
            32 * 1024,
            vec![].into_boxed_slice(),
            FdsConvSubmapper::Submapper2
        ));
        assert!(!invalid(
            32 * 1024,
            synth_chr(1),
            FdsConvSubmapper::Submapper2
        ));
        assert!(invalid(
            32 * 1024,
            vec![0u8; CHR_BANK_8K + 1].into_boxed_slice(),
            FdsConvSubmapper::Submapper2
        ));

        // Four-screen: every PCB hard-wires two nametables, so no PCB can be
        // this image. Refused on a CHR-RAM and a CHR-ROM board alike.
        for variant in [FdsConvSubmapper::Submapper1, FdsConvSubmapper::Submapper4] {
            let chr = if variant.chr_is_ram() {
                vec![].into_boxed_slice()
            } else {
                synth_chr(1)
            };
            assert!(
                FdsConv108::new(
                    vec![0u8; 32 * 1024].into_boxed_slice(),
                    chr,
                    Mirroring::FourScreen,
                    variant
                )
                .is_err(),
                "{variant:?} must refuse a four-screen header"
            );
        }
        // Mapper-controlled and single-screen are refused too: the
        // constructor takes an allowlist of the two hard-wired layouts.
        for mirroring in [
            Mirroring::MapperControlled,
            Mirroring::SingleScreenA,
            Mirroring::SingleScreenB,
        ] {
            assert!(
                FdsConv108::new(
                    vec![0u8; 32 * 1024].into_boxed_slice(),
                    vec![].into_boxed_slice(),
                    mirroring,
                    FdsConvSubmapper::Submapper3,
                )
                .is_err(),
                "{mirroring:?} must be refused"
            );
        }
        // H and V keep working unchanged.
        for mirroring in [Mirroring::Horizontal, Mirroring::Vertical] {
            assert!(
                FdsConv108::new(
                    vec![0u8; 32 * 1024].into_boxed_slice(),
                    vec![].into_boxed_slice(),
                    mirroring,
                    FdsConvSubmapper::Submapper3,
                )
                .is_ok(),
                "{mirroring:?} must be accepted"
            );
        }
    }

    #[test]
    fn save_state_round_trips_the_registers_nametables_and_chr_ram() {
        let mut m = ram_board(FdsConvSubmapper::Submapper3);
        m.cpu_write(0x8000, 5);
        m.ppu_write(0x0100, 0x42);
        m.ppu_write(0x2000, 0x99);
        let blob = m.save_state();
        let mut m2 = ram_board(FdsConvSubmapper::Submapper3);
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.cpu_read(0x6000), 5);
        assert_eq!(m2.ppu_read(0x0100), 0x42);
        assert_eq!(m2.ppu_read(0x2000), 0x99);
    }

    #[test]
    fn save_state_refuses_short_long_wrong_version_and_other_pcb_blobs() {
        let mut m = rom_board(FdsConvSubmapper::Submapper2, 4);
        m.cpu_write(0xE000, 5);
        let blob = m.save_state();
        // Wrong length, both directions.
        let mut other = rom_board(FdsConvSubmapper::Submapper2, 4);
        assert!(matches!(
            other.load_state(&blob[..blob.len() - 1]),
            Err(MapperError::WrongLength { .. })
        ));
        let mut long = blob.clone();
        long.push(0);
        assert!(matches!(
            other.load_state(&long),
            Err(MapperError::WrongLength { .. })
        ));
        // Unknown version.
        let mut bad = blob.clone();
        bad[0] = 0;
        assert!(matches!(
            other.load_state(&bad),
            Err(MapperError::UnsupportedVersion(0))
        ));
        // Same length, different PCB: sub 1 and sub 3 are both CHR-RAM, so the
        // length check cannot catch this; the tag must.
        let mut one = ram_board(FdsConvSubmapper::Submapper1);
        one.cpu_write(0xF000, 3);
        let one_blob = one.save_state();
        let mut three = ram_board(FdsConvSubmapper::Submapper3);
        assert!(matches!(
            three.load_state(&one_blob),
            Err(MapperError::Invalid(_))
        ));
        assert_eq!(three.cpu_read(0x6000), 0, "a refused load changes nothing");
    }

    /// A save state must name a `(PRG, CHR)` latch pair some write sequence can
    /// produce, and the mirroring the board actually has. PCB 2 loads both
    /// latches from one write (so they always agree); PCBs 1/3 have no CHR
    /// register and PCB 4 no PRG register, so those fields stay 0; mirroring is
    /// hard-wired and never written.
    #[test]
    fn save_state_refuses_unreachable_latches_and_foreign_mirroring() {
        // PCB 2: (5, 5) is reachable; an edited (5, 6) is not.
        let mut two = rom_board(FdsConvSubmapper::Submapper2, 4);
        two.cpu_write(0xE000, 5);
        assert_eq!((two.prg_bank(), two.chr_bank()), (5, 5));
        let two_blob = two.save_state();
        let mut two_target = rom_board(FdsConvSubmapper::Submapper2, 4);
        let mut split = two_blob.clone();
        split[3] = 6; // CHR latch 6 while PRG stays 5
        assert!(matches!(
            two_target.load_state(&split),
            Err(MapperError::Invalid(_))
        ));
        assert_eq!(
            (two_target.prg_bank(), two_target.chr_bank()),
            (0, 0),
            "a refused load must leave both latches alone"
        );
        two_target.load_state(&two_blob).unwrap();
        assert_eq!((two_target.prg_bank(), two_target.chr_bank()), (5, 5));

        // PCBs 1 and 3 have no CHR register: a non-zero CHR bank is unreachable.
        for variant in [FdsConvSubmapper::Submapper1, FdsConvSubmapper::Submapper3] {
            let mut board = ram_board(variant);
            let window = variant.prg_window_start().unwrap();
            board.cpu_write(window, 5);
            let blob = board.save_state();
            let mut chr_only = blob.clone();
            chr_only[3] = 6;
            let mut target = ram_board(variant);
            assert!(
                matches!(target.load_state(&chr_only), Err(MapperError::Invalid(_))),
                "{variant:?} must refuse a CHR bank it cannot select"
            );
            target.load_state(&blob).unwrap();
            assert_eq!(target.prg_bank(), 5, "{variant:?} keeps the reachable pair");
        }

        // PCB 4 has no PRG register: a non-zero PRG bank is unreachable.
        let mut four = rom_board(FdsConvSubmapper::Submapper4, 2);
        four.cpu_write(0x8000, 1);
        let four_blob = four.save_state();
        let mut prg_only = four_blob.clone();
        prg_only[2] = 3;
        let mut four_target = rom_board(FdsConvSubmapper::Submapper4, 2);
        assert!(matches!(
            four_target.load_state(&prg_only),
            Err(MapperError::Invalid(_))
        ));
        four_target.load_state(&four_blob).unwrap();
        assert_eq!(four_target.chr_bank(), 1);

        // Mirroring is hard-wired: a horizontal board's blob edited to vertical
        // (or to an unknown 255) is not this board's state.
        let mut horizontal = FdsConv108::new(
            synth_prg(8),
            vec![].into_boxed_slice(),
            Mirroring::Horizontal,
            FdsConvSubmapper::Submapper1,
        )
        .unwrap();
        let h_blob = horizontal.save_state();
        let mut vertical = ram_board(FdsConvSubmapper::Submapper1);
        assert!(matches!(
            vertical.load_state(&h_blob),
            Err(MapperError::Invalid(_))
        ));
        let mut unknown = h_blob.clone();
        unknown[4] = 255;
        assert!(matches!(
            horizontal.load_state(&unknown),
            Err(MapperError::Invalid(_))
        ));
        horizontal.load_state(&h_blob).unwrap();
        assert_eq!(horizontal.current_mirroring(), Mirroring::Horizontal);
    }
}
