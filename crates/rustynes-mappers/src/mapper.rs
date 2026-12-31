// SPDX-License-Identifier: GPL-3.0-or-later
//
// Provenance: the trait is RustyNES's own. The Vs. DualSystem shared-RAM hooks' documentation quotes one line of the memory map in `vsnes.cpp`, and is attributed on uncertainty to MAME (GPL-2.0-or-later, the licence of MAME as a whole; the licence line of the file itself was not read) (maintainer's decision, 2026-12-19, ADR 0055). See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the derivation record.

//! `Mapper` trait + supporting `MapperError` type.
//!
//! Concrete mappers live in their own modules (e.g. `nrom`). The trait
//! interface follows `docs/mappers.md` §Interfaces; the rationale for
//! mapper-resident IRQ logic is in `docs/mappers.md` §IRQ counter mechanisms.

use alloc::{string::String, vec::Vec};
use thiserror::Error;

use crate::cartridge::Mirroring;

/// Per-tile extended-attribute / extended-bank info supplied by mappers that
/// implement an extended attribute mode (currently MMC5 in `$5104` mode 01).
///
/// The PPU consults this at the nametable-byte fetch boundary of each BG
/// tile. When `Some`, the PPU:
///
/// - Replaces the standard 2-bit attribute-derived palette with [`Self::palette`].
/// - Routes the BG pattern fetch for that tile through [`Self::chr_bank`]
///   (a 12-bit physical 4 KiB bank index — see MMC5 `ExGrafix` mode docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExAttribute {
    /// 2-bit palette select (replaces the AT-byte palette).
    pub palette: u8,
    /// 12-bit physical CHR bank for this tile (in 4 KiB units). Combined with
    /// the fine-Y / column offset by the mapper at fetch time.
    pub chr_bank: u16,
}

/// Per-tile override produced by a mapper that implements a vertical
/// split-screen mode (currently MMC5 via `$5200`-`$5202`).
///
/// MMC5's split allows a vertical band of the screen to render from an
/// independently scrolled "alt region" backed by ExRAM-as-nametable and a
/// dedicated 4 KiB CHR bank. The PPU consults
/// [`Mapper::bg_split_state`] once per 8-dot BG fetch group (at the NT-byte
/// fetch boundary). When `Some(...)` is returned, the PPU uses the supplied
/// nametable address, attribute address, and fine-Y in place of its own
/// loopy-v derivation for that tile, and the mapper internally latches the
/// CHR bank for the following BG pattern fetches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BgSplitState {
    /// Synthesized nametable byte address in `$2000-$3EFF`, computed from
    /// the alt-region scroll and the current coarse-X.
    pub nt_addr: u16,
    /// Synthesized attribute byte address in the same nametable.
    pub at_addr: u16,
    /// Fine-Y (0..=7) within the alt-region's logical row.
    pub fine_y: u8,
    /// 4 KiB CHR bank index (from `$5202` for MMC5) for the alt region's
    /// BG pattern fetches.
    pub chr_bank: u8,
}

/// Read-only debug snapshot of mapper-internal state for the UI.
///
/// Mappers override [`Mapper::debug_info`] to surface their banking
/// registers and any IRQ-counter state. Fields are pre-formatted strings
/// so the UI doesn't have to know the protocol of each mapper.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct MapperDebugInfo {
    /// Mapper id (e.g. `4` for MMC3).
    pub mapper_id: u16,
    /// Human-readable mapper name (e.g. `"MMC3 (Sharp)"`).
    pub name: String,
    /// Current mirroring layout name (`"Horizontal"`, `"Vertical"`,
    /// `"SingleScreen"`, `"FourScreen"`).
    pub mirroring: &'static str,
    /// PRG bank registers — one (label, value) entry per register the
    /// mapper exposes. Values are hex-formatted by the mapper.
    pub prg_banks: Vec<(String, String)>,
    /// CHR bank registers — same shape as `prg_banks`.
    pub chr_banks: Vec<(String, String)>,
    /// IRQ counter state — `(label, value)` pairs, e.g.
    /// `[("counter", "0x12"), ("reload", "0x80"), ("enabled", "true")]`.
    pub irq_state: Vec<(String, String)>,
    /// Free-form extra status (envelope shape, sub-mapper flags, ...).
    pub extra: Vec<(String, String)>,
    // v1.5.0 "Lens" Workstream I8 — cartridge-level metadata, populated by the
    // bus (it owns the `Cartridge`) when it builds the debug view, NOT by each
    // mapper. All default to empty / 0 / None so a mapper's own `debug_info()`
    // (which leaves these untouched) is unchanged, and the headless / no-pack
    // path is byte-identical (this is an output-only inspection struct).
    /// NES 2.0 submapper id (0 for iNES 1.0).
    pub submapper: u8,
    /// Accuracy-evidence tier name (`"Core"` / `"Curated"` / `"BestEffort"`),
    /// empty if the id isn't classified.
    pub tier: &'static str,
    /// PRG-ROM size in bytes.
    pub prg_rom_size: usize,
    /// CHR-ROM size in bytes (0 when the board uses CHR-RAM).
    pub chr_rom_size: usize,
    /// Requested PRG-RAM size in bytes.
    pub prg_ram_size: usize,
    /// Requested CHR-RAM size in bytes (0 when the board ships CHR-ROM).
    pub chr_ram_size: usize,
    /// True when PRG-RAM is battery-backed (save RAM / NVRAM present).
    pub has_battery: bool,
    /// The IRQ mechanism, when the board has one (e.g. `"PPU A12 (MMC3)"`,
    /// `"PPU scanline (MMC5)"`, `"CPU cycle (VRC/FME-7/N163)"`). Empty if the
    /// board has no IRQ source.
    pub irq_kind: &'static str,
    /// On-cart expansion-audio chip name, if any (e.g. `"VRC6"`).
    pub expansion_audio: Option<&'static str>,
}

/// APU frame-counter event mask fanned out to the mapper, for an on-cart
/// audio extension whose envelopes / length counters would share the 2A03's
/// frame-counter clocks.
///
/// No in-tree board uses it since v3.7.4: the MMC5, its one user, has its own
/// M2/7424 frame divider (nesdev wiki "MMC5 audio": "MMC5 does not have an
/// equivalent frame sequencer (APU $4017)"), and the FDS clocks its envelopes
/// itself. The hook stays as an extension point for out-of-tree boards.
///
/// The bus calls [`Mapper::notify_frame_event`] once per CPU cycle, passing
/// the events the APU's frame counter fired on the same cycle. For mappers
/// without on-cart audio (or with audio that doesn't use envelopes / length
/// counters, like VRC6) the default no-op impl is used.
///
/// The struct shape matches `rustynes_apu::frame_counter::FrameEvents` 1:1; the
/// duplication is deliberate — `rustynes-mappers` does not depend on `rustynes-apu`,
/// and the bus is responsible for translating between the two types.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MapperFrameEvents {
    /// Quarter-frame: clock envelopes.
    pub quarter: bool,
    /// Half-frame: clock length counters (and sweeps, for 2A03 — but MMC5
    /// pulses have no sweep unit).
    pub half: bool,
}

/// Errors produced by mapper save-state load.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum MapperError {
    /// Save-state blob is not the length this mapper's state has: shorter
    /// or longer. (Until v2.9.9 the message said "truncated" for a long blob
    /// too; NC-14. Until v3.0.0 the variant itself was named `Truncated`,
    /// which said the opposite of half its uses; T-API-EXTENSIBLE.)
    #[error("mapper save state has the wrong length: expected {expected} bytes, got {got}")]
    WrongLength {
        /// Expected byte count.
        expected: usize,
        /// Actual byte count.
        got: usize,
    },

    /// Save-state blob carries an unknown version tag.
    #[error("mapper save state has unsupported version {0}")]
    UnsupportedVersion(u8),

    /// Save-state blob would put the mapper into an inconsistent state.
    #[error("mapper save state invalid: {0}")]
    Invalid(String),
}

/// v2.8.0 Phase 4 — per-CPU-cycle mapper capability flags (see
/// [`Mapper::caps`]). Each flag corresponds to one of the four hooks the
/// bus would otherwise virtually dispatch every CPU cycle.
// Four INDEPENDENT capability bits, one per skippable hook — a bitflags
// type would obscure the 1:1 hook mapping for zero gain.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MapperCaps {
    /// The mapper overrides [`Mapper::notify_cpu_cycle`] (CPU-clocked IRQ
    /// counters: VRC4/6/7, FME-7, Namco 163, MMC3's A12 filter clock, …).
    pub cpu_cycle_hook: bool,
    /// The mapper overrides [`Mapper::mix_audio`] (on-cart expansion audio;
    /// only meaningful when the `mapper-audio` feature is compiled in).
    pub audio: bool,
    /// The mapper overrides [`Mapper::notify_frame_event`] (no in-tree board
    /// since v3.7.4; MMC5 audio was the one user until it moved onto its own
    /// frame divider).
    pub frame_event_hook: bool,
    /// The mapper overrides [`Mapper::irq_pending`] (it can assert IRQs).
    pub irq_source: bool,
}

impl MapperCaps {
    /// Every hook dispatched — the safe default for unannotated mappers.
    pub const ALL: Self = Self {
        cpu_cycle_hook: true,
        audio: true,
        frame_event_hook: true,
        irq_source: true,
    };
    /// No hooks — discrete boards (NROM/UxROM/CNROM/AxROM/…) with no IRQ,
    /// no audio, and no per-cycle state.
    pub const NONE: Self = Self {
        cpu_cycle_hook: false,
        audio: false,
        frame_event_hook: false,
        irq_source: false,
    };
    /// CPU-cycle hook + IRQ source (the common IRQ-mapper shape).
    pub const CYCLE_IRQ: Self = Self {
        cpu_cycle_hook: true,
        audio: false,
        frame_event_hook: false,
        irq_source: true,
    };
}

/// v3.8.2 — a disk drive's report of a write that was not saved
/// ([`Mapper::take_disk_save_refusal`]): the reason not told yet, and whether the
/// writes still pending were reported already.
///
/// Not part of a save state, which describes the machine and not what the host
/// has been told, and a state's length is fixed. So loading one ends the report,
/// which is right when the player loads a state of another run, and wrong when a
/// host only steps back over frames of its own: run-ahead takes this before the
/// frames it discards and puts it back after them, as it does for the debugger's
/// stores.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiskRefusal {
    pub(crate) untold: Option<&'static str>,
    pub(crate) recorded: bool,
}

