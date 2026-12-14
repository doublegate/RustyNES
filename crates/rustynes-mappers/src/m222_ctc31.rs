// SPDX-License-Identifier: GPL-3.0-or-later
//
// Behaviour source: the specification for this board is behavioural prose recorded in
// Unko (MIT), `docs/mapper-audit.md` — six local mapper-222 images checked by rendering in
// Unko (see the lineage note below: the prose describes Unko's implementation, not hardware).
// For this module the contributor read no Unko source, consulted no emulator source and no
// HDL, and copied no code; this module is independent Rust written from that prose. Recorded under
// docs/originality-and-provenance.md Section 3 (behavioural oracles, no code derived) and
// NOTICE, not Section 1, because no code is derived.
// Lineage (maintainer decision, 2026-12-09): Unko's audit describes Unko's own implementation of
// this board, checked by rendering in Unko, not a measurement of hardware; Unko's documentation
// states its boards were added against the RustyNES and Mesen2 references, so this
// specification's lineage may include reference-emulator source. Disclosed, not filed under
// Section 1: no code was copied. See docs/originality-and-provenance.md Section 3.
//! CTC-31 / *Dragon Ninja* (iNES mapper 222), `BestEffort`.
//!
//! # Where this specification comes from
//!
//! The `NESdev` page for mapper 222 carries no register table of its own; its
//! only named source is FCEUX's implementation, which the project's reference
//! firewall forbids reading. The behaviour comes instead from **prose in the
//! Unko project's** docs/mapper-audit.md (MIT, by this contribution's
//! author). That prose describes Unko's own implementation of the board,
//! checked by rendering six local images in Unko; it is not a measurement of
//! hardware, and because Unko states its boards were added against the
//! `RustyNES` and Mesen2 references, **its lineage may include reference-emulator
//! source** (the maintainer's 2026-12-09 decision, recorded in the header above,
//! in docs/originality-and-provenance.md Section 3 and in NOTICE). For this
//! module the contributor read no Unko source, no emulator source and no HDL,
//! and copied no code; it is independent Rust written from this sentence:
//!
//! > eight 1 KiB CHR banks (`$B000-$E002`), two switchable 8 KiB PRG banks
//! > (`$8000`/`$A000`) with the last 16 KiB fixed, mirroring at `$9000`, and
//! > an A12-rise IRQ that counts rendered scanlines and fires after 240
//! > (`$F000` reload). 6/6 images load and render at 600 frames, including the
//! > Dragon Ninja title screen.
//!
//! Below, "the prose" means that sentence, with the lineage caveat above. It
//! is a behavioural specification, not a code listing: it names eight
//! CHR registers, two PRG registers, one mirroring register, one IRQ reload
//! register and the IRQ's cadence, and nothing else. Everything below follows
//! from it plus the board's obvious shape.
//!
//! # Register map
//!
//! Each register answers across a whole 4 KiB page unless noted:
//!
//! ```text
//!   $8000-$8FFF  [PPPP PPPP]  8 KiB PRG bank into $8000-$9FFF
//!   $9000-$9FFF  [...... M]   M = 0 Vertical, 1 Horizontal (other bits ignored)
//!   $A000-$AFFF  [PPPP PPPP]  8 KiB PRG bank into $A000-$BFFF
//!   $B000-$EFFF  [CCCC CCCC]  eight 1 KiB CHR banks, even addresses only:
//!                             $B000/$B002 -> CHR slots 0/1, $C000/$C002 ->
//!                             2/3, $D000/$D002 -> 4/5, $E000/$E002 -> 6/7
//!                             (A12-A13 pick the pair, A1 the member)
//!   $F000-$FFFF  [RRRR RRRR]  IRQ reload value; also reloads the counter
//! ```
//!
//! `$C000-$FFFF` is never switchable: it is the image's last 16 KiB. The CHR
//! decode is A12-A13 (which 4 KiB page of `$B000-$EFFF`), A1 (which member of
//! the pair) and A0 (must be 0); A2-A11 are not decoded. So the eight
//! registers are the prose's `$B000`, `$B002`, `$C000`, `$C002`,
//! `$D000`, `$D002`, `$E000` and `$E002`, every other even address in
//! `$B000-$EFFF` mirrors one of them (`$B004` is `$B000`, `$B006` is `$B002`),
//! and an odd address in that range is not a register at all. The
//! prose names only the eight canonical addresses; the mirroring is the
//! model's reading of "A2-A11 not decoded", pinned by a test.
//!
//! # The IRQ
//!
//! An A12 rise is one rendered scanline. The prose says the counter
//! fires after 240 and is reloaded from `$F000`. The model says exactly that,
//! plus the one rule the six local images force (the last paragraph):
//!
//! - the counter is 8 bits, decrements once per counted A12 rise, and is
//!   loaded with 240 at power-on (the value the prose reports);
//! - reaching 0 asserts the IRQ and reloads the counter from `$F000`'s latch,
//!   so the period is the reload value (240 by default);
//! - a write to `$F000` latches the reload value, reloads the counter
//!   immediately and clears a pending IRQ;
//! - **a write of 0 to `$F000` turns the counter off**, and any non-zero
//!   write turns it back on.
//!
//! The A12 rises come through [`crate::a12_filter::A12RiseFilter`], the
//! MMC3's rise filter the other scanline-counter boards use: the PPU reports
//! eight rises per rendered line in the sprite-fetch window and only the first
//! follows a long enough low. That is what makes the count "rendered
//! scanlines" rather than "A12 transitions".
//!
//! ## Why 0 disables, settled by rendering rather than guessed
//!
//! *Dragon Ninja* writes `$F000 = 0` before it renders anything, and its boot
//! code switches CHR banks from the IRQ handler. Run with a live counter that
//! loads 0 and then counts 256 lines, the handler's bank write lands on a
//! screen the game does not expect: slots 2-3 of the pattern space are left
//! holding the wrong banks and the top of the title screen draws a character
//! chart out of them. Treating a write of 0 as "off" reproduces the oracle's
//! frame exactly (see the verification note at the end of this module). The
//! other five images are unaffected: *Super Bros. 8* arms the counter with
//! 240, which this rule leaves running.
//!
//! # Assumptions the prose does not pin
//!
//! Each is a choice this model makes, pinned by a test in this module:
//!
//! 1. **Power-on banks are 0 and 0**, and every CHR bank is 0 (the usual
//!    "registers power up cleared"). Power-on mirroring is the header's, since
//!    that is the only statement the image makes, **normalised to the two
//!    arrangements the `$9000` register can select**: Horizontal stays
//!    Horizontal and every other header value (four-screen, mapper-controlled)
//!    becomes Vertical. That is the arrangement `Mirroring::physical_bank`
//!    already gives those values on a 2 KiB board, so nothing renders
//!    differently; it only makes `current_mirroring()` report what the
//!    nametables actually do, and makes the one-bit save-state encoding exact
//!    (a save and load can no longer turn a reported `FourScreen` into
//!    `Vertical`). Mappers 32 and 66 report the header verbatim instead; 66
//!    never saves mirroring and 32 has no four-screen images, whereas this
//!    board both saves it and is written by a register, so it normalises. The
//!    counter powers on enabled with a reload of 240.
//! 2. **A write to `$F000` reloads the running counter** as well as latching
//!    the value, and clears the pending IRQ. Read literally, "the counter is
//!    reloaded from `$F000`" describes a counter that is loaded *from* that
//!    register, and a split-screen game writing its next split distance there
//!    needs the load to happen then. It is also the only acknowledgement path
//!    the model has (the trait's `irq_acknowledge` is a test affordance; the
//!    bus never calls it), so a handler that writes `$F000` both re-arms and
//!    acknowledges in one store.
//! 3. **Zero means off** (see above): the prose names no enable, and
//!    this rule is what the six images require.
//! 4. **Rendering off counts nothing.** A12 only moves on pattern fetches, so
//!    a forced-blank or rendering-disabled line produces no rise and the
//!    counter stands still. That is the same edge the prose's "rendered
//!    scanlines" names.
//! 5. **Bank numbers are the register's whole byte, wrapped modulo the image's
//!    bank count.** The prose gives no register width; the whole byte is
//!    the smallest assumption that reaches the 256-bank (256 KiB) CHR image
//!    the six local dumps include, and wrapping means a write can never
//!    index out of bounds on the `no_std` chip stack. The odd address beside
//!    each CHR register is not decoded: *Super Bros. 8* writes the same value
//!    to both halves, and *Dragon Ninja*'s odd halves carry values no 128-bank
//!    image can use, so nothing the six images do distinguishes a 16-bit
//!    register from an 8-bit one.
//! 6. **The two switchable PRG registers may name the fixed tail.** They are
//!    not clipped to the switchable region; a value naming the last two banks
//!    simply mirrors what `$C000-$FFFF` already shows.
//! 7. **A console RESET changes nothing on the cartridge.** The prose
//!    describes no reset behaviour, so the board takes the trait's default
//!    (`Mapper::reset` is a no-op): the PRG, CHR and mirroring registers, the
//!    IRQ reload, counter, enable and pending line all survive a RESET, as
//!    they do on almost every board without a reset-wired register. A power
//!    cycle rebuilds the mapper and returns to assumption 1's state.
//!
//! # Save states
//!
//! `load_state` refuses any blob the board could not have produced, before
//! assigning anything (the crate rule), so a refused load leaves the board
//! exactly as it was. Besides the length and version, that means: the three
//! flag bytes (mirroring, IRQ pending, IRQ enable) must be 0 or 1, and the IRQ
//! fields must satisfy the invariant the write paths keep:
//!
//! - **enabled**: reload is non-zero and `1 <= counter <= reload` (an `$F000`
//!   write loads counter = reload, a counted line decrements it, and reaching
//!   0 reloads it at once, so 0 is never held while running);
//! - **disabled**: reload and counter are both 0 and no IRQ is pending (only a
//!   write of 0 to `$F000` disables, that write clears the line, and a
//!   disabled counter never asserts it).
//!
//! A blob outside that set would, for example, run an enabled counter from 0
//! through `wrapping_sub` for 256 lines, a period no program can arm.
//!
//! # Verification against Unko's rendering
//!
//! All six local images load and render; *Dragon Ninja*'s frame 600 is
//! **byte-identical** to the frame the Unko build renders from the same dump
//! (0 of 61 440 pixels differ), as are *Super Bros. 8*'s frames 100-430. See
//! `docs/mappers.md` for the residual: past frame 434 the *Super Bros. 8*
//! attract sequence starts a raster split that the two builds place on
//! different scanlines. Recorded there beside it, as an open hypothesis with
//! no behaviour change: the prose names only `$F000`, and the model's
//! whole-page `$F000-$FFFF` alias for the reload register is a choice nothing
//! in the six images has yet been shown to confirm.
//!
//! # Why it stays `BestEffort` (v3.7.4 audit, `T-BESTEFFORT-217-BOARDS`)
//!
//! The v3.7.4 audit re-read the mapper 222 page in the refreshed local wiki
//! mirror (`nesdev_wiki/INES_Mapper_222.xhtml`). It still documents no
//! register, no IRQ behaviour and no PCB analysis; its whole technical content
//! is that the board "appears to use a VRC2 and a bunch of 7400-series logic
//! to form some kind of interrupt controller", and it says "No better
//! information than FCEUX's source is currently available". Its one other
//! pointer is a forum thread, not a specification. So the wiki cannot settle
//! the *Super Bros. 8* split or the `$F000-$FFFF` alias, and nothing in this
//! module was changed by the audit. The two local dumps were booted headless
//! for 3 000 frames with Start pulses: *Dragon Ninja* reaches its fighter
//! select, *Super Bros. 8* its world map.
//!
//! See `tier.rs` (`MapperTier::BestEffort`), `docs/adr/0011-mapper-tiering.md`
//! and `docs/mappers.md`.

