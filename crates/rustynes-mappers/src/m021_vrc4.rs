//! Konami VRC4 (mappers 21, 23, 25).
//!
//! Register-compatible with the VRC2 in `m022_vrc2.rs` but *pin-rewired* per
//! board revision, which is why three mapper numbers describe one chip. That
//! rewiring is isolated in [`vrc_a_bits`] (duplicated here rather than shared,
//! matching how the crate treats its other small helpers).
//!
//! What VRC4 adds over VRC2 is the VRC IRQ counter -- the scanline/CPU-cycle
//! counter shared with VRC3, VRC6 and VRC7 -- plus 8 KiB of PRG-RAM on the
//! save-bearing Konami cartridges. No on-cart audio; see `m024_vrc6.rs` and
//! `m085_vrc7.rs` for the boards that have it.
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
/// **v1** (through v2.9.1) carried the banking, mirroring and IRQ registers
/// and the 2 KiB nametable RAM -- and nothing else. The 8 KiB PRG-RAM at
/// `$6000-$7FFF` and, on a CHR-RAM cartridge, the 8 KiB CHR-RAM were left
/// out, and the `.rns` container has no other section that carries
/// cartridge RAM, so every save-state load, rewind step, run-ahead frame and
/// netplay rollback kept whatever RAM the running game held instead of the
/// saved one (core audit v2.9.2 AUD-02). **v2** appends the PRG-RAM, then the
/// CHR-RAM when present. Since v2.9.8 (ADR 0042)
/// `load_state` reads v2 only and refuses a v1 blob, which it used to load
/// with the RAM left untouched. **v3** (v3.8.2) puts the register's W bit beside
/// the swap mode, as bit 1 of that byte; a v2 blob, from a build where the RAM
/// always answered, loads with W set.
const VRC4_SECTION_VERSION: u8 = 3;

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
/// | 183    | A2                  | A3                     |  (VRC4e clone, *Shui Guan Pipe*)
/// | 27     | A0                  | A1                     |  (VRC4f, more than 256 KiB of CHR-ROM)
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
///
/// v3.7.4 (#713 review): an explicit NES 2.0 submapper 1 or 2 now pins its
/// variant's single pair of lines, as the wiki's variant table wires them,
/// instead of the OR. On a VRC4a board A6/A7 are not connected, so CPU
/// `$9080` is chip `$9000`; under the OR it read as chip `$9002`, which with
/// the chip-register `$9000` decode would have been the swap mode. Submapper
/// 0 (iNES 1.0, which cannot say which board) keeps the OR.
fn vrc_a_bits(mapper_id: u16, submapper: u8, addr: u16) -> (bool, bool) {
    let bit = |n: u16| (addr >> n) & 1 != 0;
    match (mapper_id, submapper) {
        (21, 1) => (bit(1), bit(2)), // VRC4a
        (21, 2) => (bit(6), bit(7)), // VRC4c
        (23, 1) => (bit(0), bit(1)), // VRC4f
        (23, 2) => (bit(2), bit(3)), // VRC4e
        (25, 1) => (bit(1), bit(0)), // VRC4b
        (25, 2) => (bit(3), bit(2)), // VRC4d
        (21, _) => (bit(1) | bit(6), bit(2) | bit(7)),
        (22, _) => (bit(1), bit(0)), // VRC2a: A0/A1 SWAPPED (chip A0<-CPU A1)
        (25, _) => (bit(1) | bit(3), bit(0) | bit(2)), // VRC2c/VRC4b/d: swapped
        // v3.7.4: mapper 183's VRC4 clone is wired in the VRC4e
        // configuration only, "VRC4 A0=CPU A2, VRC4 A1=CPU A3"
        // (`INES_Mapper_183`); it is one board, so there is no second line to
        // OR in.
        (183, _) => (bit(2), bit(3)),
        // v3.8.0: 27's larger board is a `VRC4f`, "mapper 23.1"
        // (`Talk_INES_Mapper_027`).
        (27, _) => (bit(0), bit(1)),
        // Mapper 23 (and any other VRC2/4 fallback).
        _ => (bit(0) | bit(2), bit(1) | bit(3)),
    }
}

/// VRC4 (and treats VRC2 hardware as a no-IRQ subset since the banking
/// is identical).  IRQ counter is 8-bit, clocked per CPU cycle by
/// default (mode bit selects scanline mode where it ticks every 114
/// cycles).
pub struct Vrc4 {
    prg_rom: Box<[u8]>,
    chr_rom: Box<[u8]>,
    vram: Box<[u8]>,
    chr_is_ram: bool,
    prg_lo: u8,
    prg_mid: u8,
    prg_swap: bool, // PRG mode: $9002 bit 1 swaps $8000/$C000.
    /// `$9002` bit 0, "WRAM Control" (v3.8.2, `T-VRC4-SWAP-WRAM`): while it is
    /// clear, "the 8 KiB page at $6000 is open bus, and WRAM content cannot be
    /// read nor written" (`VRC2_and_VRC4`). Kept on every board, obeyed with
    /// [`Self::wram_control`].
    wram_enabled: bool,
    /// Whether the board is known to obey `wram_enabled`
    /// ([`Self::with_wram_control`]). Fixed by the header, so not in a state.
    wram_control: bool,
    chr: [u8; 8],
    /// CHR bank bit 8 of each slot, bit `n` for slot `n` (v3.8.0). "VRC4 has 5
    /// high bits of CHR select" (`VRC2_and_VRC4`); the fifth matters above
    /// 256 KiB of CHR-ROM and is stored, and saved, only there
    /// ([`Self::has_ninth_chr_bit`]).
    chr_bit8: u8,
    mirroring: Mirroring,
    mapper_id: u16,
    submapper: u8,
    /// 8 KiB WRAM at $6000-$7FFF. T-60-003b (2026-05-17).
    prg_ram: Box<[u8]>,