/// Trait implemented by every cartridge mapper.
///
/// Visible read/write addresses follow `docs/architecture.md`
/// §Per-memory-access fanout. The PPU bus call covers the whole
/// `$0000-$3FFF` address space because nametable mirroring is mapper-controlled
/// (see `docs/mappers.md` §Mirroring).
///
/// IRQ-emitting mappers signal pending IRQs via [`Mapper::irq_pending`]; the
/// CPU bus polls this on the same cycle it polls APU/external IRQs.
///
/// All trait methods are `&mut self` because every mapper has at least some
/// internal state — open-bus latch, bank registers, IRQ counters, etc. —
/// even on an apparent read.
pub trait Mapper: Send {
    /// Read a byte from the CPU address space `$4020-$FFFF`.
    fn cpu_read(&mut self, addr: u16) -> u8;

    /// Read a CPU byte (`$4020-$FFFF`) for the debugger, the disassembler
    /// and scripts, which must never change the game.
    ///
    /// `SystemBus::debug_peek_cpu` calls this rather than
    /// [`Self::cpu_read`]. The default IS `cpu_read`, which is right for every
    /// board whose CPU read changes nothing; a board whose read consumes
    /// state overrides it to return the same byte and keep the state. Added
    /// in v3.2.0 for the FFE boards (6, 8, 17), whose trainer boot is a
    /// one-shot that the CPU's reset-vector and stub reads retire: a debugger
    /// peek at `$FFFD` or a disassembly through the stub used to retire it
    /// first, so the trainer never ran (agy on #604).
    fn cpu_peek(&mut self, addr: u16) -> u8 {
        self.cpu_read(addr)
    }

    /// Write a byte to the CPU address space `$4020-$FFFF`.
    fn cpu_write(&mut self, addr: u16, value: u8);

    /// Returns `true` when `addr` is **not** wired to mapper-resident
    /// memory — i.e. when `cpu_read(addr)` returns junk and the bus
    /// should fall through to the open-bus latch instead of overwriting
    /// it. The CPU databus is left floating in this case, so the most
    /// recently driven byte stays visible to the next read.
    ///
    /// Default impl covers stock NROM-class boards: the entire
    /// `$4020-$5FFF` window is unmapped (no PRG-RAM, no mapper
    /// registers), and `$6000-$7FFF` is unmapped exactly when the board has
    /// no save RAM to put there ([`Self::sram`] is empty). `$8000-$FFFF` is
    /// PRG-ROM and always mapped. Mappers that DO map any subset of
    /// `$4020-$5FFF` (MMC5 audio + `ExRAM`, FME-7 IRQ control, VRC family
    /// register banks, etc.) must override this to return `false` for their
    /// mapped sub-ranges so the bus uses the real value; a board with ROM or
    /// readable registers at `$6000-$7FFF` but no save RAM must override it
    /// for that window.
    ///
    /// The `$6000-$7FFF` rule is v2.7.2 (core audit §5.5). Before it, every
    /// board without RAM there read a made-up `$00` instead of open bus; a
    /// sweep over every mapper number found 205 board variants doing so
    /// (`tests/prg_ram_window_open_bus.rs`). It leans on v2.7.1's contract that
    /// every board holding save RAM exposes it through `sram()`
    /// (`tests/battery_sram_exposed.rs`), and the same test fails any board
    /// the rule would float while it actually drives data there.
    ///
    /// This is the canonical hardware oracle for `AccuracyCoin`'s
    /// `CPU Behavior :: Open Bus` Test 1 (`LDA $5000` should read
    /// `$50`, not `$00`).
    fn cpu_read_unmapped(&self, addr: u16) -> bool {
        match addr {
            0x4020..=0x5FFF => true,
            0x6000..=0x7FFF => self.sram().is_empty(),
            _ => false,
        }
    }

    /// Whether [`Self::cpu_read_unmapped`] can ever return `true` for an
    /// address in `$8000-$FFFF`, on this board, in any state.
    ///
    /// Almost every cartridge drives the bus across the whole PRG-ROM window,
    /// so the bus skips the per-read [`Self::cpu_read_unmapped`] call there
    /// for every board that leaves this `false` -- PRG-ROM fetches are the
    /// hottest reads in the machine. A board that can leave part of
    /// `$8000-$FFFF` undriven (an absent chip, an empty socket) returns
    /// `true`, and the bus then asks on every read as before. Today that is
    /// *Action 52* (228), the Golden Game multicart (235) and, since v3.8.0,
    /// Karaoke Studio's expansion socket (188). A board that
    /// wraps another must forward this along with `cpu_read_unmapped`.
    ///
    /// Read once when the bus takes the mapper, so it must not depend on
    /// runtime state. Debug builds check the contract on every PRG read. The
    /// default is `false`. Added in v3.2.0.
    fn may_unmap_prg_rom(&self) -> bool {
        false
    }

    /// A CPU read the mapper declined ([`Self::cpu_read_unmapped`]) has just
    /// completed, and `value` is what floated on the bus.
    ///
    /// Only GTROM (mapper 111) uses it: its register latches on any CPU access
    /// to its window, so "reading from the register effectively writes the
    /// value of open bus" (`nesdev_wiki/output/GTROM.md`). Called only on the
    /// unmapped path, so PRG fetches never pay for it. Default: nothing.
    /// Added in v2.9.6.
    fn notify_floating_read(&mut self, _addr: u16, _value: u8) {}

    /// The CPU wrote `value` to the PPU register window (`$2000-$3FFF`), at
    /// the undecoded address `addr`.
    ///
    /// Only MMC5 (mapper 5) uses it: the chip is "known to listen to the same address
    /// as the PPU to find out when to enable the 8x16 sprite mode", decoding
    /// `$2000` and `$2001` fully, so a write to a mirror such as `$2008` is
    /// not seen (`nesdev_wiki/output/MMC5.md`). The address is passed
    /// undecoded for that reason. Called once per PPU register write, never
    /// per cycle. Default: nothing. Added in v2.9.9.
    fn notify_ppu_register_write(&mut self, _addr: u16, _value: u8) {}

    /// Whether PPU `$3000-$3EFF` is independent RAM on this cartridge rather
    /// than a mirror of `$2000-$2EFF`.
    ///
    /// When `true`, [`Self::nametable_fetch`] and [`Self::nametable_write`]
    /// receive `$3000-$3EFF` unfolded. Two boards need it: GTROM's "bonus RAM"
    /// (`GTROM.md`) and UNROM 512's four-screen board (`UNROM_512.md`), whose
    /// nametable RAM covers the whole `$2000-$3EFF` window. Only `$2007`
    /// accesses reach `$3xxx` (rendering fetches never do), and the PPU asks
    /// only for those, so rendering pays nothing. Default: `false`, the
    /// console's own mirroring. Added in v2.9.6.
    fn nametable_unfolded(&self) -> bool {
        false
    }

    /// Which data bits a mapped read in the register window (`$4020-$5FFF`)
    /// actually drives; the rest float and keep the bus's open-bus value.
    ///
    /// A register that drives only part of the byte is common on cheap ASICs:
    /// the Sachen SA-020A (mappers 150 / 243) returns its 3-bit registers on
    /// D2-D0 and leaves D7-D3 floating (`nesdev_wiki/INES_Mapper_150.xhtml`).
    /// Returning the undriven bits as 0 from [`Self::cpu_read`] would let the
    /// bus latch those zeros; this mask lets it keep what was floating there
    /// instead (core audit §4.5).
    ///
    /// Consulted for every `$4020-$5FFF` read, and for `$6000-$FFFF` only on
    /// a board that declares [`Self::may_drive_partial_prg`], so it costs
    /// nothing on the `$6000-$FFFF` fetches that dominate CPU time on every
    /// other board. Default: all 8 bits.
    fn cpu_read_driven_mask(&self, _addr: u16) -> u8 {
        0xFF
    }

    /// Whether [`Self::cpu_read`] can leave some data bits of a
    /// `$6000-$FFFF` read undriven, so the bus must merge
    /// [`Self::cpu_read_driven_mask`] for `$6000-$FFFF` too.
    ///
    /// The bus always merges the mask for `$4020-$5FFF`, but `$6000-$FFFF`
    /// is the hottest read path in the machine, so it asks there only a board
    /// that declares this. Two boards do: mapper 59's jumper read returns two
    /// DIP bits on D1-D0 and leaves D7-D2 to the CPU bus latch
    /// (`nesdev_wiki/INES_Mapper_059`), and (v3.7.4) a VRC2 without PRG-RAM
    /// returns its 1-bit latch on D0 at `$6000-$6FFF` with "open bus for the
    /// top 7 bits" (`nesdev_wiki/VRC2_and_VRC4`). Until v3.7.4 `$6000-$7FFF`
    /// was never merged. Read once when the bus takes the mapper, so it must
    /// not depend on runtime state (the VRC2's answer is fixed by its header
    /// at construction). Default `false`.
    fn may_drive_partial_prg(&self) -> bool {
        false
    }

    /// v3.7.4 — whether this board takes part in CPU reads of the
    /// `$4000-$401F` addresses the 2A03 itself does not drive (everything
    /// but `$4015-$4017`), so the bus must ask [`Self::apu_window_read`].
    ///
    /// Those reads are open bus on a stock console, but the cartridge sees
    /// them on its edge connector and may drive the data bus. Only the
    /// Rainbow board (mapper 682) does: reading `$4011` returns its IPCM
    /// sample and can acknowledge its CPU-cycle IRQ
    /// (`rainbow-net` `NES/mapper-doc.md`, "IPCM sample (`$4011`,
    /// read-only)"). Read once when the bus takes the mapper, so it must not
    /// depend on runtime state. Default `false`, which keeps the bus's
    /// open-bus arm, and so every other board, exactly as before.
    fn drives_apu_window_reads(&self) -> bool {
        false
    }

    /// v3.7.4 — a CPU read at `addr` in the undriven part of `$4000-$401F`
    /// (see [`Self::drives_apu_window_reads`]), with its side effects.
    /// `Some(v)` drives `v` onto the data bus; `None` leaves the bus floating.
    /// Called only on boards that declare [`Self::drives_apu_window_reads`].
    fn apu_window_read(&mut self, _addr: u16) -> Option<u8> {
        None
    }

    /// v3.7.4 — [`Self::apu_window_read`] for the debugger: the same byte,
    /// no side effects.
    fn apu_window_peek(&self, _addr: u16) -> Option<u8> {
        None
    }

    /// v3.7.4 — whether this board wants [`Self::notify_oam_dma`]. Read once
    /// when the bus takes the mapper, so it must not depend on runtime
    /// state. Default `false`, which keeps the `$4014` write exactly as it
    /// was for every other board.
    fn snoops_oam_dma(&self) -> bool {
        false
    }

