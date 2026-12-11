//! Tengen RAMBO-1 (iNES mapper 64) implementation.
//!
//! The RAMBO-1 is Tengen's MMC3 variant with three extra features:
//!
//! - A **third** switchable 8 KiB PRG bank (register `RF`) at the slot the
//!   MMC3 fixes to the second-to-last bank, so three of the four 8 KiB PRG
//!   windows are switchable (`$8000`/`$A000`/`$C000`), only `$E000` is fixed,
//!   to bank `$1F`. PRG registers are 5 bits wide (256 KiB, F-010).
//! - **Finer CHR banking**: a "full 1 KiB" mode bit (`$8000` bit 5) replaces
//!   the two 2 KiB CHR banks (R0/R1) with four 1 KiB banks (R0/R8 + R1/R9),
//!   so the whole `$0000-$0FFF` half can be eight 1 KiB banks.
//! - A **dual-mode IRQ**: a scanline (PPU A12) mode like MMC3 *and* a
//!   CPU-cycle mode (clocked every 4 CPU cycles), selected by `$C001` bit 0.
//!
//! See `nesdev_wiki/RAMBO_1.xhtml`, `nesdev_wiki/INES_Mapper_064.xhtml`, and
//! `docs/mappers.md`.
//!
//! # Mapper 158 (Tengen 800037, *Alien Syndrome*)
//!
//! Built with [`Rambo1::new_m158`]. Per `nesdev_wiki/INES_Mapper_158.xhtml` it
//! "modifies RAMBO-1 (mapper 64) in the exact same way that TLSROM (118)
//! differs from MMC3 (4)": the chip's CHR A17 output drives CIRAM A10, so "bit
//! 7 of each CHR bank mapped into PPU `$0000-$0FFF` controls which page of
//! CIRAM is used for the corresponding nametable in `$2000-$2FFF`"
//! (`RAMBO_1.xhtml`, Variants). Nametable *n* takes bit 7 of the 1 KiB bank in
//! slot *n* of the `$0000-$0FFF` half, after the C (A12 inversion) and K
//! (full 1 KiB) bits; in 2 KiB mode both slots of a 2 KiB bank carry the same
//! register's bit 7. The `$A000` mirroring register "applies to mapper 64
//! only", so the board ignores it. Banking, IRQ and save-state layout are
//! mapper 64's unchanged; the variant is a construction-time property, not
//! state.
//!
//! # Banking registers
//!
//! `$8000` (even) bank-select: bits 0-3 pick the register, bit 5 = full-1KiB
//! CHR mode (K), bit 6 = PRG mode (P), bit 7 = CHR A12 inversion (C).
//! `$8001` (odd) writes the selected register:
//!
//! | Reg | Purpose                                                       |
//! |-----|---------------------------------------------------------------|
//! | R0  | 2 KiB CHR @ `$0000` (or 1 KiB when K=1)                        |
//! | R1  | 2 KiB CHR @ `$0800` (or 1 KiB when K=1)                        |
//! | R2  | 1 KiB CHR @ `$1000`                                            |
//! | R3  | 1 KiB CHR @ `$1400`                                            |
//! | R4  | 1 KiB CHR @ `$1800`                                            |
//! | R5  | 1 KiB CHR @ `$1C00`                                            |
//! | R6  | 8 KiB PRG @ `$8000` (P=0) / `$C000` (P=1)                      |
//! | R7  | 8 KiB PRG @ `$A000`                                            |
//! | R8  | 1 KiB CHR @ `$0400` (only when K=1)                            |
//! | R9  | 1 KiB CHR @ `$0C00` (only when K=1)                            |
//! | RF  | 8 KiB PRG @ `$C000` (P=0) / `$8000` (P=1)                      |
//!
//! Bit 7 (CHR A12 inversion) swaps the `$0xxx` and `$1xxx` halves exactly like
//! the MMC3 CHR mode bit.
//!
//! # IRQ
//!
//! `$C000` (even): IRQ latch. `$C001` (odd): bit 0 selects the clock source
//! (0 = PPU A12, 1 = CPU cycles), and **every write restarts the counter** in
//! the selected mode; it never releases /IRQ. `$E000` (even): release /IRQ and
//! disable. `$E001` (odd): enable (does not release). /IRQ is sticky.
//!
//! ## Hardware model (v3.7.4)
//!
//! The IRQ logic follows the measurements of the teaguecl RAMBO-1 research,
//! implemented from the prose of its `docs/emulator_guide.md` and
//! `rom/README.txt` (<https://github.com/teaguecl/nes_tengen_rambo1_research>,
//! CC BY 4.0; the F-nnn numbers below are the finding numbers the guide
//! cites, defined in its `docs/findings.md`, which was not read) and pinned by its
//! six MIT test ROMs (`tests/roms/rambo1/`, 65 tests, every one passing on a
//! real 337006 in an NTSC console; the harness is
//! `crates/rustynes-test-harness/tests/rambo1.rs`). The repository's `hdl/`
//! tree and reference model are a black box and were never opened (ADR 0037,
//! MD-5). Until v3.7.4 the IRQ was the MMC3's rule with a CPU-cycle mode
//! added, and its "+1 reload kick" and IRQ delay were noted as "documented
//! but not separately modelled"; the kick turns out not to exist on the chip.
//!
//! Everything happens at **M2 falling edges**. [`Mapper::notify_cpu_cycle`]
//! is that edge: the core calls it at the start of each CPU cycle, after the
//! previous cycle's access, so it stands for the fall that ended the previous
//! cycle. That cycle's writes are already applied (the chip takes a cycle's
//! writes before its fall), and an /IRQ change made there is first sampled
//! by the CPU at the end of the current cycle, as on hardware. PPU A12 is
//! recorded by `notify_a12` and looked at only at the falls (F-081).
//!
//! - **A12 filter** (F-022, F-084): at each fall, A12 low counts the filter up
//!   to 16; A12 high clocks the counter if the filter stood at 16, and
//!   empties it. A rise counts only after 16 low falls.
//! - **`$C001` swallow** (F-052, F-055): a `$C001` write that finds the filter
//!   at 16 moves it to 17, so the next rise empties it without clocking: with
//!   A12 low at the write, the first scanline interrupt is on pulse L+2, then
//!   every L+1.
//! - **Clock** (F-038, F-075, F-093, F-094): the first clock after `$C001`
//!   loads the latch unchanged and expires if that is 0; a clock that finds
//!   the counter at 0 reloads it and never expires; otherwise it decrements
//!   and expires at 0. Latch 0 gives one expiry per `$C001`.
//! - **/IRQ** (F-050, F-065, F-071, F-072, F-074): an expiry drives /IRQ low
//!   at the next fall, only if enabled after that cycle's writes; an expiry
//!   while disabled is lost.
//! - **CPU-cycle mode** (F-018, F-019, F-028, F-087, F-091): t counts falls
//!   from the `$C001` write cycle's own fall (t = 0); clocks at t = 5, then
//!   every 4. The counter expires at a clock and /IRQ asserts at the next
//!   fall, so the first /IRQ is at t = 4(L+1)+2 (for L = 0 the counter
//!   expires at t = 5 and /IRQ asserts at t = 6). For a nonzero latch the
//!   /IRQ repeats every 4(L+1), and the next interval's latch is read 3 falls
//!   after each /IRQ fall (the next clock); latch 0 expires only once. An
//!   A12-to-CPU switch with the filter below 16 clocks first at t = 1 (first
//!   /IRQ at 4(L+1)-2).
//! - **Power-on** (F-001 to F-004, F-035, F-061, F-085, F-088, F-096): PRG
//!   R6/R7/RF = `$1F`, CHR 0 with K = 1, `$8000` = index F with P = 1,
//!   vertical mirroring, latch `$FF`, /IRQ asserted, the counter running in
//!   CPU mode (first expiry at M2 cycle 1018), the filter at 8. The reset
//!   button does not reset the chip (the `Mapper::reset` default is kept).
//!
//! Not testable from the CPU side and therefore only unit-tested: the A12
//! enable race of F-074. Not modelled: power-history variation of the
//! power-on expiry (F-098, +-4 cycles) and very short power cycles (F-078,
//! F-079).

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_lossless,
    clippy::missing_const_for_fn,
    clippy::struct_excessive_bools,
    clippy::match_same_arms,
    clippy::doc_markdown,
    clippy::doc_lazy_continuation
)]

use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperError};
use alloc::{boxed::Box, vec::Vec};
use alloc::{format, vec};

const PRG_BANK_8K: usize = 0x2000;
const CHR_BANK_1K: usize = 0x0400;
const NAMETABLE_SIZE: usize = 0x0400;
const NAMETABLE_SIZE_U16: u16 = 0x0400;

const SAVE_STATE_VERSION: u8 = 2;

/// The A12 filter value at which a rise clocks the counter: 16 consecutive
/// M2 falls with A12 low (F-022, F-084).
const A12_FILTER_FULL: u8 = 16;
/// The value a `$C001` write gives a full filter: A12 low keeps it, and the
/// next rise empties it without clocking, swallowing that pulse (F-052,
/// F-055).
const A12_FILTER_SWALLOW: u8 = 17;