use crate::a12_filter::A12RiseFilter;
use crate::cartridge::Mirroring;
use crate::mapper::{Mapper, MapperCaps, MapperDebugInfo, MapperError};
use alloc::{boxed::Box, format, vec, vec::Vec};

const PRG_BANK_8K: usize = 0x2000;
const CHR_BANK_1K: usize = 0x0400;
const NAMETABLE_SIZE: usize = 0x0400;

/// The value the prose reports: the IRQ fires after 240 rendered
/// scanlines, and this is the counter's power-on and default reload value.
const DEFAULT_RELOAD: u8 = 240;

const SAVE_STATE_VERSION: u8 = 1;

/// Resolve a PPU address to an offset in the board's 2 KiB of nametable RAM.
///
/// Total over the whole `u16` space: the logical quadrant is A10-A11
/// (`(addr >> 10) & 3`), which for `$2000-$3EFF` is exactly the
/// `(addr - $2000) / $400` quadrant (`$2000` is a multiple of `$1000`) but
/// cannot underflow for an address below `$2000`. `physical_bank` returns 0
/// or 1 for every [`Mirroring`], including a four-screen or mapper-controlled
/// header (both fold to the vertical arrangement), so the result is always
/// below `0x800`.
const fn nametable_offset(addr: u16, mirroring: Mirroring) -> usize {
    let table = ((addr >> 10) & 0x03) as u8;
    let local = (addr as usize) & (NAMETABLE_SIZE - 1);
    let physical = mirroring.physical_bank(table);
    physical * NAMETABLE_SIZE + local
}

/// *Dragon Ninja* / CTC-31 (iNES mapper 222).
pub struct Ctc31 {
    prg_rom: Box<[u8]>,
    chr: Box<[u8]>,
    chr_is_ram: bool,
    vram: Box<[u8]>,
    /// The two 8 KiB PRG bank registers (`$8000`, `$A000`).
    prg_bank: [u8; 2],
    /// The eight 1 KiB CHR bank registers (canonically `$B000`/`$B002` ...
    /// `$E000`/`$E002`; see the module's register map for the decode).
    chr_1k: [u8; 8],
    mirroring: Mirroring,
    /// `$F000`: the value the counter reloads from.
    irq_reload: u8,
    /// Rendered scanlines counted since the last reload.
    irq_counter: u8,
    irq_pending: bool,
    /// False once a program has written 0 to `$F000`.
    irq_enabled: bool,
    /// The A12 rise filter that turns the PPU's per-line rise train into one
    /// clock per rendered scanline, on lines that fetch patterns from `$1000`
    /// (with both pattern tables at `$0000`, A12 never rises and nothing
    /// clocks).
    a12: A12RiseFilter,
}

impl Ctc31 {
    /// Construct the board.
    ///
    /// `prg_rom` must be a non-zero multiple of 8 KiB. CHR-RAM is selected when
    /// `chr_rom` is empty; otherwise the CHR-ROM length must be a multiple of
    /// 1 KiB.
    ///
    /// # Errors
    ///
    /// [`MapperError::Invalid`] when either size is not on its bank grid.
    pub fn new(
        prg_rom: Box<[u8]>,
        chr_rom: Box<[u8]>,
        mirroring: Mirroring,
    ) -> Result<Self, MapperError> {
        if prg_rom.is_empty() || !prg_rom.len().is_multiple_of(PRG_BANK_8K) {
            return Err(MapperError::Invalid(format!(
                "mapper 222 PRG-ROM size {} is not a non-zero multiple of 8 KiB",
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
                "mapper 222 CHR-ROM size {} is not a multiple of 1 KiB",
                chr_rom.len()
            )));
        };
        Ok(Self {
            prg_rom,
            chr,
            chr_is_ram,
            vram: vec![0u8; 2 * NAMETABLE_SIZE].into_boxed_slice(),
            prg_bank: [0, 0],
            chr_1k: [0; 8],
            mirroring: Self::normalise_mirroring(mirroring),
            irq_reload: DEFAULT_RELOAD,
            irq_counter: DEFAULT_RELOAD,
            irq_pending: false,
            irq_enabled: true,
            a12: A12RiseFilter::new(),
        })
    }