    /// v3.7.4 — the CPU wrote `$4014`: `page` is the 256 bytes the OAM DMA
    /// is about to copy to `$2004`, read side-effect free at the write.
    ///
    /// On the console those 256 writes cross the cartridge edge as `$2004`
    /// writes, and a board can watch them. Only the Rainbow board (mapper
    /// 682) does: its Sprite Extended Mode keeps its own copy of OAM
    /// ("The mapper tracks OAM updates by observing CPU writes to $2003 and
    /// $2004. On original NES/Famicom hardware, this also supports OAM DMA
    /// through $4014", `rainbow-net` `NES/mapper-doc.md`). The page is
    /// handed over whole when the DMA is armed rather than byte by byte
    /// from inside the DMA engine; the CPU is halted for the whole
    /// transfer, so nothing it runs can tell the difference (a board reading
    /// its copy while the PPU renders during the DMA would see it complete
    /// early, which no documented board does). Called only on
    /// boards that declare [`Self::snoops_oam_dma`]. Default: nothing.
    fn notify_oam_dma(&mut self, _page: &[u8; 256]) {}

    /// Read a byte from the PPU address space `$0000-$3FFF` (pattern table
    /// + nametable mirror window). Used as the BG-side / generic fetch path.
    ///
    /// Default (v3.8.2): [`Mapper::ppu_peek`], for a board on which a read does
    /// nothing but answer. One with a latch the read flips or a counter it clocks
    /// writes its own.
    fn ppu_read(&mut self, addr: u16) -> u8 {
        self.ppu_peek(addr)
    }

    /// Read a PPU byte (`$0000-$3FFF`) without side effects, for the
    /// debugger and other inspection.
    ///
    /// It must return exactly the byte [`Self::ppu_read`] would return at
    /// `addr` in the current state, and change nothing: a CHR latch the read
    /// would flip is resolved as flipped but not stored, an IRQ counter a
    /// read would clock is not clocked. `SystemBus::debug_peek_ppu` relies on
    /// it for every board (until v3.2.0 it called `ppu_read` inside a save /
    /// restore), and `ppu_peek_matches_a_side_effect_free_ppu_read` checks it
    /// for every mapper.
    ///
    /// Required, with no default: a default `0` (as first written in v3.2.0)
    /// would make a board that forgot it show a blank pattern table in the
    /// debugger with no other symptom.
    fn ppu_peek(&self, addr: u16) -> u8;

    /// Read a byte from the PPU pattern-table window (`$0000-$1FFF`) on
    /// behalf of a *sprite* tile fetch. MMC5 in 8x16 sprite mode uses a
    /// separate set of CHR bank registers (`$5120-$5127`) for sprite
    /// fetches; other mappers default to forwarding to [`Mapper::ppu_read`].
    fn ppu_read_sprite(&mut self, addr: u16) -> u8 {
        self.ppu_read(addr)
    }

    /// The byte [`Self::ppu_read_sprite`] would return at `addr`, changing nothing (v3.8.3),
    /// as [`Self::ppu_peek`] is for [`Self::ppu_read`]. A board that has banks of their own
    /// for sprites answers from those.
    ///
    /// Asked after the fetch, so a board that gives each sprite a bank answers for the
    /// sprite it has just served.
    fn ppu_peek_sprite(&self, addr: u16) -> u8 {
        self.ppu_peek(addr)
    }

    /// [`Self::chr_phys`] for the same address of a sprite's tile (v3.8.3).
    fn chr_phys_sprite(&self, addr: u16) -> Option<u32> {
        self.chr_phys(addr)
    }

    /// HD-pack tile identity: the ABSOLUTE post-banking offset into CHR-ROM for a
    /// pattern-space address `$0000-$1FFF` (`Some(offset)`), or `None` for CHR-RAM
    /// (content-hashed instead). `tile_index = offset / 16` is the key Mesen uses
    /// for CHR-ROM `<tile>` replacements. Default `None` so an unported mapper
    /// falls back to the content-hash path (no worse than before); the common
    /// CHR-ROM mappers override it by exposing their internal CHR mapping.
    ///
    /// The offset is into the chip the board was built with. For a few boards
    /// [`crate::parse`] fills a very small CHR-ROM up (v3.8.4, `least_rom`), and it can then
    /// lie past the end of [`crate::Cartridge::chr_rom`], which is what the file has.
    fn chr_phys(&self, _addr: u16) -> Option<u32> {
        None
    }

    /// v3.1.0 (`T-SPRITE-LIMIT`) — whether [`Self::ppu_read`] and
    /// [`Self::ppu_read_sprite`] on `$0000-$1FFF` change nothing but return a
    /// byte. `true` (the default) lets the PPU's "disable sprite limit" option
    /// make extra, display-only pattern reads on this board.
    ///
    /// Override to `false` for any board whose CHR read has an effect: a latch
    /// that switches banks on a tile (MMC2, MMC4), an IRQ counter clocked by
    /// reads (the J.Y. ASIC), or address bits latched from the read (Bandai
    /// 96, Nanjing 163). `every_board_that_claims_pure_chr_reads_has_them`
    /// checks the claim against `save_state` for every mapper id, so a new
    /// impure board that keeps the default fails a test rather than letting
    /// the option change emulation.
    fn chr_reads_are_pure(&self) -> bool {
        true
    }

    /// v3.1.0 (`T-MMC3-NEC-OVERRIDE`, ACC-13) — force an MMC3's IRQ revision
    /// (`Some`), or return to the one its header selected (`None`). Returns
    /// whether this board is an MMC3 that applied it; every other board
    /// ignores it (the default). Lets an iNES 1.0 dump, which cannot name its
    /// MMC3 revision, run under the alternate (`Nec`) behaviour.
    fn set_mmc3_revision_override(&mut self, _revision: Option<crate::Mmc3Revision>) -> bool {
        false
    }

    /// v3.7.4 (wave 5, AO-12) — select the MMC5 die revision. Returns whether
    /// this board is an MMC5 that applied it; every other board ignores it
    /// (the default). [`crate::Mmc5Revision::Mmc5`], the letterless chip, is
    /// what every MMC5 board models unless told otherwise.
    fn set_mmc5_revision(&mut self, _revision: crate::Mmc5Revision) -> bool {
        false
    }

    /// Write a byte to the PPU address space `$0000-$3FFF`.
    fn ppu_write(&mut self, addr: u16, value: u8);

    /// Whether this board can answer nametable reads from its own memory, in any
    /// register state ([`Self::nametable_fetch`] returning `Some`).
    ///
    /// Such a board decides itself what each of the four tables shows, so a
    /// player's override to four screens has nothing to correct there (v3.8.0,
    /// ADR 0031). Fixed for the life of the board. `true` wherever the fetch can
    /// return a byte, which `nametable_peek_changes_nothing` checks.
    fn serves_nametables(&self) -> bool {
        false
    }

    /// Optionally synthesize a nametable byte for `addr` ($2000-$3EFF).
    ///
    /// When the mapper returns `Some(v)`, the PPU uses `v` directly and
    /// skips its CIRAM read. MMC5 uses this for "fill mode" (`$5105`
    /// per-1KiB selector value 0b11), where every nametable-byte fetch
    /// returns the fill tile (`$5106`) and every attribute-byte fetch
    /// returns a 2-bit attribute (`$5107`) replicated 4 ways.
    ///
    /// Default returns `None` (mapper does not synthesize; PPU reads CIRAM).
    fn nametable_fetch(&mut self, _addr: u16) -> Option<u8> {
        None
    }

    /// [`Self::nametable_fetch`] for inspection: the byte at `addr` with no
    /// side effects, and as the board maps it rather than as one fetch in
    /// progress sees it.
    ///
    /// A board overrides this when its fetch is not such a read: mapper 163
    /// latches PPU A9 from it, and the MMC5 substitutes `ExRAM` for whichever
    /// tile the PPU is on when that tile is in the vertical split. Every other
    /// board's fetch already is one, which `nametable_peek_changes_nothing`
    /// checks, so the default forwards to it.
    fn nametable_peek(&mut self, addr: u16) -> Option<u8> {
        self.nametable_fetch(addr)
    }

    /// The background's pattern byte at `addr` (`$0000-$1FFF`) for a view of a
    /// whole nametable.
    ///
    /// [`Self::ppu_peek`] answers what a read would return at this instant. On
    /// the MMC5 that follows the CHR bank latched for the tile being drawn, so
    /// a view drawn with it changes with the dot the emulation stopped on.
    /// This answers for the main background whatever tile is in progress. No
    /// side effects.
    fn bg_pattern_peek(&self, addr: u16) -> u8 {
        self.ppu_peek(addr)
    }

    /// The byte the PPU fetches at `addr` inside the board's split-screen
    /// region, for inspection: `$0000-$1FFF` patterns, `$2000-$23FF` the
    /// region's own nametable and attributes. `None` while the board has no
    /// split enabled, and on a board that does not implement this (the default).
    /// No side effects.
    fn split_region_peek(&self, _addr: u16) -> Option<u8> {
        None
    }

    /// Optionally absorb a nametable write for `addr` ($2000-$3EFF) directly
    /// into mapper-resident storage.
    ///
    /// Returns `true` if the mapper consumed the write (PPU should NOT also
    /// write its CIRAM). MMC5 uses this for ExRAM-mapped nametables and for
    /// fill mode (where writes are silently dropped).
    ///
    /// Default returns `false` (PPU continues with the CIRAM write path).
    fn nametable_write(&mut self, _addr: u16, _value: u8) -> bool {
        false
    }

    /// Optionally provide per-tile extended attribute + CHR-bank override for
    /// the BG tile currently being fetched.
    ///
    /// `v` is the PPU's loopy-v register value at NT-byte fetch time
    /// (`fetch_nt`); the lower 12 bits encode the 32x30 tile coordinate.
    /// MMC5 in `$5104` mode 01 returns `Some` here. The PPU uses the
    /// returned palette to override the AT byte. The mapper itself caches
    /// the `chr_bank` internally so that the subsequent BG pattern fetches
    /// (`ppu_read` calls during the same 8-dot fetch group) consult it
    /// instead of the standard BG bank registers.
    ///
    /// Default returns `None` (no extended attribute mode active).
    fn peek_ex_attribute(&mut self, _v: u16) -> Option<ExAttribute> {
        None
    }

    /// Optionally redirect a BG fetch group into a vertical split-screen
    /// "alt region".
    ///
    /// Called by the PPU at the NT-byte fetch boundary of each 8-dot BG
    /// fetch group, once per tile column (32 times per visible scanline).
    /// `scanline_y` is the current visible-scanline index in 0..=239 (the
    /// pre-render line passes 0 here to keep the path branchless). `coarse_x`
    /// is the loopy-v coarse-X (0..=31) for the tile about to be fetched.
    ///
    /// Returning `Some(state)` instructs the PPU to use the supplied
    /// `nt_addr` / `at_addr` / `fine_y` instead of those derived from `v`,
    /// and instructs the mapper to internally latch the CHR bank for the
    /// pattern fetches that immediately follow.
    ///
    /// Default returns `None`.
    fn bg_split_state(&mut self, _scanline_y: u16, _coarse_x: u16) -> Option<BgSplitState> {
        None
    }