/// Refuse version-2 IRQ fields the chip cannot hold: the countdown is 1..=6
/// and the filter 0..=17 by construction, and an expiry is only ever pending
/// on a counter at 0 (the clock that set it left 0, and only `$C001` writes
/// the counter, to 0). Anything else is a corrupt blob, refused rather than
/// coerced.
fn validate_v2_irq(
    countdown: u8,
    filter: u8,
    expire_pending: bool,
    counter: u8,
) -> Result<(), MapperError> {
    if !(1..=6).contains(&countdown) {
        return Err(MapperError::Invalid(format!(
            "RAMBO-1 irq_cpu_countdown {countdown} outside 1..=6"
        )));
    }
    if filter > A12_FILTER_SWALLOW {
        return Err(MapperError::Invalid(format!(
            "RAMBO-1 a12_filter {filter} outside 0..={A12_FILTER_SWALLOW}"
        )));
    }
    if expire_pending && counter != 0 {
        return Err(MapperError::Invalid(format!(
            "RAMBO-1 expiry pending with counter {counter:#04x}"
        )));
    }
    Ok(())
}

/// Decode a saved [`Mirroring`] discriminant.
fn mirroring_from_byte(b: u8) -> Result<Mirroring, MapperError> {
    Ok(match b {
        0 => Mirroring::Horizontal,
        1 => Mirroring::Vertical,
        2 => Mirroring::SingleScreenA,
        3 => Mirroring::SingleScreenB,
        4 => Mirroring::FourScreen,
        5 => Mirroring::MapperControlled,
        other => return Err(MapperError::Invalid(format!("mirroring {other}"))),
    })
}

/// Tengen RAMBO-1 mapper (iNES mapper 64).
pub struct Rambo1 {
    prg_rom: Box<[u8]>,
    chr: Box<[u8]>,
    vram: Box<[u8]>,
    chr_is_ram: bool,

    // R0..R9 + RF (index 10) — 11 bank registers.
    regs: [u8; 16],
    bank_select: u8,
    prg_mode: bool,    // $8000 bit 6
    chr_mode: bool,    // $8000 bit 7 (A12 inversion)
    chr_1k_mode: bool, // $8000 bit 5 (K)

    mirroring: Mirroring,
    /// Mapper 158: CIRAM A10 is CHR A17 (bit 7 of the nametable's slot bank),
    /// and `$A000` is not connected.
    ciram_from_chr_a17: bool,

    // IRQ.
    irq_latch: u8,
    irq_counter: u8,
    irq_reload_pending: bool,
    irq_enabled: bool,
    irq_pending: bool,
    /// A clock brought the counter to an expiry at the previous M2 fall;
    /// /IRQ asserts at this fall if the interrupt is enabled now (F-050,
    /// F-074). An expiry while disabled is lost.
    irq_expire_pending: bool,
    irq_cpu_mode: bool, // false = scanline (A12), true = CPU cycle
    /// CPU-cycle mode: M2 falls until the next counter clock. A `$C001`
    /// write puts the first clock 5 falls after the write cycle's own fall,
    /// then every 4 (F-018, F-019, F-028, F-091).
    irq_cpu_countdown: u8,

    /// The PPU A12 level as the PPU last drove it. The chip samples it only
    /// at M2 falls (F-081), so a glitch between two falls is invisible.
    a12_level: bool,
    /// The A12 filter: the number of consecutive M2 falls that saw A12 low,
    /// saturating at [`A12_FILTER_FULL`] (16; F-022, F-084), plus the
    /// [`A12_FILTER_SWALLOW`] state (17) a `$C001` write gives a full filter.
    /// A rise clocks the counter only when it finds the filter at 16.
    a12_filter: u8,
}

impl Rambo1 {
    /// Construct a new RAMBO-1 mapper.
    ///
    /// `prg_rom` must be a non-zero multiple of 8 KiB; CHR-ROM (when present)
    /// must be a multiple of 1 KiB. CHR-RAM (8 KiB) is allocated when no
    /// CHR-ROM is supplied.
    ///
    /// # Errors
    ///
    /// Returns [`MapperError::Invalid`] on size mismatch.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mirroring: Mirroring,
    ) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "RAMBO-1 PRG-ROM size {} is not a non-zero multiple of 8 KiB",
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
                "RAMBO-1 CHR-ROM size {} is not a multiple of 1 KiB",
                chr_rom.len()
            )));
        };
        // Power-on state, measured on a real chip (teaguecl
        // `docs/emulator_guide.md` 1.3; F-001 to F-004, F-035, F-061, F-088,
        // F-096): PRG R6/R7/RF = $1F, CHR registers 0 in the 1 KiB layout
        // (K = 1), `$8000` = index F with P = 1, vertical mirroring whatever
        // the header says, latch $FF, /IRQ asserted until `$E000`, and the
        // counter already running in CPU-cycle mode. The header's mirroring
        // is ignored: the chip drives CIRAM A10 itself from `$A000` bit 0.
        // (A header claiming four-screen keeps the `FourScreen` value, so
        // the header's intent stays visible; the mapper has no extra
        // nametable RAM, so `nametable_offset` still resolves it through
        // `Mirroring::physical_bank`'s two-page fallback, and an even `$A000`
        // write replaces it. No RAMBO-1 board is four-screen.)
        let mut regs = [0u8; 16];
        regs[6] = 0x1F;
        regs[7] = 0x1F;
        regs[Self::RF] = 0x1F;
        let mirroring = if mirroring == Mirroring::FourScreen {
            Mirroring::FourScreen
        } else {
            Mirroring::Vertical
        };
        Ok(Self {
            prg_rom,
            chr,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            chr_is_ram,
            regs,
            bank_select: Self::RF as u8,
            prg_mode: true,
            chr_mode: false,
            chr_1k_mode: true,
            mirroring,
            ciram_from_chr_a17: false,
            irq_latch: 0xFF,
            irq_counter: 0xFF,
            irq_reload_pending: false,
            irq_enabled: false,
            irq_pending: true,
            irq_expire_pending: false,
            irq_cpu_mode: true,
            // The power-on counter is already running (F-088): it holds $FF
            // and its first clock falls on the first M2 cycle, so with no
            // `$C001` the first expiry is about M2 cycle 1018 (F-098 gives
            // 1018 +- 4 depending on power history).
            irq_cpu_countdown: 1,
            a12_level: false,
            // Not full at power-on: about 8 M2 falls after a short power
            // cycle (F-085), which matters only for the first pulses.
            a12_filter: 8,
        })
    }

    /// Construct the mapper 158 board (Tengen 800037): a RAMBO-1 whose CHR A17
    /// output selects the CIRAM page per nametable (see the module docs). The
    /// header's mirroring is meaningless on it and is not taken.
    ///
    /// # Errors
    ///
    /// As [`Self::new`].
    pub fn new_m158(prg_rom: Box<[u8]>, chr_rom: Box<[u8]>) -> Result<Self, MapperError> {
        let mut m = Self::new(prg_rom, chr_rom, Mirroring::MapperControlled)?;
        m.ciram_from_chr_a17 = true;
        Ok(m)
    }

    /// RF lives at register index 15.
    const RF: usize = 15;

    /// The five PRG bank bits the chip drives (A13-A17, 256 KiB).
    const PRG_BANK_MASK: u8 = 0x1F;

    /// PRG: R6/RF swap between `$8000` and `$C000` per `prg_mode`; R7 fixed at
    /// `$A000`; `$E000` fixed to bank `$1F`.
    ///
    /// The chip has five PRG address outputs (A13-A17), so only bits 0-4 of
    /// R6, R7 and RF reach the ROM and the fixed window is the constant
    /// `$1F`, not "the last bank" (F-010; teaguecl `docs/emulator_guide.md`
    /// 1.2 and 4A.3; `g2_banking` tests 3 and 4). For the power-of-two sizes
    /// up to 256 KiB that boards carry, `$1F` modulo the bank count is the
    /// last bank, so for those this only differs from the MMC3 reading for an
    /// image larger than the chip can address. The constructor also accepts
    /// non-power-of-two images (any multiple of 8 KiB), which no RAMBO-1
    /// board carries; for those `$E000` is bank `$1F` modulo the bank count,
    /// not the last bank: a 48 KiB image (6 banks) reads its vectors from
    /// bank 1, where the pre-v3.7.4 mapping read bank 5.
    fn prg_offset(&self, addr: u16) -> usize {
        let total = (self.prg_rom.len() / PRG_BANK_8K).max(1);
        let last = usize::from(Self::PRG_BANK_MASK);
        let r6 = (self.regs[6] & Self::PRG_BANK_MASK) as usize;
        let r7 = (self.regs[7] & Self::PRG_BANK_MASK) as usize;
        let rf = (self.regs[Self::RF] & Self::PRG_BANK_MASK) as usize;
        let bank = match (addr & 0xE000, self.prg_mode) {
            (0x8000, false) => r6,
            (0x8000, true) => rf,
            (0xA000, _) => r7,
            (0xC000, false) => rf,
            (0xC000, true) => r6,
            (0xE000, _) => last,
            _ => 0,
        };
        (bank % total) * PRG_BANK_8K + (addr as usize & 0x1FFF)
    }

    /// CHR slot -> 1 KiB bank index, accounting for the K (full-1KiB) mode,
    /// the C (A12 inversion) mode, and the 2 KiB even-bank forcing.
    fn chr_bank_1k(&self, slot: usize) -> usize {
        // Resolve the slot to the "low-half" semantic slot (0..8) before
        // applying A12 inversion: when chr_mode is set, the $0xxx and $1xxx
        // halves are swapped.
        let s = if self.chr_mode { slot ^ 0x4 } else { slot };
        // s now refers to the canonical layout where slots 0-3 are the
        // R0/R1 (2 KiB) region and slots 4-7 are R2-R5.
        match s {
            0 => {
                if self.chr_1k_mode {
                    self.regs[0] as usize
                } else {
                    (self.regs[0] as usize) & !1
                }
            }
            1 => {
                if self.chr_1k_mode {
                    self.regs[8] as usize
                } else {
                    ((self.regs[0] as usize) & !1) | 1
                }
            }
            2 => {
                if self.chr_1k_mode {
                    self.regs[1] as usize
                } else {
                    (self.regs[1] as usize) & !1
                }
            }
            3 => {
                if self.chr_1k_mode {
                    self.regs[9] as usize
                } else {
                    ((self.regs[1] as usize) & !1) | 1
                }
            }
            4 => self.regs[2] as usize,
            5 => self.regs[3] as usize,
            6 => self.regs[4] as usize,
            7 => self.regs[5] as usize,
            _ => 0,
        }
    }

    fn chr_offset(&self, addr: u16) -> usize {
        let addr = (addr & 0x1FFF) as usize;
        let total_1k = (self.chr.len() / CHR_BANK_1K).max(1);
        let slot = addr / CHR_BANK_1K;
        let bank = self.chr_bank_1k(slot) % total_1k;
        bank * CHR_BANK_1K + (addr & (CHR_BANK_1K - 1))
    }

    fn nametable_offset(&self, addr: u16) -> usize {
        let table = (((addr - 0x2000) / NAMETABLE_SIZE_U16) & 0x03) as u8;
        let local = (addr as usize) & (NAMETABLE_SIZE - 1);
        let physical = if self.ciram_from_chr_a17 {
            // Mapper 158: nametable n reads CIRAM page = CHR A17 of slot n.
            (self.chr_bank_1k(table as usize) >> 7) & 1
        } else {
            self.mirroring.physical_bank(table)
        };
        physical * NAMETABLE_SIZE + local
    }

    /// Clock the 8-bit IRQ counter. Returns `true` on an expiry; whether
    /// /IRQ then asserts depends on the enable at the next M2 fall. Shared
    /// by scanline and CPU-cycle modes.
    ///
    /// Three cases (teaguecl `docs/emulator_guide.md` 2.2; F-038, F-075,
    /// F-093, F-094): the first clock after `$C001` loads the latch
    /// unchanged and expires if that is 0; a clock that finds the counter at
    /// 0 reloads it and never expires; any other clock decrements and
    /// expires on reaching 0. So latch 0 gives one expiry per `$C001`, and a
    /// nonzero latch written later resumes counting at the next reload.
    ///
    /// History: v2.9.8 let every reload that landed on 0 expire (the NESdev
    /// page's reading), which gave latch 0 an interrupt on every clock; the
    /// chip gives one. Before v2.9.8 only the decrement path expired, which
    /// lost the post-`$C001` expiry *Skull & Crossbones* needs.
    fn clock_irq(&mut self) -> bool {
        if self.irq_reload_pending {
            self.irq_counter = self.irq_latch;
            self.irq_reload_pending = false;
            self.irq_counter == 0
        } else if self.irq_counter == 0 {
            self.irq_counter = self.irq_latch;
            false
        } else {
            self.irq_counter = self.irq_counter.wrapping_sub(1);
            self.irq_counter == 0
        }
    }
}