    /// Fold a header mirroring onto the two arrangements `$9000` can select
    /// (assumption 1): Horizontal stays, everything else is Vertical, which
    /// is what `Mirroring::physical_bank` resolves those values to anyway.
    const fn normalise_mirroring(mirroring: Mirroring) -> Mirroring {
        match mirroring {
            Mirroring::Horizontal => Mirroring::Horizontal,
            _ => Mirroring::Vertical,
        }
    }

    /// Whether an IRQ state is one the write paths can reach (see the
    /// module's "Save states" section): enabled means a non-zero reload with
    /// `1 <= counter <= reload`; disabled means reload, counter and pending all
    /// clear.
    const fn irq_state_is_reachable(enabled: bool, reload: u8, counter: u8, pending: bool) -> bool {
        if enabled {
            reload != 0 && counter != 0 && counter <= reload
        } else {
            reload == 0 && counter == 0 && !pending
        }
    }

    fn prg_banks(&self) -> usize {
        (self.prg_rom.len() / PRG_BANK_8K).max(1)
    }

    fn chr_banks(&self) -> usize {
        (self.chr.len() / CHR_BANK_1K).max(1)
    }

    /// The byte offset in `prg_rom` for `addr` (`$8000-$FFFF`).
    fn prg_offset(&self, addr: u16) -> usize {
        let banks = self.prg_banks();
        // `saturating_sub`, not `-`: the constructor admits any non-zero 8 KiB
        // multiple, so a crafted image can reach `banks == 1`, where
        // `banks - 2` would underflow on a read path. Same fixed-tail idiom as
        // `m032_irem_g101.rs` / `m004_mmc3.rs`.
        let fixed_second_last = banks.saturating_sub(2);
        let slot = (addr >> 13) & 0x03; // 0=$8000, 1=$A000, 2=$C000, 3=$E000
        let bank = match slot {
            0 => usize::from(self.prg_bank[0]),
            1 => usize::from(self.prg_bank[1]),
            2 => fixed_second_last,
            // `.max(1)` in `prg_banks` makes this safe, as above.
            _ => banks - 1,
        } % banks;
        bank * PRG_BANK_8K + (usize::from(addr) & (PRG_BANK_8K - 1))
    }

    /// The byte offset in `chr` for a pattern-table address.
    fn chr_offset(&self, addr: u16) -> usize {
        let idx = ((addr >> 10) & 0x07) as usize;
        let bank = usize::from(self.chr_1k[idx]) % self.chr_banks();
        bank * CHR_BANK_1K + (usize::from(addr) & (CHR_BANK_1K - 1))
    }

    /// The register index for a write in `$B000-$EFFF`, or `None` when the
    /// address is not a CHR register (an odd address in that range).
    ///
    /// The 4 KiB page (A12-A13) picks the pair and A1 the member; A0 must be
    /// 0 and A2-A11 are ignored, so the eight canonical addresses `$B000`,
    /// `$B002`, `$C000`, `$C002`, `$D000`, `$D002`, `$E000` and `$E002` each
    /// answer across their page's even addresses.
    fn chr_reg_index(addr: u16) -> Option<usize> {
        if !(0xB000..=0xEFFF).contains(&addr) || addr & 1 != 0 {
            return None;
        }
        let page = usize::from(addr >> 12) - 0xB; // $B -> 0 ... $E -> 3
        Some(page * 2 + usize::from((addr >> 1) & 1))
    }

    /// One counted rendered scanline.
    const fn clock_scanline(&mut self) {
        if !self.irq_enabled {
            return;
        }
        self.irq_counter = self.irq_counter.wrapping_sub(1);
        if self.irq_counter == 0 {
            self.irq_pending = true;
            self.irq_counter = self.irq_reload;
        }
    }
}