    /// Resolve a nametable address in `$2000-$3EFF` to a CIRAM offset in
    /// `0..0x800`. The PPU owns the 2 KiB CIRAM and uses this hook to apply
    /// per-mapper mirroring without giving the mapper direct access to the
    /// console-side VRAM.
    ///
    /// Default impl applies the mirroring reported by [`Mapper::current_mirroring`]
    /// via [`crate::Mirroring::physical_bank`]. A four-screen board needs no
    /// override: while it reports [`crate::Mirroring::FourScreen`] and leaves
    /// [`Self::nametable_fetch`] alone, the bus answers `$2800-$2FFF` from 2 KiB
    /// of its own and this hook is asked only for `$2000-$27FF` (v3.8.0).
    #[allow(clippy::cast_possible_truncation)]
    fn nametable_address(&self, addr: u16) -> u16 {
        const NAMETABLE_SIZE: u16 = 0x0400;
        let table = ((addr.wrapping_sub(0x2000)) / NAMETABLE_SIZE) & 0x03;
        let local = addr & (NAMETABLE_SIZE - 1);
        // `physical_bank` always returns 0 or 1; the truncation is a no-op.
        let physical = self.current_mirroring().physical_bank(table as u8) as u16;
        physical * NAMETABLE_SIZE + local
    }

    /// Notify of a PPU A12 line transition. Default no-op; MMC3 / MMC5
    /// override this for IRQ counter clocking.
    fn notify_a12(&mut self, _level: bool) {}

    /// Notify of a PPU A12 line transition with the current sub-dot of
    /// the host CPU cycle (0 / 1 = M2-low half; 2 = M2-high half).
    /// Default impl falls through to [`Self::notify_a12`] so existing
    /// mappers compile unchanged; MMC3 overrides this for the
    /// M2-phase-aware IRQ-output propagation delay required by
    /// `mmc3_test_2/4-scanline_timing` sub-test #3 (C1 step B4 successor).
    fn notify_a12_at_sub_dot(&mut self, level: bool, _sub_dot: u8) {
        self.notify_a12(level);
    }

    /// Notify of a CPU cycle. Default no-op; VRC2/4/6, FME-7, Namco 163
    /// override this for IRQ counter clocking.
    fn notify_cpu_cycle(&mut self) {}

    /// The console's RESET button (a soft reset, not a power cycle).
    ///
    /// A cartridge sees reset only on the boards that wire the CIC's reset
    /// line, or /RESET itself, into their logic, so the default does nothing
    /// and almost every board keeps its registers across a reset, exactly as
    /// on a console. The boards that clear something are documented per page:
    /// mapper 37's outer latch (`INES_Mapper_037.md`), mapper 45's outer
    /// registers, NES-EVENT's PRG lock (mapper 105), the 76-in-1 BMC's two
    /// registers (mapper 226, since v2.9.8), Action 52's register
    /// (mapper 228), the 22-in-1's chip toggle (mapper 230, v3.2.0, where
    /// RESET is the mode switch), and the Golden Game multicart's register
    /// (mapper 235, v3.2.0). Added in v2.9.6; a power cycle rebuilds the mapper
    /// instead and never calls this.
    fn reset(&mut self) {}

    /// A power cycle, for the devices the bus keeps because it has no ROM image to build
    /// another from: the Disk System and the NSF player (v3.8.3). Everything volatile is
    /// as at power-on; what is on a disk stays.
    fn power_cycle(&mut self) {}

    /// Notify the mapper of the APU frame-counter events fired on the
    /// current CPU cycle (quarter-frame envelope clock, half-frame length
    /// clock). Only an on-cart audio extension that re-uses the 2A03 frame
    /// counter cadence would handle this; no in-tree board does since v3.7.4,
    /// when MMC5 audio moved onto its own M2/7424 divider. Default no-op.
    fn notify_frame_event(&mut self, _events: MapperFrameEvents) {}

    /// v3.5.0 — whether this board wants [`Self::notify_ppu_read`].
    ///
    /// The PPU reports every one of its memory reads, roughly 170 per
    /// rendered line, and almost no board cares. The bus caches this answer
    /// beside [`Self::caps`] and skips the dispatch entirely when it is
    /// `false`, so the hook costs the other boards one predictable branch
    /// per read and no virtual call. A board that overrides
    /// [`Self::notify_ppu_read`] MUST return `true` here, or it never hears
    /// a read. Constant per board type. Default `false`.
    fn snoops_ppu_reads(&self) -> bool {
        false
    }

    /// v3.5.0 — one PPU memory read at `addr` (`$0000-$3FFF`, the address
    /// the PPU drives), reported just before the read: background
    /// nametable / attribute / pattern fetches, sprite pattern fetches, the
    /// sprite window's garbage nametable reads, and `$2007` reads. Writes
    /// are not reported.
    ///
    /// The MMC5 detects scanlines from this stream and clears its in-frame
    /// flag on its absence (`nesdev_wiki/MMC5.xhtml`, "Scanline Detection
    /// and Scanline IRQ"). Delivered only when [`Self::snoops_ppu_reads`] is
    /// `true`. Never called by a debugger peek (`Self::nametable_fetch` and
    /// `Self::ppu_peek` stay side-effect-free). Default no-op.
    fn notify_ppu_read(&mut self, _addr: u16) {}

    /// v3.7.4 — the CPU is reading `$2007` (PPUDATA): called with `true`
    /// immediately before the PPU performs the read, and with `false`
    /// immediately after it.
    ///
    /// Outside rendering the PPU's memory read for a `$2007` access happens
    /// inside that bracket, so a board can tell it apart from a rendering
    /// fetch. (During rendering the buffer reload lands a few dots later, from
    /// the fetch on the bus; it falls outside the bracket.) Only mapper 185
    /// uses it: for submapper 0, the wiki recommends "Disable `CHR-ROM` for
    /// the first two reads from `$2007` after a reset and then enable it"
    /// (`https://www.nesdev.org/wiki/INES_Mapper_185`). A `$2007` read is
    /// rare, so the call is unconditional. Default: nothing.
    fn notify_ppu_data_read(&mut self, _active: bool) {}

    /// Notify the mapper that the PPU is starting a new rendered scanline.
    ///
    /// Called by the PPU at dot 0 of each visible scanline and of the
    /// pre-render line, before any tile fetches happen, whether or not the
    /// PPU is rendering. Until v3.5.0 the MMC5 counted scanlines from it,
    /// which put its counter a line ahead of the chip; it now detects lines
    /// from [`Self::notify_ppu_read`] and uses this only to bound the window
    /// in which a pattern fetch is a background fetch (its 8x16 CHR-set
    /// choice).
    ///
    /// Default is a no-op.
    fn notify_scanline_start(&mut self) {}

    /// Notify the mapper that the PPU has entered vertical blank.
    ///
    /// The MMC5 closes the background-fetch window of
    /// [`Self::notify_scanline_start`] here. (Its `$5204` in-frame flag no
    /// longer follows this since v3.5.0: it clears when the PPU stops
    /// reading.) Default no-op.
    fn notify_vblank(&mut self) {}

    /// v2.0.0 beta.5 (Vs. `DualSystem`): provision the board's shared 2 KiB
    /// work RAM at `$6000-$7FFF` (mirrored across the 8 KiB window — MAME
    /// `vsnes.cpp`: `map(0x6000, 0x67ff).mirror(0x1800).ram()`). Only the
    /// Vs. System board (mapper 99) implements this — the `DualSystem`
    /// cabinets carry a 2 KiB RAM shared between the two consoles, absent
    /// on `UniSystem` carts (whose `$6000` window stays open bus,
    /// byte-identically). Called by the `VsDualSystem` wrapper at
    /// construction on both consoles: each console holds its own COPY, and
    /// the wrapper converges the copies by draining the write log (below)
    /// after every stepped instruction — MAME's fully-shared
    /// `.share("nvram")` model at soft-lockstep granularity. Default no-op.
    fn enable_vs_dual_wram(&mut self) {}

    /// v2.0.0 beta.5 (Vs. `DualSystem`): mark this mapper instance as the
    /// cabinet's SUB console — it banks the second 32 KiB PRG half and the
    /// upper CHR pages (the two CPUs run DIFFERENT programs; MAME
    /// `balonfgt` loads distinct `sub`-region ROMs, Mesen2 uses
    /// `prgOuter = IsVsMainConsole() ? 0 : 4`). Applied by the
    /// `VsDualSystem` wrapper at construction, like the bus's sub
    /// identity. Default no-op.
    fn set_vs_dual_sub(&mut self) {}

    /// v2.0.0 beta.5 (Vs. `DualSystem`): drain this console's shared-WRAM
    /// write log — every `(offset, value)` the CPU wrote to the window
    /// since the last drain, in order — by APPENDING into `dst` (never
    /// clearing it first). The wrapper replays them into the partner's
    /// copy ([`Self::apply_vs_dual_wram_write`]), which is what makes the
    /// RAM behave as ONE memory. Which console may reach it, and when, is the
    /// bus's to say (v3.8.0): the board sees only the accesses that get through.
    ///
    /// Implementations MUST drain their internal log via `Vec::drain`
    /// (or equivalent) rather than replacing it, so the log's own
    /// allocated capacity is retained across calls — `pump_comms` calls
    /// this after EVERY stepped instruction on a `DualSystem` cart, so a
    /// reallocating drain here is a real hot-path allocation, not a
    /// theoretical one. Default: no-op (boards without the dual WRAM).
    fn drain_vs_dual_wram_writes(&mut self, dst: &mut Vec<(u16, u8)>) {
        let _ = dst;
    }

    /// Convenience wrapper around [`Self::drain_vs_dual_wram_writes`] for
    /// callers that don't already hold a reusable buffer (diagnostics,
    /// tests) — NOT used by the hot `pump_comms` path, which owns and
    /// reuses its own scratch buffer instead.
    fn take_vs_dual_wram_writes(&mut self) -> Vec<(u16, u8)> {
        let mut writes = Vec::new();
        self.drain_vs_dual_wram_writes(&mut writes);
        writes
    }

    /// v2.0.0 beta.5 (Vs. `DualSystem`): replay one partner-console write
    /// into this console's copy of the shared WRAM (see
    /// [`Self::take_vs_dual_wram_writes`]). Does NOT re-log the write (no
    /// echo loop). Default no-op.
    fn apply_vs_dual_wram_write(&mut self, offset: u16, value: u8) {
        let _ = (offset, value);
    }

    /// v2.0.0 beta.5 (Vs. `DualSystem`): take the console's shared-WRAM copy
    /// (used by the wrapper's snapshot-restore normalization — the two
    /// copies are re-converged from one buffer after a restore). Returns
    /// `None` on boards without the dual WRAM. Default `None`.
    fn take_vs_dual_wram(&mut self) -> Option<alloc::boxed::Box<[u8]>> {
        None
    }