impl Mapper for Rambo1 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr, !self.chr_is_ram)
    }

    // v2.8.0 Phase 4 — CPU-cycle hook + IRQ source; no on-cart audio.
    fn caps(&self) -> MapperCaps {
        MapperCaps::CYCLE_IRQ
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        match addr {
            0x8000..=0xFFFF => {
                let off = self.prg_offset(addr);
                self.prg_rom[off % self.prg_rom.len()]
            }
            _ => 0,
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        match addr {
            0x8000..=0x9FFF => {
                if addr & 1 == 0 {
                    self.bank_select = value & 0x0F;
                    self.chr_1k_mode = (value & 0x20) != 0;
                    self.prg_mode = (value & 0x40) != 0;
                    self.chr_mode = (value & 0x80) != 0;
                } else {
                    let idx = self.bank_select as usize;
                    // Registers 0-9 + RF (15) are valid; 10-14 unused.
                    if idx <= 9 || idx == Self::RF {
                        self.regs[idx] = value;
                    }
                }
            }
            0xA000..=0xBFFF => {
                // Mapper 158 does not connect the mirroring register.
                if addr & 1 == 0 && !self.ciram_from_chr_a17 {
                    self.mirroring = if value & 1 == 0 {
                        Mirroring::Vertical
                    } else {
                        Mirroring::Horizontal
                    };
                }
                // `$A001` (odd): nothing visible on the RAMBO-1, which has no
                // PRG-RAM protect (F-042, F-053; `g2_banking` test 14).
            }
            0xC000..=0xDFFF => {
                if addr & 1 == 0 {
                    self.irq_latch = value;
                } else {
                    // F-087: switching from A12 mode to CPU mode while the
                    // A12 filter is below 16 (A12 high or toggling in the
                    // last 16 falls) starts the CPU counter early.
                    let early =
                        !self.irq_cpu_mode && (value & 1) != 0 && self.a12_filter < A12_FILTER_FULL;
                    self.irq_cpu_mode = (value & 1) != 0;
                    // A full filter becomes "17": the next rise empties it
                    // without clocking, so the first pulse after `$C001` is
                    // swallowed when A12 had been low for 16 falls (F-052,
                    // F-055). The write does this in either mode.
                    if self.a12_filter == A12_FILTER_FULL {
                        self.a12_filter = A12_FILTER_SWALLOW;
                    }
                    // Every write restarts the counter in the selected mode:
                    // its next clock reloads the latch unchanged (F-024,
                    // F-026, F-038). `/IRQ` is not released (F-063).
                    self.irq_reload_pending = true;
                    self.irq_counter = 0;
                    // CPU-cycle mode: the write's own M2 fall is t = 0 and
                    // the first clock is at t = 5, reading the latch as it
                    // is then, so a `$C000` up to 5 cycles after `$C001`
                    // sets the first interval (F-018, F-054; `g4_cpu_irq`
                    // test 8). The counter expires at a clock and /IRQ asserts
                    // one fall later, so the first /IRQ assertion is at
                    // t = 4(L+1)+2 (latch 0: expiry at t = 5, /IRQ at t = 6),
                    // linear in L with no special case for 0 or 1.
                    //
                    // The one exception (F-087, `g4_cpu_irq` test 13, on the
                    // console): an A12-to-CPU switch with the filter below 16
                    // clocks first at t = 1, so the first /IRQ assertion is
                    // at 4(L+1)-2, four cycles early. A CPU-to-CPU rewrite is
                    // not early, nor is a switch with the filter full.
                    self.irq_cpu_countdown = if early { 2 } else { 6 };
                }
            }
            0xE000..=0xFFFF => {
                if addr & 1 == 0 {
                    self.irq_enabled = false;
                    self.irq_pending = false;
                } else {
                    self.irq_enabled = true;
                }
            }
            _ => {}
        }
    }

    fn ppu_read(&mut self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => {
                let off = self.chr_offset(addr);
                self.chr[off % self.chr.len()]
            }
            0x2000..=0x3EFF => self.vram[self.nametable_offset(addr) % self.vram.len()],
            _ => 0,
        }
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => {
                let off = self.chr_offset(addr);
                self.chr[off % self.chr.len()]
            }
            0x2000..=0x3EFF => self.vram[self.nametable_offset(addr) % self.vram.len()],
            _ => 0,
        }
    }

    fn ppu_write(&mut self, addr: u16, value: u8) {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => {
                if self.chr_is_ram {
                    let off = self.chr_offset(addr);
                    let len = self.chr.len();
                    self.chr[off % len] = value;
                }
            }
            0x2000..=0x3EFF => {
                let off = self.nametable_offset(addr) % self.vram.len();
                self.vram[off] = value;
            }
            _ => {}
        }
    }

    fn nametable_address(&self, addr: u16) -> u16 {
        let off = self.nametable_offset(addr);
        u16::try_from(off & 0x07FF).unwrap_or(0)
    }

    fn current_mirroring(&self) -> Mirroring {
        if self.ciram_from_chr_a17 {
            // Per-nametable and dynamic; `nametable_address` resolves it.
            Mirroring::MapperControlled
        } else {
            self.mirroring
        }
    }

    fn notify_a12(&mut self, level: bool) {
        self.notify_a12_at_sub_dot(level, 1);
    }

    fn notify_a12_at_sub_dot(&mut self, level: bool, _sub_dot: u8) {
        // Only the level is kept: the chip looks at A12 at M2 falls, which
        // `notify_cpu_cycle` models.
        self.a12_level = level;
    }

    /// One M2 falling edge.
    ///
    /// The core calls this at the start of every CPU cycle, after the
    /// previous cycle's bus access, so each call stands for the M2 fall that
    /// ended the previous cycle: the writes of that cycle are already applied
    /// (the chip takes a cycle's writes before its fall), and an /IRQ change
    /// made here is first sampled by the CPU at the end of the current
    /// cycle, as the real /IRQ falling at an M2 fall is first seen in the
    /// next cycle's phi2.
    ///
    /// The A12 filter (teaguecl `docs/emulator_guide.md` 2.2; F-022, F-023,
    /// F-050 to F-052, F-084): at every fall, A12 low counts the filter up
    /// to 16; A12 high clocks the counter if the filter stood at 16 and
    /// empties it. So a rise counts only after 16 consecutive falls with A12
    /// low (15 are not enough), and the short A12 highs of a line's eight
    /// sprite fetches, 1 or 2 falls apart, count once.
    fn notify_cpu_cycle(&mut self) {
        // An expiry clocked at the previous fall drives /IRQ low at this one,
        // provided the interrupt is enabled after this cycle's writes: an
        // `$E001` in the clocking cycle or the next is in time, an `$E000`
        // in either prevents it (F-050, F-074).
        if self.irq_expire_pending {
            self.irq_expire_pending = false;
            if self.irq_enabled {
                self.irq_pending = true;
            }
        }
        let mut a12_clock = false;
        if self.a12_level {
            a12_clock = self.a12_filter == A12_FILTER_FULL;
            self.a12_filter = 0;
        } else if self.a12_filter < A12_FILTER_FULL {
            self.a12_filter += 1;
        }
        if !self.irq_cpu_mode {
            // A12 (scanline) mode: /IRQ follows the clocking fall by one
            // fall, so it falls at the second M2 fall after the A12 rise.
            if a12_clock && self.clock_irq() {
                self.irq_expire_pending = true;
            }
            return;
        }
        // CPU-cycle mode: a clock every 4 M2 falls. As in A12 mode, /IRQ
        // asserts one fall after the clock that expired, testing the enable
        // at that assertion fall: an `$E001` or `$E000` written in the
        // assertion fall's own cycle counts, one written a cycle later is too
        // late (F-071, F-072; `g4_cpu_irq` tests 11 and 12). The latch for
        // the next interval is read at the next clock, 3 falls after the
        // assertion fall (F-091, F-092; test 15), so for a nonzero latch the
        // /IRQ period is 4(L+1).
        self.irq_cpu_countdown = self.irq_cpu_countdown.saturating_sub(1);
        if self.irq_cpu_countdown == 0 {
            self.irq_cpu_countdown = 4;
            if self.clock_irq() {
                self.irq_expire_pending = true;
            }
        }
    }

    fn irq_pending(&self) -> bool {
        self.irq_pending
    }

    fn debug_info(&self) -> crate::mapper::MapperDebugInfo {
        let mut info = crate::mapper::MapperDebugInfo {
            mapper_id: if self.ciram_from_chr_a17 { 158 } else { 64 },
            name: if self.ciram_from_chr_a17 {
                "Tengen 800037 / RAMBO-1 (158)".into()
            } else {
                "Tengen RAMBO-1 (64)".into()
            },
            mirroring: crate::mapper::mirroring_name(self.current_mirroring()),
            ..Default::default()
        };
        info.prg_banks
            .push(("mode".into(), format!("{}", u8::from(self.prg_mode))));
        info.prg_banks
            .push(("R6".into(), format!("{:#04x}", self.regs[6])));
        info.prg_banks
            .push(("R7".into(), format!("{:#04x}", self.regs[7])));
        info.prg_banks
            .push(("RF".into(), format!("{:#04x}", self.regs[Self::RF])));
        info.chr_banks
            .push(("K".into(), format!("{}", u8::from(self.chr_1k_mode))));
        info.chr_banks
            .push(("C".into(), format!("{}", u8::from(self.chr_mode))));
        for (i, r) in self.regs.iter().take(6).enumerate() {
            info.chr_banks.push((format!("R{i}"), format!("{r:#04x}")));
        }
        info.chr_banks
            .push(("R8".into(), format!("{:#04x}", self.regs[8])));
        info.chr_banks
            .push(("R9".into(), format!("{:#04x}", self.regs[9])));
        info.irq_state.push((
            "mode".into(),
            if self.irq_cpu_mode {
                "cpu".into()
            } else {
                "scanline".into()
            },
        ));
        info.irq_state
            .push(("counter".into(), format!("{:#04x}", self.irq_counter)));
        info.irq_state
            .push(("latch".into(), format!("{:#04x}", self.irq_latch)));
        info.irq_state
            .push(("enabled".into(), format!("{}", self.irq_enabled)));
        info.irq_state
            .push(("pending".into(), format!("{}", self.irq_pending)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(
            48 + self.vram.len() + if self.chr_is_ram { self.chr.len() } else { 0 },
        );
        out.push(SAVE_STATE_VERSION);
        out.extend_from_slice(&self.regs);
        out.push(self.bank_select);
        out.push(u8::from(self.prg_mode));
        out.push(u8::from(self.chr_mode));
        out.push(u8::from(self.chr_1k_mode));
        out.push(self.mirroring as u8);
        out.push(self.irq_latch);
        out.push(self.irq_counter);
        out.push(u8::from(self.irq_reload_pending));
        out.push(u8::from(self.irq_enabled));
        out.push(u8::from(self.irq_pending));
        out.push(u8::from(self.irq_expire_pending));
        out.push(u8::from(self.irq_cpu_mode));
        out.push(self.irq_cpu_countdown);
        out.push(u8::from(self.a12_level));
        out.push(self.a12_filter);
        out.extend_from_slice(&self.vram);
        if self.chr_is_ram {
            out.extend_from_slice(&self.chr);
        }
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let chr_part = if self.chr_is_ram { self.chr.len() } else { 0 };
        let version = *data.first().ok_or(MapperError::WrongLength {
            expected: 1,
            got: 0,
        })?;
        // v2: 1 (ver) + 16 (regs) + 15 one-byte scalars. v1 (through
        // v3.7.3): 1 + 16 + 13 one-byte scalars + two u64 cycle stamps.
        let scalar_len = match version {
            SAVE_STATE_VERSION => 1 + 16 + 15,
            1 => 1 + 16 + 13 + 8 + 8,
            other => return Err(MapperError::UnsupportedVersion(other)),
        };
        let expected = scalar_len + self.vram.len() + chr_part;
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        // Parse every field into locals and validate it; `self` is assigned
        // only once the whole blob has been accepted, so a corrupt state
        // leaves the mapper exactly as it was.
        let mut c = 17usize;
        let mut byte = || {
            let b = data[c];
            c += 1;
            b
        };
        let bank_select = byte();
        if bank_select > 0x0F {
            // `$8000` stores a 4-bit index; nothing else can be saved.
            return Err(MapperError::Invalid(format!(
                "RAMBO-1 bank_select {bank_select:#04x} outside 0..=0x0F"
            )));
        }
        let prg_mode = byte() != 0;
        let chr_mode = byte() != 0;
        let chr_1k_mode = byte() != 0;
        let mirroring = mirroring_from_byte(byte())?;
        let irq_latch = byte();
        let irq_counter = byte();
        let irq_reload_pending = byte() != 0;
        let irq_enabled = byte() != 0;
        let irq_pending = byte() != 0;
        let (irq_expire_pending, irq_cpu_mode, irq_cpu_countdown, a12_level, a12_filter);
        if version == 1 {
            // A v1 state (v3.7.3 and older) has no filter and no pending
            // expiry, and its CPU-mode prescaler counted 0..=3, clocking as
            // it wrapped from 3. Carry what maps: the prescaler's distance to
            // its next clock becomes the countdown, the A12 level is kept,
            // and the filter is the number of cycles A12 had been low, from
            // the two u64 stamps v1 kept (`cpu_cycle` counted the same
            // per-cycle calls the filter counts, `a12_low_cycle` was its
            // value at the last A12 fall seen in scanline mode), saturated at
            // 16, or 0 when A12 was high. So a state saved between two sprite
            // fetches does not come back with a full filter and clock early.
            // v1 did not track A12 falls in CPU-cycle mode, and switching to
            // scanline mode did not refresh the stamp, so the stamp can be
            // stale in two cases: a state saved in CPU mode, and a state
            // saved in scanline mode shortly after a switch from CPU mode.
            // Either can come back with a full filter after a recent A12
            // toggle, and a later `$C001` then swallows the next qualifying
            // pulse. The v1 blob holds no history that tells these apart
            // from a genuine long low run. The loaded game continues under
            // the chip's rules.
            irq_expire_pending = false;
            irq_cpu_mode = byte() != 0;
            let prescaler = byte();
            if prescaler > 3 {
                return Err(MapperError::Invalid(format!(
                    "RAMBO-1 v1 irq_prescaler {prescaler} outside 0..=3"
                )));
            }
            irq_cpu_countdown = 4 - prescaler;
            a12_level = byte() != 0;
            let mut stamp = || u64::from_le_bytes(core::array::from_fn(|_| byte()));
            let a12_low_cycle = stamp();
            let cpu_cycle = stamp();
            let low_for = cpu_cycle.saturating_sub(a12_low_cycle);
            a12_filter = if a12_level {
                0
            } else {
                u8::try_from(low_for.min(u64::from(A12_FILTER_FULL))).unwrap_or(A12_FILTER_FULL)
            };
        } else {
            irq_expire_pending = byte() != 0;
            irq_cpu_mode = byte() != 0;
            irq_cpu_countdown = byte();
            a12_level = byte() != 0;
            a12_filter = byte();
            validate_v2_irq(
                irq_cpu_countdown,
                a12_filter,
                irq_expire_pending,
                irq_counter,
            )?;
        }
        // The cursor must have walked exactly the scalar block.
        assert_eq!(c, scalar_len, "RAMBO-1 load_state cursor out of step");
        self.regs.copy_from_slice(&data[1..17]);
        self.bank_select = bank_select;
        self.prg_mode = prg_mode;
        self.chr_mode = chr_mode;
        self.chr_1k_mode = chr_1k_mode;
        self.mirroring = mirroring;
        self.irq_latch = irq_latch;
        self.irq_counter = irq_counter;
        self.irq_reload_pending = irq_reload_pending;
        self.irq_enabled = irq_enabled;
        self.irq_pending = irq_pending;
        self.irq_expire_pending = irq_expire_pending;
        self.irq_cpu_mode = irq_cpu_mode;
        self.irq_cpu_countdown = irq_cpu_countdown;
        self.a12_level = a12_level;
        self.a12_filter = a12_filter;
        self.vram.copy_from_slice(&data[c..c + self.vram.len()]);
        if self.chr_is_ram {
            let at = c + self.vram.len();
            self.chr.copy_from_slice(&data[at..at + self.chr.len()]);
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation, clippy::identity_op)]
mod tests {
    use super::*;

    fn synth_prg(banks_8k: usize) -> Box<[u8]> {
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

    /// The chip as it powers on, with the header claiming horizontal
    /// mirroring (as the teaguecl `g1_power_on` ROM's header does on purpose).
    fn power_on() -> Rambo1 {
        Rambo1::new(synth_prg(32), synth_chr(64), Mirroring::Horizontal).unwrap()
    }

    /// A powered-on chip whose power-on /IRQ has been released by `$E000`,
    /// the first thing a game's IRQ setup does.
    fn fresh() -> Rambo1 {
        let mut m = power_on();
        m.cpu_write(0xE000, 0);
        m
    }

    /// Power-on state (teaguecl `docs/emulator_guide.md` 1.3, findings
    /// F-001 to F-004, F-035, F-061, F-096; `g1_power_on` tests 1 to 6): the
    /// chip holds /IRQ low until `$E000`, all three switchable PRG windows
    /// show bank `$1F`, every CHR window shows bank 0 in the 1 KiB layout
    /// (K = 1), mirroring is vertical whatever the header says, the latch is
    /// `$FF`, and `$8000` is index F with P = 1, so an `$8001` written before
    /// any `$8000` lands in RF.
    /// A four-screen header is kept as the power-on value, so the header's
    /// intent stays visible; the board has no extra nametable RAM, so it
    /// resolves through `Mirroring::physical_bank`'s two-page fallback until
    /// an `$A000` write replaces it, as the constructor says. (Until the
    /// v3.7.4 audit of #710's final Antigravity round this said the chip
    /// "then drives no CIRAM A10", which contradicted the constructor.)
    /// Every other header mirroring powers on as vertical.
    #[test]
    fn power_on_keeps_only_a_four_screen_header() {
        for (header, want) in [
            (Mirroring::FourScreen, Mirroring::FourScreen),
            (Mirroring::Horizontal, Mirroring::Vertical),
            (Mirroring::Vertical, Mirroring::Vertical),
            (Mirroring::SingleScreenA, Mirroring::Vertical),
        ] {
            let m = Rambo1::new(synth_prg(32), synth_chr(64), header).unwrap();
            assert_eq!(m.current_mirroring(), want, "header {header:?}");
        }
    }

    #[test]
    fn power_on_state_matches_the_chip() {
        let mut m = power_on();
        assert!(m.irq_pending(), "/IRQ is asserted from power-on");
        for addr in [0x8000u16, 0xA000, 0xC000, 0xE000] {
            assert_eq!(m.cpu_read(addr), 0x1F, "PRG window {addr:#06x}");
        }
        for slot in 0..8u16 {
            assert_eq!(m.ppu_read(slot * 0x400), 0, "CHR window {slot}");
        }
        assert!(m.chr_1k_mode, "K = 1 at power-on");
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        assert_eq!(m.irq_latch, 0xFF);
        // $8001 first: index F (RF), P = 1 puts RF at $8000.
        m.cpu_write(0x8001, 5);
        assert_eq!(m.cpu_read(0x8000), 5);
        assert_eq!(m.cpu_read(0xC000), 0x1F);
        assert_eq!(m.ppu_read(0x0000), 0, "CHR untouched by the $8001 write");
        // $E000 releases it.
        m.cpu_write(0xE000, 0);
        assert!(!m.irq_pending());
        // The counter has been running in CPU mode since power-on (F-088):
        // with no `$C001`, an `$E001` gets the first expiry at M2 cycle 1018,
        // counting the first cycle as 1.
        let mut m = power_on();
        m.cpu_write(0xE000, 0);
        m.cpu_write(0xE001, 0);
        let first = (1..=2000u32).find(|_| {
            m.notify_cpu_cycle();
            m.irq_pending()
        });
        assert_eq!(first, Some(1018), "power-on expiry, F-088");
    }

    fn select_write(m: &mut Rambo1, reg: u8, value: u8) {
        m.cpu_write(0x8000, reg);
        m.cpu_write(0x8001, value);
    }

    /// `n` M2 falls with A12 at its current level.
    fn falls(m: &mut Rambo1, n: usize) {
        for _ in 0..n {
            m.notify_cpu_cycle();
        }
    }

    /// One A12 pulse as the teaguecl ROMs make it: A12 low for `low` M2
    /// falls, then high for one fall (the fall that can clock the counter),
    /// then low again.
    fn pulse(m: &mut Rambo1, low: usize) {
        m.notify_a12(false);
        falls(m, low);
        m.notify_a12(true);
        falls(m, 1);
        m.notify_a12(false);
    }

    /// A12 filter (F-022, F-084; `g5_a12_irq` tests 4 and 5): a rise clocks
    /// the counter only after 16 consecutive M2 falls with A12 low; 15 are
    /// not enough, and the filter counts falls, not time.
    /// The pulse number (1-based) on which /IRQ first asserts, within
    /// `max` pulses of `low` low falls each; 0 if none.
    fn first_irq_pulse(m: &mut Rambo1, low: usize, max: usize) -> usize {
        for n in 1..=max {
            pulse(m, low);
            // Two more falls with A12 low: the /IRQ decision may follow the
            // clocking fall by one (F-050), and neither fall can clock.
            falls(m, 2);
            if m.irq_pending() {
                return n;
            }
        }
        0
    }

    /// `$C001` marks a full filter "17" (F-052, F-055; `g5_a12_irq` tests 1,
    /// 2 and 7): with A12 low for 16 or more falls when `$C001` is written,
    /// the first pulse after it is swallowed and the first interrupt is on
    /// pulse L+2; with the filter not full, the first pulse counts and it is
    /// on pulse L+1.
    #[test]
    fn c001_with_a_full_filter_swallows_the_first_pulse() {
        for latch in [0u8, 1, 2, 3, 8] {
            let mut m = fresh();
            m.cpu_write(0xC000, latch);
            m.notify_a12(false);
            falls(&mut m, 40); // filter full
            m.cpu_write(0xC001, 0);
            m.cpu_write(0xE001, 0);
            let n = first_irq_pulse(&mut m, 20, 40);
            assert_eq!(n, usize::from(latch) + 2, "full filter, L = {latch}");

            let mut m = fresh();
            m.cpu_write(0xC000, latch);
            m.notify_a12(true);
            falls(&mut m, 1);
            m.notify_a12(false);
            falls(&mut m, 4); // A12 fell 4 falls before the write: not full
            m.cpu_write(0xC001, 0);
            m.cpu_write(0xE001, 0);
            // The first pulse completes the filter (4 + 16 low falls).
            let n = first_irq_pulse(&mut m, 16, 40);
            assert_eq!(n, usize::from(latch) + 1, "filter not full, L = {latch}");
        }
    }

    #[test]
    fn a12_rise_needs_16_low_m2_falls() {
        let mut m = fresh();
        m.cpu_write(0xC000, 5);
        m.cpu_write(0xC001, 0);
        pulse(&mut m, 20); // reload: counter = 5
        assert_eq!(m.irq_counter, 5);
        pulse(&mut m, 15); // too short: no clock
        assert_eq!(m.irq_counter, 5, "15 low falls must not count");
        pulse(&mut m, 13);
        assert_eq!(m.irq_counter, 5, "13 low falls must not count");
        pulse(&mut m, 16); // exactly 16: counts
        assert_eq!(m.irq_counter, 4, "16 low falls count");
        // A high level that never meets a fall is invisible (F-081): a
        // glitch in the middle of a 16-fall low run neither clocks nor
        // empties the filter, so 8 + 8 falls still count as 16.
        m.notify_a12(false);
        falls(&mut m, 8);
        m.notify_a12(true);
        m.notify_a12(false);
        assert_eq!(m.irq_counter, 4, "the glitch did not clock");
        pulse(&mut m, 8);
        assert_eq!(m.irq_counter, 3, "8 + 8 low falls across the glitch count");
    }

    #[test]
    fn prg_three_switchable_plus_fixed_last() {
        let mut m = fresh();
        // mode 0: R6@$8000, R7@$A000, RF@$C000, last@$E000.
        select_write(&mut m, 6, 3); // R6 = 3
        select_write(&mut m, 7, 5); // R7 = 5
        select_write(&mut m, 0x0F, 9); // RF = 9
        assert_eq!(m.cpu_read(0x8000), 3);
        assert_eq!(m.cpu_read(0xA000), 5);
        assert_eq!(m.cpu_read(0xC000), 9);
        assert_eq!(m.cpu_read(0xE000), 31); // last of 32 banks
    }

    /// R6, R7 and RF are 5 bits wide and `$E000` is bank `$1F` (F-010;
    /// `g2_banking` tests 3 and 4); R8 and R9 accept writes while K = 0,
    /// keep them, and act once K = 1, with all 8 bits (`g2_banking` tests 8
    /// and 10).
    #[test]
    fn prg_banks_are_5_bits_and_r8_r9_keep_their_values() {
        // A 512 KiB image: more than the chip's five PRG lines can address.
        let mut m = Rambo1::new(synth_prg(64), synth_chr(256), Mirroring::Vertical).unwrap();
        m.cpu_write(0xE000, 0);
        select_write(&mut m, 6, 0x20 + 3);
        select_write(&mut m, 7, 0x40 + 5);
        select_write(&mut m, 0x0F, 0x80 + 9);
        assert_eq!(m.cpu_read(0x8000), 3, "R6 bit 5 does not reach the ROM");
        assert_eq!(m.cpu_read(0xA000), 5, "R7 bit 6 does not reach the ROM");
        assert_eq!(m.cpu_read(0xC000), 9, "RF bit 7 does not reach the ROM");
        assert_eq!(m.cpu_read(0xE000), 0x1F, "$E000 is bank $1F");
        // R8/R9 written with K = 0 (bank select bit 5 clear).
        select_write(&mut m, 8, 0xC1);
        select_write(&mut m, 9, 0xC3);
        assert_eq!(m.ppu_read(0x0400), 1, "K = 0: $0400 is R0's odd half");
        m.cpu_write(0x8000, 0x20); // K = 1, no $8001 write
        assert_eq!(m.ppu_read(0x0400), 0xC1, "R8 kept, all 8 bits");
        assert_eq!(m.ppu_read(0x0C00), 0xC3, "R9 kept, all 8 bits");
    }

    /// `$A001` (and its aliases through `$BFFF`) has no visible effect:
    /// no PRG-RAM protect, no mirroring, no bank (F-042, F-053; teaguecl
    /// `docs/emulator_guide.md` 4A.2; `g2_banking` test 14).
    #[test]
    fn a001_does_nothing() {
        let mut m = fresh();
        select_write(&mut m, 6, 3);
        select_write(&mut m, 2, 7);
        m.cpu_write(0xA000, 1); // horizontal
        for v in [0x00u8, 0x01, 0x80, 0xC0, 0xFF] {
            for addr in [0xA001u16, 0xA003, 0xBFFF] {
                m.cpu_write(addr, v);
                assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
                assert_eq!(m.cpu_read(0x8000), 3);
                assert_eq!(m.ppu_read(0x1000), 7);
            }
        }
    }

    /// The first clock after `$C001` loads the latch unchanged: no "OR 1"
    /// reload kick for an even latch (teaguecl `docs/emulator_guide.md` 2.2,
    /// F-038; the first expiry is linear in L, `g4_cpu_irq` test 2 and
    /// `g5_a12_irq` test 1).
    #[test]
    fn first_clock_loads_the_latch_unchanged() {
        for latch in [2u8, 4, 0x10, 0xFE] {
            let mut m = fresh();
            m.cpu_write(0xC000, latch);
            m.notify_a12(false);
            falls(&mut m, 40);
            m.cpu_write(0xC001, 0);
            pulse(&mut m, 20); // swallowed
            pulse(&mut m, 20); // the first clock: reload
            assert_eq!(m.irq_counter, latch, "A12 mode, L = {latch:#04x}");
            let mut m = fresh();
            m.cpu_write(0xC000, latch);
            m.cpu_write(0xC001, 1);
            falls(&mut m, 6); // t = 0..=5: the first clock at t = 5
            assert_eq!(m.irq_counter, latch, "CPU mode, L = {latch:#04x}");
        }
    }

    #[test]
    fn prg_mode_swaps_r6_and_rf() {
        let mut m = fresh();
        select_write(&mut m, 6, 3);
        select_write(&mut m, 0x0F, 9);
        // mode 1: RF@$8000, R6@$C000.
        m.cpu_write(0x8000, 0x40 | 0); // select R0 but set prg_mode bit
        assert_eq!(m.cpu_read(0x8000), 9); // RF
        assert_eq!(m.cpu_read(0xC000), 3); // R6
    }

    #[test]
    fn chr_2k_mode_forces_even_banks() {
        let mut m = fresh();
        select_write(&mut m, 0, 4); // R0 = 4 -> 2 KiB @ $0000
        assert_eq!(m.ppu_read(0x0000), 4);
        assert_eq!(m.ppu_read(0x0400), 5); // even-forced second 1 KiB
        select_write(&mut m, 2, 9); // R2 = 1 KiB @ $1000
        assert_eq!(m.ppu_read(0x1000), 9);
    }

    #[test]
    fn chr_1k_mode_uses_r8_r9() {
        let mut m = fresh();
        // Enable K (bit 5) and set R0/R8/R1/R9.
        m.cpu_write(0x8000, 0x20 | 0); // select R0, K=1
        m.cpu_write(0x8001, 10);
        m.cpu_write(0x8000, 0x20 | 8); // select R8, K=1
        m.cpu_write(0x8001, 11);
        assert_eq!(m.ppu_read(0x0000), 10); // R0 1 KiB
        assert_eq!(m.ppu_read(0x0400), 11); // R8 1 KiB
    }

    #[test]
    fn chr_a12_inversion_swaps_halves() {
        let mut m = fresh();
        select_write(&mut m, 0, 4); // R0 (2 KiB)
        select_write(&mut m, 2, 9); // R2 (1 KiB)
        // Without inversion: R0 @ $0000, R2 @ $1000.
        assert_eq!(m.ppu_read(0x0000), 4);
        assert_eq!(m.ppu_read(0x1000), 9);
        // With inversion (bit 7): R2 region moves to $0000, R0 to $1000.
        m.cpu_write(0x8000, 0x80 | 0);
        assert_eq!(m.ppu_read(0x0000), 9); // R2 now @ $0000
        assert_eq!(m.ppu_read(0x1000), 4); // R0 now @ $1000
    }

    #[test]
    fn scanline_irq_decrements_and_asserts() {
        let mut m = fresh();
        m.cpu_write(0xC000, 3); // latch = 3
        m.cpu_write(0xC001, 0); // scanline mode (bit 0 = 0), reload pending
        m.cpu_write(0xE001, 0); // enable
        for _ in 0..5 {
            pulse(&mut m, 20);
        }
        // Pulse 1 reloads 3 (the filter was not full at `$C001`); pulses
        // 2-4 count 2, 1, 0, and pulse 4's expiry asserts /IRQ at the next
        // fall, inside pulse 5's low stretch.
        assert!(m.irq_pending());
    }

    /// A12 mode: /IRQ falls at the second M2 fall after the A12 rise, one
    /// fall after the clocking fall, and only if the interrupt is enabled at
    /// that fall (F-050, F-065, F-074; teaguecl `docs/emulator_guide.md` 2.2
    /// and 3.7). An `$E001` in the clocking cycle or the next is in time, an
    /// `$E000` in either prevents it, and an expiry while disabled is lost.
    #[test]
    fn a12_irq_asserts_one_fall_after_the_clocking_fall() {
        let setup = || {
            let mut m = fresh();
            m.cpu_write(0xC000, 0);
            m.notify_a12(false);
            falls(&mut m, 40);
            m.cpu_write(0xC001, 0);
            pulse(&mut m, 20); // swallowed
            m.notify_a12(false);
            falls(&mut m, 20);
            m
        };
        // Enabled early: not on the clocking fall, on the next one.
        let mut m = setup();
        m.cpu_write(0xE001, 0);
        m.notify_a12(true);
        falls(&mut m, 1); // the clocking fall: reload to 0, expiry
        assert!(!m.irq_pending(), "not at the clocking fall");
        falls(&mut m, 1);
        assert!(m.irq_pending(), "at the next fall");
        // $E001 written after the clocking fall is still in time.
        let mut m = setup();
        m.notify_a12(true);
        falls(&mut m, 1);
        m.cpu_write(0xE001, 0);
        falls(&mut m, 1);
        assert!(m.irq_pending(), "$E001 in the cycle after the clock");
        // $E000 written after the clocking fall prevents it, for good.
        let mut m = setup();
        m.cpu_write(0xE001, 0);
        m.notify_a12(true);
        falls(&mut m, 1);
        m.cpu_write(0xE000, 0);
        falls(&mut m, 1);
        m.cpu_write(0xE001, 0);
        falls(&mut m, 4);
        assert!(!m.irq_pending(), "an expiry while disabled is lost");
    }

    /// Latch 0 gives one expiry per `$C001` (F-075, F-093; `g5_a12_irq`
    /// tests 11 and 12, `g4_cpu_irq` test 14, `g6_raster` INFO 0B "01"): the
    /// reload that follows `$C001` expires when it loads 0, but the automatic
    /// reload at zero never expires. Latch 1 is the control: every 2nd
    /// pulse.
    ///
    /// This replaces the v2.9.8 rule that a reload landing on 0 always
    /// asserts (CHANGELOG, "raises its IRQ when a reload lands on 0"), which
    /// followed the NESdev page and gave an interrupt on every clock.
    /// *Skull & Crossbones*, the game that change was for, writes `$C000` =
    /// 0, `$C001` and `$E001` every vblank, so it still gets its interrupt:
    /// the one the post-`$C001` reload produces.
    #[test]
    fn latch_0_expires_once_per_c001() {
        let count = |latch: u8| {
            let mut m = fresh();
            m.cpu_write(0xC000, latch);
            m.notify_a12(false);
            falls(&mut m, 40);
            m.cpu_write(0xC001, 0);
            m.cpu_write(0xE001, 0);
            let mut taken = 0;
            for _ in 0..12 {
                pulse(&mut m, 20);
                falls(&mut m, 2);
                if m.irq_pending() {
                    taken += 1;
                    m.cpu_write(0xE000, 0);
                    m.cpu_write(0xE001, 0);
                }
            }
            taken
        };
        assert_eq!(count(0), 1, "latch 0: one expiry per $C001");
        assert_eq!(count(1), 5, "latch 1: pulses 3, 5, 7, 9, 11");
        // CPU-cycle mode: one expiry, no repeat every 4 cycles.
        let mut m = fresh();
        m.cpu_write(0xC000, 0);
        m.cpu_write(0xC001, 1);
        m.cpu_write(0xE001, 0);
        let mut taken = 0;
        for _ in 0..400 {
            falls(&mut m, 1);
            if m.irq_pending() {
                taken += 1;
                m.cpu_write(0xE000, 0);
                m.cpu_write(0xE001, 0);
            }
        }
        assert_eq!(taken, 1, "CPU mode, latch 0: one expiry per $C001");
        // A nonzero latch written later resumes counting (F-092, F-094).
        m.cpu_write(0xC000, 2);
        falls(&mut m, 40);
        assert!(m.irq_pending(), "latch 2 written later resumes expiries");
    }

    /// The fall (t = 0 for the `$C001` write cycle's own fall) at which
    /// /IRQ first asserts in CPU-cycle mode; `before(m, t)` runs before the
    /// writes-then-fall of cycle t. `None` if not within `max` falls.
    fn cpu_irq_fall(
        m: &mut Rambo1,
        max: u32,
        mut before: impl FnMut(&mut Rambo1, u32),
    ) -> Option<u32> {
        for t in 0..max {
            before(m, t);
            m.notify_cpu_cycle();
            if m.irq_pending() {
                return Some(t);
            }
        }
        None
    }

    /// CPU-cycle mode (F-018, F-019, F-028, F-058; `g4_cpu_irq` tests 2, 4
    /// and 10): with t counting M2 falls after the `$C001` write cycle, the
    /// first /IRQ assertion is at t = 4(L+1)+2 for every L (0 and 1
    /// included), A12 is ignored, and for a nonzero latch the next comes
    /// 4(L+1) later.
    #[test]
    fn cpu_mode_first_expiry_is_4_l_plus_1_plus_2() {
        for latch in [0u8, 1, 2, 4, 16, 255] {
            let mut m = fresh();
            m.cpu_write(0xC000, latch);
            m.cpu_write(0xE001, 0);
            m.cpu_write(0xC001, 1);
            let t = cpu_irq_fall(&mut m, 2000, |m, t| m.notify_a12(t % 2 == 0));
            assert_eq!(t, Some(4 * (u32::from(latch) + 1) + 2), "L = {latch}");
        }
        // Period 4(L+1) for L = 8.
        let mut m = fresh();
        m.cpu_write(0xC000, 8);
        m.cpu_write(0xE001, 0);
        m.cpu_write(0xC001, 1);
        assert_eq!(cpu_irq_fall(&mut m, 200, |_, _| {}), Some(38));
        m.cpu_write(0xE000, 0);
        m.cpu_write(0xE001, 0);
        assert_eq!(cpu_irq_fall(&mut m, 200, |_, _| {}), Some(35), "36 later");
    }

    /// The latch is read at the first clock, 5 cycles after `$C001`
    /// (`g4_cpu_irq` test 8), and an `$E001`/`$E000` written in the
    /// cycle of the /IRQ assertion fall counts (tests 11 and 12; F-071,
    /// F-072).
    #[test]
    fn cpu_mode_latch_at_cycle_5_and_enable_in_the_expiry_cycle() {
        // $C000 = 1 written in cycle 4 or 5 (before fall 4 or 5) is taken by
        // the first clock at t = 5: 4*2+2 = 10. Written in cycle 6 it is
        // not: L = 4 gives 22. The boundary is between 5 and 6.
        for (w, expect) in [(4u32, 10u32), (5, 10), (6, 22)] {
            let mut m = fresh();
            m.cpu_write(0xC000, 4);
            m.cpu_write(0xE001, 0);
            m.cpu_write(0xC001, 1);
            let t = cpu_irq_fall(&mut m, 200, |m, t| {
                if t == w {
                    m.cpu_write(0xC000, 1);
                }
            });
            assert_eq!(t, Some(expect), "$C000 in cycle {w}");
        }
        // L = 4, expiry at 22. $E001 in cycle 22: taken then. In cycle 23:
        // lost, next expiry 20 later.
        for (w, expect) in [(22u32, 22u32), (23, 42)] {
            let mut m = fresh();
            m.cpu_write(0xC000, 4);
            m.cpu_write(0xC001, 1);
            let t = cpu_irq_fall(&mut m, 200, |m, t| {
                if t == w {
                    m.cpu_write(0xE001, 0);
                }
            });
            assert_eq!(t, Some(expect), "$E001 in cycle {w}");
        }
        // $E000 in cycle 22 prevents the expiry.
        let mut m = fresh();
        m.cpu_write(0xC000, 4);
        m.cpu_write(0xE001, 0);
        m.cpu_write(0xC001, 1);
        let t = cpu_irq_fall(&mut m, 30, |m, t| {
            if t == 22 {
                m.cpu_write(0xE000, 0);
            }
        });
        assert_eq!(t, None, "$E000 in the expiry cycle");
    }

    /// F-087 (`g4_cpu_irq` test 13): an A12-to-CPU `$C001` while the A12
    /// filter is below 16 gives the first expiry at 4(L+1)-2; with the
    /// filter full, and for a CPU-to-CPU rewrite, it is 4(L+1)+2.
    #[test]
    fn a12_to_cpu_switch_with_the_filter_low_expires_early() {
        let run = |a12_recent: bool, from_cpu: bool| {
            let mut m = fresh();
            m.cpu_write(0xC000, 2);
            m.cpu_write(0xC001, u8::from(from_cpu));
            m.notify_a12(false);
            falls(&mut m, 40);
            if a12_recent {
                m.notify_a12(true);
                falls(&mut m, 1);
                m.notify_a12(false);
                falls(&mut m, 4); // A12 fell 4 falls before the write
            }
            m.cpu_write(0xE001, 0);
            m.cpu_write(0xC001, 1);
            cpu_irq_fall(&mut m, 100, |_, _| {})
        };
        assert_eq!(run(true, false), Some(10), "filter low: 4(L+1)-2");
        assert_eq!(run(false, false), Some(14), "filter full: 4(L+1)+2");
        assert_eq!(run(true, true), Some(14), "CPU to CPU is never early");
        // The swallow state (17) counts as full: a second `$C001` in A12
        // mode leaves it at 17, and the switch that follows is not early.
        let mut m = fresh();
        m.cpu_write(0xC000, 2);
        m.notify_a12(false);
        falls(&mut m, 40);
        m.cpu_write(0xC001, 0);
        assert_eq!(m.a12_filter, A12_FILTER_SWALLOW);
        m.cpu_write(0xE001, 0);
        m.cpu_write(0xC001, 1);
        assert_eq!(
            cpu_irq_fall(&mut m, 100, |_, _| {}),
            Some(14),
            "17 is not early"
        );
    }

    /// The latch for the next interval is read 3 falls after a /IRQ
    /// assertion fall (F-091, F-092; `g4_cpu_irq` test 15): L = 9, the
    /// first assertion fall (t = 42) lost while disabled, `$C000` = 1 in
    /// cycle W. W <= 45 gives the next /IRQ at 50; W >= 46 keeps L = 9 and
    /// gives 82.
    #[test]
    fn cpu_mode_latch_read_three_cycles_after_an_expiry() {
        for (w, expect) in [(44u32, 50u32), (45, 50), (46, 82), (47, 82)] {
            let mut m = fresh();
            m.cpu_write(0xC000, 9);
            m.cpu_write(0xC001, 1);
            let t = cpu_irq_fall(&mut m, 200, |m, t| {
                if t == w {
                    m.cpu_write(0xC000, 1);
                }
                if t == 48 {
                    m.cpu_write(0xE001, 0);
                }
            });
            assert_eq!(t, Some(expect), "$C000 in cycle {w}");
        }
    }

    #[test]
    fn e000_acks_and_disables() {
        let mut m = fresh();
        m.irq_pending = true;
        m.cpu_write(0xE000, 0);
        assert!(!m.irq_pending());
        assert!(!m.irq_enabled);
    }

    /// A version-1 state (v3.7.3 layout: thirteen one-byte scalars, then
    /// the u64 `a12_low_cycle` and `cpu_cycle`) still loads, with its
    /// registers intact and the new IRQ fields derived; an unknown version
    /// is refused.
    #[test]
    fn save_state_v1_still_loads() {
        let src = fresh();
        let mut v1 = vec![1u8];
        let mut regs = [0u8; 16];
        regs[6] = 3;
        regs[Rambo1::RF] = 9;
        v1.extend_from_slice(&regs);
        v1.extend_from_slice(&[
            0x0F, // bank_select
            0,    // prg_mode
            0,    // chr_mode
            1,    // chr_1k_mode
            1,    // mirroring: Vertical
            0x42, // latch
            7,    // counter
            0,    // reload pending
            1,    // enabled
            0,    // pending
            1,    // cpu mode
            2,    // prescaler: 2 of 4 counted
            0,    // last_a12
        ]);
        v1.extend_from_slice(&123u64.to_le_bytes());
        v1.extend_from_slice(&456u64.to_le_bytes());
        v1.extend_from_slice(&src.vram);
        let mut m = fresh();
        m.load_state(&v1).unwrap();
        assert_eq!(m.cpu_read(0x8000), 3);
        assert_eq!(m.cpu_read(0xC000), 9);
        assert_eq!(m.irq_latch, 0x42);
        assert_eq!(m.irq_counter, 7);
        assert!(m.irq_cpu_mode && m.irq_enabled);
        assert_eq!(m.irq_cpu_countdown, 2);
        assert_eq!(m.a12_filter, 16, "A12 low for 333 cycles: full");
        assert!(!m.irq_expire_pending);
        // A12 low for only 2 cycles when saved: the filter is 2, not full.
        let stamps = v1.len() - src.vram.len() - 16;
        v1[stamps..stamps + 8].copy_from_slice(&454u64.to_le_bytes());
        let mut m2 = fresh();
        m2.load_state(&v1).unwrap();
        assert_eq!(m2.a12_filter, 2);
        // A12 high when saved: the filter is empty.
        let a12_at = stamps - 1;
        v1[a12_at] = 1;
        let mut m3 = fresh();
        m3.load_state(&v1).unwrap();
        assert!(m3.a12_level);
        assert_eq!(m3.a12_filter, 0);
        // A v1 prescaler outside 0..=3 is refused.
        let mut bad_v1 = v1.clone();
        bad_v1[a12_at - 1] = 4;
        assert!(matches!(
            m3.load_state(&bad_v1),
            Err(MapperError::Invalid(_))
        ));
        // A corrupt v2 countdown, filter or mirroring is refused, not
        // coerced, and leaves the mapper's state untouched.
        let good = m.save_state();
        for (off, val) in [
            (1 + 16 + 12, 0u8),
            (1 + 16 + 12, 7),
            (1 + 16 + 14, 18),
            (1 + 16 + 4, 9),
            (1 + 16, 0x10),
            (1 + 16 + 10, 1), // an expiry pending while the counter is 7
        ] {
            let mut bad = good.clone();
            bad[off] = val;
            // The target holds a different state, so a field written before
            // the refusal would show in its save_state().
            let mut other = fresh();
            select_write(&mut other, 7, 0x11);
            other.cpu_write(0xC000, 0x77);
            other.ppu_write(0x2000, 0xEE);
            let before = other.save_state();
            assert_ne!(before, good);
            assert!(matches!(
                other.load_state(&bad),
                Err(MapperError::Invalid(_))
            ));
            assert_eq!(other.save_state(), before, "a refused blob changes nothing");
        }
        let mut bad = m.save_state();
        bad[0] = 3;
        assert!(matches!(
            m.load_state(&bad),
            Err(MapperError::UnsupportedVersion(3))
        ));
    }

    /// The console's reset button does not reset the chip (F-061;
    /// teaguecl `docs/emulator_guide.md` 1.3): `Mapper::reset` leaves the
    /// banks, mirroring and IRQ state exactly as they were.
    #[test]
    fn reset_leaves_the_chip_alone() {
        let mut m = fresh();
        select_write(&mut m, 6, 3);
        m.cpu_write(0xA000, 1);
        m.cpu_write(0xC000, 9);
        m.cpu_write(0xC001, 1);
        m.cpu_write(0xE001, 0);
        falls(&mut m, 7);
        let before = m.save_state();
        Mapper::reset(&mut m);
        assert_eq!(m.save_state(), before, "reset changed the mapper");
    }

    /// A CHR-RAM board's state carries the CHR RAM after the CIRAM.
    #[test]
    fn save_state_round_trips_chr_ram() {
        let mut m = Rambo1::new(synth_prg(16), Box::new([]), Mirroring::Vertical).unwrap();
        m.cpu_write(0xE000, 0);
        m.ppu_write(0x0123, 0xA5);
        m.ppu_write(0x2000, 0x5A);
        let blob = m.save_state();
        let mut m2 = Rambo1::new(synth_prg(16), Box::new([]), Mirroring::Vertical).unwrap();
        m2.load_state(&blob).unwrap();
        assert_eq!(m2.ppu_read(0x0123), 0xA5);
        assert_eq!(m2.ppu_read(0x2000), 0x5A);
        assert_eq!(m2.save_state(), blob);
    }

    #[test]
    fn save_state_round_trip() {
        let mut m = fresh();
        select_write(&mut m, 6, 3);
        select_write(&mut m, 0x0F, 9);
        m.cpu_write(0xC000, 0x42);
        m.cpu_write(0xC001, 1); // cpu mode
        m.cpu_write(0xE001, 0);
        m.ppu_write(0x2000, 0x77);
        let blob = m.save_state();
        let mut m2 = fresh();
        m2.load_state(&blob).unwrap();
        assert_eq!(m.cpu_read(0x8000), m2.cpu_read(0x8000));
        assert_eq!(m.cpu_read(0xC000), m2.cpu_read(0xC000));
        assert_eq!(m.irq_cpu_mode, m2.irq_cpu_mode);
        assert_eq!(m.ppu_read(0x2000), m2.ppu_read(0x2000));
        // The version-2 IRQ fields survive mid-interval.
        let mut m = fresh();
        m.cpu_write(0xC000, 0);
        m.cpu_write(0xE001, 0);
        m.cpu_write(0xC001, 1);
        falls(&mut m, 6); // t = 5: the reload to 0 expired, /IRQ next fall
        m.notify_a12(true);
        let mut m2 = fresh();
        m2.load_state(&m.save_state()).unwrap();
        assert!(m2.irq_expire_pending);
        assert_eq!(m2.irq_cpu_countdown, m.irq_cpu_countdown);
        assert_eq!(m2.a12_filter, m.a12_filter);
        assert!(m2.a12_level);
        falls(&mut m2, 1);
        assert!(m2.irq_pending());
    }

    // --- Mapper 158 (Tengen 800037) ------------------------------------

    /// A mapper 158 image through `crate::parse`, so the dispatch arm is
    /// under test: 128 KiB PRG, 128 KiB CHR, header says horizontal.
    fn m158() -> Box<dyn Mapper> {
        let mut v = vec![0u8; 16];
        v[0..4].copy_from_slice(b"NES\x1A");
        v[4] = 8;
        v[5] = 16;
        v[6] = 0xE0; // mapper low nibble 0xE, horizontal
        v[7] = 0x90; // mapper high nibble 0x9 -> 0x9E = 158
        v.extend_from_slice(&synth_prg(16));
        v.extend_from_slice(&synth_chr(128));
        crate::parse(&v)
            .unwrap_or_else(|e| panic!("mapper 158 must parse: {e:?}"))
            .1
    }

    /// The CIRAM page (0 or 1) nametable `n` resolves to.
    fn page(m: &dyn Mapper, n: u16) -> u16 {
        m.nametable_address(0x2000 + n * 0x400 + 0x15) >> 10
    }

    fn sel(m: &mut dyn Mapper, reg: u8, value: u8) {
        m.cpu_write(0x8000, reg);
        m.cpu_write(0x8001, value);
    }

    #[test]
    fn m158_nametables_follow_bit7_of_the_0000_half_banks_in_2k_mode() {
        let mut m = m158();
        assert_eq!(m.current_mirroring(), Mirroring::MapperControlled);
        sel(m.as_mut(), 0, 0x80); // R0: CHR A17 = 1 for slots 0-1
        sel(m.as_mut(), 1, 0x02); // R1: CHR A17 = 0 for slots 2-3
        let pages: Vec<u16> = (0..4).map(|n| page(m.as_ref(), n)).collect();
        assert_eq!(pages, [1, 1, 0, 0], "2 KiB R0/R1 drive two tables each");
        // The local offset survives.
        assert_eq!(m.nametable_address(0x2015) & 0x3FF, 0x15);
        // $A000 is not connected on this board.
        m.cpu_write(0xA000, 0x01);
        m.cpu_write(0xA000, 0x00);
        let again: Vec<u16> = (0..4).map(|n| page(m.as_ref(), n)).collect();
        assert_eq!(again, [1, 1, 0, 0], "$A000 ignored");
    }

    #[test]
    fn m158_full_1k_mode_uses_r0_r8_r1_r9() {
        let mut m = m158();
        // K=1 (bit 5): slots 0-3 = R0, R8, R1, R9.
        m.cpu_write(0x8000, 0x20 | 8);
        m.cpu_write(0x8001, 0x80); // R8
        m.cpu_write(0x8000, 0x20 | 9);
        m.cpu_write(0x8001, 0x00); // R9
        m.cpu_write(0x8000, 0x20);
        m.cpu_write(0x8001, 0x00); // R0
        m.cpu_write(0x8000, 0x20 | 1);
        m.cpu_write(0x8001, 0x81); // R1
        let pages: Vec<u16> = (0..4).map(|n| page(m.as_ref(), n)).collect();
        assert_eq!(pages, [0, 1, 1, 0]);
    }

    #[test]
    fn m158_a12_inversion_moves_the_source_to_r2_r5() {
        let mut m = m158();
        // C=1 (bit 7): $0000-$0FFF is R2..R5.
        for (r, v) in [(2u8, 0x80u8), (3, 0x00), (4, 0x80), (5, 0x00)] {
            m.cpu_write(0x8000, 0x80 | r);
            m.cpu_write(0x8001, v);
        }
        let pages: Vec<u16> = (0..4).map(|n| page(m.as_ref(), n)).collect();
        assert_eq!(pages, [1, 0, 1, 0]);
    }

    #[test]
    fn m158_state_round_trips_and_mapper_64_keeps_its_register() {
        let mut a = m158();
        sel(a.as_mut(), 0, 0x80);
        a.ppu_write(0x2000, 0x5A);
        let blob = a.save_state();
        let mut b = m158();
        b.load_state(&blob).unwrap();
        assert_eq!(b.save_state(), blob);
        assert_eq!(b.ppu_read(0x2000), 0x5A);
        assert_eq!(page(b.as_ref(), 0), 1);
        // Mapper 64 is untouched: $A000 still sets H/V.
        let mut m = fresh();
        m.cpu_write(0xA000, 0x01);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
    }
}