    // IRQ counter state.
    irq_latch: u8,
    irq_counter: u8,
    irq_enabled: bool,
    irq_enable_after_ack: bool,
    irq_mode_scanline: bool,
    /// Sub-cycle prescaler for cycle mode (counts 0..341/3 and bumps
    /// counter at zero — scanline-equivalent every 113.66 CPU cycles).
    /// We approximate by counting 341 PPU dots per CPU-cycle group; per
    /// `notify_cpu_cycle` we increment a CPU-cycle prescaler.
    irq_prescaler: i32,
    irq_pending: bool,
}

impl Vrc4 {
    /// Construct a new VRC4 mapper.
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
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "VRC4 PRG-ROM size {} is not a non-zero multiple of 8 KiB",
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
                "VRC4 CHR-ROM size {} is not a multiple of 1 KiB",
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
            prg_swap: false,
            wram_enabled: false,
            wram_control: false,
            chr: [0; 8],
            chr_bit8: 0,
            mirroring,
            mapper_id,
            submapper,
            // 8 KiB WRAM at $6000-$7FFF (T-60-003b).
            prg_ram: vec![0u8; 8 * 1024].into_boxed_slice(),
            irq_latch: 0,
            irq_counter: 0,
            irq_enabled: false,
            irq_enable_after_ack: false,
            irq_mode_scanline: false,
            irq_prescaler: 341,
            irq_pending: false,
        })
    }

    fn prg_offset(&self, addr: u16) -> usize {
        let total_8k = (self.prg_rom.len() / PRG_BANK_8K).max(1);
        let last1 = total_8k - 1;
        let last2 = total_8k.saturating_sub(2);
        let bank = match (addr & 0xE000, self.prg_swap) {
            (0x8000, false) => (self.prg_lo as usize) % total_8k,
            (0x8000, true) => last2,
            (0xA000, _) => (self.prg_mid as usize) % total_8k,
            (0xC000, false) => last2,
            (0xC000, true) => (self.prg_lo as usize) % total_8k,
            (0xE000, _) => last1,
            _ => 0,
        };
        bank * PRG_BANK_8K + (addr as usize & 0x1FFF)
    }

    /// The board as mapper 21, 23 or 25 names it: a VRC4's W bit decides whether
    /// the RAM at `$6000-$7FFF` is on the bus (v3.8.2, `T-VRC4-SWAP-WRAM`).
    ///
    /// Mapper 21 is a VRC4 always; 23 and 25 are when an NES 2.0 submapper 1 or 2
    /// names one (the page's variant tables). Without that they may be a VRC2,
    /// which has no such register: its boards with RAM keep it on the bus, and a
    /// game for one never sets the bit. The clones built on this core do not ask
    /// for this, as the page is not about them.
    #[must_use]
    pub(crate) const fn with_wram_control(mut self) -> Self {
        self.wram_control = matches!((self.mapper_id, self.submapper), (21, _) | (23 | 25, 1 | 2));
        self
    }

    /// A board without work RAM (v3.8.3): an NES 2.0 header that states none, and no
    /// battery. The W bit then has nothing to put on the bus.
    #[must_use]
    pub(crate) fn without_wram(mut self) -> Self {
        self.prg_ram = Box::new([]);
        self
    }

    /// Whether the RAM at `$6000-$7FFF` is on the bus.
    const fn wram_answers(&self) -> bool {
        !self.prg_ram.is_empty() && (self.wram_enabled || !self.wram_control)
    }

    fn chr_offset(&self, addr: u16) -> usize {
        let addr = (addr & 0x1FFF) as usize;
        let total_1k = (self.chr_rom.len() / CHR_BANK_1K).max(1);
        let slot = addr / CHR_BANK_1K;
        let bank = usize::from(self.chr_bank(slot)) % total_1k;
        bank * CHR_BANK_1K + (addr & (CHR_BANK_1K - 1))
    }

    /// The CHR-ROM offset behind a pattern address, or `None` with CHR-RAM: what
    /// the boards that wrap this chip answer [`Mapper::chr_phys`] with (v3.8.0).
    pub(crate) fn chr_rom_offset(&self, addr: u16) -> Option<u32> {
        if self.chr_is_ram {
            return None;
        }
        u32::try_from(self.chr_offset(addr)).ok()
    }

    /// Whether the image has CHR-ROM that only the ninth bank bit reaches.
    fn has_ninth_chr_bit(&self) -> bool {
        !self.chr_is_ram && self.chr_rom.len() > 256 * CHR_BANK_1K
    }

    fn write_chr_reg(&mut self, slot: usize, low: bool, value: u8) {
        let cur = self.chr[slot];
        let v = if low {
            (cur & 0xF0) | (value & 0x0F)
        } else {
            if self.has_ninth_chr_bit() {
                self.chr_bit8 = (self.chr_bit8 & !(1 << slot)) | ((value >> 4 & 1) << slot);
            }
            (cur & 0x0F) | ((value & 0x0F) << 4)
        };
        self.chr[slot] = v;
    }

    fn clock_irq_counter(&mut self) {
        if self.irq_counter == 0xFF {
            self.irq_counter = self.irq_latch;
            self.irq_pending = true;
        } else {
            self.irq_counter = self.irq_counter.wrapping_add(1);
        }
    }
}