    /// v2.0.0 beta.5 (Vs. `DualSystem`): install a shared-WRAM copy (the
    /// other half of the restore normalization). Default no-op.
    // The `Box` is the interface contract (ownership of the one buffer
    // moves between the two consoles' mappers without copying) — the
    // default impl merely drops it, which trips `boxed_local` spuriously.
    #[allow(clippy::boxed_local)]
    fn set_vs_dual_wram(&mut self, wram: alloc::boxed::Box<[u8]>) {
        let _ = wram;
    }

    /// Returns `true` if the mapper is currently asserting an IRQ.
    fn irq_pending(&self) -> bool {
        false
    }

    /// Acknowledge a pending IRQ. Default no-op; mappers that latch IRQ state
    /// override this.
    fn irq_acknowledge(&mut self) {}

    /// Return one signed audio sample for mappers with on-cart audio
    /// (VRC6/7, MMC5, Sunsoft 5B, Namco 163, FDS). Default returns silence.
    ///
    /// **`i32`, widened from `i16` in v2.2.3 (A1).** The bus scales this by
    /// `/ 65536.0` into roughly the same `[-0.5, 0.5]` range as the APU mixer's
    /// own output, so the old `i16` return capped a chip's representable level
    /// at `32767 / 65536 ≈ 0.5`. That was fine for every board except the
    /// Sunsoft 5B, whose logarithmic DAC needs ~2.4x the 2A03 pulse at full
    /// volume (~3.6x until v3.8.0) — and three simultaneous full-volume tones (Gimmick!, Hebereke)
    /// several times more. The 5B's absolute level was therefore a documented,
    /// deliberately un-calibrated gap purely because the return type could not
    /// hold it. Widening the type is what unblocks it; see
    /// `docs/accuracy-ledger.md` §Expansion-audio levels and `SUNSOFT5B_MIX_SCALE`.
    ///
    /// Boards other than the 5B return exactly the values they always did —
    /// the widening is representational only and changes no mixed output.
    fn mix_audio(&mut self) -> i32 {
        0
    }

    /// v2.8.0 Phase 4 — the mapper's per-CPU-cycle capability flags.
    ///
    /// The bus fans four virtual calls out to the mapper EVERY CPU cycle
    /// (~30 k/frame each): [`Self::notify_cpu_cycle`], [`Self::mix_audio`],
    /// [`Self::notify_frame_event`], and [`Self::irq_pending`]. For most
    /// boards all four are the default no-ops, so the bus caches these
    /// flags at construction and skips the dispatch entirely.
    ///
    /// The contract is mechanical: a flag may be `false` ONLY when the
    /// mapper does not override the corresponding default method (skipping
    /// a default no-op is provably byte-identical). The default returns
    /// [`MapperCaps::ALL`], so an unannotated mapper keeps every dispatch —
    /// always correct, just slower.
    fn caps(&self) -> MapperCaps {
        MapperCaps::ALL
    }

    /// Returns the mapper's current effective mirroring layout.
    ///
    /// Most mappers report the static mirroring set in the cartridge header;
    /// mappers with runtime mirroring control (MMC1, MMC3, `AxROM`, ...) report
    /// the live state.
    fn current_mirroring(&self) -> Mirroring;

    /// Whether this mapper's nametable mirroring is **hardwired by the
    /// cartridge** (solder pads / the iNES header bit) rather than controlled
    /// by the mapper's own registers at runtime.
    ///
    /// This gates whether an *external* mirroring correction (e.g. a per-game
    /// database entry, applied via `Nes::set_mirroring_override`) may
    /// be honored. A static override is only meaningful for a hardwired board
    /// whose header bit can be *wrong*; forcing a static mirroring onto a mapper
    /// that switches mirroring itself (MMC1/3/5, `AxROM`, VRC, Sunsoft FME-7,
    /// Namco 163, …) **corrupts** its rendering — e.g. `AxROM`'s mid-frame
    /// single-screen A↔B flip that draws Wizards & Warriors' status bar, whose
    /// GoodNES-derived game-DB row lists a spurious `Horizontal` that, when
    /// force-applied, blanks the bottom of the screen and hangs the game.
    ///
    /// Default: `false` (assume the mapper controls its own mirroring). This is
    /// the **safe** default — a mapper that omits an annotation merely declines
    /// a rarely-needed, cosmetic header correction; it can never break a working
    /// game. Only the classic fixed-mirroring discrete boards (`NROM`, `UxROM`,
    /// `CNROM`, `GxROM`, …) override this to `true`.
    fn has_hardwired_mirroring(&self) -> bool {
        false
    }

    // --- Optional Famicom Disk System (FDS) disk interface ---
    //
    // Only the FDS device (`fds::Fds`) overrides these; every other mapper uses
    // the default no-op / empty impls. The bus and `Nes` surface them so a
    // frontend can drive side-swap and persist a modified disk without
    // downcasting the `Box<dyn Mapper>`.

    /// Number of disk sides in the inserted image (0 for non-FDS mappers).
    fn disk_side_count(&self) -> usize {
        0
    }

    /// The currently inserted disk side index, or `None` when ejected (or for
    /// non-FDS mappers).
    fn inserted_disk_side(&self) -> Option<usize> {
        None
    }

    /// Insert disk side `i` (`Some`) or eject the disk (`None`). No-op for
    /// non-FDS mappers; an out-of-range index is ignored by the FDS device.
    fn set_disk_side(&mut self, _side: Option<usize>) {}

    /// Returns a reference to the mapper's internal SRAM/PRG-RAM.
    /// By default, returns an empty slice if unsupported.
    fn sram(&self) -> &[u8] {
        &[]
    }

    /// Returns a mutable reference to the mapper's internal SRAM/PRG-RAM.
    /// By default, returns an empty mutable slice if unsupported.
    fn sram_mut(&mut self) -> &mut [u8] {
        &mut []
    }

    /// v3.7.2 — where [`Self::sram`] sits on the CPU bus at power-on: the
    /// address of byte 0 and how many bytes from there are mapped
    /// contiguously. Consumers that describe the cartridge RAM by CPU
    /// address (the libretro memory map, which `RetroAchievements` and cheat
    /// searches read) use it instead of assuming `$6000`.
    ///
    /// Default: `($6000, 8 KiB)`, the stock PRG-RAM window, which is right
    /// for every board whose `sram()[0]` is read at `$6000` (a board that
    /// banks its RAM shows bank 0 there at power-on). A board whose window
    /// starts elsewhere must override it: mapper 199 (FS309) maps the low
    /// 12 KiB of its 32 KiB RAM at `$5000-$7FFF`, so its `sram()[0]` is
    /// `$5000`. The FDS RAM adapter keeps the default here; its 32 KiB
    /// `$6000-$DFFF` window is a property of the disk system, which the
    /// libretro core already recognises (`Nes::disk_side_count`) and
    /// describes itself. Constant per board; not part of the save state.
    fn sram_cpu_window(&self) -> (u16, usize) {
        (0x6000, 0x2000)
    }

    /// The cartridge's non-volatile data: what a battery save persists and a
    /// power cycle keeps. For almost every board that is its battery-backed
    /// RAM, [`Self::sram`], and the default says so.
    ///
    /// Self-flashable boards differ (v2.9.6). GTROM and a flashable UNROM 512
    /// save by rewriting their own PRG flash, so their save is the flash image,
    /// and they have no RAM at `$6000` at all. Keeping the two apart is the
    /// point. `sram()` goes on meaning "the RAM in the `$6000` window", which
    /// the open-bus rule, the libretro memory map and `RetroAchievements` all
    /// rely on. Only the save paths read this.
    fn save_data(&self) -> &[u8] {
        self.sram()
    }

    /// Mutable [`Self::save_data`], for loading a save.
    fn save_data_mut(&mut self) -> &mut [u8] {
        self.sram_mut()
    }

    /// Whether a battery file of `len` bytes is one this board can load
    /// ([`Self::load_save_data`]). By default exactly [`Self::save_data`]'s
    /// length. A board whose save grew in a release also accepts the earlier
    /// length, so the file an earlier release wrote still loads: mapper 157
    /// with the cartridge's own X24C01 (v3.4.0, `T-DATACH-EXT-EEPROM-BATTERY`)
    /// takes the 256-byte main-unit-only save v3.3.0 wrote as well as its
    /// 384-byte image. A host checks this BEFORE reading a file in full, so a
    /// file of a refused size never allocates (the desktop's metadata check).
    fn accepts_save_len(&self, len: usize) -> bool {
        len == self.save_data().len()
    }

    /// The length of an earlier release's save that is longer than today's and still loads
    /// (v3.8.3): an MMC1 board with two RAM chips saved both, and one has the battery. The
    /// board takes its part of such a file; a host keeps the file as it was beside the new
    /// one. Since v3.8.4 also an MMC5's under an iNES 1.0 header, which the `MiSTer` core
    /// writes with all of the RAM.
    fn longer_save_len(&self) -> Option<usize> {
        None
    }

    /// How many bytes at the start of [`Self::save_data`] are an adapter's that several
    /// cartridges share, and not this cartridge's own (v3.8.3): the Datach main unit's.
    fn shared_save_len(&self) -> usize {
        0
    }

    /// Load a battery file into [`Self::save_data`]. Returns `false`, and
    /// changes nothing, when [`Self::accepts_save_len`] refuses its length.
    /// The default copies an exact-length file ([`load_save_data_exact`]); a
    /// board that accepts an earlier, shorter layout decides where its bytes
    /// go and what the rest becomes. Every host loads a save through this
    /// (v3.4.0) rather than `save_data_mut().copy_from_slice`, so a board's
    /// earlier layout is handled once, here, and not in each frontend.
    fn load_save_data(&mut self, bytes: &[u8]) -> bool {
        load_save_data_exact(self, bytes)
    }

    /// Return the save data to the state of a cartridge that has never been
    /// saved to. That is zeroed RAM by default. On a flash board it is the PRG
    /// image as loaded, since a zero-filled flash would be a ROM with no
    /// program in it. A power-on movie calls this (`power_on_for_movie`).
    fn clear_save_data(&mut self) {
        self.save_data_mut().fill(0);
    }

    /// Whether [`Self::save_data`] may have changed since the last
    /// [`Self::clear_save_data_dirty`] (or since the board was built).
    ///
    /// `None` -- the default -- means "not tracked": the battery writer then
    /// compares the bytes, as it always has. A board that returns `Some` lets
    /// the writer SKIP that comparison while it reports `Some(false)`
    /// (`BatteryPolicy::differs`), which matters for the two self-flashable
    /// boards whose save data is the whole multi-hundred-KiB PRG image. So
    /// `Some(false)` is a promise: every path that can change the save data
    /// -- a program write, [`Self::save_data_mut`], [`Self::clear_save_data`]
    /// and [`Self::load_state`] -- must set the flag, or a change is never
    /// saved. Added in v3.2.0.
    fn is_save_data_dirty(&self) -> Option<bool> {
        None
    }