impl Mapper for Ctc31 {
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.prg_rom, true)
    }

    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        crate::mapper::debug_rom_slice(&mut self.chr, !self.chr_is_ram)
    }

    /// The A12 filter needs `notify_cpu_cycle`, and the counter asserts IRQs.
    fn caps(&self) -> MapperCaps {
        MapperCaps::CYCLE_IRQ
    }

    fn cpu_read(&mut self, addr: u16) -> u8 {
        if addr >= 0x8000 {
            self.prg_rom[self.prg_offset(addr)]
        } else {
            0
        }
    }

    fn cpu_write(&mut self, addr: u16, value: u8) {
        if addr < 0x8000 {
            return;
        }
        match addr & 0xF000 {
            0x8000 => self.prg_bank[0] = value,
            0x9000 => {
                self.mirroring = if value & 0x01 != 0 {
                    Mirroring::Horizontal
                } else {
                    Mirroring::Vertical
                };
            }
            0xA000 => self.prg_bank[1] = value,
            0xB000 | 0xC000 | 0xD000 | 0xE000 => {
                if let Some(idx) = Self::chr_reg_index(addr) {
                    self.chr_1k[idx] = value;
                }
            }
            // The IRQ reload: latch the value, load it into the running
            // counter, acknowledge any pending IRQ, and (re-)enable. A write
            // of 0 disables the counter (see assumption 3).
            0xF000 => {
                self.irq_pending = false;
                self.irq_reload = value;
                self.irq_counter = value;
                self.irq_enabled = value != 0;
            }
            _ => {}
        }
    }

    /// A PPU read has no side effect on this board (the A12 counter is fed by
    /// `notify_a12`, not by reads), so it is exactly a peek.
    fn ppu_read(&mut self, addr: u16) -> u8 {
        self.ppu_peek(addr)
    }

    fn ppu_peek(&self, addr: u16) -> u8 {
        let addr = addr & 0x3FFF;
        match addr {
            0x0000..=0x1FFF => self.chr[self.chr_offset(addr)],
            0x2000..=0x3EFF => self.vram[nametable_offset(addr, self.mirroring)],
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
                let off = nametable_offset(addr, self.mirroring);
                self.vram[off] = value;
            }
            _ => {}
        }
    }

    fn chr_phys(&self, addr: u16) -> Option<u32> {
        if self.chr_is_ram {
            None
        } else {
            u32::try_from(self.chr_offset(addr)).ok()
        }
    }

    fn nametable_address(&self, addr: u16) -> u16 {
        u16::try_from(nametable_offset(addr, self.mirroring)).unwrap_or(0)
    }

    fn current_mirroring(&self) -> Mirroring {
        self.mirroring
    }

    fn notify_cpu_cycle(&mut self) {
        self.a12.tick();
    }

    fn notify_a12(&mut self, level: bool) {
        if self.a12.edge(level) {
            self.clock_scanline();
        }
    }

    fn irq_pending(&self) -> bool {
        self.irq_pending
    }

    fn irq_acknowledge(&mut self) {
        // The board has no acknowledge register; a program clears the line by
        // writing `$F000`. This satisfies the trait's contract for callers
        // (tests, the debugger) that use it directly.
        self.irq_pending = false;
    }

    fn debug_info(&self) -> MapperDebugInfo {
        let mut info = MapperDebugInfo {
            mapper_id: 222,
            name: "CTC-31 / Dragon Ninja (222)".into(),
            mirroring: crate::mapper::mirroring_name(self.mirroring),
            ..Default::default()
        };
        // Each register as written and the bank it resolves to after the
        // modulo wrap (assumption 5), as mapper 216's panel shows its latch:
        // a register can hold a value naming a bank the image does not have.
        for (i, b) in self.prg_bank.iter().enumerate() {
            let bank = usize::from(*b) % self.prg_banks();
            info.prg_banks
                .push((format!("PRG{i}"), format!("{b:#04x} -> bank {bank}")));
        }
        for (i, b) in self.chr_1k.iter().enumerate() {
            let bank = usize::from(*b) % self.chr_banks();
            info.chr_banks
                .push((format!("CHR{i}"), format!("{b:#04x} -> bank {bank}")));
        }
        info.irq_state
            .push(("counter".into(), format!("{:#04x}", self.irq_counter)));
        info.irq_state
            .push(("reload".into(), format!("{:#04x}", self.irq_reload)));
        info.irq_state
            .push(("pending".into(), format!("{}", self.irq_pending)));
        info.irq_state
            .push(("enabled".into(), format!("{}", self.irq_enabled)));
        info
    }

    fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(
            17 + self.vram.len() + if self.chr_is_ram { self.chr.len() } else { 0 },
        );
        out.push(SAVE_STATE_VERSION);
        out.extend_from_slice(&self.prg_bank);
        out.extend_from_slice(&self.chr_1k);
        out.push(match self.mirroring {
            Mirroring::Horizontal => 1,
            _ => 0,
        });
        out.push(self.irq_reload);
        out.push(self.irq_counter);
        out.push(u8::from(self.irq_pending));
        out.push(u8::from(self.irq_enabled));
        out.push(self.a12.to_byte());
        out.extend_from_slice(&self.vram);
        if self.chr_is_ram {
            out.extend_from_slice(&self.chr);
        }
        out
    }

    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError> {
        let need_chr = if self.chr_is_ram { self.chr.len() } else { 0 };
        let expected = 17 + self.vram.len() + need_chr;
        if data.len() != expected {
            return Err(MapperError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        if data[0] != SAVE_STATE_VERSION {
            return Err(MapperError::UnsupportedVersion(data[0]));
        }
        // Parse and validate everything into locals first; nothing is
        // assigned until the whole blob is known to be a state this board can
        // reach, so a refused load leaves the board untouched.
        let flag = |index: usize, what: &str| -> Result<bool, MapperError> {
            match data[index] {
                0 => Ok(false),
                1 => Ok(true),
                other => Err(MapperError::Invalid(format!(
                    "mapper 222 {what} byte {other:#04x} is not 0 or 1"
                ))),
            }
        };
        let horizontal = flag(11, "mirroring")?;
        let irq_pending = flag(14, "IRQ pending")?;
        let irq_enabled = flag(15, "IRQ enable")?;
        let (irq_reload, irq_counter) = (data[12], data[13]);
        if !Self::irq_state_is_reachable(irq_enabled, irq_reload, irq_counter, irq_pending) {
            return Err(MapperError::Invalid(format!(
                "mapper 222 IRQ state (enabled {irq_enabled}, reload {irq_reload}, \
                 counter {irq_counter}, pending {irq_pending}) is not one the $F000 \
                 register and the scanline counter can produce"
            )));
        }
        // Commit. Every A12 filter byte is a producible filter state
        // (`A12RiseFilter::from_byte`), and the bank registers take any byte.
        self.prg_bank.copy_from_slice(&data[1..3]);
        self.chr_1k.copy_from_slice(&data[3..11]);
        self.mirroring = if horizontal {
            Mirroring::Horizontal
        } else {
            Mirroring::Vertical
        };
        self.irq_reload = irq_reload;
        self.irq_counter = irq_counter;
        self.irq_pending = irq_pending;
        self.irq_enabled = irq_enabled;
        self.a12 = A12RiseFilter::from_byte(data[16]);
        let vram_start = 17;
        let vram_end = vram_start + self.vram.len();
        self.vram.copy_from_slice(&data[vram_start..vram_end]);
        if self.chr_is_ram {
            self.chr.copy_from_slice(&data[vram_end..]);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The low byte of a bank index, for the fixtures' tag bytes.
    fn byte(index: usize) -> u8 {
        u8::try_from(index & 0xFF).expect("masked to a byte")
    }

    /// Every 8 KiB PRG bank opens with its index and every 1 KiB CHR bank
    /// too, so a bank number is visible in a one-byte read.
    fn board(prg_8k: usize, chr_1k: usize, mirroring: Mirroring) -> Ctc31 {
        let mut prg = vec![0u8; prg_8k * PRG_BANK_8K];
        for b in 0..prg_8k {
            prg[b * PRG_BANK_8K] = byte(b);
        }
        let mut chr = vec![0u8; chr_1k * CHR_BANK_1K];
        for b in 0..chr_1k {
            chr[b * CHR_BANK_1K] = byte(b);
        }
        Ctc31::new(prg.into_boxed_slice(), chr.into_boxed_slice(), mirroring).unwrap()
    }

    /// 16 PRG banks (128 KiB, the size all six local dumps carry) and 128
    /// CHR banks (128 KiB).
    fn dragon_ninja() -> Ctc31 {
        board(16, 128, Mirroring::Horizontal)
    }

    /// One rendered scanline of the A12 stream the PPU reports: a long low
    /// through the background fetches, then the sprite window's eight pulses.
    fn scanline(m: &mut Ctc31) {
        for _ in 0..85 {
            m.notify_cpu_cycle();
        }
        for _ in 0..8 {
            m.notify_a12(true);
            m.notify_cpu_cycle();
            m.notify_a12(false);
            m.notify_cpu_cycle();
        }
    }

    /// Drive `n` scanlines and return how many IRQs asserted (acknowledging
    /// each through the trait, which does not touch the counter).
    fn irqs_over(m: &mut Ctc31, n: u32) -> u32 {
        let mut fired = 0;
        for _ in 0..n {
            scanline(m);
            if m.irq_pending() {
                fired += 1;
                m.irq_acknowledge();
            }
        }
        fired
    }

    /// Assumption 1: registers power on cleared, the counter and its reload at
    /// the recorded 240, no IRQ pending, and the header's mirroring.
    #[test]
    fn power_on_state() {
        let mut m = dragon_ninja();
        assert_eq!(m.cpu_read(0x8000), 0, "PRG reg 0 powers on at bank 0");
        assert_eq!(m.cpu_read(0xA000), 0, "PRG reg 1 powers on at bank 0");
        assert_eq!(m.cpu_read(0xC000), 14, "$C000 is the last-16-KiB bank -2");
        assert_eq!(m.cpu_read(0xE000), 15, "$E000 is the last bank");
        for slot in 0..8u16 {
            assert_eq!(
                m.ppu_read(slot * 0x400),
                0,
                "CHR slot {slot} powers on at bank 0"
            );
        }
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        assert_eq!(m.irq_counter, DEFAULT_RELOAD);
        assert_eq!(m.irq_reload, DEFAULT_RELOAD);
        assert!(m.irq_enabled, "the counter powers on live at 240");
        assert!(!m.irq_pending());
    }

    /// Two switchable 8 KiB banks at `$8000` / `$A000`; `$C000-$FFFF` fixed to
    /// the image's last 16 KiB whatever the registers say.
    #[test]
    fn prg_banks_switch_and_the_last_16k_is_fixed() {
        let mut m = dragon_ninja();
        m.cpu_write(0x8000, 3);
        assert_eq!(m.cpu_read(0x8000), 3);
        for addr in (0x8000..0xA000u16).step_by(0x155) {
            assert_eq!(
                m.cpu_read(addr),
                m.prg_rom[3 * PRG_BANK_8K + usize::from(addr - 0x8000)],
                "the whole 8 KiB window follows the register (${addr:04X})"
            );
        }
        m.cpu_write(0xA000, 5);
        assert_eq!(m.cpu_read(0xA000), 5);
        for addr in (0xA000..0xC000u16).step_by(0x155) {
            assert_eq!(
                m.cpu_read(addr),
                m.prg_rom[5 * PRG_BANK_8K + usize::from(addr - 0xA000)],
                "the whole 8 KiB window follows the register (${addr:04X})"
            );
        }
        assert_eq!(m.cpu_read(0xC000), 14, "$C000 ignores the registers");
        assert_eq!(m.cpu_read(0xE000), 15, "$E000 ignores the registers");
        // A register may name the fixed tail (assumption 6): the whole byte is
        // wrapped modulo the bank count, never clipped.
        m.cpu_write(0x8000, 0xFE);
        assert_eq!(m.cpu_read(0x8000), 14, "0xFE wraps to bank 14 (= -2)");
        m.cpu_write(0x8000, 0xFF);
        assert_eq!(m.cpu_read(0x8000), 15, "0xFF wraps to the last bank");
        m.cpu_write(0xA000, 0x13);
        assert_eq!(m.cpu_read(0xA000), 3, "0x13 wraps to bank 3");
    }

    /// The PRG and mirroring registers answer their whole 4 KiB page, not only
    /// the base address the map is drawn at.
    #[test]
    fn the_prg_and_mirroring_registers_answer_a_whole_4k_page() {
        let mut m = dragon_ninja();
        m.cpu_write(0x8ABC, 6);
        assert_eq!(m.cpu_read(0x8000), 6);
        m.cpu_write(0xA7FF, 9);
        assert_eq!(m.cpu_read(0xA000), 9);
        // The board powers on Horizontal (the header), so the probe writes 0
        // and expects Vertical: a write the page ignored would leave the
        // power-on value standing and fail here, where a write of 1 could not.
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        m.cpu_write(0x9FFF, 0x00);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        m.cpu_write(0x9ABC, 0x01);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
    }

    /// Each of the eight 1 KiB CHR banks is reachable at its canonical address,
    /// the other even addresses of each page mirror them (A2-A11 are not
    /// decoded), and odd addresses are not registers.
    #[test]
    fn each_of_the_eight_chr_bank_registers() {
        let mut m = dragon_ninja();
        // The eight addresses the prose names, in slot order.
        let regs = [
            0xB000u16, 0xB002, 0xC000, 0xC002, 0xD000, 0xD002, 0xE000, 0xE002,
        ];
        for (slot, &reg) in (0u8..).zip(regs.iter()) {
            let bank = 0x10 + slot; // 16..23, distinct in a 128-bank image
            m.cpu_write(reg, bank);
            assert_eq!(
                m.ppu_read(u16::from(slot) * 0x400),
                bank,
                "slot {slot} written through ${reg:04X}"
            );
            // Only its own 1 KiB slot moved.
            for other in 0..8u8 {
                if other != slot {
                    let expected = if other < slot { 0x10 + other } else { 0 };
                    assert_eq!(
                        m.ppu_read(u16::from(other) * 0x400),
                        expected,
                        "slot {slot}'s write disturbed slot {other}"
                    );
                }
            }
        }
        // A2-A11 are not decoded: `$B004` is the same register as `$B000`.
        m.cpu_write(0xB000, 0x20);
        m.cpu_write(0xB004, 0x21);
        assert_eq!(m.ppu_read(0x0000), 0x21);
        // Odd addresses are not registers at all.
        m.cpu_write(0xB001, 0x7F);
        assert_eq!(m.ppu_read(0x0000), 0x21, "an odd address is not a register");
        // The whole byte is the bank number, wrapped (assumption 5).
        m.cpu_write(0xC000, 0xFF);
        assert_eq!(m.ppu_read(0x0800), 0x7F, "0xFF wraps to bank 127");
    }

    /// The `$9000` mirroring register: bit 0 only, 0 = vertical, 1 = horizontal.
    #[test]
    fn the_9000_mirroring_register() {
        let mut m = dragon_ninja();
        m.cpu_write(0x9000, 0x00);
        assert_eq!(m.current_mirroring(), Mirroring::Vertical);
        m.cpu_write(0x9000, 0x01);
        assert_eq!(m.current_mirroring(), Mirroring::Horizontal);
        m.cpu_write(0x9000, 0xFE);
        assert_eq!(
            m.current_mirroring(),
            Mirroring::Vertical,
            "only bit 0 is decoded"
        );
        // And it really moves the nametable, not just the reported name.
        m.cpu_write(0x9000, 0x00); // vertical: $2000 and $2400 are separate
        m.ppu_write(0x2000, 0xAA);
        m.ppu_write(0x2400, 0xBB);
        assert_eq!(m.ppu_read(0x2000), 0xAA);
        m.cpu_write(0x9000, 0x01); // horizontal: $2000 and $2400 alias
        assert_eq!(m.ppu_read(0x2400), m.ppu_read(0x2000));
        assert_eq!(m.ppu_read(0x2800), 0xBB);
    }

    /// The recorded cadence: 240 rendered scanlines per IRQ, one IRQ per
    /// period, and the counter reloads from `$F000`'s latch.
    #[test]
    fn the_irq_fires_after_240_rendered_scanlines() {
        let mut m = dragon_ninja();
        assert_eq!(irqs_over(&mut m, 239), 0, "nothing before line 240");
        assert_eq!(irqs_over(&mut m, 1), 1, "fires on the 240th scanline");
        assert_eq!(m.irq_counter, DEFAULT_RELOAD, "reloaded from the latch");
        assert_eq!(irqs_over(&mut m, 239), 0);
        assert_eq!(irqs_over(&mut m, 1), 1, "and again a period later");
        assert_eq!(irqs_over(&mut m, 480), 2, "two more periods");
    }

    /// A write to `$F000` latches the reload value and reloads the running
    /// counter at once (assumption 2), so the next IRQ comes exactly that many
    /// lines later — and the write acknowledges a pending IRQ.
    #[test]
    fn an_f000_write_reloads_the_running_counter() {
        let mut m = dragon_ninja();
        irqs_over(&mut m, 100); // mid-period
        m.cpu_write(0xF000, 10);
        assert_eq!(m.irq_counter, 10);
        assert_eq!(irqs_over(&mut m, 9), 0);
        assert_eq!(irqs_over(&mut m, 1), 1, "10 lines after the write");
        assert_eq!(m.irq_counter, 10, "the latch is now 10");
        assert_eq!(irqs_over(&mut m, 20), 2, "and the period stays 10");
        // The same write is the model's acknowledgement path. Drive the lines
        // with `scanline` rather than `irqs_over`, which acknowledges through
        // the trait and would leave nothing pending for the write to clear.
        let mut m = dragon_ninja();
        for _ in 0..240 {
            scanline(&mut m);
        }
        assert!(m.irq_pending(), "the 240th line leaves the IRQ asserted");
        m.cpu_write(0xF000, 240); // as an IRQ handler would
        assert!(!m.irq_pending(), "a write to $F000 clears the line");
        assert!(m.irq_enabled);
        // The whole $F000-$FFFF page answers.
        m.cpu_write(0xFFF0, 7);
        assert_eq!(m.irq_counter, 7);
    }

    /// Assumption 3: a write of 0 to `$F000` turns the counter off. It does not
    /// "fire every line", and it does not run the 8-bit counter through all 256
    /// values either: the counter holds, no IRQ asserts, and only a non-zero
    /// write starts it again.
    #[test]
    fn a_write_of_zero_to_f000_disables_the_counter() {
        // The rendering-settled rule: Dragon Ninja writes 0 here and its handler must
        // not fire. A non-zero write brings the counter back.
        let mut m = dragon_ninja();
        m.cpu_write(0xF000, 0);
        assert!(!m.irq_enabled);
        assert_eq!(m.irq_counter, 0);
        assert_eq!(irqs_over(&mut m, 1_000), 0, "1 000 lines and no IRQ");
        m.cpu_write(0xF000, 5);
        assert!(m.irq_enabled, "a non-zero write re-enables it");
        assert_eq!(m.irq_counter, 5);
        assert_eq!(irqs_over(&mut m, 4), 0);
        assert_eq!(irqs_over(&mut m, 1), 1, "5 lines after the re-enable");
        assert_eq!(irqs_over(&mut m, 10), 2, "and the period is 5");
        // A write of 0 also acknowledges a pending IRQ.
        let mut m = dragon_ninja();
        for _ in 0..240 {
            scanline(&mut m);
        }
        assert!(m.irq_pending(), "240 lines with no acknowledgement");
        m.cpu_write(0xF000, 0);
        assert!(!m.irq_pending(), "a 0 write clears the line");
        assert!(!m.irq_enabled);
    }

    /// Assumption 4: with rendering off the PPU makes no pattern fetch, so A12
    /// never rises and the counter stands still.
    #[test]
    fn rendering_off_counts_nothing() {
        let mut m = dragon_ninja();
        for _ in 0..1_000_000u32 {
            m.notify_cpu_cycle();
        }
        assert_eq!(m.irq_counter, DEFAULT_RELOAD);
        assert!(!m.irq_pending());
        assert_eq!(irqs_over(&mut m, 1), 0, "one line is not 240");
    }

    /// The *Dragon Ninja* boot sequence (as the dump runs it), as a regression test: the
    /// game writes `$F000 = 0` before it renders anything and then never
    /// touches the register again. The counter must stay off for the rest of
    /// the run, and only a register write — not `irq_acknowledge` — brings it
    /// back.
    #[test]
    fn the_dragon_ninja_boot_sequence_keeps_the_counter_off() {
        let mut m = dragon_ninja();
        // What the dump writes at boot, in order: $F000 = 0, $F001 = 0.
        m.cpu_write(0xF000, 0);
        m.cpu_write(0xF001, 0);
        for _ in 0..(262 * 10) {
            scanline(&mut m);
        }
        assert!(!m.irq_pending(), "ten frames of rendering and no IRQ");
        assert_eq!(m.irq_counter, 0, "the counter is held, not counting");
        // The trait's acknowledge is not an enable: it clears the line and
        // nothing else.
        m.irq_acknowledge();
        assert!(!m.irq_enabled);
        assert_eq!(irqs_over(&mut m, 500), 0, "still off");
        // Only a non-zero register write turns it back on.
        m.cpu_write(0xF000, 240);
        assert!(m.irq_enabled);
        assert_eq!(irqs_over(&mut m, 240), 1);
    }

    /// The boot-sweep question: the reset vector lives in the fixed tail, so
    /// the sweep fixture reaches it whatever the PRG registers hold.
    #[test]
    fn the_reset_vector_always_comes_from_the_fixed_tail() {
        let mut m = dragon_ninja();
        let tail_start = m.prg_rom.len() - 2 * PRG_BANK_8K;
        let before = [m.cpu_read(0xFFFC), m.cpu_read(0xFFFD)];
        for value in [0u8, 1, 0x7F, 0xFF] {
            m.cpu_write(0x8000, value);
            m.cpu_write(0xA000, value);
            assert_eq!(
                [m.cpu_read(0xFFFC), m.cpu_read(0xFFFD)],
                before,
                "$FFFC after writing {value:#04x} to both PRG registers"
            );
        }
        // And `$C000-$FFFF` is one contiguous 16 KiB slice of the image.
        for addr in (0xC000..=0xFF00u16).step_by(0x100) {
            let base = tail_start + (usize::from(addr) - 0xC000);
            assert_eq!(m.cpu_read(addr), m.prg_rom[base], "${addr:04X}");
        }
    }

    /// Save-state round-trip: every register, the IRQ state and the filter's
    /// byte survive, and the restored board behaves identically.
    #[test]
    fn state_round_trips() {
        let mut a = dragon_ninja();
        a.cpu_write(0x8000, 4);
        a.cpu_write(0xA000, 9);
        a.cpu_write(0x9000, 0x01);
        a.cpu_write(0xB002, 0x11);
        a.cpu_write(0xE002, 0x22);
        a.cpu_write(0xF000, 100);
        for _ in 0..40 {
            scanline(&mut a);
        }
        a.ppu_write(0x2101, 0x5A);
        let blob = a.save_state();

        let mut b = dragon_ninja();
        b.load_state(&blob).unwrap();
        assert_eq!(b.save_state(), blob);
        assert_eq!(b.cpu_read(0x8000), a.cpu_read(0x8000));
        assert_eq!(b.cpu_read(0xE000), a.cpu_read(0xE000));
        assert_eq!(b.ppu_read(0x0400), a.ppu_read(0x0400));
        assert_eq!(b.ppu_read(0x1C00), a.ppu_read(0x1C00));
        assert_eq!(b.ppu_read(0x2101), 0x5A);
        assert_eq!(b.current_mirroring(), Mirroring::Horizontal);
        // The counter continues where the original left off.
        assert_eq!(
            (b.irq_counter, b.irq_reload, b.irq_pending, b.irq_enabled),
            (a.irq_counter, a.irq_reload, a.irq_pending, a.irq_enabled)
        );
        let (left, right) = (irqs_over(&mut a, 80), irqs_over(&mut b, 80));
        assert_eq!(left, right, "the restored board counts the same");
        assert_eq!(a.irq_counter, b.irq_counter);
    }

    /// Save-state round trip on a CHR-RAM board: the 8 KiB of CHR-RAM rides in
    /// the blob's tail behind the nametable RAM, every bank of it survives, and
    /// a CHR-ROM board's (shorter) blob does not fit.
    #[test]
    fn state_round_trips_on_a_chr_ram_board() {
        let mut a = board(16, 0, Mirroring::Vertical);
        for bank in 0..8u8 {
            a.cpu_write(0xB000, bank);
            a.ppu_write(0x0011, 0xC0 | bank);
        }
        a.cpu_write(0xB000, 3);
        a.cpu_write(0xE002, 6);
        a.ppu_write(0x2C22, 0x77);
        let blob = a.save_state();
        assert_eq!(blob.len(), 17 + 2 * NAMETABLE_SIZE + 8 * CHR_BANK_1K);

        let mut b = board(16, 0, Mirroring::Vertical);
        b.load_state(&blob).unwrap();
        assert_eq!(b.save_state(), blob);
        assert_eq!(b.ppu_read(0x0011), 0xC3, "slot 0 shows RAM bank 3");
        assert_eq!(b.ppu_read(0x1C11), 0xC6, "slot 7 shows RAM bank 6");
        for bank in 0..8u8 {
            b.cpu_write(0xB000, bank);
            assert_eq!(b.ppu_read(0x0011), 0xC0 | bank, "RAM bank {bank}");
        }
        assert_eq!(b.ppu_read(0x2C22), 0x77);
        assert!(matches!(
            b.load_state(&dragon_ninja().save_state()),
            Err(MapperError::WrongLength { .. })
        ));
    }

    /// A board with every register, the IRQ and the nametables away from
    /// power-on, for the refusal tests' "untouched" check.
    fn busy_board() -> Ctc31 {
        let mut m = dragon_ninja();
        m.cpu_write(0x8000, 4);
        m.cpu_write(0xA000, 9);
        m.cpu_write(0x9000, 0x00);
        m.cpu_write(0xC002, 0x33);
        m.cpu_write(0xF000, 50);
        for _ in 0..60 {
            scanline(&mut m); // one IRQ at line 50, left pending; counter 40
        }
        m.ppu_write(0x2345, 0x6B);
        m
    }

    /// Offsets of the fields `load_state` validates.
    const MIRRORING: usize = 11;
    const RELOAD: usize = 12;
    const COUNTER: usize = 13;
    const PENDING: usize = 14;
    const ENABLED: usize = 15;

    /// Every blob the write paths cannot produce is refused with `Invalid`,
    /// and a refused load leaves the board exactly as it was: flag bytes
    /// other than 0/1, an enabled counter with reload 0, counter 0 or a
    /// counter above its reload, and a disabled counter with any reload,
    /// counter or pending IRQ left over.
    #[test]
    fn load_state_refuses_states_the_board_cannot_produce() {
        let good = busy_board().save_state();
        assert_eq!(
            (good[RELOAD], good[COUNTER], good[PENDING], good[ENABLED]),
            (50, 40, 1, 1),
            "the fixture is an enabled, pending, mid-period counter"
        );
        let cases: &[(&str, &[(usize, u8)])] = &[
            ("mirroring byte 2", &[(MIRRORING, 2)]),
            ("mirroring byte 0xFF", &[(MIRRORING, 0xFF)]),
            ("pending byte 2", &[(PENDING, 2)]),
            ("enable byte 0x80", &[(ENABLED, 0x80)]),
            ("enabled, reload 0", &[(RELOAD, 0), (COUNTER, 0)]),
            ("enabled, counter 0", &[(COUNTER, 0)]),
            ("enabled, counter above reload", &[(COUNTER, 51)]),
            (
                "disabled, reload left over",
                &[(ENABLED, 0), (PENDING, 0), (COUNTER, 0)],
            ),
            (
                "disabled, counter left over",
                &[(ENABLED, 0), (PENDING, 0), (RELOAD, 0)],
            ),
            (
                "disabled, IRQ pending",
                &[(ENABLED, 0), (RELOAD, 0), (COUNTER, 0)],
            ),
        ];
        for (what, patch) in cases {
            let mut bad = good.clone();
            for &(index, value) in *patch {
                bad[index] = value;
            }
            let mut m = busy_board();
            let before = m.save_state();
            assert!(
                matches!(m.load_state(&bad), Err(MapperError::Invalid(_))),
                "{what} must be refused"
            );
            assert_eq!(
                m.save_state(),
                before,
                "{what}: a refused load changes nothing"
            );
        }
    }

    /// The edges of the reachable set load: the disabled state a `$F000 = 0`
    /// write leaves, and an enabled counter that has just fired (counter =
    /// reload with the line asserted) or is one line from firing.
    #[test]
    fn load_state_accepts_every_reachable_irq_shape() {
        let mut off = dragon_ninja();
        off.cpu_write(0xF000, 0);
        let mut fired = dragon_ninja();
        fired.cpu_write(0xF000, 3);
        for _ in 0..3 {
            scanline(&mut fired);
        }
        assert!(fired.irq_pending() && fired.irq_counter == 3);
        let mut last = dragon_ninja();
        last.cpu_write(0xF000, 1);
        for source in [off, fired, last] {
            let blob = source.save_state();
            let mut m = busy_board();
            m.load_state(&blob)
                .expect("a state the board produced loads");
            assert_eq!(m.save_state(), blob);
        }
    }

    /// The header normalisation (assumption 1): a four-screen or mapper-controlled header reports
    /// Vertical (the arrangement its nametables already used), and that
    /// survives a save and load exactly. Horizontal stays Horizontal.
    #[test]
    fn a_header_mirroring_outside_h_v_is_normalised_and_round_trips() {
        for (header, reported) in [
            (Mirroring::FourScreen, Mirroring::Vertical),
            (Mirroring::MapperControlled, Mirroring::Vertical),
            (Mirroring::SingleScreenA, Mirroring::Vertical),
            (Mirroring::Vertical, Mirroring::Vertical),
            (Mirroring::Horizontal, Mirroring::Horizontal),
        ] {
            let m = board(16, 8, header);
            assert_eq!(m.current_mirroring(), reported, "{header:?} header");
            let mut restored = board(16, 8, Mirroring::Horizontal);
            restored.load_state(&m.save_state()).unwrap();
            assert_eq!(
                restored.current_mirroring(),
                reported,
                "{header:?} round trip"
            );
        }
    }

    /// Writes below `$8000` reach no register: the board decodes nothing in
    /// `$4020-$7FFF` (and has no PRG-RAM there).
    #[test]
    fn writes_below_8000_are_ignored() {
        let mut m = dragon_ninja();
        let before = m.save_state();
        for addr in [0x4020u16, 0x5000, 0x6000, 0x7000, 0x7FFF] {
            m.cpu_write(addr, 0x01);
            m.cpu_write(addr | 0x0002, 0x05);
        }
        assert_eq!(m.save_state(), before);
        assert_eq!(m.cpu_read(0x6000), 0, "and nothing reads back there");
    }

    /// `chr_phys` on CHR-ROM is the banked byte offset into the image, per
    /// 1 KiB slot.
    #[test]
    fn chr_phys_reports_the_banked_rom_offset() {
        let mut m = dragon_ninja();
        m.cpu_write(0xB002, 0x12); // slot 1
        m.cpu_write(0xE002, 0x7F); // slot 7
        assert_eq!(m.chr_phys(0x0000), Some(0));
        assert_eq!(m.chr_phys(0x0456), Some(0x12 * 0x400 + 0x56));
        assert_eq!(m.chr_phys(0x1FFF), Some(0x7F * 0x400 + 0x3FF));
        m.cpu_write(0xE002, 0x80); // wraps modulo 128 banks to 0
        assert_eq!(m.chr_phys(0x1C00), Some(0));
    }

    /// The debugger panel shows both PRG registers, all eight CHR registers
    /// and the IRQ fields.
    #[test]
    fn debug_info_reports_every_register() {
        let m = busy_board();
        let info = m.debug_info();
        assert_eq!(info.mapper_id, 222);
        assert_eq!(
            info.mirroring,
            crate::mapper::mirroring_name(Mirroring::Vertical)
        );
        assert_eq!(
            info.prg_banks,
            vec![
                ("PRG0".into(), "0x04 -> bank 4".into()),
                ("PRG1".into(), "0x09 -> bank 9".into())
            ]
        );
        assert_eq!(info.chr_banks.len(), 8);
        assert_eq!(info.chr_banks[3], ("CHR3".into(), "0x33 -> bank 51".into()));
        // A value past the image shows the bank it wraps to.
        let mut w = busy_board();
        w.cpu_write(0x8000, 0xFF); // 16 PRG banks: 0xFF -> 15
        w.cpu_write(0xB000, 0x80); // 128 CHR banks: 0x80 -> 0
        let info = w.debug_info();
        assert_eq!(info.prg_banks[0], ("PRG0".into(), "0xff -> bank 15".into()));
        assert_eq!(info.chr_banks[0], ("CHR0".into(), "0x80 -> bank 0".into()));
        assert_eq!(
            info.irq_state,
            vec![
                ("counter".into(), "0x28".into()),
                ("reload".into(), "0x32".into()),
                ("pending".into(), "true".into()),
                ("enabled".into(), "true".into()),
            ]
        );
    }

    /// Assumption 7: a console RESET leaves every register and the IRQ state
    /// as they were (the trait's default `reset`).
    #[test]
    fn a_console_reset_changes_nothing() {
        let mut m = busy_board();
        let before = m.save_state();
        m.reset();
        assert_eq!(m.save_state(), before);
        let mut off = dragon_ninja();
        off.cpu_write(0xF000, 0);
        off.reset();
        assert!(!off.irq_enabled, "RESET does not re-arm a disabled counter");
    }

    /// A blob of another length or version is refused, not reinterpreted.
    #[test]
    fn a_wrong_length_or_version_state_is_refused() {
        let mut m = dragon_ninja();
        let blob = m.save_state();
        let mut short = blob.clone();
        short.pop();
        assert!(matches!(
            m.load_state(&short),
            Err(MapperError::WrongLength { .. })
        ));
        let mut wrong_version = blob;
        wrong_version[0] = 0xFF;
        assert!(matches!(
            m.load_state(&wrong_version),
            Err(MapperError::UnsupportedVersion(0xFF))
        ));
    }

    /// The constructor refuses geometry it cannot bank, rather than reading out
    /// of bounds on a later register write.
    #[test]
    fn the_constructor_checks_its_geometry() {
        assert!(
            Ctc31::new(
                vec![0u8; 0x1000].into_boxed_slice(),
                vec![].into_boxed_slice(),
                Mirroring::Vertical,
            )
            .is_err(),
            "a PRG size below one 8 KiB bank is refused"
        );
        assert!(
            Ctc31::new(
                vec![0u8; PRG_BANK_8K].into_boxed_slice(),
                vec![0u8; 0x300].into_boxed_slice(),
                Mirroring::Vertical,
            )
            .is_err(),
            "CHR off the 1 KiB grid is refused"
        );
        // A one-bank image (legal per the constructor) must not underflow its
        // fixed tail.
        let mut m = Ctc31::new(
            vec![0xEEu8; PRG_BANK_8K].into_boxed_slice(),
            vec![].into_boxed_slice(),
            Mirroring::Vertical,
        )
        .unwrap();
        assert_eq!(m.cpu_read(0x8000), 0xEE);
        assert_eq!(m.cpu_read(0xC000), 0xEE);
        assert_eq!(m.cpu_read(0xFFFC), 0xEE);
        m.cpu_write(0x8000, 0xFF);
        assert_eq!(m.cpu_read(0x8000), 0xEE);
    }

    /// On a CHR-ROM board the pattern space is read-only: PPU writes to
    /// `$0000-$1FFF` change neither the byte read back nor any bank.
    #[test]
    fn ppu_writes_to_chr_rom_are_ignored() {
        let mut m = dragon_ninja();
        m.cpu_write(0xC002, 0x21); // slot 3 -> bank 33
        let rom = m.chr.clone();
        for addr in [0x0000u16, 0x0C45, 0x1000, 0x1FFF] {
            let before = m.ppu_read(addr);
            m.ppu_write(addr, !before);
            assert_eq!(m.ppu_read(addr), before, "${addr:04X}");
        }
        assert_eq!(m.chr, rom, "no CHR-ROM byte changed in any bank");
    }

    /// CHR-RAM boards: the eight 1 KiB banks are RAM the program writes, and
    /// the bank register still moves them.
    #[test]
    fn a_chr_ram_board_banks_its_ram() {
        let mut m = board(16, 0, Mirroring::Vertical);
        assert_eq!(m.chr.len(), 8 * CHR_BANK_1K);
        m.ppu_write(0x0000, 0xA1); // bank 0
        m.cpu_write(0xB000, 1);
        m.ppu_write(0x0000, 0xB2); // bank 1
        assert_eq!(m.ppu_read(0x0000), 0xB2);
        m.cpu_write(0xB000, 0);
        assert_eq!(m.ppu_read(0x0000), 0xA1);
        assert!(m.chr_phys(0x0000).is_none(), "CHR-RAM has no ROM offset");
    }

    /// `nametable_offset` itself, over every `Mirroring` variant, called
    /// directly so the non-H/V arms of `physical_bank` are exercised even
    /// though `Ctc31::new` now normalises the header to H or V (assumption 1)
    /// and a built board never holds them. Every address, in `$2000-$3EFF` or
    /// not, lands inside 2 KiB, and each quadrant goes to the physical table
    /// the arrangement names.
    #[test]
    fn nametable_offset_is_bounded_for_every_mirroring_variant() {
        let cases = [
            (Mirroring::Horizontal, [0, 0, 1, 1]),
            (Mirroring::Vertical, [0, 1, 0, 1]),
            (Mirroring::SingleScreenA, [0, 0, 0, 0]),
            (Mirroring::SingleScreenB, [1, 1, 1, 1]),
            (Mirroring::FourScreen, [0, 1, 0, 1]),
            (Mirroring::MapperControlled, [0, 1, 0, 1]),
        ];
        for (mirroring, tables) in cases {
            for addr in (0x0000..=0xFFFFu16).step_by(0x0007) {
                assert!(
                    nametable_offset(addr, mirroring) < 0x0800,
                    "{mirroring:?} ${addr:04X}"
                );
            }
            for (quadrant, table) in (0u16..).zip(tables) {
                let addr = 0x2000 + quadrant * 0x400 + 0x123;
                assert_eq!(
                    nametable_offset(addr, mirroring),
                    table * NAMETABLE_SIZE + 0x123,
                    "{mirroring:?} quadrant {quadrant}"
                );
            }
        }
    }

    /// A header that claims four-screen (or mapper-controlled) mirroring must
    /// not index past the board's 2 KiB of nametable RAM. `Ctc31::new`
    /// normalises such a header to Vertical (assumption 1), the arrangement
    /// `physical_bank` already gave it, so this checks the built board end to
    /// end: every nametable path — `ppu_read`, `ppu_peek`, `ppu_write` and
    /// `nametable_address` — stays inside `0..0x800` for every address in
    /// `$2000-$3EFF`, including the `$2800-$2FFF` quadrants a true four-screen
    /// board would back with extra RAM this board does not have.
    #[test]
    fn a_four_screen_header_stays_inside_two_kib_of_nametable_ram() {
        for mirroring in [Mirroring::FourScreen, Mirroring::MapperControlled] {
            let mut m = board(16, 8, mirroring);
            for addr in 0x2000..=0x3EFFu16 {
                m.ppu_write(addr, addr.to_le_bytes()[0]);
                let _ = m.ppu_read(addr);
                let _ = m.ppu_peek(addr);
                assert!(
                    m.nametable_address(addr) < 0x0800,
                    "{mirroring:?} ${addr:04X} resolves outside 2 KiB"
                );
            }
            // The four quadrants fold onto two physical tables (the crate's
            // fallback for a four-screen header on a two-screen board is the
            // vertical arrangement): $2800 aliases $2000, $2C00 aliases $2400.
            m.ppu_write(0x2000, 0x11);
            m.ppu_write(0x2400, 0x22);
            assert_eq!(m.ppu_read(0x2800), 0x11, "{mirroring:?}");
            assert_eq!(m.ppu_read(0x2C00), 0x22, "{mirroring:?}");
        }
    }

    /// `nametable_address` is a public trait hook, so it must be total: an
    /// address below `$2000` (a debugger probe, a stray caller) resolves to
    /// some in-range offset instead of underflowing `addr - 0x2000`, which
    /// panics in a debug build and wraps in release.
    #[test]
    fn nametable_address_is_total_over_the_whole_address_space() {
        let m = board(16, 8, Mirroring::Vertical);
        for addr in [0x0000u16, 0x03FF, 0x1000, 0x1FFF, 0x3F00, 0xFFFF] {
            assert!(m.nametable_address(addr) < 0x0800, "${addr:04X}");
        }
        // In range it is unchanged: the quadrant comes from A10-A11.
        let h = board(16, 8, Mirroring::Horizontal);
        assert_eq!(h.nametable_address(0x2000), 0x0000);
        assert_eq!(h.nametable_address(0x2401), 0x0001);
        assert_eq!(h.nametable_address(0x2802), 0x0402);
        assert_eq!(h.nametable_address(0x3C03), 0x0403);
        assert_eq!(m.nametable_address(0x2404), 0x0404);
        assert_eq!(m.nametable_address(0x3805), 0x0005);
    }
}