impl Mapper for Vrc4 {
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
    // v2.8.0 Phase 4 — CPU-cycle hook + IRQ source; no on-cart audio.
    fn caps(&self) -> MapperCaps {
        MapperCaps::CYCLE_IRQ
    }

    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        (0x4020..=0x5FFF).contains(&addr)
            || ((0x6000..=0x7FFF).contains(&addr) && !self.wram_answers())
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            // The bus answers for itself while `cpu_read_unmapped` says so.
            0x6000..=0x7FFF if !self.wram_answers() => 0,
            // T-60-003b (2026-05-17): VRC4 carts (Konami's mid-life
            // mappers — Ganbare Goemon 2, Wai Wai World, etc.) expose
            // 8KB battery-backed WRAM at $6000-$7FFF. Pre-fix returned
            // 0; games got stuck-at-uniform-gray validating save data.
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
        // read fix above).
        if (0x6000..=0x7FFF).contains(&addr) {
            if !self.wram_answers() {
                return;
            }
            let len = self.prg_ram.len();
            self.prg_ram[(addr - 0x6000) as usize % len] = value;
            return;
        }
        let (a0, a1) = vrc_a_bits(self.mapper_id, self.submapper, addr);
        match addr & 0xF000 {
            0x8000 => self.prg_lo = value & 0x1F,
            // The `$9000` group by CHIP register (`VRC2_and_VRC4`,
            // "Registers"): chip `$9000` mirroring; chip `$9002` (the chip's
            // A1) the PRG swap mode, since "VRC4 only has mirroring control
            // at $9000 only. $9002 is used to select PRG swap mode instead";
            // chip `$9003` the external select (an active-low strobe no
            // Konami board uses) and chip `$9001` nothing on a VRC4.
            //
            // v3.7.4: until then the swap was chosen by the chip's A0, so
            // chip `$9002` wrote the mirroring and chip `$9001`/`$9003` the
            // swap, on every VRC4 variant of mappers 21, 23 and 25 (and the
            // mapper 183 and 252 boards built on this core). Mapper 183's
            // wrapper translated its two live registers around it (#709);
            // with the decode fixed it passes writes straight through.
            0x9000 => match (a0, a1) {
                (false, false) => {
                    self.mirroring = match value & 0x03 {
                        0 => Mirroring::Vertical,
                        1 => Mirroring::Horizontal,
                        2 => Mirroring::SingleScreenA,
                        _ => Mirroring::SingleScreenB,
                    };
                }
                (false, true) => {
                    self.prg_swap = (value & 0x02) != 0;
                    self.wram_enabled = (value & 0x01) != 0;
                }
                (true, _) => {}
            },
            0xA000 => self.prg_mid = value & 0x1F,
            0xB000 => self.write_chr_reg(if a1 { 1 } else { 0 }, !a0, value),
            0xC000 => self.write_chr_reg(if a1 { 3 } else { 2 }, !a0, value),
            0xD000 => self.write_chr_reg(if a1 { 5 } else { 4 }, !a0, value),
            0xE000 => self.write_chr_reg(if a1 { 7 } else { 6 }, !a0, value),
            0xF000 => match (a0, a1) {
                (false, false) => {
                    self.irq_latch = (self.irq_latch & 0xF0) | (value & 0x0F);
                }
                (true, false) => {
                    self.irq_latch = (self.irq_latch & 0x0F) | ((value & 0x0F) << 4);
                }
                (false, true) => {
                    // Control: bit 0 = enable_after_ack, bit 1 = enable now,
                    // bit 2 = mode M. `nesdev_wiki/VRC_IRQ.xhtml`: "IRQ Mode
                    // (1 = cycle mode, 0 = scanline mode)". Until v3.2.0 this
                    // read the bit the other way round (VRC6 / VRC7 had it
                    // right), so a scanline-mode split ran every CPU cycle.
                    self.irq_enable_after_ack = (value & 0x01) != 0;
                    self.irq_enabled = (value & 0x02) != 0;
                    self.irq_mode_scanline = (value & 0x04) == 0;
                    self.irq_pending = false;
                    if self.irq_enabled {
                        self.irq_counter = self.irq_latch;
                        self.irq_prescaler = 341;
                    }
                }
                (true, true) => {
                    // Acknowledge.
                    self.irq_pending = false;
                    self.irq_enabled = self.irq_enable_after_ack;
                }
            },
            _ => {}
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

    fn notify_cpu_cycle(&mut self) {
        if !self.irq_enabled {
            return;
        }
        if self.irq_mode_scanline {
            // Tick prescaler at 341/3 PPU cycles per scanline = ~113.66
            // CPU cycles.  Use 341 -= 3 each CPU cycle, reload at 0.
            self.irq_prescaler -= 3;
            if self.irq_prescaler <= 0 {
                self.irq_prescaler += 341;
                self.clock_irq_counter();
            }
        } else {
            self.clock_irq_counter();
        }
    }

    fn irq_pending(&self) -> bool {
        self.irq_pending
    }

    fn current_mirroring(&self) -> Mirroring {
        self.mirroring
    }

    fn debug_info(&self) -> crate::mapper::MapperDebugInfo {
        let mut info = crate::mapper::MapperDebugInfo {
            mapper_id: self.mapper_id,
            name: format!("VRC4 (sub {})", self.submapper),
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        info.prg_banks
            .push(("PRG_lo".into(), format!("{:#04x}", self.prg_lo)));
        info.prg_banks
            .push(("PRG_mid".into(), format!("{:#04x}", self.prg_mid)));
        info.prg_banks
            .push(("swap".into(), format!("{}", self.prg_swap)));
        if self.wram_control {
            info.extra
                .push(("wram".into(), format!("{}", self.wram_enabled)));
        }
        for i in 0..self.chr.len() {
            info.chr_banks
                .push((format!("CHR{i}"), format!("{:#04x}", self.chr_bank(i))));
        }
        info.irq_state
            .push(("latch".into(), format!("{:#04x}", self.irq_latch)));
        info.irq_state
            .push(("counter".into(), format!("{:#04x}", self.irq_counter)));
        info.irq_state
            .push(("enabled".into(), format!("{}", self.irq_enabled)));
        info.irq_state.push((
            "scanline_mode".into(),
            format!("{}", self.irq_mode_scanline),
        ));
        info.irq_state
            .push(("pending".into(), format!("{}", self.irq_pending)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(40 + self.vram.len() + self.ram_block_len());
        out.push(VRC4_SECTION_VERSION);
        out.push(self.prg_lo);
        out.push(self.prg_mid);
        out.push(u8::from(self.prg_swap) | (u8::from(self.wram_enabled) << 1));
        out.extend_from_slice(&self.chr);
        out.push(self.mirroring as u8);
        out.push(self.irq_latch);
        out.push(self.irq_counter);
        out.push(u8::from(self.irq_enabled));
        out.push(u8::from(self.irq_enable_after_ack));
        out.push(u8::from(self.irq_mode_scanline));
        out.extend_from_slice(&self.irq_prescaler.to_le_bytes());
        out.push(u8::from(self.irq_pending));
        out.extend_from_slice(&self.vram);
        // --- v2 tail: the on-cart RAM (see `VRC4_SECTION_VERSION`) ---
        out.extend_from_slice(&self.prg_ram);
        if self.chr_is_ram {
            out.extend_from_slice(&self.chr_rom);
        }
        if self.has_ninth_chr_bit() {
            out.push(self.chr_bit8);
        }
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let scalar_len = 1 + 1 + 1 + 1 + 8 + 1 + 1 + 1 + 1 + 1 + 1 + 4 + 1;
        let version = data.first().copied().unwrap_or(0);
        // A v1 blob, which stopped before the RAM block, is refused rather than
        // loaded with the RAM left as it was (v2.9.8, ADR 0042). v2 and v3 have one
        // length.
        if !matches!(version, 2 | VRC4_SECTION_VERSION) {
            return Err(MapperError::UnsupportedVersion(version));
        }
        let ram_len = self.ram_block_len();
        // The whole length is validated before the first field is written.
        let core_len = scalar_len + self.vram.len();
        let expected = core_len + ram_len;
        // A board without RAM had 8 KiB in a state from before v3.8.3.
        if self.prg_ram.is_empty() && data.len() == expected + 0x2000 {
            let mut without = data[..core_len].to_vec();
            without.extend_from_slice(&data[core_len + 0x2000..]);
            return self.load_state(&without);
        }
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        // Every fallible field is decoded before the first assignment, so a
        // refused state leaves the board as it was (v3.7.4, review of #709:
        // the mirroring byte used to be checked after the PRG and CHR
        // registers had already been overwritten).
        let mirroring = match data[12] {
            0 => Mirroring::Horizontal,
            1 => Mirroring::Vertical,
            2 => Mirroring::SingleScreenA,
            3 => Mirroring::SingleScreenB,
            4 => Mirroring::FourScreen,
            5 => Mirroring::MapperControlled,
            other => return Err(MapperError::Invalid(format!("mirroring {other}"))),
        };
        let irq_prescaler = i32::from_le_bytes(
            data[18..22]
                .try_into()
                .map_err(|_| MapperError::Invalid("prescaler".into()))?,
        );
        // It is set to 341, loses 3 a cycle and gains 341 once it is 0 or less.
        if !(1..=341).contains(&irq_prescaler) {
            return Err(MapperError::Invalid(format!("prescaler {irq_prescaler}")));
        }
        // Bits 2-7 mean nothing in this version, so one is not ours.
        if version != 2 && data[3] > 3 {
            return Err(MapperError::Invalid(format!("$9002 bits {:02X}", data[3])));
        }
        self.prg_lo = data[1];
        self.prg_mid = data[2];
        if version == 2 {
            self.prg_swap = data[3] != 0;
            self.wram_enabled = true;
        } else {
            self.prg_swap = data[3] & 1 != 0;
            self.wram_enabled = data[3] & 2 != 0;
        }
        self.chr.copy_from_slice(&data[4..12]);
        self.mirroring = mirroring;
        self.irq_latch = data[13];
        self.irq_counter = data[14];
        self.irq_enabled = data[15] != 0;
        self.irq_enable_after_ack = data[16] != 0;
        self.irq_mode_scanline = data[17] != 0;
        self.irq_prescaler = irq_prescaler;
        self.irq_pending = data[22] != 0;
        self.vram.copy_from_slice(&data[23..core_len]);
        let (prg, tail) = data[core_len..].split_at(self.prg_ram.len());
        self.prg_ram.copy_from_slice(prg);
        if self.chr_is_ram {
            self.chr_rom.copy_from_slice(tail);
        } else if let Some(&bits) = tail.first() {
            self.chr_bit8 = bits;
        }
        Ok(())
    }
}

impl Vrc4 {
    /// The PRG-ROM image, for boards that wrap the VRC4 and map more of it
    /// than the chip does (mapper 183's `$6000-$7FFF` window, v3.7.4).
    pub(crate) fn prg_rom(&self) -> &[u8] {
        &self.prg_rom
    }

    /// The 1 KiB CHR bank for PPU slot `slot` (`0..8`, one per 1 KiB of
    /// `$0000-$1FFF`), before the mirror: nine bits, the ninth always 0 on an
    /// image it could not reach. Boards that wrap the VRC4 and intercept
    /// particular bank numbers (mapper 252's CHR-RAM pages, v3.2.0) compare it.
    pub(crate) fn chr_bank(&self, slot: usize) -> u16 {
        let slot = slot & 7;
        u16::from(self.chr[slot]) | (u16::from(self.chr_bit8 >> slot & 1) << 8)
    }

    /// Drop a pending IRQ and leave the counter's enable as it is. The VRC4's
    /// own `$F003` also copies the enable-after-acknowledge bit; mapper 298's
    /// clone does not (v3.8.0).
    pub(crate) fn acknowledge_irq_only(&mut self) {
        self.irq_pending = false;
    }

    /// Bytes the v2 tail adds: the 8 KiB PRG-RAM, plus the 8 KiB CHR-RAM
    /// when the cartridge has no CHR-ROM. Derived from the loaded ROM, so a
    /// save and its load (same ROM, checked by the `.rns` hash tag) agree.
    fn ram_block_len(&self) -> usize {
        self.prg_ram.len()
            + if self.chr_is_ram {
                self.chr_rom.len()
            } else {
                // The ninth CHR bank bits, on an image that has them (v3.8.0).
                usize::from(self.has_ninth_chr_bit())
            }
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

    /// "VRC4 has 5 high bits of CHR select": with 512 KiB of CHR-ROM the fifth
    /// is bank bit 8, and it survives a state. At 256 KiB and below it does
    /// nothing and the state has no byte for it.
    #[test]
    fn the_ninth_chr_bank_bit() {
        let chr = |banks: usize| {
            let mut v = vec![0u8; banks * CHR_BANK_1K];
            for (i, page) in v.chunks_mut(CHR_BANK_1K).enumerate() {
                page[0] = i as u8;
                page[1] = (i >> 8) as u8;
            }
            v.into_boxed_slice()
        };
        let mut m = Vrc4::new(synth(16), chr(512), 27, 0, Mirroring::Vertical).unwrap();
        for slot in 0..8u16 {
            let reg = 0xB000 + ((slot >> 1) << 12) + ((slot & 1) << 1);
            m.cpu_write(reg, 5);
            m.cpu_write(reg + 1, 0x1A);
            let at = slot << 10;
            assert_eq!((m.ppu_read(at), m.ppu_read(at + 1)), (0xA5, 1), "{slot}");
        }
        m.cpu_write(0xB001, 0x0A);
        assert_eq!(m.ppu_read(0x0001), 0, "cleared again, in its slot only");
        assert_eq!(m.ppu_read(0x0401), 1);
        let blob = m.save_state();
        let mut n = Vrc4::new(synth(16), chr(512), 27, 0, Mirroring::Vertical).unwrap();
        n.load_state(&blob).unwrap();
        assert_eq!((n.ppu_read(0x0001), n.ppu_read(0x0401)), (0, 1));
        assert!(n.load_state(&blob[..blob.len() - 1]).is_err());

        let mut s = Vrc4::new(synth(16), chr(256), 23, 1, Mirroring::Vertical).unwrap();
        s.cpu_write(0xB001, 0x1A);
        assert_eq!(s.ppu_read(0x0000), 0xA0);
        assert_eq!(s.save_state().len() + 1, blob.len());
    }

    #[test]
    fn vrc4_irq_counter_pending() {
        let mut m = Vrc4::new(synth(8), synth_chr(8), 21, 1, Mirroring::Vertical).unwrap();
        // VRC4a: a0_bit=1, a1_bit=2.  Control is at $F004 (a0=0, a1=1).
        // Set latch low byte = 0xE.
        m.cpu_write(0xF000, 0xE);
        // Enable: bit 1 (enable now), mode=cycle (bit 2 = 1, VRC_IRQ).
        m.cpu_write(0xF004, 0x06);
        // From counter=latch=0xE, ticks until 0xFF: 0xFF-0xE = 0xF1 ticks
        // for the wrap, plus one to set pending.
        for _ in 0..0xF1 + 1 {
            m.notify_cpu_cycle();
        }
        assert!(m.irq_pending());
    }

    /// `nesdev_wiki/VRC_IRQ.xhtml`: control bit 2 is M, "IRQ Mode (1 = cycle
    /// mode, 0 = scanline mode)", and in scanline mode a prescaler divides the
    /// CPU clock by 113 2/3 before the counter sees it. Until v3.2.0 the bit
    /// was read inverted, so a game's scanline split fired every CPU cycle
    /// (Bio Miracle Bokutte Upa lost its status bar; mapper 252's San Guo Zhi
    /// drew its text box from the wrong CHR banks).
    #[test]
    fn vrc4_irq_mode_bit_2_clear_is_scanline_mode() {
        let mut m = Vrc4::new(synth(8), synth_chr(8), 21, 1, Mirroring::Vertical).unwrap();
        m.cpu_write(0xF000, 0x0E); // latch $FE: two counter clocks to the IRQ
        m.cpu_write(0xF002, 0x0F);
        m.cpu_write(0xF004, 0x02); // enable, M = 0: scanline mode
        for _ in 0..10 {
            m.notify_cpu_cycle();
        }
        assert!(
            !m.irq_pending(),
            "M = 0 is scanline mode: 10 CPU cycles is not two scanlines"
        );
        for _ in 0..(2 * 114) {
            m.notify_cpu_cycle();
        }
        assert!(m.irq_pending(), "two prescaled clocks (~227 CPU cycles)");
        // M = 1 is cycle mode: the counter sees every CPU cycle.
        m.cpu_write(0xF004, 0x06);
        m.notify_cpu_cycle();
        m.notify_cpu_cycle();
        assert!(m.irq_pending(), "M = 1: two CPU cycles");
    }

    /// `T-VRC4-CHRRAM-BANKING`: on a CHR-RAM image the chip's CHR bank
    /// outputs address the RAM exactly as they would a ROM, so a pattern byte
    /// written through a banked slot must be read back through it, and through
    /// any other slot selecting the same 1 KiB bank. Until v3.3.0 writes went
    /// to `addr % len`, unbanked, while reads were banked, so a game could not
    /// read back what it wrote.
    #[test]
    fn vrc4_chr_ram_writes_are_banked_like_reads() {
        let mut m = Vrc4::new(synth(8), Box::new([]), 21, 1, Mirroring::Vertical).unwrap();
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
    #[test]
    fn vrc4_save_state_carries_prg_ram_and_chr_ram() {
        let mut m = Vrc4::new(synth(8), Box::new([]), 21, 0, Mirroring::Vertical).unwrap();
        m.cpu_write(0x6000, 0x5A);
        m.cpu_write(0x7FFF, 0xA5);
        m.ppu_write(0x0000, 0x11);
        // Inside 1 KiB slot 0, which selects bank 0 at power-on.
        m.ppu_write(0x03FF, 0x22);
        let blob = m.save_state();
        let mut m2 = Vrc4::new(synth(8), Box::new([]), 21, 0, Mirroring::Vertical).unwrap();
        m2.load_state(&blob).expect("round-trip");
        assert_eq!(m2.cpu_read(0x6000), 0x5A);
        assert_eq!(m2.cpu_read(0x7FFF), 0xA5);
        assert_eq!(m2.ppu_read(0x0000), 0x11);
        assert_eq!(m2.ppu_read(0x03FF), 0x22);
    }

    /// v3.8.2 (`T-VRC4-SWAP-WRAM`): `$9002` bit 0 puts the RAM on the bus
    /// (`VRC2_and_VRC4`, "PRG Swap Mode/WRAM control"), on the boards known to
    /// carry a VRC4, through each one's own address lines.
    #[test]
    fn vrc4_wram_is_open_bus_until_the_w_bit_is_set() {
        for (mapper, sub, reg2) in [
            (21u16, 1u8, 0x9004u16),
            (21, 2, 0x9080),
            (21, 0, 0x9004),
            (23, 1, 0x9002),
            (23, 2, 0x9008),
            (25, 1, 0x9001),
            (25, 2, 0x9004),
        ] {
            let mut m = Vrc4::new(synth(32), synth_chr(128), mapper, sub, Mirroring::Vertical)
                .unwrap()
                .with_wram_control();
            let what = format!("{mapper}/{sub}");
            assert!(m.cpu_read_unmapped(0x6000) && m.cpu_read_unmapped(0x7FFF));
            m.cpu_write(0x6000, 0x11);
            m.cpu_write(reg2, 0x01);
            assert!(!m.cpu_read_unmapped(0x6000), "{what}: W set");
            assert_eq!(m.cpu_read(0x6000), 0, "{what}: the write was not taken");
            m.cpu_write(0x6000, 0x5A);
            // The swap mode alone, W clear: off the bus, and kept.
            m.cpu_write(reg2, 0x02);
            m.cpu_write(0x6000, 0x22);
            assert!(m.cpu_read_unmapped(0x6000) && m.prg_swap, "{what}");
            assert!(!m.cpu_read_unmapped(0x8000), "{what}: PRG stays");
            m.cpu_write(reg2, 0x03);
            assert_eq!(m.cpu_read(0x6000), 0x5A, "{what}: kept");
            let set = m.save_state();
            m.cpu_write(reg2, 0x00);
            m.load_state(&set).unwrap();
            assert!(
                !m.cpu_read_unmapped(0x6000) && m.prg_swap,
                "{what}: v3, set"
            );

            // The bit is in the state, and one from before it has the RAM.
            m.cpu_write(reg2, 0x02);
            let mut state = m.save_state();
            m.cpu_write(reg2, 0x01);
            m.load_state(&state).unwrap();
            assert!(m.cpu_read_unmapped(0x6000) && m.prg_swap, "{what}: v3");
            let good = state[3];
            state[3] = good | 4;
            assert!(m.load_state(&state).is_err(), "{what}: a bit v3 has not");
            assert!(m.cpu_read_unmapped(0x6000), "{what}: and nothing moved");
            (state[0], state[3]) = (2, 1);
            m.load_state(&state).unwrap();
            assert!(!m.cpu_read_unmapped(0x6000) && m.prg_swap, "{what}: v2");
        }
        // A VRC2, or a header that does not say which: no W bit to wait for.
        for (mapper, sub) in [(23u16, 0u8), (23, 3), (25, 0), (25, 3)] {
            let mut m = Vrc4::new(synth(32), synth_chr(128), mapper, sub, Mirroring::Vertical)
                .unwrap()
                .with_wram_control();
            m.cpu_write(0x6000, 0x5A);
            assert!(!m.cpu_read_unmapped(0x6000), "{mapper}/{sub}");
            assert_eq!(m.cpu_read(0x6000), 0x5A, "{mapper}/{sub}");
        }
    }

    /// The same through the header, which is what decides: every board a VRC4
    /// image builds has the bit, and one that may hold a VRC2 has its RAM.
    #[test]
    fn the_header_decides_who_has_the_w_bit() {
        for (mapper, sub, waits) in [
            (21u8, None, true),
            (21, Some(0u8), true),
            (21, Some(1), true),
            (21, Some(2), true),
            (23, None, false),
            (23, Some(0), false),
            (23, Some(1), true),
            (23, Some(2), true),
            (25, None, false),
            (25, Some(0), false),
            (25, Some(1), true),
            (25, Some(2), true),
        ] {
            let mut rom = vec![0u8; 16 + 0x2_0000 + 0x2_0000];
            rom[..4].copy_from_slice(b"NES\x1A");
            (rom[4], rom[5]) = (8, 16);
            (rom[6], rom[7]) = (mapper << 4, mapper & 0xF0);
            if let Some(sub) = sub {
                rom[7] |= 0x08;
                rom[8] = sub << 4;
                rom[10] = 7; // 8 KiB of RAM
            }
            let m = crate::parse(&rom).expect("builds").1;
            assert_eq!(m.cpu_read_unmapped(0x6000), waits, "{mapper}/{sub:?}");
        }
    }

    /// v2.9.8 (ADR 0042): a v1 blob (no RAM tail, written through v2.9.1)
    /// is refused. Until then it loaded and left the RAM as it was.
    #[test]
    fn vrc4_v1_blob_is_refused() {
        let mut m = Vrc4::new(synth(8), synth_chr(8), 21, 0, Mirroring::Vertical).unwrap();
        m.cpu_write(0x8000, 3);
        let core_len = 23 + m.vram.len();
        let mut v1 = m.save_state()[..core_len].to_vec();
        v1[0] = 1;
        let mut m2 = Vrc4::new(synth(8), synth_chr(8), 21, 0, Mirroring::Vertical).unwrap();
        assert!(matches!(
            m2.load_state(&v1),
            Err(MapperError::UnsupportedVersion(1))
        ));
    }

    /// A v2 blob one byte short (inside the RAM tail) is rejected.
    #[test]
    fn vrc4_truncated_ram_tail_is_rejected() {
        let m = Vrc4::new(synth(8), synth_chr(8), 21, 0, Mirroring::Vertical).unwrap();
        let blob = m.save_state();
        let mut m2 = Vrc4::new(synth(8), synth_chr(8), 21, 0, Mirroring::Vertical).unwrap();
        let err = m2
            .load_state(&blob[..blob.len() - 1])
            .expect_err("a truncated v2 blob must be rejected");
        assert!(matches!(err, MapperError::WrongLength { .. }), "{err:?}");
    }

    /// v3.7.4: the `$9000` group is decoded by CHIP register (`VRC2_and_VRC4`,
    /// "Registers"): chip `$9000` is mirroring, chip `$9002` (the chip's A1)
    /// the PRG swap mode ("VRC4 only has mirroring control at $9000 only.
    /// $9002 is used to select PRG swap mode instead"), chip `$9003` the
    /// external select, and chip `$9001` nothing on a VRC4. Each row is a
    /// variant's CPU addresses for chip `$9000`, `$9001`, `$9002`, `$9003`
    /// (the wiki's variant table). Until v3.7.4 the swap was chosen by the
    /// chip's A0, so chip `$9002` wrote mirroring and `$9001`/`$9003` the swap.
    /// #713 review: an explicit submapper decodes only its own pair of
    /// lines, so a write on a line its board leaves unconnected aliases chip
    /// `$9000` (mirroring), not chip `$9002` (the swap mode).
    #[test]
    fn vrc4_explicit_submapper_ignores_unconnected_lines() {
        for (mapper, sub, alias) in [
            (21u16, 1u8, 0x9080u16),
            (21, 2, 0x9004),
            (23, 2, 0x9002),
            (23, 1, 0x9008),
            (25, 1, 0x900C),
            (25, 2, 0x9003),
        ] {
            let mut m =
                Vrc4::new(synth(32), synth_chr(8), mapper, sub, Mirroring::Vertical).unwrap();
            m.cpu_write(0x8000, 9);
            // `$03`, not `$01` (v3.7.4 audit of #713's final Antigravity
            // round): bit 1 is the swap-mode bit, so a write misdecoded as
            // chip `$9002` now sets the swap and the "no swap" check below
            // can fail. With `$01` it passed whatever the decode was.
            m.cpu_write(alias, 0x03);
            assert_eq!(
                m.current_mirroring(),
                Mirroring::SingleScreenB,
                "{mapper}/{sub} ${alias:04X}"
            );
            assert_eq!(
                m.cpu_read(0x8000),
                9,
                "{mapper}/{sub} ${alias:04X}: no swap"
            );
        }
    }

    #[test]
    fn vrc4_9000_group_is_decoded_by_chip_register() {
        for (mapper, sub, name, [m9000, m9001, m9002, m9003]) in [
            (21u16, 1u8, "VRC4a", [0x9000u16, 0x9002, 0x9004, 0x9006]),
            (21, 2, "VRC4c", [0x9000, 0x9040, 0x9080, 0x90C0]),
            (25, 1, "VRC4b", [0x9000, 0x9002, 0x9001, 0x9003]),
            (25, 2, "VRC4d", [0x9000, 0x9008, 0x9004, 0x900C]),
            (23, 1, "VRC4f", [0x9000, 0x9001, 0x9002, 0x9003]),
            (23, 2, "VRC4e", [0x9000, 0x9004, 0x9008, 0x900C]),
            // iNES 1.0 (submapper 0) ORs each pin's candidate lines, so both
            // wirings of each mapper decode the same way (#713 review).
            (21, 0, "21/0 as VRC4a", [0x9000, 0x9002, 0x9004, 0x9006]),
            (21, 0, "21/0 as VRC4c", [0x9000, 0x9040, 0x9080, 0x90C0]),
            (23, 0, "23/0 as VRC4f", [0x9000, 0x9001, 0x9002, 0x9003]),
            (23, 0, "23/0 as VRC4e", [0x9000, 0x9004, 0x9008, 0x900C]),
            (25, 0, "25/0 as VRC4b", [0x9000, 0x9002, 0x9001, 0x9003]),
            (25, 0, "25/0 as VRC4d", [0x9000, 0x9008, 0x9004, 0x900C]),
        ] {
            let mut m =
                Vrc4::new(synth(32), synth_chr(8), mapper, sub, Mirroring::Vertical).unwrap();
            m.cpu_write(0x8000, 9);
            assert_eq!(m.cpu_read(0xC000), 30, "{name}: swap off at power-on");
            // Chip $9002: swap on, mirroring untouched.
            m.cpu_write(m9002, 0x03);
            assert_eq!(m.cpu_read(0x8000), 30, "{name}: chip $9002 swaps");
            assert_eq!(m.cpu_read(0xC000), 9, "{name}: chip $9002 swaps");
            assert_eq!(
                m.current_mirroring(),
                Mirroring::Vertical,
                "{name}: $9002 is not mirroring"
            );
            // Chip $9000: mirroring, swap untouched.
            m.cpu_write(m9000, 0x01);
            assert_eq!(
                m.current_mirroring(),
                Mirroring::Horizontal,
                "{name}: chip $9000"
            );
            assert_eq!(m.cpu_read(0x8000), 30, "{name}: $9000 is not the swap");
            // Chip $9001 and $9003 change neither.
            m.cpu_write(m9001, 0x00);
            m.cpu_write(m9003, 0x00);
            assert_eq!(
                m.current_mirroring(),
                Mirroring::Horizontal,
                "{name}: $9001/$9003"
            );
            assert_eq!(m.cpu_read(0x8000), 30, "{name}: $9001/$9003");
        }
    }

    /// The debugger shows the whole bank number (PR #781 review).
    #[test]
    fn debug_info_shows_the_ninth_chr_bit() {
        let prg = vec![0u8; 0x8000].into_boxed_slice();
        let chr = vec![0u8; 512 * CHR_BANK_1K].into_boxed_slice();
        let mut m = Vrc4::new(prg, chr, 23, 1, Mirroring::Vertical).unwrap();
        m.cpu_write(0xB001, 0x10); // the high half of CHR 0: bit 8 of the bank
        assert_eq!(m.chr_bank(0), 0x100);
        assert_eq!(
            m.debug_info().chr_banks[..2],
            [
                ("CHR0".into(), "0x100".into()),
                ("CHR1".into(), "0x00".into())
            ]
        );
    }

    /// The prescaler runs from 341 down to 1. A state with any other value could
    /// overflow the next subtraction, so it is refused and changes nothing.
    #[test]
    fn a_prescaler_the_chip_cannot_hold_is_refused() {
        let build = || {
            let prg = vec![0u8; 0x8000].into_boxed_slice();
            Vrc4::new(prg, Box::new([]), 23, 1, Mirroring::Vertical).unwrap()
        };
        let mut m = build();
        m.cpu_write(0xF002, 0x02); // enabled, scanline mode
        let (mut low, mut high) = (i32::MAX, i32::MIN);
        for _ in 0..2000 {
            low = low.min(m.irq_prescaler);
            high = high.max(m.irq_prescaler);
            m.notify_cpu_cycle();
        }
        assert_eq!((low, high), (1, 341), "what the chip reaches");
        let good = m.save_state();
        let mut n = build();
        let before = n.save_state();
        for value in [0, -1, 342, i32::MIN, i32::MAX] {
            let mut bad = good.clone();
            bad[18..22].copy_from_slice(&value.to_le_bytes());
            assert!(
                matches!(n.load_state(&bad), Err(MapperError::Invalid(_))),
                "{value}"
            );
            assert_eq!(n.save_state(), before, "{value}: unchanged");
        }
        for value in [1i32, 341] {
            let mut edge = good.clone();
            edge[18..22].copy_from_slice(&value.to_le_bytes());
            n.load_state(&edge).unwrap();
        }
    }
}