    /// Mark the save data clean (see [`Self::is_save_data_dirty`]). The
    /// desktop and web battery writers call it whenever they have compared or
    /// copied the live bytes, and after attaching a save (v3.3.0,
    /// `T-SAVE-DIRTY-CLEAR`; nothing called it before, so a tracked board
    /// stayed dirty after its first change). Default: nothing.
    fn clear_save_data_dirty(&mut self) {}

    /// Start recording the diagnostic FDS read-stream trace (off by default;
    /// observation-only). No-op for non-FDS mappers. See [`crate::FdsTraceRec`].
    fn enable_fds_trace(&mut self) {}

    /// Drain the accumulated FDS read-stream trace records (empty for non-FDS
    /// mappers / when tracing was never enabled).
    fn take_fds_trace(&mut self) -> Vec<crate::FdsTraceRec> {
        Vec::new()
    }

    /// v3.7.4 — the MMC5 raw-PCM channel as an observer sees it: the 8-bit DAC
    /// level and the PCM IRQ's trip latch, as `(dac, irq_trip)`. `None` for
    /// every board without that channel (the default).
    ///
    /// Read-only and side-effect-free: unlike a `$5010` read it acknowledges
    /// nothing, so polling it cannot perturb emulation and the determinism
    /// contract holds. Emulation never calls it (the bus only forwards it to
    /// `Nes::debug_pcm_dac`); it exists for the `mmc5_pcmread` harness probe,
    /// which polls it once per CPU instruction to record every DAC change. Not
    /// on any hot path, so it costs nothing in a build that never asks.
    #[must_use]
    fn debug_pcm_dac(&self) -> Option<(u8, bool)> {
        None
    }

    /// Re-serialize the (possibly-modified) disk image to its byte layout for
    /// host persistence. Returns an empty vector for non-FDS mappers.
    fn disk_image_bytes(&self) -> Vec<u8> {
        Vec::new()
    }

    /// Whether the disk image has unsaved writes. Always `false` for non-FDS
    /// mappers.
    fn disk_is_dirty(&self) -> bool {
        false
    }

    /// Clear the disk dirty flag (a host calls this after persisting). No-op
    /// for non-FDS mappers.
    fn clear_disk_dirty(&mut self) {}

    /// Why the disk image does not hold the last thing written to the disk, if
    /// that has happened since the last call: the medium was left damaged, so the
    /// image from before the write was kept. For a host's log. Always `None` for
    /// non-FDS mappers.
    fn take_disk_save_refusal(&mut self) -> Option<&'static str> {
        None
    }

    /// v3.8.2 — record why the writes of a disk that is about to go for good
    /// (the game is closed, the console given to a session) are not in
    /// [`Self::disk_image_bytes`], for [`Self::take_disk_save_refusal`] to tell.
    /// The drive does it when the motor stops or the side is taken out, which a
    /// closed game never comes to. Changes nothing but the report.
    fn note_disk_going(&mut self) {}

    /// v3.8.2 — where the report stands, for a host that runs frames it then
    /// takes back ([`DiskRefusal`]).
    fn disk_refusal(&self) -> DiskRefusal {
        DiskRefusal::default()
    }

    /// Put back what [`Self::disk_refusal`] gave.
    fn set_disk_refusal(&mut self, _refusal: DiskRefusal) {}

    /// Mark the inserted disk read-only (`true`) or writable (`false`). No-op
    /// for non-FDS mappers.
    fn set_disk_write_protected(&mut self, _protected: bool) {}

    // --- Optional NSF music-player interface ---
    //
    // Only the NSF player (`nsf::NsfMapper`) overrides these; every other mapper
    // uses the default 0 / no-op impls. The bus and `Nes` surface them so a
    // frontend can drive track selection without downcasting the boxed mapper.

    /// Number of selectable songs (0 for a non-NSF mapper).
    fn nsf_song_count(&self) -> u8 {
        0
    }

    /// The currently-selected 0-based song (0 for a non-NSF mapper).
    fn nsf_current_song(&self) -> u8 {
        0
    }

    /// Select a 0-based song. Returns `true` if this is an NSF mapper (so the
    /// caller knows to re-run the reset that re-vectors into the driver's
    /// `init`). Default no-op returning `false`.
    fn nsf_set_song(&mut self, _song: u8) -> bool {
        false
    }

    /// Whether this cartridge has a barcode reader the player can scan
    /// with. Only the Datach Joint ROM System (mapper 157) does. Default
    /// `false`. Added in v3.2.0.
    fn has_barcode_reader(&self) -> bool {
        false
    }

    /// Present `code` to the barcode reader, as if a card were swiped past
    /// it, starting on the next CPU cycle and replacing any scan in flight.
    /// Returns `false` (and does nothing) on a board without a reader. The
    /// stream is timed in CPU cycles and saved with the mapper state; see
    /// `datach_barcode.rs`. Added in v3.2.0.
    fn scan_barcode(&mut self, _code: &crate::Barcode) -> bool {
        false
    }

    /// Whether a barcode scan is still being presented. Default `false`.
    fn barcode_scan_in_progress(&self) -> bool {
        false
    }

    /// Encode the mapper's mutable state into a tagged save-state blob.
    fn save_state(&self) -> Vec<u8>;

    /// Decode a previously [`Mapper::save_state`] blob back into the mapper.
    ///
    /// # Errors
    ///
    /// Returns [`MapperError`] when the blob is truncated, has the wrong
    /// version tag, or otherwise fails internal consistency checks.
    fn load_state(&mut self, data: &[u8]) -> Result<(), MapperError>;

    /// v3.8.2 — how the state loaded last arranged its two screens, if this
    /// cartridge has four and the state is from before its header said so
    /// (`T-GAMEDB-MIRRORING-206`). The nametables are in the console, so the bus
    /// lays them out by it. The answer is for that one restore: asking takes it, and
    /// it is `None` after any other state.
    fn take_two_screens_of_the_state(&mut self) -> Option<crate::cartridge::Mirroring> {
        None
    }

    /// Surface read-only debug info for the UI. Override per mapper to
    /// expose bank registers, IRQ counters, etc. Default returns a
    /// minimal entry naming the mapper id.
    fn debug_info(&self) -> MapperDebugInfo {
        // The bus fills the cartridge-level metadata fields (submapper, tier,
        // sizes, battery, irq_kind, expansion_audio) — see
        // `Bus::mapper_debug_info` — so they default here (v1.5.0 I8).
        MapperDebugInfo {
            mapper_id: 0,
            name: "(unknown)".into(),
            mirroring: mirroring_name(self.current_mirroring()),
            prg_banks: Vec::new(),
            chr_banks: Vec::new(),
            irq_state: Vec::new(),
            extra: Vec::new(),
            ..Default::default()
        }
    }

    /// v3.7.0 (`T-HACK-BPS-RECORDER`, live ROM writes) — the board's PRG-ROM
    /// as one mutable buffer whose byte `i` is byte `i` of the image's PRG-ROM
    /// section, or `None` when this board cannot offer that.
    ///
    /// The debugger's live ROM editor writes through this, one byte at a time,
    /// between frames (`SystemBus::debug_poke_prg_rom`, `debug-hooks`-gated);
    /// nothing in the emulation calls it, so a board's behaviour is unchanged
    /// whether or not it overrides it. The contract an override promises:
    ///
    /// - **Image offsets.** The slice is the cartridge's `prg_rom` exactly as
    ///   parsed: same length, same order, no padding, no mirrored copy. That
    ///   is what lets one offset mean the same byte in the core, in the
    ///   frontend's `PatchRecorder` and in the BPS patch it writes.
    /// - **The live buffer.** It is the buffer [`Self::cpu_read`] reads, so a
    ///   byte written here is the byte the CPU fetches at whatever address the
    ///   current banking maps it to, from the next access on. No board caches
    ///   a decoded copy of PRG, so there is nothing to invalidate.
    /// - **ROM only.** A board whose PRG is writable by the game itself (the
    ///   self-flashing GTROM and UNROM 512 boards, a copier's DRAM) keeps the
    ///   default: an edit there would land in the battery save the board
    ///   writes, which is the game's data, not the ROM's.
    ///
    /// `every_rom_buffer_a_board_offers_is_the_image_and_the_live_one` checks
    /// the first two promises for every mapper number the parser builds, and
    /// pins the set of numbers that keep the default.
    fn debug_prg_rom_mut(&mut self) -> Option<&mut [u8]> {
        None
    }

    /// v3.7.0 — the CHR-ROM counterpart of [`Self::debug_prg_rom_mut`]:
    /// `Some` only when the board's pattern data IS ROM from the image
    /// (`None` on a CHR-RAM board, where `ppu_write` already edits it and the
    /// image holds no CHR to patch), and the slice is the buffer
    /// [`Self::ppu_read`] reads, so the edited tile is drawn from the next
    /// fetch on.
    fn debug_chr_rom_mut(&mut self) -> Option<&mut [u8]> {
        None
    }
}

/// The shape every [`Mapper::debug_prg_rom_mut`] / [`Mapper::debug_chr_rom_mut`]
/// override shares: the buffer when it holds ROM from the image (`is_rom`) and
/// is not empty, else `None` (a CHR-RAM board, or a board built with no CHR).
#[must_use]
pub(crate) fn debug_rom_slice(buf: &mut [u8], is_rom: bool) -> Option<&mut [u8]> {
    (is_rom && !buf.is_empty()).then_some(buf)
}

/// The default [`Mapper::load_save_data`].
///
/// Copy `bytes` into [`Mapper::save_data_mut`] when the lengths match
/// exactly, and change nothing (returning `false`) otherwise. A partial copy would mix two saves,
/// and a file of another size is more likely another game's or another
/// emulator's than a truncated one of ours. Public so an override can fall
/// back to it for the lengths it does not treat specially.
pub fn load_save_data_exact<M: Mapper + ?Sized>(m: &mut M, bytes: &[u8]) -> bool {
    let dst = m.save_data_mut();
    if dst.len() != bytes.len() {
        return false;
    }
    dst.copy_from_slice(bytes);
    true
}

/// Helper for mapper `debug_info` overrides.
#[must_use]
pub const fn mirroring_name(m: Mirroring) -> &'static str {
    match m {
        Mirroring::Horizontal => "Horizontal",
        Mirroring::Vertical => "Vertical",
        Mirroring::SingleScreenA => "SingleScreen (A)",
        Mirroring::SingleScreenB => "SingleScreen (B)",
        Mirroring::FourScreen => "FourScreen",
        Mirroring::MapperControlled => "MapperControlled",
    }
}

#[cfg(test)]
mod caps_tests {
    use super::MapperCaps;
    use crate::{Mapper, parse};
    use alloc::{boxed::Box, vec, vec::Vec};

    /// Build a minimal iNES image for `mapper_id` (32 KiB PRG + 8 KiB CHR —
    /// 32 KiB satisfies every family probed below, incl. `AxROM`'s
    /// 32-KiB-multiple requirement).
    fn synth_rom(mapper_id: u8) -> Vec<u8> {
        let mut rom = vec![
            b'N',
            b'E',
            b'S',
            0x1A,
            2, // 32 KiB PRG
            1, // 8 KiB CHR
            (mapper_id << 4),
            (mapper_id & 0xF0),
        ];
        rom.resize(16, 0);
        rom.resize(16 + 32 * 1024 + 8 * 1024, 0);
        rom
    }

    fn caps_of(mapper_id: u8) -> MapperCaps {
        let (_cart, mapper): (_, Box<dyn Mapper>) =
            parse(&synth_rom(mapper_id)).expect("synth rom parses");
        mapper.caps()
    }

    /// v3.1.0 (`T-SPRITE-LIMIT`): every board that reports
    /// `chr_reads_are_pure` really has pure CHR reads. The PPU's "disable
    /// sprite limit" option makes extra pattern reads exactly where this is
    /// `true`, so a wrong `true` would let a display option change emulation.
    ///
    /// For every mapper id the parser builds from a synthetic ROM (iNES ids
    /// 0-255 and NES 2.0 ids 256-4095), read all of CHR through both entry
    /// points and require `save_state` to be unchanged. The five boards that
    /// report `false` were found by a scan of every `ppu_read` body for writes
    /// to `self` (v3.1.0); this test is what keeps a sixth from keeping the
    /// default. It cannot see state a board leaves out of `save_state`, which
    /// would already be a save-state defect of its own.
    #[test]
    fn every_board_that_claims_pure_chr_reads_has_them() {
        fn nes2_rom(id: u16) -> Vec<u8> {
            let [lo, hi] = id.to_le_bytes();
            let mut rom = synth_rom(lo);
            rom[7] = (rom[7] & 0xF0) | 0x08; // NES 2.0 identifier
            rom[8] = hi & 0x0F; // mapper bits 8-11
            rom
        }
        let mut checked = 0usize;
        let mut impure = Vec::new();
        for id in 0u16..4096 {
            let rom = u8::try_from(id).map_or_else(|_| nes2_rom(id), synth_rom);
            let Ok((_cart, mut mapper)) = parse(&rom) else {
                continue;
            };
            if !mapper.chr_reads_are_pure() {
                impure.push(id);
                continue;
            }
            let before = mapper.save_state();
            for addr in 0..0x2000u16 {
                let _ = mapper.ppu_read(addr);
                let _ = mapper.ppu_read_sprite(addr);
            }
            assert_eq!(
                before,
                mapper.save_state(),
                "mapper {id} reports pure CHR reads, but reading CHR changed its state"
            );
            checked += 1;
        }
        assert!(checked > 150, "only {checked} boards were checked");
        assert_eq!(
            impure,
            // v3.2.0: 165 (MMC3 + MMC2-style CHR latches). The Rainbow (682)
            // is pure here, at power-on: it counts sprite pattern reads only
            // in Sprite Extended Mode (`$4120` bit 5), and reports impure
            // only then (its own test).
            vec![9, 10, 35, 90, 96, 163, 165, 209, 211],
            "the impure set moved"
        );
    }

    /// v3.2.0: the bus skips `cpu_read_unmapped` in `$8000-$FFFF` for every
    /// board that does not declare `may_unmap_prg_rom`, so a board that can
    /// float that window and does not declare it would silently read ROM.
    /// Every parsable mapper number is driven through a spread of register
    /// writes, and after each one the window is asked; an undeclared `true`
    /// fails. The declared set is pinned too, so adding a board to it is a
    /// visible change. Each number is tried with CHR-ROM and again with
    /// CHR-RAM, since some boards (235 among them) refuse one or the other.
    #[test]
    fn only_declared_boards_unmap_prg_rom() {
        fn chr_ram_rom(id: u8) -> Vec<u8> {
            let mut rom = synth_rom(id);
            rom[5] = 0; // no CHR-ROM: CHR-RAM
            rom.truncate(16 + 32 * 1024);
            rom
        }
        let mut declared = Vec::new();
        let mut checked = 0usize;
        for id in 0u8..=255 {
            for rom in [synth_rom(id), chr_ram_rom(id)] {
                let Ok((_cart, mut mapper)) = parse(&rom) else {
                    continue;
                };
                if mapper.may_unmap_prg_rom() {
                    if !declared.contains(&id) {
                        declared.push(id);
                    }
                    continue;
                }
                for page in (0x8000u16..=0xFF00).step_by(0x100) {
                    for value in [0x00u8, 0x5A, 0xFF] {
                        mapper.cpu_write(page, value);
                        for addr in [0x8000u16, 0xA000, 0xC000, 0xE000, 0xFFFC] {
                            assert!(
                                !mapper.cpu_read_unmapped(addr),
                                "mapper {id} floats ${addr:04X} after writing ${value:02X} \
                                 to ${page:04X} but does not declare may_unmap_prg_rom"
                            );
                        }
                    }
                }
                checked += 1;
            }
        }
        assert!(checked > 150, "only {checked} boards were checked");
        assert_eq!(declared, vec![188, 228, 235], "the declared set moved");
    }

    /// v3.7.0 (live ROM writes): every buffer a board offers through
    /// `debug_prg_rom_mut` / `debug_chr_rom_mut` keeps the two promises the
    /// debugger's ROM editor and the BPS recorder rely on.
    ///
    /// 1. **Image offsets:** the slice equals the parsed cartridge's
    ///    `prg_rom` / `chr_rom`, byte for byte and length for length, filled
    ///    with a position-dependent pattern so a shifted, padded or mirrored
    ///    copy cannot pass.
    /// 2. **The live buffer:** complementing every byte of it changes what
    ///    `cpu_peek` (`$8000-$FFFF`) / `ppu_peek` (`$0000-$1FFF`) returns, at
    ///    one address at least, and every address that changed now reads the
    ///    complement of its old byte. A board that handed out a copy it does
    ///    not read would change nothing.
    ///
    /// Every iNES and NES 2.0 mapper number is tried at several ROM shapes,
    /// the first the parser accepts being used, and again with CHR-RAM, where
    /// no board may offer a CHR buffer. The numbers that offer no PRG buffer,
    /// and those that load CHR-ROM but offer no CHR buffer, are pinned, so a
    /// board that gains or loses support is a visible change.
    #[test]
    #[allow(clippy::too_many_lines)] // one sweep, two checks, two pinned sets
    fn every_rom_buffer_a_board_offers_is_the_image_and_the_live_one() {
        fn rom_of(id: u16, prg_16k: u8, chr_8k: u8) -> Vec<u8> {
            let [lo, hi] = id.to_le_bytes();
            let mut rom = vec![b'N', b'E', b'S', 0x1A, prg_16k, chr_8k, lo << 4, lo & 0xF0];
            if hi != 0 {
                rom[7] = (rom[7] & 0xF0) | 0x08; // NES 2.0
                rom.push(hi & 0x0F);
            }
            rom.resize(16, 0);
            let prg = usize::from(prg_16k) * 16 * 1024;
            let chr = usize::from(chr_8k) * 8 * 1024;
            // Position-dependent, so a shifted or mirrored copy differs.
            for i in 0..prg + chr {
                #[allow(clippy::cast_possible_truncation)]
                rom.push((i ^ (i >> 8) ^ (i >> 13).wrapping_mul(0x5B)) as u8);
            }
            rom
        }
        /// Whether complementing the buffer changes what `peek` returns, with
        /// every changed byte the complement of its old one. Tried at the
        /// power-on banking and, if that maps none of the buffer in (a mixed
        /// CHR-ROM / CHR-RAM MMC3 starts on its RAM banks), after each of a
        /// spread of register writes. The buffer is restored after each try.
        fn proves_live(
            mapper: &mut dyn Mapper,
            id: u16,
            chr: bool,
            range: core::ops::Range<u32>,
        ) -> bool {
            let peek = |m: &mut dyn Mapper, a: u32| {
                #[allow(clippy::cast_possible_truncation)]
                let a = a as u16;
                if chr { m.ppu_peek(a) } else { m.cpu_peek(a) }
            };
            let flip = |m: &mut dyn Mapper| {
                let buf = if chr {
                    m.debug_chr_rom_mut()
                } else {
                    m.debug_prg_rom_mut()
                };
                buf.expect("offered").iter_mut().for_each(|b| *b = !*b);
            };
            // Each page's even address with every register index, then its
            // odd address with a spread of values (an MMC3's bank select and
            // bank data; a latch board takes either as its one register).
            let writes = (0x8000u16..=0xFF00).step_by(0x100).flat_map(|page| {
                (0..8u8)
                    .flat_map(move |sel| [0x04u8, 0x08, 0x5A, 0xFF].map(move |v| (page, sel, v)))
            });
            for write in core::iter::once(None).chain(writes.map(Some)) {
                if let Some((page, sel, value)) = write {
                    mapper.cpu_write(page, sel);
                    mapper.cpu_write(page + 1, value);
                }
                let before: Vec<u8> = range.clone().map(|a| peek(mapper, a)).collect();
                flip(mapper);
                let mut changed = 0usize;
                for (a, &old) in range.clone().zip(&before) {
                    let new = peek(mapper, a);
                    if new != old {
                        assert_eq!(new, !old, "mapper {id}: ${a:04X} changed to something else");
                        changed += 1;
                    }
                }
                flip(mapper);
                if changed > 0 {
                    return true;
                }
            }
            false
        }
        let mut prg_ok = 0usize;
        let mut chr_ok = 0usize;
        let mut prg_none = Vec::new();
        let mut chr_none = Vec::new();
        for id in 0u16..4096 {
            // CHR-ROM shapes, smallest first, then CHR-RAM ones for the boards
            // (GTROM among them) that refuse CHR-ROM.
            let built = [(2u8, 1u8), (8, 16), (32, 32), (2, 0), (32, 0)]
                .into_iter()
                .find_map(|(p, c)| parse(&rom_of(id, p, c)).ok());
            let Some((cart, mut mapper)) = built else {
                continue;
            };
            match mapper.debug_prg_rom_mut() {
                None => prg_none.push(id),
                Some(prg) => {
                    assert_eq!(
                        *prg, *cart.prg_rom,
                        "mapper {id}: PRG buffer is not the image"
                    );
                    assert!(
                        proves_live(mapper.as_mut(), id, false, 0x8000..0x1_0000),
                        "mapper {id}: the PRG buffer is not the one the CPU reads"
                    );
                    prg_ok += 1;
                }
            }
            match mapper.debug_chr_rom_mut() {
                None if !cart.chr_rom.is_empty() => chr_none.push(id),
                None => {}
                Some(chr) => {
                    assert_eq!(
                        *chr, *cart.chr_rom,
                        "mapper {id}: CHR buffer is not the image"
                    );
                    assert!(
                        proves_live(mapper.as_mut(), id, true, 0..0x2000),
                        "mapper {id}: the CHR buffer is not the one the PPU reads"
                    );
                    chr_ok += 1;
                }
            }
            // CHR-RAM: no board may offer CHR as ROM.
            if let Ok((_cart, mut mapper)) = parse(&rom_of(id, 2, 0)) {
                assert!(
                    mapper.debug_chr_rom_mut().is_none(),
                    "mapper {id} offers CHR-RAM as CHR-ROM"
                );
            }
        }
        assert!(
            prg_ok > 200 && chr_ok > 170,
            "only {prg_ok} / {chr_ok} boards were checked"
        );
        // No PRG buffer: the FFE copier boards (6, 8, 17), whose PRG is the
        // copier's DRAM, and GTROM (111), whose PRG is self-flashable and is
        // its battery save. (UNROM 512, 30, offers it only when it is not
        // flashable; this test's header asks for no battery.) v3.7.4 adds
        // NES-4MROM-512 (595), whose flash is likewise always its save.
        assert_eq!(prg_none, vec![6, 8, 17, 111, 595], "the no-PRG set moved");
        // No CHR buffer although the image carried CHR: boards whose pattern
        // memory is RAM the program writes (an image's CHR, when the parser
        // accepts one, is ignored or loaded into that RAM), plus the FFE
        // copiers. Writing CHR there is `debug_poke_ppu`'s job.
        assert_eq!(
            chr_none,
            vec![
                6, 8, 13, 17, 28, 29, 31, 40, 50, 63, 71, 73, 93, 94, 105, 162, 163, 177, 178, 179,
                226, 227, 231, 232, 233, 242, 513
            ],
            "the no-CHR set moved"
        );
    }

    /// v3.2.0: `ppu_peek` returns exactly the byte `ppu_read` would, without
    /// its side effects. The debugger's PPU view (`SystemBus::debug_peek_ppu`)
    /// reads CHR through `ppu_peek` on every board; before v3.2.0 it called
    /// `ppu_read` and, on a board with impure CHR reads, restored the state
    /// afterwards. That old behaviour is the oracle here: for every parsable
    /// mapper (CHR-ROM and CHR-RAM), after a spread of register writes, each
    /// sampled CHR address is read through `ppu_read` inside a save / restore
    /// and compared with `ppu_peek`.
    #[test]
    fn ppu_peek_matches_a_side_effect_free_ppu_read() {
        fn chr_ram_rom(id: u8) -> Vec<u8> {
            let mut rom = synth_rom(id);
            rom[5] = 0;
            rom.truncate(16 + 32 * 1024);
            rom
        }
        fn rom_with_patterned_chr(id: u8) -> Vec<u8> {
            let mut rom = synth_rom(id);
            for (i, b) in rom[16 + 32 * 1024..].iter_mut().enumerate() {
                let [lo, hi, ..] = i.to_le_bytes();
                *b = lo.wrapping_mul(31) ^ hi;
            }
            rom
        }
        let mut checked = 0usize;
        for id in 0u8..=255 {
            for rom in [rom_with_patterned_chr(id), chr_ram_rom(id)] {
                let Ok((_cart, mut mapper)) = parse(&rom) else {
                    continue;
                };
                for (reg, value) in [
                    (0x8000u16, 0x00u8),
                    (0x8001, 0x03),
                    (0xA000, 0x05),
                    (0xC000, 0x1F),
                ] {
                    mapper.cpu_write(reg, value);
                    // A stride across the window, plus the MMC2 / MMC4-style
                    // latch triggers, where a read changes the bank it reads.
                    let triggers = [0x0FD8u16, 0x0FE8, 0x1FD8, 0x1FE8];
                    for addr in (0u16..0x2000).step_by(0x0FD).chain(triggers) {
                        let saved = mapper.save_state();
                        let read = mapper.ppu_read(addr);
                        mapper
                            .load_state(&saved)
                            .expect("a board reloads its own state");
                        assert_eq!(
                            mapper.ppu_peek(addr),
                            read,
                            "mapper {id}: ppu_peek(${addr:04X}) differs from ppu_read"
                        );
                    }
                }
                checked += 1;
            }
        }
        assert!(checked > 150, "only {checked} boards were checked");
    }

    /// v3.7.6 (`T-DEBUGGER-MMC5-SPLIT-PEEK`): a nametable view must not change
    /// the machine. For every parsable mapper, after the same register writes as
    /// the CHR check above and with a pattern access last (which is what arms
    /// mapper 163's A9 latch), `nametable_peek` returns what `nametable_fetch`
    /// would and leaves the saved state byte-identical.
    #[test]
    fn nametable_peek_changes_nothing() {
        // `synth_rom` with a NES 2.0 header, for the mappers past 255.
        let nes2 = |id: u16| {
            let [lo, hi] = id.to_le_bytes();
            let mut rom = synth_rom(lo);
            rom[7] |= 0x08;
            rom[8] = hi;
            rom
        };
        let mut checked = 0usize;
        let mut past_255 = Vec::new();
        for id in 0u16..4096 {
            let rom = u8::try_from(id).map_or_else(|_| nes2(id), synth_rom);
            // Some boards take no CHR-ROM (595).
            let mut chr_ram = rom.clone();
            chr_ram[5] = 0;
            chr_ram.truncate(16 + 32 * 1024);
            let Ok((_cart, mut mapper)) = parse(&rom).or_else(|_| parse(&chr_ram)) else {
                continue;
            };
            if id > 255 {
                past_255.push(id);
            }
            for (reg, value) in [(0x8000u16, 0u8), (0x8001, 3), (0xA000, 5), (0xC000, 0x1F)] {
                mapper.cpu_write(reg, value);
                for addr in (0x2000u16..0x3000).step_by(0x0ED) {
                    mapper.ppu_read(0x0000);
                    let saved = mapper.save_state();
                    let peeked = mapper.nametable_peek(addr);
                    assert!(
                        peeked.is_none() || mapper.serves_nametables(),
                        "mapper {id} answers ${addr:04X} and does not say so"
                    );
                    assert_eq!(
                        mapper.save_state(),
                        saved,
                        "mapper {id}: peeking ${addr:04X} changed its state"
                    );
                    assert_eq!(
                        peeked,
                        mapper.nametable_fetch(addr),
                        "mapper {id}: ${addr:04X}"
                    );
                }
            }
            checked += 1;
        }
        assert!(checked > 170, "only {checked} boards were checked");
        // A board that answers only after a register write the loop above does not
        // make (`$5105`, `$D000.5`, ...).
        for id in [5u16, 6, 19, 35, 68, 90, 209, 211, 512] {
            let rom = u8::try_from(id).map_or_else(|_| nes2(id), synth_rom);
            let (_, mapper) = parse(&rom).expect("parses");
            assert!(mapper.serves_nametables(), "mapper {id}");
        }
        // The ones with a nametable hook of their own are among them.
        for id in [595, 682] {
            assert!(past_255.contains(&id), "mapper {id}: {past_255:?}");
        }
    }

    /// v2.8.0 Phase 4 — the capability-flag contract for the key families.
    /// A flag may be `false` ONLY when the mapper does not override the
    /// corresponding default no-op; these spot checks pin the mechanical
    /// derivation for the highest-population boards.
    #[test]
    fn caps_match_overridden_hooks_for_key_mappers() {
        // NROM / UxROM / CNROM / AxROM / GxROM: no hooks at all.
        for id in [0u8, 2, 3, 7, 66] {
            assert_eq!(caps_of(id), MapperCaps::NONE, "mapper {id}");
        }
        // MMC1: overrides ONLY notify_cpu_cycle (write throttle) — no IRQ.
        let m1 = caps_of(1);
        assert!(m1.cpu_cycle_hook && !m1.irq_source && !m1.audio && !m1.frame_event_hook);
        // MMC3: cycle hook (A12 filter clock) + IRQ source.
        assert_eq!(caps_of(4), MapperCaps::CYCLE_IRQ);
        // MMC5: cycle + IRQ (+ audio when compiled in). No frame-event hook
        // since v3.7.4: its audio frame clock is its own M2 divider.
        let m5 = caps_of(5);
        assert!(m5.cpu_cycle_hook && m5.irq_source && !m5.frame_event_hook);
        assert_eq!(m5.audio, cfg!(feature = "mapper-audio"));
        // VRC6a: cycle + IRQ + audio-when-compiled.
        let m24 = caps_of(24);
        assert!(m24.cpu_cycle_hook && m24.irq_source && !m24.frame_event_hook);
        assert_eq!(m24.audio, cfg!(feature = "mapper-audio"));
    }

    /// v3.5.0 — only the MMC5 asks for every PPU read
    /// (`Mapper::snoops_ppu_reads`); the bus skips the dispatch for every
    /// other board, so a board that started overriding `notify_ppu_read`
    /// without saying so here would hear nothing, and one that said so
    /// without needing it would cost every PPU read a virtual call.
    #[test]
    fn only_the_mmc5_snoops_ppu_reads() {
        let mut checked = 0usize;
        for id in 0u8..=255 {
            let Ok((_cart, mapper)) = parse(&synth_rom(id)) else {
                continue;
            };
            checked += 1;
            assert_eq!(mapper.snoops_ppu_reads(), id == 5, "mapper {id}");
        }
        assert!(checked > 150, "only {checked} boards were checked");
    }

    fn hardwired_of(mapper_id: u8) -> bool {
        let (_cart, mapper): (_, Box<dyn Mapper>) =
            parse(&synth_rom(mapper_id)).expect("synth rom parses");
        mapper.has_hardwired_mirroring()
    }

    /// Regression guard for the Wizards & Warriors freeze (game-DB `Horizontal`
    /// force-applied onto `AxROM`'s mapper-controlled single-screen split): a
    /// mapper that controls its OWN mirroring MUST report
    /// `has_hardwired_mirroring() == false` so the frontend declines an external
    /// mirroring override; a fixed-mirroring discrete board MUST report `true`.
    #[test]
    fn hardwired_mirroring_gate_matches_board_type() {
        // Fixed solder-pad mirroring — an external correction is valid.
        for id in [0u8, 2, 3, 66] {
            assert!(hardwired_of(id), "mapper {id} must be hardwired-mirroring");
        }
        // Mapper-controlled mirroring — an external override would corrupt them.
        // 7 = AxROM (the W&W bug), 1 = MMC1, 4 = MMC3, 5 = MMC5, 9 = MMC2.
        for id in [7u8, 1, 4, 5, 9] {
            assert!(
                !hardwired_of(id),
                "mapper {id} controls its own mirroring — must NOT be hardwired"
            );
        }
    }
}
