// SPDX-License-Identifier: GPL-3.0-or-later
//
// Provenance: this PPU contains code derived from Mesen2 (GPL-3.0-or-later): the sprite-evaluation FSM and OAM-data-bus model, `Core/NES/NesPpu.cpp` (`ProcessSpriteEvaluation` / `ReadSpriteRam`), and the optional OAM-decay model (`ReadSpriteRam` / `WriteSpriteRam`, `OamDecayCycleCount`; added v2.1.4, disclosed v2.9.4); it also incorporates models ported from TriCNES (MIT) — the ALE / octal-latch address-multiplex and the OAM-corruption behavior. Attributed on uncertainty to Mesen2 (recorded v3.7.4, T-PROV-OPEN-QUESTIONS): the extra-scanline overclock (`extra_scanlines`), which its docs, `nes.rs` and `docs/ppu-2c02.md` describe as inserting lines at the existing dot resolution after Mesen2's `UpdateTimings`. Attributed on uncertainty to ares (ISC), beside Mesen2: the palette backdrop override, which its comments say mirrors the ares output stage (maintainer's decision, 2026-12-19, ADR 0055). See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the complete, audited derivation record.
//! 2C02 PPU core: state, register surface, scanline counter, NMI signaling.
//!
//! See `docs/ppu-2c02.md`. Background and sprite *rendering* (per-dot tile
//! fetch, shift registers, sprite evaluation, sprite-zero hit) is plumbed
//! through this struct but the visible-pixel output path is filled in by
//! Sprints 2-2 and 2-3 — the surface and scanline FSM here is what
//! Sprint 2-1 delivers.

use crate::bus::{BgSplitState, ExAttribute, PpuBus};
use crate::palette::{build_rgba_lut, build_rgba_lut_from_base};
use crate::registers::{PpuCtrl, PpuMask, PpuStatus};
use alloc::boxed::Box;
use alloc::vec;

/// Visible screen width in pixels, and the stride of every per-pixel buffer the
/// PPU exposes.
///
/// v2.3.8 — the single definition. `provenance::SCREEN_W` was a second copy of
/// this number in a `debug-hooks`-gated module, which made the width
/// unreachable from ungated code and invited a third copy rather than a
/// dependency. It now aliases this.
pub const SCREEN_WIDTH: usize = 256;

/// Visible screen height in pixels. Companion to [`SCREEN_WIDTH`].
pub const SCREEN_HEIGHT: usize = 240;

/// RGBA8 framebuffer length in bytes (256 × 240 × 4).
pub const FRAMEBUFFER_LEN: usize = SCREEN_WIDTH * SCREEN_HEIGHT * 4;

/// Visible pixel count (256 × 240) — length of the parallel
/// [`Ppu::index_framebuffer`] (one `u16` per pixel).
pub const FRAMEBUFFER_PIXELS: usize = SCREEN_WIDTH * SCREEN_HEIGHT;

/// v3.1.0 (`T-SPRITE-LIMIT`) — the most sprites the "disable sprite limit"
/// option can add to one scanline: all 64 OAM entries minus the eight the
/// hardware draws.
pub const MAX_EXTRA_SPRITES: usize = 64 - 8;

/// v1.2.0 beta.2 (Workstream C3) — per-pixel HD-pack tile-source record.
///
/// One entry per visible pixel (parallel to [`Ppu::index_framebuffer`]),
/// populated in the pixel-emit path only when the `hd-pack` cargo feature is
/// enabled. It records the **identity of the CHR tile** that produced the
/// pixel — the 16-byte pattern-table tile base address (in PPU `$0000..=$1FFF`
/// pattern space, fine-Y masked off), the 2-bit attribute/sprite palette, the
/// sprite flip flags, and whether the source was a sprite or the background.
///
/// It is pure output telemetry: it mirrors data the renderer already computed,
/// reads no new VRAM, and changes no emulation state — so it is byte-identical
/// with the feature on or off and is never serialized into a save-state. The
/// frontend's Mesen-style HD-pack loader groups these by 8×8 screen cell, hashes
/// the referenced CHR bytes, and substitutes hi-res replacement tiles at blit
/// time. See `docs/ppu-2c02.md` §HD-pack tile-source export.
#[cfg(feature = "hd-pack")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HdTileSource {
    /// 16-byte CHR tile base address in pattern space (`$0000..=$1FF0`, low
    /// nibble always 0). `tile = (addr >> 4) & 0xFF`, `table = addr & 0x1000`.
    /// `0xFFFF` marks a transparent / universal-background pixel (no tile).
    pub chr_addr: u16,
    /// Final palette group: BG attribute (0..=3) or sprite palette (0..=3).
    pub palette: u8,
    /// `true` when the pixel came from a sprite (vs. the background).
    pub is_sprite: bool,
    /// Sprite horizontal flip (always `false` for BG pixels).
    pub flip_h: bool,
    /// Sprite vertical flip (always `false` for BG pixels).
    pub flip_v: bool,
    /// Mesen `PaletteColors`: the tile's active palette packed as the HD-pack
    /// tile-identity key expects. BG = `pr[base+3] | pr[base+2]<<8 |
    /// pr[base+1]<<16 | pr[0]<<24`; sprite = `0xFF000000 | pr[base+3] |
    /// pr[base+2]<<8 | pr[base+1]<<16` (top byte `0xFF` = the sprite/BG
    /// discriminator). Part of the CHR-RAM/CHR-ROM tile key (HdNesPpu.h:119/167).
    pub palette_colors: u32,
    /// Which texel COLUMN (0..=7) of the 8x8 tile this screen pixel samples —
    /// Mesen `OffsetX` (HdNesPpu.h:172). For BG it folds in fine-X scroll
    /// (`(fineX + (pixel_x & 7)) & 7`); for a sprite it is the column within the
    /// sprite tile. The HD compositor samples the replacement at this column so
    /// the high-def tile tracks the scrolled / sprite position pixel-for-pixel
    /// (flips are applied at sample time). Output-only.
    pub offset_x: u8,
    /// Which texel ROW (0..=7) of the 8x8 tile this screen pixel samples — Mesen
    /// `OffsetY`. BG = fine-Y; sprite = the row within the sprite tile.
    pub offset_y: u8,
    /// Mesen CHR-ROM `TileIndex`: the ABSOLUTE post-banking CHR-ROM tile number
    /// (`chr_phys(addr) / 16`) for a CHR-ROM cart, or [`HD_CHR_RAM`] when CHR is
    /// RAM (the tile is content-hashed instead). The HD-pack key uses
    /// `TileIndex ^ PaletteColors` for CHR-ROM and `CalculateHash(palette ++
    /// data)` for CHR-RAM (Mesen `HdTileKey`). Captured at fetch (the only point
    /// with mapper access). Output-only.
    pub chr_tile_index: u32,
    /// v1.8.9 — the `$2001` grayscale + emphasis bits at this pixel
    /// (`mask.bits() & 0xE1`: bit 0 = grayscale, bits 5-7 = R/G/B emphasis). The
    /// HD compositor re-applies them to the replacement texel (Mesen
    /// `ProcessGrayscaleAndEmphasis`) so HD tiles track grayscale / emphasis fades
    /// like the base frame, which already has them baked in. Output-only.
    pub color_mask: u8,
    /// v1.8.9 — every opaque sprite covering this pixel (up to 4), front-to-back,
    /// for Mesen `spriteAtPosition` / `spriteNearby` (which match ANY covering
    /// sprite, including ones a higher-priority BG occludes). `sprites[0]` is the
    /// front-most. The existing `is_sprite` + tile fields still describe the
    /// VISIBLE pixel (the winning layer); these add the hidden layers. Output-only.
    pub sprites: [HdSprite; 4],
    /// Number of valid entries in [`Self::sprites`] (`0..=4`).
    pub sprite_count: u8,
}

/// One sprite covering a pixel, for the HD-pack multi-sprite conditions
/// (`spriteAtPosition` / `spriteNearby`). Carries just the identity those
/// conditions match on. Output-only telemetry.
#[cfg(feature = "hd-pack")]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct HdSprite {
    /// Absolute CHR-ROM tile index (`chr_phys/16`), or [`HD_CHR_RAM`] for CHR-RAM.
    pub chr_tile_index: u32,
    /// The sprite's packed `PaletteColors` (Mesen key form).
    pub palette_colors: u32,
}

/// `chr_tile_index` sentinel meaning "CHR is RAM" — the tile is keyed by its 16
/// CHR bytes (content) rather than by an absolute CHR-ROM tile index.
#[cfg(feature = "hd-pack")]
pub const HD_CHR_RAM: u32 = u32::MAX;

#[cfg(feature = "hd-pack")]
impl Default for HdTileSource {
    /// A blank record: no tile, and the CHR-RAM sentinel (so an unwritten /
    /// default record is content-keyed, never mistaken for CHR-ROM tile 0).
    fn default() -> Self {
        Self {
            chr_addr: 0,
            palette: 0,
            is_sprite: false,
            flip_h: false,
            flip_v: false,
            palette_colors: 0,
            offset_x: 0,
            offset_y: 0,
            chr_tile_index: HD_CHR_RAM,
            color_mask: 0,
            sprites: [HdSprite::default(); 4],
            sprite_count: 0,
        }
    }
}

/// What [`Ppu::emit_pixel`] knows about a pixel when it hands it to
/// `Ppu::record_hd_pixel`.
#[cfg(feature = "hd-pack")]
struct HdPixel {
    /// Screen X.
    x: u16,
    /// Index of the pixel in the frame.
    px: usize,
    /// Background pattern bits and palette group.
    bg_idx: u8,
    bg_pal: u8,
    /// The winning sprite's pattern bits, palette group, priority and slot (from
    /// 8 on: an extra sprite).
    spr_idx: u8,
    spr_pal: u8,
    spr_priority_front: bool,
    spr_slot: usize,
    /// The slots of the opaque sprites covering the pixel, front to back.
    covering: [usize; 4],
    covering_n: usize,
}

/// One sprite as `Ppu::hd_slot` gives it.
#[cfg(feature = "hd-pack")]
struct HdSlot {
    attr: u8,
    x: u8,
    /// Base of the 16-byte tile, or [`HD_TILE_NONE`] if it was fetched before the
    /// telemetry was armed.
    chr_addr: u16,
    /// The tile row, flip-V already applied.
    offset_y: u8,
    chr_tile_index: u32,
    content: u16,
}

/// Sentinel `chr_addr` for a transparent / universal-background HD-pack pixel.
#[cfg(feature = "hd-pack")]
pub const HD_TILE_NONE: u16 = 0xFFFF;

/// Diagnostic: the (frame, scanline, dot, mask) of `$2007` reads.
///
/// It pins where the `$2007 Stress` test's per-dot reads land vs the visible scanline they
/// target. Off until a tool sets [`ON`](read2007_diag::ON): the log is one for the whole
/// process, and a game of more than 73 seconds used to write to it in every build (v3.8.3).
pub mod read2007_diag {
    use core::sync::atomic::{AtomicBool, AtomicU32};
    /// Whether `$2007` reads are logged.
    pub static ON: AtomicBool = AtomicBool::new(false);
    /// Next free slot (count of captured `$2007` reads).
    pub static IDX: AtomicU32 = AtomicU32::new(0);
    /// Packed: `((scanline+1)<<18) | (dot<<5) | (rendering_enabled<<1) | is_render`.
    pub static LOG: [AtomicU32; 1024] = [const { AtomicU32::new(0) }; 1024];
    /// Tunable PPU-dot countdown: `$2007` read-during-rendering to reload.
    ///
    /// The `PPUDATA` state machine reloads `data_buffer` from the fetch cadence
    /// (`TriCNES` `PPU_DATA_StateMachine` latch cascade: read-end -> ALE +2 ->
    /// reload +4 dots; with R1's fixed CPU<->PPU mod-4 phase the landing is a
    /// constant offset from the register-read sample point). 0 = immediate.
    /// Default 5 = the empirical winner (W2 sweep 0-12: 5 -> 170/170 stable
    /// reads on the `$2007 Stress` answer key; 6/7 -> 169; everything else
    /// far below). Env knob `RUSTYNES_2007_DELAY` (wired in the diag bins).
    pub static RENDER_BUFFER_DOT_DELAY: AtomicU32 = AtomicU32::new(5);
    /// Sub-knob: defer the `$2007` v-glitch increment to the `TStep` dot.
    ///
    /// The `TStep` is the SAME dot as the buffer reload — `TriCNES`
    /// `PPU_DATA_StateMachine_Half`: `PPU_2007_TStep = TStep_Latch || PD_RB`
    /// — instead of read time. With the immediate increment, every fetch in
    /// the read-to-reload window uses the post-glitch `v` (coarse-x +1 -> NT
    /// byte = tile+1; fine-y +1 -> PT row+1) — exactly the per-index mismatch
    /// signature the W2 baseline measured. 1 = deferred (default), 0 =
    /// immediate (legacy). Env knob `RUSTYNES_2007_VINC` (wired in the diag
    /// bins).
    pub static RENDER_BUFFER_DEFER_V_INC: AtomicU32 = AtomicU32::new(1);
}

/// v2.0.3 (ADR 0030) octal-latch calibration tracer.
///
/// Entirely a diagnostic: a lock-free ring of packed per-event records captured
/// only when `ENABLE` is set (via the env knob wired in the test harness). It
/// costs nothing in an untraced run — each `push` call site is a single relaxed
/// atomic load + early-return branch, and every call site sits in a cold
/// corruption branch (never the steady-state per-dot path). Records the
/// corruption-relevant events (`$2006`/`$2007` during render, hybrid/stale
/// splices) on scanlines 2-5 so a run can be cross-diffed against the `TriCNES`
/// per-dot bus sequence.
///
/// Gated behind the default-off `ppu-octal-trace` dev feature. Behavior never
/// depends on it — the 2-cycle-ALE fetch model (now the only PPU fetch path, ADR
/// 0030) drives its `push` call sites unconditionally, but with the feature off
/// `push` is a zero-cost no-op ([`stub`](self)) and the ring's 64-bit-atomic
/// storage does not exist, so the shipped hot path is untouched and the
/// `#![no_std]` chip stack (whose `thumbv7em` target lacks 64-bit atomics) still
/// builds. Enable with `--features ppu-octal-trace` to capture a trace.
#[cfg(feature = "ppu-octal-trace")]
pub mod octal_trace {
    use core::sync::atomic::{AtomicU32, AtomicU64};
    /// 1 = capture enabled. Off by default; an untraced flag-on run pays only a
    /// single relaxed atomic load + branch per `push` call site.
    pub static ENABLE: AtomicU32 = AtomicU32::new(0);
    /// Next free slot (saturating; stops at `LOG.len()`).
    pub static IDX: AtomicU32 = AtomicU32::new(0);
    /// Packed record: `(kind<<58) | (frame<<44) | (scanline<<32) | (dot<<20) | value`
    /// where `value` is event-specific (a 20-bit address / latch payload).
    pub static LOG: [AtomicU64; 4096] = [const { AtomicU64::new(0) }; 4096];

    /// Event kind: `$2006` second write during rendering (value = new `v`).
    pub const K_W2006: u64 = 1;
    /// Event kind: `$2007` read during rendering (value = `v`).
    pub const K_R2007: u64 = 2;
    /// Event kind: hybrid nametable splice fired (value = effective address).
    pub const K_HYBRID: u64 = 3;
    /// Event kind: stale-latch pattern splice fired (value = effective address).
    pub const K_STALE: u64 = 4;
    /// Event kind: `$2007` state-machine countdown landed (value = data byte).
    pub const K_SMLAND: u64 = 5;

    /// Push one record (no-op unless `ENABLE` and slots remain).
    #[allow(clippy::cast_sign_loss)] // scanline filtered to 2..=5 (always >= 0)
    pub fn push(kind: u64, frame: u64, scanline: i16, dot: u16, value: u32) {
        if ENABLE.load(core::sync::atomic::Ordering::Relaxed) == 0 {
            return;
        }
        // Restrict to the corruption-relevant visible scanlines (ALE+Read is
        // scanline 3, Hybrid scanline 4) to keep the ring from overflowing on
        // the many unrelated `$2006`/`$2007`-during-render writes elsewhere.
        if !(2..=5).contains(&scanline) {
            return;
        }
        let i = IDX.fetch_add(1, core::sync::atomic::Ordering::Relaxed) as usize;
        if i >= LOG.len() {
            return;
        }
        let sl = (u64::from((scanline & 0x0FFF) as u16)) << 32;
        let packed = (kind << 58)
            | ((frame & 0x3FFF) << 44)
            | sl
            | ((u64::from(dot) & 0xFFF) << 20)
            | u64::from(value & 0xF_FFFF);
        LOG[i].store(packed, core::sync::atomic::Ordering::Relaxed);
    }
}

/// Zero-cost no-op stand-in for the octal-latch tracer.
///
/// Compiled when the `ppu-octal-trace` dev feature is off (the default, and the
/// only config the `#![no_std]` chip stack builds — the full tracer's ring needs
/// 64-bit atomics the `thumbv7em` target lacks). Exposes the same `push`
/// signature and `K_*` event-kind constants the 2-cycle-ALE fetch path
/// references, so those call sites stay unconditional; `push` here is an empty
/// body the optimizer removes entirely. Behavior is thus byte-identical to the
/// full tracer with capture disabled — the tracer only ever observes, never
/// influences, emulation.
#[cfg(not(feature = "ppu-octal-trace"))]
pub mod octal_trace {
    /// Event kind: `$2006` second write during rendering.
    pub const K_W2006: u64 = 1;
    /// Event kind: `$2007` read during rendering.
    pub const K_R2007: u64 = 2;
    /// Event kind: hybrid nametable splice fired.
    pub const K_HYBRID: u64 = 3;
    /// Event kind: stale-latch pattern splice fired.
    pub const K_STALE: u64 = 4;
    /// Event kind: `$2007` state-machine countdown landed.
    pub const K_SMLAND: u64 = 5;

    /// No-op (the `ppu-octal-trace` feature is off). Compiles to nothing.
    #[inline(always)]
    pub const fn push(_kind: u64, _frame: u64, _scanline: i16, _dot: u16, _value: u32) {}
}

/// v2.0.3 (ADR 0030, Option 1) — the delayed-`CopyV` countdown length in PPU
/// dots (`TriCNES` `PPU_Update2006Delay`, `Emulator.cs:9837-9843`, which is 4
/// for three of the four CPU/PPU sub-cycle alignments and 5 for the fourth).
/// `RustyNES`'s lockstep bus applies the `$2006` write at the start of a CPU
/// cycle; the corrupted nametable read is the phase-1 dot of the fetch group one
/// coarse-X past the write. Empirically calibrated against the `TriCNES` per-dot
/// bus trace so the countdown lands on that read after exactly one `inc_hori_v`
/// and one phase-0 NT ALE (which loads the one-tile-ahead `$19` low byte). See
/// the v2.0.3 campaign plan.
pub const COPY_V_DELAY: u8 = 4;

/// v3.6.2 (`T-RADRACER-COHERENT-COPY`) — the `copy_v_delay` value of a copy
/// that the per-game coherent mid-line copy correction is HOLDING: its
/// countdown ended inside an 8-dot background fetch group, and it lands at the
/// end of that group instead (see [`Ppu::coherent_midline_copy`]). A value
/// the countdown never takes (it starts at [`COPY_V_DELAY`] and counts down),
/// so no snapshot field is added: a held copy is saved and restored as this
/// byte.
pub const COPY_V_HELD: u8 = 0xFF;

/// v2.1.4 F2.3 — optional OAM decay threshold, in **CPU cycles**.
///
/// Provenance: the OAM-decay model (this constant, the per-row timestamps, the
/// refresh-on-read/write rule and the decayed-byte pattern in
/// `oam_decay_on_read`) is **derived from Mesen2's `NesPpu.cpp`**
/// (`ReadSpriteRam` / `WriteSpriteRam`, `OamDecayCycleCount`),
/// GPL-3.0-or-later. It was written that way at v2.1.4 (#265, whose commit
/// says so) and recorded in this file's header, NOTICE and
/// docs/originality-and-provenance.md (Section 1) only at v2.9.4.
///
/// The 2C02's Object Attribute Memory is dynamic RAM: each row is implicitly
/// refreshed every time sprite evaluation (or a `$2004` access) reads it during
/// rendering, but with rendering disabled long enough the un-refreshed rows lose
/// their charge and decay to a fixed garbage pattern. Mesen2 models this as a
/// per-8-byte-row CPU-cycle timestamp with a 3000-cycle refresh window
/// (`NesPpu::OamDecayCycleCount`, `Core/NES/NesPpu.cpp`); a read/write that lands
/// within 3000 CPU cycles of the row's last touch refreshes it, otherwise the row
/// has decayed. This value mirrors Mesen2's constant exactly so the two agree on
/// when a row is considered stale.
///
/// This whole model is **off by default** (`Ppu::oam_decay_enabled == false`) and
/// **NTSC/Dendy-only** — on PAL the far more frequent refresh cadence masks decay
/// entirely, so the feature is never applied there. With it off, no OAM access
/// consults the decay state and the PPU is byte-identical to a build that never
/// had the field. See `docs/ppu-2c02.md` (§OAM decay).
const OAM_DECAY_CPU_CYCLES: u64 = 3000;

/// Region governs the size of the post-render-to-pre-render scanline span.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum PpuRegion {
    /// NTSC (and Famicom). 262 scanlines per frame, pre-render = scanline 261.
    Ntsc,
    /// PAL. 312 scanlines per frame, pre-render = scanline 311.
    Pal,
    /// Dendy (Russian PAL famiclone). 312 scanlines, but VBL starts at 291.
    Dendy,
}

impl PpuRegion {
    /// Pre-render scanline number.
    #[must_use]
    pub const fn prerender_line(self) -> i16 {
        match self {
            Self::Ntsc => 261,
            Self::Pal | Self::Dendy => 311,
        }
    }

    /// Last visible scanline (always 239).
    #[must_use]
    pub const fn last_visible_line(self) -> i16 {
        239
    }

    /// Scanline at which V-blank starts (and `PPUSTATUS.VBLANK` is set on dot 1).
    #[must_use]
    pub const fn vblank_start_line(self) -> i16 {
        match self {
            Self::Ntsc | Self::Pal => 241,
            Self::Dendy => 291,
        }
    }

    /// Number of CPU cycles `$2000`/`$2001`/`$2005`/`$2006` writes are
    /// ignored after a power-on / reset. Per nesdev wiki:
    /// NTSC ≈ 29,658; PAL ≈ 33,132.
    #[must_use]
    pub const fn post_reset_mask_cycles(self) -> u32 {
        match self {
            Self::Ntsc => 29_658,
            Self::Pal | Self::Dendy => 33_132,
        }
    }
}

/// The default PPU open-bus decay in NTSC CPU cycles (v3.7.4, MD-3).
///
/// The cold 2C02G `ppudecay` reading, `0xA00` x 15 = 38,400 cycles, 21.46 ms
/// at 1,789,773 Hz (nesdev forum t=24639; the wiki's band is "3ms to 30ms,
/// faster when warm"). Synthesis AO-4. See [`Ppu::set_open_bus_decay_cycles`].
pub const OPEN_BUS_DECAY_DEFAULT_NTSC_CYCLES: u32 = 38_400;
/// The open-bus decay every release before v3.7.4 used: one million NTSC CPU
/// cycles, 558.7 ms. Kept reachable as an option value.
pub const OPEN_BUS_DECAY_LEGACY_NTSC_CYCLES: u32 = 1_000_000;
/// Smallest accepted open-bus decay setting: 1,790 NTSC CPU cycles, 1.0 ms,
/// below the wiki's 3 ms floor so a user can still go past it.
pub const OPEN_BUS_DECAY_MIN_NTSC_CYCLES: u32 = 1_790;
/// Largest accepted open-bus decay setting: the legacy value, 558.7 ms.
pub const OPEN_BUS_DECAY_MAX_NTSC_CYCLES: u32 = OPEN_BUS_DECAY_LEGACY_NTSC_CYCLES;

/// Rescale an open-bus decay given in NTSC CPU cycles to the same duration on
/// `region`'s CPU clock, rounded to the nearest cycle. NTSC CPU =
/// 236.25 MHz / 11 / 12; PAL = 26.6017125 MHz / 16; Dendy = the PAL master
/// clock / 15. Integer arithmetic only (`no_std`, deterministic).
const fn open_bus_decay_reload_for(region: PpuRegion, ntsc_cycles: u32) -> u32 {
    // Hz as exact fractions: NTSC 236_250_000 / 132, PAL 53_203_425 / 32,
    // Dendy 53_203_425 / 30, so reload = n * f_region / f_ntsc =
    // n * (53_203_425 * 132) / ((32 or 30) * 236_250_000). Reduced by their
    // GCD (300) so `u32::MAX * num` fits a `u64` for every input, not only
    // the clamped ones (v3.7.4 review). Both ratios are below 1, so the result
    // never exceeds `ntsc_cycles` and the narrowing cannot truncate.
    let (num, den): (u64, u64) = match region {
        PpuRegion::Ntsc => return ntsc_cycles,
        PpuRegion::Pal => (23_409_507, 25_200_000),
        PpuRegion::Dendy => (23_409_507, 23_625_000),
    };
    ((ntsc_cycles as u64 * num + den / 2) / den) as u32
}

/// Clamp an open-bus decay setting in NTSC CPU cycles (v3.7.4).
///
/// The bounds are [`OPEN_BUS_DECAY_MIN_NTSC_CYCLES`] and
/// [`OPEN_BUS_DECAY_MAX_NTSC_CYCLES`], as [`Ppu::set_open_bus_decay_cycles`]
/// applies them. Public so a host can show and record the value the core will
/// actually run.
#[must_use]
pub const fn clamp_open_bus_decay_cycles(ntsc_cycles: u32) -> u32 {
    if ntsc_cycles < OPEN_BUS_DECAY_MIN_NTSC_CYCLES {
        OPEN_BUS_DECAY_MIN_NTSC_CYCLES
    } else if ntsc_cycles > OPEN_BUS_DECAY_MAX_NTSC_CYCLES {
        OPEN_BUS_DECAY_MAX_NTSC_CYCLES
    } else {
        ntsc_cycles
    }
}

/// v3.7.4 wave 3D (synthesis AO-6) — first scanline of the 2C07's forced
/// OAM refresh: 24 lines after the vblank NMI line 241
/// (`nesdev_wiki/PPU_OAM.xhtml`). See `Ppu::pal_oam_refresh_line`.
const PAL_OAM_REFRESH_FIRST_LINE: i16 = 265;
/// Last scanline of the 2C07's forced OAM refresh (inclusive); 311 is the
/// PAL pre-render line, where ordinary sprite evaluation takes over.
const PAL_OAM_REFRESH_LAST_LINE: i16 = 310;

/// v2.1.7 P5 — selectable 2C02 die revision, gating revision-dependent quirks.
///
/// Additive and **default-off**: the [`Default`] ([`Self::Rp2c02H`]) preserves
/// `RustyNES`'s established behavior byte-for-byte, so `AccuracyCoin`, the
/// commercial oracle, and the visual / audio regression suites are unaffected at
/// the default. Only the opt-in [`Self::Rp2c02G`] selection changes any emulated
/// behavior (see below).
///
/// Real RP2C02 dies shipped across several letter revisions. The one behavioral
/// difference `RustyNES` currently models per-revision is the **OAMADDR
/// (`$2003`) write-during-rendering OAM corruption** glitch: writing `$2003`
/// while rendering is enabled on a visible / pre-render scanline copies one
/// 8-byte OAM "row" from row 0 over the row the write's high bits target, on the
/// next rendered dot (the same `CorruptOAM` mechanism the rendering-disable
/// model uses; see `Ppu::process_oam_corruption`). A handful of titles —
/// notably *Huge Insect* — trip it. It is **not** enabled on the default
/// revision.
///
/// Honesty note (see `docs/accuracy-ledger.md`): the exact mapping of the
/// `$2003` corruption onto specific 2C02 letter revisions is not firmly
/// established in the public literature, and the precise per-title byte output
/// of the glitch is not independently oracle-verified in this cut. `RustyNES`
/// therefore offers the model as an opt-in approximation keyed to a single
/// "earlier revision" selection ([`Self::Rp2c02G`]) rather than claiming exact
/// silicon-revision fidelity. This is config, **not** save-state: like
/// [`PpuRegion`] it is re-applied on load and is not part of the snapshot.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Default)]
pub enum PpuRevision {
    /// Default. Later RP2C02 die (the "H"-class revision `RustyNES` has always
    /// modeled). The OAMADDR (`$2003`) write-during-rendering OAM corruption is
    /// **not** modeled, so the deterministic output is byte-identical to a build
    /// without this feature.
    #[default]
    Rp2c02H,
    /// Earlier RP2C02 die ("rev E+" in the nesdev notes). Additionally models the
    /// OAMADDR (`$2003`) write-during-rendering OAM row-corruption glitch that
    /// *Huge Insect* and a few other titles trip. Opt-in; changes emulated
    /// behavior only for software that writes `$2003` mid-render.
    Rp2c02G,
}

impl PpuRevision {
    /// Whether this revision models the OAMADDR (`$2003`) write-during-rendering
    /// OAM corruption glitch. Only [`Self::Rp2c02G`] does; the default returns
    /// `false`, keeping the default build byte-identical.
    #[must_use]
    pub const fn models_oamaddr_corruption(self) -> bool {
        matches!(self, Self::Rp2c02G)
    }
}

/// v2.1.7 P5 — selectable power-up palette-RAM contents.
///
/// The 2C02's palette RAM is not cleared at power-on; different consoles (and
/// thus different emulator authors' reference dumps) come up with different
/// garbage. This is a documented power-up option, **default-off**: [`Default`]
/// ([`Self::Zeroed`]) keeps `RustyNES`'s established all-zero power-up palette,
/// so default rendering is byte-identical. It writes only `Ppu::palette_ram`,
/// which is already part of the save-state snapshot, so it needs no
/// snapshot-format change.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Default)]
pub enum PaletteInit {
    /// Default. All 32 palette-RAM bytes power up to `0x00` — `RustyNES`'s
    /// established deterministic power-up state. Byte-identical.
    #[default]
    Zeroed,
    /// The canonical "Blargg" power-up palette dump (the 32-byte pattern used by
    /// blargg's NES and mirrored by `TriCNES`'s `BlarggPalette`). A documented,
    /// deterministic known pattern for software that samples uninitialized
    /// palette RAM before writing it. Opt-in.
    Blargg,
}

/// The canonical "Blargg" power-up palette-RAM contents (32 bytes). Mirrors
/// `TriCNES`'s `BlarggPalette` table (`Emulator.cs`) verbatim. Only applied when
/// [`PaletteInit::Blargg`] is selected.
const BLARGG_POWER_UP_PALETTE: [u8; 32] = [
    0x09, 0x01, 0x00, 0x01, 0x00, 0x02, 0x02, 0x0D, 0x08, 0x10, 0x08, 0x24, 0x00, 0x00, 0x04, 0x2C,
    0x09, 0x01, 0x34, 0x03, 0x00, 0x04, 0x00, 0x14, 0x08, 0x3A, 0x00, 0x02, 0x00, 0x20, 0x2C, 0x08,
];

/// 2C02 PPU.
///
/// `tick(bus)` advances one PPU dot. The PPU is the master clock;
/// `rustynes-core` calls it three times per CPU cycle (NTSC).
#[derive(Debug)]
#[allow(clippy::struct_excessive_bools)] // PPU's many 1-bit latches are spec
pub struct Ppu {
    /// Region (governs frame structure).
    pub(crate) region: PpuRegion,

    // === CPU-facing register state ===
    pub(crate) ctrl: PpuCtrl,
    pub(crate) mask: PpuMask,
    /// Cached emphasis LUT offset `(emph << 6)` for fast indexing into [`Self::rgba_lut`].
    /// Maintained by [`Self::update_emph_offset`] on reset, `$2001` writes, and snapshot restore.
    pub(crate) cached_emph_offset: usize,
    /// Two-stage delay pipeline of `mask` consumed exclusively by the
    /// pre-render dot-339 odd-frame skip check. `mask_for_skip_check` is
    /// the value seen *this* dot; `mask_skip_pipe1` is the staged value
    /// that will become visible *next* dot. Both shift at the end of every
    /// `advance_dot`. The total visible delay between a PPUMASK write and
    /// the dot-skip detector is two PPU clocks — enough to compensate for
    /// the lockstep bus model applying `cpu_write` at the *start* of a CPU
    /// cycle (before the cycle's 3 PPU ticks) while real hardware latches
    /// the write at φ2 (effectively the *end* of the cycle). Required by
    /// blargg `ppu_vbl_nmi/10-even_odd_timing`; tests 1-9 of the same
    /// corpus are unaffected because rendering is enabled long before
    /// the boundary.
    pub(crate) mask_for_skip_check: PpuMask,
    pub(crate) mask_skip_pipe1: PpuMask,
    /// True from the odd-frame skip until the dot it lands on has run:
    /// scanline 0's dot 0, which the skip REPLACED rather than reached. The
    /// `NESdev` PPU rendering page: the skip jumps "(339,261) to (0,0),
    /// replacing the idle tick at the beginning of the first visible scanline
    /// with the last tick of the last dummy nametable fetch". That tick
    /// belongs to the dummy fetch, so it drives a nametable address, and the
    /// dot-0 rule in `tick` (a visible line's dot 0 drives the background CHR
    /// address) must not apply to it (T-MMC3-BG-A12).
    ///
    /// Snapshotted (`PPU_SNAPSHOT_VERSION` 12): a state saved between the skip
    /// and that dot would otherwise restore into a dot 0 that raises A12 the
    /// uninterrupted run did not.
    pub(crate) dot0_replaced: bool,
    pub(crate) status: PpuStatus,
    /// `$2003` OAMADDR.
    pub(crate) oam_addr: u8,
    /// `$2007` PPUDATA read buffer.
    pub(crate) data_buffer: u8,
    /// `mc-ppu-2007-render-buffer`: the most recent VRAM data-bus value (every
    /// rendering fetch updates it). During rendering a `$2007` read returns THIS
    /// (the pipeline's current fetch byte), not a read at `v` — the model the
    /// `AccuracyCoin` `$2007 Stress` test brackets (`$2007` read on every dot).
    pub(crate) render_data_bus: u8,
    /// `mc-ppu-2007-render-buffer`: PPU-dot countdown from a `$2007` read during
    /// rendering to the `PPUDATA` state machine's `data_buffer` reload. `TriCNES`
    /// reloads `PPU_ReadBuffer` via a latch cascade ~4 dots after read-END
    /// (`Emulator.cs` `PPU_DATA_StateMachine`); with R1's fixed CPU<->PPU mod-4
    /// phase the hardware landing dot is a constant +5 dots from the
    /// register-read sample point (empirical W2 sweep winner: 170/170 stable
    /// reads). Set at the read (`RENDER_BUFFER_DOT_DELAY`),
    /// decremented once per dot in `Ppu::tick` (end of the fetch dispatch); at
    /// 0 the buffer latches `render_data_bus` (the fetch cadence's latched bus
    /// value — never a fresh VRAM read, so zero new A12/mapper events).
    /// 0 = inactive. Serialized in the PPU snapshot v3 tail (W3-Stage-4,
    /// 2026-06-10) so an in-flight reload survives a save-state restore.
    pub(crate) ppudata_sm_countdown: u8,
    /// `mc-ppu-2007-render-buffer`: the v-glitch increment of the in-flight
    /// `$2007` read is still pending — performed at the `TStep` (= the countdown
    /// landing dot, after the buffer reload), per `TriCNES`
    /// `PPU_DATA_StateMachine_Half`. Serialized in the PPU snapshot v3 tail
    /// (paired with `ppudata_sm_countdown`).
    pub(crate) ppudata_v_inc_pending: bool,
    /// `mc-ppu-2007-render-buffer`: raw (pre-h-flip) sprite pattern bytes
    /// captured by `fetch_sprite_tile` per slot, so the per-dot sprite-fetch
    /// read cadence (dots 257-320) feeds `render_data_bus` the PT-lo / PT-hi
    /// values the PPU drove on the bus (the `$2007` buffer captures the raw
    /// bus byte, not the flipped shifter contents). Serialized in the PPU
    /// snapshot v3 tail.
    pub(crate) spr_fetch_lo_raw: [u8; 8],
    /// See [`Self::spr_fetch_lo_raw`].
    pub(crate) spr_fetch_hi_raw: [u8; 8],
    /// `mc-ppu-2007-render-buffer`: the nametable address latched by the ALE
    /// of sprite slot 0's first garbage NT read (dot 257) — captured BEFORE
    /// the dot-257 copy-hori, so the read at dot 258 uses the OLD `v` (the
    /// only sprite-interval read that does). Serialized in the PPU snapshot
    /// v3 tail (refreshed every rendered scanline).
    pub(crate) ppudata_spr0_nt_addr: u16,

    // === v2.0.3 (ADR 0030) octal-latch / 2-cycle-ALE multiplexed-bus model ===
    // Now the ONLY PPU fetch path (promoted from the experimental flag in
    // v2.0.3; the superseded v2.0.2 whole-dot stand-in was retired). In continuous
    // play these fields self-heal within a scanline (they reload on the next fetch
    // ALE), but a mid-render rollback/save-state checkpoint can capture them live —
    // so they ARE serialized in the `PPU_SNAPSHOT_VERSION` v5 tail (added in v2.0.3)
    // for netplay-rollback determinism. That bump is ADDITIVE (pre-v5 blobs upconvert
    // to the inactive rest defaults), NOT an ADR-0028 save-state format-epoch break.
    //
    // Ported from TriCNES (`TriCNES/Emulator.cs`, MIT, commit 9199870),
    // the AccuracyCoin author's own cycle-accurate C# emulator (a detailed
    // sub-cycle CPU/PPU/APU/DMA state machine), which is the
    // ground-truth oracle for the "ALE + Read" / "Hybrid Addresses" tests (the
    // vendored Mesen2 build does NOT pass them — see the ADR 0030 campaign audit).
    //
    // The PPU multiplexes its low 8 VRAM address pins (PA0-7) with the 8 data
    // pins (AD7-0). A 74LS373-class external octal latch (`octal_latch`) captures
    // A7-A0 on the address-latch-enable (ALE) half of each 2-cycle VRAM access;
    // on the read half the PPU drives only A13-A8 (the fetch address's high 6
    // bits, `& 0x3F00`) and the latch supplies A7-A0. The *effective* read
    // address is therefore the splice `(fetch_addr & 0x3F00) | octal_latch`
    // (TriCNES `FetchPPU`:153). When those halves desync — a mid-fetch `$2006`
    // high-byte update, or a `$2007`-read ALE that overlaps the fetch cadence and
    // freezes the latch on a stale DATA byte — the PPU reads a "hybrid" address it
    // never coherently drove.
    /// 74LS373 low-address octal latch (A7-A0). Loaded on each fetch's ALE
    /// with the driven address's low byte; frozen (goes stale) across a
    /// `$2007`-read/background-fetch ALE overlap. Serialized in the PPU snapshot
    /// v5 tail (v2.0.3): it self-heals within a scanline in continuous play, but a
    /// mid-render rollback checkpoint needs it restored for determinism.
    pub(crate) octal_latch: u8,
    /// The multiplexed PPU address/data bus. On a fetch's ALE (even) dot the full
    /// driven 14-bit address is written here; on the read (odd) dot the DATA byte
    /// is written back into the low 8 bits (the AD7-0 pins), so the register always
    /// reflects the true multiplexed bus value. The effective read address is the
    /// splice `(address_bus & 0x3F00) | octal_latch`. Serialized in the PPU snapshot
    /// v5 tail (v2.0.3) for mid-render rollback determinism (self-heals on the next
    /// fetch ALE in continuous play).
    pub(crate) address_bus: u16,
    /// Set on a fetch's ALE (even) dot after the address is driven onto
    /// [`Self::address_bus`]; consumed (cleared) by the matching read (odd) dot's
    /// [`Self::ale_splice`]. Distinguishes a read that followed a real ALE (main
    /// background dispatch, phases 0/2/4/6 → 1/3/5/7) from a read with NO preceding
    /// ALE (the dot-337-340 garbage nametable fetches), so the latter stays
    /// behavior-neutral (drives + latches coherently in-place rather than splicing
    /// a stale bus).
    pub(crate) ale_armed: bool,
    /// One-shot: the `$2007`-read ALE overlap froze `octal_latch` on the read's
    /// DATA byte, so the next background PATTERN fetch reads
    /// `(PAR-high 6):(stale low 8)` (`$0F03` -> `$0FFF`) — the "ALE + Read"
    /// corruption. Consumed by the next pattern (BG-lo/BG-hi) fetch: the latch is
    /// frozen at the PPUDATA state-machine landing dot and carried to the next
    /// pattern read via the natural ALE/read multiplex.
    pub(crate) pattern_latch_stale: bool,
    /// The delayed-`CopyV` countdown (`TriCNES`
    /// `PPU_Update2006Delay`, `Emulator.cs:1684-1704`). A `$2006` second write
    /// that lands DURING rendering does NOT copy `t -> v` immediately; it stages
    /// this PPU-dot countdown instead. While it runs, the background fetch
    /// cadence keeps advancing coarse-X (via `inc_hori_v` at phase 7) and the
    /// per-group phase-0 nametable ALE keeps loading `octal_latch` with the
    /// CURRENT (pre-copy) `v`'s NT-low byte — so by the time the countdown lands
    /// the latch NATURALLY holds the one-tile-ahead low byte (`$19`), and the
    /// nametable read's splice of the live `v`'s high bits with that latch
    /// (`ale_splice`) yields the hybrid address (`$2F19`) with no `+1 coarse-X`
    /// reconstruction. 0 = inactive. With the per-game coherent mid-line copy
    /// correction on (`coherent_midline_copy`), [`COPY_V_HELD`] marks a copy
    /// that reached its landing dot inside a fetch group and is held to the
    /// end of that group.
    pub(crate) copy_v_delay: u8,

    // === Internal scroll/address registers (loopy v/t/x/w) ===
    /// 15-bit "current VRAM address".
    pub(crate) v: u16,
    /// 15-bit "temporary VRAM address" (latched scroll/PPUADDR target).
    pub(crate) t: u16,
    /// 3-bit fine X scroll.
    pub(crate) x: u8,
    /// 1-bit write toggle for `$2005` / `$2006`.
    pub(crate) w: bool,

    // === Memory ===
    /// Console-side nametable VRAM (CIRAM, 2 KiB). Owned by the PPU; the
    /// mapper exposes a per-cart `nametable_address` mirroring map via
    /// [`PpuBus::nametable_address`] so the PPU can read/write CIRAM directly
    /// without going through `bus.ppu_read/write` for `$2000-$3EFF`.
    pub(crate) ciram: Box<[u8]>,
    /// Object Attribute Memory: 64 sprites × 4 bytes.
    pub(crate) oam: Box<[u8]>,
    /// Secondary OAM: up to 8 sprites for the next scanline. Populated
    /// during sprite evaluation in Sprint 2-3.
    pub(crate) secondary_oam: [u8; 32],
    /// Palette RAM: 32 entries, 6-bit each (high 2 bits open-bus on read).
    pub(crate) palette_ram: [u8; 32],

    // === v2.1.4 F2.3 optional OAM decay (opt-in, default-OFF) ===
    /// Per-8-byte-row last-touch timestamp, in **CPU cycles** (`dot_counter / 3`).
    /// OAM is 256 bytes = 32 rows of 8 bytes; `oam_decay_cycles[addr >> 3]` is the
    /// CPU cycle at which row `addr >> 3` was last refreshed by an OAM read/write.
    /// Only consulted when [`Self::oam_decay_enabled`] is set AND the region is
    /// NTSC/Dendy; otherwise it is dead state that never influences a read. Mirrors
    /// Mesen2's `_oamDecayCycles` (`Core/NES/NesPpu.cpp`).
    ///
    /// Serialized as a *relative age* in the PPU snapshot v7 tail (see
    /// `snapshot.rs`): the absolute timestamps reference the free-running,
    /// **un-serialized** `dot_counter`, so a raw absolute value would be meaningless
    /// after a rollback/restore rebased that counter. Storing `now - timestamp`
    /// (and reconstructing `now - age` on load, relative to the live counter) keeps
    /// a run-ahead / netplay `snapshot`→`restore` byte-identical to the forward run.
    ///
    /// Field POSITION here is not performance-relevant, and this was measured
    /// rather than assumed (v2.3.1 G2, `docs/performance.md`): neither adding
    /// `#[repr(C)]` nor moving this 256-byte cold array to the end of the struct
    /// produced a reproducible change on any workload. `Ppu` is ~2.8 KB and stays
    /// L1-resident across a frame, so layout has little left to buy.
    pub(crate) oam_decay_cycles: [u64; 32],
    /// v3.7.0 (`T-CABINET-OVERCLOCK-DECAY-STATE`): the decay clock's offset, in
    /// dots, `0..=2`. The clock is `(dot_counter - shift) / 3`
    /// ([`Self::oam_decay_now`]), not `dot_counter / 3`.
    ///
    /// WHY IT EXISTS. `dot_counter` is not serialized, so a restore keeps the
    /// LIVE counter and rebuilds each timestamp as `now - age`. That is exact
    /// only when the live counter and the saved one share a phase modulo 3:
    /// `floor((x + D) / 3) - floor(x / 3)` is constant in `x` only when `D` is a
    /// multiple of 3. At CPU overclock x2 a frame stops being a whole number of
    /// 3-dot cycles, the phases drift apart, and every age came out one larger
    /// after a restore. A Vs. `DualSystem` state then differed from the straight
    /// run in 64 bytes, inert with decay off but a desync to anything comparing
    /// state CRCs, such as `RetroArch` netplay.
    ///
    /// The snapshot now records the clock's phase, and a restore picks the shift
    /// that puts the live clock in that phase, so the rebase becomes a whole
    /// number of CPU cycles. A run that is never restored keeps shift 0 and
    /// computes exactly what it did before, so decay behaviour is unchanged.
    /// Like the timestamps it adjusts, this is bookkeeping around the derived
    /// decay model (see the module's `Provenance:` header), not a change to it.
    pub(crate) oam_decay_phase_shift: u8,
    /// Master enable for the OAM-decay model. **`false` by default** — a frontend /
    /// config knob (re-applied on load like `region` / `active_palette`), NOT part
    /// of the save-state. While `false`, every decay hook early-returns, so OAM
    /// reads/writes touch neither this flag's siblings nor `oam_decay_cycles`, and
    /// the framebuffer/audio/replay output is byte-identical to a decay-free build.
    pub(crate) oam_decay_enabled: bool,

    // === Open-bus latch (for $2000-$3FFF) ===
    /// Most recent value driven onto the PPU bus by any register access.
    pub(crate) open_bus: u8,
    /// Per-bit-group decay counters (in CPU cycles) until each bit group of
    /// the open-bus latch reads as 0.  Three groups, each with its own timer:
    ///   `[0]` bits 0-4, `[1]` bit 5, `[2]` bits 6-7.
    /// Required by `ppu_open_bus.nes` tests 7 and 9, which assert that some
    /// reads refresh only a subset of the bit groups (e.g., reading $2002
    /// must not refresh the low 5 bits' decay timer; palette $2007 reads
    /// must not refresh the high 2 bits' decay timer).
    pub(crate) open_bus_decay: [u32; 3],
    /// v3.7.4 wave 3D (MD-3) — the open-bus decay hardware option, in NTSC
    /// CPU cycles ([`Self::set_open_bus_decay_cycles`]; default
    /// [`OPEN_BUS_DECAY_DEFAULT_NTSC_CYCLES`]). Config, re-applied by the host
    /// and carried across a power cycle; **not** in the save-state (the
    /// running counters `open_bus_decay` are).
    pub(crate) open_bus_decay_setting: u32,
    /// The reload [`Self::refresh_open_bus`] arms each group with: the setting
    /// scaled to this region's CPU clock, so the decay lasts the same time on
    /// every console. Derived from `open_bus_decay_setting` + `region`.
    pub(crate) open_bus_decay_reload: u32,

    // === NMI line + frame counter ===
    /// `true` while the PPU is asserting NMI.
    pub(crate) nmi_line: bool,
    /// True for one frame after a `cpu_read_register($2002)` race so we
    /// suppress the VBL flag set + NMI for that frame (per
    /// `ppu_vbl_nmi/06-suppression.nes`). Toggled on the cycle the read
    /// hits at scanline 241 dot 0 / dot 1.
    pub(crate) suppress_vbl_this_frame: bool,
    /// Last-observed A12 level, for edge-triggered notifications.
    pub(crate) last_a12_level: bool,

    // === Scanline FSM ===
    /// Current dot (0..=340).
    pub(crate) dot: u16,
    /// Current scanline (-1 in pre-render, 0..=239 visible, 240 post-render,
    /// 241..=260/310 vblank). Stored as i16 to allow temporary -1.
    pub(crate) scanline: i16,
    /// Frames completed since power-on. Only a count: hosts phase turbo, timers
    /// and "run until frame N" on it. The skip reads [`Self::odd_frame`].
    pub(crate) frame: u64,
    /// The even/odd frame toggle the NTSC skip reads. It flips at every frame
    /// boundary, "regardless of whether rendering is enabled" (`NESdev` PPU
    /// frame timing). Apart from [`Self::frame`] since v3.8.0
    /// (`T-PPU-POWER-ON-PARITY`): the first whole frame after power-on is an
    /// even one, and it is frame number 1.
    pub(crate) odd_frame: bool,
    /// `frame_complete` latch — set to `true` on the dot the PPU finishes
    /// a frame; consumed by the run loop and cleared on next read.
    pub(crate) frame_complete: bool,

    // === Power-on / reset masking window ===
    /// CPU cycles remaining in the post-reset masking window. While > 0,
    /// writes to PPUCTRL/PPUMASK/PPUSCROLL/PPUADDR are silently ignored
    /// (reads still work).
    pub(crate) post_reset_mask_remaining: u32,

    // === Background fetch + shift register state ===
    /// Latched nametable byte from the current 8-cycle fetch group.
    pub(crate) nt_latch: u8,
    /// Latched attribute byte (palette) from the current 8-cycle fetch group.
    pub(crate) at_latch: u8,
    /// Latched BG pattern low byte from the current 8-cycle fetch group.
    pub(crate) bg_lo_latch: u8,
    /// Latched BG pattern high byte from the current 8-cycle fetch group.
    pub(crate) bg_hi_latch: u8,
    /// 16-bit BG pattern low shift register.
    pub(crate) bg_shift_lo: u16,
    /// 16-bit BG pattern high shift register.
    pub(crate) bg_shift_hi: u16,
    /// 16-bit attribute low shift register.
    ///
    /// Mirrors the 16-bit BG pattern shifters exactly: at each 8-dot
    /// reload the latched attribute bit is expanded to a full byte
    /// (`0x00` or `0xFF`) into bits 0-7, shifted left by 1 after each
    /// emit, and shifted left by 8 at the pre-fetch boundary (dots 328 /
    /// 336). Keeping it 16-bit (not the prior 8-bit + 1-bit-feed model)
    /// is what keeps the attribute in lockstep with the pattern bits
    /// through the dots 321-336 pre-fetch region, where `shift_bg` does
    /// not run and only the explicit `<<= 8` advances the registers.
    pub(crate) at_shift_lo: u16,
    /// 16-bit attribute high shift register. See [`Self::at_shift_lo`].
    pub(crate) at_shift_hi: u16,
    /// Optional per-tile extended attribute (MMC5 `ExGrafix`). Latched at
    /// the NT-byte fetch boundary; consumed by AT / BG-low / BG-high
    /// fetches in the same 8-dot group.
    pub(crate) ex_attr_latch: Option<ExAttribute>,
    /// Optional vertical split-screen state (MMC5 `$5200`-`$5202`). Latched
    /// at the NT-byte fetch boundary; consumed by AT / BG-low / BG-high
    /// fetches in the same 8-dot group. When `Some`, the BG fetches use the
    /// alt region's nametable address, attribute address, fine-Y, and CHR
    /// bank instead of the values derived from `v`.
    pub(crate) bg_split_latch: Option<BgSplitState>,

    // === Sprite rendering state ===
    /// Per-sprite shift registers (low + high pattern).
    pub(crate) spr_shift_lo: [u8; 8],
    pub(crate) spr_shift_hi: [u8; 8],
    /// Per-sprite latched attribute byte.
    pub(crate) spr_attr: [u8; 8],
    /// Per-sprite X-coordinate counter.
    pub(crate) spr_x: [u8; 8],
    /// v2.0 (ppu-sprite-shifter-counter): per-sprite persistent "halted" latch.
    /// Set when the X-counter reaches 0 (the sprite is drawing) and PERSISTS
    /// across a render-disable and the frame boundary; re-armed to "counting"
    /// at dot 339 for the loaded slots. Carries the Stale Sprite Shift Regs
    /// t5/6 behavior (a reloaded-but-halted sprite draws on the next rendering
    /// re-enable). Default build: absent (legacy `spr_x == 0` predicate).
    pub(crate) spr_halted: [bool; 8],
    /// Number of sprites loaded for the current scanline.
    pub(crate) spr_count: u8,
    /// `true` if sprite 0 is in the current scanline's sprite line-up.
    pub(crate) spr_zero_in_line: bool,
    /// Evaluation has ended on this dot, and its result is to be handed to the
    /// sprite units once the dot's pixel is out ([`Self::hand_over_sprites`]).
    /// Set and cleared within one dot, so no save state carries it.
    spr_handover_due: bool,

    // === Per-dot sprite-evaluation FSM state ===
    /// Sprite-eval read latch: byte read from primary OAM on odd cycles
    /// (1, 3, 5, ...) of dots 65-256, consumed by the immediately-following
    /// even-cycle write into secondary OAM.
    pub(crate) sprite_eval_read_latch: u8,
    /// Primary-OAM sprite index 0..=63 walked during dots 65-256.
    pub(crate) sprite_eval_n: u8,
    /// Per-sprite byte index 0..=3 walked during dots 65-256 (drives the
    /// buggy `n+m` increment when overflow detection mode is active).
    pub(crate) sprite_eval_m: u8,
    /// Number of in-range sprites found so far in this scanline's eval pass.
    pub(crate) sprite_eval_found: u8,
    /// Write index into `secondary_oam` (0..=31). Tracks how many bytes the
    /// per-dot FSM has committed so far.
    pub(crate) sprite_eval_sec_idx: u8,
    /// `true` when the current sprite (the one whose `y` byte just tested
    /// in-range) is still being copied — bytes 1, 2, 3 land in subsequent
    /// even-dot writes.
    pub(crate) sprite_eval_copying: bool,
    /// `true` when eval has exhausted primary OAM (n wrapped past 63) or
    /// overflow has been detected — remaining dots 65-256 idle out.
    pub(crate) sprite_eval_done: bool,
    /// `true` when 8 in-range sprites have been latched and the FSM is
    /// in overflow-detection mode (buggy `n+m` increment active).
    pub(crate) sprite_eval_overflow_search: bool,
    /// Eval-side latch for "sprite 0 is in the line being evaluated."
    /// Set during the current scanline's eval pass (dots 65..=256) when
    /// sprite 0 lands in-range; committed to [`Self::spr_zero_in_line`]
    /// at dot 256 alongside [`Self::spr_count`]. Keeping the eval-side
    /// latch separate from the rendering-side flag ensures the FSM
    /// doesn't trample the CURRENT scanline's sprite-0-hit signal while
    /// it's still being read by the dots 1..=256 sprite-pixel evaluator.
    pub(crate) sprite_eval_zero_found: bool,
    /// Phase 3a flag — tracks whether current scanline's eval is on
    /// its FIRST iteration (PPU cycle 66, first y-test).  Set at
    /// dot 0 of each visible scanline; cleared after the first y-test
    /// fires (in-range or not).  Per Mesen2 `ProcessSpriteEvaluation`
    /// line 1040-1044, sprite-zero fires IFF the FIRST y-test is in
    /// range — not "first in-range sprite found".  When OAMADDR is 0
    /// at eval start and OAM[0].y is in range, this matches the legacy
    /// `n == 0` check.  When OAMADDR != 0, this fires on whichever
    /// sprite the start position points to (sprite at OAMADDR / 4)
    /// if its y is in range, else NO sprite-zero is detected.
    pub(crate) sprite_eval_first_iter: bool,

    /// v2.0 Tier 1.2 — isolated OAM-data-bus model of the `NESdev`-documented PPU
    /// sprite-evaluation datapath (`NESdev` wiki "PPU sprite evaluation"). These
    /// fields exist ONLY under `ppu-oam-data-bus` and are read solely by `$2004`
    /// during rendering — the rendering / sprite-zero / overflow / MMC3
    /// sprite-fetch FSM uses `secondary_oam` + `sprite_eval_*` + `spr_*`, all
    /// untouched. `oam_bus_copybuffer` is the value `$2004` returns while the
    /// screen is drawn (the byte currently on the OAM data bus).
    ///
    /// Provenance: the OAM-data-bus and sprite-evaluation model is **derived
    /// from Mesen2's `NesPpu.cpp`** (`ProcessSpriteEvaluation` / `ReadSpriteRam`),
    /// GPL-3.0-or-later. See NOTICE and docs/originality-and-provenance.md (Section 1).
    pub(crate) oam_bus_copybuffer: u8,
    /// Parallel secondary OAM (the 32-byte sprite line buffer) for the bus model only.
    pub(crate) oam_bus_secondary: [u8; 32],
    /// Eval-pointer sprite index (0..=63) — which of the 64 primary sprites is examined.
    pub(crate) oam_bus_addr_h: u8,
    /// Eval-pointer byte-in-sprite (0..=3) — Y / tile / attr / X.
    pub(crate) oam_bus_addr_l: u8,
    /// Write index into the parallel secondary OAM.
    pub(crate) oam_bus_secondary_addr: u8,
    /// Primary OAM fully scanned / wrapped for this scanline.
    pub(crate) oam_bus_copy_done: bool,
    /// Currently copying an in-range sprite.
    pub(crate) oam_bus_sprite_in_range: bool,
    /// The 8-sprite-overflow PPU-bug countdown.
    pub(crate) oam_bus_overflow_counter: u8,

    /// OAM-corruption model — faithful port of `TriCNES`'s eval-pointer
    /// machinery (`Emulator.cs` `PPU_Render_SpriteEvaluation` lines
    /// 2664-2770 + `CorruptOAM` lines 2635-2651). Replaces the earlier
    /// Mesen2 `_corruptOamRow` row-flag model (`dot >> 1` index), which
    /// Mesen ships OFF by default (`EnablePpuOamRowCorruption=false`) and
    /// documents as unfinished. The bug it fixes: SMB3 (MMC3) toggles
    /// PPUMASK mid-visible-scanline to split its HUD; NMI/DMA jitter
    /// shifts the disable dot, and the raw-dot row index intermittently
    /// landed on Mario's OAM row (offset 40), wiping his sprite.
    ///
    /// `TriCNES` model: when rendering is disabled (1 -> 0) DURING sprite
    /// evaluation (dots 1-64, secondary-OAM clear, NOT the pre-render
    /// line), the corruption is DEFERRED — `oam_corruption_pending` is
    /// set and `oam_corruption_index` captures the live secondary-OAM
    /// write pointer (`OAM2Address`) at that instant. When rendering
    /// RE-ENABLES (or at the pre-render line), one OAM "row" of 8 bytes
    /// is replaced from row 0: `oam[index*8 + i] = oam[i]` for i in
    /// 0..8 (index 0x20 wraps to 0), and `secondary_oam[index] =
    /// secondary_oam[0]`.
    ///
    /// `oam2_addr` is the `OAM2Address` analogue maintained across the
    /// dots 1-64 clear window (our dots 65-256 active eval already walks
    /// `sprite_eval_sec_idx`, but the SMB3 HUD-split disable lands in the
    /// clear window where `sprite_eval_sec_idx` is held at 0, so the
    /// dedicated pointer is required to capture the right index).
    ///
    /// `oam_corruption_disabled` / `_instant` mirror `TriCNES`'s
    /// `PPU_OAMCorruptionRenderingDisabledOutOfVBlank` (1-dot-delayed,
    /// armed by the `$2001` write-delay) and `..._Instant` (the
    /// data-bus-immediate path: OAM eval observes the disable the same
    /// cycle). The disable edge is captured into `pending`/`index`
    /// during the dots 1-64 eval window; the actual corruption is
    /// committed at re-enable / pre-render.
    ///
    /// None of these fields are persisted in the PPU snapshot — like the
    /// rest of the per-dot sprite-eval FSM state (`sprite_eval_*`), they
    /// re-derive within a scanline/frame, matching the prior row-flag
    /// OAM-corruption model (also un-snapshotted).
    pub(crate) oam_corruption_pending: bool,
    pub(crate) oam_corruption_index: u8,
    pub(crate) oam_corruption_disabled: bool,
    pub(crate) oam_corruption_disabled_instant: bool,
    /// `OAM2Address` analogue: the secondary-OAM write pointer as it
    /// walks the dots 1-64 secondary-OAM clear window. Reset to 0 at the
    /// dot-1 boundary and incremented once per even clear dot, masked to
    /// 0x1F, exactly as `TriCNES` drives `OAM2Address` during dots 1-64.
    pub(crate) oam2_addr: u8,
    /// `OAM2Address` as a LIVE counter across sprite fetch (dots 257-320),
    /// and the "OAM2 Overflowed" flag that freezes it.
    ///
    /// Both rules are stated outright by `AccuracyCoin`'s own source, which is
    /// the specification here (MIT; stimulus, not a reference implementation):
    ///
    /// > When OAM2 is full, the PPU prevents further increments of the OAM2
    /// > Address, so the OAM2 Address is frozen at index 0. This flag ... is
    /// > cleared if rendering is enabled during dots 63, 255, and 339.
    ///
    /// The counter advances on EVEN dots (32 bytes across the 64-dot fetch).
    /// That yields 33 candidate increments over dots 256..=320, and the flag
    /// is what reconciles it: the 32nd wraps 0x1F -> 0 AND raises the flag,
    /// which suppresses the 33rd, leaving the address resting at 0. So the
    /// documented "`$2004` during dots 321-340 reads OAM2[0]" is not a special
    /// case — it is the ordinary end state of the counter, and the flag is
    /// load-bearing for it. Both `AccuracyCoin` `Misaligned OAM2 Address` and
    /// `Frozen OAM2 Increment` are explained by this one mechanism.
    ///
    /// **Snapshotted, in the `PPU_SNAPSHOT_VERSION` 9 tail** — unlike
    /// `oam2_addr` and the rest of the per-dot sprite-eval FSM, which re-derive
    /// within a scanline. This one cannot: the whole point of the live counter
    /// is that it REMEMBERS increments it did not take while rendering was off,
    /// so a restore that re-derived it would discard exactly the state the
    /// counter exists to carry. A pre-v9 blob has no such field and restores to
    /// `0` / `false` / `false`, which is the power-on state.
    pub(crate) oam2_fetch_addr: u8,
    pub(crate) oam2_overflowed: bool,
    /// The freeze flag LATCHED at the start of sprite fetch (dot 257).
    ///
    /// Read instead of `oam2_overflowed` by the sprite loader, because in the
    /// ordinary case the counter wraps and raises the flag near the END of the
    /// fetch window (dot 318) -- reading the live flag would then retroactively
    /// force the last slot to OAM2[0] and corrupt every game's final sprite.
    /// The hardware behaviour under test is about the flag's state going IN.
    pub(crate) oam2_fetch_frozen: bool,
    /// Previous-tick rendering-enabled state — tracks the rising /
    /// falling edge of `mask.rendering_enabled()` so the 1->0 edge
    /// BG-shifter fix-up fires on the correct transition.
    pub(crate) prev_rendering_enabled: bool,
    /// v2.0 (ported from branch `ae30785`) — 1-PPU-dot-delayed rendering-enabled
    /// gate. Per Mesen2 `NesPpu::UpdateState`: a `$2001` write toggling
    /// `SHOW_BG|SHOW_SPRITE` takes effect on the rendering pipeline one PPU dot
    /// later (the `mask` bit-fields update immediately for pixel output; this
    /// delayed copy gates the fetch/shift/sprite-eval pipeline). When rendering
    /// is stable this equals `mask.rendering_enabled()`, so only mid-scanline
    /// `$2001` toggles observe the delay. The `ppu-sprite-shifter-counter`
    /// feature reads it (via `rendering_gate`); the default build uses the
    /// immediate value, so flag-off is byte-identical. Updated at tick end.
    pub(crate) rendering_enabled_delayed: bool,

    /// Two-dots-ago rendering value, for the v2.6.18 depth knob only.
    #[cfg(feature = "phi2-write-sweep")]
    pub(crate) render_gate_prev2: bool,

    /// Rendering as it stood TWO dots ago -- the gate the dot-256 vertical
    /// increment reads, and the only consumer that needs a second stage.
    ///
    /// v2.6.18. `AccuracyCoin`'s `Frozen OAM2 Increment` test 2 states the rule
    /// this models: *"Rendering is enabled on dot 256, but the PPU's vertical
    /// scroll is NOT incremented."* That sentence only parses if the enable IS
    /// on dot 256 -- so an enable in force from the start of dot 256 must not
    /// fire dot 256's increment, and the increment therefore sees the mask one
    /// dot deeper than [`Ppu::rendering_enabled_delayed`] does.
    ///
    /// Measured rather than fitted: a `$2001` write whose effect lands during
    /// dot N is in force from the start of N+1, and the ROM over-determines the
    /// depth (the dot-256 increment must not fire, the dot-257 latch must), so
    /// `d = 257 - 255 = 2`. Both neighbouring depths fail -- one dot shallower
    /// is byte-identical to the unfixed build, one dot deeper breaks test 2.
    pub(crate) rendering_enabled_delayed2: bool,

    /// The dot-339 sprite re-arm, deferred past scanline 0's first pixel
    /// because the odd-frame skip removed the dot at which hardware sees it.
    ///
    /// v2.9.5. The shifters are told to start counting on dot 339 and see the
    /// signal a dot late, at 340. When an odd frame skips pre-render dot 340,
    /// every loaded shifter therefore starts scanline 0 still in the drawing
    /// state. It outputs its first pixel at X=0 and shifts, then counts one dot
    /// late, so pixels 1-7 land where they always do and only the first moves
    /// (`forums.nesdev.org/viewtopic.php?t=26291`, from `Visual2C02` analysis).
    /// This is what `AccuracyCoin`'s `Sprites On Scanline 0` reads as a
    /// composite 2C02: code 1, where the missing alternation had read as an
    /// RGB PPU, code 2.
    ///
    /// Set by the skip in `advance_dot` and cleared after pixel 0 in
    /// `emit_pixel`. It lives across the frame boundary, where run-ahead and
    /// save states snapshot, so it is serialized (`PPU_SNAPSHOT_VERSION` 11).
    pub(crate) spr_rearm_deferred: bool,

    /// v2.6.18 (`phi2-write-sweep` only): a shared four-stage `$2001` history,
    /// newest first, that each swept consumer gate reads at its OWN depth.
    ///
    /// The first version of `OAM2_GATE_LAG` borrowed the odd-frame-skip
    /// pipeline, which capped the reachable depth at two AND coupled two
    /// unrelated consumers. The measurement that mattered lives past that cap:
    /// at the shipped placement `Frozen OAM2 Increment` closes only with the
    /// OAM2 gate deeper than the skip pipeline can express.
    #[cfg(feature = "phi2-write-sweep")]
    pub(crate) sweep_mask_history: [PpuMask; 4],

    /// v2.0 Phase 6 (`mc-ppu-subpos`): the analog `$2001` BG-shift-register
    /// RELOAD delay. The shifter reload gates on `bg_reload_render`, which tracks
    /// the live `self.mask` rendering-enable bit EXCEPT during the
    /// `MASK_WRITE_DELAY`-dot window after a `$2001` write, where it stays frozen
    /// at its prior value (`TriCNES` gates the fetch/reload on
    /// `PPU_Mask_Show*_Delayed` while the per-half-dot SHIFT runs on the
    /// IMMEDIATE mask). So on a render re-enable the shifter advances for
    /// `MASK_WRITE_DELAY` dots (injecting the serial-in '1') BEFORE the reload
    /// resumes -> one reload is SKIPPED and the accumulated '1's reach the output
    /// (BG Serial In), without perturbing the sprite/pixel/shift path. Because it
    /// re-syncs to the live mask whenever settled, a direct mask set (unit tests,
    /// save-state restore) leaves it consistent. `mask_write_delay` is the
    /// remaining freeze countdown (0 = settled). Serialized in the PPU
    /// snapshot v3 tail (W3-Stage-4, 2026-06-10) so an in-flight freeze
    /// survives a save-state restore.
    pub(crate) bg_reload_render: bool,
    pub(crate) mask_write_delay: u8,

    /// v1.4.0 Workstream F (F1) — scanline-stable rendering-classification
    /// cache. `visible` / `pre_render` / `render_line` are pure functions of
    /// `self.scanline` + `self.region`, so they only change when the scanline
    /// advances. The hot per-dot `tick` recomputes them ~7 branches deep
    /// 89,342 times/frame; instead we recompute them once when the scanline
    /// changes (detected via the `flags_cached_scanline` sentinel) and read the
    /// cached copies on every other dot. Byte-identical by construction (same
    /// values, computed less often) and self-healing across reset / save-state
    /// restore (the sentinel starts mismatched, forcing a recompute on the
    /// first tick). NOT part of the PPU snapshot — pure derived data.
    pub(crate) cached_visible: bool,
    pub(crate) cached_pre_render: bool,
    pub(crate) cached_render_line: bool,
    /// v3.7.4 (AO-6) — this scanline is inside the 2C07's forced OAM-refresh
    /// window ([`Self::pal_oam_refresh_line`]); derived from `scanline` +
    /// `region` and keyed by the same [`Self::flags_cached_scanline`]
    /// sentinel. NOT part of the snapshot.
    pub(crate) cached_pal_oam_refresh: bool,
    /// v2.2.3 P2 — `true` on an **idle** line: not visible, not pre-render, and
    /// not the VBL-set line (`vblank_start_line`). On NTSC that is line 240
    /// (post-render) plus lines 242..=260 — 20 of 262. Such a line issues no
    /// fetch, emits no pixel, runs no sprite evaluation, and raises no event, so
    /// its dots are eligible for [`Self::tick_idle_line_fast`]. Derived from
    /// `scanline` + `region` exactly like the three flags above, and keyed by
    /// the same [`Self::flags_cached_scanline`] sentinel.
    #[cfg(feature = "ppu-idle-line-fast")]
    pub(crate) cached_idle_line: bool,
    /// Sentinel: the scanline `cached_*` were last computed for. `i16::MIN`
    /// (an impossible scanline) forces a recompute on the first tick.
    pub(crate) flags_cached_scanline: i16,

    /// Active output palette. Defaults to the 2C02 composite palette so normal
    /// NES/Famicom rendering is byte-for-byte unchanged; set to one of the RGB
    /// variants for Vs. System / PlayChoice-10 carts (see [`Ppu::set_palette`]).
    /// Construction-time configuration only — never mutated during emulation, so
    /// it is intentionally NOT part of the PPU save-state snapshot (it is
    /// re-derived from the cartridge header on load).
    pub(crate) active_palette: crate::palette::PpuPalette,
    /// v2.8.0 Phase 4 — precomputed `(emphasis bits << 6) | color` → RGBA8
    /// lookup (8 emphasis combinations × 64 colors = 512 entries, 2 KiB).
    /// Built from the same pure [`crate::palette::palette_color_to_rgba`]
    /// the per-pixel path used to call, so it is byte-identical by
    /// construction; rebuilt whenever [`Ppu::set_palette`] changes the
    /// active palette. Saves a palette-variant match + emphasis branches
    /// per emitted pixel (61,440/frame). NOT part of the save-state
    /// (derived data).
    pub(crate) rgba_lut: [[u8; 4]; 512],
    /// v1.1.0 beta.1 (T-110-A3) — optional custom 64-entry base palette from a
    /// loaded `.pal` file. `None` (default) = use the built-in palette for the
    /// active [`crate::palette::PpuPalette`], so default rendering is
    /// byte-identical. When `Some`, [`Self::rgba_lut`] is built from it via the
    /// composite emphasis model. A frontend presentation override — NOT part of
    /// the save-state (it persists across save/load like the active palette).
    pub(crate) custom_palette: Option<[[u8; 3]; 64]>,
    /// True when this is a 2C05 PPU: `$2000`/`$2001` are swapped and `$2002`
    /// returns the 2C05 sub-variant identifier in its low bits. Default false
    /// (a 2C02 / 2C03 / 2C04, none of which swap or report an id).
    pub(crate) is_2c05: bool,
    /// 2C05 sub-variant `$2002` identifier byte (e.g. `$3D` for 2C05-02). Only
    /// consulted when [`Self::is_2c05`] is true. Combined into the low 5 bits
    /// of a `$2002` read per nesdev "PPU registers" §2C05 identifier.
    pub(crate) id_2c05: u8,

    /// v2.1.7 P5 — selected 2C02 die revision. Gates the OAMADDR (`$2003`)
    /// write-during-rendering OAM corruption glitch (see [`PpuRevision`]). The
    /// [`PpuRevision::default`] ([`PpuRevision::Rp2c02H`]) models NO extra
    /// corruption, so the default build is byte-identical. Construction / config
    /// only — never mutated by emulation and, like [`Self::active_palette`] /
    /// [`Self::region`], re-applied on load rather than serialized in the
    /// snapshot (the corruption *state* it can arm — `oam_corruption_pending` /
    /// `oam_corruption_index` — IS in the v6 snapshot tail, so an armed
    /// corruption still round-trips).
    pub(crate) die_revision: PpuRevision,
    /// v2.1.7 P5 — the power-up palette-RAM contents selected for this PPU (see
    /// [`PaletteInit`]). Stored so a power-cycle can re-apply it after the PPU is
    /// reconstructed. The [`PaletteInit::default`] ([`PaletteInit::Zeroed`])
    /// leaves palette RAM all-zero (the established default), keeping default
    /// rendering byte-identical. Config, not serialized (it writes
    /// [`Self::palette_ram`], which the snapshot already carries).
    pub(crate) power_up_palette: PaletteInit,

    /// Framebuffer (RGBA8). Filled by Sprint 2-2/2-3 rendering.
    pub(crate) framebuffer: Box<[u8]>,

    /// v1.1.0 beta.1 (T-110-A1) — parallel per-pixel **palette-index**
    /// framebuffer for the true composite `NES_NTSC` filter. Each entry is the
    /// 9-bit `(emphasis << 6) | colour_index` value (0..=511) written in the
    /// same emit path as [`Self::framebuffer`], so it is a faithful index-space
    /// mirror of the RGBA output. The frontend uploads it as an `R16Uint`
    /// texture and reconstructs the composite signal in a shader. Purely an
    /// output buffer: it changes no logical state, so the determinism /
    /// `AccuracyCoin` contract is unaffected. Unlike `framebuffer` (which IS in
    /// the save-state), this and `dot_counter` / `frame_ntsc_phase` are NOT
    /// serialized — they are regenerated on the next emitted frame, so a state
    /// loaded while paused shows correct NTSC from the first frame after resume.
    pub(crate) index_framebuffer: Box<[u16]>,
    /// How many dots took the specialized fast path (`ppu-fetch-trace` only).
    ///
    /// Not telemetry. It exists so a test can assert it EXERCISED the fast path
    /// rather than passing because the path was never entered — the failure this
    /// project keeps finding, where a check agrees about something it never
    /// reached. A review of #450 claimed the fast path bypasses the fetch trace;
    /// the test refuting that is worthless unless it can show the path ran, and
    /// this is how it shows it.
    #[cfg(feature = "ppu-fetch-trace")]
    pub fast_path_hits: u64,

    /// Free-running PPU master-cycle counter (one increment per [`Self::tick`]),
    /// the basis for the per-frame NTSC colour phase. Output-only / cosmetic
    /// (drives only the optional NTSC filter's dot-crawl); not part of the
    /// save-state. Wraps harmlessly.
    pub(crate) dot_counter: u64,

    /// NTSC composite colour phase snapshotted at each frame boundary, the
    /// per-frame `videoPhase` consumed by the `NES_NTSC` filter (the shader
    /// derives the per-scanline / per-pixel phase from this base). `0..=2` on
    /// NTSC, always 0 on PAL/Dendy.
    /// Cosmetic; not part of the save-state.
    pub(crate) frame_ntsc_phase: u8,

    /// v1.7.0 "Forge" Workstream F3 — PPU extra-scanlines overclock.
    ///
    /// Number of EXTRA blank scanlines to insert into the vblank period each
    /// frame (immediately before the pre-render line), at the existing dot
    /// resolution (Mesen2 `UpdateTimings`). These lines render nothing, emit no
    /// pixels, set/clear no PPU flags, and fire no VBL/NMI/A12 events — they are
    /// pure additional CPU run-time per frame, giving games more compute headroom
    /// without altering the visible image. **Off by default (`0`)**; the
    /// `advance_dot` insertion path is entirely guarded by `extra_scanlines != 0`,
    /// so at the default this field changes nothing and the frame is
    /// byte-identical to stock. Distinct from the CPU-multiplier overclock
    /// (`Nes::set_cpu_overclock`, v3.1.0, in the bus). A frontend config knob,
    /// NOT part of the save-state (re-applied by the frontend on restore, like
    /// `region` / `active_palette`).
    pub(crate) extra_scanlines: u16,
    /// v3.1.0 (`T-SPRITE-LIMIT`, FE-02): draw the sprites beyond the eighth on
    /// a scanline. **Render-only**: sprite evaluation, secondary OAM, the
    /// overflow flag, sprite-0 hit and every real sprite fetch (with its A12
    /// edges) are untouched. The extra sprites' patterns are read after the
    /// eight real fetches, through [`PpuBus::chr_reads_are_pure`] boards only,
    /// with no A12 notification, and they draw behind all eight hardware
    /// sprites (a higher OAM index is a lower priority). Off by default;
    /// configuration, carried across a power cycle by
    /// [`Self::adopt_settings_from`] and in movies / netplay by the core's
    /// `HardwareOptions`.
    pub(crate) sprite_limit_disabled: bool,
    /// v3.6.2 (`T-RADRACER-COHERENT-COPY`) — the per-game coherent mid-line
    /// copy correction. **A deliberate departure from hardware**, off by
    /// default and turned on by the core for *Rad Racer* only (by ROM CRC).
    ///
    /// On a real 2C02 a `$2006` second write during rendering copies `t` into
    /// `v` a few dots later ([`COPY_V_DELAY`]), wherever that falls. When it
    /// falls INSIDE an 8-dot background fetch group, that group's tile is
    /// fetched from two addresses: a nametable read between its two halves
    /// takes the "Hybrid Addresses" splice `AccuracyCoin` tests, and a pattern
    /// read after the copy takes the new fine Y under the old tile number.
    /// *Rad Racer* writes `$2006` mid-scanline on several lines, and its
    /// sprite-0-timed loops land those copies a few dots apart from frame to
    /// frame, so on about one frame in eleven an 8-pixel tile right of the
    /// road (line 139) and one at the horizon (line 114) is drawn wrong. A
    /// real NES draws them too: a 2012 nesdev report describes a "very
    /// noticable glitch" on the right at that line on a console.
    ///
    /// With this on, a copy whose countdown ends inside a fetch group on a
    /// rendered line is held ([`COPY_V_HELD`]) to the end of that group: it
    /// lands at the group's coarse-X increment (its last dot, after its last
    /// fetch), and the increment applies to it, so every tile is fetched from
    /// one address and everything after the group is exactly what the unheld
    /// copy produces. If the group stops fetching first, it lands plain on the
    /// first dot outside it. Configuration, carried across a
    /// power cycle by [`Self::adopt_settings_from`] and in movies / netplay by
    /// the core's `HardwareOptions`; not a snapshot field.
    pub(crate) coherent_midline_copy: bool,
    /// v3.1.0 — the extra sprites fetched for the next scanline (snapshot v13):
    /// how many, and for each the h-flip-applied pattern bytes, attributes and
    /// X. Always 0 while `sprite_limit_disabled` is off.
    pub(crate) spr_extra_count: u8,
    pub(crate) spr_extra_lo: [u8; MAX_EXTRA_SPRITES],
    pub(crate) spr_extra_hi: [u8; MAX_EXTRA_SPRITES],
    pub(crate) spr_extra_attr: [u8; MAX_EXTRA_SPRITES],
    pub(crate) spr_extra_x: [u8; MAX_EXTRA_SPRITES],
    /// v1.7.0 F3 — countdown of extra blank scanlines remaining for the CURRENT
    /// frame's vblank insertion. Loaded from [`Self::extra_scanlines`] when the
    /// PPU reaches the insertion point and decremented one extra line at a time.
    /// `0` when no insertion is in flight. Snapshotted (snapshot v4) so a
    /// save-state taken mid-insertion restores the in-flight countdown rather
    /// than resuming as `0` and desyncing. The configured count itself
    /// (`extra_scanlines`) stays a non-persisted frontend knob, re-applied on
    /// restore. At the default `extra_scanlines == 0` this is always `0`.
    pub(crate) extra_lines_remaining: u16,

    /// v2.1.8 A1 — enable the specialized straight-line per-dot fast path for
    /// the common visible-scanline BG-render window (see [`Self::tick`] and
    /// `docs/performance.md`). When `true`, visible scanline dots `1..=256`
    /// whose per-dot state is provably "undisturbed" (no pending `$2006`
    /// copy-V, no PPUMASK write-delay, no PPUDATA state machine in flight, no
    /// armed/pending OAM-corruption, warm scanline classification cache,
    /// stable rendering-enable) are dispatched to
    /// [`Self::tick_visible_render_fast`], which executes the identical
    /// helper sequence with the statically-dead event/bookkeeping branches
    /// pruned. Any disturbance drops instantly back to the exact path.
    /// **Not serialized** — a frontend/config knob re-applied on restore.
    ///
    /// **Default `true` since the v2.2.3 performance pass (was default-OFF for
    /// v2.1.8 .. v2.2.2).** A1 shipped this off deliberately: it was that
    /// roadmap's highest-risk item, and keeping it off left the shipped build
    /// byte-identical while the differential test and the oracle suites proved
    /// correctness. Both conditions A1 named for promotion are now met —
    ///
    /// * **byte-identity**, held continuously since v2.1.8 by
    ///   `crates/rustynes-test-harness/tests/fast_dotloop_diff.rs`, which runs
    ///   a ROM corpus through BOTH paths and asserts identical framebuffer,
    ///   palette-index framebuffer, audio, CPU-cycle count and full core
    ///   snapshot **every frame** (so the fast path has never been unproven —
    ///   only unshipped); and
    /// * **a clean-host Criterion confirmation** of the win: `full_frame`
    ///   `nes_run_frame_nestest` 4.4343 ms -> 3.9331 ms, **-11.3%**, on a quiet
    ///   host, reproducing A1's interleaved +12.3% measurement. The
    ///   rendering-disabled `flowing_palette` workload is unchanged (-0.07%,
    ///   noise) because its guard bails at `rendering_enabled()`.
    ///
    /// Promotion changes the *default*, not the behaviour: the frame the fast
    /// path produces is the frame the exact path produces, by construction and
    /// by test. `false` still selects the fully-general per-dot path and
    /// remains the fallback for any future doubt.
    pub(crate) fast_dotloop: bool,

    /// Optional per-PPU-dot state trace (Session-10 observability
    /// tooling). Gated on the `ppu-state-trace` cargo feature so
    /// the default build pays no memory or codegen cost. See
    /// `docs/adr/0005-ppu-state-trace.md`.
    #[cfg(feature = "ppu-state-trace")]
    pub(crate) state_trace: Option<crate::state_trace::PpuStateTrace>,

    /// The CPU cycle the dots being ticked belong to, stamped into every state
    /// record. Written once per CPU cycle by the bus, before those dots run.
    ///
    /// Feature-gated, so the default build carries neither the field nor the
    /// store: this is bookkeeping for a diagnostic, and the tick path is the
    /// hottest loop in the emulator.
    #[cfg(feature = "ppu-state-trace")]
    pub(crate) trace_cpu_cycle: u64,
    /// Per-dot PPU bus address capture. See [`crate::fetch_trace`].
    #[cfg(feature = "ppu-fetch-trace")]
    pub(crate) fetch_trace: Option<crate::fetch_trace::FetchTrace>,

    /// v1.2.0 beta.2 (Workstream C3) — per-pixel HD-pack tile-source buffer
    /// (256 × 240 [`HdTileSource`] records), written in [`Self::emit_pixel`]
    /// in lockstep with [`Self::index_framebuffer`]. Output-only telemetry,
    /// gated on the `hd-pack` cargo feature so the default build pays no
    /// memory or codegen cost. Not part of the save-state.
    ///
    /// v3.8.2: a whole frame of records while `hd_armed`, empty otherwise.
    #[cfg(feature = "hd-pack")]
    pub(crate) hd_tile_source: Box<[HdTileSource]>,
    /// v3.8.3: beside each of those records, which of [`Self::hd_contents`] its tile is.
    #[cfg(feature = "hd-pack")]
    pub(crate) hd_tile_content: Box<[u16]>,
    /// v3.8.2 (S3.1): whether the HD-pack telemetry runs. ON in a new PPU, as it
    /// always was, so that a host that knows nothing of the switch loses nothing.
    ///
    /// Compiled in is not the same as wanted: until v3.8.2 every build with the
    /// `hd-pack` feature, which is every desktop release and both mobile apps,
    /// filled the 61,440 records of every frame with no pack loaded, for about
    /// 11% of the frame time. A host turns it off with
    /// [`Self::set_hd_tile_telemetry`]. While it is off none of the `hd_*` fields
    /// is written, no record is built, and the sprite scan in
    /// [`Self::emit_pixel`] stops at the winner as the plain build does.
    #[cfg(feature = "hd-pack")]
    pub(crate) hd_armed: bool,

    /// v1.2.0 beta.2 (Workstream C3) — BG tile CHR base address latched at
    /// `fetch_bg_lo` time, then reloaded into the 2-stage `hd_bg_addr_*`
    /// queue in `reload_bg_shift_regs` so it tracks the BG pattern shift
    /// registers tile-for-tile. Pure telemetry; only touched when `hd-pack`
    /// is enabled.
    #[cfg(feature = "hd-pack")]
    pub(crate) hd_bg_addr_latch: u16,
    /// CHR base address of the BG tile currently feeding the shifters' high
    /// byte (the tile being displayed). See [`Self::hd_bg_addr_latch`].
    #[cfg(feature = "hd-pack")]
    pub(crate) hd_bg_addr_cur: u16,
    /// CHR base address of the next BG tile (shifters' low byte). Promoted to
    /// `hd_bg_addr_cur` on the prefetch byte-shift / per-tile boundary.
    #[cfg(feature = "hd-pack")]
    pub(crate) hd_bg_addr_next: u16,
    /// CHR base address fetched per sprite slot at `fetch_sprite_tile` time,
    /// consumed by `emit_pixel` for HD-pack sprite substitution.
    #[cfg(feature = "hd-pack")]
    pub(crate) hd_spr_addr: [u16; 8],
    /// The sprite's ORIGIN screen X per slot (the un-decremented `spr_x`), so
    /// `emit_pixel` can derive the column within the sprite for HD positioning.
    #[cfg(feature = "hd-pack")]
    pub(crate) hd_spr_x: [u8; 8],
    /// The sprite's flip-baked texel ROW (0..=7) per slot, captured at fetch (the
    /// `emit_pixel`-time scanline isn't enough to recover it post-shift).
    #[cfg(feature = "hd-pack")]
    pub(crate) hd_spr_off_y: [u8; 8],
    /// Absolute CHR-ROM tile index (`chr_phys/16`, or [`HD_CHR_RAM`]) tracked in
    /// lock-step with the `hd_bg_addr_*` cascade — the CHR-ROM HD-pack key.
    #[cfg(feature = "hd-pack")]
    pub(crate) hd_bg_idx_latch: u32,
    /// CHR-ROM tile index of the BG tile feeding the shifters' high byte.
    #[cfg(feature = "hd-pack")]
    pub(crate) hd_bg_idx_cur: u32,
    /// CHR-ROM tile index of the next BG tile (shifters' low byte).
    #[cfg(feature = "hd-pack")]
    pub(crate) hd_bg_idx_next: u32,
    /// Where each stage's tile is in [`Self::hd_contents`]: the latch, the tile shown and
    /// the one after it, and the sprites (v3.8.3).
    #[cfg(feature = "hd-pack")]
    pub(crate) hd_bg_con_latch: u16,
    /// See [`Self::hd_bg_con_latch`].
    #[cfg(feature = "hd-pack")]
    pub(crate) hd_bg_con_cur: u16,
    /// See [`Self::hd_bg_con_latch`].
    #[cfg(feature = "hd-pack")]
    pub(crate) hd_bg_con_next: u16,
    /// See [`Self::hd_bg_con_latch`].
    #[cfg(feature = "hd-pack")]
    pub(crate) hd_spr_con: [u16; 8],
    /// The bytes of the tiles fetched lately. Boxed: a console is moved about by value.
    #[cfg(feature = "hd-pack")]
    pub(crate) hd_contents: Box<crate::hd_contents::HdContents>,
    /// Absolute CHR-ROM tile index per sprite slot (or [`HD_CHR_RAM`]).
    #[cfg(feature = "hd-pack")]
    pub(crate) hd_spr_idx: [u32; 8],
    /// For the same telemetry, of each extra sprite (`spr_extra_*`) on the line:
    /// the pattern row address (row kept, flip-V applied) and the absolute
    /// CHR-ROM tile index (or [`HD_CHR_RAM`]). Filled only while armed. A `Vec`,
    /// for the size of this struct: consoles are built on the stack. It has room
    /// for a full line from the start, so filling it never allocates.
    #[cfg(feature = "hd-pack")]
    pub(crate) hd_extra: alloc::vec::Vec<(u16, u32, u16)>,

    /// v2.3.2 "Lucid" — per-byte write attribution for CIRAM / OAM / palette RAM.
    ///
    /// `None` (the default) until the frontend arms it via
    /// [`Self::set_write_attribution`], so an unarmed `debug-hooks` build pays one
    /// `Option` test per PPU-memory write and no heap at all. Output-only
    /// telemetry: nothing in the emulation path reads it, so an armed store is
    /// bit-identical to an unarmed one. Deliberately NOT part of the save-state —
    /// attribution describes writes *this session* performed, and a restored
    /// state's bytes have no such history (see [`crate::provenance`]).
    #[cfg(feature = "debug-hooks")]
    pub(crate) write_attrib: Option<Box<crate::provenance::WriteAttribution>>,
    /// The `(pc, cycle)` of the CPU instruction currently executing, pushed down
    /// by the bus before each `$2000-$3FFF` register write and before each OAM
    /// DMA burst. Stamped into every attribution record made while it is set.
    ///
    /// The PPU cannot derive this itself: it never sees the CPU's program
    /// counter, and the effective VRAM destination the bus would need to record
    /// the attribution itself lives in the PPU's internal `v` register. Splitting
    /// the two halves this way is what lets each side contribute only what it
    /// actually knows.
    #[cfg(feature = "debug-hooks")]
    pub(crate) attrib_pc: u16,
    /// CPU cycle counterpart of [`Self::attrib_pc`].
    #[cfg(feature = "debug-hooks")]
    pub(crate) attrib_cycle: u64,
    /// The `(pc, cycle)` of the `STA $4014` that armed the in-flight OAM DMA.
    ///
    /// Separate from [`Self::attrib_pc`] because the burst does not run during
    /// the triggering instruction: `$4014` only sets `dma_pending`, and the 513
    /// or 514 DMA cycles are then stolen from the instructions that follow. By
    /// the time the first byte lands, [`Self::attrib_pc`] has already advanced to
    /// whichever instruction is being halted — an answer that is true about the
    /// *timing* and wrong about the *cause*. The bus latches this pair at the
    /// `$4014` write via [`Self::latch_dma_attrib_context`] so every byte of the
    /// burst names the store that actually caused it.
    #[cfg(feature = "debug-hooks")]
    pub(crate) dma_attrib_pc: u16,
    /// CPU cycle counterpart of [`Self::dma_attrib_pc`].
    #[cfg(feature = "debug-hooks")]
    pub(crate) dma_attrib_cycle: u64,

    /// v2.3.2 "Lucid" phase 2 — per-pixel provenance for the current frame.
    ///
    /// `None` until armed, like [`Self::write_attrib`]. Overwritten in place
    /// every frame, exactly like the framebuffer it shadows.
    #[cfg(feature = "debug-hooks")]
    pub(crate) prov_frame: Option<Box<crate::provenance::PixelProvenanceFrame>>,
    /// Fast "is provenance armed?" flag, mirroring `prov_frame.is_some()`.
    ///
    /// `emit_pixel` runs 61,440 times a frame and is one of the two hottest
    /// functions in the emulator, so the per-pixel guard is a plain `bool` load
    /// rather than an `Option<Box<..>>` discriminant behind a pointer. Same
    /// shape as the bus's `event_logging` / `access_logging` flags.
    #[cfg(feature = "debug-hooks")]
    pub(crate) prov_armed: bool,
    /// Nametable address of the most recent NT fetch, awaiting commit.
    ///
    /// Held separately from [`Self::prov_bg_latch`] because the PPU performs two
    /// **dummy nametable fetches** at dots 337-340, after the pre-render line's
    /// last real tile has been fetched but before the visible line's first
    /// reload consumes it. Writing the NT address straight into the latch let
    /// those dummies overwrite the pending tile, so the first visible tile group
    /// reported the address of the tile after it. A tile is defined when its
    /// PATTERN is fetched — which the dummy fetches never do — so the pending
    /// addresses are committed in `fetch_bg_lo`.
    #[cfg(feature = "debug-hooks")]
    pub(crate) prov_nt_pending: u16,
    /// Attribute address awaiting commit. See [`Self::prov_nt_pending`].
    #[cfg(feature = "debug-hooks")]
    pub(crate) prov_at_pending: u16,
    /// Addresses of the background tile most recently FETCHED (the tile two
    /// slots ahead of the one on screen). Committed at pattern-fetch time;
    /// promoted through `next` into `cur` by the same shift-register reloads
    /// that move the pattern bytes, so the cascade stays tile-for-tile aligned
    /// with what the shifters are emitting.
    #[cfg(feature = "debug-hooks")]
    pub(crate) prov_bg_latch: ProvBgAddrs,
    /// Addresses of the background tile currently BEING DISPLAYED — the one
    /// `emit_pixel` must report.
    ///
    /// This cascade exists because `v` cannot answer the question: by the time a
    /// tile's pixels reach the screen, `v` has already advanced two tiles past
    /// it. Deriving the nametable address from `v` at emit time would be wrong
    /// for every pixel, and wrong in a way that looks plausible.
    #[cfg(feature = "debug-hooks")]
    pub(crate) prov_bg_cur: ProvBgAddrs,
    /// Addresses of the next background tile (the shifters' low byte), promoted
    /// into [`Self::prov_bg_cur`] on the per-tile boundary.
    #[cfg(feature = "debug-hooks")]
    pub(crate) prov_bg_next: ProvBgAddrs,
    /// Pattern address fetched per sprite slot, so a sprite pixel can report the
    /// CHR row behind it. Mirrors the `hd-pack` `hd_spr_addr` capture, kept
    /// separate so neither feature's telemetry depends on the other being on.
    #[cfg(feature = "debug-hooks")]
    pub(crate) prov_spr_addr: [u16; 8],

    /// v3.8.2 (S2.1) — the primary OAM address `sprite_eval_read_latch` was read
    /// from (`0..=255`), or [`OWNER_SRC_UNKNOWN`].
    ///
    /// This and the three fields after it are a side band to sprite evaluation:
    /// they follow the bytes the hardware moves and remember where they came
    /// from, which the hardware does not. Nothing in emulation reads them, and
    /// no save-state holds them. They are kept whether or not anything is armed,
    /// at a few byte stores a line, so that arming a capture has the numbers of
    /// sprites evaluated before it.
    #[cfg(feature = "debug-hooks")]
    pub(crate) owner_eval_src: u16,
    /// The primary OAM entry whose bytes each secondary-OAM slot holds, or
    /// [`SPRITE_OWNER_UNKNOWN`](crate::provenance::SPRITE_OWNER_UNKNOWN).
    #[cfg(feature = "debug-hooks")]
    pub(crate) owner_secondary: [u8; 8],
    /// The entry the slot being copied may be ([`Self::note_secondary_copy`]).
    #[cfg(feature = "debug-hooks")]
    pub(crate) owner_copying: u8,
    /// The entry behind each sprite slot's SHIFTERS: `owner_secondary` as of the
    /// slot's pattern fetch.
    #[cfg(feature = "debug-hooks")]
    pub(crate) owner_slot: [u8; 8],
    /// The entry and the pattern row address of each extra sprite
    /// (`spr_extra_*`).
    #[cfg(feature = "debug-hooks")]
    pub(crate) owner_extra: [u8; MAX_EXTRA_SPRITES],
    /// See [`Self::owner_extra`].
    #[cfg(feature = "debug-hooks")]
    pub(crate) prov_extra_addr: [u16; MAX_EXTRA_SPRITES],
    /// The sprite-owner capture, `None` until
    /// [`Self::set_sprite_owner_capture`] arms it.
    #[cfg(feature = "debug-hooks")]
    pub(crate) owner_capture: Option<Box<crate::provenance::SpriteOwnerCapture>>,
    /// Mirrors `owner_capture.is_some()`, for the per-pixel test in
    /// [`Self::emit_pixel`]; see [`Self::prov_armed`] for why it is a `bool`.
    #[cfg(feature = "debug-hooks")]
    pub(crate) owner_armed: bool,
    /// The picture the capture is following was cut off by a [`Self::reset`],
    /// which is a `const fn` and cannot empty a list. [`Self::finish_owner_frame`]
    /// does, and nothing is captured in between: a reset puts the PPU on the last
    /// dot of the pre-render line, where the next dot ends the frame.
    #[cfg(feature = "debug-hooks")]
    pub(crate) owner_cut: bool,
}

/// [`Ppu::owner_eval_src`] when the latch was not read on this timeline. Its low
/// two bits are set and no entry is `>> 2` of it, so it can match nothing.
#[cfg(feature = "debug-hooks")]
const OWNER_SRC_UNKNOWN: u16 = 0xFFFF;

/// The three VRAM addresses that produced one background tile.
///
/// Carried as a unit through the PPU's internal fetch → display cascade
/// (`latch` → `next` → `cur`), so a promotion is one struct copy instead of
/// three separate field moves that could drift out of step with each other.
#[cfg(feature = "debug-hooks")]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ProvBgAddrs {
    /// Nametable address the tile number came from.
    pub nt: u16,
    /// Attribute address the palette group came from. Carried rather than
    /// derived, because an MMC5 vertical split supplies its own attribute
    /// address that the standard `$23C0 | ...` arithmetic cannot produce.
    pub at: u16,
    /// CHR address of the pattern row (the low-plane address; the high plane is
    /// `+8`).
    pub pattern: u16,
}

/// A tile that is not known.
#[cfg(feature = "debug-hooks")]
const NO_BG_ADDRS: ProvBgAddrs = ProvBgAddrs {
    nt: 0,
    at: 0,
    pattern: crate::provenance::PATTERN_ADDR_NONE,
};

/// What the debugger knows of the tiles and sprites that are being drawn, beside the
/// stores of [`Ppu::take_provenance`] (v3.8.3). A restore forgets it, so a transaction that
/// is undone needs it back.
#[cfg(feature = "debug-hooks")]
#[derive(Clone, Debug)]
pub struct DrawingMarks {
    bg: [ProvBgAddrs; 3],
    spr: [u16; 8],
    extra: [u16; MAX_EXTRA_SPRITES],
    eval_src: u16,
    copying: u8,
    secondary: [u8; 8],
    slot: [u8; 8],
    owner_extra: [u8; MAX_EXTRA_SPRITES],
    cut: bool,
}

/// v2.0 Phase 6 (`mc-ppu-subpos`): the analog `$2001` PPUMASK write delay.
///
/// In PPU dots. `TriCNES` applies a `$2001` write 2-3 dots after the CPU write
/// (`PPU_Update2001Delay`, sub-dot alignment dependent); this emulator's reload
/// sits one dot later than that plus the existing 1-dot render gate, so the
/// effective default is 4. Runtime-tunable (an atomic) so the exact phase can be
/// swept against the `BG Serial In` / `Stale BG Shift` keys without rebuilding.
/// The `mc-ppu-subpos` name in the lines above is the v2.0 Phase 6 WORKSTREAM,
/// not a cargo feature: no manifest declares one, and the read at the BG-reload
/// freeze below is unconditional. Kept as the historical label rather than
/// rewritten, but do not go looking for a flag to turn on.
pub static MASK_WRITE_DELAY: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(4);

/// v2.6.18 DERIVATION KNOB: depth, in PPU dots, of the rendering-enable
/// pipeline (`rendering_enabled_delayed`).
///
/// 1 = shipped semantics exactly (a consumer sees the PREVIOUS dot's rendering
/// value). 0 = no delay, consumers see the live mask. 2 = two dots.
///
/// This delay and the write-commit point are ONE quantity split across two
/// places: the observable effect time is the commit offset PLUS this depth.
/// v2.6.17 swept this 1..4 and found 1 optimal -- but only at the SHIPPED commit
/// point. Under phi2 the commit is half a dot later, so the depth reproducing
/// the same effect time is one LESS, exactly as `mask_for_skip_check` needed
/// 2 -> 1. Sweeping at the shipped placement answers a different question.
///
/// Feature-gated; the shipped build has no atomic load on the per-dot path.
#[cfg(feature = "phi2-write-sweep")]
pub static RENDER_GATE_LAG: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(1);

/// Whether the specialized dot paths may be taken this dot.
///
/// Their guards prove a ONE-dot rendering history (`rendering_enabled_delayed`
/// and `prev_rendering_enabled`), which is exactly what depths 0 and 1 read. At
/// depth >= 2 the gate reads [`Ppu::render_gate_prev2`] — rendering from two
/// dots ago — and the guard says nothing about it, so a dot with rendering
/// enabled for the last two dots but disabled before them would run the
/// rendering-enabled fast body while the general path gates it off. Excluding
/// the fast paths at depth >= 2 keeps one code path answering the sweep's
/// question instead of two that disagree.
// Dead under `ppu-state-trace` for the same reason `tick_visible_render_fast`
// is: that feature `cfg`s the fast-path dispatch out entirely, so the guard
// term this function supplies has no caller. Live in every other build --
// the one shape that earns an `allow` rather than a deletion, and scoped to
// that feature so it cannot suppress a real finding elsewhere.
#[cfg(feature = "phi2-write-sweep")]
#[cfg_attr(feature = "ppu-state-trace", allow(dead_code))]
#[inline]
fn fast_dot_paths_valid() -> bool {
    // The OAM2 pipeline is shifted only on the general path, and the fast
    // bodies read the gate, so an armed OAM2 knob must take the general path
    // for the same reason a depth-2 render gate must. Learned the expensive
    // way on #506: a bypassed pipeline does not merely go stale, it makes the
    // swept cell measure something that is not the configuration named.
    // `SCROLL_GATE_LAG` joins them for a THIRD instance of the same trap: the
    // visible fast body performs its own dot-256 `inc_vert_v()`, so an armed
    // scroll knob is bypassed entirely and every swept cell reads identical --
    // which is exactly what the first run of that sweep reported, four depths
    // all at 143/144 with nothing gained and nothing lost.
    RENDER_GATE_LAG.load(core::sync::atomic::Ordering::Relaxed) <= 1
        && OAM2_GATE_LAG.load(core::sync::atomic::Ordering::Relaxed) == 2
        && SCROLL_GATE_LAG.load(core::sync::atomic::Ordering::Relaxed) == u8::MAX
}

/// Default build: the depth is the shipped 1, so the guards are sufficient and
/// this folds away at compile time — the fast paths are reached exactly as
/// before.
#[cfg(not(feature = "phi2-write-sweep"))]
#[inline]
const fn fast_dot_paths_valid() -> bool {
    true
}

/// The default build's guard term must be a compile-time `true`, or adding it
/// would have changed which dots take the specialized paths — and those paths
/// exist to be byte-identical. Asserted at compile time rather than in a test,
/// because "it folds away" is a property of the constant, not of a run.
#[cfg(not(feature = "phi2-write-sweep"))]
const _: () = assert!(fast_dot_paths_valid());
/// v2.6.18 condition-2 DIAGNOSTIC: the dot on scanline 241 that sets the VBL
/// flag. Default 1, which is what nesdev specifies and what ships.
///
/// Exists to separate two explanations for the six NMI entries failing when the
/// CPU access moves to the cycle's last dot: a pure one-dot relative shift
/// between the `$2002` read and VBL-set, versus a defect in the read placement
/// itself. Moving this is NOT a fix and must never be shipped non-default.
#[cfg(feature = "phi2-write-sweep")]
pub static VBL_SET_DOT: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(1);

/// v2.6.18 condition-2 DIAGNOSTIC: the depth of the odd-frame-skip gate's
/// `$2001` pipeline, in stages. Default 2, which is what ships.
///
/// The skip gate is the most explicitly-documented compensation in this PPU --
/// its own comment says lockstep applies the write at the START of a CPU cycle
/// while hardware latches at phi2 -- so its depth is coupled to where the write
/// access lands, and sweeping the two independently answers a different
/// question than sweeping them together.
#[cfg(feature = "phi2-write-sweep")]
pub static SKIP_GATE_LAG: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(2);

/// v2.6.18: the depth of the dot-256 vertical increment's own `$2001` gate.
///
/// `u8::MAX` (the default) means "ride the shared `rendering_gate`", which is
/// what ships. This is the consumer `Frozen OAM2 Increment` turns on: the ROM
/// enables rendering ON dot 256 and states that the vertical scroll is NOT
/// incremented, and our enable lands a dot early.
#[cfg(feature = "phi2-write-sweep")]
pub static SCROLL_GATE_LAG: core::sync::atomic::AtomicU8 =
    core::sync::atomic::AtomicU8::new(u8::MAX);

/// v2.6.18: the depth of the dot-339 sprite-counter re-arm's own `$2001` gate.
///
/// `u8::MAX` (the default) means "ride the shared `rendering_gate`", which is
/// what ships. Any other value gives the re-arm its own depth in the shared
/// history, which is the question `Stale Sprite Shift Regs` and
/// `Frozen OAM2 Increment` forced: at the shipped placement the frozen-flag
/// machinery closes only at `RENDER_GATE_LAG = 2`, and that same depth is what
/// breaks the re-arm, which wants 1. Two consumers, one gate, opposite
/// requirements -- the shape v2.6.5 resolved by separating the background
/// shifters' reload from their shift clock.
#[cfg(feature = "phi2-write-sweep")]
pub static SPRITE_REARM_LAG: core::sync::atomic::AtomicU8 =
    core::sync::atomic::AtomicU8::new(u8::MAX);

/// v2.6.18: the depth of the OAM2 counter's `$2001` gate, in dots. Default 0 =
/// the live mask, which is what ships.
///
/// Every other rendering consumer here is delayed and this one is not, so the
/// two OAM2 catalog entries -- which share it -- can only be satisfied at
/// different CPU access placements. Sweeping the depth asks whether that is the
/// reason, which no placement sweep can. Depth 3 is what closes
/// `Frozen OAM2 Increment`; the borrowed two-stage pipeline it first used could
/// not reach that, which is why the field below is dedicated.
#[cfg(feature = "phi2-write-sweep")]
pub static OAM2_GATE_LAG: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(2);

impl Ppu {
    /// New PPU in power-on state.
    #[must_use]
    // The power-on field initialization is naturally long (the PPU has many
    // state fields); the feature-gated `hd-pack` initializers nudge it over the
    // 100-line lint. Splitting the struct literal would hurt readability.
    #[allow(clippy::too_many_lines)]
    pub fn new(region: PpuRegion) -> Self {
        let mut p = Self {
            region,
            ctrl: PpuCtrl::empty(),
            mask: PpuMask::empty(),
            cached_emph_offset: 0,
            mask_for_skip_check: PpuMask::empty(),
            dot0_replaced: false,
            mask_skip_pipe1: PpuMask::empty(),
            status: PpuStatus::empty(),
            oam_addr: 0,
            data_buffer: 0,
            render_data_bus: 0,
            ppudata_sm_countdown: 0,
            ppudata_v_inc_pending: false,
            spr_fetch_lo_raw: [0; 8],
            spr_fetch_hi_raw: [0; 8],
            ppudata_spr0_nt_addr: 0x2000,
            octal_latch: 0,
            address_bus: 0,
            ale_armed: false,
            pattern_latch_stale: false,
            copy_v_delay: 0,
            v: 0,
            t: 0,
            x: 0,
            w: false,
            ciram: vec![0u8; 0x0800].into_boxed_slice(),
            oam: vec![0u8; 0x0100].into_boxed_slice(),
            secondary_oam: [0xFF; 32],
            oam_bus_copybuffer: 0xFF,
            oam_bus_secondary: [0xFF; 32],
            oam_bus_addr_h: 0,
            oam_bus_addr_l: 0,
            oam_bus_secondary_addr: 0,
            oam_bus_copy_done: false,
            oam_bus_sprite_in_range: false,
            oam_bus_overflow_counter: 0,
            palette_ram: [0u8; 32],
            // v2.1.4 F2.3 — OAM decay is off by default; the timestamps start at 0
            // (row "last touched at cycle 0"). While disabled they are never read,
            // and `set_oam_decay(true)` re-bases them to the current cycle so
            // enabling mid-run does not instantly decay every row.
            oam_decay_cycles: [0; 32],
            // v3.7.0: no restore has happened yet, so the decay clock is
            // `dot_counter / 3` exactly.
            oam_decay_phase_shift: 0,
            oam_decay_enabled: false,
            open_bus: 0,
            open_bus_decay: [0; 3],
            open_bus_decay_setting: OPEN_BUS_DECAY_DEFAULT_NTSC_CYCLES,
            open_bus_decay_reload: open_bus_decay_reload_for(
                region,
                OPEN_BUS_DECAY_DEFAULT_NTSC_CYCLES,
            ),
            nmi_line: false,
            suppress_vbl_this_frame: false,
            last_a12_level: false,
            // Power-up position matches Mesen2's NesPpu::Reset(false) endpoint
            // (_scanline=-1, _cycle=340). After the first PPU tick, wraps to
            // (scanline=0, dot=0, frame+=1), putting the post-power-on PPU
            // position within ~2 dots of Mesen2's. Combined with the 8-cycle
            // CPU reset (see Cpu::reset), this closes the +344-dot PPU offset
            // identified empirically in Session-13 (docs/audit/
            // session-13-cpu-boot-fix-2026-05-21.md).
            //
            // SESSION-29 CRITICAL FINDING: Option (a) "PPU re-baseline"
            // empirically attempted and DOES NOT CLOSE THE C1 AXIS.
            // Shifting PPU init by +2 dots to (scanline=0, dot=1):
            //   - Generates 24 snapshot regressions (audio_db, visual,
            //     m22, Cascade A) — all are "expected" cosmetic shifts.
            //   - BUT the cpu_interrupts_v2/{2,3,5}_strict probes STILL
            //     FAIL — confirmed via `cargo test ... --include-ignored`.
            //
            // The +2 dot shift moves everything uniformly: VBL set position
            // AND BIT $2002 read position both shift by +2 dots, preserving
            // the relative race-window relationship.  The BIT $2002 polling
            // loop inside blargg `sync_vbl` still hits the pre-VBL-set side
            // of the race window.
            //
            // CONCLUSION: closing C1 requires changing the PHASE
            // RELATIONSHIP between CPU and PPU (Option b — master-clock-
            // precise scheduling refactor), NOT a global PPU init shift.
            // The 4 C1 IRQ-timing residuals are deferred to v2.0 with the
            // master-clock refactor; v1.0.0 ships at 90.65% AccuracyCoin
            // with the 4 residuals documented as v2.0-deferred.  See
            // `docs/audit/session-29-c1-axis-final-conclusion-2026-05-23.md`
            // + `docs/audit/session-29-option-a-empirical-falsification.md`.
            dot: 340,
            scanline: region.prerender_line(),
            frame: 0,
            // The PPU starts on the last dot of a pre-render line. That line
            // belongs to the frame before the first whole one, which is even.
            odd_frame: true,
            frame_complete: false,
            post_reset_mask_remaining: region.post_reset_mask_cycles(),
            nt_latch: 0,
            at_latch: 0,
            bg_lo_latch: 0,
            bg_hi_latch: 0,
            bg_shift_lo: 0,
            bg_shift_hi: 0,
            at_shift_lo: 0,
            at_shift_hi: 0,
            ex_attr_latch: None,
            bg_split_latch: None,
            spr_shift_lo: [0; 8],
            spr_shift_hi: [0; 8],
            spr_attr: [0; 8],
            spr_x: [0; 8],
            spr_halted: [true; 8],
            spr_count: 0,
            spr_zero_in_line: false,
            spr_handover_due: false,
            sprite_eval_read_latch: 0xFF,
            sprite_eval_n: 0,
            sprite_eval_m: 0,
            sprite_eval_found: 0,
            sprite_eval_sec_idx: 0,
            sprite_eval_copying: false,
            sprite_eval_done: false,
            sprite_eval_overflow_search: false,
            sprite_eval_zero_found: false,
            sprite_eval_first_iter: false,
            oam_corruption_pending: false,
            oam_corruption_index: 0,
            oam_corruption_disabled: false,
            oam_corruption_disabled_instant: false,
            oam2_addr: 0,
            oam2_fetch_addr: 0,
            oam2_overflowed: false,
            oam2_fetch_frozen: false,
            prev_rendering_enabled: false,
            rendering_enabled_delayed: false,
            #[cfg(feature = "phi2-write-sweep")]
            render_gate_prev2: false,
            rendering_enabled_delayed2: false,
            spr_rearm_deferred: false,
            #[cfg(feature = "phi2-write-sweep")]
            sweep_mask_history: [PpuMask::empty(); 4],
            bg_reload_render: false,
            mask_write_delay: 0,
            cached_visible: false,
            cached_pre_render: false,
            cached_render_line: false,
            cached_pal_oam_refresh: false,
            #[cfg(feature = "ppu-idle-line-fast")]
            cached_idle_line: false,
            flags_cached_scanline: i16::MIN,
            active_palette: crate::palette::PpuPalette::Composite2C02,
            rgba_lut: build_rgba_lut(crate::palette::PpuPalette::Composite2C02),
            custom_palette: None,
            is_2c05: false,
            id_2c05: 0,
            // v2.1.7 P5 — default revision models no extra corruption; default
            // power-up palette is all-zero. Both keep the default build
            // byte-identical (the `palette_ram: [0u8; 32]` above already reflects
            // the `PaletteInit::Zeroed` default).
            die_revision: PpuRevision::Rp2c02H,
            power_up_palette: PaletteInit::Zeroed,
            framebuffer: vec![0u8; FRAMEBUFFER_LEN].into_boxed_slice(),
            index_framebuffer: vec![0u16; FRAMEBUFFER_PIXELS].into_boxed_slice(),
            #[cfg(feature = "ppu-fetch-trace")]
            fast_path_hits: 0,
            dot_counter: 0,
            frame_ntsc_phase: 0,
            extra_scanlines: 0,
            sprite_limit_disabled: false,
            coherent_midline_copy: false,
            spr_extra_count: 0,
            spr_extra_lo: [0; MAX_EXTRA_SPRITES],
            spr_extra_hi: [0; MAX_EXTRA_SPRITES],
            spr_extra_attr: [0; MAX_EXTRA_SPRITES],
            spr_extra_x: [0; MAX_EXTRA_SPRITES],
            extra_lines_remaining: 0,
            // v2.2.3 performance pass: promoted to the default (was `false`
            // through v2.2.2). Byte-identical to the exact path by
            // construction and by `fast_dotloop_diff.rs`; -11.3% on the
            // rendering-heavy `full_frame` bench. See the field's rustdoc.
            fast_dotloop: true,
            #[cfg(feature = "ppu-state-trace")]
            state_trace: None,
            #[cfg(feature = "ppu-state-trace")]
            trace_cpu_cycle: 0,
            #[cfg(feature = "ppu-fetch-trace")]
            fetch_trace: None,
            #[cfg(feature = "hd-pack")]
            hd_tile_source: Self::blank_hd_frame(),
            #[cfg(feature = "hd-pack")]
            hd_tile_content: vec![crate::hd_contents::NONE; FRAMEBUFFER_PIXELS].into_boxed_slice(),
            #[cfg(feature = "hd-pack")]
            hd_armed: true,
            #[cfg(feature = "hd-pack")]
            hd_bg_addr_latch: HD_TILE_NONE,
            #[cfg(feature = "hd-pack")]
            hd_bg_addr_cur: HD_TILE_NONE,
            #[cfg(feature = "hd-pack")]
            hd_bg_addr_next: HD_TILE_NONE,
            #[cfg(feature = "hd-pack")]
            hd_spr_addr: [HD_TILE_NONE; 8],
            #[cfg(feature = "hd-pack")]
            hd_spr_x: [0; 8],
            #[cfg(feature = "hd-pack")]
            hd_spr_off_y: [0; 8],
            #[cfg(feature = "hd-pack")]
            hd_bg_idx_latch: HD_CHR_RAM,
            #[cfg(feature = "hd-pack")]
            hd_bg_idx_cur: HD_CHR_RAM,
            #[cfg(feature = "hd-pack")]
            hd_bg_idx_next: HD_CHR_RAM,
            #[cfg(feature = "hd-pack")]
            hd_bg_con_latch: crate::hd_contents::NONE,
            #[cfg(feature = "hd-pack")]
            hd_bg_con_cur: crate::hd_contents::NONE,
            #[cfg(feature = "hd-pack")]
            hd_bg_con_next: crate::hd_contents::NONE,
            #[cfg(feature = "hd-pack")]
            hd_spr_con: [crate::hd_contents::NONE; 8],
            #[cfg(feature = "hd-pack")]
            hd_contents: Box::new(crate::hd_contents::HdContents::ready()),
            #[cfg(feature = "hd-pack")]
            hd_spr_idx: [HD_CHR_RAM; 8],
            #[cfg(feature = "hd-pack")]
            hd_extra: alloc::vec::Vec::with_capacity(MAX_EXTRA_SPRITES),
            #[cfg(feature = "debug-hooks")]
            write_attrib: None,
            #[cfg(feature = "debug-hooks")]
            attrib_pc: 0,
            #[cfg(feature = "debug-hooks")]
            attrib_cycle: 0,
            #[cfg(feature = "debug-hooks")]
            dma_attrib_pc: 0,
            #[cfg(feature = "debug-hooks")]
            dma_attrib_cycle: 0,
            #[cfg(feature = "debug-hooks")]
            prov_frame: None,
            #[cfg(feature = "debug-hooks")]
            prov_armed: false,
            #[cfg(feature = "debug-hooks")]
            prov_nt_pending: 0,
            #[cfg(feature = "debug-hooks")]
            prov_at_pending: 0,
            #[cfg(feature = "debug-hooks")]
            prov_bg_latch: ProvBgAddrs::default(),
            #[cfg(feature = "debug-hooks")]
            prov_bg_cur: ProvBgAddrs::default(),
            #[cfg(feature = "debug-hooks")]
            prov_bg_next: ProvBgAddrs::default(),
            // The "no pattern" sentinel, not 0 — 0 is a legitimate CHR address.
            // Unreachable at emit time today (a sprite is only selected when
            // `spr_idx != 0`, which implies a real fetch), but the adjacent
            // `hd_spr_addr` uses its own sentinel for exactly this reason and a
            // future reader should not have to re-derive why 0 was safe.
            #[cfg(feature = "debug-hooks")]
            prov_spr_addr: [crate::provenance::PATTERN_ADDR_NONE; 8],
            #[cfg(feature = "debug-hooks")]
            owner_eval_src: OWNER_SRC_UNKNOWN,
            #[cfg(feature = "debug-hooks")]
            owner_secondary: [crate::provenance::SPRITE_OWNER_UNKNOWN; 8],
            #[cfg(feature = "debug-hooks")]
            owner_copying: crate::provenance::SPRITE_OWNER_UNKNOWN,
            #[cfg(feature = "debug-hooks")]
            owner_slot: [crate::provenance::SPRITE_OWNER_UNKNOWN; 8],
            #[cfg(feature = "debug-hooks")]
            owner_extra: [crate::provenance::SPRITE_OWNER_UNKNOWN; MAX_EXTRA_SPRITES],
            #[cfg(feature = "debug-hooks")]
            prov_extra_addr: [crate::provenance::PATTERN_ADDR_NONE; MAX_EXTRA_SPRITES],
            #[cfg(feature = "debug-hooks")]
            owner_capture: None,
            #[cfg(feature = "debug-hooks")]
            owner_armed: false,
            #[cfg(feature = "debug-hooks")]
            owner_cut: false,
        };
        // Clear status flags that match power-on per nesdev wiki: VBL is
        // unspecified on power-on. We start clear.
        p.status = PpuStatus::empty();
        p
    }

    /// Configure the PPU's hardware variant for Vs. System / PlayChoice-10
    /// arcade carts.
    ///
    /// `palette` selects the output palette (the RGB PPUs replace the 2C02
    /// composite palette with a fixed hardware RGB lookup). `is_2c05` enables
    /// the 2C05's register quirks: a write to `$2000` sets MASK and a write to
    /// `$2001` sets CTRL (swapped), and a `$2002` read ORs `id` into its low
    /// bits. For a 2C02 (the default NES/Famicom path) this is never called, so
    /// `active_palette` stays [`crate::palette::PpuPalette::Composite2C02`],
    /// `is_2c05` stays `false`, and behaviour is byte-for-byte unchanged.
    pub const fn set_palette(
        &mut self,
        palette: crate::palette::PpuPalette,
        is_2c05: bool,
        id: u8,
    ) {
        self.active_palette = palette;
        // v2.8.0 Phase 4 — keep the per-pixel RGBA lookup in sync with the active
        // palette (byte-identical by construction; see `rgba_lut`). A loaded `.pal`
        // (`custom_palette`) overrides the built-in table; `rebuild_rgba_lut`
        // honours it.
        self.rebuild_rgba_lut();
        self.is_2c05 = is_2c05;
        self.id_2c05 = id;
    }

    /// v1.1.0 beta.1 (T-110-A3) — install (or clear with `None`) a custom 64-entry
    /// base palette from a loaded `.pal` file and rebuild the RGBA lookup. `None`
    /// restores the built-in palette for the active [`crate::palette::PpuPalette`]
    /// (byte-identical to default). A frontend presentation override.
    pub const fn set_custom_palette(&mut self, base: Option<[[u8; 3]; 64]>) {
        self.custom_palette = base;
        self.rebuild_rgba_lut();
    }

    /// v3.1.0 (`T-SPRITE-LIMIT`) — draw the sprites beyond the eighth on a
    /// scanline (`true`), or not (`false`, the default and the hardware). See
    /// the field for what stays exact. Turning it off drops any extras already
    /// fetched, so the next scanline draws exactly eight.
    pub const fn set_sprite_limit_disabled(&mut self, disabled: bool) {
        self.sprite_limit_disabled = disabled;
        if !disabled {
            self.spr_extra_count = 0;
        }
    }

    /// v3.1.0 — whether the sprites beyond the eighth are drawn.
    #[must_use]
    pub const fn sprite_limit_disabled(&self) -> bool {
        self.sprite_limit_disabled
    }

    /// v3.6.2 — turn the per-game coherent mid-line copy correction on or
    /// off (see the field; off is the hardware). Turning it off while a copy
    /// is held lands that copy on the next dot, as an unheld copy would have
    /// a few dots earlier.
    pub const fn set_coherent_midline_copy(&mut self, on: bool) {
        self.coherent_midline_copy = on;
        if !on && self.copy_v_delay == COPY_V_HELD {
            self.copy_v_delay = 1;
        }
    }

    /// v3.6.2 — whether the coherent mid-line copy correction is on.
    #[must_use]
    pub const fn coherent_midline_copy(&self) -> bool {
        self.coherent_midline_copy
    }

    /// Whether a background fetch group is in progress on this dot: a
    /// rendered line, rendering on, and a dot inside a group of dots 1-248
    /// other than its first (phase 0). The coherent copy correction holds a
    /// copy only here, so the increment it waits for (dots 8-248) is always
    /// in the same fetch run and is a coarse-X one, never the dot-256
    /// vertical increment or the dot-257 copy.
    ///
    /// "Rendering on" is the rendering bit as the fetch pipeline sees it,
    /// one dot late (`rendering_enabled_delayed`, which becomes this dot's
    /// `rendering_gate`), not the live `$2001` bit: the held copy lands in
    /// that pipeline's phase-7 step, so holding under the live bit could
    /// hold a copy on a dot whose phase-7 step does not run. Review round 7
    /// on #640 (Antigravity): with rendering switched back on the dot a
    /// copy fell due at phase 7, the copy was held and reached `v` a dot
    /// after the hardware's. Read at the top of the dot, before the
    /// `phi2-write-sweep` analysis feature can re-point the gate's depth, so
    /// under that feature at a depth other than one the two can still part;
    /// the shipped build has no re-point.
    fn inside_fetch_group(&self) -> bool {
        let render_line = (self.scanline >= 0 && self.scanline <= self.region.last_visible_line())
            || self.scanline == self.region.prerender_line();
        render_line
            && self.rendering_enabled_delayed
            && (2..=248).contains(&self.dot)
            && (self.dot.wrapping_sub(1) & 7) != 0
    }

    /// v3.6.2 — land a copy the coherent mid-line copy correction held
    /// (`copy_v_delay == COPY_V_HELD`), at the fetch group's phase-7 step,
    /// just before its coarse-X increment: `v = t`, and the increment that
    /// follows applies to it, exactly as it applies to a copy that landed
    /// unheld earlier in the group. Called from the background fetch
    /// pipeline only, so it runs under the same gate as the increment (the
    /// rendering bit as the fetch sees it, one dot late) and never on a dot
    /// that fetches nothing. The fast render path needs no call: its guard
    /// requires `copy_v_delay == 0`.
    ///
    /// Unlike the copy landing at the top of a dot, it does not put the new
    /// `v` on the address bus or report an A12 level to the mapper (review
    /// round 9 on #640). A held copy is the correction's own departure from
    /// the hardware, and its landing is not a bus cycle: on the hardware the
    /// copy reaches the bus mid-group, and holding it is exactly the choice
    /// not to draw what that bus traffic draws. Driving `v` here, after the
    /// group's pattern fetch, would invent an address the hardware never
    /// drives at that dot, and the next dot's nametable fetch drives the bus
    /// anyway. The correction is on only for *Rad Racer*'s dumps (MMC1,
    /// whose registers ignore A12), so no listed game sees the difference; a
    /// host that turns it on for an A12-counting board (MMC3) gets that
    /// board's IRQ timing from the fetches alone.
    const fn land_held_copy(&mut self) {
        if self.copy_v_delay == COPY_V_HELD {
            self.copy_v_delay = 0;
            self.v = self.t;
        }
    }

    /// v3.1.0 — how many sprites beyond the eighth are fetched for the next
    /// scanline (`0` unless [`Self::sprite_limit_disabled`]).
    #[must_use]
    pub const fn extra_sprite_count(&self) -> u8 {
        self.spr_extra_count
    }

    /// v1.7.0 "Forge" Workstream F3 — set the number of EXTRA blank vblank
    /// scanlines to insert per frame (the PPU extra-scanlines overclock).
    ///
    /// `0` (the default) is stock NES timing and is **byte-identical** to a PPU
    /// that never calls this. A non-zero value lengthens vblank by that many
    /// idle scanlines each frame (more CPU run-time, no visible change), at the
    /// existing dot resolution. Off by default; a frontend config knob, not part
    /// of the save-state. Distinct from the CPU-multiplier overclock (v3.1.0).
    ///
    /// Changing the count cancels any in-flight insertion for the current
    /// frame: the per-frame countdown (`extra_lines_remaining`) is
    /// reset to `0` so it cannot remain stale or out-of-bounds relative to
    /// the new `lines` (e.g. shrinking 8 → 2, or disabling N → 0). The next
    /// frame reloads the countdown from the new value at the insertion point.
    pub const fn set_extra_scanlines(&mut self, lines: u16) {
        self.extra_scanlines = lines;
        self.extra_lines_remaining = 0;
    }

    /// v1.7.0 F3 — the currently-configured extra-scanline count (`0` = stock).
    #[must_use]
    pub const fn extra_scanlines(&self) -> u16 {
        self.extra_scanlines
    }

    /// v2.1.8 A1 — enable/disable the specialized visible-scanline fast dot
    /// path. **Default ON since the v2.2.3 performance pass** (was OFF through
    /// v2.2.2); either setting produces the identical frame, so this selects a
    /// code path, not a behaviour. See [`Self::fast_dotloop`] and
    /// `docs/performance.md`.
    pub const fn set_fast_dotloop(&mut self, enabled: bool) {
        self.fast_dotloop = enabled;
    }

    /// v2.1.8 A1 — whether the visible-scanline fast dot path is enabled.
    #[must_use]
    pub const fn fast_dotloop(&self) -> bool {
        self.fast_dotloop
    }

    /// v1.1.0 beta.1 — the custom 64-entry base palette installed by
    /// [`Self::set_custom_palette`], or `None` for the built-in one.
    #[must_use]
    pub const fn custom_palette(&self) -> Option<[[u8; 3]; 64]> {
        self.custom_palette
    }

    /// v2.9.8 — carry the host's settings from `prev` onto this freshly built
    /// PPU, so a power cycle (which rebuilds the PPU from [`Self::new`]) keeps
    /// them.
    ///
    /// # Why this lives on the PPU
    ///
    /// A power cycle is a cold boot of the console, not of the user's
    /// configuration. Until v2.9.8 the bus rebuilt the PPU and re-applied only
    /// the settings it also stored itself (the die revision, the power-up
    /// palette, the Vs. RGB palette), so every setting held ONLY here --
    /// the custom / generated palette, the extra-scanlines overclock, the fast
    /// dot path selector and the OAM-decay model -- silently reverted to its
    /// default, and each host had to remember to push it again. The list of
    /// what a setting is belongs next to the fields, so a new one is carried
    /// where it is declared; `snapshot_schema_audit.rs` cross-checks it against
    /// the fields that audit classifies as configuration.
    ///
    /// # What is carried, and what is not
    ///
    /// Carried: [`Self::custom_palette`] (the lookup table is rebuilt to
    /// honour it), [`Self::extra_scanlines`], [`Self::sprite_limit_disabled`],
    /// [`Self::coherent_midline_copy`], [`Self::fast_dotloop`] and
    /// [`Self::oam_decay_enabled`]. The decay switch goes through
    /// [`Self::set_oam_decay`], exactly as a host enabling it on a fresh
    /// console would, so the result is what a fresh boot with the setting
    /// applied produces.
    ///
    /// Not carried here: whether the HD-pack telemetry runs (`hd-pack` feature),
    /// because this is a `const fn` and cannot make or free its frame of
    /// records: the bus calls `set_hd_tile_telemetry` after it. The die revision and the power-up palette are stored
    /// on the bus, which re-applies them (the power-up palette is a power-on
    /// FILL and must be rewritten, not copied); the active palette and the
    /// 2C05 identity are board identity, re-derived from the cartridge by the
    /// bus. The state and fetch traces are capture buffers, not settings: a
    /// cold boot ends the history they describe, as it does for the
    /// provenance stores, which the core moves across separately (armed, then
    /// emptied).
    ///
    /// Every carried value is a selector or an output override, so with
    /// every setting at its default this leaves the PPU byte-identical to
    /// [`Self::new`].
    pub const fn adopt_settings_from(&mut self, prev: &Self) {
        self.custom_palette = prev.custom_palette;
        self.rebuild_rgba_lut();
        self.set_extra_scanlines(prev.extra_scanlines);
        self.sprite_limit_disabled = prev.sprite_limit_disabled;
        self.coherent_midline_copy = prev.coherent_midline_copy;
        self.fast_dotloop = prev.fast_dotloop;
        self.set_oam_decay(prev.oam_decay_enabled);
        self.set_open_bus_decay_cycles(prev.open_bus_decay_setting);
    }

    /// v3.7.4 wave 3D (synthesis AO-4, maintainer decision MD-3) — set how
    /// long the PPU's open-bus latch holds a value before each bit group
    /// decays to 0, in **NTSC CPU cycles** (1,789,773 Hz); clamped to
    /// [`OPEN_BUS_DECAY_MIN_NTSC_CYCLES`] to [`OPEN_BUS_DECAY_MAX_NTSC_CYCLES`].
    ///
    /// The value is a time expressed in NTSC cycles, not a cycle count: on
    /// PAL and Dendy it is rescaled to the same duration on that console's
    /// CPU clock (38,400 becomes 35,672 and 38,050), because the decay is an
    /// analog discharge, not a counter.
    ///
    /// Default [`OPEN_BUS_DECAY_DEFAULT_NTSC_CYCLES`] (38,400, 21.46 ms): the
    /// cold 2C02G `ppudecay` reading, `0xA00` x 15 CPU cycles (forum t=24639).
    /// The wiki gives "3ms to 30ms, faster when warm"; a warm console reads
    /// about 4-12 ms (7,159-21,477). [`OPEN_BUS_DECAY_LEGACY_NTSC_CYCLES`]
    /// reproduces v3.7.3 and earlier (558.7 ms).
    ///
    /// A hardware option (`HardwareOptions::open_bus_decay_cycles`, in movies
    /// and the netplay digest): config, not save-state. A group already
    /// counting keeps its count; the new reload applies from its next refresh.
    pub const fn set_open_bus_decay_cycles(&mut self, ntsc_cycles: u32) {
        let c = clamp_open_bus_decay_cycles(ntsc_cycles);
        self.open_bus_decay_setting = c;
        self.open_bus_decay_reload = open_bus_decay_reload_for(self.region, c);
    }

    /// The open-bus decay setting in NTSC CPU cycles
    /// ([`Self::set_open_bus_decay_cycles`]).
    #[must_use]
    pub const fn open_bus_decay_cycles(&self) -> u32 {
        self.open_bus_decay_setting
    }

    /// v2.1.4 F2.3 — enable or disable the optional OAM-decay accuracy model.
    ///
    /// **Off by default.** When off (the default) OAM reads/writes never consult
    /// the decay state and the deterministic output is **byte-identical** to a
    /// build without the feature — `AccuracyCoin`, the commercial oracle, and the
    /// visual/`external_real_games` regression suites are unaffected. When on, the
    /// PPU refreshes each 8-byte OAM row on every read (sprite evaluation + `$2004`)
    /// and write; a row that goes un-refreshed for more than `OAM_DECAY_CPU_CYCLES`
    /// (3000) CPU cycles decays to Mesen2's canonical garbage pattern on the next
    /// read (`oam_decay_on_read`). The model is NTSC/Dendy-only (PAL's refresh
    /// cadence masks decay) — the region gate lives in the hooks, so it is safe to
    /// enable on any region.
    ///
    /// A frontend/config knob (re-applied on load like `region` / `active_palette`),
    /// **not** part of the save-state. Turning the model ON re-bases every row's
    /// timestamp to the current CPU cycle so a freshly-enabled model does not report
    /// every row as instantly decayed; turning it OFF leaves the timestamps as-is
    /// (they are simply no longer consulted).
    pub const fn set_oam_decay(&mut self, enabled: bool) {
        if enabled && !self.oam_decay_enabled {
            // Freshly enabling: treat every row as just-refreshed so the first
            // post-enable reads don't spuriously report a multi-second-old row as
            // decayed. Idempotent re-enables (already on) skip this so a long
            // rendering-disabled span already in progress keeps decaying.
            let now = self.oam_decay_now();
            let mut i = 0;
            while i < self.oam_decay_cycles.len() {
                self.oam_decay_cycles[i] = now;
                i += 1;
            }
        }
        self.oam_decay_enabled = enabled;
    }

    /// v2.1.4 F2.3 — whether the optional OAM-decay model is currently enabled.
    #[must_use]
    pub const fn oam_decay_enabled(&self) -> bool {
        self.oam_decay_enabled
    }

    /// v2.1.7 P5 — select the emulated 2C02 die revision (see [`PpuRevision`]).
    ///
    /// The [`PpuRevision::default`] ([`PpuRevision::Rp2c02H`]) models no extra
    /// quirks, so at the default this is behaviorally inert and the PPU is
    /// byte-identical to a build without the field. Selecting
    /// [`PpuRevision::Rp2c02G`] additionally arms the OAMADDR (`$2003`)
    /// write-during-rendering OAM corruption glitch. A construction/config knob,
    /// re-applied on load like the region / active palette — not part of the
    /// save-state.
    pub const fn set_revision(&mut self, revision: PpuRevision) {
        self.die_revision = revision;
    }

    /// v2.1.7 P5 — the currently-selected 2C02 die revision.
    #[must_use]
    pub const fn revision(&self) -> PpuRevision {
        self.die_revision
    }

    /// v2.9.8 — CPU cycles left in the post-reset warm-up window, during which
    /// writes to `$2000`/`$2001`/`$2005`/`$2006` are ignored (`0` once the
    /// window has passed). Read-only; see [`PpuRegion::post_reset_mask_cycles`]
    /// and `docs/ppu-2c02.md` (§Power-up and reset).
    #[must_use]
    pub const fn warmup_cycles_remaining(&self) -> u32 {
        self.post_reset_mask_remaining
    }

    /// v2.9.8 — end the post-reset warm-up window now, so `$2000`/`$2001`/
    /// `$2005`/`$2006` writes take effect from the next CPU cycle.
    ///
    /// This is how the opt-in Famicom console model is expressed at the PPU:
    /// the `NESdev` wiki's "PPU power up state" (§Famicom) documents that the
    /// Famicom ties the PPU's `/RESET` to 5 V while the CPU's `/RESET` rides a
    /// 0.47 µF
    /// capacitor, so at power-on the PPU begins initialising roughly one frame
    /// (about 29,781 CPU cycles) before the CPU leaves reset. The warm-up window
    /// is 29,658 cycles on NTSC, shorter than that frame, so by the time the
    /// CPU executes its first instruction the window has already closed. The
    /// PPU itself is unchanged; the console decides when its reset is released,
    /// which is why the caller (the console model in `rustynes-core`) owns the
    /// decision and this is only the mechanism.
    ///
    /// Only the window is touched. Every register and the frame position stay
    /// as they are, and the field it clears is already part of the save-state,
    /// so no snapshot change follows from calling it.
    pub const fn end_warmup(&mut self) {
        self.post_reset_mask_remaining = 0;
    }

    /// v2.1.7 P5 — apply a power-up palette-RAM pattern (see [`PaletteInit`]).
    ///
    /// Writes all 32 palette-RAM bytes to the selected pattern and records the
    /// selection so a subsequent power-cycle can re-apply it. The
    /// [`PaletteInit::default`] ([`PaletteInit::Zeroed`]) writes all-zero — the
    /// established power-up state — so at the default this leaves the PPU
    /// byte-identical. Intended to be called at construction / power-on (palette
    /// RAM is not cleared on a warm reset, matching real hardware). It writes
    /// [`Self::palette_ram`] directly, which the snapshot already serializes, so
    /// no snapshot-format change is required.
    pub const fn apply_power_up_palette(&mut self, init: PaletteInit) {
        self.power_up_palette = init;
        match init {
            PaletteInit::Zeroed => {
                let mut i = 0;
                while i < self.palette_ram.len() {
                    self.palette_ram[i] = 0;
                    i += 1;
                }
            }
            PaletteInit::Blargg => {
                let mut i = 0;
                while i < self.palette_ram.len() {
                    // Palette-RAM cells are 6-bit; mask to match a `$2007` write.
                    self.palette_ram[i] = BLARGG_POWER_UP_PALETTE[i] & 0x3F;
                    i += 1;
                }
            }
        }
    }

    /// v2.1.7 P5 — the currently-selected power-up palette pattern.
    #[must_use]
    pub const fn power_up_palette(&self) -> PaletteInit {
        self.power_up_palette
    }

    /// v2.1.4 F2.3 — `true` when the OAM-decay model should act this access:
    /// enabled AND the region is NTSC/Dendy (PAL's frequent refresh masks decay,
    /// so Mesen2 never decays there). This is the single gate every decay hook
    /// funnels through; at the default (disabled) it is a single bool test and the
    /// hooks are behaviour-neutral.
    #[inline]
    const fn oam_decay_active(&self) -> bool {
        self.oam_decay_enabled && !matches!(self.region, PpuRegion::Pal)
    }

    /// v2.1.4 F2.3 — OAM-read decay hook. Call **immediately before** reading
    /// `oam[addr]` at every primary-OAM read site (the `$2004` read and both
    /// sprite-evaluation read paths). Implements the `NESdev`-documented OAM DRAM
    /// decay-on-read behavior (`NESdev` wiki "PPU OAM" — sprite RAM is dynamic and
    /// its cells decay; a read recharges the touched row):
    ///
    /// - If the model is inactive (disabled or PAL), this is a no-op — `oam` and
    ///   the timestamps are left untouched, so the read is byte-identical to stock.
    /// - Else, for the 8-byte row containing `addr`: if the last touch was within
    ///   [`OAM_DECAY_CPU_CYCLES`] CPU cycles, refresh the row's timestamp (the DRAM
    ///   cell was recharged by this access). Otherwise the row has decayed — rewrite
    ///   all 8 of its bytes to the canonical pattern `((sprAddr & 3) == 2) ?
    ///   (sprAddr & 0xE3) : sprAddr` (the attribute byte keeps only its implemented
    ///   bits; the others read back their own low address) and leave the stale
    ///   timestamp (so the row keeps reading decayed until a write refreshes it,
    ///   matching the documented decay behavior).
    ///
    /// The subsequent `oam[addr]` read then returns the (possibly decayed) byte.
    #[inline]
    fn oam_decay_on_read(&mut self, addr: u8) {
        if !self.oam_decay_active() {
            return;
        }
        let row = (addr >> 3) as usize;
        let now = self.oam_decay_now();
        // Saturating (wrapping) subtraction: `now` is monotone ≥ the stored
        // timestamp in practice, but `wrapping_sub` keeps this total even across a
        // (astronomically unlikely) u64 counter wrap.
        let elapsed = now.wrapping_sub(self.oam_decay_cycles[row]);
        if elapsed <= OAM_DECAY_CPU_CYCLES {
            self.oam_decay_cycles[row] = now;
        } else {
            let base = addr & 0xF8;
            for i in 0..8u8 {
                let spr_addr = base | i;
                self.oam[spr_addr as usize] = if spr_addr & 0x03 == 0x02 {
                    spr_addr & 0xE3
                } else {
                    spr_addr
                };
            }
        }
    }

    /// v2.1.4 F2.3 — OAM-write decay hook. Call **after** writing `oam[addr]` at
    /// every primary-OAM write site (`$2004` / OAM DMA). Implements the documented
    /// OAM DRAM decay-on-write refresh (`NESdev` wiki "PPU OAM"): a write recharges
    /// the row's DRAM cells, so refresh the
    /// row's last-touch timestamp. Inactive (disabled or PAL) ⇒ no-op, so the write
    /// path is byte-identical to stock at the default.
    #[inline]
    const fn oam_decay_on_write(&mut self, addr: u8) {
        if !self.oam_decay_active() {
            return;
        }
        self.oam_decay_cycles[(addr >> 3) as usize] = self.oam_decay_now();
    }

    /// The OAM-decay clock in CPU cycles: `(dot_counter - shift) / 3`, where
    /// the shift (`0..=2`, see [`Self::oam_decay_phase_shift`]) is 0 until a
    /// restore aligns the clock's phase with the saved one. Every decay
    /// timestamp is written and read against this, never against
    /// `dot_counter / 3` directly, or a restore would not round-trip.
    #[inline]
    pub(crate) const fn oam_decay_now(&self) -> u64 {
        self.dot_counter
            .wrapping_sub(self.oam_decay_phase_shift as u64)
            / 3
    }

    /// After a load: the palette indices of the picture that came with it, found from its
    /// colours (v3.8.3). They are in no state, and the NTSC filter and the phones showed
    /// the picture from before the load until the next frame. Two indices of one colour
    /// are one to whoever draws them, except that `$0D` is below black for the composite
    /// filters, so a black that could be both is `$0F`; a colour this palette does not have, from a state
    /// saved under another, becomes black.
    pub fn index_the_picture(&mut self) {
        // Of the entries of one colour the last one here is taken: the lowest, but black is
        // `$0F` with any emphasis, and not the `$0D` below black.
        let known: alloc::collections::BTreeMap<[u8; 4], u16> = (0..512)
            .rev()
            .chain((0..8).rev().map(|emphasis| emphasis << 6 | 0x0F))
            .map(|i| (self.rgba_lut[usize::from(i)], i))
            .collect();
        let mut last = (None, 0x0F);
        let (pixels, _) = self.framebuffer.as_chunks::<4>();
        for (index, rgba) in self.index_framebuffer.iter_mut().zip(pixels) {
            if Some(*rgba) != last.0 {
                last = (Some(*rgba), known.get(rgba).copied().unwrap_or(0x0F));
            }
            *index = last.1;
        }
    }

    /// Pixel `at` of the picture as a light gun sees it: in the colours of the chip,
    /// whatever palette the player looks at it through (v3.8.3). In the frame after a load
    /// under a palette file that gives two of the chip's colours the same one, it may be the
    /// other of the two ([`Self::index_the_picture`]). A palette file that is
    /// dark or bright throughout decided whether a gun saw light, and a movie recorded
    /// without it played differently with it.
    #[must_use]
    pub fn light_at(&self, at: usize) -> Option<[u8; 3]> {
        if self.custom_palette.is_none() {
            let (pixels, _) = self.framebuffer.as_chunks::<4>();
            return pixels.get(at).map(|&[r, g, b, _]| [r, g, b]);
        }
        let index = *self.index_framebuffer.get(at)?;
        let tint = |bit: u16| index & (0x40 << bit) != 0;
        let [r, g, b, _] = crate::palette::palette_color_to_rgba(
            self.active_palette,
            index.to_le_bytes()[0] & 0x3F,
            tint(0),
            tint(1),
            tint(2),
        );
        Some([r, g, b])
    }

    /// Rebuild [`Self::rgba_lut`] from the custom palette when one is loaded,
    /// otherwise from the active built-in [`crate::palette::PpuPalette`].
    const fn rebuild_rgba_lut(&mut self) {
        self.rgba_lut = match &self.custom_palette {
            Some(base) => build_rgba_lut_from_base(base),
            None => build_rgba_lut(self.active_palette),
        };
    }

    /// Map a CPU-visible PPU register index (0-7) to the internal register,
    /// applying the 2C05 `$2000`<->`$2001` swap.
    ///
    /// On a 2C05 a write/read of `$2000` (reg 0) targets MASK (reg 1) and vice
    /// versa; all other registers are unaffected. On every other PPU (the
    /// default path) this is the identity, so normal NES behaviour is unchanged.
    const fn map_register(&self, reg: u8) -> u8 {
        if self.is_2c05 {
            match reg & 7 {
                0 => 1,
                1 => 0,
                other => other,
            }
        } else {
            reg & 7
        }
    }

    /// Returns a reference to the internal CIRAM (nametables).
    pub fn vram_ref(&self) -> &[u8] {
        &self.ciram
    }

    /// Returns a mutable reference to the internal CIRAM (nametables).
    pub fn vram_mut(&mut self) -> &mut [u8] {
        &mut self.ciram
    }

    pub(crate) const fn update_emph_offset(&mut self) {
        let raw = (self.mask.bits() >> 5) & 0x07;
        let emph = match self.region {
            PpuRegion::Ntsc => raw,
            _ => (raw & 0b100) | ((raw & 0b001) << 1) | ((raw & 0b010) >> 1),
        };
        self.cached_emph_offset = (emph as usize) << 6;
    }

    /// The PPU's `/RST` (warm boot): what the Reset button does on a
    /// front-loading NES. On a Famicom or a top-loader the button does not reach
    /// the PPU, and the caller does not call this.
    ///
    /// Registers, by the "After Reset" column of `NESdev`'s PPU power up state:
    /// PPUCTRL, PPUMASK, PPUSCROLL (T and fine X), the write toggle and the read
    /// buffer are cleared; OAMADDR, V, the VBL flag, the palette and the
    /// memories are kept; writes to `$2000` / `$2001` / `$2005` / `$2006` are
    /// ignored for the documented number of cycles.
    ///
    /// Since v3.8.0 (`T-PPU-WARM-RESET`) the picture starts over too: `/RST`
    /// "resets certain parts of the chip to their initial power-on state: the
    /// clock divider, video phase generator, scanline/pixel counters, and the
    /// even/odd frame toggle" (PPU pinout), and the chip "comes out of power and
    /// reset at the top of the picture". Accesses and copies in flight are
    /// dropped, as at power-on (no page says; `BestEffort`).
    ///
    /// The clock divider is the caller's: the core owns both chips' clocks.
    ///
    /// The next dot is a frame end and counts as one. A host that wants the
    /// frame in progress to start over under its own number calls
    /// [`Self::drop_frame_end`] after it. The frame number is not touched here,
    /// so calling this twice is calling it once.
    pub const fn reset(&mut self) {
        self.ctrl = PpuCtrl::empty();
        self.mask = PpuMask::empty();
        self.update_emph_offset();
        self.mask_for_skip_check = PpuMask::empty();
        self.mask_skip_pipe1 = PpuMask::empty();
        self.prev_rendering_enabled = false;
        self.rendering_enabled_delayed = false;
        self.rendering_enabled_delayed2 = false;
        self.spr_rearm_deferred = false;
        self.w = false;
        self.t = 0;
        self.x = 0;
        self.data_buffer = 0;
        self.post_reset_mask_remaining = self.region.post_reset_mask_cycles();
        self.nmi_line = false;
        self.suppress_vbl_this_frame = false;

        // The picture, where `Ppu::new` starts it: the next dot is (0, 0), and
        // it ends a frame, hence the toggle.
        self.dot = 340;
        self.scanline = self.region.prerender_line();
        self.odd_frame = true;
        self.frame_complete = false;
        self.extra_lines_remaining = 0;
        // The picture in progress will never finish: what was captured of it
        // must not join the one that starts here.
        #[cfg(feature = "debug-hooks")]
        {
            self.owner_cut = true;
        }
        // The colour phase is this count modulo 3. The count itself runs on: the
        // OAM-decay ages are read against it. The decay clock restarts on the
        // same phase: the shift a restore left belongs to the old one.
        self.dot_counter = self
            .dot_counter
            .wrapping_add((3 - self.dot_counter % 3) % 3);
        self.oam_decay_phase_shift = 0;

        // Work that would otherwise land some dots from now.
        self.dot0_replaced = false;
        self.copy_v_delay = 0;
        self.ale_armed = false;
        self.ppudata_sm_countdown = 0;
        self.ppudata_v_inc_pending = false;
        self.mask_write_delay = 0;
        self.bg_reload_render = false;
        self.oam_corruption_pending = false;
        self.spr_count = 0;
        self.spr_extra_count = 0;
        self.spr_zero_in_line = false;
        // The address of the first tile was made of a byte latched before Reset (v3.8.3).
        self.pattern_latch_stale = false;
        self.oam2_overflowed = false;
        self.oam2_fetch_frozen = false;
        self.ex_attr_latch = None;
        self.bg_split_latch = None;

        // v2.1.4 F2.3 — mark every OAM row freshly refreshed at reset, matching
        // Mesen2's `NesPpu::Reset` (which stamps `_oamDecayCycles` with the current
        // clock unconditionally). Doing this regardless of the enable flag keeps the
        // timestamps sane if decay is toggled on after a reset, and is inert while
        // decay is off (the array is never read). `oam_decay_now()` is the current
        // CPU cycle (NTSC/Dendy have 3 dots per CPU cycle), on the decay clock's
        // phase (see `oam_decay_phase_shift`).
        let now = self.oam_decay_now();
        let mut i = 0;
        while i < self.oam_decay_cycles.len() {
            self.oam_decay_cycles[i] = now;
            i += 1;
        }
    }

    /// Returns `true` if the PPU is asserting the NMI line.
    #[must_use]
    pub const fn nmi_line(&self) -> bool {
        self.nmi_line
    }

    /// Consume and return the per-frame "frame complete" latch.
    pub const fn take_frame_complete(&mut self) -> bool {
        let r = self.frame_complete;
        self.frame_complete = false;
        r
    }

    /// Undo a frame end that nobody has taken yet: the latch and the count.
    /// For the console's reset, whose own CPU cycles run the restarted picture
    /// across the line into its first frame. Does nothing without one.
    pub const fn drop_frame_end(&mut self) {
        if self.take_frame_complete() {
            self.frame = self.frame.wrapping_sub(1);
            // The colour phase belongs to the picture that has begun, which goes on.
        }
    }

    /// Install a state-trace buffer. Subsequent calls to
    /// [`Self::tick`] will append one [`PpuStateRecord`] per dot
    /// for dots inside the buffer's filter window. Pre-existing
    /// records (if any) are dropped.
    ///
    /// Read-only: every call to [`Self::tick`] reads PPU state
    /// after the dot's effects have applied; it never mutates
    /// emulator state, so the determinism contract is preserved
    /// (`docs/architecture.md` §Determinism).
    ///
    /// See `docs/adr/0005-ppu-state-trace.md` and the rustdoc on
    /// [`crate::state_trace`].
    ///
    /// [`PpuStateRecord`]: crate::state_trace::PpuStateRecord
    #[cfg(feature = "ppu-state-trace")]
    pub fn enable_state_trace(&mut self, trace: crate::state_trace::PpuStateTrace) {
        self.state_trace = Some(trace);
    }

    /// Stamp the CPU cycle that the dots ticked next belong to.
    ///
    /// Called by the bus at the START of each CPU cycle, so a record carries
    /// the number of the cycle it is part of rather than the following one —
    /// the off-by-one a co-simulation probe made on exactly this question, and
    /// which produced a finding that had to be retracted.
    #[cfg(feature = "ppu-state-trace")]
    pub const fn set_trace_cpu_cycle(&mut self, cycle: u64) {
        self.trace_cpu_cycle = cycle;
    }

    /// Install a per-dot PPU bus address capture.
    ///
    /// The address bus is pin-observable, which is what makes it usable as a
    /// gate by an independent reimplementation; see [`crate::fetch_trace`] for
    /// why the address is captured rather than derived.
    #[cfg(feature = "ppu-fetch-trace")]
    pub fn enable_fetch_trace(&mut self, trace: crate::fetch_trace::FetchTrace) {
        self.fetch_trace = Some(trace);
    }

    /// Remove and return the fetch trace, if one was installed.
    #[cfg(feature = "ppu-fetch-trace")]
    pub const fn take_fetch_trace(&mut self) -> Option<crate::fetch_trace::FetchTrace> {
        self.fetch_trace.take()
    }

    /// Take the accumulated state trace, leaving the PPU's trace
    /// slot empty. Returns `None` if tracing was never enabled.
    #[cfg(feature = "ppu-state-trace")]
    #[must_use]
    pub const fn take_state_trace(&mut self) -> Option<crate::state_trace::PpuStateTrace> {
        self.state_trace.take()
    }

    /// Borrow the in-flight state trace without taking it.
    #[cfg(feature = "ppu-state-trace")]
    #[must_use]
    pub const fn state_trace(&self) -> Option<&crate::state_trace::PpuStateTrace> {
        self.state_trace.as_ref()
    }

    /// Build a [`PpuStateRecord`] snapshot from the PPU's
    /// current state. Used by the per-dot recording hook at the
    /// end of [`Self::tick`]; exposed publicly so external
    /// tooling (e.g. the trace fixture's end-of-frame snapshot)
    /// can re-use the canonical packer.
    ///
    /// [`PpuStateRecord`]: crate::state_trace::PpuStateRecord
    #[cfg(feature = "ppu-state-trace")]
    #[must_use]
    pub fn build_state_record(&self) -> crate::state_trace::PpuStateRecord {
        crate::state_trace::PpuStateRecord {
            // Frames easily exceed u16 over a 600-frame test run.
            // The `as u32` truncates the upper bits of the u64
            // counter — which is fine for any realistic capture
            // window (u32::MAX ≈ 71 days of NES wall time).
            frame: self.frame as u32,
            scanline: self.scanline,
            dot: self.dot,
            ctrl: self.ctrl.bits(),
            mask: self.mask.bits(),
            status: self.status.bits(),
            oam_addr: self.oam_addr,
            v: self.v,
            t: self.t,
            fine_x: self.x,
            w_toggle: self.w,
            sprite_eval_n: self.sprite_eval_n,
            sprite_eval_m: self.sprite_eval_m,
            sprite_eval_found: self.sprite_eval_found,
            sprite_eval_sec_idx: self.sprite_eval_sec_idx,
            sprite_eval_copying: self.sprite_eval_copying,
            sprite_eval_overflow_search: self.sprite_eval_overflow_search,
            sprite_eval_done: self.sprite_eval_done,
            sprite_eval_read_latch: self.sprite_eval_read_latch,
            spr_count: self.spr_count,
            spr_zero_in_line: self.spr_zero_in_line,
            spr_shift_lo: self.spr_shift_lo,
            spr_shift_hi: self.spr_shift_hi,
            spr_attr: self.spr_attr,
            spr_x: self.spr_x,
            bg_shift_lo: self.bg_shift_lo,
            bg_shift_hi: self.bg_shift_hi,
            at_shift_lo: self.at_shift_lo,
            at_shift_hi: self.at_shift_hi,
            nt_latch: self.nt_latch,
            at_latch: self.at_latch,
            bg_lo_latch: self.bg_lo_latch,
            bg_hi_latch: self.bg_hi_latch,
            secondary_oam: self.secondary_oam,
            oam_fnv1a64: crate::state_trace::fnv1a64(&self.oam),
            nmi_line: self.nmi_line,
            oam_bus_copybuffer: self.oam_data_bus_observed(),
            data_buffer: self.data_buffer,
            cpu_cycle: self.trace_cpu_cycle,
        }
    }

    /// Borrow the (possibly partial) framebuffer.
    #[must_use]
    pub fn framebuffer(&self) -> &[u8] {
        &self.framebuffer
    }

    /// v1.7.0 "Forge" Workstream B (B3) — overwrite the RGBA8 output framebuffer
    /// (the Lua `emu:setScreenBuffer(t)` paints output only). Copies up to the
    /// framebuffer length; a short source leaves the tail untouched. Output-only
    /// — it touches only the display buffer the frontend presents, NOT any
    /// register / latch / scroll state, so the determinism contract is
    /// unaffected (a later real frame fully repaints it). `debug-hooks`-gated and
    /// reached only through the script crate's gated post-frame path, so the
    /// shipped build is byte-identical.
    #[cfg(feature = "debug-hooks")]
    pub fn debug_set_framebuffer(&mut self, rgba: &[u8]) {
        let n = rgba.len().min(self.framebuffer.len());
        self.framebuffer[..n].copy_from_slice(&rgba[..n]);
    }

    /// Borrow the parallel per-pixel **palette-index** framebuffer
    /// (256 × 240 `u16`s, each `(emphasis << 6) | colour`, 0..=511) used by the
    /// true composite `NES_NTSC` filter (T-110-A1). A faithful index-space mirror
    /// of [`Self::framebuffer`]; output-only, so the determinism contract holds.
    #[must_use]
    pub fn index_framebuffer(&self) -> &[u16] {
        &self.index_framebuffer
    }

    /// Pack a background tile's active palette into Mesen's `PaletteColors` key
    /// form (`pr[base+3] | pr[base+2]<<8 | pr[base+1]<<16 | pr[0]<<24`, with
    /// `base = $3F00 | group<<2` and `pr[0]` the universal backdrop). Used only
    /// to key HD-pack tile replacements; output-only.
    #[cfg(feature = "hd-pack")]
    fn hd_bg_palette_colors(&self, group: u8) -> u32 {
        let base = 0x3F00 | (u16::from(group) << 2);
        let p0 = u32::from(self.read_palette(0x3F00) & 0x3F);
        let p1 = u32::from(self.read_palette(base | 1) & 0x3F);
        let p2 = u32::from(self.read_palette(base | 2) & 0x3F);
        let p3 = u32::from(self.read_palette(base | 3) & 0x3F);
        p3 | (p2 << 8) | (p1 << 16) | (p0 << 24)
    }

    /// Pack a sprite tile's palette (`0xFF000000 | pr[base+3] | pr[base+2]<<8 |
    /// pr[base+1]<<16`, `base = $3F10 | group<<2`; the `0xFF` top byte is the
    /// sprite/BG discriminator and there is no `pr[0]` term).
    #[cfg(feature = "hd-pack")]
    fn hd_sprite_palette_colors(&self, group: u8) -> u32 {
        let base = 0x3F10 | (u16::from(group) << 2);
        let p1 = u32::from(self.read_palette(base | 1) & 0x3F);
        let p2 = u32::from(self.read_palette(base | 2) & 0x3F);
        let p3 = u32::from(self.read_palette(base | 3) & 0x3F);
        0xFF00_0000 | p3 | (p2 << 8) | (p1 << 16)
    }

    /// v1.2.0 beta.2 (Workstream C3) — borrow the per-pixel HD-pack
    /// tile-source buffer (256 × 240 [`HdTileSource`] records, parallel to
    /// [`Self::index_framebuffer`]). Each entry names the CHR tile that
    /// produced the pixel. Output-only telemetry; the determinism /
    /// `AccuracyCoin` contract is unaffected. See
    /// `docs/ppu-2c02.md` §HD-pack tile-source export.
    ///
    /// Always the whole frame, unless the host turned the telemetry off with
    /// [`Self::set_hd_tile_telemetry`]: then it is EMPTY, which that host can
    /// test for, rather than a picture from the last time it was on.
    #[cfg(feature = "hd-pack")]
    #[must_use]
    pub fn hd_tile_source(&self) -> &[HdTileSource] {
        &self.hd_tile_source
    }

    /// A frame of records that name no tile.
    #[cfg(feature = "hd-pack")]
    fn blank_hd_frame() -> Box<[HdTileSource]> {
        let blank = HdTileSource {
            chr_addr: HD_TILE_NONE,
            ..HdTileSource::default()
        };
        vec![blank; FRAMEBUFFER_PIXELS].into_boxed_slice()
    }

    /// v3.8.2 (S3.1) — turn the HD-pack telemetry behind
    /// [`Self::hd_tile_source`] off, or on again. It is on in a new PPU.
    ///
    /// Turning it on makes a frame in which every record names no tile
    /// ([`HD_TILE_NONE`]), and blanks the fetch-time addresses for the same
    /// reason: a tile fetched while the telemetry was off left no address, and
    /// the one still stored belongs to some earlier tile. So until the next
    /// frame has been run, and for any pixel whose tile was fetched before the
    /// call, the answer is "no tile": a compositor shows the console's own
    /// pixel there. From the first whole frame on, the records are those of a
    /// console that never turned it off, except for a sprite whose pattern stays
    /// in the shifters from before the call because rendering is off (it has no
    /// address until it is fetched again).
    ///
    /// Repeating a value changes nothing and keeps the frame, so a host may call
    /// this once per frame. Turning it off frees the frame. Output-only: nothing
    /// in emulation reads any of it, and no save-state holds it.
    #[cfg(feature = "hd-pack")]
    pub fn set_hd_tile_telemetry(&mut self, enabled: bool) {
        // The switch and the frame move only here, together.
        if enabled == self.hd_armed {
            return;
        }
        self.hd_armed = enabled;
        if !enabled {
            self.hd_tile_source = Box::default();
            self.hd_tile_content = Box::default();
            *self.hd_contents = crate::hd_contents::HdContents::new();
            return;
        }
        self.hd_tile_source = Self::blank_hd_frame();
        self.hd_tile_content =
            vec![crate::hd_contents::NONE; FRAMEBUFFER_PIXELS].into_boxed_slice();
        *self.hd_contents = crate::hd_contents::HdContents::ready();
        self.forget_hd_tiles();
    }

    /// Forget what the HD telemetry knows of the tiles being drawn, until the next
    /// ones are fetched. The picture's records are not touched.
    #[cfg(feature = "hd-pack")]
    pub(crate) fn forget_hd_tiles(&mut self) {
        self.hd_bg_addr_latch = HD_TILE_NONE;
        self.hd_bg_addr_cur = HD_TILE_NONE;
        self.hd_bg_addr_next = HD_TILE_NONE;
        self.hd_bg_idx_latch = HD_CHR_RAM;
        self.hd_bg_idx_cur = HD_CHR_RAM;
        self.hd_bg_idx_next = HD_CHR_RAM;
        self.hd_spr_addr = [HD_TILE_NONE; 8];
        self.hd_spr_idx = [HD_CHR_RAM; 8];
        // Whose these places are is forgotten, so they must not keep a tile listed.
        self.hd_bg_con_latch = crate::hd_contents::NONE;
        self.hd_bg_con_cur = crate::hd_contents::NONE;
        self.hd_bg_con_next = crate::hd_contents::NONE;
        self.hd_spr_con = [crate::hd_contents::NONE; 8];
        self.hd_extra.clear();
        self.hd_spr_x = [0; 8];
        self.hd_spr_off_y = [0; 8];
    }

    /// The place among [`Self::hd_tile_contents`] of the tile at `addr`, `index` in CHR-ROM.
    #[cfg(feature = "hd-pack")]
    fn hd_place<B: PpuBus>(&mut self, bus: &mut B, addr: u16, index: u32) -> u16 {
        self.hd_contents
            .place(addr & 0x1FF0, index, || bus.peek_chr_tile(addr & 0x1FF0))
    }

    /// [`Self::hd_place`] for a sprite's tile, which an MMC5 has in banks of its own.
    #[cfg(feature = "hd-pack")]
    fn hd_place_sprite<B: PpuBus>(&mut self, bus: &mut B, addr: u16, index: u32) -> u16 {
        self.hd_contents
            .place(addr & 0x1FF0, index, || bus.peek_sprite_tile(addr & 0x1FF0))
    }

    /// CHR-ROM was edited: the tiles are read again at their next fetch. Those that were
    /// drawn keep the bytes they had.
    #[cfg(feature = "hd-pack")]
    pub const fn forget_fetched_chr_rom(&mut self) {
        self.hd_contents.forget_last();
    }

    /// v3.8.3 (`T-HDPACK-CONTENT-AT-FETCH`) — the 16 bytes of each tile the records of
    /// [`Self::hd_tile_source`] name by [`Self::hd_tile_content_ids`], as they were when
    /// the PPU fetched it. Goes with the records: a load leaves both, for the picture it
    /// leaves.
    #[cfg(feature = "hd-pack")]
    #[must_use]
    pub fn hd_tile_contents(&self) -> &[crate::HdTileBytes] {
        self.hd_contents.tiles()
    }

    /// Which of [`Self::hd_tile_contents`] each pixel's tile is, one for each record of
    /// [`Self::hd_tile_source`]; it means nothing where that names no tile. Beside the
    /// records and not in them: `HdTileSource` is a public struct that others build.
    #[cfg(feature = "hd-pack")]
    #[must_use]
    pub fn hd_tile_content_ids(&self) -> &[u16] {
        &self.hd_tile_content
    }

    /// Once a frame: drop the tiles nothing shows, if there are many.
    #[cfg(feature = "hd-pack")]
    fn compact_hd_contents(&mut self) {
        if !self.hd_contents.is_full() {
            return;
        }
        self.hd_contents.compact(|see| {
            self.hd_tile_content.iter_mut().for_each(&mut *see);
            see(&mut self.hd_bg_con_latch);
            see(&mut self.hd_bg_con_cur);
            see(&mut self.hd_bg_con_next);
            self.hd_spr_con.iter_mut().for_each(&mut *see);
            for (_, _, content) in &mut self.hd_extra {
                see(content);
            }
        });
    }

    /// v3.8.3 (`T-HDPACK-RESTORE-PREFETCH`) — after a load: name the background tiles that
    /// had been fetched and not drawn yet. No save state holds their identities, only their
    /// pixels, so up to the first 16 pixels were drawn in the original graphics for one
    /// picture. `v` stands a known number of tiles past them.
    ///
    /// Returns the nametable address, the pattern table and the row of the tile shown on
    /// the left, the one after it and the one being fetched, for the bus to look up and
    /// hand to [`Self::set_fetched_tiles`]. `None` where nothing waits, or `v` does not
    /// name it: outside the end of the line before the picture and its first line, in an
    /// MMC5 split, with extended attributes.
    #[cfg(any(feature = "hd-pack", feature = "debug-hooks"))]
    #[must_use]
    pub fn fetched_tiles(&self) -> Option<[(u16, u16); 3]> {
        let prefetched = self.scanline == self.region.prerender_line() && self.dot > 336
            || self.scanline == 0 && self.dot <= 240;
        let mut wanted = [false; 2];
        #[cfg(feature = "hd-pack")]
        {
            wanted[0] = self.hd_armed;
        }
        #[cfg(feature = "debug-hooks")]
        {
            wanted[1] = self.prov_armed;
        }
        if wanted == [false; 2]
            || !prefetched
            || !self.mask.contains(PpuMask::SHOW_BG)
            || self.ex_attr_latch.is_some()
            || self.bg_split_latch.is_some()
        {
            return None;
        }
        // The line before fetched tiles 0 and 1 and left `v` at 2. On this one `v` steps at
        // each eighth dot and the shifters are reloaded at dots 1, 9, 17 and on. `dot` is
        // the last that ran.
        let dot = if self.scanline == 0 { self.dot } else { 0 };
        let at = 2 + dot / 8;
        let reloads = dot.div_ceil(8);
        let waiting = match reloads {
            0 => [0, 0, 1],
            n => [n - 1, n, n + 1],
        };
        let table = u16::from(self.ctrl.contains(PpuCtrl::BG_PATTERN_HIGH)) << 12;
        Some(waiting.map(|tile| {
            let mut v = self.v;
            for _ in tile..at {
                v = if v.is_multiple_of(0x20) {
                    (v | 0x001F) ^ 0x0400
                } else {
                    v - 1
                };
            }
            (0x2000 | (v & 0x0FFF), table | ((v >> 12) & 7))
        }))
    }

    /// See [`Self::fetched_tiles`]: whether the shifters and the latch hold the pattern
    /// `rows` (both planes) of the tiles that are there now. A game can have switched the
    /// bank or the table, or written the tile, since the PPU fetched it, and then nothing
    /// says any more which tile it was (review on #859). A change that left the row as it
    /// was goes unseen.
    #[cfg(any(feature = "hd-pack", feature = "debug-hooks"))]
    #[must_use]
    pub fn waiting_tiles_are(&self, rows: [[u8; 2]; 3]) -> [bool; 3] {
        let dot = if self.scanline == 0 { self.dot } else { 0 };
        // Shifted once at each dot, the one of the reload included.
        let shifts = if dot == 0 { 0 } else { (dot - 1) % 8 + 1 };
        // The high plane is read last of a tile's bytes, at each eighth dot; from the next
        // on the latches are the tile's that was reloaded.
        let high = dot % 8 != 0 || self.bg_hi_latch == rows[2][1];
        let mut are = [true, true, self.bg_lo_latch == rows[2][0] && high];
        for (plane, held) in [self.bg_shift_lo, self.bg_shift_hi].into_iter().enumerate() {
            // What is left of the first tile, and all of the second.
            let held = held >> shifts;
            let now = u16::from_be_bytes([rows[0][plane], rows[1][plane]]);
            let left = (now << shifts) >> shifts;
            are[0] &= held >> 8 == left >> 8;
            are[1] &= held as u8 == left as u8;
        }
        if dot == 0 {
            // The second tile is not in the shifters before the reload at dot 1; its name
            // is the first one's until then.
            are[1] = are[0];
        }
        are
    }

    /// See [`Self::fetched_tiles`]: each tile's nametable address and its pattern address
    /// with the row, for the debugger's record of each pixel, whose tiles were those of
    /// the moment before the load. `None` for one that is not known.
    #[cfg(feature = "debug-hooks")]
    pub const fn set_fetched_addresses(&mut self, tiles: [Option<(u16, u16)>; 3]) {
        const fn addrs(tile: Option<(u16, u16)>) -> ProvBgAddrs {
            let Some((nt, pattern)) = tile else {
                return NO_BG_ADDRS;
            };
            ProvBgAddrs {
                nt,
                at: 0x23C0 | (nt & 0x0C00) | ((nt >> 4) & 0x38) | ((nt >> 2) & 7),
                pattern,
            }
        }
        self.prov_bg_cur = addrs(tiles[0]);
        self.prov_bg_next = addrs(tiles[1]);
        self.prov_bg_latch = addrs(tiles[2]);
    }

    /// See [`Self::fetched_tiles`]: each tile's pattern address with the row, its number
    /// in CHR-ROM or [`HD_CHR_RAM`], and its bytes; `None` for one that is not known.
    #[cfg(feature = "hd-pack")]
    pub fn set_fetched_tiles(&mut self, tiles: [Option<(u16, u32, crate::HdTileBytes)>; 3]) {
        let [cur, next, latch] = tiles.map(|tile| {
            let Some((addr, index, bytes)) = tile else {
                return (HD_TILE_NONE, HD_CHR_RAM, crate::hd_contents::NONE);
            };
            let place = self.hd_contents.place(addr & 0x1FF0, index, || bytes);
            (addr, index, place)
        });
        (self.hd_bg_addr_cur, self.hd_bg_idx_cur, self.hd_bg_con_cur) = cur;
        (
            self.hd_bg_addr_next,
            self.hd_bg_idx_next,
            self.hd_bg_con_next,
        ) = next;
        (
            self.hd_bg_addr_latch,
            self.hd_bg_idx_latch,
            self.hd_bg_con_latch,
        ) = latch;
    }

    /// v3.8.2 — whether the HD-pack telemetry runs.
    #[cfg(feature = "hd-pack")]
    #[must_use]
    pub const fn hd_tile_telemetry(&self) -> bool {
        self.hd_armed
    }

    /// The per-frame NTSC composite colour phase — the `videoPhase` the
    /// `NES_NTSC` filter feeds its signal generator. `0..=2` on NTSC, always 0 on
    /// PAL/Dendy. Snapshotted at the last frame
    /// boundary. Cosmetic (drives only the optional filter's dot-crawl).
    #[must_use]
    pub const fn ntsc_phase(&self) -> u8 {
        self.frame_ntsc_phase
    }

    /// Snapshot the per-frame NTSC colour phase from the master-cycle counter.
    /// NES NTSC steps the colour phase through 3 frame states (the source of the
    /// dot-crawl). PAL and Dendy "have an even number of color cycles per frame, so
    /// the color phase alignment does not change from frame to frame"
    /// (`nesdev_wiki/NTSC_video.xhtml`): it stays 0. Until v3.8.2 it was the frame's
    /// parity, and the filter's colour edges flickered at half the frame rate.
    /// Called at each frame boundary.
    const fn snapshot_ntsc_phase(&mut self) {
        self.frame_ntsc_phase = if matches!(self.region, PpuRegion::Ntsc) {
            (self.dot_counter % 3) as u8
        } else {
            0
        };
    }

    /// Current dot (0..=340).
    #[must_use]
    pub const fn dot(&self) -> u16 {
        self.dot
    }

    /// Current scanline.
    #[must_use]
    pub const fn scanline(&self) -> i16 {
        self.scanline
    }

    /// The region this PPU was built for, or that its last loaded state is of (v3.8.4).
    #[must_use]
    pub const fn region(&self) -> PpuRegion {
        self.region
    }

    /// Current frame counter.
    #[must_use]
    pub const fn frame(&self) -> u64 {
        self.frame
    }

    /// Snapshot of CPU-visible register bytes (for the debugger UI).
    ///
    /// Returns `[ctrl, mask, status, oam_addr]`. Read-only — does NOT clear
    /// VBL or toggle the write latch (unlike `cpu_read_register`).
    #[must_use]
    pub const fn debug_registers(&self) -> [u8; 4] {
        [
            self.ctrl.bits(),
            self.mask.bits(),
            self.status.bits(),
            self.oam_addr,
        ]
    }

    /// Snapshot of loopy scroll registers `(v, t, x, w)`.
    #[must_use]
    pub const fn debug_scroll(&self) -> (u16, u16, u8, bool) {
        (self.v, self.t, self.x, self.w)
    }

    /// v1.8.9 — the frame's background scroll `(x, y)` in NES pixels, decoded
    /// from the `t` (temp VRAM addr) register + fine-X, including the nametable
    /// bits (Mesen HD-pack `_scrollX`/`scrollY`). Used by the HD compositor to
    /// offset parallax `<background>` layers by `scroll * ratio`. A frame-level
    /// value (the scroll at `t`), not per-scanline. Output-only.
    #[must_use]
    pub const fn hd_bg_scroll(&self) -> (i32, i32) {
        let t = self.t;
        let x = ((t & 0x1F) << 3) | (self.x as u16) | if t & 0x0400 != 0 { 0x100 } else { 0 };
        let y =
            (((t & 0x03E0) >> 2) | ((t & 0x7000) >> 12)) + if t & 0x0800 != 0 { 240 } else { 0 };
        (x as i32, y as i32)
    }

    /// Borrow the 32-byte palette RAM (read-only).
    #[must_use]
    pub const fn palette_ram(&self) -> &[u8; 32] {
        &self.palette_ram
    }

    /// Borrow OAM (256 bytes = 64 sprites x 4 bytes).
    #[must_use]
    pub fn oam(&self) -> &[u8] {
        &self.oam
    }

    /// Borrow nametable CIRAM (2 KiB).
    #[must_use]
    pub fn ciram(&self) -> &[u8] {
        &self.ciram
    }

    /// v2.3.2 "Lucid" — arm or disarm per-byte write attribution.
    ///
    /// Arming allocates [`crate::provenance::WriteAttribution::HEAP_BYTES`] and
    /// starts stamping every subsequent CIRAM / OAM / palette write with the
    /// writing instruction's PC and cycle. Disarming frees the store outright, so
    /// re-arming starts from a clean slate rather than resurrecting stale records
    /// from a previous debugging session.
    ///
    /// Purely observational — nothing in the render or timing path reads it, so
    /// output is bit-identical either way.
    #[cfg(feature = "debug-hooks")]
    pub fn set_write_attribution(&mut self, enabled: bool) {
        self.write_attrib = if enabled {
            Some(Box::new(crate::provenance::WriteAttribution::new()))
        } else {
            None
        };
    }

    /// The write-attribution store, or `None` when not armed.
    #[cfg(feature = "debug-hooks")]
    #[must_use]
    pub fn write_attribution(&self) -> Option<&crate::provenance::WriteAttribution> {
        self.write_attrib.as_deref()
    }

    /// Forget every recorded attribution, keeping the store armed.
    ///
    /// The core calls this on power-cycle and on save-state restore: the restored
    /// bytes were not written by any instruction this session ran, and reporting
    /// the PCs that happened to write those offsets *before* the restore would be
    /// a confidently wrong answer rather than an absent one.
    #[cfg(feature = "debug-hooks")]
    pub fn clear_write_attribution(&mut self) {
        if let Some(attrib) = self.write_attrib.as_mut() {
            attrib.clear();
        }
    }

    /// Push down the `(pc, cycle)` of the CPU instruction whose write is about to
    /// land, so the store site can stamp it. Called by the bus immediately before
    /// a `$2000-$3FFF` register write and before an OAM DMA burst.
    ///
    /// A no-op when attribution is not armed, and never read by emulation.
    #[cfg(feature = "debug-hooks")]
    pub const fn set_attrib_context(&mut self, pc: u16, cycle: u64) {
        self.attrib_pc = pc;
        self.attrib_cycle = cycle;
    }

    /// v2.3.2 "Lucid" phase 2 — arm or disarm per-pixel provenance capture.
    ///
    /// Arming allocates
    /// [`crate::provenance::PixelProvenanceFrame::HEAP_BYTES`] and starts
    /// recording, for every emitted pixel, the layer that won, the exact palette
    /// address, and the nametable / attribute / pattern addresses of the tile
    /// actually on screen. Disarming frees the frame.
    ///
    /// Independent of [`Self::set_write_attribution`]: this says *which bytes*
    /// produced a pixel, that says *who wrote* those bytes. The panel wants
    /// both, but each is useful alone and neither depends on the other.
    ///
    /// Output-only, so emulation is bit-identical either way.
    #[cfg(feature = "debug-hooks")]
    pub fn set_pixel_provenance(&mut self, enabled: bool) {
        self.prov_frame = if enabled {
            Some(Box::new(crate::provenance::PixelProvenanceFrame::new()))
        } else {
            None
        };
        self.prov_armed = enabled;
    }

    /// The current frame's per-pixel provenance, or `None` when not armed.
    #[cfg(feature = "debug-hooks")]
    #[must_use]
    pub fn pixel_provenance(&self) -> Option<&crate::provenance::PixelProvenanceFrame> {
        self.prov_frame.as_deref()
    }

    /// Forget every recorded pixel, keeping the frame armed.
    ///
    /// Mirrors [`Self::clear_write_attribution`], and for the same reason: a
    /// restore lands mid-frame, so without this the panel would report tile and
    /// palette addresses from the abandoned timeline for every pixel above the
    /// current scanline, with nothing marking them stale.
    #[cfg(feature = "debug-hooks")]
    pub fn clear_pixel_provenance(&mut self) {
        if let Some(frame) = self.prov_frame.as_mut() {
            frame.clear();
        }
    }

    /// v3.8.2 (S2.1) — arm or disarm the sprite-owner capture: for every pixel a
    /// sprite wins, which primary OAM entry drew it, and its colour, and the scroll
    /// each line was drawn with ([`crate::provenance::LineScroll`]). Off by
    /// default, and separate from [`Self::set_pixel_provenance`], which records
    /// everything about every pixel and costs accordingly; a background pixel
    /// costs this one nothing beyond a test.
    ///
    /// Arming allocates room for two frames once and nothing after that. The
    /// frame in progress is whole ([`crate::SpriteOwnerFrame::is_whole`]) if
    /// none of its sprite pixels has been drawn yet, which is so right after
    /// `run_frame` in any ordinary game, since line 0 shows no sprites. Arming
    /// an armed console changes nothing. Output-only.
    #[cfg(feature = "debug-hooks")]
    pub fn set_sprite_owner_capture(&mut self, enabled: bool) {
        if enabled == self.owner_armed {
            return;
        }
        self.owner_armed = enabled;
        self.owner_cut = false;
        self.owner_capture = enabled.then(|| {
            Box::new(crate::provenance::SpriteOwnerCapture::new(
                self.no_sprite_pixel_drawn_yet(),
            ))
        });
    }

    /// The sprite pixels of the last frame that FINISHED, or `None` when the
    /// capture is not armed. Read it after `run_frame`.
    #[cfg(feature = "debug-hooks")]
    #[must_use]
    pub fn sprite_owner_frame(&self) -> Option<&crate::provenance::SpriteOwnerFrame> {
        self.owner_capture.as_deref().map(|c| &c.shown)
    }

    /// The RGBA this console draws an [`Self::index_framebuffer`] value with,
    /// through its own palette.
    #[cfg(feature = "debug-hooks")]
    #[must_use]
    pub const fn index_to_rgba(&self, index: u16) -> [u8; 4] {
        self.rgba_lut[(index & 0x1FF) as usize]
    }

    /// Forget which OAM entry every pending sprite came from, and every captured
    /// pixel, keeping the capture armed. For a restore and a power cycle: the
    /// side band describes bytes the restore replaced.
    #[cfg(feature = "debug-hooks")]
    pub fn clear_sprite_owners(&mut self) {
        use crate::provenance::{PATTERN_ADDR_NONE, SPRITE_OWNER_UNKNOWN};
        self.owner_eval_src = OWNER_SRC_UNKNOWN;
        self.owner_copying = SPRITE_OWNER_UNKNOWN;
        self.owner_secondary = [SPRITE_OWNER_UNKNOWN; 8];
        self.owner_slot = [SPRITE_OWNER_UNKNOWN; 8];
        self.owner_extra = [SPRITE_OWNER_UNKNOWN; MAX_EXTRA_SPRITES];
        self.prov_extra_addr = [PATTERN_ADDR_NONE; MAX_EXTRA_SPRITES];
        // The tiles and sprites being drawn too (v3.8.3).
        self.prov_bg_latch = NO_BG_ADDRS;
        self.prov_bg_cur = NO_BG_ADDRS;
        self.prov_bg_next = NO_BG_ADDRS;
        self.prov_spr_addr = [PATTERN_ADDR_NONE; 8];
        self.owner_cut = false;
        let nothing_missed = self.no_sprite_pixel_drawn_yet();
        if let Some(capture) = self.owner_capture.as_mut() {
            capture.clear(nothing_missed);
        }
    }

    /// Whether the picture in progress can have shown no sprite pixel so far:
    /// it is on line 0, and no sprite is on that line or it has not started.
    /// The sprite count is line 0's own until dot 256, where evaluation sets the
    /// next line's.
    #[cfg(feature = "debug-hooks")]
    const fn no_sprite_pixel_drawn_yet(&self) -> bool {
        self.scanline == 0
            && (self.dot == 0
                || (self.dot < 256 && self.spr_count == 0 && self.spr_extra_count == 0))
    }

    /// A byte is about to be copied from the evaluation latch into secondary OAM
    /// at `sec_idx`: keep the slot's owner in step.
    ///
    /// The first byte of a slot says which entry it may be, if it is the first byte
    /// of one; each later byte must then be the next one of the same entry, or the
    /// slot holds a mixture and has no owner. Only the fourth settles it: a copy
    /// that is cut off leaves a slot that is drawn and is nobody's. Comparing addresses, rather than
    /// trusting the state machine's `(n, m)`, is what keeps this right when
    /// rendering stops between a read and its write and resumes elsewhere.
    #[cfg(feature = "debug-hooks")]
    #[inline]
    const fn note_secondary_copy(&mut self, sec_idx: usize) {
        let src = self.owner_eval_src;
        let byte = (sec_idx & 3) as u16;
        if byte == 0 {
            self.owner_copying = if src.trailing_zeros() >= 2 {
                (src >> 2) as u8
            } else {
                crate::provenance::SPRITE_OWNER_UNKNOWN
            };
        } else if src != ((self.owner_copying as u16) << 2 | byte) {
            self.owner_copying = crate::provenance::SPRITE_OWNER_UNKNOWN;
        }
        self.owner_secondary[(sec_idx >> 2) & 7] = if byte == 3 {
            self.owner_copying
        } else {
            crate::provenance::SPRITE_OWNER_UNKNOWN
        };
    }

    /// The byte of secondary OAM at `sec_idx` was overwritten by something other
    /// than a copy: its slot is nobody's. If it is one that the copy in progress
    /// has already written, neither will the slot be when that copy ends.
    #[cfg(feature = "debug-hooks")]
    #[inline]
    const fn note_secondary_overwrite(&mut self, sec_idx: usize) {
        let copied = self.sprite_eval_sec_idx as usize;
        if sec_idx < copied && sec_idx >> 2 == copied >> 2 {
            self.owner_copying = crate::provenance::SPRITE_OWNER_UNKNOWN;
        }
        self.owner_secondary[(sec_idx >> 2) & 7] = crate::provenance::SPRITE_OWNER_UNKNOWN;
    }

    /// `slot`'s shifters have just been loaded: they carry the owner of the
    /// secondary-OAM bytes the fetch read. Not called for a slot that loads
    /// nothing, which keeps what its shifters held, and so its owner.
    #[cfg(feature = "debug-hooks")]
    const fn note_sprite_load(&mut self, slot: usize) {
        self.owner_slot[slot] = if self.oam2_fetch_frozen {
            crate::provenance::SPRITE_OWNER_UNKNOWN
        } else {
            self.owner_secondary[slot]
        };
    }

    /// The primary OAM entry of the sprite in `slot`: a hardware slot below 8,
    /// an extra sprite from 8 on ([`crate::PixelProvenance::sprite_slot`]).
    #[cfg(feature = "debug-hooks")]
    #[inline]
    const fn sprite_owner(&self, slot: usize) -> u8 {
        if slot < 8 {
            self.owner_slot[slot]
        } else {
            self.owner_extra[slot - 8]
        }
    }

    /// Move the provenance stores out, leaving the PPU unarmed.
    ///
    /// Paired with [`Self::put_provenance`] to carry the stores across a
    /// same-timeline restore that would otherwise clear them — see
    /// [`crate::provenance::ProvenanceStash`] for why run-ahead needs that and
    /// save-state loads and netplay rollback do not.
    ///
    /// `prov_armed` is dropped to `false` alongside the frame it mirrors, so the
    /// invariant "`prov_armed` iff `prov_frame.is_some()`" holds while stashed
    /// and `emit_pixel` records nothing into the vacated slot.
    #[cfg(feature = "debug-hooks")]
    pub const fn take_provenance(&mut self) -> crate::provenance::ProvenanceStash {
        let stash = crate::provenance::ProvenanceStash {
            write_attrib: self.write_attrib.take(),
            prov_frame: self.prov_frame.take(),
            prov_armed: self.prov_armed,
            owners: self.owner_capture.take(),
        };
        self.prov_armed = false;
        self.owner_armed = false;
        stash
    }

    /// Put back stores taken by [`Self::take_provenance`].
    ///
    /// Overwrites whatever is currently held, which is what the pairing wants:
    /// the only thing that can have appeared in between is a restore's cleared
    /// (or absent) store, and the stashed records are the ones the caller means
    /// to keep.
    #[cfg(feature = "debug-hooks")]
    pub fn put_provenance(&mut self, stash: crate::provenance::ProvenanceStash) {
        self.put_stores(stash);
        // The finished frame is the one to keep. The one in progress belongs to
        // the position the console left, so it begins again at this one.
        self.owner_cut = false;
        let nothing_missed = self.no_sprite_pixel_drawn_yet();
        if let Some(capture) = self.owner_capture.as_mut() {
            capture.restart(nothing_missed);
        }
    }

    #[cfg(feature = "debug-hooks")]
    fn put_stores(&mut self, stash: crate::provenance::ProvenanceStash) {
        self.write_attrib = stash.write_attrib;
        self.prov_frame = stash.prov_frame;
        self.prov_armed = stash.prov_armed;
        self.owner_armed = stash.owners.is_some();
        self.owner_capture = stash.owners;
    }

    /// Take beside [`Self::take_provenance`], for [`Self::put_provenance_back`].
    #[cfg(feature = "debug-hooks")]
    #[must_use]
    pub const fn drawing_marks(&self) -> DrawingMarks {
        DrawingMarks {
            bg: [self.prov_bg_latch, self.prov_bg_cur, self.prov_bg_next],
            spr: self.prov_spr_addr,
            extra: self.prov_extra_addr,
            eval_src: self.owner_eval_src,
            copying: self.owner_copying,
            secondary: self.owner_secondary,
            slot: self.owner_slot,
            owner_extra: self.owner_extra,
            cut: self.owner_cut,
        }
    }

    /// [`Self::put_provenance`] for a console that stands exactly where it did when the
    /// stores were taken, a load having been undone: the picture in progress goes on
    /// (review on #859).
    #[cfg(feature = "debug-hooks")]
    pub fn put_provenance_back(
        &mut self,
        stash: crate::provenance::ProvenanceStash,
        marks: &DrawingMarks,
    ) {
        self.put_stores(stash);
        self.put_drawing_marks(marks);
    }

    /// The other half of [`Self::drawing_marks`], for a load that was refused and undone.
    #[cfg(feature = "debug-hooks")]
    pub const fn put_drawing_marks(&mut self, marks: &DrawingMarks) {
        [self.prov_bg_latch, self.prov_bg_cur, self.prov_bg_next] = marks.bg;
        self.prov_spr_addr = marks.spr;
        self.prov_extra_addr = marks.extra;
        self.owner_eval_src = marks.eval_src;
        self.owner_copying = marks.copying;
        self.owner_secondary = marks.secondary;
        self.owner_slot = marks.slot;
        self.owner_extra = marks.owner_extra;
        self.owner_cut = marks.cut;
    }

    /// Freeze the current instruction context as the cause of an OAM DMA burst.
    ///
    /// Called by the bus from the `$4014` write, i.e. while
    /// [`Self::set_attrib_context`] still holds the `STA $4014` itself.
    ///
    /// The burst cannot use the live context: `$4014` only arms the transfer, and
    /// its 513 or 514 cycles are then stolen from the instructions that follow,
    /// so by the time the first OAM byte lands the live context names whichever
    /// instruction is being halted — true about the timing, wrong about the cause.
    #[cfg(feature = "debug-hooks")]
    pub const fn latch_dma_attrib_context(&mut self) {
        self.dma_attrib_pc = self.attrib_pc;
        self.dma_attrib_cycle = self.attrib_cycle;
    }

    /// v1.7.0 "Forge" Workstream A1 — debugger writeback: store one palette-RAM
    /// byte directly (`idx` masked to 0..32, value masked to the 6-bit palette
    /// width), reusing the same canonical mirroring/masking as the live
    /// `$2007` write path. Used only by the `debug-hooks` editor writeback,
    /// which routes through the gated post-frame poke path — so the default
    /// (no-edit) build never calls it and stays byte-identical.
    #[cfg(feature = "debug-hooks")]
    pub const fn debug_poke_palette(&mut self, idx: u8, value: u8) {
        // `palette_index` mirrors $3F10/$14/$18/$1C → $3F00/.. and folds the
        // 32-byte window; feed it the raw address so an editor index maps the
        // same way a $2007 write would.
        let addr = 0x3F00u16 | ((idx & 0x1F) as u16);
        let i = palette_index(addr);
        self.palette_ram[i] = value & 0x3F;
    }

    /// v1.7.0 "Forge" Workstream A1 — debugger writeback: store one OAM byte
    /// directly. `debug-hooks`-gated; only reached through the gated post-frame
    /// poke path, so the default build is byte-identical.
    #[cfg(feature = "debug-hooks")]
    pub const fn debug_poke_oam(&mut self, idx: u8, value: u8) {
        self.oam[idx as usize] = value;
    }

    /// v1.7.0 "Forge" Workstream A1 — debugger writeback: store one CIRAM byte
    /// at a physical offset (caller resolves mirroring via the mapper).
    /// `debug-hooks`-gated; only reached through the gated post-frame poke path.
    #[cfg(feature = "debug-hooks")]
    pub const fn debug_poke_ciram(&mut self, phys: usize, value: u8) {
        self.ciram[phys & 0x07FF] = value;
    }

    /// `true` when sprites are rendered in 8x16 mode (CTRL bit 5).
    #[must_use]
    pub const fn sprite_size_16(&self) -> bool {
        self.ctrl
            .contains(crate::registers::PpuCtrl::SPRITE_SIZE_16)
    }

    /// Base address of the BG pattern table (`$0000` or `$1000`).
    #[must_use]
    pub const fn bg_pattern_base(&self) -> u16 {
        if self
            .ctrl
            .contains(crate::registers::PpuCtrl::BG_PATTERN_HIGH)
        {
            0x1000
        } else {
            0x0000
        }
    }

    /// Base address of the sprite pattern table (8x8 mode only).
    #[must_use]
    pub const fn sprite_pattern_base(&self) -> u16 {
        if self
            .ctrl
            .contains(crate::registers::PpuCtrl::SPRITE_PATTERN_HIGH)
        {
            0x1000
        } else {
            0x0000
        }
    }

    /// OAM DMA byte write: place `value` at `oam[oam_addr]` and increment
    /// `oam_addr`. Used by the bus's OAM DMA state machine.
    ///
    /// Bypasses the OAMADDR-during-rendering corruption modeled by
    /// `cpu_write_register` for `$2004` direct writes — DMA writes always
    /// hit OAM directly per nesdev.
    pub fn oam_dma_write(&mut self, value: u8) {
        // v2.9.5 (sibling ledger 3.1c): a DMA byte is a `$2004` write, and
        // "writing any value to any PPU port ... will fill this latch"
        // (`nesdev_wiki/PPU_registers`). The MiSTer core did this all along.
        self.touch_open_bus(value);
        // v3.7.4 wave 3D (AO-6): a DMA byte is a `$2004` write, and inside the
        // 2C07's forced-refresh window (lines 265-310) "OAM cannot be
        // written" (`PPU_registers`, OAMDMA): the byte is dropped and only
        // OAMADDR advances, as for a direct write there.
        if self.pal_oam_refresh_line() {
            self.oam_addr = self.oam_addr.wrapping_add(1);
            return;
        }
        self.oam[self.oam_addr as usize] = value;
        // v2.3.2 "Lucid" — every byte of the burst is attributed to the ONE
        // `STA $4014` that triggered it (the LATCHED context, not the live one:
        // the burst steals cycles from the instructions AFTER the trigger, so
        // the live context names the halted instruction rather than the cause).
        // 256 bytes genuinely share one cause, and reporting anything else would
        // invent a history the program does not have.
        #[cfg(feature = "debug-hooks")]
        if let Some(attrib) = self.write_attrib.as_mut() {
            attrib.record_oam(
                self.oam_addr,
                self.dma_attrib_pc,
                self.dma_attrib_cycle,
                value,
            );
        }
        // v2.1.4 F2.3 — OAM-decay write hook (no-op at the default): the DMA byte
        // recharges the written row's DRAM cells, so refresh its timestamp. Mesen2
        // routes DMA writes through the same `WriteSpriteRam` refresh.
        self.oam_decay_on_write(self.oam_addr);
        self.oam_addr = self.oam_addr.wrapping_add(1);
    }

    /// Notify the PPU that one CPU cycle has elapsed. Used to drive the
    /// post-reset masking window and the open-bus decay timers.
    pub const fn on_cpu_cycle(&mut self) {
        self.post_reset_mask_remaining = self.post_reset_mask_remaining.saturating_sub(1);
        // Open-bus decay: per-bit-group, three independent timers.  When a
        // group's timer hits 0 those bits clear in the latch.  Per
        // docs/ppu-2c02.md, real hardware decays in 3-30 ms.  Since v3.7.4
        // (wave 3D, MD-3) the reload is a hardware option,
        // `open_bus_decay_reload`, defaulting to the cold 2C02G `ppudecay`
        // reading: 38,400 NTSC CPU cycles, 21.46 ms
        // (`OPEN_BUS_DECAY_DEFAULT_NTSC_CYCLES`).  Until v3.7.4 it was the
        // constant **558.7 ms** — one million CPU cycles at NTSC — and the
        // history below is about that constant.
        //
        // The figure in this comment used to read "~600 ms (≈ 1,073,447 CPU
        // cycles at NTSC, rounded to one million)".  The arithmetic in the
        // parenthesis is right and the headline is not: one million cycles is
        // 558.7 ms, so "rounded" was a 7% cut, not a rounding.  Corrected here
        // because the MiSTer co-simulation DUT has to reproduce this number
        // exactly and was quoting the wrong one back.
        //
        // SWEPT (v2.6.3), because "conservative but well within the window the
        // `ppu_open_bus` test cares about" turned out to understate how much
        // slack there is.  That ROM's decay checks are 100 × `delay_msec 10`
        // loops asserting the value has reached zero, so its only real
        // constraint is < 1000 ms — and it passes at **3, 10, 20, 30 and
        // 100 ms** as well.  AccuracyCoin holds 141/141 (RAM decoder), nestest
        // matches its golden log, and all eight `nes_blargg` tests pass at
        // 30 ms, the documented upper bound.
        //
        // So this constant is NOT forced by the corpus: a documentation-derived
        // value is measurably available.  It was kept at one million until
        // v3.7.4 because changing it changes shipped emulator behaviour for
        // every game that reads open bus after a long gap, and no test in this
        // repository could adjudicate which is right.  The maintainer's MD-3
        // decision (v3.7.4) adopts the forum `ppudecay` measurements
        // (t=24639) as that oracle: the default is the cold 2C02G reading, and
        // a warm-console 4-12 ms is one option away.  See
        // `RustyNES_MiSTer/docs/rung3-ppu.md`, where the same constant is
        // reproduced as 3,000,000 dots and the DUT-side sweep is written up.
        // NOTE (v2.3.1 G5): reformulating this as a deadline comparison instead
        // of a per-cycle decrement was measured by DELETING the loop outright —
        // the ceiling any reformulation could reach — and the ceiling is ZERO.
        // ~29,780 calls/frame sounds expensive; it is three predictable
        // compare-and-decrement steps on data already in L1, which an
        // out-of-order core absorbs entirely. Do not re-attempt; see
        // `docs/performance.md`.
        let mut i = 0;
        while i < 3 {
            if self.open_bus_decay[i] > 0 {
                self.open_bus_decay[i] -= 1;
                if self.open_bus_decay[i] == 0 {
                    self.open_bus &= !Self::OPEN_BUS_GROUP_MASKS[i];
                }
            }
            i += 1;
        }
    }

    /// Per-bit-group masks for the open-bus latch decay model.  Group 0 is
    /// bits 0-4 (refreshed by writes, $2004 reads, and $2007 reads — both
    /// palette and non-palette).  Group 1 is bit 5 (refreshed by writes,
    /// $2002 reads, $2004 reads, and $2007 reads).  Group 2 is bits 6-7
    /// (refreshed by writes, $2002 reads, $2004 reads, and $2007 non-palette
    /// reads — but not by palette reads).
    const OPEN_BUS_GROUP_MASKS: [u8; 3] = [0x1F, 0x20, 0xC0];

    /// Refresh the open-bus latch.  `group_mask` is a bitmap selecting which
    /// of the three decay groups to refresh: bit 0 = bits 0-4, bit 1 = bit 5,
    /// bit 2 = bits 6-7.  Only the bits in those groups are copied from
    /// `value`; bits in groups not selected retain their previous latch value
    /// and their decay timer is left to keep counting down.
    const fn refresh_open_bus(&mut self, value: u8, group_mask: u8) {
        let mut i = 0;
        while i < 3 {
            if (group_mask >> i) & 1 == 1 {
                let m = Self::OPEN_BUS_GROUP_MASKS[i];
                self.open_bus = (self.open_bus & !m) | (value & m);
                self.open_bus_decay[i] = self.open_bus_decay_reload;
            }
            i += 1;
        }
    }

    /// Refresh **all** bit groups of the open-bus latch — used by writes and
    /// any read that drives all 8 bits (e.g. $2004 OAMDATA, $2007 non-palette
    /// PPUDATA).
    const fn touch_open_bus(&mut self, value: u8) {
        self.refresh_open_bus(value, 0b111);
    }

    /// Number of PPU dots between a `$2002` read's start (M2 high, when the
    /// VBL flag is latched) and its end (M2 low, when the *unlatched*
    /// sprite-0-hit / overflow flags are sampled). On a revision-G 2A03 M2's
    /// 15/24 duty cycle puts read-end ~1.875 PPU dots after read-start; we
    /// round to the nearest whole dot for the lockstep computed sample. This
    /// is the empirically-tuned knob for the `$2002 flag timing` test.
    ///
    /// Tuned to **1**: with the test's reads spaced 1 PPU dot apart, a 1-dot
    /// window yields the primary answer key `$E0,$E0,$80,$00` (read 3 = `$80`:
    /// VBL latched set, sprite flags read 0). A 2-dot window also passes Test 1
    /// (via the alt key `$E0,$80,$80,$00`) but masks one extra read position,
    /// which regresses `$2004 Stress` (whose `$2002` sync read lands there).
    const STATUS_READ_END_DOTS: u16 = 1;

    /// True when advancing `dots` PPU dots from the current `(scanline, dot)`
    /// reaches or passes the pre-render dot-1 flag-clear, where the
    /// sprite-0-hit and overflow flags are cleared. Used by the `$2002`
    /// two-point read model to sample bits 6/5 as-of read-end. Forward
    /// distance only: a position already at/after this frame's clear is *not*
    /// "imminent" (its flags are already cleared in the status register, and
    /// the full-frame wrap distance never satisfies the small `dots` bound).
    fn sprite_flags_clear_imminent(&self, dots: u16) -> bool {
        const DOTS_PER_LINE: i32 = 341;
        let lines = i32::from(self.region.prerender_line()) + 1;
        let frame_dots = lines * DOTS_PER_LINE;
        let target = i32::from(self.region.prerender_line()) * DOTS_PER_LINE + 1;
        let cur = i32::from(self.scanline) * DOTS_PER_LINE + i32::from(self.dot);
        let until = (target - cur).rem_euclid(frame_dots);
        until > 0 && until <= i32::from(dots)
    }

    /// v3.8.0 (`T-HOMEBREW-HAZARDS`) — the bits of a CPU read of register `reg`
    /// that the PPU does not drive, so they hold what was last on its data bus
    /// (nesdev wiki, "Open bus behavior", PPU open bus). Read-only.
    ///
    /// This is the map of what [`Self::cpu_read_register`] does, arm for arm: a
    /// bit it takes from the latch is undriven and no other is. `$2004` has
    /// none on any PPU, because that read returns OAM on all of them; what the
    /// PPUs that cannot read it return is not documented (AO-11).
    #[cfg(feature = "debug-hooks")]
    #[must_use]
    pub const fn undriven_read_bits(&self, reg: u8) -> u8 {
        match self.map_register(reg) {
            0 | 1 | 3 | 5 | 6 => 0xFF,
            // A 2C05 drives the low bits with its identifier.
            2 if !self.is_2c05 => 0x1F,
            // Only where the palette can be read. Elsewhere the whole read
            // buffer comes back.
            7 if self.v & 0x3F00 == 0x3F00 && self.active_palette.palette_ram_is_readable() => 0xC0,
            _ => 0,
        }
    }

    /// The `$2007` read buffer as it stands.
    #[must_use]
    pub const fn ppudata_buffer(&self) -> u8 {
        self.data_buffer
    }

    /// CPU register read at `$2000-$3FFF` (only the low 3 bits matter).
    pub fn cpu_read_register<B: PpuBus>(&mut self, reg: u8, bus: &mut B) -> u8 {
        self.cpu_read_register_held(reg, None, bus)
    }

    /// [`Self::cpu_read_register`], for a `$2007` read in the CPU cycle right
    /// after another one.
    ///
    /// `held` is what the read buffer held for that earlier read. The PPU's own
    /// memory read for it is not done yet, so outside rendering this read
    /// returns the same byte again; the address moves and the buffer is
    /// refilled as ever, so one byte is lost. Source: `double_2007_read.s` of
    /// blargg's `dmc_dma_during_read4` ("22 44 55 66 77"). A palette read
    /// bypasses the buffer, and one during rendering has its own delay.
    #[allow(clippy::too_many_lines)]
    pub fn cpu_read_register_held<B: PpuBus>(
        &mut self,
        reg: u8,
        held: Option<u8>,
        bus: &mut B,
    ) -> u8 {
        // 2C05 swaps $2000<->$2001 (no-op on every other PPU).
        match self.map_register(reg) {
            // $2000 / $2001 / $2003 / $2005 / $2006 are write-only; reads
            // return open-bus.
            0 | 1 | 3 | 5 | 6 => self.open_bus,
            2 => {
                // $2002 PPUSTATUS. High 3 bits are real; low 5 are open-bus.
                // `v` is the value as-of read-start (M2 high); it both feeds the
                // open-bus I/O-latch refresh below and is the base for the
                // CPU-visible return value. The Tier-1.1 read-end sample (below)
                // is applied ONLY to the returned byte, NOT to the open-bus
                // refresh — keeping the decay model byte-identical so real games
                // that read open bus after a `$2002` read are unaffected.
                // On a 2C05 the low 5 bits return the PPU identifier (copy
                // protection) instead of PPU open bus; on every other PPU they
                // are the open-bus latch (byte-identical to the legacy path).
                let low5 = if self.is_2c05 {
                    self.id_2c05 & 0x1F
                } else {
                    self.open_bus & 0x1F
                };
                let v = (self.status.bits() & 0xE0) | low5;
                // Clear VBL and the w toggle as a side effect.
                self.status.remove(PpuStatus::VBLANK);
                self.w = false;
                // R2 (master-clock R1 substrate): a $2002 read drops the /NMI
                // line UNCONDITIONALLY (Mesen2 `UpdateStatusFlag:588`
                // `ClearNmiFlag()`; TetaNES `read_status: nmi_pending=false`).
                // Correct under R1's on-time access (the read lands at the
                // access's exact dot); the CPU's φ2 edge detector sees the
                // level fall on the same access.
                {
                    self.nmi_line = false;
                }
                // Race: reading PPUSTATUS at exactly the cycle VBL would
                // have been set suppresses VBL + NMI for that frame. We
                // approximate the race window as scanline 241 dot 0 (the
                // dot before set) and dot 1 (the set dot).
                //
                // Session-18 / C1 attempt 16 (PPU-axis) investigated
                // tightening the predicate from `dot <= 1` to `dot == 0`
                // (matching Mesen2's `Core/NES/NesPpu.cpp::
                // UpdateStatusFlag()` `_cycle == 0` strict 1-dot window
                // and the nesdev wiki spec) but ROLLED IT BACK because
                // it did NOT flip the failing `cpu_interrupts_v2/{2,3,5}`
                // tests. The empirical oracle in
                // `ppu::tests::vbl_race_window_2002_read_sweep` (added
                // in Session-18) shows the predicate change cleanly
                // narrows the window AT the unit-test layer, but the
                // load-bearing axis at the integration-test layer is the
                // CPU-vs-PPU per-cycle access interleaving — a deeper
                // architectural surface that the Session-13 cold-boot
                // alignment closed at the FRAME-anchor level but NOT at
                // the INTRA-CYCLE phase level. See
                // `docs/audit/session-18-c1-attempt16-ppu-axis-rollback-2026-05-22.md`
                // and ADR-0002 §"Decision update (2026-05-22, Session-18)".
                // C1 attempt 18 (coordinated with the CPU-side φ1/φ2
                // split): when the access-reorder feature is enabled,
                // narrow the suppression window from `dot <= 1` to
                // `dot == 0` per Mesen2 line 590 + nesdev wiki spec.
                // The CPU-side shift puts our BIT $2002 reads at dot 1
                // (post-φ1-tick) instead of dot 0, and the dot-1 read
                // should NOT trigger suppression (it sees the
                // just-set VBL).  Both changes together close the
                // `cpu_interrupts_v2/{2,3,5}` sync_vbl divergence
                // documented in Session-17/18 audits.
                // R2 (mc-r1-substrate) narrows the race window to `dot == 0`
                // (Mesen2 `:590`) — on the on-time substrate a dot-1 read is a
                // normal post-set read; only dot-0 (one PPU clock before VBL
                // set) arms suppression.
                let in_race_window =
                    self.scanline == self.region.vblank_start_line() && self.dot == 0;
                if in_race_window {
                    self.suppress_vbl_this_frame = true;
                    // If NMI was already raised on dot 1 this same cycle,
                    // pull it back down too.
                    self.nmi_line = false;
                }
                // Reading PPUSTATUS only refreshes the upper 3 bits of the
                // open-bus latch (the bits sourced from the status register);
                // the lower 5 bits retain both their previous value AND their
                // decay timer.  See nesdev wiki "PPU registers" §"Open bus",
                // `cpu_dummy_writes_ppumem` test ROM (open_bus_read_test 2),
                // and `ppu_open_bus.nes` test 7
                // ("Reading $2002 shouldn't refresh low 5 bits of decay value").
                // Refresh groups 1 (bit 5) and 2 (bits 6-7) only.
                // Uses the read-start value `v` (the Tier-1.1 read-end mask is
                // applied to the return value only, below).
                self.refresh_open_bus(v, 0b110);
                // v2.0 Tier 1.1 — $2002 two-point intra-read flag sampling.
                // VBL (bit 7) is latched at read-start (M2 high) = the current
                // dot, already captured in `v`. The sprite-0 (bit 6) and
                // overflow (bit 5) flags are NOT latched; the CPU samples them
                // at read-end (M2 low), ~1.875 PPU dots later. A read straddling
                // the pre-render dot-1 flag-clear therefore returns VBL still set
                // while the sprite flags already read 0 — the AccuracyCoin
                // `$2002 flag timing` answer key `$E0,$E0,$80,$00`. Mask bits 6/5
                // on the returned byte when read-end lands at/after the clear
                // (TriCNES `EmulateUntilEndOfRead`). Returned-value-only so the
                // open-bus latch stays byte-identical for real games.
                if self.sprite_flags_clear_imminent(Self::STATUS_READ_END_DOTS) {
                    return v & !0x60;
                }
                v
            }
            4 => {
                // $2004 OAMDATA. Returns OAM[OAMADDR] without auto-increment.
                // Sprite attribute bytes (every 4th byte starting at offset 2)
                // have bits 2-4 unimplemented in OAM and always read as 0,
                // even though writes can store them.  See nesdev wiki "PPU
                // OAM" → "Byte 2 (attributes)".
                //
                // v2.0 Tier 1.2: while the screen is being drawn on a visible
                // scanline, $2004 returns the value the PPU is currently using
                // for sprite evaluation / loading (the OAM data bus), NOT
                // OAM[OAMADDR]. The isolated `ppu-oam-data-bus` model
                // (`oam_data_bus_read`) reproduces this per AccuracyCoin
                // `$2004 Stress`; see Mesen2 `NesPpu.cpp:298-313/361-380`.
                {
                    if self.oam_data_bus_is_live() {
                        let v = self.oam_data_bus_read();
                        self.touch_open_bus(v);
                        return v;
                    }
                }
                // v2.1.4 F2.3 — OAM-decay read hook (no-op at the default): a
                // non-rendering `$2004` read refreshes the row, or returns the
                // decayed pattern if it has gone stale. Must run before the read.
                self.oam_decay_on_read(self.oam_addr);
                let mut v = self.oam[self.oam_addr as usize];
                if (self.oam_addr & 0x03) == 0x02 {
                    v &= 0xE3;
                }
                // Per nesdev wiki "PPU registers" §$2004 + AccuracyCoin
                // "Address $2004 behavior" sub-tests 4 + 9: during dots
                // 1-64 of every rendered scanline (the secondary-OAM
                // clear phase) AND during dots 257-320 (the sprite-tile-
                // loading interval — also when the secondary-OAM bytes
                // are being read out to the shift registers), $2004
                // reads return $FF.
                //
                // (When `ppu-oam-data-bus` is on, the rendering case returns
                // above; this fallback covers the flag-off build + the
                // non-rendering paths.)
                if self.is_render_scanline()
                    && self.mask.rendering_enabled()
                    && ((1..=64).contains(&self.dot) || (257..=320).contains(&self.dot))
                {
                    v = 0xFF;
                }
                self.touch_open_bus(v);
                v
            }
            7 => {
                // Diagnostic: log where each $2007 read lands (scanline/dot/mask).
                if (4400..6200).contains(&self.frame)
                    && read2007_diag::ON.load(core::sync::atomic::Ordering::Relaxed)
                {
                    use core::sync::atomic::Ordering::Relaxed;
                    let i = read2007_diag::IDX.fetch_add(1, Relaxed) as usize;
                    if i < 1024 {
                        #[allow(clippy::cast_sign_loss)]
                        let sl = ((i32::from(self.scanline) + 1) as u32) & 0x1FF;
                        let packed = (sl << 18)
                            | ((u32::from(self.dot) & 0x1FFF) << 5)
                            | (u32::from(self.mask.rendering_enabled()) << 1)
                            | u32::from(self.is_render_scanline());
                        read2007_diag::LOG[i].store(packed, Relaxed);
                    }
                }
                // $2007 PPUDATA. Buffered for $0000-$3EFF; palette reads
                // bypass the buffer but still update it with the underlying
                // nametable mirror, on the PPUs that have them.
                let addr = self.v & 0x3FFF;
                // v3.8.0 (AO-11): on a PPU that cannot read palette RAM "this
                // memory range behaves the same as the rest of PPU memory"
                // (nesdev `PPU_registers`): the buffer comes back, and takes
                // the nametable byte underneath.
                let is_palette = addr >= 0x3F00 && self.active_palette.palette_ram_is_readable();
                // W2: set when THIS read arms the PPUDATA SM countdown with the
                // defer-v-inc sub-knob on — the v-glitch increment then happens
                // at the TStep (the countdown landing dot), not here.
                let mut defer_v_inc = false;
                let result = if is_palette {
                    // Palette read: high 2 bits = open bus.
                    let palette = self.read_palette(addr);
                    let v_with_open_bus = (palette & 0x3F) | (self.open_bus & 0xC0);
                    // Buffer gets the underlying nametable byte (from CIRAM).
                    self.data_buffer = self.read_vram(bus, addr & 0x2FFF);
                    v_with_open_bus
                } else {
                    let mut r = self.data_buffer;
                    // During rendering the buffer is NOT loaded from a read at
                    // `v`. TriCNES (`Emulator.cs` `PPU_DATA_StateMachine` +
                    // the `$2007` CPU read): the read-END arms a latch cascade
                    // and the actual `PPU_ReadBuffer` reload happens ~4 dots
                    // later, latching the value the BG/sprite FETCH cadence
                    // drove on the VRAM bus at the LANDING dot (the fetch has
                    // bus priority). Modeled as a PPU-dot countdown consumed
                    // in `Ppu::tick`; the returned value stays the OLD buffer
                    // (the priming-read contract). Delay 0 = immediate latch
                    // of the current bus value.
                    //
                    // `addr` plays no part here, so a `$3F00-$3FFF` read of a
                    // PPU that cannot read palette RAM needs no mask: the
                    // buffer takes what the PPU's own fetch drove on the bus.
                    if self.mask.rendering_enabled() && self.is_render_scanline() {
                        octal_trace::push(
                            octal_trace::K_R2007,
                            self.frame,
                            self.scanline,
                            self.dot,
                            u32::from(self.v & 0x3FFF),
                        );
                        let n = read2007_diag::RENDER_BUFFER_DOT_DELAY
                            .load(core::sync::atomic::Ordering::Relaxed)
                            as u8;
                        if n == 0 {
                            self.data_buffer = self.render_data_bus;
                        } else {
                            self.ppudata_sm_countdown = n;
                            // TriCNES `PPU_DATA_StateMachine_Half`: the TStep
                            // (v-glitch increment) fires at the SAME dot as the
                            // PD_RB buffer reload, AFTER it — so the fetches in
                            // the read-to-reload window still use the OLD `v`.
                            if read2007_diag::RENDER_BUFFER_DEFER_V_INC
                                .load(core::sync::atomic::Ordering::Relaxed)
                                != 0
                            {
                                self.ppudata_v_inc_pending = true;
                                defer_v_inc = true;
                            }
                        }
                    } else {
                        // `$3F00-$3FFF` gets here only on a PPU that cannot
                        // read palette RAM; memory there mirrors `$2F00`.
                        let addr = if addr >= 0x3F00 { addr & 0x2FFF } else { addr };
                        self.data_buffer = self.read_vram(bus, addr);
                        r = held.unwrap_or(r);
                    }
                    r
                };
                // Per nesdev "PPU rendering"
                // (https://www.nesdev.org/wiki/PPU_scrolling#$2007_reads_and_writes_during_rendering):
                // "Reading or writing PPUDATA during rendering (on the
                // pre-render line and the visible lines 0-239, only when
                // rendering is enabled) does not increment the address
                // normally, but instead increments both coarse X scroll
                // and Y scroll simultaneously, with normal wrapping."
                // This is the canonical "$2007 read w/ rendering" quirk
                // that AccuracyCoin's `PPU Behavior :: $2007 read w/
                // rendering` Test 2 brackets.
                //
                // W2 (`mc-ppu-2007-render-buffer` + defer-v-inc sub-knob): when
                // this read armed the PPUDATA SM countdown, the increment is
                // performed at the TStep (the countdown landing dot in
                // `Ppu::tick`) instead of here.
                let apply_inc_now = !defer_v_inc;
                if apply_inc_now {
                    if self.mask.rendering_enabled() && self.is_render_scanline() {
                        self.inc_hori_v();
                        self.inc_vert_v();
                    } else {
                        let inc = if self.ctrl.contains(PpuCtrl::VRAM_INCREMENT_32) {
                            32
                        } else {
                            1
                        };
                        self.v = self.v.wrapping_add(inc) & 0x7FFF;
                    }
                }
                // A12 transition can occur here.
                self.observe_a12(bus);
                if is_palette {
                    // Palette reads only refresh bits 0-5 of the decay model
                    // (palette is 6-bit); bits 6-7 retain their previous
                    // value AND timer.  Required by `ppu_open_bus.nes` test 9.
                    self.refresh_open_bus(result, 0b011);
                } else {
                    self.touch_open_bus(result);
                }
                result
            }
            _ => unreachable!(),
        }
    }

    /// CPU register write.
    // Large by nature: an 8-way `$2000-$2007` register-dispatch match, each arm
    // carrying its own hardware-quirk handling (the v2.0.2 octal-latch `$2006`
    // hook nudged it past the 100-line lint threshold).
    #[allow(clippy::too_many_lines)]
    pub fn cpu_write_register<B: PpuBus>(&mut self, reg: u8, value: u8, bus: &mut B) {
        // Open-bus latch always picks up the written value.
        self.touch_open_bus(value);
        // 2C05 swaps $2000<->$2001 (no-op on every other PPU).
        match self.map_register(reg) {
            0 => {
                // $2000 PPUCTRL.
                if self.post_reset_mask_remaining > 0 {
                    return;
                }
                let prev_nmi_enable = self.ctrl.contains(PpuCtrl::NMI_ENABLE);
                self.ctrl = PpuCtrl::from_bits_truncate(value);
                // t bits 11-10 = nametable bits 1-0.
                self.t = (self.t & 0xF3FF) | ((u16::from(value) & 0x03) << 10);
                // NMI bit 0->1 transition while VBL set asserts NMI immediately.
                let new_nmi_enable = self.ctrl.contains(PpuCtrl::NMI_ENABLE);
                if !prev_nmi_enable && new_nmi_enable && self.status.contains(PpuStatus::VBLANK) {
                    self.nmi_line = true;
                }
                if !new_nmi_enable {
                    // Disabling NMI lowers the line.
                    self.nmi_line = false;
                }
            }
            1 => {
                // $2001 PPUMASK.
                if self.post_reset_mask_remaining > 0 {
                    return;
                }
                let was_rendering = self.mask.rendering_enabled();
                self.mask = PpuMask::from_bits_truncate(value);
                self.update_emph_offset();
                self.arm_oam_corruption_disable(was_rendering);
                // v2.0 Phase 6 (mc-ppu-subpos): arm the analog `$2001` BG-reload
                // delay. `self.mask` (and so the sprite-eval / shift / pixel
                // path) updates IMMEDIATELY — only the BG shift-register RELOAD
                // is gated on a value delayed `MASK_WRITE_DELAY` dots behind the
                // mask (TriCNES gates `PPU_Render_ShiftRegistersAndBitPlanes` ->
                // the reload on `PPU_Mask_Show*_Delayed`, while the per-half-dot
                // SHIFT runs on the IMMEDIATE mask). On a render re-enable edge
                // the shifter therefore advances for several dots (injecting the
                // serial-in '1') BEFORE the reload resumes — so one reload is
                // SKIPPED and the accumulated '1's reach the output (BG Serial
                // In) WITHOUT perturbing the sprite path (Stale Sprite Shift
                // Regs) or normal rendering (the reload value latched between
                // toggles equals the live mask -> byte-identical).
                // Freeze the BG-reload gate at its prior value for the analog
                // write-delay window; `tick` re-syncs it to the live mask once
                // the countdown settles.
                {
                    self.mask_write_delay =
                        MASK_WRITE_DELAY.load(core::sync::atomic::Ordering::Relaxed);
                }
            }
            2 => {
                // $2002 is read-only; writes only update the open-bus latch
                // (already done above) and otherwise have no effect.
            }
            3 => {
                // $2003 OAMADDR.
                self.oam_addr = value;
                // v2.1.7 P5 — OAMADDR ($2003) write-during-rendering OAM
                // corruption, modeled only on the earlier `Rp2c02G` revision
                // (default `Rp2c02H` skips this entirely → byte-identical). On
                // real "rev E+" 2C02 silicon, writing $2003 while rendering is
                // active corrupts one OAM "row"; RustyNES arms the shared
                // `CorruptOAM` row-copy (see `process_oam_corruption`) targeting
                // the row the write's high bits select, committed on the next
                // rendered dot. The `!oam_corruption_pending` guard defers to an
                // already-armed corruption (e.g. the rendering-disable model) so
                // the two sources never race. See `docs/ppu-2c02.md` (§OAMADDR
                // corruption) and `docs/accuracy-ledger.md` for the honesty note.
                //
                // v3.7.4 wave 3D (AO-9): a 2C02 bug only. `PPU_registers`
                // ("OAMADDR precautions"): "in the 2C03, 2C04, 2C05, and
                // 2C07, OAMADDR works as intended", and "On the Dendy, the
                // latter bug is required for 2C02 compatibility". So the PAL
                // 2C07 never arms it, whatever revision is selected; NTSC and
                // Dendy keep the opt-in model. (The RGB 2C03/2C04/2C05 are
                // NTSC-timed here and are not a separate `PpuRegion`; the
                // opt-in stays theirs to choose.)
                if self.die_revision.models_oamaddr_corruption()
                    && !matches!(self.region, PpuRegion::Pal)
                    && self.mask.rendering_enabled()
                    && self.is_render_scanline()
                    && !self.oam_corruption_pending
                {
                    self.oam_corruption_pending = true;
                    self.oam_corruption_index = (value >> 3) & 0x1F;
                }
            }
            4 => {
                // $2004 OAMDATA write. Per nesdev §PPU OAM:
                //
                // - Outside rendering (or rendering disabled): write the
                //   value to OAM[OAMADDR] and increment OAMADDR by 1.
                // - During rendering (visible / pre-render scanline with
                //   rendering enabled): the write is BLOCKED (real chip
                //   does a glitchy "OAM read" instead, value discarded),
                //   but OAMADDR is still incremented by **4** (NOT 1) —
                //   the silicon's OAMADDR-bump-on-rendering-write quirk
                //   that AccuracyCoin's `Sprite Evaluation :: Misaligned
                //   OAM behavior` test (T-60-002, 2026-05-17) brackets.
                //
                // Pre-fix our impl always incremented by 1; matches the
                // outside-rendering path but is wrong during rendering.
                if self.mask.rendering_enabled() && self.is_render_scanline() {
                    // During-rendering quirk: OAMADDR += 4, then mask
                    // with $FC (clear bottom 2 bits — re-align to a
                    // 4-byte sprite boundary). Required for
                    // AccuracyCoin's "Address $2004 behavior" sub-test
                    // A which writes $2004 with OAMADDR=1 during
                    // rendering, then expects subsequent reads at
                    // OAMADDR=4 (= (1+4) & $FC) to read OAM[4].
                    self.oam_addr = self.oam_addr.wrapping_add(4) & 0xFC;
                } else if self.pal_oam_refresh_line() {
                    // v3.7.4 wave 3D (AO-6): inside the 2C07's forced-refresh
                    // window "OAM cannot be written" (`PPU_registers`,
                    // OAMDMA), so the byte is dropped. What the blocked write
                    // does to OAMADDR is not documented; it keeps the normal
                    // +1 (the refresh's own steps are in `tick`).
                    self.oam_addr = self.oam_addr.wrapping_add(1);
                } else {
                    self.oam[self.oam_addr as usize] = value;
                    // v2.3.2 "Lucid" — attribute only the branch that actually
                    // stores. The during-rendering branch above is BLOCKED by the
                    // hardware quirk, so recording it would attribute a byte to an
                    // instruction that demonstrably did not write it.
                    #[cfg(feature = "debug-hooks")]
                    if let Some(attrib) = self.write_attrib.as_mut() {
                        attrib.record_oam(self.oam_addr, self.attrib_pc, self.attrib_cycle, value);
                    }
                    // v2.1.4 F2.3 — OAM-decay write hook (no-op at the default):
                    // a direct `$2004` write refreshes the written row.
                    self.oam_decay_on_write(self.oam_addr);
                    self.oam_addr = self.oam_addr.wrapping_add(1);
                }
            }
            5 => {
                // $2005 PPUSCROLL.
                if self.post_reset_mask_remaining > 0 {
                    return;
                }
                if self.w {
                    // Second write — Y scroll.
                    self.t = (self.t & 0x8C1F)
                        | ((u16::from(value) & 0xF8) << 2)
                        | ((u16::from(value) & 0x07) << 12);
                    self.w = false;
                } else {
                    // First write — X scroll.
                    self.t = (self.t & 0xFFE0) | (u16::from(value) >> 3);
                    self.x = value & 0x07;
                    self.w = true;
                }
            }
            6 => {
                // $2006 PPUADDR.
                if self.post_reset_mask_remaining > 0 {
                    return;
                }
                if self.w {
                    // Second write — low byte; copy t to v.
                    self.t = (self.t & 0xFF00) | u16::from(value);
                    // v2.0.3 (ADR 0030, Option 1) — "Hybrid Addresses" the natural
                    // way. During rendering, a `$2006` second write does NOT copy
                    // `t -> v` immediately; it stages the delayed-`CopyV` countdown
                    // (`TriCNES` `PPU_Update2006Delay`). The `v = t` happens when
                    // the countdown lands (`Self::tick`), by which point the fetch cadence has advanced
                    // coarse-X and the per-group phase-0 nametable ALE has NATURALLY
                    // loaded `octal_latch` with the one-tile-ahead NT-low (`$19`),
                    // so the landing read splices `$2F00 | $19 = $2F19` with no
                    // reconstruction. Outside rendering the copy is immediate (the
                    // delay is unobservable there and would only risk shifting
                    // tightly-timed non-render code), so non-render behavior is
                    // unchanged.
                    let deferred_copy_v = self.mask.rendering_enabled()
                        && self.is_render_scanline()
                        // Only within the active BG-fetch window (visible dots
                        // 1..=256 + the dots-321..=336 prefetch). The "Hybrid
                        // Addresses" corruption can ONLY manifest when a background
                        // fetch is in flight to consume the stale octal latch; a
                        // `$2006` write during the sprite/HBlank interval
                        // (257..=320) has no BG-fetch consumer, so deferring `v = t`
                        // there would serve no accuracy purpose and only risk
                        // shifting the many commercial mid-frame scroll splits
                        // (SMB3's status-bar `$2006`/`$2005`, MMC5 titles) that
                        // write during HBlank. Narrowing to the fetch window keeps
                        // the delayed-`CopyV` surgical to the modeled artifact.
                        && ((1..=256).contains(&self.dot) || (321..=336).contains(&self.dot))
                        && {
                            // Alignment-dependent delay (TriCNES uses 4 for three of
                            // four CPU/PPU phases, 5 for one). The `$2006` write is
                            // applied at the START of a CPU cycle in RustyNES's
                            // lockstep bus (before that cycle's 3 PPU ticks); the
                            // corrupted NT read is the phase-1 dot of the fetch group
                            // one coarse-X past the write. Empirically calibrated
                            // against the TriCNES per-dot trace (see the campaign
                            // plan); the AccuracyCoin test also retries across
                            // frames/alignments so at least one alignment lands.
                            self.copy_v_delay = COPY_V_DELAY;
                            octal_trace::push(
                                octal_trace::K_W2006,
                                self.frame,
                                self.scanline,
                                self.dot,
                                u32::from(self.t & 0x3FFF),
                            );
                            true
                        };
                    if !deferred_copy_v {
                        self.v = self.t;
                        // PPUADDR write can flip A12.
                        self.observe_a12(bus);
                    }
                    self.w = false;
                } else {
                    // First write — high byte (clears bit 14 of t).
                    self.t = (self.t & 0x00FF) | ((u16::from(value) & 0x3F) << 8);
                    self.w = true;
                }
            }
            7 => {
                // $2007 PPUDATA write. Same rendering quirk as the
                // read path (see `cpu_read_register` case 7 docstring):
                // writes during rendering increment both coarse-X and
                // Y scroll instead of the normal `inc` value.
                let addr = self.v & 0x3FFF;
                if addr >= 0x3F00 {
                    self.write_palette(addr, value);
                } else {
                    self.write_vram(bus, addr, value);
                }
                if self.mask.rendering_enabled() && self.is_render_scanline() {
                    self.inc_hori_v();
                    self.inc_vert_v();
                } else {
                    let inc = if self.ctrl.contains(PpuCtrl::VRAM_INCREMENT_32) {
                        32
                    } else {
                        1
                    };
                    self.v = self.v.wrapping_add(inc) & 0x7FFF;
                }
                self.observe_a12(bus);
            }
            _ => unreachable!(),
        }
    }

    /// Address-bus A12 = `v` bit 12 during `$0000-$3FFF` accesses. Notify the
    /// mapper on every transition.  Also called by `observe_a12_addr` for
    /// the actual pattern fetch addresses (background and sprite fetches
    /// directly read CHR via the address bus, not via `v`).
    fn observe_a12<B: PpuBus>(&mut self, bus: &mut B) {
        let level = (self.v & 0x1000) != 0;
        if level != self.last_a12_level {
            bus.notify_a12(level);
            self.last_a12_level = level;
        }
    }

    /// Report a background fetch group's A12 level where the `NESdev` MMC3
    /// page puts it: the pattern fetches' high level at group phase 3 (dot
    /// 324 for the next line's first prefetched tile, dot 4 for a line's own
    /// first group), one dot before the pattern-low fetch's ALE dot, and the
    /// return to the nametable fetch's low level at phase 7.
    ///
    /// The page: "if the BG uses `$1000`, and the sprites use `$0000`, the
    /// IRQ counter should decrement on PPU cycle 324 of the previous
    /// scanline", and for the opposite arrangement "on PPU cycle 260". The
    /// sprite path already reported at that convention (its rises land at
    /// 260, 268, ... 316). The background reported at its READ dots (phase
    /// 5 for the pattern, phase 1 for the nametable), two dots later than
    /// the page, so a rise that landed on the first dot of a CPU cycle's
    /// catch-up was seen by an MMC3 a cycle late. blargg `4-scanline_timing`
    /// failed at sub-test 9 ("Scanline 0 IRQ should occur sooner when
    /// `$2000=$10`") on exactly that case; with this it fails at 12, the
    /// sub-test the `MiSTer` DUT fails (T-MMC3-BG-A12).
    ///
    /// The read halves still report their own addresses, and with the level
    /// already set those reports change nothing. Only the level the mapper
    /// sees, and when, moves: with the background at `$0000` (almost every
    /// MMC3 game) both reports here are low and nothing changes.
    fn observe_bg_a12_lead<B: PpuBus>(&mut self, bus: &mut B, phase: u16) {
        match phase {
            3 => {
                let bg_table = u16::from(self.ctrl.contains(PpuCtrl::BG_PATTERN_HIGH)) << 12;
                self.observe_a12_addr(bus, bg_table);
            }
            7 => self.observe_a12_addr(bus, 0x2000),
            _ => {}
        }
    }

    /// Notify the mapper of an A12 transition implied by an explicit
    /// pattern-table fetch address (BG / sprite fetches that bypass `v`).
    fn observe_a12_addr<B: PpuBus>(&mut self, bus: &mut B, addr: u16) {
        let level = (addr & 0x1000) != 0;
        if level != self.last_a12_level {
            bus.notify_a12(level);
            self.last_a12_level = level;
        }
    }

    /// Read from PPU memory `$0000-$3EFF` honoring CIRAM ownership: CHR
    /// (`$0000-$1FFF`) goes to the bus/mapper; nametable (`$2000-$3EFF`)
    /// reads come from the PPU-owned CIRAM through the mapper-supplied
    /// mirroring map.
    ///
    /// The bus is consulted via `peek_nametable` first; mappers like MMC5
    /// in fill mode or ExRAM-as-nametable mode synthesize the byte
    /// directly. Only when the bus declines (`None`) do we hit CIRAM.
    // `&mut self` is required under `mc-ppu-2007-render-buffer` (it latches
    // `self.render_data_bus` below); clippy's needless-pass-by-ref-mut only fires
    // on the default build where that cfg is off, so allow it here.
    fn read_vram<B: PpuBus>(&mut self, bus: &mut B, addr: u16) -> u8 {
        // v2.9.7 — every read drives its address onto the PPU bus, so every
        // read reports its A12 level. Before v2.9.7 only pattern fetches and
        // `v` did, so the garbage nametable reads of the sprite window never
        // pulled A12 low, and the eight A12 pulses of each rendered line
        // reached the mapper as one. MMC3's filter ignores the short lows, so
        // it never showed there. Boards that count raw edges were starved
        // eightfold: Acclaim's MC-ACC (a divide-by-8 on every edge) and
        // mapper 91 submapper 0 ("64 unfiltered rises"). Pinned by
        // `a12_reports_the_hardware_stream_and_an_mmc3_filter_still_sees_241`.
        // `observe_a12_addr` calls the bus only on a change of level.
        self.observe_a12_addr(bus, addr & 0x3FFF);
        self.read_vram_unobserved(bus, addr)
    }

    /// [`Self::read_vram`] without the A12 report: the read itself, for the
    /// one caller whose A12 edge would land in the wrong order (the sprite
    /// window's second garbage nametable read; see `tick_sprite_fetch_read`).
    #[allow(clippy::needless_pass_by_ref_mut)]
    fn read_vram_unobserved<B: PpuBus>(&mut self, bus: &mut B, addr: u16) -> u8 {
        let a = addr & 0x3FFF;
        // Every PPU bus read but the sprites' pattern fetches passes through here
        // -- background patterns, nametable and attribute fetches, and `$2007`.
        // Capturing at the choke point rather than at each call site means that
        // a fetch added later cannot forget to record itself. `fetch_sprite_tile`
        // asks the mapper directly, so its 16 reads a line are not in the trace
        // (`docs/ppu-2c02.md`, "Fetch-address trace").
        #[cfg(feature = "ppu-fetch-trace")]
        if let Some(trace) = self.fetch_trace.as_mut() {
            trace.push(crate::fetch_trace::FetchRecord {
                frame: u32::try_from(self.frame).unwrap_or(u32::MAX),
                scanline: self.scanline,
                dot: self.dot,
                addr: a,
            });
        }
        // v3.5.0 — report the read to the cartridge before it is made. The
        // MMC5 detects scanlines from this stream (three consecutive reads of
        // one `$2xxx` address, then the next read; `nesdev_wiki/MMC5.xhtml`,
        // "Scanline Detection and Scanline IRQ"), and clears its in-frame
        // flag on its absence. The address is the one the PPU drives (before
        // any `$3xxx` fold), as the chip's address pins see it. Default
        // no-op; the core's adapter skips even the mapper dispatch for every
        // board that does not ask for it.
        bus.notify_ppu_read(a);
        let val = if a < 0x2000 {
            bus.ppu_read(a)
        } else {
            // Mirror $3000-$3EFF to $2000-$2EFF, unless the cartridge has RAM
            // there (v2.9.6: GTROM, UNROM 512 four-screen). Asked only for a
            // `$3xxx` address, which rendering never produces.
            let nt_addr = if a >= 0x3000 && !bus.nametable_unfolded() {
                a - 0x1000
            } else {
                a
            };
            if let Some(v) = bus.peek_nametable(nt_addr) {
                v
            } else {
                let off = bus.nametable_address(nt_addr) as usize;
                self.ciram[off & 0x07FF]
            }
        };
        // The VRAM data bus latches every read (the rendering fetches drive it);
        // a `$2007` read during rendering returns this, not a read at `v`.
        {
            self.render_data_bus = val;
        }
        // v2.0.3 (ADR 0030) — TriCNES `FetchPPU`: after the read the multiplexed
        // bus's low 8 bits hold the DATA (AD7-0). Crucially, `octal_latch` is NOT
        // refreshed here — it retains the ADDRESS low it was loaded with at ALE, so
        // a following `$2007`-read ALE-overlap freezes it on this stale data byte
        // (the "ALE + Read" corruption; the latch is managed by `ale_splice` /
        // `drive_bus`).
        val
    }

    /// W2 ($2007 Stress) — per-dot sprite-tile fetch read cadence (dots
    /// 257-320), feeding `render_data_bus` for the deferred `$2007` `PPUDATA`
    /// buffer reload. Per `AccuracyCoin` `$2007 Stress` (and `TriCNES`'s per-dot
    /// PPU), each 8-dot sprite slot does TWO nametable reads in a row (not
    /// NT+AT) then the sprite PT-lo / PT-hi. Both garbage NT reads use the
    /// (horizontally-reset) `v` address — the sprite-fetch interval does no
    /// coarse-X increment, so it is constant across all 8 slots. Reads land
    /// on the slot-local odd dots (1,3,5,7). The PT bytes come from the raw
    /// stash captured by `fetch_sprite_tile` (no fresh CHR read, so no new
    /// A12/mapper events); the NT reads go through `read_vram`, which latches
    /// `render_data_bus` itself.
    fn tick_sprite_fetch_read<B: PpuBus>(&mut self, bus: &mut B) {
        let local = (self.dot - 257) % 8;
        let slot = ((self.dot - 257) / 8) as usize;
        match local {
            1 | 3 => {
                // Slot 0's FIRST garbage NT read straddles the dot-257
                // copy-hori boundary: its ALE (dot 257) latched the OLD `v`
                // address (`ppudata_spr0_nt_addr`). Every later garbage NT
                // read uses the (horizontally reset) live `v`.
                let nt = if local == 1 && slot == 0 {
                    self.ppudata_spr0_nt_addr
                } else {
                    0x2000 | (self.v & 0x0FFF)
                };
                // `read_vram` latches `render_data_bus` with the value read.
                //
                // A12 (v2.9.7): on hardware the slot's two garbage reads hold
                // A12 low for dots 257-260 of the slot, and the pattern fetch
                // raises it at 261. Here the pattern fetch is collapsed into
                // `fetch_sprite_tile` at the slot's dot 260, the same dot as the
                // second garbage read (local 3), and runs BEFORE it. Reporting
                // that read's A12 would lower A12 again after the rise and leave
                // it low for eight dots instead of high, which lets an MMC3
                // filter count a second rise per slot (mmc3_test 2 "clocked 241
                // times" fails). So the first read (local 1) reports the fall,
                // the pattern fetch the rise, and the second read stays silent:
                // the same edges, one per slot, as the hardware.
                let _ = if local == 1 {
                    self.read_vram(bus, nt)
                } else {
                    self.read_vram_unobserved(bus, nt)
                };
            }
            5 if slot < 8 => self.render_data_bus = self.spr_fetch_lo_raw[slot],
            7 if slot < 8 => self.render_data_bus = self.spr_fetch_hi_raw[slot],
            _ => {}
        }
    }

    /// Write to PPU memory `$0000-$3EFF`. Mirrors [`Self::read_vram`].
    fn write_vram<B: PpuBus>(&mut self, bus: &mut B, addr: u16, value: u8) {
        let a = addr & 0x3FFF;
        if a < 0x2000 {
            bus.ppu_write(a, value);
        } else {
            let nt_addr = if a >= 0x3000 && !bus.nametable_unfolded() {
                a - 0x1000
            } else {
                a
            };
            // Give the mapper a chance to absorb the write (ExRAM
            // nametables, fill-mode drops, etc.). If declined, write CIRAM.
            if !bus.write_nametable(nt_addr, value) {
                let off = bus.nametable_address(nt_addr) as usize;
                self.ciram[off & 0x07FF] = value;
                // v2.3.2 "Lucid" — attribute the byte to the instruction that
                // stored it. Recorded here rather than at the CPU-write boundary
                // because only this site knows the resolved physical offset: the
                // caller wrote `$2007`, and `v` plus the mapper's mirroring is
                // what turned that into `off`.
                #[cfg(feature = "debug-hooks")]
                if let Some(attrib) = self.write_attrib.as_mut() {
                    attrib.record_ciram(off, self.attrib_pc, self.attrib_cycle, value);
                }
            }
        }
    }

    /// Read palette RAM. Mirrors:
    ///   $3F10/$14/$18/$1C → $3F00/$04/$08/$0C
    ///   anything past $3F1F mirrors back into the 32-byte window.
    const fn read_palette(&self, addr: u16) -> u8 {
        let idx = palette_index(addr);
        // Apply the greyscale mask if PPUMASK bit 0 is set.
        let raw = self.palette_ram[idx];
        if self.mask.contains(PpuMask::GREYSCALE) {
            raw & 0x30
        } else {
            raw
        }
    }

    // Const-promotable only when `debug-hooks` is off (the attribution branch
    // below dereferences a `Box`, which is not const). Allowing the lint keeps
    // ONE definition instead of two cfg'd copies of the same three lines.
    #[allow(clippy::missing_const_for_fn)]
    fn write_palette(&mut self, addr: u16, value: u8) {
        let idx = palette_index(addr);
        // Palette is 6-bit storage.
        self.palette_ram[idx] = value & 0x3F;
        // v2.3.2 "Lucid" — record the MASKED value, so the attribution matches
        // what a later read returns rather than what the CPU put on the bus.
        // `idx` is post-mirroring, so an attribution looked up through `$3F10`
        // and through `$3F00` resolves to the same record — correct, since they
        // are the same byte.
        #[cfg(feature = "debug-hooks")]
        if let Some(attrib) = self.write_attrib.as_mut() {
            attrib.record_palette(idx, self.attrib_pc, self.attrib_cycle, value & 0x3F);
        }
    }

    /// Re-point the rendering gate to the swept depth, and hand back the
    /// 1-dot-delayed value as it stood when the dot began.
    ///
    /// Called at the TOP of [`Self::tick`], before `rendering_gate` and every
    /// other consumer reads `rendering_enabled_delayed` this dot. Depth 1 is
    /// the shipped behaviour and leaves the field exactly as the tick-end
    /// assignment left it, so the default path is untouched by construction
    /// rather than by claim.
    ///
    /// The return value is the pipeline's stage N-1 and MUST be the value
    /// handed to [`Self::render_gate_end_dot`]: at depth >= 2 this function
    /// overwrites the field with stage N-2, so reading the field back at
    /// tick-end assigns `render_gate_prev2` to itself and the pipeline freezes
    /// at its power-on value instead of shifting. That is the defect found in
    /// review on #506 and the reason the shift is a named pair rather than two
    /// bare assignments a hundred lines apart.
    #[cfg(feature = "phi2-write-sweep")]
    const fn render_gate_begin_dot(&mut self, depth: u8) -> bool {
        let prev1 = self.rendering_enabled_delayed;
        match depth {
            0 => self.rendering_enabled_delayed = self.mask.rendering_enabled(),
            1 => {}
            _ => self.rendering_enabled_delayed = self.render_gate_prev2,
        }
        prev1
    }

    /// Shift stage N-1 into stage N-2. Called at the END of [`Self::tick`],
    /// beside the `rendering_enabled_delayed = rendering` that fills stage N-1,
    /// with the value [`Self::render_gate_begin_dot`] returned for this dot.
    #[cfg(feature = "phi2-write-sweep")]
    const fn render_gate_end_dot(&mut self, prev1: bool) {
        self.render_gate_prev2 = prev1;
    }

    /// Tick exactly one dot.
    pub fn tick<B: PpuBus>(&mut self, bus: &mut B) {
        // Advance the dot/scanline FSM first, then handle per-dot events at
        // the post-advance position.
        self.advance_dot();

        // === v2.1.8 A1 — specialized visible-scanline fast dot path ===
        //
        // The per-dot `tick` FSM below is the emulator's single hottest
        // function (`Ppu::tick` ~46% of a representative frame's self-time,
        // `docs/performance.md`). The overwhelming majority of its 89,342
        // per-frame invocations are visible-scanline BG-render dots whose
        // surrounding event/bookkeeping branches are all statically dead —
        // no scanline-241 VBL set, no pre-render clear, no OAM-corruption
        // edge, no PPUDATA state machine in flight, no `$2006` copy-V or
        // PPUMASK write delay pending, rendering stably enabled. This gate
        // detects that regime cheaply and dispatches to [`Self::tick_visible_render_fast`], which
        // runs the *identical* helper sequence with the dead branches pruned.
        //
        // BYTE-IDENTITY: the fast handler is byte-identical BY CONSTRUCTION —
        // it calls the same helpers (`tick_oam_corruption`,
        // `tick_sprite_eval_per_dot`, `tick_oam_bus`, `reload_bg_shift_regs`,
        // the `ale_drive_*` / `fetch_*` pair, `inc_hori_v`, `inc_vert_v`,
        // `emit_pixel`, `shift_bg`) in the same order the general path would
        // for a dot satisfying the guard, and executes NONE of the branches
        // the guard proves un-taken. The guard is conservative: any doubt
        // (delay counters non-zero, corruption armed, cache cold, rendering
        // toggling) falls through to the exact path below. Empirically pinned
        // bit-for-bit by the differential test
        // (`crates/rustynes-test-harness/tests/fast_dotloop_diff.rs`) and the
        // full AccuracyCoin / visual-regression / nestest oracle.
        //
        // Compiled out under `ppu-state-trace` (whose end-of-tick hook must
        // observe every dot); under that feature the knob is inert.
        // Guard-condition ORDER is tuned to fail fast (short-circuit) for the
        // common non-covered dots so the flag costs little when it does not
        // apply: the dot-range and rendering-enabled tests eliminate the
        // out-of-window and rendering-disabled dots first (a rendering-disabled
        // frame — e.g. the `flowing_palette` all-64-colour backdrop-override
        // demo — bails at `rendering_enabled()` before the more numerous
        // sub-dot-disturbance checks). AND is commutative, so the reorder is
        // byte-identity-neutral. NOTE: `cached_visible` is only meaningful once
        // the classification cache is warm, so `scanline == flags_cached_scanline`
        // MUST be tested before it.
        #[cfg(not(feature = "ppu-state-trace"))]
        if self.fast_dotloop
            && self.dot <= 256
            && self.dot >= 1
            // Rendering stably enabled: immediate == 1-dot-delayed == previous
            // dot's value, so `rendering`, `rendering_gate`, `bg_reload_render`
            // and the shift gate all collapse to `true` with no edge to model.
            && self.mask.rendering_enabled()
            && self.rendering_enabled_delayed
            // v2.6.18: the fast body performs its own dot-256 `inc_vert_v`,
            // which reads a TWO-dot rendering history, while every other
            // rendering term here proves only ONE -- `rendering_enabled_delayed`
            // and `prev_rendering_enabled` are both "rendering as of the
            // previous dot", assigned together. A mask that turned on at dot
            // 255 satisfies all of them at dot 256 with the two-dot view still
            // `false`, and the fast body would then increment where the general
            // path does not.
            //
            // HONESTY NOTE, so the next mutation pass does not re-investigate:
            // deleting this term is **NOT CAUGHT** by anything in this tree --
            // not `fast_dotloop_is_byte_identical_across_corpus`, not the
            // AccuracyCoin battery, and not
            // `fast_dotloop_is_byte_identical_when_an_enable_lands_beside_dot_256`,
            // which was written for exactly this and sweeps twelve power-on
            // alignments of the one ROM that writes `$2001` next to dot 256.
            // Writes land on CPU-cycle boundaries, so the reachable effect dots
            // are three apart, and no stimulus here lands one at 254->255.
            //
            // It is kept anyway, and that is not stubbornness: the term can only
            // make the fast path be taken LESS often, and the general path is
            // the reference, so its presence cannot cause a divergence while its
            // absence is a latent one waiting for a ROM that writes there.
            && self.rendering_enabled_delayed2
            && self.prev_rendering_enabled
            // Scanline classification cache warm (dot 0 of the line, taken on
            // the general path, warms it) AND this is a visible scanline.
            && self.scanline == self.flags_cached_scanline
            && self.cached_visible
            // No sub-dot disturbance in flight.
            && self.copy_v_delay == 0
            && self.mask_write_delay == 0
            && self.ppudata_sm_countdown == 0
            && !self.oam_corruption_pending
            && !self.oam_corruption_disabled
            && !self.oam_corruption_disabled_instant
            // Depth-2 sweep only; a no-op constant in the shipped build.
            && fast_dot_paths_valid()
        {
            #[cfg(feature = "ppu-fetch-trace")]
            {
                self.fast_path_hits = self.fast_path_hits.saturating_add(1);
            }
            self.tick_visible_render_fast(bus);
            return;
        }

        // === v2.2.3 P2 — specialized IDLE-LINE fast dot path ===
        //
        // A1 (above) covers visible dots 1..=256 — 61,440 of the 89,342 NTSC
        // dots, 68.8%. The remaining 31.2% still walk the whole general body.
        // The cheapest slice of that remainder to prove is the **idle line**:
        // the post-render line (240) plus every vblank line except the VBL-set
        // line 241, i.e. 20 of 262 lines / 6,820 dots per frame.
        //
        // On such a dot the general path below reduces, provably, to exactly
        // three assignments — every other branch is gated on `render_line`,
        // `visible`, `pre_render`, `scanline == vblank_start_line()`, or a
        // disturbance counter this guard requires to be zero:
        //
        //   * `bg_reload_render = mask.rendering_enabled()` (the
        //     `mask_write_delay == 0` arm),
        //   * `prev_rendering_enabled = rendering`,
        //   * `rendering_enabled_delayed = rendering`.
        //
        // `tick_idle_line_fast` performs precisely those, in that order, from
        // the same single `mask.rendering_enabled()` read — so it is
        // byte-identical BY CONSTRUCTION, on the same terms as A1.
        //
        // The guard requires the classification cache to be WARM for this
        // scanline, which is what makes `cached_idle_line` trustworthy: dot 0
        // of every line misses the cache and takes the general path (warming
        // it), so the fast path serves dots 1..=340 — 340 of each idle line's
        // 341 dots.
        //
        // It also requires the three sub-dot disturbance countdowns to be
        // idle. `$2006` (`copy_v_delay`) and `$2001` (`mask_write_delay`) are
        // load-bearing: both are perfectly legal during vblank — that is when
        // most games issue them — and each has real work to do on landing.
        // `ppudata_sm_countdown` is BELT-AND-BRACES: it is armed only under
        // `mask.rendering_enabled() && is_render_scanline()` (see the `$2007`
        // read handler), so it cannot currently be live on an idle line at all.
        // It is tested anyway so the guard's correctness is self-evident from
        // the guard itself, rather than resting on an invariant enforced three
        // hundred lines away that a future change could quietly break. One
        // comparison is a fair price for that.
        //
        // NOTE for anyone extending this: the three assignments in
        // `tick_idle_line_fast` are, given this guard, provably redundant —
        // the mask cannot change without a `$2001` write, which arms
        // `mask_write_delay` and routes the affected dots through the general
        // path, so the values are already correct on every dot the fast path
        // serves. Verified empirically: deleting any one of them leaves the
        // whole differential suite green. They are kept regardless, because
        // "runs the same assignments in the same order" is a claim that can be
        // checked by reading twenty lines, whereas "these stores are dead" is a
        // reachability argument that must be re-derived every time the guard
        // moves. Three stores per idle dot is not worth trading that away.
        //
        // Compiled out under `ppu-state-trace`, whose end-of-tick hook must
        // observe every dot (same treatment as A1).
        #[cfg(all(feature = "ppu-idle-line-fast", not(feature = "ppu-state-trace")))]
        if self.fast_dotloop
            && self.scanline == self.flags_cached_scanline
            && self.cached_idle_line
            && self.copy_v_delay == 0
            && self.mask_write_delay == 0
            && self.ppudata_sm_countdown == 0
            // Depth-2 sweep only; a no-op constant in the shipped build.
            && fast_dot_paths_valid()
        {
            self.tick_idle_line_fast();
            return;
        }

        self.tick_general(bus);
    }

    /// The general per-dot body: every dot the specialised visible fast path
    /// above does not take (`dot` 0 and 257-340 of a visible line, every dot of
    /// the pre-render and vertical-blank lines, any dot with rendering off or a
    /// delayed write in flight).
    ///
    /// v3.8.1 (`T-CORE-HOTPATH-V381`): this was the tail of [`Self::tick`]
    /// until v3.8.0 and is moved here unchanged, statement for statement, so
    /// that it can be kept out of line. `tick` is inlined into the bus's
    /// catch-up loop (`run_ppu_to`), and with this body inside it that loop was
    /// one function of some nine hundred source lines, which every dot of the
    /// fast path had to execute inside.
    ///
    /// On `wasm32` LLVM is told to keep it out of line (`inline(never)`), so it
    /// compiles the catch-up loop with only the dot advance, the fast-path
    /// guard and the fast body inside. Under V8 the frame then executes 3.4%
    /// to 3.6% fewer instructions (`ghost_demo`, `nestest`, `flowing_palette`;
    /// 3.5% to 5.6% with `debug-hooks`, as the frontend builds the core), and
    /// this holds after `wasm-opt -O4`, which inlines the function back into
    /// its single caller: the gain is in how LLVM lays out the loop, not in a
    /// call that survives (`docs/performance.md`, the v3.8.1 core section).
    /// Natively the same split cost 2.0% more instructions on
    /// `flowing_palette`, a ROM whose frames are mostly general dots, and saved
    /// nothing elsewhere, so on every other target the attribute is absent and
    /// the compiler inlines the single call site back into `tick`: the native
    /// instruction counts are unchanged to within 0.001%. The dot computed is the same
    /// either way: `tick` reaches this function exactly where it used to fall
    /// through to the same statements, with nothing computed in between.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    #[allow(clippy::too_many_lines)] // the per-dot FSM + the ppu-oam-data-bus tick hook
    #[allow(clippy::cognitive_complexity)] // + the ppu-sprite-shifter-counter render-toggle branches
    fn tick_general<B: PpuBus>(&mut self, bus: &mut B) {
        // v2.0.3 (ADR 0030, Option 1) — the delayed-`CopyV` landing (`TriCNES`
        // `Emulator.cs:1684-1704`). Ticked at the TOP of the dot, BEFORE the fetch
        // dispatch, so the new `v` is in place for THIS dot's nametable read
        // (the corrupted "Hybrid Addresses" fetch, whose splice takes the live
        // `v`'s high bits). The phase-0 NT
        // ALE of the corrupt group ran on the PREVIOUS dot and already loaded
        // `octal_latch` with the one-tile-ahead NT-low, so the armed splice at the
        // read below yields `(v & 0x3F00) | octal_latch = $2F19` naturally.
        if self.copy_v_delay == COPY_V_HELD {
            // v3.6.2 coherent mid-line copy (per-game correction, see the
            // field): a held copy normally lands at its group's coarse-X
            // increment, in the fetch pipeline's phase-7 step (see
            // `land_held_copy`), after that group's last fetch and before the
            // increment, so `v` then holds what the unheld copy gives. If the
            // group's fetching stopped before that step (rendering went off,
            // or the run ended), it lands here, plain, on the first dot
            // outside a group: the increment it skipped did not run for the
            // unheld copy either, because the increment shares the fetch's
            // gate. (Until review round 5 on #640 it landed at the next
            // phase 0 and applied the increment itself under the LIVE
            // rendering bit, which the fetch's one-dot-delayed gate can
            // disagree with at a `$2001` toggle.)
            if !self.inside_fetch_group() {
                self.copy_v_delay = 0;
                self.v = self.t;
                self.address_bus = self.v;
                self.observe_a12(bus);
            }
        } else if self.copy_v_delay > 0 {
            self.copy_v_delay -= 1;
            if self.copy_v_delay == 0 {
                if self.coherent_midline_copy && self.inside_fetch_group() {
                    self.copy_v_delay = COPY_V_HELD;
                } else {
                    self.v = self.t;
                    // Read by nothing since v2.3.6 (the splice takes its high
                    // bits from the live `v`); kept so the bus mirrors the
                    // address the copy drives. v3.6.2 removed it for the
                    // withdrawn attribute rule and restored it with the
                    // withdrawal.
                    self.address_bus = self.v;
                    // Preserve the `$2006`-write A12 edge (MMC3 timing). It is
                    // delayed by the countdown vs the flag-off immediate copy,
                    // but `$2006` writes during active render are rare and A12
                    // during render is dominated by the dot-260 sprite fetch,
                    // so this stays inside the fetch-address-derived-timing
                    // budget (verified by the battery).
                    self.observe_a12(bus);
                }
            }
        }

        // v2.0 Phase 6 (mc-ppu-subpos): track the BG-reload gate. It follows the
        // live `self.mask` rendering bit EXCEPT during the analog `$2001`
        // write-delay window, where it stays frozen at the prior value (TriCNES
        // `PPU_Update2001Delay` -> `PPU_Mask_Show*_Delayed`). Re-syncing to the
        // live mask when settled keeps it consistent under a direct mask set
        // (unit tests / save-state restore). Done at the top of the dot, before
        // the reload runs; the live `self.mask` is unaffected.
        if self.mask_write_delay > 0 {
            self.mask_write_delay -= 1;
        } else {
            self.bg_reload_render = self.mask.rendering_enabled();
        }

        // v1.4.0 Workstream F (F1): the scanline-classification flags are pure
        // functions of `self.scanline` + `self.region`, so recompute them only
        // when the scanline changes; every other dot reads the cached copies.
        // Byte-identical (same values), self-healing on reset / restore.
        if self.scanline != self.flags_cached_scanline {
            self.cached_visible =
                self.scanline >= 0 && self.scanline <= self.region.last_visible_line();
            self.cached_pre_render = self.scanline == self.region.prerender_line();
            self.cached_render_line = self.cached_visible || self.cached_pre_render;
            // v3.7.4 (AO-6): the 2C07 forced-refresh window, cached with the
            // other per-scanline classification flags.
            self.cached_pal_oam_refresh = self.pal_oam_refresh_line();
            // v2.2.3 P2 — an "idle" line: neither visible nor pre-render, and not
            // the VBL-set line. That is the post-render line (240) plus every
            // vblank line except 241 — 20 of the 262 NTSC lines. On such a line
            // no dot fetches, renders, evaluates sprites, or raises an event, so
            // the whole per-dot body collapses to the rendering-flag bookkeeping
            // (see `tick_idle_line_fast`). Cached here with the other
            // classification flags because it is the same pure function of
            // `scanline` + `region` and shares their `flags_cached_scanline` key.
            #[cfg(feature = "ppu-idle-line-fast")]
            {
                // v3.7.4 (AO-6): the 2C07's forced-refresh lines step
                // OAMADDR, so they are not idle; they take the general path.
                self.cached_idle_line = !self.cached_render_line
                    && self.scanline != self.region.vblank_start_line()
                    && !self.cached_pal_oam_refresh;
            }
            self.flags_cached_scanline = self.scanline;
        }
        let visible = self.cached_visible;
        let pre_render = self.cached_pre_render;
        let render_line = self.cached_render_line;
        let rendering = self.mask.rendering_enabled();
        // v2.6.18 derivation: re-point the delayed gate to the swept depth
        // BEFORE `rendering_gate` and every other consumer reads it this dot.
        // Depth 1 leaves it exactly as the tick-end assignment left it, so the
        // default path is untouched BY CONSTRUCTION rather than by claim.
        // The 1-dot-delayed value AS THIS DOT STARTED, captured before the
        // re-point below overwrites the field. The tick-end shift needs stage
        // N-1 to feed stage N-2, and reading the field back there after a
        // depth-2 re-point assigns `render_gate_prev2` to ITSELF — freezing the
        // pipeline at its power-on `false` for the whole run instead of
        // shifting. Found in review on #506, after the depth sweep had already
        // been run: every `lag >= 2` cell measured a permanently-disabled gate
        // rather than a two-dot delay. `render_gate_lag_shifts_a_two_dot_pipeline`
        // fails without this line.
        #[cfg(feature = "phi2-write-sweep")]
        let render_gate_prev1 =
            self.render_gate_begin_dot(RENDER_GATE_LAG.load(core::sync::atomic::Ordering::Relaxed));
        // v2.0 (ae30785): the fetch/shift/sprite-eval pipeline gates on the
        // 1-PPU-dot-delayed rendering value under `ppu-sprite-shifter-counter`
        // (a mid-scanline `$2001` toggle takes effect one dot later — Stale
        // BG/Sprite). Default build = the immediate value (byte-identical).
        let rendering_gate = self.rendering_enabled_delayed;
        // Stage 2, captured HERE for the same reason stage 1 is: the pipeline
        // update below runs BEFORE the dot-event section, so a consumer that
        // reads the field after it sees this dot's value rather than the
        // delayed one. Reading `self.rendering_enabled_delayed2` at the dot-256
        // site gave rendering ONE dot ago and the increment kept firing.
        let rendering_gate2 = self.rendering_enabled_delayed2;

        // OAM corruption (TriCNES eval-pointer model). The disable edge
        // itself is armed by the `$2001` write (see the PPUMASK handler);
        // the index is captured against the live secondary-OAM eval
        // pointer during the dots 1-64 window (`capture_oam_corruption`,
        // called from the sprite-eval FSM); and the actual corruption is
        // committed when rendering RE-ENABLES on a render line, or at the
        // pre-render line. Here we only retain the unrelated BG-shifter
        // fix-up that the prior model happened to share the 1->0 edge with.
        if render_line && rendering != self.prev_rendering_enabled && !rendering {
            // v2.0 (ppu-sprite-shifter-counter): if rendering is disabled
            // mid-pre-fetch (dots 329-336, the SECOND fetch group after the
            // dot-329 reload), the in-progress group's pending `<<= 8` would be
            // skipped by the now-gated pipeline, freezing the just-reloaded tile
            // in the BG shifter's bits 0-7. Complete it ONCE here (one-time on
            // the 1->0 edge) so the tile lands in bits 8-15 and surfaces at the
            // correct pixel on re-enable (Stale Sprite Shift Regs t5/6).
            if (329..=336).contains(&self.dot) {
                self.prefetch_shift_bg_regs();
            }
        }
        // Commit pending OAM corruption at the START of the pre-render line
        // (TriCNES handles this via the dots 1-64 eval path on the
        // pre-render line; the dot-0 hook covers the case where rendering
        // was re-enabled during VBlank and stays on into pre-render).
        // Per TriCNES `CorruptOAM`, the corruption applies on the first
        // rendered dot once rendering is (re-)enabled.
        if self.scanline == self.region.prerender_line()
            && self.dot == 0
            && rendering
            && self.oam_corruption_pending
        {
            self.process_oam_corruption();
        }
        // OAM corruption (TriCNES eval-pointer model): maintain the
        // `OAM2Address` analogue across the dots 1-64 clear window, capture
        // the corruption index at the disable edge, and commit on re-enable.
        // Driven every render-line dot independent of the rendering gate so
        // the disable edge is observed even though the sprite-eval FSM below
        // stops once rendering is gated off.
        if render_line {
            self.tick_oam_corruption(rendering);
        } else if self.cached_pal_oam_refresh {
            // v3.7.4 wave 3D (synthesis AO-6): the 2C07's forced OAM refresh
            // steps OAMADDR once every two dots (2, 4, ..., 340; "except at
            // pixel 0") on lines 265-310, rendering on or off. Those lines are
            // never render lines, so the step rides the `else` of this existing
            // branch and costs render-line dots nothing; the A1 visible fast
            // path never serves these lines and the idle-line fast path
            // excludes them (`cached_idle_line`). The line test is cached once
            // per scanline and the step is cold and out of line: an inline
            // per-dot test measured +0.5-2% user instructions per NTSC frame
            // (`perf stat -e instructions:u`) from codegen alone.
            self.pal_oam_refresh_step();
        }
        self.prev_rendering_enabled = rendering;
        // v2.0 (ae30785): update the 1-dot-delayed copy AFTER this dot's gate
        // read above, so the next dot sees the delayed value.
        {
            #[cfg(feature = "phi2-write-sweep")]
            {
                self.render_gate_end_dot(render_gate_prev1);
                // Newest first: stage 0 is "one dot ago" on the next dot.
                self.sweep_mask_history.rotate_right(1);
                self.sweep_mask_history[0] = self.mask;
            }
            // Stage 2 takes stage 1 as it stood when this dot BEGAN, which is
            // exactly the `rendering_gate` local. Ordering is load-bearing in
            // the same way `render_gate_end_dot` is: reading the field back
            // here instead would assign stage 1 to stage 2 after stage 1 had
            // already been overwritten, freezing the pipeline -- the #506
            // defect in a second place.
            self.rendering_enabled_delayed2 = rendering_gate;
            self.rendering_enabled_delayed = rendering;
        }

        // === Dot-1 / dot-0 events ===
        // VBL flag is set at scanline 241 dot 1 per nesdev wiki.  The
        // PPU's /NMI line is pulled low one PPU clock later (dot 2),
        // matching the behavior blargg's `ppu_vbl_nmi/05-nmi_timing` and
        // `08-nmi_off_timing` were calibrated to: a /NMI assertion-edge
        // sample ~6-7 PPU clocks after VBL set, given how our bus
        // interleaves CPU bus accesses before the 3-PPU-tick `on_cpu_cycle`
        // hook (vs. real hardware's mid-cycle phi1 access).
        #[cfg(not(feature = "phi2-write-sweep"))]
        let vbl_set_dot = 1u16;
        // v2.6.18 condition-2 diagnostic. NOT a proposed fix: nesdev states the
        // flag sets at scanline 241 dot 1, and this knob exists only to ask
        // whether the six NMI entries' failure at a later ACCESS dot is a pure
        // one-dot RELATIVE shift between the `$2002` read and VBL-set, or
        // something else. If shifting VBL by the same dot restores all six, the
        // disagreement is about CPU/PPU alignment rather than about the read.
        #[cfg(feature = "phi2-write-sweep")]
        let vbl_set_dot = u16::from(VBL_SET_DOT.load(core::sync::atomic::Ordering::Relaxed));
        // v3.6.1 (`T-MMC5-WINDOW-END`): the mapper is told about vertical
        // blank on EVERY frame, independent of the CPU-visible flag. A
        // `$2002` read at the set dot suppresses the flag (and the NMI) for
        // that frame; it does not stop the PPU entering vertical blank, and
        // before v3.6.1 it also skipped this notification, so the MMC5's
        // background-fetch window stayed open through that whole blank.
        if self.scanline == self.region.vblank_start_line() && self.dot == vbl_set_dot {
            // Inform the mapper that we have entered VBL — MMC5 uses this
            // to close its background-fetch window.
            bus.notify_vblank();
        }
        if self.scanline == self.region.vblank_start_line()
            && self.dot == vbl_set_dot
            && !self.suppress_vbl_this_frame
        {
            self.status.insert(PpuStatus::VBLANK);
            // R2 (mc-r1-substrate): /NMI is asserted on the SAME dot as
            // VBL-set when NMI_ENABLE is set (Mesen2 `NesPpu.cpp:1339-1343`).
            // On R1's on-time access the CPU read at dot 1 lands AFTER
            // VBL+NMI set, so the v1.x `dot==3` lag-comp band-aid (below) is
            // obsolete and disabled.
            if self.ctrl.contains(PpuCtrl::NMI_ENABLE) {
                self.nmi_line = true;
            }
        }
        // v1.x default path: /NMI raised at dot 3 to compensate for the
        // lockstep PPU running ~8 mc late. Disabled under the on-time R1
        // substrate (R2 raises /NMI at dot 1, above).
        if pre_render && self.dot == 1 {
            self.status.remove(
                PpuStatus::VBLANK
                    .union(PpuStatus::SPRITE_ZERO_HIT)
                    .union(PpuStatus::SPRITE_OVERFLOW),
            );
            self.nmi_line = false;
            self.suppress_vbl_this_frame = false;
        }

        // Notify the mapper that a rendered scanline has started. We fire
        // this on dot 0 of every visible line and the pre-render line,
        // before any pattern/attribute fetches happen. MMC5 uses this to
        // tick its scanline IRQ counter (which conceptually fires at PPU
        // cycle ~4 of each rendered line — close enough for v0). Other
        // mappers default to no-op.
        if render_line && self.dot == 0 {
            bus.notify_scanline_start();
            // T-MMC3-BG-A12, rule 2: a visible line's dot 0 "appears to be
            // the same CHR address that is later used to fetch the low
            // background tile byte starting at dot 5" (`NESdev` PPU
            // rendering, "Cycle 0"), so with the background at `$1000` A12 is
            // already high here. Not on the pre-render line, which the page
            // does not extend the statement to and where giving it the rule
            // failed blargg `4-scanline_timing` at sub-test 8; and not on the
            // dot the odd-frame skip replaced (`dot0_replaced`), which is the
            // dummy nametable fetch's tick. The rule is what closes sub-test 12
            // (removing it returns both 4-scanline ROMs there); the second
            // exception is documented behaviour that no ROM in the corpus
            // reaches, pinned by the unit test
            // `scanline_0_dot_0_drives_bg_chr_only_when_the_skip_did_not_replace_it`.
            if self.mask.rendering_enabled()
                && !self.dot0_replaced
                && self.scanline != self.region.prerender_line()
            {
                let bg_table = u16::from(self.ctrl.contains(PpuCtrl::BG_PATTERN_HIGH)) << 12;
                self.observe_a12_addr(bus, bg_table);
            }
            self.dot0_replaced = false;
        }

        // === Background rendering pipeline (visible + pre-render lines) ===
        // v2.6.18 condition-4: when `SCROLL_GATE_LAG` is armed, the dot-256
        // vertical increment is evaluated HERE on its own `$2001` view.
        //
        // This is the consumer `Frozen OAM2 Increment` actually turns on. The
        // ROM enables rendering ON dot 256 and states outright that "the PPU's
        // vertical scroll is NOT incremented"; our enable lands a dot early, so
        // `inc_vert_v` fires and `v` ends at fine-Y 3 where the test needs 2 --
        // no opaque background pixel under the sprite, no sprite-zero hit, and
        // the entry fails for a reason that has nothing to do with OAM2.
        // `RENDER_GATE_LAG = 2` fixes it and breaks `Stale Sprite Shift Regs`,
        // because that depth moves every other consumer too.
        // v2.6.18: the dot-256 vertical increment reads rendering as of TWO
        // dots ago, not the shared one-dot gate -- see
        // `rendering_enabled_delayed2`. Hoisted out of the `render_line &&
        // rendering_gate` block so the shared gate cannot decide the question
        // before the deeper one is consulted; conjoining the two would put the
        // DISABLE edge back on the shallower gate, which is the edge
        // `Frozen OAM2 Increment` test 4 measures.
        if render_line
            && self.dot == 256
            && Self::scroll_gate_follows_render_gate()
            && rendering_gate2
        {
            self.inc_vert_v();
        }
        #[cfg(feature = "phi2-write-sweep")]
        if render_line && self.dot == 256 && !Self::scroll_gate_follows_render_gate() {
            let depth = SCROLL_GATE_LAG.load(core::sync::atomic::Ordering::Relaxed) as usize;
            let m = if depth == 0 {
                self.mask
            } else {
                self.sweep_mask_history[(depth - 1).min(self.sweep_mask_history.len() - 1)]
            };
            if m.rendering_enabled() {
                self.inc_vert_v();
            }
        }
        // v2.6.18: when `SPRITE_REARM_LAG` is armed the dot-339 re-arm is
        // evaluated HERE, outside the shared `rendering_gate` block, so it can
        // see a rendering value the shared gate does not. Hoisted rather than
        // gated in place because the enclosing block would otherwise decide the
        // question before the knob is consulted.
        #[cfg(feature = "phi2-write-sweep")]
        if render_line && self.dot == 339 && !Self::sprite_rearm_follows_render_gate() {
            let depth = SPRITE_REARM_LAG.load(core::sync::atomic::Ordering::Relaxed) as usize;
            let m = if depth == 0 {
                self.mask
            } else {
                self.sweep_mask_history[(depth - 1).min(self.sweep_mask_history.len() - 1)]
            };
            if m.rendering_enabled() {
                for i in 0..self.spr_count as usize {
                    self.spr_halted[i] = false;
                }
            }
        }
        if render_line && rendering_gate {
            // Sprite evaluation: per-PPU-dot FSM matching real-hardware
            // behavior (cycles 1-64 secondary-OAM clear, 65-256 alternating
            // odd/even read/write with the documented buggy `n+m`
            // overflow-detection increment).  Visible scanlines evaluate
            // for the next visible scanline; the pre-render line evaluates
            // for scanline 0.  Without the pre-render eval, secondary OAM
            // from the last visible scanline would leak into pre-render's
            // dummy sprite tile fetches, causing wrong A12 emissions and
            // incorrect sprite-zero state.
            if visible || pre_render {
                self.tick_sprite_eval_per_dot();
            }
            // v2.0 Tier 1.2: drive the isolated OAM-data-bus model on visible
            // scanlines when rendering, so a CPU $2004 read mid-frame observes
            // the sprite-eval / load data bus (AccuracyCoin `$2004 Stress`).
            // Side-effect-free w.r.t. the rendering FSM above.
            // v2.6.18: the OAM2 machinery's effective gate is a CONJUNCTION --
            // this test AND the enclosing `render_line && rendering_gate`. That
            // matters and is easy to state wrongly: for an AND of two delayed
            // views of one signal, the DISABLE edge fires at the shallower depth
            // and the RE-ENABLE edge at the deeper one. So today
            // `OAM2_GATE_LAG = 0` owns the disable edge and the 1-dot
            // `rendering_enabled_delayed` owns the re-enable edge -- the two
            // knobs each own ONE edge, which is why neither alone can place the
            // window and why `Frozen OAM2 Increment` moves only when
            // `RENDER_GATE_LAG` does.
            //
            // TriCNES has no such nesting: `PPU_Render_SpriteEvaluation()` is
            // called unconditionally and each block tests exactly one mask view
            // (`Emulator.cs:2073`, `:2076-2082`).
            //
            // `OAM2_GATE_LAG` makes this test's depth swept rather than assumed;
            // 0 is the shipped live-mask read of THIS term, not of the gate.
            // v2.6.18: this used to conjoin the LIVE mask, which put the OAM2
            // counter's DISABLE edge a dot ahead of every other consumer --
            // `min(r, d)` for a conjunction of two delayed views. The dot-339
            // reset then got skipped by a write whose effect lands DURING 339,
            // leaving the "OAM2 Overflowed" flag raised and producing the
            // sprite-zero hit `Frozen OAM2 Increment` test 4 exists to forbid.
            // The counter rides the shared one-dot gate like everything else,
            // which the enclosing block has already applied.
            if visible && self.oam2_gate_rendering() {
                self.tick_oam_bus();
            }
            // Sprite tile fetch + A12 emission.  Real hardware spreads the
            // 8 sprite slots' pattern fetches across cycles 257..=320 — for
            // each slot, garbage NT bytes at +1/+3, sprite pattern lo at
            // +5/+6, sprite pattern hi at +7/+8.  We collapse that to per-
            // slot emission at dot 260 for slot 0, 268 for slot 1, …, 316
            // for slot 7.  This is the canonical "MMC3 IRQ at PPU dot 260"
            // timing — the first A12 rise to the sprite pattern table
            // happens here for standard pattern-table layout (BG=$0000,
            // sprites=$1000), per `docs/mappers.md` §MMC3 → IRQ counter
            // mechanism.
            //
            // CRITICAL for MMC3: even unused sprite slots ALWAYS perform
            // the dummy sprite-pattern fetch on real hardware (using the
            // cleared secondary-OAM tile $FF), so A12 toggles into the
            // sprite pattern table once per scanline regardless of how
            // many real sprites are visible.  This must run on both
            // visible scanlines and the pre-render line — pre-render
            // sprite fetches are for scanline 0's sprites and contribute
            // the 241st A12 rising edge per frame (240 visible + 1
            // pre-render) that MMC3's IRQ counter expects.
            if (260..=316).contains(&self.dot) {
                let phase = self.dot.wrapping_sub(260);
                if phase.trailing_zeros() >= 3 {
                    let slot = (phase >> 3) as usize;
                    self.fetch_sprite_tile(bus, slot);
                }
            }

            // OAMADDR reset: per nesdev wiki "PPU registers" §OAMADDR,
            // "OAMADDR is set to 0 during each of ticks 257-320 (the
            // sprite tile loading interval) of the pre-render and visible
            // scanlines." This is the hardware behaviour that lets games
            // STX $4014 their OAM-staging page after rendering without
            // having to remember to STA $2003 #0 first. Required for
            // AccuracyCoin TEST_Sprite0Hit_Behavior subtest 1 (which
            // relies on the prior test-runner's OAMADDR perturbation
            // being washed away by the previous frame's rendering).
            if (257..=320).contains(&self.dot) {
                self.oam_addr = 0;
            }

            // v2.0 (ppu-sprite-shifter-counter): at dot 339 of a render line,
            // re-arm the LOADED sprite counters (the `spr_count` slots fetched
            // for the next scanline) to "counting". This whole block is gated on
            // `rendering_gate`, so a render-disable across dot 339 leaves the
            // loaded slots halted — a reloaded-but-halted counter draws
            // immediately on re-enable (Stale Sprite Shift Regs t5/6). Slots
            // beyond `spr_count` retain their halted latch.
            if self.dot == 339 && Self::sprite_rearm_follows_render_gate() {
                for i in 0..self.spr_count as usize {
                    self.spr_halted[i] = false;
                }
            }

            // BG fetches happen at dots 1..=256 and 321..=336.
            //
            // CYCLE-PRECISE BG PIPELINE (Mesen2-faithful, fixes Cascade A
            // VerifySpriteZeroHits step-2 off-by-one):
            //
            // Per nesdev wiki "PPU rendering": "The shifters are reloaded
            // during ticks 9, 17, 25, ..., 257." Per Mesen2
            // `Core/NES/NesPpu.cpp::LoadTileInfo()` (line 667), the reload
            // is `case 1` of `(_cycle & 0x07)` — i.e., phase 0 of each
            // 8-cycle group, OR'ing the latched LowByte/HighByte into the
            // shifter's low 8 bits. The PRIOR group's 8 shifts (one per
            // cycle of dots 1..=256 of a visible scanline) leave bits 0-7
            // zeroed, so the OR is effectively an overwrite. The pre-fetch
            // groups at dots 321..=336 do NOT shift per-cycle; instead
            // Mesen2 substitutes a `<<= 8` at phase 7 (dots 328 and 336)
            // to clear bits 0-7 for the next reload.
            //
            // The matching pixel-emit + shift ordering is: emit_pixel reads
            // bit (15 - fine_x) FIRST, then shift_bg runs LAST. This is the
            // critical change from the prior (off-by-one) implementation
            // that shifted BEFORE emit and reloaded at phase 7 (cycle 8).
            // See `docs/audit/cascade-a-investigation-2026-05-19.md` for
            // the empirical analysis and the per-cycle trace of
            // VerifySpriteZeroHits step 2 demonstrating why this is the
            // load-bearing change.
            let in_bg_fetch = (1..=256).contains(&self.dot) || (321..=336).contains(&self.dot);
            if in_bg_fetch {
                let phase = (self.dot.wrapping_sub(1)) & 7;
                // Phase 0 (cycles 1, 9, 17, ..., 249, 321, 329): reload the
                // shifter's low 8 bits from the latches written by the
                // PRIOR fetch group. Implementation note: `reload_bg_shift_regs`
                // overwrites bits 0-7 via `(shift & 0xFF00) | latch`; this
                // matches Mesen2's `|=` because the 8 shifts since the prior
                // reload guarantee bits 0-7 are zero before the OR.
                if phase == 0 {
                    // v2.0 Phase 6 (mc-ppu-subpos): the reload is additionally
                    // gated on the analog-delayed `$2001` value, so a render
                    // re-enable lands the reload `MASK_WRITE_DELAY` dots after
                    // the shifter has already resumed advancing -> one reload is
                    // SKIPPED and the serial-in '1's survive (BG Serial In).
                    // When stable, `bg_reload_render` == the live rendering gate,
                    // so this is byte-identical.
                    let reload_gate = self.bg_reload_render;
                    if reload_gate {
                        self.reload_bg_shift_regs();
                    }
                }

                // v2.0.3 (ADR 0030, Option 1) — the ALE (address-latch-enable)
                // half of each 2-cycle VRAM access. On the EVEN dot of each pair
                // (phases 0/2/4/6, i.e. one dot BEFORE the corresponding read at
                // phases 1/3/5/7) the PPU drives the full 14-bit fetch address onto
                // `address_bus` and captures its low byte into `octal_latch`; the
                // read half (the existing `fetch_*` below) reads via the splice
                // `(address_bus & 0x3F00) | octal_latch`. For a coherent fetch the
                // splice returns the intended address, so this is behavior-neutral;
                // the split exists so a later phase's `$2006`/`$2007` corruption can
                // desync the two halves naturally.
                match phase {
                    // Phase 0 (NT ALE): drive the PLAIN nametable address
                    // (`0x2000 | (v & 0x0FFF)`) and load `octal_latch` with its low
                    // byte. This is a TRUE two-dot ALE for the common (non-MMC5-
                    // split) case, so the latch naturally carries the NT-low the
                    // "Hybrid Addresses" corruption needs. The MMC5 vertical-split
                    // query stays at the read dot (phase 1, `fetch_nt`) because its
                    // `split_chr_bank_latch` side effect is mapper-observable; when
                    // that query turns out to be split-active, `fetch_nt` disarms
                    // this ALE and reads `split.nt_addr` co-located instead, so
                    // split rendering is byte-identical (no phase-0 mapper query).
                    0 => self.ale_drive_nt(),
                    2 => self.ale_drive_at(),
                    4 => self.ale_drive_bg_lo(),
                    6 => self.ale_drive_bg_hi(),
                    _ => {}
                }

                // 8-cycle fetch group: dot phase = (dot - 1) & 7
                //   1 -> NT byte fetch     (cycle 2 of group)
                //   3 -> AT byte fetch     (cycle 4 of group)
                //   5 -> BG-low fetch      (cycle 6 of group)
                //   7 -> BG-high fetch +
                //        coarse-X increment (cycle 8 of group)
                match phase {
                    1 => self.fetch_nt(bus),
                    3 => self.fetch_at(bus),
                    5 => self.fetch_bg_lo(bus),
                    7 => self.fetch_bg_hi(bus),
                    _ => {}
                }
                self.observe_bg_a12_lead(bus, phase);
                if phase == 7 {
                    self.land_held_copy();
                    self.inc_hori_v();
                    // Pre-fetch region only (dots 328 and 336): explicit
                    // `<<= 8` to substitute for the missing per-cycle
                    // shifts during pre-fetch. Per Mesen2
                    // `ProcessScanlineImpl()` lines 941-944.
                    if (321..=336).contains(&self.dot) {
                        self.prefetch_shift_bg_regs();
                    }
                }
            }
            // Dot 257: the LAST shift-register reload of the visible region
            // consumes the latches from the dots-249..=256 fetch group. Dot
            // 257 is outside the dots 1..=256 `in_bg_fetch` range above (it
            // belongs to the sprite-tile-fetch window 257..=320), but per
            // Mesen2's `_cycle <= 256` LoadTileInfo cycle range, this reload
            // actually never fires in Mesen2 either — the dot-256 fetch's
            // bg_lo/bg_hi latches are consumed by the dot-321 reload (which
            // OR's them in, then the dot-328 `<<= 8` shifts them up to
            // bits 8-15). So for our model, the dot-256 fetch's latches
            // similarly persist past dot 256 into dot 321's reload.
            // (Intentionally no dot-257 reload here.)

            // Cycle 256: vertical-V increment -- HOISTED to the top of the
            // dot-event section (search `rendering_enabled_delayed2`), because
            // it reads a rendering gate one dot deeper than the shared one and
            // must therefore not sit inside the shared gate's block.
            // Cycle 257: copy hori(t) -> hori(v).
            if self.dot == 257 {
                // W2 ($2007 Stress): the FIRST garbage NT read of sprite slot
                // 0 has its ALE at dot 257, BEFORE hori(v) is reset — so its
                // ADDRESS uses the OLD `v` (coarse-x wrapped past the row's
                // last column) even though the data lands at dot 258. Latch
                // the address here; `tick_sprite_fetch_read` uses it for the
                // slot-0 first read (key idx 128 = `02`). The later garbage
                // NT reads (ALE dots 259+) all use the reset `v`.
                {
                    self.ppudata_spr0_nt_addr = 0x2000 | (self.v & 0x0FFF);
                }
                self.copy_hori_t_to_v();
            }
            // Pre-render cycles 280..=304: copy vert(t) -> vert(v).
            if pre_render && (280..=304).contains(&self.dot) {
                self.copy_vert_t_to_v();
            }
            // Sprite tile fetch happens in fetch_sprite_tile (dots 260, 268, ..., 316).
            // Cycles 337..=340: 2 garbage NT fetches (no-op except A12).
            if (337..=340).contains(&self.dot) && (self.dot & 1) == 1 {
                self.fetch_nt(bus);
            }

            // W2 ($2007 Stress): the per-dot sprite-fetch read cadence (dots
            // 257-320) feeds `render_data_bus` (NT,NT,PT-lo,PT-hi per 8-dot
            // slot) so a deferred `$2007` buffer reload landing in HBlank
            // captures the byte the sprite fetch drove on the VRAM bus. The
            // real fetch is the collapsed `fetch_sprite_tile` above; this is
            // side-effect-free w.r.t. rendering and A12 (the garbage NT reads
            // are CIRAM/nametable reads; the PT bytes come from the stash).
            if (257..=320).contains(&self.dot) {
                self.tick_sprite_fetch_read(bus);
            }
        }

        // W2 ($2007 Stress): the PPUDATA state machine's read step (PD_RB) +
        // TStep. A `$2007` read during rendering armed this countdown; one
        // tick per PPU dot (unconditionally, so a mid-flight rendering
        // disable cannot wedge it), and at 0:
        //   1. `data_buffer` latches the value the FETCH cadence drove on the
        //      VRAM bus at THIS dot (`render_data_bus`, freshly set by the
        //      fetch dispatch above). Latched bus value only — never a fresh
        //      VRAM read (zero new A12/mapper events).
        //   2. The deferred v-glitch increment (the TStep) fires AFTER the
        //      reload, per TriCNES `PPU_DATA_StateMachine_Half` — so every
        //      fetch in the read-to-reload window used the OLD `v`. The
        //      rendering-vs-blanking choice uses the state AT the TStep dot
        //      (mirrors TriCNES's `PPU_2007_BLNK_Latch`).
        if self.ppudata_sm_countdown > 0 {
            self.ppudata_sm_countdown -= 1;
            if self.ppudata_sm_countdown == 0 {
                self.data_buffer = self.render_data_bus;
                // v2.0.2 (ADR 0030) — "ALE + Read": the $2007 read's PPUDATA
                // state machine takes 3 PPU cycles to the background cadence's 2,
                // so on the reload dot its ALE overlaps a fetch's read. Both ALE
                // and READ are asserted, so the octal latch is frozen on the
                // read's DATA byte (`render_data_bus`) instead of the next
                // Pattern-Address-Register low byte. The next pattern fetch then
                // reads `{PAR high 6}:{stale data low}` (`$0F03` -> `$0FFF`).
                if self.mask.rendering_enabled() && self.is_render_scanline() {
                    // Freeze the latch on the read's DATA byte here. The frozen byte
                    // is then carried by `drive_bus` (which suppresses the next
                    // pattern ALE's latch reload) and consumed by the pattern read's
                    // natural `ale_splice`, so the next pattern fetch reads
                    // `(PAR high 6):(stale $FF) = $0FFF` with no explicit splice.
                    self.octal_latch = self.render_data_bus;
                    self.pattern_latch_stale = true;
                    octal_trace::push(
                        octal_trace::K_SMLAND,
                        self.frame,
                        self.scanline,
                        self.dot,
                        u32::from(self.render_data_bus),
                    );
                }
                if self.ppudata_v_inc_pending {
                    self.ppudata_v_inc_pending = false;
                    if self.mask.rendering_enabled() && self.is_render_scanline() {
                        self.inc_hori_v();
                        self.inc_vert_v();
                    } else {
                        let inc = if self.ctrl.contains(PpuCtrl::VRAM_INCREMENT_32) {
                            32
                        } else {
                            1
                        };
                        self.v = self.v.wrapping_add(inc) & 0x7FFF;
                    }
                    // The v change can move A12 (mirrors the read-time path).
                    self.observe_a12(bus);
                }
            }
        }

        // === Pixel emission (visible scanlines, dots 1..=256) ===
        // Per Mesen2 `ProcessScanlineImpl()` (lines 881-884), the
        // canonical order is: LoadTileInfo (reload at phase 0, fetches at
        // phases 1/3/5/7) THEN DrawPixel THEN ShiftTileRegisters. The
        // shift-AFTER-emit ordering is the load-bearing other half of the
        // Cascade A BG-pipeline fix: emit reads bit (15 - fine_x) of the
        // shifter at its CURRENT state (post-reload, pre-shift), then the
        // shift advances the register for the next emit. Combined with
        // the phase-0 reload above, this places the newly-fetched tile's
        // MSB at shift-register bit 15 (the emit read point) at exactly
        // PPU dot 9 of each 8-cycle group = pixel column 8.
        if visible && (1..=256).contains(&self.dot) {
            self.emit_pixel();
            // v2.0 (ae30785): the BG shifter advances on the 1-dot-delayed
            // rendering gate (under the feature), so a precisely-timed `$2001`
            // toggle that skips the reload while rendering stays enabled
            // surfaces the serial-in (BG Serial In / Stale BG Shift).
            //
            // v2.0 Phase 6 (mc-ppu-subpos): TriCNES drives the SHIFT off the
            // IMMEDIATE PPUMASK (`_EmulateHalfPPU` -> `PPU_UpdateBackground
            // ShiftRegisters`, gated on `PPU_Mask_Show*` not `*_Delayed`) while
            // the fetch+RELOAD ride the 1-dot-DELAYED mask
            // (`PPU_Render_ShiftRegistersAndBitPlanes`, gated on `*_Delayed`).
            // So on a render re-enable edge there is a 1-dot window where the
            // shifter advances (injecting the serial-in '1') but the reload is
            // still gated off -> a single reload is SKIPPED while shifting
            // continues, surfacing the accumulated serial-in '1's at the output
            // (AccuracyCoin "BG Serial In"). When no mid-scanline toggle is in
            // flight immediate == delayed, so normal rendering is byte-identical.
            let shift_gate = render_line && rendering;
            if shift_gate {
                self.shift_bg();
            }
        }
        // Outside the block above: the pre-render line evaluates too.
        if self.spr_handover_due {
            self.hand_over_sprites();
        }

        // === Per-PPU-dot state-trace recording (Session-10) ===
        //
        // Gated on the `ppu-state-trace` cargo feature so the
        // default build's hot tick path is byte-identical to
        // pre-Session-10. The hook reads `self`'s state AFTER
        // all this dot's effects have applied, so the captured
        // record reflects "PPU state at the end of dot
        // (scanline, dot)". It NEVER writes to PPU state — the
        // determinism contract is preserved.
        //
        // See `docs/adr/0005-ppu-state-trace.md`.
        #[cfg(feature = "ppu-state-trace")]
        if self.state_trace.is_some() {
            let rec = self.build_state_record();
            if let Some(t) = self.state_trace.as_mut() {
                t.maybe_push(rec);
            }
        }
    }

    /// v2.1.8 A1 — the specialized straight-line body for a "clean" visible
    /// BG-render dot: a visible scanline, `dot` in `1..=256`, rendering stably
    /// enabled, and no sub-dot disturbance in flight. Dispatched from
    /// [`Self::tick`] behind the [`Self::fast_dotloop`] guard (default ON
    /// since v2.2.3).
    ///
    /// This executes the *exact same* helper sequence the general per-dot path
    /// runs for such a dot — in the same order — with every event and
    /// bookkeeping branch the guard proves un-taken (VBL/NMI set/clear, the
    /// pre-render vertical reload, sprite-tile fetch dots 260..=316, the
    /// OAMADDR-reset window, the dot-257 hori-copy, the PPUDATA state machine,
    /// the OAM-corruption commit, the odd-frame skip) elided. It is therefore
    /// byte-identical to the general path by construction, and is additionally
    /// pinned bit-for-bit by the differential test + the full oracle. See the
    /// extensive rationale at the dispatch site in [`Self::tick`].
    /// v2.2.3 P2 — the specialized straight-line body for an **idle-line** dot:
    /// a post-render or vblank line other than the VBL-set line, with no
    /// sub-dot disturbance in flight. Dispatched from [`Self::tick`] behind the
    /// [`Self::fast_dotloop`] guard.
    ///
    /// An idle line issues no VRAM fetch, emits no pixel, runs no sprite
    /// evaluation, clocks no shifter, and raises no VBL / NMI / A12 /
    /// scanline-start event. Walking the general per-dot body for it therefore
    /// evaluates ~30 predicates to perform three assignments. This is those
    /// three assignments, in the general path's order, derived from one
    /// `mask.rendering_enabled()` read exactly as it does:
    ///
    /// 1. `bg_reload_render` — the general path's `mask_write_delay` `else`
    ///    arm. The guard proves the countdown is zero, so that arm is the one
    ///    taken.
    /// 2. `prev_rendering_enabled` — assigned unconditionally there.
    /// 3. `rendering_enabled_delayed` — likewise, and deliberately AFTER (2):
    ///    the general path updates the 1-dot-delayed copy last so the *next*
    ///    dot observes it, and reordering here would shift a mid-vblank
    ///    `$2001` toggle by one dot.
    ///
    /// Byte-identical by construction, and pinned bit-for-bit by
    /// `fast_dotloop_diff` (which compares whole frames — every idle dot
    /// included — and by `idle_line_fast_path_matches_exact_under_vblank_io`,
    /// which drives `$2000`/`$2001`/`$2006`/`$2007` during vblank so the
    /// guard's fall-through arms are exercised rather than assumed).
    #[cfg(feature = "ppu-idle-line-fast")]
    #[inline]
    const fn tick_idle_line_fast(&mut self) {
        let rendering = self.mask.rendering_enabled();
        self.bg_reload_render = rendering;
        self.prev_rendering_enabled = rendering;
        // Stage 2 before stage 1, for the same ordering reason as the general
        // path: stage 1's PREVIOUS value is what stage 2 takes.
        self.rendering_enabled_delayed2 = self.rendering_enabled_delayed;
        self.rendering_enabled_delayed = rendering;
    }

    // Dead under `ppu-state-trace`, and legitimately so: the dispatch above is
    // `#[cfg(not(feature = "ppu-state-trace"))]`, because the trace hook must
    // observe EVERY dot and the fast path exists precisely to skip per-dot work.
    // Live by default, dead under one feature -- the one shape that earns an
    // `allow` rather than a deletion. Scoped to that feature so the attribute
    // cannot silently start suppressing a real finding in the default build.
    #[cfg_attr(feature = "ppu-state-trace", allow(dead_code))]
    #[inline]
    fn tick_visible_render_fast<B: PpuBus>(&mut self, bus: &mut B) {
        let dot = self.dot;

        // General-path top: with `mask_write_delay == 0` (guard) the BG-reload
        // gate follows the stably-enabled rendering bit.
        self.bg_reload_render = true;

        // OAM-corruption pointer bookkeeping. The guard proved nothing is
        // armed/pending/disabled, so this only maintains `oam2_addr` across the
        // dots 1..=64 secondary-OAM clear window (and is a two-compare no-op for
        // dots 65..=256) — exactly what the general path's
        // `if render_line { tick_oam_corruption(rendering) }` does here.
        self.tick_oam_corruption(true);

        // Rendering-edge bookkeeping the NEXT dot's gate consumes. The general
        // path assigns all three every dot (`delayed2 <- delayed <- rendering`,
        // `prev <- rendering`); here the guard in `tick` has already required
        // `prev_rendering_enabled`, `rendering_enabled_delayed`,
        // `rendering_enabled_delayed2` and `mask.rendering_enabled()`, so each
        // assignment would write the value the field already holds, and the
        // state a fast→general dot boundary hands on is the same either way.
        //
        // Until v2.7.6 this block re-wrote them to `true`. Stated as the
        // invariant instead, so a future change to the guard that stops
        // guaranteeing it fails here in every debug and test build rather than
        // having the stores silently paper over it. Measured on its own in
        // v2.7.6 (core audit IMP-06, `docs/performance.md`): deleting the
        // stores is byte-identical and moves nothing, so this is a statement of
        // the invariant, not an optimisation.
        debug_assert!(
            self.prev_rendering_enabled
                && self.rendering_enabled_delayed
                && self.rendering_enabled_delayed2,
            "fast render path entered without a stably-enabled rendering history"
        );

        // Sprite-evaluation FSM (visible scanline) + isolated OAM data-bus model.
        self.tick_sprite_eval_per_dot();
        self.tick_oam_bus();

        // Background fetch pipeline: dots 1..=256 are all in the fetch window,
        // `phase = (dot - 1) & 7`.
        let phase = dot.wrapping_sub(1) & 7;
        // Phase 0: shift-register reload (reload gate == `bg_reload_render`).
        if phase == 0 {
            self.reload_bg_shift_regs();
        }
        // 2-cycle-ALE address-latch half (even phases).
        match phase {
            0 => self.ale_drive_nt(),
            2 => self.ale_drive_at(),
            4 => self.ale_drive_bg_lo(),
            6 => self.ale_drive_bg_hi(),
            _ => {}
        }
        // Read half (odd phases).
        match phase {
            1 => self.fetch_nt(bus),
            3 => self.fetch_at(bus),
            5 => self.fetch_bg_lo(bus),
            7 => self.fetch_bg_hi(bus),
            _ => {}
        }
        self.observe_bg_a12_lead(bus, phase);
        // Phase 7 (cycle 8 of the group): coarse-X increment. The dots
        // 321..=336 prefetch `<<= 8` is out of the 1..=256 range, so it never
        // applies here.
        if phase == 7 {
            self.inc_hori_v();
        }
        // Dot 256: vertical-V increment (with the 29→0 wrap-and-flip quirk).
        if dot == 256 {
            self.inc_vert_v();
        }

        // Pixel emission + BG shift. The shift gate `render_line && rendering`
        // is `true` throughout the covered window.
        self.emit_pixel();
        self.shift_bg();
        if dot == 256 {
            debug_assert!(self.spr_handover_due, "evaluation ends on this dot");
            self.hand_over_sprites();
        }
    }

    // ------------------------------------------------------------------
    // Background fetch + shift + increment helpers.
    // ------------------------------------------------------------------

    /// Fetch the nametable byte for the current `v`. Address: `$2000 |
    /// (v & 0x0FFF)`.
    ///
    /// MMC5 vertical split-screen: at the boundary of each 8-dot BG fetch
    /// group, the mapper is consulted via `bus.bg_split_state(...)`. If
    /// the current tile column falls within the alt region, the returned
    /// state supplies the synthesized NT / AT addresses, the alt fine-Y,
    /// and the 4 KiB CHR bank index. We latch it onto `bg_split_latch` for
    /// consumption by AT / BG-lo / BG-hi within the same fetch group.
    #[allow(clippy::cast_sign_loss)]
    #[inline]
    fn fetch_nt<B: PpuBus>(&mut self, bus: &mut B) {
        // Compute the (scanline_y, coarse_x) the alt region would be sampled
        // at. The pre-render line passes 0: its last two fetch groups are
        // visible line 0's first two tiles, and `MMC5.xhtml` gives the split
        // "a separate v-split scanline counter that resets to the vertical
        // scrolling value in $5201 each v-blank", so those tiles take row
        // `$5201 + 0`.
        //
        // v3.6.1: this used to test `self.scanline < 0`, but `scanline` holds
        // the region's pre-render line itself (261, or 311 on PAL and Dendy;
        // `PpuRegion::prerender_line`) and is never negative, so the pre-render
        // query passed 261 / 311 and line 0's first two split tiles came from
        // row `($5201 + 261) % 240` (or `+ 311`). Found by the MiSTer core's
        // v3.6.1 `mapper5window491` stimulus, whose split takes `$5201` = $23;
        // the core already took the pre-render line as 0.
        let scanline_y = if self.scanline == self.region.prerender_line() {
            0
        } else {
            self.scanline as u16
        };
        let coarse_x = self.v & 0x001F;
        // NOTE (v2.0.3 / ADR 0030, Option 1): the MMC5 vertical-split query stays
        // HERE at the read dot — its `split_chr_bank_latch` side effect (which
        // `nametable_fetch`/`chr_offset` read) is mapper-observable, and moving it
        // one dot earlier to a phase-0 ALE shifts the Uchuu Keibitai SDF split
        // rendering. Consequently the NT fetch's octal-latch load co-locates with
        // its read (via `ale_splice`'s not-armed path below) rather than a phase-0
        // ALE; the AT / pattern fetches ARE true two-dot ALEs. See the plan.
        self.bg_split_latch = bus.bg_split_state(scanline_y, coarse_x);

        let nt_addr = if let Some(split) = self.bg_split_latch {
            split.nt_addr
        } else {
            0x2000 | (self.v & 0x0FFF)
        };
        // v2.0.3 (ADR 0030, Option 1) — 2-cycle-ALE read half. For the common
        // (non-split) case the phase-0 NT ALE already drove the plain address and
        // loaded `octal_latch`, so `ale_splice` takes its armed path and the read
        // address is the true multiplexed splice `(address_bus & 0x3F00) |
        // octal_latch` — transparent for a coherent fetch, and the divergence
        // point for the delayed-`CopyV` "Hybrid Addresses" corruption. For an
        // MMC5-split fetch the phase-0 ALE drove the PLAIN address (the split
        // query lives HERE for its mapper-observable side effect), so disarm and
        // read `split.nt_addr` co-located instead — byte-identical to a coherent
        // fetch.
        let nt_addr = {
            if self.bg_split_latch.is_some() {
                self.ale_armed = false;
            }
            self.ale_splice(nt_addr)
        };
        self.nt_latch = self.read_vram(bus, nt_addr);
        // v2.3.2 "Lucid" — capture the address this tile's number came from. The
        // SPLICED address, i.e. the one actually driven, so a hybrid-address
        // corruption shows the address the hardware really read rather than the
        // one it meant to. Telemetry only.
        #[cfg(feature = "debug-hooks")]
        {
            self.prov_nt_pending = nt_addr;
        }
        // Data phase: drive the byte just read back onto the multiplexed bus's low
        // 8 bits (AD7-0). Behavior-neutral (the next fetch's ALE overwrites it).
        self.ale_drive_data(self.nt_latch);
        // Latch any per-tile extended-attribute info (MMC5 ExGrafix). Skip
        // when split is active: the alt region uses standard 4-bit AT
        // semantics, not ExGrafix.
        self.ex_attr_latch = if self.bg_split_latch.is_some() {
            None
        } else {
            bus.peek_ex_attribute(self.v)
        };
    }

    /// Fetch the attribute byte for the current `v`. Address:
    /// `$23C0 | (v & 0x0C00) | ((v >> 4) & 0x38) | ((v >> 2) & 0x07)`.
    #[inline]
    fn fetch_at<B: PpuBus>(&mut self, bus: &mut B) {
        // Split active: use the alt AT address and recover coarse-X / coarse-Y
        // from the latched split state's NT address (where coarse-X = bits
        // 0..=4, coarse-Y = bits 5..=9).
        if let Some(split) = self.bg_split_latch {
            let at_addr = split.at_addr;
            // v2.0.3 (ADR 0030, Option 1) — 2-cycle-ALE read half (split AT path):
            // splice / consume the ALE arm so it can't leak to the next fetch.
            let at_addr = self.ale_splice(at_addr);
            let byte = self.read_vram(bus, at_addr);
            // v2.3.2 "Lucid" — the split's own attribute address, which the
            // standard `$23C0 | ...` arithmetic cannot reproduce. This branch is
            // exactly why the record carries `at` instead of deriving it.
            #[cfg(feature = "debug-hooks")]
            {
                self.prov_at_pending = at_addr;
            }
            self.ale_drive_data(byte);
            let coarse_x = (split.nt_addr & 0x001F) as u8;
            let coarse_y = ((split.nt_addr >> 5) & 0x001F) as u8;
            let shift = ((coarse_y & 0x02) << 1) | (coarse_x & 0x02);
            self.at_latch = (byte >> shift) & 0x03;
            return;
        }
        let v = self.v;
        // The attribute address from the live `v`, through the same
        // live-bus splice as every other read (`ale_splice`): when a delayed
        // `$2006` copy lands between this fetch's ALE and read halves, the
        // read takes the new `v`'s high bits with the low byte the ALE
        // latched, exactly as the nametable read does ("Hybrid Addresses").
        //
        // v3.6.2 briefly gave this read the address its own ALE drove (an
        // ADR 0030 amendment of 2026-11-05) to remove *Rad Racer*'s dash in
        // the sand on line 139. That diagnosis was wrong: the dash comes
        // from the NAMETABLE read's hybrid (`$23FA`, an attribute-table
        // byte used as a tile number, drawn as backdrop), and with the rule
        // it was still drawn on 68-73 of 800 race frames, only grey instead
        // of sky-coloured. The maintainer withdrew the rule the same day
        // (2026-11-06, ADR 0030's withdrawal note). *Rad Racer* is handled
        // instead by the per-game coherent mid-line copy correction
        // (`coherent_midline_copy`), which departs from hardware on purpose
        // and only for that game.
        let at_addr = 0x23C0 | (v & 0x0C00) | ((v >> 4) & 0x38) | ((v >> 2) & 0x07);
        // v2.0.3 (ADR 0030, Option 1) — 2-cycle-ALE read half (normal AT path).
        let at_addr = self.ale_splice(at_addr);
        let byte = self.read_vram(bus, at_addr);
        // v2.3.2 "Lucid" — see the split branch above.
        #[cfg(feature = "debug-hooks")]
        {
            self.prov_at_pending = at_addr;
        }
        self.ale_drive_data(byte);
        // Pick the 2-bit attribute based on coarse-X[1] and coarse-Y[1].
        let coarse_x = (v & 0x1F) as u8;
        let coarse_y = ((v >> 5) & 0x1F) as u8;
        let shift = ((coarse_y & 0x02) << 1) | (coarse_x & 0x02);
        let standard_palette = (byte >> shift) & 0x03;
        // ExGrafix override: replace the 2-bit palette with the per-tile
        // value latched at NT-fetch time.
        self.at_latch = self
            .ex_attr_latch
            .map_or(standard_palette, |ex| ex.palette & 0x03);
    }

    /// Fetch BG pattern low byte for the current `nt_latch` + fine-Y of `v`.
    ///
    /// In MMC5 `ExGrafix` mode the mapper has internally latched a per-tile
    /// 4 KiB CHR bank from the most recent `peek_ex_attribute` call; it
    /// will resolve this `addr` against that bank rather than the standard
    /// BG bank registers. No address-bus rerouting required.
    ///
    /// In MMC5 vertical split-screen mode the mapper has likewise latched
    /// the `$5202` 4 KiB CHR bank from the most recent `bg_split_state`
    /// call, and the alt fine-Y replaces `v`'s fine-Y.
    #[inline]
    fn fetch_bg_lo<B: PpuBus>(&mut self, bus: &mut B) {
        let bg_table = u16::from(self.ctrl.contains(PpuCtrl::BG_PATTERN_HIGH)) << 12;
        let fine_y = self
            .bg_split_latch
            .map_or((self.v >> 12) & 0x07, |s| u16::from(s.fine_y) & 0x07);
        let addr = bg_table | (u16::from(self.nt_latch) << 4) | fine_y;
        self.observe_a12_addr(bus, addr);
        // v2.0.3 (ADR 0030, Option 1) — 2-cycle-ALE read half: A12 above stays on the
        // INTENDED `addr`; only the DATA read address goes through the ALE splice
        // (stale-latch "ALE + Read"). `addr` itself is preserved for the hd-pack
        // tile-base latch below.
        let read_addr = self.ale_splice(addr);
        self.bg_lo_latch = self.read_vram(bus, read_addr);
        // v2.3.2 "Lucid" — the pattern ROW address (fine-Y kept, unlike the
        // `hd-pack` latch below which masks it off to get the 16-byte tile base):
        // provenance answers "which CHR byte fed THIS pixel", which is a row, not
        // a tile. The SPLICED address again, so a hybrid-address corruption shows
        // what was really read.
        #[cfg(feature = "debug-hooks")]
        {
            self.prov_bg_latch = ProvBgAddrs {
                nt: self.prov_nt_pending,
                at: self.prov_at_pending,
                pattern: read_addr,
            };
        }
        self.ale_drive_data(self.bg_lo_latch);
        // v1.2.0 C3 (hd-pack): latch the tile's address for this fetch group, the
        // row in its low bits (v3.8.3). Promoted into the `hd_bg_addr_*` queue at the
        // next shifter reload so it tracks the BG pattern shifters tile-for-tile.
        // Output-only; no new VRAM read, no A12.
        #[cfg(feature = "hd-pack")]
        if self.hd_armed {
            self.hd_bg_addr_latch = addr;
            // CHR-ROM absolute tile index (offset/16), or the CHR-RAM sentinel.
            self.hd_bg_idx_latch = bus.chr_phys(addr).map_or(HD_CHR_RAM, |o| o / 16);
            self.hd_bg_con_latch = self.hd_place(bus, addr, self.hd_bg_idx_latch);
        }
    }

    /// Fetch BG pattern high byte (offset +8 from the low fetch).
    #[inline]
    fn fetch_bg_hi<B: PpuBus>(&mut self, bus: &mut B) {
        let bg_table = u16::from(self.ctrl.contains(PpuCtrl::BG_PATTERN_HIGH)) << 12;
        let fine_y = self
            .bg_split_latch
            .map_or((self.v >> 12) & 0x07, |s| u16::from(s.fine_y) & 0x07);
        let addr = bg_table | (u16::from(self.nt_latch) << 4) | 0x08 | fine_y;
        self.observe_a12_addr(bus, addr);
        // v2.0.3 (ADR 0030, Option 1) — 2-cycle-ALE read half (see `fetch_bg_lo`):
        // A12 above stays on the INTENDED `addr`; only the DATA read address goes
        // through the ALE splice (stale-latch "ALE + Read").
        let read_addr = self.ale_splice(addr);
        self.bg_hi_latch = self.read_vram(bus, read_addr);
        self.ale_drive_data(self.bg_hi_latch);
    }

    // === v2.0.3 (ADR 0030, Option 1) — 2-cycle-ALE fetch model ===============
    //
    // A genuine two-dot VRAM transaction. The attribute + pattern fetches' EVEN
    // dot (the ALE half, phases 2/4/6) drives the full 14-bit address onto
    // `address_bus` and captures its low byte into `octal_latch` via
    // [`Self::drive_bus`]; the following ODD dot (the read half, phases 3/5/7 —
    // the existing `fetch_*`) resolves the effective address through
    // [`Self::ale_splice`] and drives the DATA byte back onto the low bus via
    // [`Self::ale_drive_data`]. For a coherent fetch the address the ALE drove
    // equals the address the read would compute (`v` is constant across the 8-dot
    // group's phases 0..=6; the coarse-X increment is at phase 7 AFTER the read),
    // so the splice returns the intended address and this is behavior-neutral.
    //
    // The NAMETABLE fetch is the exception: its MMC5 vertical-split query
    // (`bg_split_state`, whose `split_chr_bank_latch` side effect
    // `nametable_fetch`/`chr_offset` read) is mapper-observable and must fire at
    // the read dot (phase 1), so the NT octal-latch load co-locates with the read
    // via `ale_splice`'s not-armed path (there is no phase-0 NT ALE); the NT ALE
    // (`ale_drive_nt`) still drives the plain address so the latch naturally
    // carries the one-tile-ahead NT-low the "Hybrid Addresses" corruption needs.

    /// ALE half of the nametable fetch (phase 0). Drives the PLAIN nametable
    /// address `0x2000 | (v & 0x0FFF)` and loads the octal latch with its low
    /// byte — a true two-dot ALE for the common (non-split) case, which is what
    /// lets `octal_latch` naturally carry the one-tile-ahead NT-low the "Hybrid
    /// Addresses" corruption needs. The MMC5-split query is deferred to the read
    /// dot (phase 1, `fetch_nt`); when it turns out split-active, `fetch_nt`
    /// disarms this ALE and reads the synthesized `split.nt_addr` co-located.
    const fn ale_drive_nt(&mut self) {
        let nt_addr = 0x2000 | (self.v & 0x0FFF);
        self.drive_bus(nt_addr, false);
    }

    /// ALE half of the attribute fetch (phase 2). Uses the `bg_split_latch`
    /// already set by the nametable read at phase 1.
    const fn ale_drive_at(&mut self) {
        let at_addr = if let Some(split) = self.bg_split_latch {
            split.at_addr
        } else {
            let v = self.v;
            0x23C0 | (v & 0x0C00) | ((v >> 4) & 0x38) | ((v >> 2) & 0x07)
        };
        self.drive_bus(at_addr, false);
    }

    /// ALE half of the BG pattern-low fetch (phase 4). Uses `nt_latch` (set at
    /// the phase-1 nametable read) and `v`'s fine-Y (or the split fine-Y).
    fn ale_drive_bg_lo(&mut self) {
        let bg_table = u16::from(self.ctrl.contains(PpuCtrl::BG_PATTERN_HIGH)) << 12;
        let fine_y = self
            .bg_split_latch
            .map_or((self.v >> 12) & 0x07, |s| u16::from(s.fine_y) & 0x07);
        let addr = bg_table | (u16::from(self.nt_latch) << 4) | fine_y;
        self.drive_bus(addr, true);
    }

    /// ALE half of the BG pattern-high fetch (phase 6). Same as the low plane
    /// with bit 3 set (the +8 byte offset).
    fn ale_drive_bg_hi(&mut self) {
        let bg_table = u16::from(self.ctrl.contains(PpuCtrl::BG_PATTERN_HIGH)) << 12;
        let fine_y = self
            .bg_split_latch
            .map_or((self.v >> 12) & 0x07, |s| u16::from(s.fine_y) & 0x07);
        let addr = bg_table | (u16::from(self.nt_latch) << 4) | 0x08 | fine_y;
        self.drive_bus(addr, true);
    }

    /// Drive a full 14-bit fetch address onto the multiplexed bus (the ALE
    /// half): `address_bus` takes the whole address and the 74LS373 octal latch
    /// captures A7-A0. Arms `ale_armed` for the matching read half.
    ///
    /// `is_pattern` marks the two BG-pattern ALEs (phases 4/6). While the "ALE +
    /// Read" freeze (`pattern_latch_stale`) is pending — a `$2007`-read ALE
    /// overlapped the fetch cadence and froze `octal_latch` on the read's DATA
    /// byte — the latch is NOT reloaded (the frozen DATA byte survives across any
    /// intervening ALE); the first pattern ALE afterwards consumes the flag, so
    /// its read splices `(PAR high 6):(stale DATA low 8)` = `$0FFF`.
    const fn drive_bus(&mut self, addr: u16, is_pattern: bool) {
        self.address_bus = addr;
        if self.pattern_latch_stale {
            if is_pattern {
                self.pattern_latch_stale = false;
            }
        } else {
            self.octal_latch = (addr & 0xFF) as u8;
        }
        self.ale_armed = true;
    }

    /// Resolve a fetch's effective read address through the multiplexed bus (the
    /// read half). When a real ALE preceded this read (`ale_armed`), the address
    /// is the splice of the ALE-driven high 6 bits with the latched low 8:
    /// `(address_bus & 0x3F00) | octal_latch` — transparent for a coherent fetch
    /// (Phase 1), the divergence point for the Phase-3 corruptions. With NO
    /// preceding ALE (the dot-337-340 garbage nametable fetches), drive + latch
    /// `intended` in place so the read stays behavior-neutral.
    #[allow(clippy::missing_const_for_fn)] // u16::from is not yet const-stable
    fn ale_splice(&mut self, intended: u16) -> u16 {
        if self.ale_armed {
            self.ale_armed = false;
            // v2.3.6 — high 6 bits from `intended` (recomputed from the LIVE `v` at
            // the read dot), not from the ALE-time `address_bus` snapshot. Upstream
            // AccuracyCoin's commentary was rewritten to say the address bus is
            // driven EVERY ppu cycle and its upper 6 bits track `v`, so the hybrid
            // address is what a continuously-driven bus produces when `v` moves
            // between a fetch's ALE half and its read half. Behaviour-neutral for a
            // coherent fetch: `v` unchanged => `intended` == the driven address.
            let effective = (intended & 0x3F00) | u16::from(self.octal_latch);
            // Diagnostic: record any read whose spliced effective address diverges
            // from the intended one (the two corruptions) for the TriCNES per-dot
            // cross-diff. `push` self-filters to scanlines 2-5, so this is cheap.
            if effective != intended {
                octal_trace::push(
                    if intended >= 0x2000 {
                        octal_trace::K_HYBRID
                    } else {
                        octal_trace::K_STALE
                    },
                    self.frame,
                    self.scanline,
                    self.dot,
                    u32::from(effective),
                );
            }
            effective
        } else {
            self.address_bus = intended;
            self.octal_latch = (intended & 0xFF) as u8;
            intended
        }
    }

    /// Data half of a VRAM access: drive the byte just read back onto the
    /// multiplexed bus's low 8 bits (AD7-0). `octal_latch` is NOT refreshed here
    /// (the 74LS373 latch holds the ADDRESS low from the ALE) — that retention is
    /// what a `$2007`-read ALE overlap exploits (the "ALE + Read" corruption). It
    /// is otherwise transparent: the next fetch's ALE overwrites `address_bus`
    /// wholesale.
    #[allow(clippy::missing_const_for_fn)] // u16::from is not yet const-stable
    fn ale_drive_data(&mut self, data: u8) {
        self.address_bus = (self.address_bus & 0xFF00) | u16::from(data);
    }

    /// Shift the BG pattern and attribute shift registers by one bit.
    ///
    /// All four registers are 16-bit and advance in lockstep so the
    /// attribute palette tracks the same tile column as the pattern bits.
    const fn shift_bg(&mut self) {
        self.bg_shift_lo <<= 1;
        self.bg_shift_hi <<= 1;
        self.at_shift_lo <<= 1;
        self.at_shift_hi <<= 1;
        // v2.0 Phase 6 (mc-ppu-subpos): BG-shifter SERIAL-IN. Per nesdev "PPU
        // signals", the bit shifted into the pattern shifters from the right is
        // a constant 0 for the LOW plane and a constant 1 for the HIGH plane.
        // It is normally invisible: the dot%8==1 reload overwrites bits 0-7
        // every 8 shifts, so the injected '1' never reaches the output bits
        // 8-15 before being washed (=> framebuffer byte-identical for normal
        // rendering, oracle-safe). It surfaces ONLY when a precisely-timed
        // `$2001` render-toggle SKIPS a reload while shifting continues, drawing
        // opaque BG pixels on an all-translucent nametable (AccuracyCoin "BG
        // Serial In"). The attribute shifters have no serial-in (the test only
        // needs a non-transparent pattern bit, not a specific palette).
        {
            self.bg_shift_hi |= 1;
        }
    }

    /// Pre-fetch (dots 328 / 336) byte shift: advance all four BG shift
    /// registers by 8 bits in lockstep, moving the just-reloaded tile
    /// data from bits 0-7 to bits 8-15 and clearing bits 0-7 for the next
    /// reload. This substitutes for the per-cycle `shift_bg` that does not
    /// run during the dots 321-336 pre-fetch region. The attribute
    /// registers MUST shift identically to the pattern registers here —
    /// omitting them was the 086ce4d left-edge palette regression.
    #[inline]
    const fn prefetch_shift_bg_regs(&mut self) {
        self.bg_shift_lo <<= 8;
        self.bg_shift_hi <<= 8;
        self.at_shift_lo <<= 8;
        self.at_shift_hi <<= 8;
        // v1.2.0 C3 (hd-pack): the `<<= 8` promotes the low (next) tile into the
        // high (displayed) byte — mirror the address queue. Telemetry only.
        #[cfg(feature = "hd-pack")]
        if self.hd_armed {
            self.hd_bg_addr_cur = self.hd_bg_addr_next;
            self.hd_bg_idx_cur = self.hd_bg_idx_next;
            self.hd_bg_con_cur = self.hd_bg_con_next;
        }
        // v2.3.2 "Lucid": same promotion for the provenance cascade.
        //
        // A/B'd rather than assumed. For the VISIBLE region this is redundant —
        // every displayed tile passes through a `reload_bg_shift_regs` that
        // overwrites `cur` from `next` anyway, and the provenance test passes
        // identically with this removed. It is kept because this function is also
        // called on the rendering-DISABLE edge (dots 329-336) to complete a
        // frozen group's pending shift, and there pixels can be emitted from the
        // shifters before any further reload — so mirroring the shift is what
        // keeps the reported tile matching the one actually on screen.
        #[cfg(feature = "debug-hooks")]
        {
            self.prov_bg_cur = self.prov_bg_next;
        }
    }

    /// Reload the low bytes of the BG pattern and attribute shift
    /// registers from the latched fetch bytes.
    ///
    /// The 2-bit attribute is constant across all 8 pixels of a tile, so
    /// each attribute bit is expanded to a full `0xFF`/`0x00` byte into
    /// bits 0-7 — the same low-byte slot the pattern bytes occupy. This
    /// keeps the attribute shifter bit-for-bit aligned with the pattern
    /// shifters through both the per-cycle shifts (dots 1-256) and the
    /// pre-fetch `<<= 8` (dots 328 / 336).
    #[inline]
    const fn reload_bg_shift_regs(&mut self) {
        self.bg_shift_lo = (self.bg_shift_lo & 0xFF00) | self.bg_lo_latch as u16;
        self.bg_shift_hi = (self.bg_shift_hi & 0xFF00) | self.bg_hi_latch as u16;
        let at_lo = if (self.at_latch & 0x01) != 0 {
            0xFF
        } else {
            0x00
        };
        let at_hi = if (self.at_latch & 0x02) != 0 {
            0xFF
        } else {
            0x00
        };
        self.at_shift_lo = (self.at_shift_lo & 0xFF00) | at_lo;
        self.at_shift_hi = (self.at_shift_hi & 0xFF00) | at_hi;
        // v1.2.0 C3 (hd-pack): mirror the pattern reload — the prior `next`
        // tile is now in the high byte (displayed), and the freshly-latched
        // tile fills the low byte. Telemetry only; no state effect.
        #[cfg(feature = "hd-pack")]
        if self.hd_armed {
            self.hd_bg_addr_cur = self.hd_bg_addr_next;
            self.hd_bg_addr_next = self.hd_bg_addr_latch;
            self.hd_bg_idx_cur = self.hd_bg_idx_next;
            self.hd_bg_con_cur = self.hd_bg_con_next;
            self.hd_bg_idx_next = self.hd_bg_idx_latch;
            self.hd_bg_con_next = self.hd_bg_con_latch;
        }
        // v2.3.2 "Lucid": same promotion for the provenance address cascade —
        // one struct copy per stage, so the three addresses cannot drift apart.
        #[cfg(feature = "debug-hooks")]
        {
            self.prov_bg_cur = self.prov_bg_next;
            self.prov_bg_next = self.prov_bg_latch;
        }
    }

    /// Increment coarse X with nametable-X wrap.
    ///
    /// Note: this is an internal loopy-register increment.  It does NOT
    /// drive the PPU address bus, so it must not emit A12 transitions —
    /// the address bus stays on the last-fetched address (BG-high) until
    /// the next fetch.  An earlier version of this code called
    /// `observe_a12` here, which spuriously interpreted `v`'s fine-Y bit
    /// 0 as A12 and produced ~16 false A12 rising edges per scanline,
    /// breaking MMC3's IRQ count (which expects exactly 1 rise per
    /// rendered scanline, at PPU dot ~260, with standard pattern-table
    /// layout).
    const fn inc_hori_v(&mut self) {
        if (self.v & 0x001F) == 31 {
            self.v &= !0x001F;
            self.v ^= 0x0400;
        } else {
            self.v += 1;
        }
    }

    /// Increment fine Y, with the 29->0 wrap-and-flip-nametable-Y quirk.
    ///
    /// Same A12 caveat as [`Self::inc_hori_v`]: this is an internal
    /// register increment, not an address-bus driver.
    const fn inc_vert_v(&mut self) {
        if (self.v & 0x7000) == 0x7000 {
            self.v &= !0x7000;
            let mut y = (self.v & 0x03E0) >> 5;
            if y == 29 {
                y = 0;
                self.v ^= 0x0800;
            } else if y == 31 {
                y = 0;
            } else {
                y += 1;
            }
            self.v = (self.v & !0x03E0) | (y << 5);
        } else {
            self.v += 0x1000;
        }
    }

    /// Copy horizontal bits of `t` into `v` (bits 0-4 + 10).
    const fn copy_hori_t_to_v(&mut self) {
        self.v = (self.v & !0x041F) | (self.t & 0x041F);
    }

    /// Copy vertical bits of `t` into `v` (bits 5-9 + 11-14).
    const fn copy_vert_t_to_v(&mut self) {
        self.v = (self.v & !0x7BE0) | (self.t & 0x7BE0);
    }

    // ------------------------------------------------------------------
    // Pixel emission.
    // ------------------------------------------------------------------

    /// Emit one pixel into the framebuffer at the current `(scanline, dot)`.
    #[allow(clippy::cast_sign_loss)]
    #[allow(clippy::too_many_lines)] // + the ppu-sprite-shifter-counter X-counter/shift loop
    fn emit_pixel(&mut self) {
        let pixel_x = self.dot - 1;
        let pixel_y = self.scanline as u16; // already validated >= 0 by caller
        let fx = self.x;
        // BG pixel (bits 0-1 = pattern, bits 2-3 = palette)
        let (bg_idx, bg_pal) = if self.mask.contains(PpuMask::SHOW_BG)
            && (pixel_x >= 8 || self.mask.contains(PpuMask::SHOW_BG_LEFT))
        {
            let mask = 0x8000u16 >> fx;
            let p0 = u8::from((self.bg_shift_lo & mask) != 0);
            let p1 = u8::from((self.bg_shift_hi & mask) != 0);
            let idx = (p1 << 1) | p0;
            let a0 = u8::from((self.at_shift_lo & mask) != 0);
            let a1 = u8::from((self.at_shift_hi & mask) != 0);
            (idx, (a1 << 1) | a0)
        } else {
            (0, 0)
        };

        // Sprite pixel evaluation (Sprint 2-3).
        let mut spr_idx: u8 = 0;
        let mut spr_pal: u8 = 0;
        let mut spr_priority_front = false;
        let mut spr_zero_pixel = false;
        #[cfg(any(feature = "hd-pack", feature = "debug-hooks"))]
        let mut spr_slot: usize = 0;
        // v1.8.9 — every opaque sprite covering this pixel (slot indices), for the
        // HD-pack multi-sprite conditions. Collected but never consulted by the
        // winner logic below, so the framebuffer stays byte-identical.
        #[cfg(feature = "hd-pack")]
        let mut hd_sprites: [usize; 4] = [0; 4];
        #[cfg(feature = "hd-pack")]
        let mut hd_spr_n: usize = 0;
        let sprites_active = self.mask.contains(PpuMask::SHOW_SPRITE)
            && (pixel_x >= 8 || self.mask.contains(PpuMask::SHOW_SPRITE_LEFT));
        if sprites_active {
            for i in 0..self.spr_count as usize {
                // v2.0 (ppu-sprite-shifter-counter): a sprite emits when its
                // X-counter is 0 OR it is in the persistent halted state. The
                // `spr_x == 0` term keeps the legacy px-0 emit timing (an X=0
                // sprite re-armed at dot 339 must emit at px 0, not px 1 — else a
                // spurious Sprite-0-Hit test-8 hit), while `spr_halted` carries
                // Stale Sprite t5/6. Default build: the legacy `spr_x == 0`.
                let emit_active = self.spr_x[i] == 0 || self.spr_halted[i];
                if !emit_active {
                    continue;
                }
                let lo = u8::from((self.spr_shift_lo[i] & 0x80) != 0);
                let hi = u8::from((self.spr_shift_hi[i] & 0x80) != 0);
                let val = (hi << 1) | lo;
                if val == 0 {
                    continue;
                }
                // hd-pack: record every opaque sprite covering this pixel.
                #[cfg(feature = "hd-pack")]
                if self.hd_armed && hd_spr_n < 4 {
                    hd_sprites[hd_spr_n] = i;
                    hd_spr_n += 1;
                }
                // The first opaque sprite (priority order) is the VISIBLE winner;
                // `spr_idx == 0` gates it so only the first sets the render state.
                if spr_idx == 0 {
                    spr_idx = val;
                    spr_pal = self.spr_attr[i] & 0x03;
                    spr_priority_front = (self.spr_attr[i] & 0x20) == 0;
                    #[cfg(any(feature = "hd-pack", feature = "debug-hooks"))]
                    {
                        spr_slot = i;
                    }
                    if i == 0 && self.spr_zero_in_line {
                        spr_zero_pixel = true;
                    }
                }
                // Stop at the winner, unless the HD-pack telemetry is armed: then
                // keep scanning to collect the hidden sprites above (which never
                // touch the winner state, so the framebuffer is unchanged).
                #[cfg(feature = "hd-pack")]
                if self.hd_armed {
                    continue;
                }
                break;
            }
        }
        // v3.1.0 (`T-SPRITE-LIMIT`): the sprites beyond the eighth, only where
        // none of the eight hardware sprites is opaque (they have the higher
        // OAM indexes, so the lower priority). Never sprite 0, so never a hit.
        // `spr_extra_count` is 0 unless the option is on. Armed HD telemetry also
        // scans them under a hardware sprite, for its list of covering sprites.
        #[cfg(feature = "hd-pack")]
        let scan_extra = spr_idx == 0 || (self.hd_armed && hd_spr_n < 4);
        #[cfg(not(feature = "hd-pack"))]
        let scan_extra = spr_idx == 0;
        if self.spr_extra_count != 0 && scan_extra && sprites_active {
            for e in 0..usize::from(self.spr_extra_count) {
                let off = pixel_x.wrapping_sub(u16::from(self.spr_extra_x[e]));
                if off >= 8 {
                    continue;
                }
                let bit = 7 - off;
                let lo = (self.spr_extra_lo[e] >> bit) & 1;
                let hi = (self.spr_extra_hi[e] >> bit) & 1;
                let val = (hi << 1) | lo;
                if val != 0 {
                    #[cfg(feature = "hd-pack")]
                    if self.hd_armed && hd_spr_n < 4 {
                        hd_sprites[hd_spr_n] = 8 + e;
                        hd_spr_n += 1;
                    }
                    if spr_idx == 0 {
                        spr_idx = val;
                        spr_pal = self.spr_extra_attr[e] & 0x03;
                        spr_priority_front = (self.spr_extra_attr[e] & 0x20) == 0;
                        // Past the eight hardware slots, so that no telemetry
                        // takes it for one of them.
                        #[cfg(any(feature = "hd-pack", feature = "debug-hooks"))]
                        {
                            spr_slot = 8 + e;
                        }
                    }
                    // On for the covering list, until it is full.
                    #[cfg(feature = "hd-pack")]
                    if self.hd_armed && hd_spr_n < 4 {
                        continue;
                    }
                    break;
                }
            }
        }

        // Combine BG + sprite per priority.
        //
        // v2.3.2 "Lucid": the priority chain now yields the palette ADDRESS and
        // the single `read_palette` happens after it, instead of each arm reading
        // inline. Semantically identical, and it makes the address available to
        // the provenance record below — so the panel reports the exact `$3Fxx`
        // this pixel came from, including the `$3F10` family pre-mirroring and
        // the rendering-disabled backdrop-override address, rather than
        // re-deriving it from the priority result and getting the corners wrong.
        let pal_addr: u16 = if bg_idx == 0 && spr_idx == 0 {
            // Universal background ($3F00) — EXCEPT the palette backdrop-override
            // (F1.1): with rendering DISABLED and the VRAM address `v` pointing
            // into palette space ($3F00-$3FFF), the palette's shared address line
            // is driven by `v`, so hardware outputs the color at `v & 0x1F`
            // INSTEAD of the backdrop (`NESdev` "PPU palettes"; Mesen2 `NesPpu.cpp`
            // / ares output stage). This is a DISPLAY artifact only — palette RAM
            // is not mutated. It cannot fire while rendering is enabled: there
            // the fetch pipeline owns `v` and this branch means a transparent
            // pixel, which is the genuine backdrop. `read_palette` applies the
            // $10/$14/$18/$1C mirror + greyscale, so the override is mirror- and
            // greyscale-correct with no extra handling.
            if !self.mask.rendering_enabled() && (self.v & 0x3F00) == 0x3F00 {
                0x3F00 | (self.v & 0x1F)
            } else {
                0x3F00
            }
        } else if bg_idx == 0 {
            0x3F10 | (u16::from(spr_pal) << 2) | u16::from(spr_idx)
        } else if spr_idx == 0 {
            0x3F00 | (u16::from(bg_pal) << 2) | u16::from(bg_idx)
        } else {
            // Both opaque. Sprite-0 hit detection (constraints per nesdev).
            if spr_zero_pixel
                && pixel_x < 255
                && !(pixel_x < 8
                    && (!self.mask.contains(PpuMask::SHOW_BG_LEFT)
                        || !self.mask.contains(PpuMask::SHOW_SPRITE_LEFT)))
            {
                self.status.insert(PpuStatus::SPRITE_ZERO_HIT);
            }
            if spr_priority_front {
                0x3F10 | (u16::from(spr_pal) << 2) | u16::from(spr_idx)
            } else {
                0x3F00 | (u16::from(bg_pal) << 2) | u16::from(bg_idx)
            }
        };
        // One read at the end instead of one per arm. `read_palette` is a pure
        // read (the greyscale mask it consults is not touched by the sprite-0-hit
        // insert above), so hoisting it out of the branches is behaviour-
        // preserving as well as what clippy's `branches_sharing_code` wants.
        let final_idx = self.read_palette(pal_addr) & 0x3F;

        // Write RGBA8 to framebuffer.
        let px = (pixel_y as usize) * 256 + pixel_x as usize;
        let off = px * 4;
        // v2.8.0 Phase 4 — route through the precomputed
        // `(emphasis << 6) | color` lookup (built from the same pure
        // `palette_color_to_rgba`, so byte-identical to the old per-pixel
        // call for both the 2C02 composite default and the Vs./PC10 RGB
        // palettes) and store all four bytes with one bounds-checked slice
        // copy instead of four indexed stores.
        // v3.1.0 (`T-PAL-EMPHASIS`): the index is the PHYSICAL tint (bit 0
        // red, bit 1 green, bit 2 blue). PPUMASK bit 5 is red on the NTSC 2C02
        // and GREEN on the PAL 2C07 and the Dendy, bit 6 the reverse (NESdev
        // "Colour emphasis"), so those two exchange off NTSC. The region is
        // fixed per console, so the branch is constant.
        let lut_idx = self.cached_emph_offset | usize::from(final_idx);
        let rgba = self.rgba_lut[lut_idx];
        self.framebuffer[off..off + 4].copy_from_slice(&rgba);
        // Parallel palette-index output for the `NES_NTSC` composite filter
        // (T-110-A1). Same `(emphasis << 6) | colour` value, in index space;
        // `off` is the RGBA byte offset, so `off >> 2` is the pixel index.
        // NOTE (v2.3.1 G4): making this store conditional on a consumer wanting
        // it was measured by deleting it outright — the ceiling any opt-in gate
        // could reach — and the ceiling is ZERO on the shipped configuration.
        // `perf` attributes ~0.78% to this line, but a line's sample share is not
        // its marginal cost: this is a sequential `u16` store the store buffer
        // absorbs off the critical path, so removing it frees nothing and the
        // samples simply redistribute. Not worth the correctness hazard of
        // gating a buffer the NTSC filter, the mobile API, `fast_dotloop_diff`
        // and a unit test all read. See `docs/performance.md`.
        self.index_framebuffer[px] = lut_idx as u16;

        // v1.2.0 C3 (hd-pack): record the CHR tile that produced this pixel, while
        // a host wants it (v3.8.2). Out of line, so that the unarmed cost here is
        // one predicted branch and none of the record's code.
        #[cfg(feature = "hd-pack")]
        if self.hd_armed {
            self.record_hd_pixel(&HdPixel {
                x: pixel_x,
                px,
                bg_idx,
                bg_pal,
                spr_idx,
                spr_pal,
                spr_priority_front,
                spr_slot,
                covering: hd_sprites,
                covering_n: hd_spr_n,
            });
        }

        // v3.8.2 (S2.1) — which OAM entry drew this pixel, when a sprite won it.
        // The same condition as `final_idx` above, with the arm flag first.
        #[cfg(feature = "debug-hooks")]
        if self.owner_armed {
            if spr_idx != 0 && (bg_idx == 0 || spr_priority_front) {
                let pixel = crate::provenance::SpriteOwnerPixel {
                    x: pixel_x as u8,
                    y: pixel_y as u8,
                    owner: self.sprite_owner(spr_slot),
                    index: lut_idx as u16,
                };
                if let Some(capture) = self.owner_capture.as_mut() {
                    capture.push(pixel);
                }
            }
            // S2.3: the scroll of this line, once a line. With rendering off nothing is
            // fetched, and `prov_bg_cur` is some earlier line's.
            if pixel_x == crate::provenance::LineScroll::X
                && self
                    .mask
                    .intersects(PpuMask::SHOW_BG | PpuMask::SHOW_SPRITE)
            {
                let line = crate::provenance::LineScroll {
                    nt_addr: self.prov_bg_cur.nt,
                    fine_x: fx,
                    // The row that was fetched, which in an MMC5 split is not `v`'s.
                    fine_y: (self.prov_bg_cur.pattern & 7) as u8,
                };
                if let Some(capture) = self.owner_capture.as_mut() {
                    capture.set_line(pixel_y as usize, line);
                }
            }
        }

        // v2.3.2 "Lucid" phase 2 — the per-pixel causal record.
        //
        // Guarded on a plain `bool` rather than `prov_frame.is_some()`: this runs
        // 61,440 times a frame in one of the two hottest functions in the
        // emulator, so the unarmed cost is one predicted branch on an already-hot
        // cache line instead of an `Option` discriminant behind a pointer chase.
        // Everything recorded is already computed above or carried in the
        // fetch-time cascade — no new VRAM reads, no new arithmetic on the
        // shipped path — so the framebuffer and all timing are byte-identical
        // whether provenance is armed or not.
        #[cfg(feature = "debug-hooks")]
        if self.prov_armed {
            use crate::provenance::{PATTERN_ADDR_NONE, PixelLayer, PixelProvenance};
            // The same condition `final_idx` encoded above: a sprite is visible
            // iff it is opaque AND (the BG is transparent OR it has front
            // priority). Re-deriving it here rather than threading a flag keeps
            // the shipped path free of a variable that only telemetry reads.
            let shows_sprite = spr_idx != 0 && (bg_idx == 0 || spr_priority_front);
            let layer = if shows_sprite {
                PixelLayer::Sprite
            } else if bg_idx != 0 {
                PixelLayer::Background
            } else {
                PixelLayer::Backdrop
            };
            // The tile this pixel is of: fine X past the shown one's last column is in the
            // next (v3.8.3; the HD records always chose so).
            let shown = if (pixel_x & 7) + u16::from(fx) < 8 {
                self.prov_bg_cur
            } else {
                self.prov_bg_next
            };
            let rec = PixelProvenance {
                scanline: self.scanline,
                dot: self.dot,
                layer,
                palette_addr: pal_addr,
                palette_index: u8::try_from(palette_index(pal_addr)).unwrap_or(0),
                color: final_idx,
                color_mask: self.mask.bits() & 0xE1,
                // The DISPLAYED tile's addresses, from the cascade — `v` has
                // already advanced two tiles past this pixel.
                nt_addr: shown.nt,
                at_addr: shown.at,
                pattern_addr: match layer {
                    PixelLayer::Sprite if spr_slot < 8 => self.prov_spr_addr[spr_slot],
                    PixelLayer::Sprite => self.prov_extra_addr[spr_slot - 8],
                    PixelLayer::Background => shown.pattern,
                    PixelLayer::Backdrop => PATTERN_ADDR_NONE,
                },
                bg_idx,
                bg_pal,
                spr_idx,
                spr_pal,
                sprite_slot: if shows_sprite {
                    u8::try_from(spr_slot).unwrap_or(0)
                } else {
                    crate::provenance::SPRITE_SLOT_NONE
                },
                sprite_front: spr_priority_front,
                sprite_zero: spr_zero_pixel,
                fine_x: fx,
                // The row that was fetched, as in the HD records (v3.8.3).
                fine_y: if shown.pattern == PATTERN_ADDR_NONE {
                    0
                } else {
                    (shown.pattern & 7) as u8
                },
            };
            let owner = if shows_sprite {
                self.sprite_owner(spr_slot)
            } else {
                crate::provenance::SPRITE_OWNER_NONE
            };
            if let Some(frame) = self.prov_frame.as_mut() {
                frame.set(pixel_x as usize, pixel_y as usize, rec);
                frame.set_sprite_owner(pixel_x as usize, pixel_y as usize, owner);
            }
        }

        // Decrement sprite X-counters / shift sprite shift regs.
        //
        // v2.0 (ppu-sprite-shifter-counter): the X-COUNTER decrements every
        // visible dot regardless of rendering (Stale Sprite test 2 — forced
        // blank does NOT halt the counters), but the SHIFTER only advances while
        // rendering is ENABLED on the 1-PPU-dot-delayed gate (`rendering_enabled_
        // delayed`, the same gate `shift_bg` uses — test 3: the shifter PAUSES in
        // forced blank so a sprite's data survives a long blank and still draws
        // on re-enable). `spr_halted` is the persistent latch (set at counter==0
        // or across a disable; re-armed at dot 339) carrying Stale Sprite t5/6.
        // Default build: the legacy unconditional shift.
        for i in 0..self.spr_count as usize {
            if self.spr_halted[i] || self.spr_x[i] == 0 {
                // Halted / drawing: latch and shift while rendering is enabled.
                // The `spr_x == 0` term is load-bearing — a slot re-armed at dot
                // 339 with the counter already 0 must SHIFT this dot (not just
                // latch) to match the legacy `spr_x == 0 => shift` timing.
                self.spr_halted[i] = true;
                if self.rendering_enabled_delayed {
                    self.spr_shift_lo[i] <<= 1;
                    self.spr_shift_hi[i] <<= 1;
                }
            } else {
                // Counting: decrement every visible dot (forced blank does not
                // halt — test 2). On reaching 0, halt this tick.
                self.spr_x[i] -= 1;
                if self.spr_x[i] == 0 {
                    self.spr_halted[i] = true;
                }
            }
        }
        // v2.9.5: the re-arm that the odd-frame skip deferred takes effect now, after
        // pixel 0 was drawn and shifted in the drawing state. The counters then
        // start one dot late, which is what keeps pixels 1-7 in place.
        if self.spr_rearm_deferred {
            self.spr_rearm_deferred = false;
            for i in 0..self.spr_count as usize {
                self.spr_halted[i] = false;
            }
        }
    }

    /// What the HD telemetry knows about a sprite: one of the eight hardware
    /// slots, or (from 8 on) an extra sprite past them.
    #[cfg(feature = "hd-pack")]
    fn hd_slot(&self, slot: usize) -> HdSlot {
        slot.checked_sub(8).map_or_else(
            || HdSlot {
                attr: self.spr_attr[slot],
                x: self.hd_spr_x[slot],
                chr_addr: self.hd_spr_addr[slot],
                offset_y: self.hd_spr_off_y[slot],
                chr_tile_index: self.hd_spr_idx[slot],
                content: self.hd_spr_con[slot],
            },
            |extra| {
                // None if the line was fetched before the telemetry was armed.
                let known = self.hd_extra.get(extra).copied();
                let (addr, chr_tile_index, content) =
                    known.unwrap_or((0, HD_CHR_RAM, crate::hd_contents::NONE));
                HdSlot {
                    attr: self.spr_extra_attr[extra],
                    x: self.spr_extra_x[extra],
                    chr_addr: known.map_or(HD_TILE_NONE, |_| addr & 0x1FF0),
                    offset_y: (addr & 7) as u8,
                    chr_tile_index,
                    content,
                }
            },
        )
    }

    /// v1.2.0 C3 (hd-pack): record the CHR tile that produced one pixel,
    /// mirroring the BG-vs-sprite priority decision of [`Self::emit_pixel`], which
    /// passes what it worked out. Output-only; it reads only already-computed
    /// state, so the framebuffer and all timing are byte-identical whether the
    /// telemetry runs or not. Called only while it is armed.
    #[cfg(feature = "hd-pack")]
    #[inline(never)]
    fn record_hd_pixel(&mut self, p: &HdPixel) {
        // A pixel shows the SPRITE iff the sprite pixel is opaque AND
        // (the BG pixel is transparent OR the sprite has front priority) —
        // the same condition the `final_idx` priority match encodes.
        let shows_sprite = p.spr_idx != 0 && (p.bg_idx == 0 || p.spr_priority_front);
        // Multi-sprite telemetry: the identity of every opaque sprite covering
        // this pixel (front-to-back), for `spriteAtPosition` / `spriteNearby`.
        let hd_sprite_list: [HdSprite; 4] = {
            let mut arr = [HdSprite::default(); 4];
            for (k, slot) in p.covering.iter().take(p.covering_n).enumerate() {
                let sprite = self.hd_slot(*slot);
                arr[k] = HdSprite {
                    chr_tile_index: sprite.chr_tile_index,
                    palette_colors: self.hd_sprite_palette_colors(sprite.attr & 0x03),
                };
            }
            arr
        };
        let hd_sprite_n = u8::try_from(p.covering_n).unwrap_or(4);
        let mut content = crate::hd_contents::NONE;
        let rec = if shows_sprite {
            let sprite = self.hd_slot(p.spr_slot);
            let flip_h = (sprite.attr & 0x40) != 0;
            // Column within the sprite (screen X minus the sprite's origin X),
            // then flip so the captured offset samples the UNFLIPPED
            // replacement directly (composite is flip-free).
            // v2.9.5: on the odd-frame-deferred pixel (scanline 0, X=0,
            // `spr_rearm_deferred` still set) every drawing sprite emits
            // its FIRST column there regardless of its X, so the column is
            // 0, not `pixel_x - x`. CodeRabbit on #575: with X=10 the old
            // arithmetic gave column 6 and sampled the wrong HD texel.
            let col = if self.spr_rearm_deferred {
                0
            } else {
                p.x.wrapping_sub(u16::from(sprite.x)) & 7
            };
            let off_x = if flip_h { 7 - col } else { col };
            content = sprite.content;
            HdTileSource {
                chr_addr: sprite.chr_addr,
                palette: p.spr_pal,
                is_sprite: true,
                flip_h,
                flip_v: (sprite.attr & 0x80) != 0,
                palette_colors: self.hd_sprite_palette_colors(p.spr_pal),
                offset_x: u8::try_from(off_x).unwrap_or(0),
                offset_y: sprite.offset_y, // already flip-baked at fetch
                chr_tile_index: sprite.chr_tile_index,
                color_mask: self.mask.bits() & 0xE1,
                sprites: hd_sprite_list,
                sprite_count: hd_sprite_n,
            }
        } else if p.bg_idx != 0 {
            // Fine-X picks which of the two shifter tiles this pixel shows +
            // the column within it (Mesen usePrev / OffsetX); fine-Y is the row.
            let pos = u16::from(self.x) + (p.x & 7);
            let (chr, chr_tile_index, place) = if pos < 8 {
                (self.hd_bg_addr_cur, self.hd_bg_idx_cur, self.hd_bg_con_cur)
            } else {
                (
                    self.hd_bg_addr_next,
                    self.hd_bg_idx_next,
                    self.hd_bg_con_next,
                )
            };
            content = place;
            HdTileSource {
                chr_addr: if chr == HD_TILE_NONE {
                    chr
                } else {
                    chr & 0x1FF0
                },
                palette: p.bg_pal,
                is_sprite: false,
                flip_h: false,
                flip_v: false,
                palette_colors: self.hd_bg_palette_colors(p.bg_pal),
                offset_x: u8::try_from(pos & 7).unwrap_or(0),
                // The row that was fetched (v3.8.3). `v` has the next line's by the last
                // pixel, and an MMC5 split takes its row from elsewhere.
                offset_y: if chr == HD_TILE_NONE {
                    0
                } else {
                    (chr & 7) as u8
                },
                chr_tile_index,
                color_mask: self.mask.bits() & 0xE1,
                sprites: hd_sprite_list,
                sprite_count: hd_sprite_n,
            }
        } else {
            // Universal background — no tile to substitute.
            HdTileSource {
                chr_addr: HD_TILE_NONE,
                palette: 0,
                is_sprite: false,
                flip_h: false,
                flip_v: false,
                offset_x: 0,
                offset_y: 0,
                chr_tile_index: HD_CHR_RAM,
                palette_colors: 0,
                color_mask: 0,
                sprites: hd_sprite_list,
                sprite_count: hd_sprite_n,
            }
        };
        self.hd_tile_source[p.px] = rec;
        self.hd_tile_content[p.px] = content;
    }

    // ------------------------------------------------------------------
    // Sprite evaluation + tile fetch.
    // ------------------------------------------------------------------

    /// Per-PPU-dot sprite-evaluation FSM.
    ///
    /// Reproduces the 2C02's three-phase sprite-eval state machine across
    /// dots 1..=256 of every visible scanline and the pre-render line:
    ///
    /// - **Dot 0**: reset FSM working state.
    /// - **Dots 1..=64**: clear secondary OAM to `$FF`. One byte cleared
    ///   every two dots (32 bytes over 64 dots). Reads of `$2004` during
    ///   this phase return `$FF` on real hardware.
    /// - **Dots 65..=256**: 192 dots = 96 read/write pairs. Odd dots read
    ///   a byte from primary OAM into a latch; even dots commit the latch
    ///   into secondary OAM (when copying is enabled). The buggy `n+m`
    ///   increment for overflow detection (when 8 sprites are already
    ///   latched) matches the documented hardware quirk that
    ///   `sprite_overflow_tests/4-Obscure` and `/5-Emulator` exercise.
    /// - **Dot 256**: commit `spr_count` and pre-clear unused slot
    ///   rendering-side arrays so the pixel pipeline never emits stale
    ///   sprite pixels.
    ///
    /// The actual per-slot pattern-table fetch (and its A12 transitions)
    /// happens later, in [`Self::fetch_sprite_tile`], unchanged. Sprite-
    /// tile fetches still dispatch at dots 260, 268, ..., 316 — preserving
    /// the canonical "241 A12 rises per NTSC frame" MMC3 IRQ count.
    /// v2.0 Tier 1.2 — value `$2004` returns while the screen is being drawn.
    ///
    /// Mirrors Mesen2 `NesPpu::ReadRam`'s `SpriteData` case
    /// (`NesPpu.cpp:361-380`): during the sprite-tile-load window (dots
    /// 257-320) the OAM data bus carries `secondary_oam[sprite*4 + min(step,3)]`
    /// (the 4th byte held for the 5 idle fetch cycles); at every other rendered
    /// dot it carries `oam_bus_copybuffer` (the sprite-eval data latch
    /// maintained by [`Self::tick_oam_bus`]). Caller has already checked
    /// `scanline <= 239 && rendering`.
    /// Is the isolated OAM-data-bus model the thing a `$2004` read observes
    /// right now?
    ///
    /// EXTRACTED so the register read and the diagnostic trace cannot drift.
    /// `tick_oam_bus` runs only on visible scanlines with rendering enabled, so
    /// off that window `oam_bus_copybuffer` holds whatever the last rendered dot
    /// left in it. `cpu_read_register` has always guarded against that; the
    /// v2.5.6 state-trace field did not, and would have reported a stale
    /// secondary-OAM byte as though it were the `$2004` value for the dot --
    /// which defeats the entire reason that field exists.
    #[must_use]
    pub(crate) const fn oam_data_bus_is_live(&self) -> bool {
        self.scanline <= 239 && self.is_render_scanline() && self.mask.rendering_enabled()
    }

    /// What a `$2004` read would return at this exact dot, model included.
    ///
    /// This is the diagnostic counterpart of the `$2004` arm in
    /// `cpu_read_register`, minus that arm's side effects (open-bus touch, OAM
    /// decay refresh) -- a trace must not perturb what it observes.
    /// Feature-gated rather than `#[allow(dead_code)]`: its only caller is
    /// `build_state_record`, which is itself behind `ppu-state-trace`. An item
    /// that is live under one feature and dead by default is the case that
    /// earns an attribute — and compiling it out entirely is better than
    /// suppressing the warning about it.
    #[cfg(feature = "ppu-state-trace")]
    #[must_use]
    pub(crate) fn oam_data_bus_observed(&self) -> u8 {
        if self.oam_data_bus_is_live() {
            self.oam_data_bus_read()
        } else {
            let v = self.oam[self.oam_addr as usize];
            if (self.oam_addr & 0x03) == 0x02 {
                v & 0xE3
            } else {
                v
            }
        }
    }

    fn oam_data_bus_read(&self) -> u8 {
        if (257..=320).contains(&self.dot) {
            let phase = (self.dot - 257) % 8;
            let step = if phase > 3 { 3 } else { phase };
            let oam_addr = ((self.dot - 257) / 8) * 4 + step;
            self.oam_bus_secondary[(oam_addr & 0x1F) as usize]
        } else {
            self.oam_bus_copybuffer
        }
    }

    /// v2.0 Tier 1.2 — per-dot driver for the isolated OAM-data-bus model.
    ///
    /// A side-effect-free model of the `NESdev`-documented PPU sprite-evaluation
    /// sequence (`NESdev` wiki "PPU sprite evaluation" + "PPU rendering"):
    /// secondary-OAM clear (dots 1-64), evaluation (65-256), and sprite fetch
    /// (257-320) in the default configuration (the optional OAMADDR sprite-eval
    /// corruption glitch disabled; the 8-sprite overflow bug is still modeled),
    /// plus the cycle-321 copy-buffer reset. It maintains ONLY
    /// `oam_bus_copybuffer` +
    /// the parallel `oam_bus_secondary`; it reads primary `oam` read-only and
    /// NEVER touches the real sprite-eval / overflow / sprite-zero state (so
    /// the existing rendering FSM is unperturbed — `$2004` reads are the sole
    /// observable effect of this whole feature). Called each dot on visible
    /// scanlines (0-239) when rendering is enabled.
    /// Maintain `OAM2Address` and the "OAM2 Overflowed" freeze flag.
    ///
    /// Called from `tick_oam_bus`, so it inherits that call site's gate:
    /// visible scanline AND rendering enabled. That gate IS the ROM's
    /// "cleared if rendering is enabled during dots 63, 255, and 339"
    /// condition, which is why no explicit rendering test appears here --
    /// and why a scanline with rendering off correctly PRESERVES both the
    /// counter and the flag, which is the whole behaviour under test.
    ///
    /// Runs before `tick_oam_bus`'s clear- and eval-window early-returns,
    /// because two of the three reset dots (63 and 255) fall inside them.
    fn tick_oam2_address(&mut self, cycle: u16) {
        if matches!(cycle, 63 | 255 | 339) {
            self.oam2_fetch_addr = 0;
            self.oam2_overflowed = false;
        }
        if cycle == 257 {
            self.oam2_fetch_frozen = self.oam2_overflowed;
        }
        if (256..=320).contains(&cycle) && (cycle & 1) == 0 && !self.oam2_overflowed {
            // 32 bytes across the fetch window = one step per two dots. The
            // wrap raises the flag, which suppresses the 33rd increment and
            // leaves the address resting at 0 -- see the field docs.
            self.oam2_fetch_addr = (self.oam2_fetch_addr + 1) & 0x1F;
            if self.oam2_fetch_addr == 0 {
                self.oam2_overflowed = true;
            }
        }
        if cycle == 321 {
            // After fetch the `$2004` bus rests wherever OAM2Address actually
            // STOPPED -- index 0 in the ordinary case, because a complete
            // fetch wraps it there. This used to be a hard `[0]`, which is why
            // it was right in general and wrong exactly when the counter had
            // not completed its wrap.
            // `& 0x1F` matches every other `oam_bus_secondary` index site and
            // makes the bound structural: the counter is a 5-bit register and
            // `tick_oam2_address` already keeps it in range, while a restore
            // rejects anything wider. This is the third layer, not the first.
            self.oam_bus_copybuffer =
                self.oam_bus_secondary[(self.oam2_fetch_addr & 0x1F) as usize];
        }
    }

    fn tick_oam_bus(&mut self) {
        let cycle = self.dot;
        // v2.3.0 (perf) — take the dot-0 early-out BEFORE deriving the sprite
        // height and y-test reference; both were computed unconditionally and
        // then discarded on this dot. Byte-identical: neither value is observable
        // on the path that returns here.
        if cycle == 0 {
            return;
        }
        self.tick_oam2_address(cycle);
        // NOTE (v2.3.1 G3): pushing these two below the `cycle < 65` early-out
        // as well — they are dead across the dots 1..=64 clear window — was
        // measured and produced NO change on any workload across two runs. LLVM
        // already sinks pure computations past branches that do not use them.
        // Do not re-attempt as a performance change; see `docs/performance.md`.
        let sprite_height: i16 = if self.ctrl.contains(PpuCtrl::SPRITE_SIZE_16) {
            16
        } else {
            8
        };
        // Y-test reference: the scanline being evaluated (sprites render on
        // scanline+1).
        let scan = self.scanline;
        if cycle < 65 {
            // Secondary-OAM clear (cycles 1-64): the bus carries $FF and the
            // parallel secondary OAM is filled with $FF, 1 byte per 2 dots.
            self.oam_bus_copybuffer = 0xFF;
            if (cycle & 1) == 0 {
                self.oam_bus_secondary[((cycle - 1) >> 1) as usize] = 0xFF;
            }
            return;
        }
        if cycle <= 256 {
            if cycle & 1 == 1 {
                // Odd cycle: read a byte from primary OAM into the bus latch.
                if cycle == 65 {
                    // ProcessSpriteEvaluationStart: seed the eval pointer from
                    // OAMADDR (eval can begin mid-sprite if $2003 was written).
                    self.oam_bus_sprite_in_range = false;
                    self.oam_bus_secondary_addr = 0;
                    self.oam_bus_overflow_counter = 0;
                    self.oam_bus_copy_done = false;
                    self.oam_bus_addr_h = (self.oam_addr >> 2) & 0x3F;
                    self.oam_bus_addr_l = self.oam_addr & 0x03;
                }
                let addr = ((self.oam_bus_addr_l & 0x03) | (self.oam_bus_addr_h << 2)) as usize;
                // v2.1.4 F2.3 — OAM-decay read hook (no-op at the default): a
                // sprite-evaluation primary-OAM read refreshes the row's DRAM
                // cells (this is what keeps OAM alive during normal rendering).
                self.oam_decay_on_read((addr & 0xFF) as u8);
                let raw = self.oam[addr & 0xFF];
                // OAM byte 2 (attributes) bits 2-4 are unimplemented (read 0).
                self.oam_bus_copybuffer = if addr & 0x03 == 0x02 { raw & 0xE3 } else { raw };
            } else {
                // Even cycle: copy / decide.
                let cb = self.oam_bus_copybuffer as i16;
                let cb_in_range = scan >= cb && scan < cb + sprite_height;
                if self.oam_bus_copy_done {
                    self.oam_bus_addr_h = (self.oam_bus_addr_h + 1) & 0x3F;
                    // OAM write-disable turns secondary-OAM writes into reads.
                    // On early (pre-rev-G) 2C02s the data bus reads back the
                    // last byte the OAM-address counter rests on EVEN when fewer
                    // than 8 sprites were found (secondary_addr < 0x20) — the
                    // "OAM2[OAM2Address] every other cycle" behavior AccuracyCoin
                    // `$2004 Stress` section 6 documents. Mesen2 gates this on
                    // `secondary_addr >= 0x20` (rev-G+), which is why no Mesen
                    // config reproduces the section-6 `$03`; the test's answer
                    // key (the spec) wants the unconditional read. Each
                    // out-of-range sprite's Y was already written to
                    // `secondary[secondary_addr]` (the frozen index) below, so
                    // this reads back that last-written Y.
                    self.oam_bus_copybuffer =
                        self.oam_bus_secondary[(self.oam_bus_secondary_addr & 0x1F) as usize];
                } else {
                    if !self.oam_bus_sprite_in_range && cb_in_range {
                        self.oam_bus_sprite_in_range = true;
                    }
                    if self.oam_bus_secondary_addr < 0x20 {
                        // Copy one byte to (parallel) secondary OAM.
                        self.oam_bus_secondary[self.oam_bus_secondary_addr as usize] =
                            self.oam_bus_copybuffer;
                        if self.oam_bus_sprite_in_range {
                            self.oam_bus_addr_l += 1;
                            self.oam_bus_secondary_addr += 1;
                            // OAM2 full: the address overflowed, which raises
                            // the freeze flag. The dot-255 reset normally
                            // clears it again before sprite fetch; it survives
                            // only if rendering is disabled across that dot.
                            self.oam2_overflowed |= self.oam_bus_secondary_addr == 0x20;
                            if self.oam_bus_addr_l >= 4 {
                                self.oam_bus_addr_h = (self.oam_bus_addr_h + 1) & 0x3F;
                                self.oam_bus_addr_l = 0;
                                if self.oam_bus_addr_h == 0 {
                                    self.oam_bus_copy_done = true;
                                }
                            }
                            if self.oam_bus_secondary_addr.trailing_zeros() >= 2 {
                                // Finished copying all 4 bytes of this sprite.
                                self.oam_bus_sprite_in_range = false;
                                if self.oam_bus_addr_l != 0 && !cb_in_range {
                                    self.oam_bus_addr_l = 0;
                                }
                            }
                        } else {
                            // Nothing to copy — skip to the next sprite.
                            self.oam_bus_addr_h = (self.oam_bus_addr_h + 1) & 0x3F;
                            self.oam_bus_addr_l = 0;
                            if self.oam_bus_addr_h == 0 {
                                self.oam_bus_copy_done = true;
                            }
                        }
                    } else {
                        // 8 sprites found: secondary-OAM writes become reads.
                        self.oam_bus_copybuffer =
                            self.oam_bus_secondary[(self.oam_bus_secondary_addr & 0x1F) as usize];
                        if self.oam_bus_sprite_in_range {
                            // Overflow detected. (NOTE: the REAL SpriteOverflow
                            // flag is owned by the existing eval FSM — this
                            // isolated model deliberately does not set it.)
                            self.oam_bus_addr_l += 1;
                            if self.oam_bus_addr_l == 4 {
                                self.oam_bus_addr_h = (self.oam_bus_addr_h + 1) & 0x3F;
                                self.oam_bus_addr_l = 0;
                            }
                            if self.oam_bus_overflow_counter == 0 {
                                self.oam_bus_overflow_counter = 3;
                            } else {
                                self.oam_bus_overflow_counter -= 1;
                                if self.oam_bus_overflow_counter == 0 {
                                    self.oam_bus_copy_done = true;
                                    self.oam_bus_addr_l = 0;
                                }
                            }
                        } else {
                            // Sprite-eval bug: increment BOTH H and L.
                            self.oam_bus_addr_h = (self.oam_bus_addr_h + 1) & 0x3F;
                            self.oam_bus_addr_l = (self.oam_bus_addr_l + 1) & 0x03;
                            if self.oam_bus_addr_h == 0 {
                                self.oam_bus_copy_done = true;
                            }
                        }
                    }
                }
            }
        }
    }

    // v2.3.0 (perf) — called once per ELIGIBLE dot on the fast dot path (visible
    // dots 1..=256 with rendering enabled: up to 61,440/frame, not all 89,342 —
    // idle lines and rendering-disabled paths bypass it entirely);
    // `perf annotate` showed its own prologue/epilogue (`push`/`ret`) as the two
    // hottest instructions in the body, i.e. pure call overhead LLVM had declined
    // to remove. `inline` lets it be folded into the dot loop. Byte-identical (an
    // inlining hint changes no behavior); adopted only if it clears the >3% bar.
    #[inline]
    pub(crate) fn tick_sprite_eval_per_dot(&mut self) {
        // Y-test reference line for sprite evaluation. Per nesdev
        // "PPU OAM" (Byte 0): "The first scanline that the sprite is
        // rendered on is one greater than this value." Hardware
        // performs the y-test `(scanline - y) in [0, h-1]` using the
        // CURRENT scanline counter — the eval at scanline N produces
        // sprites that render on scanline N+1. So sprite Y=N renders
        // on scanlines N+1..=N+h.
        //
        // Pre-render (scanline 261) prepares for scanline 0, but
        // scanline 0 never displays sprites per nesdev. We model
        // this by using -1 as the y-test reference, which makes
        // `-1 - y < 0` for all OAM y values, so the y-test always
        // fails at pre-render and scanline 0 sees no sprites.
        //
        // That line, and the sprite height, are computed inside the
        // `65..=256` arm below, their only use. They are dead on 149 of the
        // 341 dots, and computing them up front cost real time.
        //
        // v2.3.1 measured this sink (G3) as "no change" and this comment
        // used to forbid re-trying it. That run used the pre-v2.9.1
        // `ab_check.sh`, which timed the same binary on both sides. v2.9.8
        // re-measured it with the fixed tool: -1.0% to -3.1% on all four
        // frame workloads, shipped `_fast` paths included, in two runs
        // (`docs/performance.md`, v2.9.8 campaign).
        match self.dot {
            0 => {
                // Start-of-scanline: reset FSM working state. We do NOT
                // touch the rendering-side `spr_*` arrays or
                // `spr_zero_in_line` here — they were committed at the
                // PREVIOUS scanline's dot 256 and are about to be read
                // by this scanline's sprite-pixel evaluator on dots
                // 1..=256.
                self.sprite_eval_n = 0;
                self.sprite_eval_m = 0;
                self.sprite_eval_found = 0;
                self.sprite_eval_sec_idx = 0;
                self.sprite_eval_copying = false;
                self.sprite_eval_done = false;
                self.sprite_eval_overflow_search = false;
                self.sprite_eval_read_latch = 0xFF;
                self.sprite_eval_zero_found = false;
                // Phase 3a: capture eval base from OAMADDR at the
                // dot-0 reset so the dots 65-256 active loop starts
                // walking from the captured `(start_n, start_m)`
                // position.  Mesen2 captures at cycle 65 (in
                // ProcessSpriteEvaluationStart); we capture at dot 0
                // because our FSM does the eval-base read BEFORE
                // dot 65 (the first read at dot 65 already needs
                // the offset).  This matters when the CPU writes
                // $2003 mid-vblank to set OAMADDR before the next
                // scanline's eval begins.
                {
                    self.sprite_eval_n = (self.oam_addr >> 2) & 0x3F;
                    self.sprite_eval_m = self.oam_addr & 0x03;
                }
                self.sprite_eval_first_iter = true;
            }
            1..=64 => {
                // Clear phase. Even-dot writes a $FF into secondary OAM
                // (1 byte per 2 dots, 32 bytes over 64 dots). Odd dots
                // are idle reads (driving $FF onto the bus).
                //
                // The pre-2026-05-17 implementation also reset the
                // rendering-side `spr_*` arrays + `spr_count` +
                // `spr_zero_in_line` here at dot 64. That was a B8a
                // regression: the rendering loop at line 1146..=1220
                // READS those arrays on dots 1..=256 of the CURRENT
                // scanline, so resetting them mid-scanline destroyed
                // sprites for dots 64..=256 (the right ~75% of every
                // scanline). `hand_over_sprites`, after the pixel of
                // dot 256, is the correct time to commit the NEXT
                // scanline's values; the dot 64 reset has been removed.
                if (self.dot & 1) == 0 {
                    let idx = ((self.dot - 1) >> 1) as usize;
                    if idx < self.secondary_oam.len() {
                        self.secondary_oam[idx] = 0xFF;
                        #[cfg(feature = "debug-hooks")]
                        {
                            self.note_secondary_overwrite(idx);
                        }
                    }
                }
            }
            65..=256 => {
                if self.dot == 65 {
                    // v3.1.0: OAMADDR AT TICK 65 sets where evaluation
                    // starts (nesdev "PPU registers" -> OAMADDR, "Values
                    // during rendering"), so re-seed `(n, m)` here. The dot-0
                    // capture above stays as the reset value, but a `$2003`
                    // write (or a rendering-time `$2004` bump) during the
                    // dots 1-64 clear must still move the start. Until
                    // v3.1.0 only the dot-0 value counted, which was
                    // invisible while every test wrote `$2003` before dot 0:
                    // AccuracyCoin f5f41dc2 moved its "Misaligned OAM
                    // behavior" write to dots 28-29 of scanline 0 (one
                    // `JSR`/`RTS` pair later) and test 3 failed, evaluating
                    // from the stale address. The OAM-bus model above has
                    // always seeded at cycle 65.
                    self.sprite_eval_n = (self.oam_addr >> 2) & 0x3F;
                    self.sprite_eval_m = self.oam_addr & 0x03;
                }
                if !self.sprite_eval_done {
                    let next_line: i16 = if self.scanline == self.region.prerender_line() {
                        -1
                    } else {
                        self.scanline
                    };
                    let sprite_height: i16 = if self.ctrl.contains(PpuCtrl::SPRITE_SIZE_16) {
                        16
                    } else {
                        8
                    };
                    self.tick_sprite_eval_active_dot(next_line, sprite_height);
                }

                if self.dot == 256 {
                    self.spr_handover_due = true;
                }
            }
            _ => {
                // Dots 257..=340: eval is idle; sprite tile fetches happen
                // elsewhere (`fetch_sprite_tile`, scheduled at dots 260,
                // 268, ..., 316 from the tick() main path).
            }
        }
    }

    /// End of evaluation: give the sprite units the next line's count and
    /// sprite-0 latch, and empty the ones it does not use, so that they produce
    /// no output even though `fetch_sprite_tile` always runs all 8 slots.
    ///
    /// Called at dot 256 AFTER its pixel. The units belong to the line being
    /// drawn until dot 257: "Cycles 257-320: The tile data for the sprites on the
    /// next scanline are fetched here", and it is then that left-over sprites "are
    /// loaded with a transparent set of values" (nesdev wiki, "PPU rendering").
    /// Until v3.8.2 this ran inside the evaluation step, before the pixel, so at
    /// x = 255 a sprite was missing whenever the next line had too few sprites to
    /// use its unit. Doing it on dot 256 and not on 257 changes nothing else: no
    /// dot in between draws or shifts, and it does not depend on rendering
    /// still being on one dot later.
    #[inline]
    fn hand_over_sprites(&mut self) {
        self.spr_handover_due = false;
        self.spr_count = self.sprite_eval_found;
        self.spr_zero_in_line = self.sprite_eval_zero_found;
        for i in usize::from(self.spr_count)..8 {
            self.spr_shift_lo[i] = 0;
            self.spr_shift_hi[i] = 0;
            self.spr_attr[i] = 0;
            self.spr_x[i] = 0xFF;
        }
    }

    /// Per-active-dot helper for the per-PPU-dot FSM. Drives the
    /// alternating read/write semantics of dots 65..=256 when eval has
    /// not yet exhausted primary OAM or set overflow.
    #[allow(clippy::too_many_lines)] // Phase 3a feature-gated branches expand the line count beyond the threshold; refactoring into sub-helpers would require sharing 5+ mutable fields by reference, hurting readability.
    pub(crate) fn tick_sprite_eval_active_dot(&mut self, next_line: i16, sprite_height: i16) {
        if (self.dot & 1) == 1 {
            // Odd dot: read.
            // Per nesdev wiki "PPU sprite evaluation": during dots 65-256,
            // the hardware updates OAMADDR to track the current eval read
            // position. A CPU $2004 read at this time sees the OAM byte
            // at that walking index. We surface the eval position into
            // `oam_addr` so that CPU reads of $2004 during sprite eval
            // observe the same behavior as real silicon. The dot-257-320
            // OAMADDR-reset added in `Ppu::tick` washes this back to 0
            // after eval, preserving the post-eval semantics that the
            // existing $4014 OAM DMA / blargg sprite_hit_tests rely on.
            // Phase 3a: under the eval-base-from-OAMADDR feature, the
            // y-test address ALWAYS uses `n*4 + m` so a misaligned
            // start (`oam_addr & 0x03 != 0` at dot 0) reads the
            // appropriate byte of the start sprite as the Y candidate
            // (Mesen2 `_spriteAddrL` model).  Under the legacy path,
            // `m` is reset to 0 between sprites and the y-test always
            // reads byte 0; the legacy special-case is preserved for
            // bit-exact compatibility.
            let addr = ((self.sprite_eval_n as usize) * 4) + (self.sprite_eval_m as usize);
            // v2.1.4 F2.3 — OAM-decay read hook (no-op at the default): the legacy
            // per-dot sprite-eval read path also refreshes the row it reads, so both
            // eval models keep OAM alive identically during rendering.
            self.oam_decay_on_read((addr & 0xFF) as u8);
            self.sprite_eval_read_latch = self.oam[addr & 0xFF];
            #[cfg(feature = "debug-hooks")]
            {
                self.owner_eval_src = (addr & 0xFF) as u16;
            }
            // Expose the current eval index via the OAMADDR register
            // (truncated to u8 via the `& 0xFF` mask). This is the
            // documented hardware behavior — see AccuracyCoin
            // `TEST_ArbitrarySpriteZero` sub-test 2's lengthy comment
            // explaining the eval / OAMADDR interaction.
            self.oam_addr = (addr & 0xFF) as u8;
        } else {
            // Even dot: write/decide.
            let latch = self.sprite_eval_read_latch;
            if self.sprite_eval_overflow_search {
                // Treat the read byte as a y-coord candidate.
                let row = next_line - (latch as i16);
                if row >= 0 && row < sprite_height {
                    self.status.insert(PpuStatus::SPRITE_OVERFLOW);
                    self.sprite_eval_done = true;
                } else {
                    // Buggy n+m increment: increment BOTH.
                    self.sprite_eval_m = (self.sprite_eval_m + 1) & 0x03;
                    if self.sprite_eval_n == 63 {
                        self.sprite_eval_done = true;
                    } else {
                        self.sprite_eval_n += 1;
                    }
                }
            } else if self.sprite_eval_copying {
                // Copy byte (m == 1, 2, 3) into secondary OAM.
                let sec_idx = self.sprite_eval_sec_idx as usize;
                if sec_idx < self.secondary_oam.len() {
                    self.secondary_oam[sec_idx] = latch;
                    #[cfg(feature = "debug-hooks")]
                    self.note_secondary_copy(sec_idx);
                }
                self.sprite_eval_sec_idx += 1;
                self.sprite_eval_m += 1;
                // Phase 3a: under the eval-base feature, continue
                // copying until the secondary OAM is aligned to a
                // sprite boundary (sec_idx % 4 == 0) — Mesen2's model
                // (`_secondaryOamAddr & 0x03 == 0` check at line
                // 1062).  This handles misaligned start where 4
                // sequential reads from `(start_n*4+start_m)` span
                // sprite boundaries.  Under the legacy path,
                // `m == 4` is identical to "sec_idx & 3 == 0" because
                // copying always starts at m=1 (after y-test at m=0),
                // so they're equivalent in the legacy case.
                let copy_done = self.sprite_eval_sec_idx.trailing_zeros() >= 2;
                if self.sprite_eval_m == 4 {
                    self.sprite_eval_m = 0;
                    self.sprite_eval_n = (self.sprite_eval_n + 1) & 0x3F;
                }
                if copy_done {
                    // Finished this sprite. found was already
                    // incremented when the y-byte landed.
                    self.sprite_eval_copying = false;
                    // v3.1.0: the fourth byte copied is the X position, and
                    // the PPU range-tests it exactly as it tests Y. Out of
                    // range: OAMADDR += 1 then &= $FC, re-aligning. IN range:
                    // only += 1, so a misaligned start STAYS misaligned
                    // (AccuracyCoin "Misaligned OAM behavior" tests 4-7, the
                    // "+4* behavior ... Only +1 with the X Position" rule,
                    // stated in the ROM's comments). `m` already holds the
                    // += 1 (the `m == 4` wrap above covers the aligned
                    // case, where both rules agree), so only the
                    // out-of-range case clears it. Until v3.1.0 this cleared
                    // `m` unconditionally; the ROM's pre-f5f41dc2 fail path
                    // returned into the test body without popping its return
                    // address, which recorded that failure as a pass.
                    let x_row = next_line - (latch as i16);
                    if !(x_row >= 0 && x_row < sprite_height) {
                        self.sprite_eval_m = 0;
                    }
                    // Under feature: the m==4 wrap above already
                    // advanced n once.  Don't double-increment.
                    // Under legacy: m never wrapped, so n advances
                    // here for the first (and only) time.
                    {
                        // n was already advanced in the m==4 wrap
                        // block above; just check terminal conditions.
                        if self.sprite_eval_found == 8 {
                            self.sprite_eval_overflow_search = true;
                        }
                        if self.sprite_eval_n == 0 {
                            // n wrapped past 63 to 0 — done.
                            self.sprite_eval_done = true;
                        }
                    }
                }
            } else {
                // Y-test for sprite n.
                let row = next_line - (latch as i16);
                let in_range = row >= 0 && row < sprite_height;
                if in_range && self.sprite_eval_found < 8 {
                    // Write y into secondary OAM and start copying
                    // bytes 1..=3 over the next 3 even-dot writes.
                    let sec_idx = self.sprite_eval_sec_idx as usize;
                    if sec_idx < self.secondary_oam.len() {
                        self.secondary_oam[sec_idx] = latch;
                        #[cfg(feature = "debug-hooks")]
                        self.note_secondary_copy(sec_idx);
                    }
                    self.sprite_eval_sec_idx += 1;
                    // Sprite-zero-hit eligibility: per nesdev wiki +
                    // Mesen2 (`NesPpu::ProcessSpriteEvaluation` line
                    // 1040-1044, "If the first Y coordinate we load
                    // is in range, set the sprite 0 flag — this
                    // happens even if this isn't actually the first
                    // sprite in OAM (i.e. because OAMADDR was not 0
                    // when evaluation started)"), the sprite at the
                    // eval-start position is sprite-zero IFF its Y
                    // is in range — NOT "first in-range sprite found".
                    // If the start sprite is out-of-range, no sprite
                    // on this scanline is sprite-zero.  Under Phase 3a,
                    // gate on `sprite_eval_first_iter` (the first y-test
                    // of the scanline); the legacy path keeps the
                    // canonical `n == 0` check.
                    let is_first_inrange = self.sprite_eval_first_iter;
                    if is_first_inrange {
                        self.sprite_eval_zero_flag_on();
                    }
                    self.sprite_eval_found += 1;
                    self.sprite_eval_copying = true;
                    // Phase 3a: increment from CURRENT m (handles
                    // misaligned start where eval began at m != 0).
                    // Legacy path resets to m=1 (canonical "skip Y,
                    // copy bytes 1..=3" pattern).
                    {
                        self.sprite_eval_m += 1;
                        if self.sprite_eval_m == 4 {
                            // The Y byte was the LAST byte of slot `n`
                            // (evaluation started at m = 3). OAMADDR steps
                            // on into slot n + 1 and the copy continues:
                            // the PPU copies four bytes whatever the
                            // alignment. Until v3.1.0 this ended the copy
                            // here, putting one byte in secondary OAM
                            // instead of four (AccuracyCoin "Misaligned OAM
                            // behavior" test 7, offset 3; masked like test
                            // 6 by the ROM's pre-f5f41dc2 fail path).
                            self.sprite_eval_m = 0;
                            if self.sprite_eval_n == 63 {
                                self.sprite_eval_done = true;
                            } else {
                                self.sprite_eval_n += 1;
                            }
                        }
                    }
                } else if in_range && self.sprite_eval_found == 8 {
                    // Defensive: 9th in-range sprite at the y-tested
                    // cell. In practice the `found == 8` transition
                    // happens at the end of copying sprite 7, which
                    // flips into `overflow_search` mode, so this branch
                    // is unreachable. Kept for safety.
                    self.status.insert(PpuStatus::SPRITE_OVERFLOW);
                    self.sprite_eval_done = true;
                } else {
                    // Not in range: advance to the next sprite, and REALIGN.
                    //
                    // AccuracyCoin's README gives the rule for the
                    // secondary-OAM-NOT-full case: "the OAM address is
                    // incremented by 4 and bitwise ANDed with $FC" -- so the
                    // byte index CLEARS rather than being carried. This core
                    // advanced `n` and left `m` at whatever misaligned value
                    // evaluation started from.
                    //
                    // Invisible whenever OAMADDR is a multiple of four (`m` is
                    // already 0 at every y-test), so only misaligned OAM can
                    // observe it -- measured at 114 occurrences in a full
                    // battery run, with no test's verdict depending on it.
                    // Pinned directly by
                    // `misaligned_oam_out_of_range_advance_follows_both_rules`.
                    //
                    // The FULL case is the other rule in the same entry --
                    // "only increment the OAM address by 5" -- and is already
                    // implemented as the buggy n+m increment in
                    // `sprite_eval_overflow_search` above.
                    self.sprite_eval_m = 0;
                    if self.sprite_eval_n == 63 {
                        self.sprite_eval_done = true;
                    } else {
                        self.sprite_eval_n += 1;
                    }
                }
                // Phase 3a: clear the "first-iteration" flag AFTER the
                // first y-test fires (regardless of in-range result).
                // Per Mesen2 `_cycle == 66` semantics — sprite-zero is
                // set only on the FIRST y-test that lands in range,
                // and only if it's the FIRST iteration overall.
                self.sprite_eval_first_iter = false;
            }
        }
    }

    /// Helper: set the per-scanline sprite-zero-in-line flag from the
    /// FSM. Sets the EVAL-side latch (`sprite_eval_zero_found`); the
    /// rendering-side flag (`spr_zero_in_line`) is committed from this
    /// latch at dot 256.
    const fn sprite_eval_zero_flag_on(&mut self) {
        self.sprite_eval_zero_found = true;
    }

    /// Arm the OAM-corruption disable edge on a `$2001` write — faithful
    /// port of `TriCNES`'s `$2001` write path (`Emulator.cs` lines
    /// 9684-9696 / 1740-1755). When rendering was ON before the write and
    /// the new mask turns BOTH BG + sprites OFF while on a render line (NOT
    /// in vblank), set the disable flags. `_instant` is the
    /// data-bus-immediate path (OAM eval observes the disable the same
    /// cycle); the non-instant flag is the regular 1-dot-delayed path. The
    /// disable edge is captured against the live eval pointer during the
    /// dots 1-64 window and committed on re-enable; the `!pending` guard
    /// stops a write from re-arming over an already-captured corruption.
    const fn arm_oam_corruption_disable(&mut self, was_rendering: bool) {
        if was_rendering
            && !self.mask.rendering_enabled()
            && !self.oam_corruption_pending
            && (self.scanline < self.region.vblank_start_line()
                || self.scanline == self.region.prerender_line())
        {
            self.oam_corruption_disabled = true;
            self.oam_corruption_disabled_instant = true;
        }
    }

    /// OAM-corruption per-dot driver — faithful port of `TriCNES`'s
    /// `PPU_Render_SpriteEvaluation` corruption handling (`Emulator.cs`
    /// lines 2664-2762). Called every render-line dot (independent of the
    /// rendering gate, so the disable edge is observed even after the
    /// sprite-eval FSM stops). Three responsibilities, in `TriCNES` order:
    ///
    /// 1. **Commit on re-enable.** If rendering is currently enabled and a
    ///    corruption is pending, apply it (`TriCNES` applies on the first
    ///    rendered dot once `PPU_Mask_Show*_Instant` is set again). The
    ///    pre-render-line dot-0 hook in `tick` handles the
    ///    re-enable-during-vblank case.
    /// 2. **Maintain `OAM2Address` across the dots 1-64 clear window.**
    ///    Reset at dot 1; incremented once per even clear dot, masked to
    ///    0x1F — exactly as `TriCNES` drives `OAM2Address` during dots 1-64.
    /// 3. **Capture the index at the disable edge.** When the disable
    ///    flag (`oam_corruption_disabled` / `_instant`, armed by the
    ///    `$2001` write) is set during the dots 1-64 window on a NON
    ///    pre-render line, set `oam_corruption_pending` and capture
    ///    `oam_corruption_index = oam2_addr` (the live secondary-OAM write
    ///    pointer). The pre-render line is excluded from the capture (it is
    ///    a read-only eval line for OAM-corruption purposes in `TriCNES`).
    fn tick_oam_corruption(&mut self, rendering: bool) {
        let pre_render = self.scanline == self.region.prerender_line();

        // (1) Commit pending corruption once rendering is (re-)enabled
        // during the eval window. The pre-render dot-0 path in `tick`
        // covers the re-enable-in-VBlank case separately.
        if rendering && self.oam_corruption_pending && !pre_render && self.dot >= 1 {
            self.process_oam_corruption();
        }

        // (2) + (3) only matter inside the dots 1-64 secondary-OAM clear
        // window. Outside it the disable flags simply persist until the
        // next eval window (or are committed above on re-enable).
        if (1..=64).contains(&self.dot) {
            if self.dot == 1 {
                // TriCNES resets OAM2Address at dot 1 of the eval window.
                self.oam2_addr = 0;
            }

            // Capture the disable edge against the LIVE pointer, on a
            // non-pre-render line only (TriCNES: capture is skipped on the
            // read-only pre-render eval line).
            if (self.oam_corruption_disabled || self.oam_corruption_disabled_instant)
                && !pre_render
                && !self.oam_corruption_pending
            {
                self.oam_corruption_pending = true;
                self.oam_corruption_index = self.oam2_addr;
            }
            // The disable arming is single-shot: clear it once observed in
            // the eval window (TriCNES clears both flags when it fires).
            self.oam_corruption_disabled = false;
            self.oam_corruption_disabled_instant = false;

            // Advance OAM2Address on even clear dots (mirrors TriCNES's
            // `OAM2[OAM2Address] = latch; OAM2Address = (OAM2Address+1) &
            // 0x1F` on even cycles of the dots 1-64 clear).
            if (self.dot & 1) == 0 {
                self.oam2_addr = (self.oam2_addr + 1) & 0x1F;
            }
        }
    }

    /// Apply a pending OAM corruption — faithful port of `TriCNES`'s
    /// `CorruptOAM` (`Emulator.cs` lines 2635-2651): one OAM "row" of 8
    /// bytes is overwritten from row 0, plus the corresponding secondary-OAM
    /// byte. The index (`oam_corruption_index`) was captured at the disable
    /// edge from the live secondary-OAM eval pointer; index 0x20 wraps to 0.
    /// Clears the pending flag.
    fn process_oam_corruption(&mut self) {
        let mut index = self.oam_corruption_index as usize;
        if index == 0x20 {
            index = 0;
        }
        // OAM[index*8 + i] = OAM[i] for i in 0..8 (a no-op when index == 0,
        // matching TriCNES — it still runs, copying row 0 onto itself).
        let first_eight: [u8; 8] = [
            self.oam[0],
            self.oam[1],
            self.oam[2],
            self.oam[3],
            self.oam[4],
            self.oam[5],
            self.oam[6],
            self.oam[7],
        ];
        let dst = index * 8;
        if dst + 8 <= self.oam.len() {
            self.oam[dst..dst + 8].copy_from_slice(&first_eight);
        }
        // Also corrupt secondary OAM: OAM2[index] = OAM2[0].
        if index < self.secondary_oam.len() {
            self.secondary_oam[index] = self.secondary_oam[0];
            // Onto itself, index 0 changes nothing; anywhere else the slot now
            // holds a byte of another sprite.
            #[cfg(feature = "debug-hooks")]
            if index != 0 {
                self.note_secondary_overwrite(index);
            }
        }
        self.oam_corruption_pending = false;
    }

    /// Fetch one sprite slot's pattern bytes.  Always called for all 8
    /// slots — for unused slots the secondary-OAM bytes are $FF, producing
    /// a dummy fetch that still toggles A12 to the sprite pattern table on
    /// real hardware.  This is what generates the per-scanline A12 rising
    /// edge that MMC3's IRQ counter clocks on.
    #[allow(clippy::cast_sign_loss)]
    fn fetch_sprite_tile<B: PpuBus>(&mut self, bus: &mut B, slot: usize) {
        // Mirrors the y-test convention in `tick_sprite_eval_per_dot`:
        // `next_line` is the y-test reference = the CURRENT scanline
        // counter (or -1 for pre-render). The fetched row index is
        // `next_line - y`, which matches the row that will be
        // displayed on `next_line + 1` (the next scanline that
        // renders the eval result).
        //
        // v2.0 (ppu-sprite-shifter-counter): treat the pre-render line as
        // scanline `(prerender_line & 0xFF)` (NTSC 261 & 255 = 5) for the
        // sprite-tile in-range check, so a sprite whose pixel lands on row 5
        // loads into the shifters for scanline 0 (the stale secondary-OAM slots
        // filtered by the `load` gate below) — AccuracyCoin "Sprites On Scanline
        // 0". Default keeps the `-1` reference (scanline 0 sees no sprites).
        let next_line: i16 = if self.scanline == self.region.prerender_line() {
            self.region.prerender_line() & 0xFF
        } else {
            self.scanline
        };
        let sprite_height: i16 = if self.ctrl.contains(PpuCtrl::SPRITE_SIZE_16) {
            16
        } else {
            8
        };
        // With the "OAM2 Overflowed" flag latched, the OAM2 Address cannot
        // increment, so sprite fetch re-reads index 0 for EVERY object --
        // eight copies of OAM2[0] instead of eight distinct sprites. This is
        // the mechanism AccuracyCoin `Frozen OAM2 Increment` targets.
        //
        // The freeze path is verified end to end, by probe rather than by
        // argument: across a battery run the flag is raised 809 times and
        // reaches sprite fetch exactly once (the single construction test 2
        // builds), on scanline 196, with `spr_count` = 8, `spr_zero_in_line`
        // = true, `secondary_oam[0]` = $C1, and all eight slots loading
        // Y/tile/attr/X = $C1/$C1/$C1/$C1.
        //
        // Test 2 nevertheless still fails, and NOT for any sprite reason. Its
        // detector is a sprite-zero hit, which needs an opaque BACKGROUND
        // pixel under the sprite, and on scanline 197 the background is opaque
        // nowhere in x=190..205 (sprite pixels there: 51; background: 0).
        // `v` is one vertical increment ahead: fine-Y reads 3 where the test
        // needs 2, so the tile it placed for the hit sits a row off. The cause
        // is upstream of everything here -- a `$2001` rendering-ENABLE landing
        // on dot 256 takes effect one dot early, firing the dot-256 vertical
        // increment that hardware does not. The ROM says so in as many words:
        // "Rendering is enabled on dot 256, but the PPU's vertical scroll is
        // NOT incremented."
        //
        // That is a `$2001` write-timing gap, not a sprite-evaluation one, and
        // it is deliberately NOT patched at the dot-256 site: a compensating
        // edit there is the shape v2.5.7 recorded, where a wrong phase had
        // every window compensating for it. See docs/STATUS.md.
        // Unreachable in ordinary rendering: the flag is cleared at dots 63,
        // 255 and 339 whenever rendering is enabled, so reaching fetch with
        // it set requires rendering to be off across dot 255.
        // A frozen OAM2Address means every read during sprite fetch returns
        // index 0 -- the SAME byte four times per sprite, not the first
        // sprite's four bytes. AccuracyCoin states the end state explicitly:
        // an OAM2 of `C1 24 00 FF C0 C0 ...` is "processed as if it was
        // C1 C1 C1 C1 ..." for all 32 bytes. Reading `[0..3]` here would give
        // Y/tile/attr/X = C1/24/00/FF, which is a different sprite entirely.
        let (y_byte, tile, attr, xpos) = if self.oam2_fetch_frozen {
            let frozen = self.secondary_oam[0];
            (frozen, frozen, frozen, frozen)
        } else {
            let base = slot * 4;
            (
                self.secondary_oam[base],
                self.secondary_oam[base + 1],
                self.secondary_oam[base + 2],
                self.secondary_oam[base + 3],
            )
        };
        let y = y_byte as i16;
        let in_use = slot < self.spr_count as usize;
        let flip_v = (attr & 0x80) != 0;
        let flip_h = (attr & 0x40) != 0;

        // For unused slots, the row delta isn't meaningful (Y=$FF makes it
        // negative or huge) — pin to 0 so the address arithmetic is well
        // defined.  The only thing that matters here is that the pattern
        // address lands in the sprite pattern table, which it does because
        // the sprite-table-select bit is set as PPUCTRL bit 3 (8x8 mode)
        // or tile bit 0 (8x16 mode); for the cleared $FF tile in 8x16 mode
        // bit 0 = 1 picks the $1000 table.
        let mut row: u16 = if in_use {
            (next_line.wrapping_sub(y)).clamp(0, sprite_height - 1) as u16
        } else {
            0
        };

        let (table, tile_idx, in_tile_row) = if sprite_height == 16 {
            let table = u16::from(tile & 0x01) << 12;
            let mut tindex = tile & 0xFE;
            if flip_v && in_use {
                row = 15 - row;
            }
            if row >= 8 {
                tindex = tindex.wrapping_add(1);
                row -= 8;
            }
            (table, tindex, row)
        } else {
            let table = u16::from(self.ctrl.contains(PpuCtrl::SPRITE_PATTERN_HIGH)) << 12;
            let r = if flip_v && in_use { 7 - row } else { row };
            (table, tile, r)
        };

        let addr_lo = table | (u16::from(tile_idx) << 4) | in_tile_row;
        let addr_hi = addr_lo | 0x08;
        self.observe_a12_addr(bus, addr_lo);
        // Sprite CHR fetch: route through `ppu_read_sprite` so MMC5
        // (and any other mapper with split sprite vs. BG CHR banking)
        // can use its sprite-specific bank registers.
        //
        // v3.5.0 — these two reads bypass `read_vram_unobserved`, the choke
        // point that reports every other PPU read, so they report themselves:
        // the MMC5's scanline detector watches the PPU's reads, and a sprite
        // pattern read is one of the reads that breaks a run of matching
        // nametable addresses (`PpuBus::notify_ppu_read`).
        bus.notify_ppu_read(addr_lo);
        let mut lo = bus.ppu_read_sprite(addr_lo);
        self.observe_a12_addr(bus, addr_hi);
        bus.notify_ppu_read(addr_hi);
        let mut hi = bus.ppu_read_sprite(addr_hi);
        // W2 ($2007 Stress): stash the RAW (pre-h-flip) pattern bytes so the
        // per-dot sprite-fetch read cadence (`tick_sprite_fetch_read`) can
        // feed `render_data_bus` for the deferred `$2007` PPUDATA reload.
        {
            self.spr_fetch_lo_raw[slot] = lo;
            self.spr_fetch_hi_raw[slot] = hi;
        }
        // v2.0 (ppu-sprite-shifter-counter): gate the shifter load on the sprite
        // being in-range of `next_line`. On visible scanlines this is a no-op
        // (the eval already guarantees every `in_use` slot is in-range), but on
        // the pre-render line (feature on, `next_line = 5`) it filters the STALE
        // secondary-OAM slots so only sprites whose pixel lands on row 5 load for
        // scanline 0. Default (feature off): load every `in_use` slot.
        let load = in_use && {
            let r = next_line.wrapping_sub(y);
            r >= 0 && r < sprite_height
        };
        if load {
            if flip_h {
                lo = reverse_bits(lo);
                hi = reverse_bits(hi);
            }
            self.spr_shift_lo[slot] = lo;
            self.spr_shift_hi[slot] = hi;
            self.spr_attr[slot] = attr;
            self.spr_x[slot] = xpos;
            // v1.2.0 C3 (hd-pack): stash the 16-byte tile base (in-tile row
            // masked off) for this sprite slot so `emit_pixel` can name the
            // CHR tile. Telemetry only; no new VRAM read here.
            #[cfg(feature = "hd-pack")]
            if self.hd_armed {
                self.hd_spr_addr[slot] = addr_lo & 0x1FF0;
                self.hd_spr_x[slot] = xpos;
                // `in_tile_row` is the post-flip-V fetch row, i.e. exactly the
                // (unflipped) replacement texel row to sample.
                self.hd_spr_off_y[slot] = u8::try_from(in_tile_row & 0x07).unwrap_or(0);
                // CHR-ROM absolute tile index for the sprite, or the CHR-RAM
                // sentinel. A board may bank sprites apart from the background.
                self.hd_spr_idx[slot] = bus.chr_phys_sprite(addr_lo).map_or(HD_CHR_RAM, |o| o / 16);
                self.hd_spr_con[slot] = self.hd_place_sprite(bus, addr_lo, self.hd_spr_idx[slot]);
            }
            // v2.3.2 "Lucid": the sprite's pattern ROW address (in-tile row
            // KEPT, unlike the `hd-pack` tile base above). Captured separately
            // so neither feature's telemetry depends on the other being on.
            #[cfg(feature = "debug-hooks")]
            {
                self.prov_spr_addr[slot] = addr_lo;
                self.note_sprite_load(slot);
            }
        } else {
            #[cfg(feature = "hd-pack")]
            if self.hd_armed {
                self.hd_spr_addr[slot] = HD_TILE_NONE;
            }
            #[cfg(feature = "debug-hooks")]
            {
                self.prov_spr_addr[slot] = crate::provenance::PATTERN_ADDR_NONE;
            }
        }
        // Else: shift regs already cleared in tick_sprite_eval_per_dot.

        // v3.1.0 (`T-SPRITE-LIMIT`): after the eighth REAL fetch, the extra
        // sprites for the same line. A no-op unless the option is on.
        if slot == 7 {
            self.fetch_extra_sprites(bus, next_line, sprite_height);
        }
    }

    /// v3.1.0 (`T-SPRITE-LIMIT`, FE-02): collect and fetch the sprites beyond
    /// the eighth for the next scanline, for display only.
    ///
    /// Runs once per line, after the eighth real sprite fetch, and only when
    /// the option is on, evaluation found eight (so the hardware dropped
    /// some), the line is visible, and the board's CHR reads are pure
    /// ([`PpuBus::chr_reads_are_pure`]: MMC2 / MMC4 latch on CHR reads, the
    /// J.Y. ASIC clocks an IRQ on them, and two boards latch address bits, so
    /// on those the option draws eight as stock). The fetch calls neither
    /// `observe_a12_addr` nor anything else a mapper can see beyond the read,
    /// so A12, mapper IRQs and every emulated byte stay exactly stock.
    ///
    /// Which sprites: an aligned walk of primary OAM from entry 0, skipping
    /// the first eight in range (the ones the hardware draws when evaluation
    /// starts at OAMADDR 0, as it does on every normally rendered line). A line
    /// whose evaluation starts misaligned (a mid-frame `$2003` write, a test
    /// construction) can draw a slightly different set; it is a display
    /// enhancement, not hardware behaviour. The walk reads `oam` directly and
    /// deliberately bypasses the optional OAM-decay read hook, so drawing the
    /// extra sprites can never refresh a decaying DRAM row the game could
    /// later observe.
    fn fetch_extra_sprites<B: PpuBus>(&mut self, bus: &mut B, next_line: i16, height: i16) {
        self.spr_extra_count = 0;
        #[cfg(feature = "hd-pack")]
        self.hd_extra.clear();
        if !self.sprite_limit_disabled
            || self.spr_count < 8
            || !(0..240).contains(&self.scanline)
            || !bus.chr_reads_are_pure()
        {
            return;
        }
        let mut in_range = 0usize;
        for n in 0..64usize {
            let y = i16::from(self.oam[n * 4]);
            let row = next_line.wrapping_sub(y);
            if row < 0 || row >= height {
                continue;
            }
            in_range += 1;
            if in_range <= 8 {
                continue;
            }
            let count = usize::from(self.spr_extra_count);
            if count == MAX_EXTRA_SPRITES {
                break;
            }
            let tile = self.oam[n * 4 + 1];
            let attr = self.oam[n * 4 + 2] & 0xE3;
            let x = self.oam[n * 4 + 3];
            let flip_v = attr & 0x80 != 0;
            #[allow(clippy::cast_sign_loss)] // `row` is in 0..height, checked above
            let mut r = row as u16;
            let (table, tile_idx) = if height == 16 {
                if flip_v {
                    r = 15 - r;
                }
                let base = tile & 0xFE;
                let idx = if r >= 8 { base.wrapping_add(1) } else { base };
                r &= 7;
                (u16::from(tile & 0x01) << 12, idx)
            } else {
                if flip_v {
                    r = 7 - r;
                }
                (
                    u16::from(self.ctrl.contains(PpuCtrl::SPRITE_PATTERN_HIGH)) << 12,
                    tile,
                )
            };
            let addr = table | (u16::from(tile_idx) << 4) | r;
            let mut lo = bus.ppu_read_sprite(addr);
            let mut hi = bus.ppu_read_sprite(addr | 0x08);
            if attr & 0x40 != 0 {
                lo = reverse_bits(lo);
                hi = reverse_bits(hi);
            }
            self.spr_extra_lo[count] = lo;
            self.spr_extra_hi[count] = hi;
            self.spr_extra_attr[count] = attr;
            self.spr_extra_x[count] = x;
            #[cfg(feature = "hd-pack")]
            if self.hd_armed {
                let tile = bus.chr_phys_sprite(addr).map_or(HD_CHR_RAM, |o| o / 16);
                let content = self.hd_place_sprite(bus, addr, tile);
                self.hd_extra.push((addr, tile, content));
            }
            #[cfg(feature = "debug-hooks")]
            {
                self.owner_extra[count] = n as u8;
                self.prov_extra_addr[count] = addr;
            }
            self.spr_extra_count += 1;
        }
    }

    /// The picture ended: hand the sprite-owner capture's frame over.
    #[cfg(feature = "debug-hooks")]
    fn finish_owner_frame(&mut self) {
        let cut = core::mem::take(&mut self.owner_cut);
        if let Some(capture) = self.owner_capture.as_mut() {
            if cut {
                capture.restart(false);
            }
            capture.finish_frame();
        }
    }

    fn advance_dot(&mut self) {
        // Count every PPU master cycle (one per dot processed) for the NES_NTSC
        // colour phase. Output-only / cosmetic; never gates emulation.
        self.dot_counter = self.dot_counter.wrapping_add(1);

        // Odd-frame skip: when the frame is odd and rendering is enabled,
        // the pre-render scanline 261 dot 339 transitions to (0, 0)
        // immediately, skipping dot 340.
        //
        // The rendering check reads `mask_for_skip_check` (two-stage
        // pipeline of `mask`, shifted at the bottom of this function), not
        // `mask` directly. The two-PPU-clock visibility delay between a
        // `$2001` write and this check is what makes blargg
        // `ppu_vbl_nmi/10-even_odd_timing` pass: lockstep applies the
        // PPUMASK write at the *start* of a CPU cycle, while real hardware
        // latches at φ2 (end of cycle). Without the delay the dot-339 skip
        // detector observes the write up to two PPU clocks earlier than
        // hardware does, mispredicting the skip when the write straddles
        // dot 339.
        //
        // The RGB PPUs never skip it (`PpuPalette::skips_odd_frame_dot`).
        if self.scanline == self.region.prerender_line()
            && self.dot == 339
            && self.odd_frame
            && self.skip_gate_mask().rendering_enabled()
            && self.region == PpuRegion::Ntsc
            && self.active_palette.skips_odd_frame_dot()
        {
            self.dot = 0;
            self.scanline = 0;
            self.frame = self.frame.wrapping_add(1);
            self.odd_frame = !self.odd_frame;
            self.frame_complete = true;
            self.snapshot_ntsc_phase();
            #[cfg(feature = "hd-pack")]
            self.compact_hd_contents();
            #[cfg(feature = "debug-hooks")]
            self.finish_owner_frame();
            self.dot0_replaced = true;
            // The skipped dot is where the loaded shifters would have seen the
            // dot-339 re-arm, so it has not happened yet: they enter scanline 0
            // drawing, and `emit_pixel` releases them after pixel 0 (see
            // `spr_rearm_deferred`). The skip requires rendering on, so the
            // 339 re-arm ran for these slots and this puts them back.
            if self.spr_count > 0 {
                for i in 0..self.spr_count as usize {
                    self.spr_halted[i] = true;
                }
                self.spr_rearm_deferred = true;
            }
            self.mask_for_skip_check = self.mask_skip_pipe1;
            self.mask_skip_pipe1 = self.mask;
            return;
        }

        self.dot += 1;
        if self.dot > 340 {
            self.dot = 0;
            // Advance scanline.
            if self.scanline == self.region.prerender_line() {
                self.scanline = 0;
                self.frame = self.frame.wrapping_add(1);
                self.odd_frame = !self.odd_frame;
                self.frame_complete = true;
                self.snapshot_ntsc_phase();
                #[cfg(feature = "hd-pack")]
                self.compact_hd_contents();
                #[cfg(feature = "debug-hooks")]
                self.finish_owner_frame();
            } else if self.extra_scanlines != 0 && self.scanline + 1 == self.region.prerender_line()
            {
                // v1.7.0 F3 — PPU extra-scanlines overclock. The line just
                // before pre-render is a pure idle vblank line (not visible,
                // not the VBL-set line, not pre-render): repeating it emits no
                // pixels, sets/clears no flags, and fires no VBL/NMI/A12 event
                // — it only adds CPU run-time (the surrounding scheduler still
                // clocks the CPU every third dot). When the counter is exhausted
                // we fall through to the pre-render line as usual. This whole
                // branch is unreachable while `extra_scanlines == 0`, so the
                // default build is byte-identical.
                //
                // The line has run once by the time this is reached, so the first time
                // counts nothing off (v3.8.3; there was one line fewer than asked for).
                if self.extra_lines_remaining == 0 {
                    self.extra_lines_remaining = self.extra_scanlines;
                } else {
                    self.extra_lines_remaining -= 1;
                }
                if self.extra_lines_remaining == 0 {
                    // Done inserting: advance to pre-render as normal.
                    self.scanline += 1;
                }
                // else: hold on this idle line and run it again.
            } else {
                self.scanline += 1;
            }
        }
        self.mask_for_skip_check = self.mask_skip_pipe1;
        self.mask_skip_pipe1 = self.mask;
    }

    /// Whether the dot-256 vertical increment rides the shared `rendering_gate`,
    /// which is the shipped behaviour.
    ///
    /// `u8::MAX` means "follow the shared gate"; any other value gives the
    /// increment its own depth in the shared history.
    #[cfg(feature = "phi2-write-sweep")]
    fn scroll_gate_follows_render_gate() -> bool {
        SCROLL_GATE_LAG.load(core::sync::atomic::Ordering::Relaxed) == u8::MAX
    }

    /// Shipped build: always the shared gate, folded away.
    #[cfg(not(feature = "phi2-write-sweep"))]
    const fn scroll_gate_follows_render_gate() -> bool {
        true
    }

    /// Whether the dot-339 sprite-counter re-arm rides the shared
    /// `rendering_gate`, which is the shipped behaviour.
    ///
    /// `SPRITE_REARM_LAG` uses `u8::MAX` for "follow the shared gate" rather
    /// than a depth, because the shipped wiring is not any depth of the history
    /// -- it is whatever `RENDER_GATE_LAG` resolved to this dot.
    #[cfg(feature = "phi2-write-sweep")]
    fn sprite_rearm_follows_render_gate() -> bool {
        SPRITE_REARM_LAG.load(core::sync::atomic::Ordering::Relaxed) == u8::MAX
    }

    /// Shipped build: always the shared gate, folded away.
    #[cfg(not(feature = "phi2-write-sweep"))]
    const fn sprite_rearm_follows_render_gate() -> bool {
        true
    }

    /// The mask the OAM2 counter's gate consults, at the swept depth. Depth 0
    /// is the live mask -- the shipped read -- so the default build is
    /// unchanged by construction.
    #[cfg(feature = "phi2-write-sweep")]
    fn oam2_gate_rendering(&self) -> bool {
        let depth = OAM2_GATE_LAG.load(core::sync::atomic::Ordering::Relaxed) as usize;
        if depth == 0 {
            self.mask.rendering_enabled()
        } else {
            self.sweep_mask_history[(depth - 1).min(self.sweep_mask_history.len() - 1)]
                .rendering_enabled()
        }
    }

    /// Shipped build: the OAM2 counter carries NO gate of its own.
    ///
    /// v2.6.18. The call site sits inside the shared `render_line &&
    /// rendering_gate` block, so the one-dot-delayed gate is already applied
    /// and an additional conjunct could only make the counter's edges differ
    /// from every other consumer's. It used to conjoin the LIVE mask, which
    /// did exactly that on the DISABLE edge -- see the call site. Depth 2 of
    /// the swept history is this same value, which is why
    /// [`OAM2_GATE_LAG`]'s default is 2 rather than 0.
    // `&self` is unused BY DESIGN and cannot be dropped: the signature has to
    // match the `phi2-write-sweep` variant above, which reads the swept mask
    // history, so the call site stays identical across both builds. Making this
    // an associated function would fork the call site, which is how the two
    // builds start disagreeing about something other than the knob.
    #[allow(clippy::unused_self)]
    #[cfg(not(feature = "phi2-write-sweep"))]
    const fn oam2_gate_rendering(&self) -> bool {
        true
    }

    /// The mask the odd-frame-skip gate consults, at the swept pipeline depth.
    /// Depth 2 returns `mask_for_skip_check` -- the shipped value -- so the
    /// default build is unchanged by construction rather than by claim.
    #[cfg(feature = "phi2-write-sweep")]
    fn skip_gate_mask(&self) -> PpuMask {
        match SKIP_GATE_LAG.load(core::sync::atomic::Ordering::Relaxed) {
            0 => self.mask,
            1 => self.mask_skip_pipe1,
            _ => self.mask_for_skip_check,
        }
    }

    /// Shipped build: the two-stage value, inlined to the same load.
    #[cfg(not(feature = "phi2-write-sweep"))]
    const fn skip_gate_mask(&self) -> PpuMask {
        self.mask_for_skip_check
    }

    const fn is_render_scanline(&self) -> bool {
        // Visible (0..=239) and pre-render line.
        self.scanline >= 0 && self.scanline <= self.region.last_visible_line()
            || self.scanline == self.region.prerender_line()
    }

    /// One dot of the 2C07 forced refresh, called only on a refresh line
    /// (`cached_pal_oam_refresh`): OAMADDR +1 on every even dot except 0.
    /// Out of line and cold so the per-dot hot path carries only the cached
    /// flag test (see the call site in `tick`).
    #[cold]
    #[inline(never)]
    const fn pal_oam_refresh_step(&mut self) {
        if self.dot & 1 == 0 && self.dot != 0 {
            self.oam_addr = self.oam_addr.wrapping_add(1);
        }
    }

    /// v3.7.4 wave 3D (synthesis AO-6) — whether this scanline is inside the
    /// 2C07's forced OAM-refresh window.
    ///
    /// `nesdev_wiki/PPU_OAM.xhtml` ("Dynamic RAM decay"): "the 2C07 (PAL PPU)
    /// forcibly refreshes OAM during scanlines 265 through 310 (starting 24
    /// scanlines after the start of NMI), incrementing the OAM address once
    /// every 2 pixels (except at pixel 0)". `PPU_registers` adds that on the
    /// 2C07 sprite evaluation "can never be fully disabled", and (OAMDMA) that
    /// the refresh is a window "during which OAM cannot be written". The
    /// window does not depend on PPUMASK: the same paragraph says OAM can
    /// still decay with rendering off only "during scanlines 311 and 0-264".
    /// PAL only; the NTSC 2C02 and the Dendy clone (whose vblank runs over
    /// the same line numbers) have no such window, so their output cannot
    /// move. RustyNES-own code, written from the wiki text; it is not part of
    /// the Mesen2-derived OAM-decay region (that model is skipped on PAL).
    #[inline]
    const fn pal_oam_refresh_line(&self) -> bool {
        matches!(self.region, PpuRegion::Pal)
            && self.scanline >= PAL_OAM_REFRESH_FIRST_LINE
            && self.scanline <= PAL_OAM_REFRESH_LAST_LINE
    }
}

/// Resolve an address in `$3F00-$3FFF` to a palette RAM index, applying the
/// `$3F10/$14/$18/$1C → $3F00/$04/$08/$0C` mirror.
const fn palette_index(addr: u16) -> usize {
    let mut idx = (addr & 0x1F) as usize;
    if matches!(idx, 0x10 | 0x14 | 0x18 | 0x1C) {
        idx -= 0x10;
    }
    idx
}

/// Reverse the bit order of a byte (used for horizontally-flipped sprites).
const fn reverse_bits(b: u8) -> u8 {
    b.reverse_bits()
}

#[cfg(test)]
mod tests {
    use super::*;

    // T-73-005 / T-73-006 (Phase 7): pin the per-region timing table so an
    // accidental edit to a region constant trips a test instead of silently
    // mis-timing PAL/Dendy. The runtime frame-structure consequences are
    // gated by the integration test in
    // `crates/rustynes-test-harness/tests/region_timing.rs`.
    #[test]
    fn ppu_region_constants_match_hardware() {
        // NTSC: 262 lines (pre-render 261), VBL@241, no odd-frame skip caveat.
        assert_eq!(PpuRegion::Ntsc.prerender_line(), 261);
        assert_eq!(PpuRegion::Ntsc.vblank_start_line(), 241);
        assert_eq!(PpuRegion::Ntsc.post_reset_mask_cycles(), 29_658);
        // PAL: 312 lines (pre-render 311), VBL@241, longer reset mask.
        assert_eq!(PpuRegion::Pal.prerender_line(), 311);
        assert_eq!(PpuRegion::Pal.vblank_start_line(), 241);
        assert_eq!(PpuRegion::Pal.post_reset_mask_cycles(), 33_132);
        // Dendy: 312 lines, but VBL starts at 291 (the distinguishing trait).
        assert_eq!(PpuRegion::Dendy.prerender_line(), 311);
        assert_eq!(PpuRegion::Dendy.vblank_start_line(), 291);
        assert_eq!(PpuRegion::Dendy.post_reset_mask_cycles(), 33_132);
        // Last visible line is 239 in every region.
        for r in [PpuRegion::Ntsc, PpuRegion::Pal, PpuRegion::Dendy] {
            assert_eq!(r.last_visible_line(), 239);
        }
    }

    /// `AccuracyCoin`'s README states two rules for advancing `OAMADDR` when a
    /// sprite's Y is out of range during evaluation, and they differ by
    /// whether secondary OAM is already full:
    ///
    /// > "the OAM address is incremented by 4 and bitwise ANDed with `$FC`"
    ///
    /// > "If Secondary OAM is full ... you should instead only increment the
    /// > OAM address by 5."
    ///
    /// Both are invisible while `OAMADDR` is a multiple of four, because the
    /// byte index is already 0 at every y-test. They are only observable under
    /// MISALIGNED OAM, and measurement showed the whole corpus reaches that
    /// case just 114 times in a full `AccuracyCoin` run while no test's verdict
    /// depends on it — so this pins it directly instead.
    #[test]
    fn misaligned_oam_out_of_range_advance_follows_both_rules() {
        /// Drive one y-test from a misaligned `OAMADDR` against a Y that is
        /// out of range, and report the resulting `(n, m)`.
        fn out_of_range_advance(full: bool) -> (u8, u8) {
            let mut ppu = Ppu::new(PpuRegion::Ntsc);
            ppu.mask = PpuMask::SHOW_SPRITE;
            ppu.scanline = 10;
            // Misaligned start: OAMADDR $05 seeds n = 1, m = 1.
            ppu.oam_addr = 0x05;
            // The byte the y-test reads is OAM[n*4 + m] = OAM[5]. Make it far
            // out of range for scanline 10.
            ppu.oam[5] = 0xF0;

            // Dot 0 resets the FSM and captures the eval base from OAMADDR.
            ppu.dot = 0;
            ppu.tick_sprite_eval_per_dot();
            assert_eq!(
                (ppu.sprite_eval_n, ppu.sprite_eval_m),
                (1, 1),
                "seeded misaligned"
            );

            if full {
                // Secondary OAM full: evaluation is in overflow-search mode,
                // which is the state the "+5" rule describes.
                ppu.sprite_eval_found = 8;
                ppu.sprite_eval_overflow_search = true;
            }

            // Odd dot reads the byte; the following even dot runs the y-test.
            ppu.dot = 65;
            ppu.tick_sprite_eval_per_dot();
            ppu.dot = 66;
            ppu.tick_sprite_eval_per_dot();
            (ppu.sprite_eval_n, ppu.sprite_eval_m)
        }

        // NOT full: +4 then AND $FC -- n advances and the byte index CLEARS.
        assert_eq!(
            out_of_range_advance(false),
            (2, 0),
            "secondary OAM not full: OAMADDR += 4 & $FC, so the misaligned byte \
             index must be cleared, not carried"
        );

        // FULL: +5 -- n AND m both advance (the classic overflow bug).
        assert_eq!(
            out_of_range_advance(true),
            (2, 2),
            "secondary OAM full: OAMADDR += 5, so both the sprite index and the \
             byte index advance"
        );
    }

    /// v3.1.0 — the three misaligned-evaluation rules the `AccuracyCoin`
    /// `f5f41dc2` re-sync exposed, each pinned on its own so a regression
    /// names the rule it broke:
    ///
    /// 1. evaluation starts at OAMADDR **as of dot 65**, not dot 0 (nesdev
    ///    "PPU registers" -> OAMADDR), so a write during the clear counts;
    /// 2. an in-range Y copies **four** bytes whatever the alignment, also from
    ///    `m = 3`, where the copy crosses into slot `n + 1`;
    /// 3. the fourth byte (X) is range-tested: in range, OAMADDR only steps by
    ///    one and stays misaligned; out of range, it steps and ANDs with `$FC`.
    ///
    /// Each assertion failed against the pre-v3.1.0 FSM (dot-0 seed, a
    /// one-byte copy from `m = 3`, an unconditional realign).
    #[test]
    fn misaligned_oam_eval_starts_at_dot_65_copies_four_bytes_and_tests_x() {
        // (1) Seed at dot 65: OAMADDR 2 written after dot 0. Y at OAM[2] is in
        // range for scanline 10 (Y = 8), and the walk must start there.
        let mut ppu = ppu_after_dot0(0x02, &[(2, 8), (3, 0x11), (4, 0x22), (5, 0x33)]);
        run_dots(&mut ppu, 65, 66);
        assert_eq!(
            ppu.secondary_oam[0], 8,
            "evaluation must read its first Y from OAMADDR as of dot 65 (OAM[2])"
        );

        // (2) Four bytes from m = 3: OAM[3] is Y, OAM[4..=6] belong to slot 1.
        let mut ppu = ppu_after_dot0(0x03, &[(3, 8), (4, 0xA1), (5, 0xA2), (6, 0xA3)]);
        run_dots(&mut ppu, 65, 72);
        assert_eq!(
            ppu.secondary_oam[..4],
            [8, 0xA1, 0xA2, 0xA3],
            "a misaligned in-range sprite copies four bytes, across the slot edge"
        );

        // (3) X range test, from OAMADDR 1: Y = OAM[1], X = OAM[4].
        let x_case = |x: u8| {
            let mut ppu = ppu_after_dot0(0x01, &[(1, 8), (2, 0x11), (3, 0x22), (4, x)]);
            run_dots(&mut ppu, 65, 72);
            u16::from(ppu.sprite_eval_n) * 4 + u16::from(ppu.sprite_eval_m)
        };
        assert_eq!(
            x_case(8),
            0x05,
            "X in range: OAMADDR += 1 only, so the walk stays misaligned at $05"
        );
        assert_eq!(
            x_case(0xF0),
            0x04,
            "X out of range: OAMADDR += 1 then & $FC, realigning to $04"
        );
    }

    /// v2.6.18 — the depth-2 rendering-gate pipeline must SHIFT, not freeze.
    ///
    /// Drives the named pair directly rather than `tick`, so it needs no bus
    /// and — the point — never stores `RENDER_GATE_LAG`, which 13 other tests
    /// in this binary would observe concurrently.
    ///
    /// Against the pre-fix code (`render_gate_prev2 = self.
    /// rendering_enabled_delayed` at tick-end, read back AFTER the depth-2
    /// re-point had already overwritten it) the field is assigned to itself and
    /// the gate reads `false` for every dot of the run. That made every
    /// `lag >= 2` cell of the derivation sweep a measurement of a permanently
    /// disabled gate. The assertions below fail on the first `true`.
    #[cfg(feature = "phi2-write-sweep")]
    #[test]
    fn render_gate_lag_shifts_a_two_dot_pipeline() {
        let mut ppu = Ppu::new(PpuRegion::Ntsc);
        // Power-on: both stages clear, rendering off.
        assert!(!ppu.rendering_enabled_delayed);
        assert!(!ppu.render_gate_prev2);

        // One dot of the pipeline at depth 2, returning the value this dot's
        // gate reads. Mirrors `tick`'s order exactly: re-point, then fill
        // stage N-1 from the live mask, then shift N-1 into N-2.
        let dot = |ppu: &mut Ppu, rendering: bool| -> bool {
            ppu.mask = if rendering {
                PpuMask::SHOW_BG
            } else {
                PpuMask::empty()
            };
            let prev1 = ppu.render_gate_begin_dot(2);
            let gate = ppu.rendering_enabled_delayed;
            // `tick` shifts BEFORE it refills stage N-1; keep that order, or
            // the mutation below stops reproducing the shipped defect.
            ppu.render_gate_end_dot(prev1);
            ppu.rendering_enabled_delayed = ppu.mask.rendering_enabled();
            gate
        };

        // Rendering goes ON and stays on: the gate must follow two dots later.
        assert!(!dot(&mut ppu, true), "dot 1: gate still sees 2 dots ago");
        assert!(!dot(&mut ppu, true), "dot 2: gate still sees 2 dots ago");
        assert!(
            dot(&mut ppu, true),
            "dot 3: the ON edge has shifted through"
        );
        assert!(dot(&mut ppu, true), "dot 4: stays on");

        // Rendering goes OFF: the same two-dot delay, in the other direction.
        assert!(dot(&mut ppu, false), "dot 5: gate still sees rendering on");
        assert!(dot(&mut ppu, false), "dot 6: gate still sees rendering on");
        assert!(
            !dot(&mut ppu, false),
            "dot 7: the OFF edge has shifted through"
        );
    }

    #[test]
    fn reset_clears_the_rendering_gate_pipeline() {
        // `reset` preserves dot/scanline, so gate history that survives it is
        // history from before the reset being applied after it. Every stage
        // must come back false, or a reset mid-scanline can fire the dot-256
        // vertical increment with PPUMASK empty.
        let mut ppu = Ppu::new(PpuRegion::Ntsc);
        ppu.mask = PpuMask::SHOW_BG | PpuMask::SHOW_SPRITE;
        ppu.prev_rendering_enabled = true;
        ppu.rendering_enabled_delayed = true;
        ppu.rendering_enabled_delayed2 = true;

        ppu.reset();

        assert!(ppu.mask.is_empty(), "reset clears PPUMASK");
        assert!(
            !ppu.prev_rendering_enabled,
            "reset must clear prev_rendering_enabled"
        );
        assert!(
            !ppu.rendering_enabled_delayed,
            "reset must clear rendering-gate stage 1"
        );
        assert!(
            !ppu.rendering_enabled_delayed2,
            "reset must clear rendering-gate stage 2 -- otherwise a reset at dot \
             254 reaches dot 256 with rendering history from before the reset"
        );
    }

    #[test]
    fn odd_frame_dot_skip_is_ntsc_only() {
        // The pre-render dot-339 odd-frame skip only fires on NTSC with
        // rendering enabled. Drive a rendering-enabled odd pre-render frame in
        // each region and confirm only NTSC collapses dot 340.
        fn skips(region: PpuRegion) -> bool {
            let mut ppu = Ppu::new(region);
            // Force an odd frame, rendering on, parked at pre-render dot 339.
            ppu.odd_frame = true;
            ppu.mask = PpuMask::SHOW_BG;
            ppu.mask_for_skip_check = PpuMask::SHOW_BG;
            ppu.scanline = region.prerender_line();
            ppu.dot = 339;
            ppu.advance_dot();
            // A skip lands us at (scanline 0, dot 0); no skip steps to dot 340.
            ppu.scanline == 0 && ppu.dot == 0
        }
        assert!(skips(PpuRegion::Ntsc), "NTSC odd frame skips dot 340");
        assert!(!skips(PpuRegion::Pal), "PAL never skips");
        assert!(!skips(PpuRegion::Dendy), "Dendy never skips");
    }

    /// v3.8.0: the RGB PPUs have no short frame. `nesdev_wiki/Vs._System` ("The
    /// RGB PPUs used in the Vs. System never have the missing dot that the 2C02
    /// does") and `PPU_variants` ("keeps 2C03 timing (no skipped dot)").
    #[test]
    fn rgb_ppus_never_skip_the_odd_frame_dot() {
        use crate::palette::PpuPalette;
        let frames = |palette, is_2c05| {
            let mut ppu = Ppu::new(PpuRegion::Ntsc);
            ppu.set_palette(palette, is_2c05, 0);
            ppu.mask = PpuMask::SHOW_BG;
            ppu.mask_skip_pipe1 = PpuMask::SHOW_BG;
            ppu.mask_for_skip_check = PpuMask::SHOW_BG;
            let mut lengths = [0u32; 4];
            for length in &mut lengths {
                let frame = ppu.frame;
                while ppu.frame == frame {
                    ppu.advance_dot();
                    *length += 1;
                }
            }
            lengths
        };
        // Entry 0 is what is left of the line the PPU powers on in.
        assert_eq!(
            frames(PpuPalette::Composite2C02, false)[1..],
            [89_342, 89_341, 89_342]
        );
        for (palette, is_2c05) in [
            (PpuPalette::Rgb2C03, false),
            (PpuPalette::Rgb2C04_0001, false),
            (PpuPalette::Rgb2C04_0002, false),
            (PpuPalette::Rgb2C04_0003, false),
            (PpuPalette::Rgb2C04_0004, false),
            (PpuPalette::Rgb2C05, true),
        ] {
            assert_eq!(
                frames(palette, is_2c05)[1..],
                [89_342; 3],
                "{palette:?} has a short frame"
            );
        }
    }

    /// `T-PPU-POWER-ON-PARITY` (v3.8.0): the first frame after power-on is an
    /// even one, so it keeps all 341 * 262 dots, and the first frame with a dot
    /// missing is the second.
    ///
    /// `nesdev_wiki/PPU_power_up_state.xhtml` gives "odd frame: no" at power and
    /// after reset. `Visual_2C02.xhtml` says which line that means: its preset
    /// "Pre-render scanline, even frame" is "the chip is powered on ... and the
    /// chip has been simulated for 260 complete scanlines", so the first
    /// pre-render line belongs to an even frame. Until v3.8.0 the skip tested
    /// the low bit of the frame number, and the first whole frame is number 1,
    /// so every skip came a frame early.
    #[test]
    fn the_first_frame_after_power_on_is_an_even_one() {
        let mut ppu = Ppu::new(PpuRegion::Ntsc);
        ppu.mask = PpuMask::SHOW_BG;
        let mut to_frame_start = || {
            let mut dots = 0u32;
            while dots < 2 * 341 * 262 {
                ppu.advance_dot();
                dots += 1;
                if ppu.scanline == 0 && ppu.dot == 0 {
                    break;
                }
            }
            dots
        };
        to_frame_start();
        let lengths = [to_frame_start(), to_frame_start(), to_frame_start()];
        assert_eq!(lengths, [341 * 262, 341 * 262 - 1, 341 * 262]);
    }

    /// `T-PPU-WARM-RESET` (v3.8.0): the PPU's `/RST` restarts "the scanline/pixel
    /// counters, and the even/odd frame toggle" (`PPU_pinout`), whatever dot it
    /// comes on, so the frames after it run as they do after power-on.
    #[test]
    fn reset_restarts_the_picture_from_any_dot() {
        for region in [PpuRegion::Ntsc, PpuRegion::Pal, PpuRegion::Dendy] {
            for (scanline, dot) in [(0, 2), (100, 254), (239, 339), (241, 1)] {
                for odd in [false, true] {
                    let mut ppu = Ppu::new(region);
                    ppu.frame = 7;
                    ppu.odd_frame = odd;
                    (ppu.scanline, ppu.dot) = (scanline, dot);
                    ppu.dot_counter = 1_000;
                    ppu.reset();
                    assert_eq!(ppu.frame, 7, "the reset itself ends no frame");
                    let once = ppu.snapshot();
                    ppu.reset();
                    assert!(ppu.snapshot() == once, "a second reset adds nothing");
                    let fresh = Ppu::new(region);
                    assert_eq!(
                        (ppu.scanline, ppu.dot, ppu.odd_frame),
                        (fresh.scanline, fresh.dot, fresh.odd_frame)
                    );
                    assert_eq!(ppu.dot_counter % 3, 0, "the video phase restarts");
                    ppu.advance_dot();
                    assert_eq!((ppu.scanline, ppu.dot), (0, 0));
                    ppu.drop_frame_end();
                    assert_eq!(ppu.frame, 7, "the frame starts over under its number");
                    ppu.drop_frame_end();
                    assert_eq!(ppu.frame, 7, "and only one frame end is dropped");
                    assert!(!ppu.odd_frame, "\"odd frame: no\" after reset");
                }
            }
        }
    }

    /// The register column "After Reset" of `PPU_power_up_state`.
    #[test]
    fn reset_follows_the_power_up_table() {
        let mut ppu = Ppu::new(PpuRegion::Ntsc);
        ppu.ctrl = PpuCtrl::from_bits_truncate(0x90);
        ppu.mask = PpuMask::SHOW_BG;
        ppu.status = PpuStatus::VBLANK;
        ppu.oam_addr = 0x24;
        (ppu.v, ppu.t, ppu.x, ppu.w) = (0x2345, 0x1234, 5, true);
        ppu.data_buffer = 0x77;
        ppu.oam[3] = 0xAB;
        ppu.palette_ram[5] = 0x21;
        ppu.ciram[10] = 0xCD;
        ppu.post_reset_mask_remaining = 0;
        // Work in flight at the reset must not land after it.
        ppu.copy_v_delay = 2;
        ppu.ppudata_sm_countdown = 3;
        ppu.ppudata_v_inc_pending = true;
        ppu.extra_lines_remaining = 4;
        ppu.dot0_replaced = true;
        ppu.spr_count = 3;
        ppu.pattern_latch_stale = true;
        (ppu.oam2_overflowed, ppu.oam2_fetch_frozen) = (true, true);

        ppu.reset();

        assert!(!ppu.pattern_latch_stale, "the next address is whole");
        assert!(!ppu.oam2_overflowed && !ppu.oam2_fetch_frozen);

        assert!(ppu.ctrl.is_empty() && ppu.mask.is_empty());
        assert_eq!((ppu.t, ppu.x, ppu.w), (0, 0, false), "PPUSCROLL, latch");
        assert_eq!(ppu.data_buffer, 0);
        assert_eq!(
            ppu.post_reset_mask_remaining,
            PpuRegion::Ntsc.post_reset_mask_cycles()
        );
        assert!(ppu.status.contains(PpuStatus::VBLANK), "VBL: unchanged");
        assert_eq!(ppu.oam_addr, 0x24, "OAMADDR: unchanged");
        assert_eq!(ppu.v, 0x2345, "\"V is not cleared\"");
        assert_eq!(
            (ppu.oam[3], ppu.palette_ram[5], ppu.ciram[10]),
            (0xAB, 0x21, 0xCD),
            "memory: unchanged"
        );
        assert_eq!((ppu.copy_v_delay, ppu.ppudata_sm_countdown), (0, 0));
        assert!(!ppu.ppudata_v_inc_pending && !ppu.dot0_replaced);
        assert_eq!((ppu.extra_lines_remaining, ppu.spr_count), (0, 0));
    }

    /// Test bus that owns 8 KiB of CHR-RAM with horizontal mirroring map.
    /// CIRAM lives in the PPU; this bus only services CHR + A12.
    struct TestBus {
        chr: [u8; 0x2000],
        a12_count: u32,
        last_a12: bool,
        /// v3.6.1 — `notify_vblank` calls seen.
        vblank_notifications: u32,
        /// v3.6.1 — the `scanline_y` of every `bg_split_state` query.
        split_queries: alloc::vec::Vec<u16>,
    }

    impl TestBus {
        fn new() -> Self {
            Self {
                chr: [0u8; 0x2000],
                a12_count: 0,
                last_a12: false,
                vblank_notifications: 0,
                split_queries: alloc::vec::Vec::new(),
            }
        }
    }

    impl PpuBus for TestBus {
        fn ppu_read(&mut self, addr: u16) -> u8 {
            if addr < 0x2000 {
                self.chr[addr as usize]
            } else {
                0
            }
        }
        fn ppu_write(&mut self, addr: u16, value: u8) {
            if addr < 0x2000 {
                self.chr[addr as usize] = value;
            }
        }
        fn notify_a12(&mut self, level: bool) {
            if level != self.last_a12 {
                self.a12_count += 1;
                self.last_a12 = level;
            }
        }
        fn notify_vblank(&mut self) {
            self.vblank_notifications += 1;
        }
        fn bg_split_state(&mut self, scanline_y: u16, _coarse_x: u16) -> Option<BgSplitState> {
            self.split_queries.push(scanline_y);
            None
        }
        fn nametable_address(&self, addr: u16) -> u16 {
            // Horizontal mirroring: tables 0/1 -> bank 0, 2/3 -> bank 1.
            let table = ((addr.wrapping_sub(0x2000)) / 0x0400) & 0x03;
            let local = addr & 0x03FF;
            let phys = u16::from(table >= 2);
            phys * 0x0400 + local
        }
    }

    fn fresh_ppu() -> (Ppu, TestBus) {
        let mut ppu = Ppu::new(PpuRegion::Ntsc);
        // Drive past the post-reset masking window.
        ppu.post_reset_mask_remaining = 0;
        (ppu, TestBus::new())
    }

    /// An attribute read takes the live-bus splice when `v` moves between its
    /// ALE and read halves, exactly as the nametable read does ("Hybrid
    /// Addresses"): the new `v`'s high bits with the low byte the ALE latched.
    /// The *Rad Racer* case: the ALE drives `$2FEE` (old `v` `$2EF8`,
    /// nametable 3), then a `$2006` copy lands `v = $2300` (nametable 0), and
    /// the read takes `$23EE`. The two bytes differ (`$AA`, palette 2 in every
    /// quadrant, against `$00`), so the attribute latch says which address was
    /// read. v3.6.2 briefly read the ALE's own `$2FEE` here; that rule was
    /// withdrawn (ADR 0030's note of 2026-11-06), and this test fails with it.
    #[test]
    fn an_attribute_read_takes_the_live_bus_hybrid() {
        let (mut p, mut b) = fresh_ppu();
        // Horizontal mirroring (TestBus): nametable 3 is CIRAM bank 1,
        // nametable 0 is bank 0.
        p.ciram[0x0400 + 0x3EE] = 0xAA; // $2FEE, the ALE's address
        p.ciram[0x3EE] = 0x00; // $23EE, the live-v hybrid
        p.ciram[0x3F0] = 0x00; // $23F0, the new v's own attribute byte
        let mut ticks = 0u32;
        while !(p.scanline == 10 && p.dot == 0) {
            p.tick(&mut b);
            ticks += 1;
            assert!(ticks < 2 * VBL_SWEEP_MAX_TICKS, "never reached line 10");
        }
        p.cpu_write_register(1, 0x0A, &mut b);
        // The tick that starts at dot 178 runs the group's attribute ALE, the
        // one at 179 its read.
        while p.dot != 178 {
            p.tick(&mut b);
        }
        p.v = 0x2EF8;
        p.tick(&mut b);
        assert!(p.ale_armed, "the tick at dot 178 armed an ALE");
        assert_eq!(p.address_bus, 0x2FEE, "the ALE drove the old v's attribute");
        // The delayed copy lands at the top of the read half's dot: staged the
        // way a `$2006` second write stages it, one dot from landing.
        p.t = 0x2300;
        p.copy_v_delay = 1;
        p.tick(&mut b);
        assert_eq!(p.copy_v_delay, 0, "the delayed copy landed");
        assert_eq!(p.v, 0x2300, "the landing copied t into v");
        assert!(!p.ale_armed, "the tick at dot 179 was the attribute read");
        assert_eq!(
            p.at_latch, 0x00,
            "the attribute read takes the live-bus hybrid $23EE, not the ALE's $2FEE"
        );
    }

    /// Run a fresh PPU to scanline 10, rendering on, with `v` at `v0` and a
    /// copy of `t` staged so that the next `tick` (which advances to `dot`
    /// and runs the landing check there) is the one it is due on.
    fn ppu_with_copy_due_at(dot: u16, v0: u16, t: u16, coherent: bool) -> (Ppu, TestBus) {
        ppu_with_copy_staged(dot - 1, dot, v0, t, coherent)
    }

    /// As [`ppu_with_copy_due_at`], but stopped earlier, at `start`, with the
    /// copy's countdown set so that it still falls due on `dot`: a test can
    /// then act on the dots before the landing (a `$2001` write the dot
    /// before it, say), which a PPU stopped at `dot - 1` has already passed.
    fn ppu_with_copy_staged(
        start: u16,
        dot: u16,
        v0: u16,
        t: u16,
        coherent: bool,
    ) -> (Ppu, TestBus) {
        assert!(start < dot, "the copy is staged before it falls due");
        let (mut p, mut b) = fresh_ppu();
        p.set_coherent_midline_copy(coherent);
        let mut ticks = 0u32;
        while !(p.scanline == 10 && p.dot == 0) {
            p.tick(&mut b);
            ticks += 1;
            assert!(ticks < 2 * VBL_SWEEP_MAX_TICKS, "never reached line 10");
        }
        p.cpu_write_register(1, 0x0A, &mut b);
        while p.dot != start {
            p.tick(&mut b);
        }
        p.v = v0;
        p.t = t;
        p.copy_v_delay = u8::try_from(dot - start).expect("a short countdown");
        (p, b)
    }

    /// v3.6.2 (`T-RADRACER-COHERENT-COPY`) — with the per-game correction on,
    /// a copy due inside a fetch group (dot 194, the group's nametable READ:
    /// *Rad Racer*'s line-139 case) is held, so that group's whole tile is
    /// fetched from the old `v`, and it lands at the group's coarse-X
    /// increment (dot 200, after the group's last fetch) with the increment
    /// applied to it: from there on `v` is what the unheld copy gives.
    #[test]
    fn the_coherent_copy_holds_a_mid_group_copy_to_the_boundary() {
        let (mut on, mut bo) = ppu_with_copy_due_at(194, 0x2EF9, 0x2300, true);
        let (mut off, mut bf) = ppu_with_copy_due_at(194, 0x2EF9, 0x2300, false);
        on.tick(&mut bo);
        off.tick(&mut bf);
        assert_eq!(on.copy_v_delay, COPY_V_HELD, "held inside the group");
        assert_eq!(on.v, 0x2EF9, "the held copy left v alone");
        assert_eq!(off.copy_v_delay, 0, "the hardware lands it at once");
        assert_eq!(off.v, 0x2300, "the hardware copied t into v mid-group");
        // Through the group's remaining fetch dots (195-199), still held.
        while on.dot != 199 {
            on.tick(&mut bo);
            off.tick(&mut bf);
            assert_eq!(on.copy_v_delay, COPY_V_HELD, "still held at dot {}", on.dot);
        }
        // The tick into dot 200 runs the group's last fetch and then its
        // coarse-X increment, and the held copy lands between the two.
        on.tick(&mut bo);
        off.tick(&mut bf);
        assert_eq!(on.copy_v_delay, 0, "landed at the group's increment");
        assert_eq!(on.v, 0x2301, "t plus the group's coarse-X increment");
        assert_eq!(on.v, off.v, "after the group both agree");
    }

    /// v3.6.2, review round 5 on #640 — a `$2001` toggle near the end of a
    /// group with a held copy. The fetch pipeline (and its coarse-X
    /// increment) sees the rendering bit one dot late, while the hold looks
    /// at the live bit, so a landing that applied the increment itself could
    /// disagree with the hardware path at the toggle. For every dot from the
    /// copy's landing to past the next group, rendering is switched off (and,
    /// separately, off and straight back on) at that dot on two PPUs, one with
    /// the correction and one without, and from the end of the group on both
    /// must hold the same `v` on every dot to the end of the fetch run.
    ///
    /// The copy falls due on every dot of the group (194-200), not only its
    /// nametable read, so a toggle can coincide with the phase-7 landing
    /// itself. Review round 7 on #640 (Antigravity): with the copy due on
    /// dot 200 and rendering switched back on that dot, the hold used to
    /// read the LIVE bit (on) while the phase-7 landing ran under the
    /// fetch's one-dot-late gate (still off), so the copy was held, not
    /// landed, and reached `v` a dot after the hardware's. The hold now
    /// reads the fetch's gate.
    #[test]
    fn a_held_copy_and_an_unheld_one_agree_across_a_rendering_toggle() {
        // Each group's last dot: dot 200 (the line-139 case) and dot 248, the
        // last group the correction holds in (CodeRabbit, review round 8): a
        // copy held there must land in that group's phase-7 step, before the
        // dot-256 vertical increment and the dot-257 copy can see it. Past
        // dot 248 nothing is held: a copy due on dots 249-255 lands at once.
        for group_end in [200u16, 248] {
            let last_due = if group_end == 248 { 255 } else { group_end };
            for due in (group_end - 6)..=last_due {
                let held_until = group_end.max(due - 1);
                for toggle_dot in (due - 6)..=(last_due + 1) {
                    for re_enable in [false, true] {
                        let start = group_end - 14;
                        let (mut on, mut bo) =
                            ppu_with_copy_staged(start, due, 0x2EF9, 0x2300, true);
                        let (mut off, mut bf) =
                            ppu_with_copy_staged(start, due, 0x2EF9, 0x2300, false);
                        while on.dot != 256 {
                            if on.dot == toggle_dot {
                                on.cpu_write_register(1, 0x00, &mut bo);
                                off.cpu_write_register(1, 0x00, &mut bf);
                            }
                            if re_enable && on.dot == toggle_dot + 1 {
                                on.cpu_write_register(1, 0x0A, &mut bo);
                                off.cpu_write_register(1, 0x0A, &mut bf);
                            }
                            on.tick(&mut bo);
                            off.tick(&mut bf);
                            // From the group's phase-7 landing on.
                            if on.dot >= group_end {
                                assert_eq!(
                                    on.v, off.v,
                                    "copy due at dot {due}, toggle at dot {toggle_dot} \
                                     (re-enable {re_enable}): v differs at dot {}",
                                    on.dot
                                );
                            }
                            if on.dot > held_until {
                                assert_ne!(
                                    on.copy_v_delay, COPY_V_HELD,
                                    "copy due at dot {due}, toggle at dot {toggle_dot}: \
                                     still held at dot {}",
                                    on.dot
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    /// The correction holds nothing at a group's first dot (the copy lands
    /// before that group's nametable ALE, so the tile is already coherent)
    /// and nothing at all while it is off.
    #[test]
    fn the_coherent_copy_lands_at_once_on_a_group_boundary() {
        let (mut p, mut b) = ppu_with_copy_due_at(193, 0x2EF9, 0x2300, true);
        p.tick(&mut b);
        assert_eq!(p.copy_v_delay, 0, "landed at phase 0");
        assert_eq!(p.v, 0x2300);
    }

    /// An attribute read never takes a leftover ALE's whole address (a
    /// question from the review of #640). `ale_armed` is cleared only by a
    /// read half, so rendering disabled right after a pattern ALE and
    /// re-enabled on an attribute read dot leaves the pattern address armed.
    /// Injected here at the read dot: the armed `address_bus` is a pattern
    /// address (`$0FF8`, its CHR byte `$FF`, palette 3 in every quadrant);
    /// the read takes the attribute address computed from the live `v` for
    /// its high bits and the octal latch (`$F8`) for its low byte, the same
    /// live-bus splice as every read, so it reads `$23F8` (CIRAM all zero,
    /// palette 0) and never the pattern table.
    #[test]
    fn an_attribute_read_ignores_an_armed_pattern_address() {
        let (mut p, mut b) = fresh_ppu();
        b.chr[0x0FF8] = 0xFF;
        let mut ticks = 0u32;
        while !(p.scanline == 10 && p.dot == 0) {
            p.tick(&mut b);
            ticks += 1;
            assert!(ticks < 2 * VBL_SWEEP_MAX_TICKS, "never reached line 10");
        }
        p.cpu_write_register(1, 0x0A, &mut b);
        while p.dot != 179 {
            p.tick(&mut b);
        }
        // A pattern ALE loads both halves: the bus and the octal latch.
        p.ale_armed = true;
        p.address_bus = 0x0FF8;
        p.octal_latch = 0xF8;
        p.tick(&mut b);
        assert!(!p.ale_armed, "the tick at dot 179 was the attribute read");
        assert_eq!(
            p.at_latch, 0x00,
            "the attribute read takes the live-bus splice $23F8, not the armed pattern address $0FF8"
        );
    }

    /// v3.6.1 — the pre-render line's split queries (line 0's first two
    /// tiles) pass scanline 0, on every region, so an MMC5 split takes row
    /// `$5201 + 0` for them; visible lines pass their own number.
    #[test]
    fn the_pre_render_lines_split_queries_pass_scanline_zero() {
        for region in [PpuRegion::Ntsc, PpuRegion::Pal, PpuRegion::Dendy] {
            let mut p = Ppu::new(region);
            p.post_reset_mask_remaining = 0;
            let mut b = TestBus::new();
            let pre = region.prerender_line();
            // Run to the start of the pre-render line, render on.
            let mut ticks = 0u32;
            while !(p.scanline == pre && p.dot == 0) {
                p.tick(&mut b);
                ticks += 1;
                assert!(
                    ticks < 2 * VBL_SWEEP_MAX_TICKS,
                    "never reached the pre-render line"
                );
            }
            p.cpu_write_register(1, 0x0A, &mut b);
            b.split_queries.clear();
            while p.scanline == pre {
                p.tick(&mut b);
            }
            assert!(
                !b.split_queries.is_empty(),
                "{region:?}: the pre-render line fetches"
            );
            assert!(
                b.split_queries.iter().all(|&y| y == 0),
                "{region:?}: pre-render queries {:?}",
                b.split_queries
            );
            // Line 0's own fetch groups pass 0 too, and line 1's pass 1.
            while p.scanline == 0 {
                p.tick(&mut b);
            }
            b.split_queries.clear();
            while p.scanline == 1 {
                p.tick(&mut b);
            }
            assert!(
                b.split_queries.iter().all(|&y| y == 1),
                "{region:?}: line 1"
            );
        }
    }

    /// v3.6.1 (`T-MMC5-WINDOW-END`) — the mapper hears about vertical blank
    /// on a frame whose VBL flag a `$2002` read suppressed.
    ///
    /// A read at scanline 241 dot 0 (the race window) suppresses the flag
    /// and the NMI for that frame. The PPU still enters vertical blank, and
    /// the MMC5 closes its background-fetch window on this notification, so
    /// before v3.6.1 (which sent it only with the flag) that window stayed
    /// open through the whole blank. The flag itself must stay suppressed.
    #[test]
    fn vblank_reaches_the_mapper_when_a_status_read_suppresses_the_flag() {
        for suppress in [false, true] {
            let (mut p, mut b) = fresh_ppu();
            let line = p.region.vblank_start_line();
            let mut ticks = 0u32;
            while !(p.scanline == line && p.dot == 0) {
                p.tick(&mut b);
                ticks += 1;
                assert!(ticks < VBL_SWEEP_MAX_TICKS, "never reached 241:0");
            }
            assert_eq!(b.vblank_notifications, 0);
            if suppress {
                let _ = p.cpu_read_register(2, &mut b);
                assert!(p.suppress_vbl_this_frame, "the dot-0 read suppresses");
            }
            for _ in 0..4 {
                p.tick(&mut b);
            }
            assert_eq!(
                b.vblank_notifications, 1,
                "the mapper is told once (suppressed: {suppress})"
            );
            assert_eq!(
                p.status.contains(PpuStatus::VBLANK),
                !suppress,
                "the CPU-visible flag still follows the suppression"
            );
        }
    }

    /// v3.1.0 (`T-PAL-EMPHASIS`, ACC-01): on the PAL (2C07) and Dendy PPUs
    /// PPUMASK bits 5 and 6 swap meaning. `NESdev` "Colour emphasis": "Bit 5
    /// emphasizes red on the NTSC PPU, and green on the PAL & Dendy PPUs. Bit 6
    /// emphasizes green on the NTSC PPU, and red on the PAL & Dendy PPUs. Bit 7
    /// emphasizes blue on the NTSC, PAL, & Dendy PPUs." The emphasis index the
    /// renderer and the composite filters receive is the PHYSICAL tint (bit 0
    /// red, bit 1 green, bit 2 blue), so on PAL / Dendy it is the mask's bits
    /// with 5 and 6 exchanged.
    #[test]
    fn pal_and_dendy_swap_the_red_and_green_emphasis_bits() {
        let cases = [
            (PpuMask::EMPHASIZE_RED, 0b001u16, 0b010u16),
            (PpuMask::EMPHASIZE_GREEN, 0b010, 0b001),
            (PpuMask::EMPHASIZE_BLUE, 0b100, 0b100),
            (
                PpuMask::EMPHASIZE_RED | PpuMask::EMPHASIZE_BLUE,
                0b101,
                0b110,
            ),
        ];
        for region in [PpuRegion::Ntsc, PpuRegion::Pal, PpuRegion::Dendy] {
            for (mask, ntsc, swapped) in cases {
                let mut p = Ppu::new(region);
                p.post_reset_mask_remaining = 0;
                p.mask = mask; // rendering off: the pixel is the backdrop
                p.update_emph_offset();
                p.palette_ram[palette_index(0x3F00)] = 0x21;
                p.scanline = 10;
                p.dot = 20;
                p.emit_pixel();
                let got = p.index_framebuffer[10 * 256 + 19];
                let want_emph = if region == PpuRegion::Ntsc {
                    ntsc
                } else {
                    swapped
                };
                assert_eq!(
                    got,
                    (want_emph << 6) | 0x21,
                    "{region:?}, mask {:#04x}: emphasis index",
                    mask.bits()
                );
                let off = (10usize * 256 + 19) * 4;
                assert_eq!(
                    &p.framebuffer[off..off + 4],
                    &p.rgba_lut[usize::from(got)],
                    "{region:?}: the RGBA pixel follows the same index"
                );
            }
        }
    }

    // F1.1 (Fathom accuracy remediation) — palette backdrop-override.
    // When rendering is disabled and the VRAM address `v` points into palette
    // space ($3F00-$3FFF), the palette's shared address input is driven by `v`,
    // so the PPU outputs the color at `v & 0x1F` INSTEAD of the universal
    // backdrop ($3F00). This is a display artifact only — palette RAM is never
    // mutated, and rendering-enabled output is unchanged. See `NESdev` "PPU
    // palettes"; mirrors Mesen2 `NesPpu.cpp` / ares output-stage behavior.
    #[test]
    fn palette_backdrop_override_when_rendering_disabled() {
        let (mut p, _b) = fresh_ppu();
        p.mask = PpuMask::empty(); // rendering disabled
        p.palette_ram[palette_index(0x3F00)] = 0x0F; // backdrop
        p.palette_ram[palette_index(0x3F05)] = 0x16; // override target (red)
        p.scanline = 10;
        p.dot = 20; // pixel_x = 19 (visible)
        let off = (10usize * 256 + 19) * 4;
        let red = crate::palette::nes_color_to_rgba(0x16);
        let backdrop = crate::palette::nes_color_to_rgba(0x0F);

        // v in palette range, rendering off -> output palette[v & 0x1F].
        p.v = 0x3F05;
        p.emit_pixel();
        assert_eq!(&p.framebuffer[off..off + 4], &red, "override -> palette[5]");

        // v NOT in palette range, rendering off -> universal backdrop.
        p.v = 0x2000;
        p.emit_pixel();
        assert_eq!(&p.framebuffer[off..off + 4], &backdrop, "non-palette v");

        // Rendering ENABLED with transparent BG -> backdrop, never overridden
        // (the fetch pipeline owns `v` while rendering).
        p.mask = PpuMask::SHOW_BG | PpuMask::SHOW_BG_LEFT;
        p.v = 0x3F05;
        p.emit_pixel();
        assert_eq!(
            &p.framebuffer[off..off + 4],
            &backdrop,
            "enabled -> no override"
        );

        // $3F10 mirrors to $3F00 (universal backdrop), not a distinct entry.
        p.mask = PpuMask::empty();
        p.v = 0x3F10;
        p.emit_pixel();
        assert_eq!(
            &p.framebuffer[off..off + 4],
            &backdrop,
            "$3F10 mirrors backdrop"
        );

        // The override is display-only: palette RAM is unmodified.
        assert_eq!(p.palette_ram[palette_index(0x3F05)], 0x16);
    }

    // F1.2 (Fathom) — OAM / $2004 quirks. Both behaviors below are already
    // implemented and covered by the AccuracyCoin `$2004`/`Sprite0Hit` ROMs;
    // this is a FAST regression guard so an edit trips a unit test instead of
    // only the ~57s ROM battery. (The `OAMADDR & 0xF8` render-start copy is NOT
    // modeled on the DEFAULT revision — Mesen2, ares, and TriCNES all omit it as
    // a revision-dependent, oracle-less corner. As of v2.1.7 P5 the related
    // OAMADDR `$2003` write-during-render corruption is available as an opt-in
    // `PpuRevision::Rp2c02G` model; see `docs/accuracy-ledger.md`.)
    #[test]
    fn oam_2004_attribute_mask_and_oamaddr_257_320_forcing() {
        // (1) $2004 read of a sprite ATTRIBUTE byte (OAM offset & 3 == 2) masks
        // bits 4-2 with $E3 (they don't exist in OAM); other bytes are unmasked.
        // Read outside the rendering windows so the plain OAM path is taken.
        let (mut p, mut b) = fresh_ppu();
        p.mask = PpuMask::empty(); // rendering disabled
        p.scanline = 250; // vblank -> not a render scanline
        p.oam[2] = 0xFF; // attribute byte
        p.oam[1] = 0xFF; // tile byte (no mask)
        p.oam_addr = 2;
        assert_eq!(p.cpu_read_register(4, &mut b), 0xE3, "attr byte $E3-masked");
        p.oam_addr = 1;
        assert_eq!(
            p.cpu_read_register(4, &mut b),
            0xFF,
            "non-attr byte unmasked"
        );

        // (2) OAMADDR is forced to 0 across dots 257-320 of a rendered scanline
        // (the sprite-tile-load interval), washing away a perturbed value.
        let (mut p, mut b) = fresh_ppu();
        p.mask = PpuMask::SHOW_BG | PpuMask::SHOW_SPRITE;
        p.scanline = 10; // visible render line
        p.dot = 256;
        p.oam_addr = 0x40; // perturbed; nothing but the 257-320 wash zeroes it
        for _ in 0..70 {
            p.tick(&mut b); // dot 256 -> 326, through the whole window
        }
        assert_eq!(p.oam_addr, 0, "OAMADDR washed to 0 across dots 257-320");
    }

    // v2.1.4 F2.3 — optional OAM decay (opt-in, default-OFF). Models Mesen2's
    // `ReadSpriteRam`: a row un-refreshed for > OAM_DECAY_CPU_CYCLES CPU cycles
    // decays to `((sprAddr & 3) == 2) ? (sprAddr & 0xE3) : sprAddr` on the next
    // read. The read path used here is the plain (non-rendering) `$2004` read —
    // `mask` empty + a vblank scanline keeps out of the rendering / dot-1-64 /
    // dot-257-320 forcing windows.
    #[test]
    fn oam_decay_disabled_by_default_leaves_oam_untouched() {
        let (mut p, mut b) = fresh_ppu();
        p.mask = PpuMask::empty();
        p.scanline = 250; // vblank — plain OAM read path
        // Seed a distinctive value in row 0 (bytes 0..8).
        for i in 0..8u8 {
            p.oam[i as usize] = 0xAA;
        }
        // Advance the clock WELL past the decay window with no OAM access.
        p.dot_counter = (OAM_DECAY_CPU_CYCLES + 10_000) * 3;
        // Default is disabled — a read must return the seeded byte, and OAM must
        // be byte-for-byte unchanged (no decay pattern written).
        p.oam_addr = 0;
        assert!(!p.oam_decay_enabled(), "decay off by default");
        assert_eq!(
            p.cpu_read_register(4, &mut b),
            0xAA,
            "no decay when disabled"
        );
        for i in 0..8usize {
            assert_eq!(p.oam[i], 0xAA, "OAM row untouched when decay disabled");
        }
    }

    #[test]
    fn oam_decay_enabled_decays_stale_row_to_mesen_pattern() {
        let (mut p, mut b) = fresh_ppu();
        p.set_oam_decay(true);
        p.mask = PpuMask::empty();
        p.scanline = 250;
        // Seed row 3 (OAM $18..$20) with a value distinct from the decay pattern.
        for a in 0x18u8..0x20 {
            p.oam[a as usize] = 0x5A;
        }
        // `set_oam_decay(true)` re-based the timestamps to the then-current cycle
        // (0). Advance PAST the window so the row is stale on the next read.
        p.dot_counter = (OAM_DECAY_CPU_CYCLES + 1) * 3;
        // Read byte $1A (an attribute byte: $1A & 3 == 2) — the whole row decays
        // first, then the (now-decayed) byte is returned. Expected decay byte for
        // $1A = $1A & 0xE3 = $02; but `$2004` additionally $E3-masks an attr byte
        // on the way out ($02 & $E3 == $02), so the observed value is $02.
        p.oam_addr = 0x1A;
        let v = p.cpu_read_register(4, &mut b);
        assert_eq!(v, 0x1A & 0xE3, "attribute byte decays to sprAddr & 0xE3");
        // The full row now holds the canonical pattern.
        for a in 0x18u8..0x20 {
            let expect = if a & 0x03 == 0x02 { a & 0xE3 } else { a };
            assert_eq!(p.oam[a as usize], expect, "row byte ${a:02X} decayed");
        }
    }

    #[test]
    fn oam_decay_access_within_window_refreshes_row() {
        let (mut p, mut b) = fresh_ppu();
        p.set_oam_decay(true);
        p.mask = PpuMask::empty();
        p.scanline = 250;
        for a in 0x18u8..0x20 {
            p.oam[a as usize] = 0x5A;
        }
        // Touch the row just before the window closes (elapsed == threshold →
        // still a refresh, not a decay), which re-stamps the timestamp.
        p.dot_counter = OAM_DECAY_CPU_CYCLES * 3;
        p.oam_addr = 0x18;
        assert_eq!(
            p.cpu_read_register(4, &mut b),
            0x5A,
            "in-window read: no decay"
        );
        // Advance another (threshold) cycles from the refresh point — still within
        // the window relative to the refreshed timestamp, so no decay.
        p.dot_counter += OAM_DECAY_CPU_CYCLES * 3;
        p.oam_addr = 0x19;
        assert_eq!(
            p.cpu_read_register(4, &mut b),
            0x5A,
            "refresh kept row alive"
        );
        for a in 0x18u8..0x20 {
            assert_eq!(p.oam[a as usize], 0x5A, "row still holds seeded data");
        }
    }

    #[test]
    fn oam_decay_is_pal_disabled() {
        // PAL's frequent refresh cadence masks decay, so the model never acts
        // there even when enabled (matches Mesen2). Same stale-row setup as the
        // NTSC decay test, but on PAL the read must NOT decay.
        let mut p = Ppu::new(PpuRegion::Pal);
        p.post_reset_mask_remaining = 0;
        let mut b = TestBus::new();
        p.set_oam_decay(true);
        p.mask = PpuMask::empty();
        p.scanline = 250;
        for a in 0x18u8..0x20 {
            p.oam[a as usize] = 0x5A;
        }
        p.dot_counter = (OAM_DECAY_CPU_CYCLES + 1) * 3;
        p.oam_addr = 0x18;
        assert_eq!(p.cpu_read_register(4, &mut b), 0x5A, "PAL: decay disabled");
        for a in 0x18u8..0x20 {
            assert_eq!(p.oam[a as usize], 0x5A, "PAL row untouched");
        }
    }

    #[test]
    fn oam_decay_write_refreshes_row() {
        let (mut p, mut b) = fresh_ppu();
        p.set_oam_decay(true);
        p.mask = PpuMask::empty();
        p.scanline = 250;
        for a in 0x18u8..0x20 {
            p.oam[a as usize] = 0x5A;
        }
        // A `$2004` write of row 3 well past the window still refreshes it, so a
        // subsequent in-window read of that row does not decay.
        p.dot_counter = (OAM_DECAY_CPU_CYCLES + 5_000) * 3;
        p.oam_addr = 0x18;
        p.cpu_write_register(4, 0x33, &mut b); // writes $18, refreshes row 3
        // Read $19 (same row) a short time later — within the window of the write.
        p.dot_counter += 10 * 3;
        p.oam_addr = 0x19;
        assert_eq!(p.cpu_read_register(4, &mut b), 0x5A, "write kept row alive");
    }

    // v2.1.7 P5 — PPU revision + power-up palette (opt-in, default-off).

    #[test]
    fn revision_defaults_to_rp2c02h_no_corruption() {
        let (p, _b) = fresh_ppu();
        assert_eq!(p.revision(), PpuRevision::Rp2c02H, "default revision");
        assert!(
            !p.revision().models_oamaddr_corruption(),
            "default revision models no OAMADDR corruption"
        );
    }

    #[test]
    fn default_revision_2003_write_during_render_does_not_corrupt() {
        // On the default revision a $2003 write mid-render must NOT arm any OAM
        // corruption — the byte-identity guarantee.
        let (mut p, mut b) = fresh_ppu();
        p.mask = PpuMask::SHOW_BG | PpuMask::SHOW_SPRITE;
        p.scanline = 10; // visible render line
        // Distinct row-0 vs row-1 so a spurious copy would be observable.
        for i in 0..8u8 {
            p.oam[i as usize] = 0x11;
            p.oam[8 + i as usize] = 0x22;
        }
        p.cpu_write_register(3, 0x08, &mut b); // OAMADDR = row 1
        assert!(
            !p.oam_corruption_pending,
            "default revision: no corruption armed"
        );
    }

    #[test]
    fn rp2c02g_2003_write_during_render_arms_and_corrupts_row() {
        // On the earlier `Rp2c02G` revision a $2003 write while rendering is
        // active arms the row-copy corruption; committing it copies row 0 over
        // the targeted row (index = value >> 3).
        let (mut p, mut b) = fresh_ppu();
        p.set_revision(PpuRevision::Rp2c02G);
        p.mask = PpuMask::SHOW_BG | PpuMask::SHOW_SPRITE;
        p.scanline = 10; // visible render line
        for i in 0..8u8 {
            p.oam[i as usize] = 0x11; // row 0
            p.oam[8 + i as usize] = 0x22; // row 1 (target)
        }
        p.cpu_write_register(3, 0x08, &mut b); // OAMADDR = 0x08 → row index 1
        assert!(p.oam_corruption_pending, "Rp2c02G: corruption armed");
        assert_eq!(p.oam_corruption_index, 1, "targets row 1");
        // Commit and verify row 1 now mirrors row 0.
        p.process_oam_corruption();
        for i in 0..8u8 {
            assert_eq!(
                p.oam[8 + i as usize],
                0x11,
                "row 1 byte {i} corrupted from row 0"
            );
        }
    }

    /// v3.7.4 wave 3D (synthesis AO-4 / MD-3) — the open-bus decay default is
    /// the cold 2C02G `ppudecay` reading, 0xA00 x 15 = 38,400 NTSC CPU cycles
    /// (21.46 ms), scaled to the same time on the PAL and Dendy CPU clocks
    /// (35,672 and 38,050 cycles), and settable as a hardware option (the
    /// v3.7.3 value, 1,000,000 cycles, stays reachable).
    #[test]
    fn open_bus_decays_after_the_configured_cycles_scaled_per_region() {
        fn decays_after(p: &mut Ppu) -> u32 {
            let mut b = TestBus::new();
            p.post_reset_mask_remaining = 0;
            p.cpu_write_register(0, 0xFF, &mut b); // latch $FF in every group
            let mut n = 0u32;
            while p.open_bus != 0 {
                p.on_cpu_cycle();
                n += 1;
                assert!(n <= 2_000_000, "the latch never decayed");
            }
            n
        }
        assert_eq!(OPEN_BUS_DECAY_DEFAULT_NTSC_CYCLES, 38_400);
        for (region, want) in [
            (PpuRegion::Ntsc, 38_400),
            (PpuRegion::Pal, 35_672),
            (PpuRegion::Dendy, 38_050),
        ] {
            let mut p = Ppu::new(region);
            assert_eq!(
                p.open_bus_decay_cycles(),
                38_400,
                "{region:?} default setting"
            );
            assert_eq!(decays_after(&mut p), want, "{region:?} default decay");
        }
        let mut p = Ppu::new(PpuRegion::Ntsc);
        p.set_open_bus_decay_cycles(OPEN_BUS_DECAY_LEGACY_NTSC_CYCLES);
        assert_eq!(decays_after(&mut p), 1_000_000, "the v3.7.3 value");
        p.set_open_bus_decay_cycles(8_000); // a warm console, ~4.5 ms
        assert_eq!(decays_after(&mut p), 8_000);
        // Out-of-range settings clamp to the documented bounds.
        p.set_open_bus_decay_cycles(0);
        assert_eq!(p.open_bus_decay_cycles(), OPEN_BUS_DECAY_MIN_NTSC_CYCLES);
        p.set_open_bus_decay_cycles(u32::MAX);
        assert_eq!(p.open_bus_decay_cycles(), OPEN_BUS_DECAY_MAX_NTSC_CYCLES);
        // A power cycle (`adopt_settings_from`) keeps the setting.
        p.set_open_bus_decay_cycles(12_345);
        let mut q = Ppu::new(PpuRegion::Ntsc);
        q.adopt_settings_from(&p);
        assert_eq!(q.open_bus_decay_cycles(), 12_345);
        assert_eq!(decays_after(&mut q), 12_345);
    }

    /// v3.7.4 wave 3D (synthesis AO-6) — the 2C07's forced OAM refresh.
    /// `nesdev_wiki/PPU_OAM.xhtml` ("Dynamic RAM decay"): the 2C07 "forcibly
    /// refreshes OAM during scanlines 265 through 310 ... incrementing the OAM
    /// address once every 2 pixels (except at pixel 0)", whether or not
    /// rendering is enabled (`PPU_registers`: on the 2C07 sprite evaluation
    /// "can never be fully disabled"). Dots 2, 4, ..., 340 are 170 increments
    /// a line; 46 lines give 7,820, which is 140 mod 256. NTSC and Dendy have
    /// no such window, and the PAL lines either side of it are untouched.
    #[test]
    fn pal_forced_oam_refresh_steps_oamaddr_every_two_dots_on_lines_265_to_310() {
        fn run_lines(region: PpuRegion, from: i16, lines: i16, mask: PpuMask) -> u8 {
            let mut p = Ppu::new(region);
            p.post_reset_mask_remaining = 0;
            let mut b = TestBus::new();
            p.mask = mask;
            p.scanline = from - 1;
            p.dot = 340;
            p.oam_addr = 0;
            for _ in 0..(i32::from(lines) * 341) {
                p.tick(&mut b);
            }
            p.oam_addr
        }
        let off = PpuMask::empty();
        // One refresh line: 170 steps, rendering off.
        assert_eq!(run_lines(PpuRegion::Pal, 265, 1, off), 170);
        // The whole window: 46 x 170 = 7,820 = 140 (mod 256).
        assert_eq!(run_lines(PpuRegion::Pal, 265, 46, off), 140);
        // Rendering enabled does not stop it (vblank lines render nothing).
        assert_eq!(
            run_lines(
                PpuRegion::Pal,
                265,
                1,
                PpuMask::SHOW_BG | PpuMask::SHOW_SPRITE
            ),
            170
        );
        // The PAL lines either side of the window do not step OAMADDR.
        assert_eq!(run_lines(PpuRegion::Pal, 242, 23, off), 0, "PAL 242-264");
        assert_eq!(run_lines(PpuRegion::Pal, 311, 1, off), 0, "PAL 311");
        // The window's first and last lines step; 264 and 311 do not.
        assert_eq!(run_lines(PpuRegion::Pal, 264, 2, off), 170, "PAL 264-265");
        assert_eq!(run_lines(PpuRegion::Pal, 310, 2, off), 170, "PAL 310-311");
        // Dendy and NTSC have no forced refresh.
        assert_eq!(run_lines(PpuRegion::Dendy, 265, 46, off), 0, "Dendy");
        assert_eq!(run_lines(PpuRegion::Ntsc, 242, 19, off), 0, "NTSC vblank");
    }

    /// AO-6, the other half of the same paragraph: `PPU_registers` (OAMDMA):
    /// the 2C07's forced refresh is a window "during which OAM cannot be
    /// written". A `$2004` write or a DMA byte there leaves OAM unchanged; the
    /// same write before line 265 lands.
    #[test]
    fn pal_forced_oam_refresh_blocks_oam_writes() {
        let (mut p, mut b) = (Ppu::new(PpuRegion::Pal), TestBus::new());
        p.post_reset_mask_remaining = 0;
        p.mask = PpuMask::empty();
        p.oam[0x10] = 0x11;
        p.oam[0x11] = 0x22;
        p.scanline = 280;
        p.oam_addr = 0x10;
        p.cpu_write_register(4, 0xAB, &mut b);
        p.oam_dma_write(0xCD);
        assert_eq!(
            p.oam[0x10], 0x11,
            "$2004 write in the refresh window dropped"
        );
        assert_eq!(p.oam[0x11], 0x22, "DMA byte in the refresh window dropped");
        p.scanline = 250;
        p.oam_addr = 0x10;
        p.cpu_write_register(4, 0xAB, &mut b);
        p.oam_dma_write(0xCD);
        assert_eq!((p.oam[0x10], p.oam[0x11]), (0xAB, 0xCD), "before line 265");
        // The window's boundaries: 264 and 311 write, 265 and 310 do not;
        // a blocked write still advances OAMADDR by 1 and latches open bus.
        for (line, lands) in [(264, true), (265, false), (310, false), (311, true)] {
            p.scanline = line;
            p.oam[0x20] = 0x11;
            p.oam_addr = 0x20;
            p.cpu_write_register(4, 0x5A, &mut b);
            assert_eq!(p.oam[0x20] == 0x5A, lands, "PAL line {line}");
            assert_eq!(p.oam_addr, 0x21, "PAL line {line}: OAMADDR +1");
            assert_eq!(
                p.open_bus, 0x5A,
                "PAL line {line}: the write latches open bus"
            );
        }
        // Dendy (vblank on the same line numbers) and NTSC have no window.
        for (region, line) in [(PpuRegion::Dendy, 280), (PpuRegion::Ntsc, 260)] {
            let (mut n, mut nb) = (Ppu::new(region), TestBus::new());
            n.post_reset_mask_remaining = 0;
            n.scanline = line;
            n.oam_addr = 0x10;
            n.cpu_write_register(4, 0xAB, &mut nb);
            n.oam_dma_write(0xCD);
            assert_eq!(
                (n.oam[0x10], n.oam[0x11]),
                (0xAB, 0xCD),
                "{region:?} line {line}"
            );
        }
    }

    /// v3.7.4 review: the reload rescale is exact and overflow-free for every
    /// `u32`, not only the clamped range, and never exceeds the NTSC count.
    #[test]
    fn open_bus_decay_rescale_holds_for_every_u32() {
        for n in [0u32, 1, 38_400, 1_000_000, u32::MAX] {
            assert_eq!(open_bus_decay_reload_for(PpuRegion::Ntsc, n), n);
            for r in [PpuRegion::Pal, PpuRegion::Dendy] {
                assert!(open_bus_decay_reload_for(r, n) <= n, "{r:?} {n}");
            }
        }
        assert_eq!(open_bus_decay_reload_for(PpuRegion::Pal, 38_400), 35_672);
        assert_eq!(open_bus_decay_reload_for(PpuRegion::Dendy, 38_400), 38_050);
        assert_eq!(
            clamp_open_bus_decay_cycles(0),
            OPEN_BUS_DECAY_MIN_NTSC_CYCLES
        );
        assert_eq!(
            clamp_open_bus_decay_cycles(u32::MAX),
            OPEN_BUS_DECAY_MAX_NTSC_CYCLES
        );
    }

    /// v3.7.4 wave 3D (synthesis AO-9) — the OAMADDR-write corruption is a
    /// 2C02 bug; the 2C07 is exempt. `nesdev_wiki/PPU_registers.xhtml`
    /// ("OAMADDR precautions"): "It is known that in the 2C03, 2C04, 2C05,
    /// and 2C07, OAMADDR works as intended", while "On the Dendy, the latter
    /// bug is required for 2C02 compatibility". So a PAL PPU never arms the
    /// row copy even with the opt-in `Rp2c02G` selection, and a Dendy PPU
    /// (a 2C02-compatible clone on the UA6538) still does.
    #[test]
    fn rp2c02g_2003_write_during_render_is_ntsc_and_dendy_only() {
        for (region, arms) in [
            (PpuRegion::Ntsc, true),
            (PpuRegion::Dendy, true),
            (PpuRegion::Pal, false),
        ] {
            let mut p = Ppu::new(region);
            p.post_reset_mask_remaining = 0;
            let mut b = TestBus::new();
            p.set_revision(PpuRevision::Rp2c02G);
            p.mask = PpuMask::SHOW_BG | PpuMask::SHOW_SPRITE;
            p.scanline = 10; // visible render line in every region
            p.cpu_write_register(3, 0x08, &mut b);
            assert_eq!(
                p.oam_corruption_pending, arms,
                "{region:?}: OAMADDR-write corruption armed = {arms}"
            );
            assert_eq!(p.oam_addr, 0x08, "{region:?}: the write still sets OAMADDR");
        }
    }

    #[test]
    fn rp2c02g_2003_write_outside_render_does_not_corrupt() {
        // Even on the corrupting revision, a $2003 write with rendering disabled
        // (or in vblank) must NOT arm corruption — the glitch is render-gated.
        let (mut p, mut b) = fresh_ppu();
        p.set_revision(PpuRevision::Rp2c02G);
        p.mask = PpuMask::empty(); // rendering disabled
        p.scanline = 250; // vblank
        p.cpu_write_register(3, 0x08, &mut b);
        assert!(
            !p.oam_corruption_pending,
            "Rp2c02G but no rendering: no corruption"
        );
    }

    #[test]
    fn power_up_palette_defaults_zeroed() {
        let (p, _b) = fresh_ppu();
        assert_eq!(p.power_up_palette(), PaletteInit::Zeroed, "default palette");
        assert_eq!(
            p.palette_ram, [0u8; 32],
            "default power-up palette all-zero"
        );
    }

    #[test]
    fn power_up_palette_blargg_applies_masked_pattern() {
        let (mut p, _b) = fresh_ppu();
        p.apply_power_up_palette(PaletteInit::Blargg);
        assert_eq!(p.power_up_palette(), PaletteInit::Blargg);
        // Byte 0 = 0x09, an attr-index that survives the 6-bit mask untouched.
        assert_eq!(p.palette_ram[0], 0x09, "Blargg byte 0");
        // Every cell must be 6-bit masked (matching a `$2007` write path).
        for (i, &b) in p.palette_ram.iter().enumerate() {
            assert_eq!(b, BLARGG_POWER_UP_PALETTE[i] & 0x3F, "cell {i} masked");
        }
        // Re-applying Zeroed restores the byte-identical default state.
        p.apply_power_up_palette(PaletteInit::Zeroed);
        assert_eq!(p.palette_ram, [0u8; 32], "re-zeroed");
    }

    // F1.3 (Fathom) — PPU open-bus refresh map. The Blargg `ppu_open_bus` table
    // is: a read DRIVES (and refreshes) some bits and passes others through from
    // the decay latch. $2000-$2003/$2005/$2006 = all decay; $2004 + $2007
    // (non-palette) = all driven; $2002 = `---D DDDD` (bits 7-5 driven); $2007
    // palette = `DD-- ----` (bits 7-6 decay). The $2002 low-5 case is covered by
    // `ppustatus_*` above; this locks the $2007-palette and write-only cases.
    /// v2.9.5 (a review of #575): on the odd-frame-deferred pixel a drawing
    /// sprite emits its FIRST column at X=0 whatever its own X, so the HD-pack
    /// tile source must record column 0 there. With X=10 the original
    /// `(pixel_x - x) & 7` recorded column 6.
    #[cfg(feature = "hd-pack")]
    #[test]
    fn hd_source_records_column_zero_on_the_deferred_pixel() {
        let (mut p, _b) = fresh_ppu();
        p.mask = PpuMask::SHOW_SPRITE | PpuMask::SHOW_SPRITE_LEFT;
        p.scanline = 0;
        p.dot = 1; // pixel 0
        p.spr_count = 1;
        p.spr_x[0] = 10;
        p.hd_spr_x[0] = 10;
        p.spr_halted[0] = true; // the drawing state the skip leaves it in
        p.spr_shift_lo[0] = 0x80; // an opaque first column
        p.spr_attr[0] = 0;
        p.spr_rearm_deferred = true;
        p.emit_pixel();
        let rec = p.hd_tile_source()[0];
        assert!(rec.is_sprite, "the deferred pixel must be the sprite's");
        assert_eq!(rec.offset_x, 0, "the first column is drawn at X=0");
        assert!(!p.spr_rearm_deferred, "released after pixel 0");
    }

    /// v3.8.2 (S3.1): `adopt_settings_from` moves the HD switch without its frame
    /// of records, being `const`. The switch must arrive, the records must read as
    /// off at once, and the call that follows must free them.
    #[cfg(feature = "hd-pack")]
    #[test]
    fn hd_switch_and_its_frame_stay_together() {
        let (mut on, _) = fresh_ppu();
        let (mut off, _) = fresh_ppu();
        assert_eq!(on.hd_tile_source().len(), FRAMEBUFFER_PIXELS);
        off.set_hd_tile_telemetry(false);
        assert!(off.hd_tile_source().is_empty(), "off frees the frame");
        // Taking another's settings moves neither, in either direction: a switch
        // that is on without its frame would index an empty slice.
        let (other_on, _) = fresh_ppu();
        off.adopt_settings_from(&other_on);
        assert!(!off.hd_tile_telemetry() && off.hd_tile_source().is_empty());
        on.adopt_settings_from(&off);
        assert!(on.hd_tile_telemetry());
        assert_eq!(on.hd_tile_source().len(), FRAMEBUFFER_PIXELS);
    }

    /// v3.8.2 (S2.1): a reset cuts the captured picture. A capture that is armed,
    /// cleared or put back after it starts afresh, with no cut of its own.
    #[cfg(feature = "debug-hooks")]
    #[test]
    fn a_reset_cut_does_not_outlive_its_capture() {
        let (mut ppu, _) = fresh_ppu();
        ppu.set_sprite_owner_capture(true);
        ppu.reset();
        assert!(ppu.owner_cut);
        let stash = ppu.take_provenance();
        ppu.put_provenance(stash);
        assert!(!ppu.owner_cut);
        ppu.reset();
        ppu.clear_sprite_owners();
        assert!(!ppu.owner_cut);
        ppu.reset();
        ppu.set_sprite_owner_capture(false);
        ppu.set_sprite_owner_capture(true);
        assert!(!ppu.owner_cut);
    }

    /// v3.8.2 (S2.1): a reset keeps the evaluation latch and secondary OAM, so it
    /// keeps what is known of where they came from. A copy it interrupts goes on
    /// when rendering returns, from the byte due next or from another.
    #[cfg(feature = "debug-hooks")]
    #[test]
    fn a_reset_keeps_the_owner_side_band_with_its_bytes() {
        for (resume, owner) in [(69, 1), (77, crate::provenance::SPRITE_OWNER_UNKNOWN)] {
            let mut ppu = ppu_after_dot0(0, &[(0, 0xF0), (4, 8), (8, 8)]);
            run_dots(&mut ppu, 65, 68);
            let kept = (ppu.sprite_eval_read_latch, ppu.secondary_oam);
            ppu.reset();
            assert_eq!(kept, (ppu.sprite_eval_read_latch, ppu.secondary_oam));
            ppu.scanline = 10;
            if owner != 1 {
                ppu.sprite_eval_n = 2; // as if evaluation had moved on
            }
            run_dots(&mut ppu, resume, 256);
            assert_eq!(ppu.owner_secondary[0], owner);
        }
    }

    /// Both were `const` before v3.8.2, and a caller may rely on it.
    #[test]
    fn reset_and_adopt_settings_stay_const() {
        const fn call(ppu: &mut Ppu, prev: &Ppu) {
            ppu.adopt_settings_from(prev);
            ppu.reset();
        }
        let (mut ppu, _) = fresh_ppu();
        let (prev, _) = fresh_ppu();
        call(&mut ppu, &prev);
    }

    /// v3.8.2 (S3.1): a tile fetched while the HD telemetry was off left no
    /// address, and what the fields still hold belongs to some earlier tile. So
    /// arming again blanks every one of them, and the pixels they would have
    /// described name no tile.
    #[cfg(feature = "hd-pack")]
    #[test]
    fn arming_hd_telemetry_blanks_the_fetch_addresses() {
        let (mut p, _b) = fresh_ppu();
        // Room for a full line of extra sprites from the start: the fetch, in the
        // middle of a frame, never allocates.
        assert!(p.hd_extra.capacity() >= MAX_EXTRA_SPRITES);
        p.hd_bg_addr_latch = 0x0010;
        p.hd_bg_addr_cur = 0x0020;
        p.hd_bg_addr_next = 0x0030;
        p.hd_bg_idx_latch = 1;
        p.hd_bg_idx_cur = 2;
        p.hd_bg_idx_next = 3;
        p.hd_spr_addr = [0x0040; 8];
        p.hd_spr_idx = [4; 8];
        p.set_hd_tile_telemetry(false);
        p.set_hd_tile_telemetry(true);
        let bg = [p.hd_bg_addr_latch, p.hd_bg_addr_cur, p.hd_bg_addr_next];
        assert_eq!(bg, [HD_TILE_NONE; 3]);
        let idx = [p.hd_bg_idx_latch, p.hd_bg_idx_cur, p.hd_bg_idx_next];
        assert_eq!(idx, [HD_CHR_RAM; 3]);
        assert_eq!(p.hd_spr_addr, [HD_TILE_NONE; 8]);
        assert_eq!(p.hd_spr_idx, [HD_CHR_RAM; 8]);
    }

    /// A restored state carries no telemetry, so what the fields hold is of some
    /// other moment: no tile, too. The finished picture's records stay.
    #[cfg(feature = "hd-pack")]
    #[test]
    fn a_restore_forgets_the_tiles_being_drawn() {
        let (mut p, _b) = fresh_ppu();
        p.set_hd_tile_telemetry(true);
        let state = p.snapshot();
        p.hd_bg_addr_latch = 0x0010;
        p.hd_bg_addr_cur = 0x0020;
        p.hd_bg_addr_next = 0x0030;
        p.hd_spr_addr = [0x0040; 8];
        p.hd_spr_idx = [4; 8];
        p.hd_bg_idx_cur = 2;
        p.hd_extra.push((0x0050, 5, 0));
        p.hd_tile_source[7].chr_addr = 0x0060;
        p.restore(&state).unwrap();
        let bg = [p.hd_bg_addr_latch, p.hd_bg_addr_cur, p.hd_bg_addr_next];
        assert_eq!(bg, [HD_TILE_NONE; 3]);
        assert_eq!(p.hd_spr_addr, [HD_TILE_NONE; 8]);
        assert_eq!(p.hd_spr_idx, [HD_CHR_RAM; 8]);
        assert_eq!(p.hd_bg_idx_cur, HD_CHR_RAM);
        assert_eq!(p.hd_extra, [] as [(u16, u32, u16); 0]);
        assert_eq!(p.hd_tile_source[7].chr_addr, 0x0060);
    }

    /// A PPU on scanline 10 whose dot-0 reset has already run with
    /// OAMADDR 0, so only a later seed can pick up `oam_addr`.
    fn ppu_after_dot0(oam_addr: u8, oam: &[(usize, u8)]) -> Ppu {
        let mut ppu = Ppu::new(PpuRegion::Ntsc);
        ppu.mask = PpuMask::SHOW_SPRITE;
        ppu.scanline = 10;
        ppu.oam.fill(0xFF);
        for &(i, v) in oam {
            ppu.oam[i] = v;
        }
        ppu.oam_addr = 0;
        ppu.dot = 0;
        ppu.tick_sprite_eval_per_dot();
        // The write lands during the clear, after the dot-0 reset.
        ppu.oam_addr = oam_addr;
        ppu
    }

    fn run_dots(ppu: &mut Ppu, from: u16, to: u16) {
        for d in from..=to {
            ppu.dot = d;
            ppu.tick_sprite_eval_per_dot();
        }
        if ppu.spr_handover_due {
            ppu.hand_over_sprites();
        }
    }

    /// v3.8.2 (S2.1): the owner of a sprite in the corners of evaluation. Where
    /// the four bytes are not one entry's, the answer is "unknown", never the
    /// nearest entry. `rustynes-core/tests/sprite_owner.rs` covers the ordinary
    /// case, on whole pictures.
    #[cfg(feature = "debug-hooks")]
    #[test]
    fn sprite_owner_in_the_corners_of_evaluation() {
        use crate::provenance::SPRITE_OWNER_UNKNOWN as UNKNOWN;
        // Y = 8 is in range on scanline 10, $F0 is not.
        let y = |n: usize| (n * 4, 8);

        // OAMADDR aligned but not zero: the walk starts at entry 5, and the
        // sprites keep their numbers.
        let mut ppu = ppu_after_dot0(0x14, &[y(0), y(5), y(9)]);
        run_dots(&mut ppu, 65, 256);
        assert_eq!(ppu.owner_secondary[..2], [5, 9]);
        assert_eq!(ppu.spr_count, 2);

        // OAMADDR misaligned: entry 0's last byte and entry 1's first three are
        // nobody's sprite. The X test then re-aligns, and entry 2 is itself.
        // It is nobody's from the first byte on, should the copy stop there.
        let mut ppu = ppu_after_dot0(0x03, &[(3, 8), (4, 0xF0), (6, 0xF0), y(2)]);
        run_dots(&mut ppu, 65, 66);
        assert_eq!(ppu.secondary_oam[0], 8);
        assert_eq!(ppu.owner_secondary[0], UNKNOWN);
        run_dots(&mut ppu, 67, 256);
        assert_eq!(ppu.owner_secondary[..2], [UNKNOWN, 2]);

        // Cut off part-way: rendering ends after the entry's Y, tile and attribute
        // are copied, and the slot's X is what the clear left. It is drawn, at the
        // wrong place, and is nobody's; whole one dot later, it is entry 0's.
        for (last, owner) in [(66, UNKNOWN), (68, UNKNOWN), (70, UNKNOWN), (72, 0)] {
            let mut ppu = ppu_after_dot0(0, &[y(0)]);
            run_dots(&mut ppu, 65, last);
            assert_eq!(ppu.owner_secondary[0], owner, "after dot {last}");
        }

        // Eight found, then the diagonal search raises the overflow flag from
        // some byte that is not a Y at all: it copies nothing, so it owns
        // nothing. Entry 8 is out of range; entry 9's TILE is what matches.
        let mut oam = [(9 * 4 + 1, 8); 9];
        for (n, entry) in oam.iter_mut().take(8).enumerate() {
            *entry = y(n);
        }
        let mut ppu = ppu_after_dot0(0, &oam);
        run_dots(&mut ppu, 65, 256);
        assert!(ppu.status.contains(PpuStatus::SPRITE_OVERFLOW));
        assert_eq!(ppu.owner_secondary, [0, 1, 2, 3, 4, 5, 6, 7]);

        // Rendering stops after entry 0's Y was copied and starts again on a
        // write dot: the Y is copied a second time, as the tile.
        let mut ppu = ppu_after_dot0(0, &[y(0)]);
        run_dots(&mut ppu, 65, 66);
        assert_eq!(ppu.owner_copying, 0, "so far it is entry 0");
        run_dots(&mut ppu, 100, 256);
        assert_eq!(ppu.secondary_oam[..2], [8, 8]);
        assert_eq!(ppu.owner_secondary[0], UNKNOWN);

        // The next line's clear is cut short after one byte of slot 1.
        let mut ppu = ppu_after_dot0(0, &[y(0), y(1)]);
        run_dots(&mut ppu, 65, 256);
        run_dots(&mut ppu, 12, 12);
        assert_eq!(ppu.secondary_oam[4..6], [8, 0xFF]);
        assert_eq!(ppu.owner_secondary[..2], [0, UNKNOWN]);

        // The row corruption of switching rendering off overwrites one byte.
        let mut ppu = ppu_after_dot0(0, &[y(0), y(1), y(2)]);
        run_dots(&mut ppu, 65, 256);
        ppu.oam_corruption_index = 5;
        ppu.process_oam_corruption();
        assert_eq!(ppu.owner_secondary[..3], [0, UNKNOWN, 2]);
        // The same in the middle of a copy: entry 1's Y and tile are in, and the
        // rest follow. A byte already copied is lost, so the slot is nobody's; one
        // still to come is written over the damage, so the slot is entry 1's.
        let lost = [(1, [UNKNOWN, 1]), (4, [0, UNKNOWN]), (5, [0, UNKNOWN])];
        let mended = [(6, [0, 1]), (7, [0, 1]), (9, [0, 1])];
        for (index, owners) in lost.into_iter().chain(mended) {
            let mut ppu = ppu_after_dot0(0, &[y(0), y(1)]);
            run_dots(&mut ppu, 65, 76);
            ppu.oam_corruption_index = index;
            ppu.process_oam_corruption();
            run_dots(&mut ppu, 77, 256);
            assert_eq!(ppu.owner_secondary[..2], owners, "byte {index}");
        }

        // And by a clear: rendering stops there and starts on the next line after
        // its dot 0, clears the tile, and OAMADDR points at the byte due next.
        let mut ppu = ppu_after_dot0(0, &[y(0)]);
        run_dots(&mut ppu, 65, 68);
        run_dots(&mut ppu, 3, 64);
        ppu.oam_addr = 2;
        run_dots(&mut ppu, 65, 256);
        assert_eq!(ppu.secondary_oam[..2], [8, 0xFF]);
        assert_eq!(ppu.owner_secondary[0], UNKNOWN);

        ppu = ppu_after_dot0(0, &[y(0), y(1), y(2)]);
        run_dots(&mut ppu, 65, 256);
        ppu.oam_corruption_index = 5;
        ppu.process_oam_corruption();
        ppu.oam_corruption_index = 0; // byte 0 onto itself
        ppu.process_oam_corruption();
        assert_eq!(ppu.owner_secondary[..3], [0, UNKNOWN, 2]);
    }

    /// v3.8.2 (S2.1): the owner a slot's SHIFTERS carry. It moves at the pattern
    /// fetch, stays with a slot that loads nothing, and is unknown when the
    /// fetch reads one frozen byte for everything.
    #[cfg(feature = "debug-hooks")]
    #[test]
    fn sprite_owner_moves_with_the_shifters() {
        use crate::provenance::SPRITE_OWNER_UNKNOWN as UNKNOWN;
        let (_, mut bus) = fresh_ppu();
        let mut ppu = ppu_after_dot0(0, &[(12, 8), (28, 8)]);
        run_dots(&mut ppu, 65, 256);
        ppu.owner_slot = [40; 8];
        for slot in 0..8 {
            ppu.fetch_sprite_tile(&mut bus, slot);
        }
        assert_eq!(ppu.owner_slot, [3, 7, 40, 40, 40, 40, 40, 40]);

        // The game writes OAM after the fetch: the sprite is still entry 3's.
        ppu.oam[12] = 0xFF;
        assert_eq!(ppu.sprite_owner(0), 3);

        ppu.oam2_fetch_frozen = true;
        ppu.fetch_sprite_tile(&mut bus, 0);
        assert_eq!(ppu.owner_slot[0], UNKNOWN);

        ppu.clear_sprite_owners();
        assert_eq!(ppu.owner_slot, [UNKNOWN; 8], "a restore knows nothing");
    }

    /// The row of a line's tile is the one its pattern was fetched from. In an MMC5
    /// vertical split the mapper gives it, and `v` holds the other screen's.
    #[cfg(feature = "debug-hooks")]
    #[test]
    fn a_line_scroll_has_the_row_that_was_fetched() {
        let (mut ppu, _) = fresh_ppu();
        ppu.set_sprite_owner_capture(true);
        ppu.scanline = 100;
        ppu.dot = crate::provenance::LineScroll::X + 1;
        ppu.v = 4 << 12;
        ppu.prov_bg_cur = ProvBgAddrs {
            nt: 0x2184,
            at: 0x23C0,
            pattern: 0x1237,
        };
        for (mask, line) in [
            (PpuMask::SHOW_BG, (0x2184, 7)),
            // The backgrounds are fetched for a picture of sprites alone too.
            (PpuMask::SHOW_SPRITE, (0x2184, 7)),
            (PpuMask::empty(), (0, 0)),
        ] {
            ppu.mask = mask;
            ppu.emit_pixel();
            ppu.finish_owner_frame();
            let got = ppu.sprite_owner_frame().expect("armed").lines()[100];
            assert_eq!((got.nt_addr, got.fine_y), line, "{mask:?}");
        }
    }

    /// An OAM DMA byte is a `$2004` write, and "writing any value to any PPU
    /// port ... will fill this latch" (`nesdev_wiki/PPU_registers`, the
    /// `_io_db` latch). So `$2002`'s low five bits read the last DMA byte.
    /// v2.9.5, the sibling's `oracle-vs-documentation.md` 3.1c: the `MiSTer`
    /// core already did this. The oracle did not, and every `AccuracyCoin`
    /// entry reports the same result either way, `Open Bus` included.
    #[test]
    fn oam_dma_byte_fills_the_io_latch() {
        let (mut p, mut b) = fresh_ppu();
        p.open_bus = 0x00;
        p.status = PpuStatus::empty();
        p.oam_dma_write(0xFF);
        assert_eq!(p.cpu_read_register(2, &mut b) & 0x1F, 0x1F);
    }

    #[test]
    fn open_bus_refresh_map_2007_palette_and_write_only() {
        // Reading a WRITE-ONLY register drives no bits -> the full decay latch.
        let (mut p, mut b) = fresh_ppu();
        p.open_bus = 0xA5;
        assert_eq!(
            p.cpu_read_register(0, &mut b),
            0xA5,
            "$2000 read = pure open bus"
        );

        // $2007 PALETTE read drives bits 5-0 (palette) and passes bits 7-6 from
        // open bus (Blargg map: palette = `DD-- ----`).
        let (mut p, mut b) = fresh_ppu();
        p.open_bus = 0xFF; // bits 7-6 set
        p.mask = PpuMask::empty(); // no render-window $FF path
        p.v = 0x3F00;
        p.palette_ram[palette_index(0x3F00)] = 0x15;
        assert_eq!(
            p.cpu_read_register(7, &mut b),
            0x15 | 0xC0,
            "$2007 palette: bits 5-0 palette, 7-6 open bus"
        );
    }

    #[test]
    fn ppustatus_read_clears_vbl_and_w() {
        let (mut p, mut b) = fresh_ppu();
        p.status.insert(PpuStatus::VBLANK);
        p.w = true;
        let v = p.cpu_read_register(2, &mut b);
        assert!(v & 0x80 != 0, "VBL should have been set on read");
        assert!(!p.status.contains(PpuStatus::VBLANK));
        assert!(!p.w);
    }

    #[test]
    fn default_ppu_uses_composite_palette_no_2c05() {
        let (p, _b) = fresh_ppu();
        assert_eq!(p.active_palette, crate::palette::PpuPalette::Composite2C02);
        assert!(!p.is_2c05);
        // map_register is the identity on a non-2C05 PPU.
        for r in 0u8..8 {
            assert_eq!(p.map_register(r), r);
        }
    }

    #[test]
    fn c2c05_swaps_2000_and_2001() {
        let (mut p, mut b) = fresh_ppu();
        p.set_palette(crate::palette::PpuPalette::Rgb2C05, true, 0x3D);
        // A write to $2000 (reg 0) on a 2C05 sets MASK; a write to $2001 sets
        // CTRL. Use a distinct, register-valid value for each.
        // PPUMASK bit 3 = SHOW_BG. PPUCTRL bit 7 = NMI_ENABLE.
        p.cpu_write_register(0, 0b0000_1000, &mut b); // -> MASK SHOW_BG
        assert!(p.mask.contains(PpuMask::SHOW_BG), "$2000 write set MASK");
        assert!(p.ctrl.is_empty(), "$2000 write did NOT touch CTRL");

        let (mut p2, mut b2) = fresh_ppu();
        p2.set_palette(crate::palette::PpuPalette::Rgb2C05, true, 0x3D);
        p2.cpu_write_register(1, 0b1000_0000, &mut b2); // -> CTRL NMI_ENABLE
        assert!(
            p2.ctrl.contains(PpuCtrl::NMI_ENABLE),
            "$2001 write set CTRL on a 2C05"
        );
        assert!(p2.mask.is_empty(), "$2001 write did NOT touch MASK");
    }

    #[test]
    fn c2c05_2002_returns_identifier_in_low_bits() {
        let (mut p, mut b) = fresh_ppu();
        p.set_palette(crate::palette::PpuPalette::Rgb2C05, true, 0x3D);
        // Set the VBL flag so the high bits are deterministic.
        p.status.insert(PpuStatus::VBLANK);
        let v = p.cpu_read_register(2, &mut b);
        // 2C05-02 id = $3D; low 5 bits => $3D & $1F = $1D.
        assert_eq!(v & 0x1F, 0x3D & 0x1F);
        assert!(v & 0x80 != 0, "VBL still reported in bit 7");
    }

    /// AO-11. `PPU_variants`: the RP2C03B is "believed identical to 2C02B.
    /// OAMDATA and PPU palette are not readable"; the RP2C04s are "Equivalent
    /// to 2C02D"; the RC2C05-01 to -04 "behave like 2C03"; and on the
    /// RP2C02E-0 "and all previous revisions, OAMDATA and palette RAM are not
    /// readable". `PPU_registers`: "On PPUs that do not support reading palette
    /// RAM, this memory range behaves the same as the rest of PPU memory", so
    /// a `$3F00` read returns the read buffer, as a `$2000` read does, and
    /// loads it with the byte underneath.
    #[test]
    fn rgb_2c03_palette_read_returns_the_read_buffer() {
        use crate::palette::PpuPalette;
        for palette in [
            PpuPalette::Rgb2C03,
            PpuPalette::Rgb2C04_0001,
            PpuPalette::Rgb2C04_0002,
            PpuPalette::Rgb2C04_0003,
            PpuPalette::Rgb2C04_0004,
            PpuPalette::Rgb2C05,
        ] {
            let (mut p, mut b) = fresh_ppu();
            p.set_palette(palette, false, 0);
            // `$2F05` through `$2007`, then read from `$3F05`, above it.
            p.v = 0x2F05;
            p.cpu_write_register(7, 0x5C, &mut b);
            p.palette_ram[palette_index(0x3F05)] = 0x15;
            p.data_buffer = 0xAB;
            p.v = 0x3F05;
            assert_eq!(
                p.cpu_read_register(7, &mut b),
                0xAB,
                "{palette:?} cannot read palette RAM: the buffer comes back"
            );
            assert_eq!(p.data_buffer, 0x5C, "{palette:?}: the byte at $2F05");
            assert_eq!(p.v, 0x3F06);
        }
    }

    /// The same read while the picture is drawn. The buffer then takes a byte of
    /// the PPU's own fetches a few dots later, never one of palette RAM.
    #[test]
    fn rgb_2c03_palette_read_during_rendering_never_buffers_palette_ram() {
        use crate::palette::PpuPalette;
        for start in 96..104 {
            let (mut p, mut b) = fresh_ppu();
            p.set_palette(PpuPalette::Rgb2C03, false, 0);
            p.palette_ram.fill(0x15);
            p.cpu_write_register(1, 0x18, &mut b);
            p.scanline = 100;
            p.dot = start;
            for _ in 0..8 {
                p.tick(&mut b);
            }
            p.data_buffer = 0xAB;
            p.v = 0x3F05;
            assert_eq!(p.cpu_read_register(7, &mut b), 0xAB, "dot {start}");
            for _ in 0..16 {
                p.tick(&mut b);
                assert_ne!(p.data_buffer, 0x15, "dot {start}: palette RAM was read");
            }
            assert_eq!(p.ppudata_sm_countdown, 0);
            assert_ne!(p.data_buffer, 0xAB, "dot {start}: the buffer was reloaded");
        }
    }

    #[test]
    fn non_2c05_2002_keeps_open_bus_low_bits() {
        // Without is_2c05, the low 5 bits remain open-bus (byte-identical to
        // the legacy path).
        let (mut p, mut b) = fresh_ppu();
        p.cpu_write_register(3, 0x1F, &mut b); // load open bus with $1F
        let v = p.cpu_read_register(2, &mut b);
        assert_eq!(v & 0x1F, 0x1F);
    }

    #[test]
    fn ppustatus_low_5_bits_are_open_bus() {
        let (mut p, mut b) = fresh_ppu();
        // Touch the open-bus latch via a $2003 write.
        p.cpu_write_register(3, 0xAB, &mut b);
        p.status.insert(PpuStatus::VBLANK);
        let v = p.cpu_read_register(2, &mut b);
        // Bits 7-5 from status (only VBL set), bits 4-0 from open-bus (0x0B).
        assert_eq!(v & 0xE0, 0x80);
        assert_eq!(v & 0x1F, 0xAB & 0x1F);
    }

    #[test]
    fn ppustatus_read_preserves_low_5_bits_of_open_bus_latch() {
        // Reading $2002 only refreshes the upper 3 bits of the open-bus
        // latch (the bits sourced from PPUSTATUS); the lower 5 bits must
        // retain their previous value.  Required by the `open_bus_read_test`
        // sub-routine of `cpu_dummy_writes_ppumem.nes` (Bisqwit), which
        // performs `lda $2002; eor $2000` and expects the result to be 0
        // after AND-masking with 0x1F.
        let (mut p, mut b) = fresh_ppu();
        // Seed the open-bus latch via a $2003 write; pick a value with low
        // bits set so the bug-fix is observable.
        p.cpu_write_register(3, 0xAB, &mut b);
        p.status.insert(PpuStatus::VBLANK);
        // Read $2002 — should expose status high bits + latch low 5 bits.
        let v = p.cpu_read_register(2, &mut b);
        assert_eq!(v, 0x80 | (0xAB & 0x1F));
        // Now read $2000 (write-only): should return the refreshed latch
        // = (status & 0xE0) | (old_latch & 0x1F) — i.e., the same value.
        let after = p.cpu_read_register(0, &mut b);
        assert_eq!(
            after, v,
            "$2002 read must refresh only the high 3 bits of open-bus; \
             the low 5 bits must survive into subsequent reads of \
             write-only ports"
        );
    }

    #[test]
    fn ppudata_buffered_read_returns_previous_byte() {
        let (mut p, mut b) = fresh_ppu();
        // CIRAM lives in the PPU now.
        p.ciram[0] = 0xAB;
        p.ciram[1] = 0xCD;
        // Set v to $2000.
        p.cpu_write_register(6, 0x20, &mut b);
        p.cpu_write_register(6, 0x00, &mut b);
        // First read: returns buffer (0), refills from $2000.
        let r1 = p.cpu_read_register(7, &mut b);
        assert_eq!(r1, 0);
        // Second read: returns refill (0xAB), refills with next byte.
        let r2 = p.cpu_read_register(7, &mut b);
        assert_eq!(r2, 0xAB);
        let r3 = p.cpu_read_register(7, &mut b);
        assert_eq!(r3, 0xCD);
    }

    /// The second of two reads in successive CPU cycles: the old byte again, and
    /// the next read finds the byte after the one that was lost.
    #[test]
    fn ppudata_read_in_the_next_cycle_returns_the_held_byte() {
        let (mut p, mut b) = fresh_ppu();
        p.ciram[..4].copy_from_slice(&[0x11, 0x22, 0x33, 0x44]);
        p.v = 0x2001;
        let _ = p.cpu_read_register(7, &mut b);
        let held = p.ppudata_buffer();
        assert_eq!(p.cpu_read_register(7, &mut b), 0x22);
        assert_eq!(p.cpu_read_register_held(7, Some(held), &mut b), 0x22);
        assert_eq!(p.cpu_read_register(7, &mut b), 0x44);
        // A palette read does not come from the buffer.
        p.palette_ram[1] = 0x15;
        p.v = 0x3F01;
        assert_eq!(p.cpu_read_register_held(7, Some(0x2A), &mut b) & 0x3F, 0x15);
    }

    #[test]
    fn ppudata_palette_read_bypasses_buffer() {
        let (mut p, mut b) = fresh_ppu();
        p.palette_ram[0] = 0x12;
        // Stash a different value in the underlying nametable mirror so we
        // see the buffer get the underlying value, not the palette byte.
        p.ciram[0] = 0xCC;
        // Set v to $3F00.
        p.cpu_write_register(6, 0x3F, &mut b);
        p.cpu_write_register(6, 0x00, &mut b);
        let r = p.cpu_read_register(7, &mut b);
        // High 2 bits open-bus. Low 6 bits: 0x12.
        assert_eq!(r & 0x3F, 0x12);
        // Buffer should now contain underlying nametable mirror at $2F00
        // (= $3F00 & $2FFF), via horizontal mirroring tables 2/3 -> bank 1.
    }

    #[test]
    fn ppudata_increment_1_or_32() {
        let (mut p, mut b) = fresh_ppu();
        p.cpu_write_register(6, 0x21, &mut b);
        p.cpu_write_register(6, 0x00, &mut b);
        // Increment by 1 default.
        p.cpu_read_register(7, &mut b);
        assert_eq!(p.v & 0x7FFF, 0x2101);
        // Switch to increment 32.
        p.cpu_write_register(0, PpuCtrl::VRAM_INCREMENT_32.bits(), &mut b);
        p.cpu_read_register(7, &mut b);
        assert_eq!(p.v & 0x7FFF, 0x2121);
    }

    #[test]
    fn ppuctrl_post_reset_mask_window_blocks_writes() {
        let mut p = Ppu::new(PpuRegion::Ntsc);
        // Don't override post_reset_mask_remaining — it's the documented
        // count.
        let mut b = TestBus::new();
        p.cpu_write_register(0, PpuCtrl::NMI_ENABLE.bits(), &mut b);
        assert!(
            !p.ctrl.contains(PpuCtrl::NMI_ENABLE),
            "PPUCTRL write must be ignored during post-reset window"
        );
        // Drive past the window.
        for _ in 0..30_000 {
            p.on_cpu_cycle();
        }
        p.cpu_write_register(0, PpuCtrl::NMI_ENABLE.bits(), &mut b);
        assert!(p.ctrl.contains(PpuCtrl::NMI_ENABLE));
    }

    /// v2.9.8 — `end_warmup` closes the post-reset window at once: the four
    /// masked registers (`$2000`/`$2001`/`$2005`/`$2006`, `NESdev` "PPU power up
    /// state") accept the very next write, with no CPU cycles elapsed. This is
    /// the PPU half of the opt-in Famicom console model.
    #[test]
    fn end_warmup_lets_masked_registers_write_immediately() {
        let mut p = Ppu::new(PpuRegion::Ntsc);
        let mut b = TestBus::new();
        assert_eq!(p.warmup_cycles_remaining(), 29_658);
        p.end_warmup();
        assert_eq!(p.warmup_cycles_remaining(), 0);
        p.cpu_write_register(0, PpuCtrl::NMI_ENABLE.bits(), &mut b);
        assert!(p.ctrl.contains(PpuCtrl::NMI_ENABLE), "$2000 accepted");
        // Greyscale only: a visible PPUMASK change that leaves rendering off,
        // so the `$2006` pair below copies `t -> v` at once.
        p.cpu_write_register(1, 0x01, &mut b);
        assert_eq!(p.mask.bits(), 0x01, "$2001 accepted");
        p.cpu_write_register(6, 0x21, &mut b);
        p.cpu_write_register(6, 0x08, &mut b);
        assert_eq!(p.v & 0x3FFF, 0x2108, "$2006 pair accepted");
        p.cpu_write_register(5, 0x08, &mut b);
        assert!(p.w, "$2005 toggled the write latch");
    }

    #[test]
    fn ppuctrl_nmi_enable_during_vbl_asserts_nmi_immediately() {
        let (mut p, mut b) = fresh_ppu();
        p.status.insert(PpuStatus::VBLANK);
        // NMI not yet enabled => line low.
        assert!(!p.nmi_line);
        p.cpu_write_register(0, PpuCtrl::NMI_ENABLE.bits(), &mut b);
        assert!(p.nmi_line);
    }

    #[test]
    fn ppuscroll_two_writes_load_t_and_x() {
        let (mut p, mut b) = fresh_ppu();
        p.cpu_write_register(5, 0b1010_1011, &mut b); // X = 0xAB
        // t bits 4-0 = X[7:3] = 0b10101 = 0x15. x = X[2:0] = 0b011 = 0x03.
        assert_eq!(p.t & 0x001F, 0x15);
        assert_eq!(p.x, 0x03);
        assert!(p.w);
        p.cpu_write_register(5, 0b0101_1100, &mut b); // Y = 0x5C
        // t bits 14-12 = Y[2:0] = 0b100, t bits 9-5 = Y[7:3] = 0b01011.
        assert_eq!((p.t >> 12) & 0x07, 0x04);
        assert_eq!((p.t >> 5) & 0x1F, 0x0B);
        assert!(!p.w);
    }

    #[test]
    fn ppuaddr_two_writes_copy_t_to_v() {
        let (mut p, mut b) = fresh_ppu();
        p.cpu_write_register(6, 0x3F, &mut b); // high
        // After first write t bits 13-8 = 0x3F & 0x3F; bit 14 cleared.
        assert_eq!((p.t >> 8) & 0x7F, 0x3F);
        assert!(p.w);
        p.cpu_write_register(6, 0x10, &mut b); // low; copy t to v
        assert_eq!(p.v, 0x3F10);
        assert!(!p.w);
    }

    #[test]
    fn vbl_set_and_nmi_at_scanline_241_dot_1() {
        let (mut p, mut b) = fresh_ppu();
        p.cpu_write_register(0, PpuCtrl::NMI_ENABLE.bits(), &mut b);
        // Tick until scanline 241 dot 1.
        // Starting at pre-render dot 0 (after construction we set scanline
        // = prerender_line, dot = 0). Tick advances first. We need to
        // reach scanline 241 dot 1. Simplest: just tick enough.
        let mut saw_nmi = false;
        for _ in 0..(341 * 263) {
            p.tick(&mut b);
            if p.nmi_line {
                saw_nmi = true;
                break;
            }
        }
        assert!(saw_nmi, "NMI must assert during VBlank");
        assert!(p.status.contains(PpuStatus::VBLANK));
    }

    #[test]
    fn frame_complete_latch_fires_once_per_frame() {
        let (mut p, mut b) = fresh_ppu();
        // Tick a full frame's worth.
        let mut frames_seen = 0;
        for _ in 0..(341 * 262 * 2) {
            p.tick(&mut b);
            if p.take_frame_complete() {
                frames_seen += 1;
            }
        }
        assert!(frames_seen >= 2);
    }

    /// v3.8.3: a loaded picture's indices are its own, and draw it again.
    #[test]
    fn a_loaded_picture_has_its_own_indices() {
        let mut a = Ppu::new(PpuRegion::Ntsc);
        for (i, px) in a.framebuffer.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *px = a.rgba_lut[i * 7 % 512];
        }
        let mut b = Ppu::new(PpuRegion::Ntsc);
        b.index_framebuffer.fill(0x21);
        b.restore(&a.snapshot()).unwrap();
        b.index_the_picture();
        for (index, px) in b
            .index_framebuffer
            .iter()
            .zip(b.framebuffer.as_chunks::<4>().0)
        {
            assert_eq!(b.rgba_lut[usize::from(*index)], *px);
        }
        b.framebuffer[..4].copy_from_slice(&[1, 2, 3, 4]);
        b.index_the_picture();
        assert_eq!(b.index_framebuffer[0], 0x0F, "a colour of no palette");
        // Black is black and not `$0D`, which the composite filters put below it.
        let black = b.rgba_lut[0x0F];
        assert_eq!(b.rgba_lut[0x0D], black, "fixture");
        b.framebuffer[..4].copy_from_slice(&black);
        b.index_the_picture();
        assert_eq!(b.index_framebuffer[0], 0x0F);
        // A palette whose emphasized black is another colour than the plain one.
        for index in [0x0D, 0x0F] {
            b.rgba_lut[0x40 | index] = [9, 9, 9, 255];
        }
        b.framebuffer[..4].copy_from_slice(&[9, 9, 9, 255]);
        b.index_the_picture();
        assert_eq!(b.index_framebuffer[0], 0x4F, "not below black");
    }

    /// v3.8.3: a long list of tiles is gone through, and what is shown keeps its bytes.
    #[cfg(feature = "hd-pack")]
    #[test]
    fn a_long_list_of_tiles_is_cut_to_those_shown() {
        let mut p = Ppu::new(PpuRegion::Ntsc);
        let mut bytes = |n: u16| {
            let mut tile = [0xAA; 16];
            tile[..2].copy_from_slice(&n.to_le_bytes());
            p.hd_contents.place(0, HD_CHR_RAM, || tile)
        };
        let places: alloc::vec::Vec<u16> = (0..45_000).map(&mut bytes).collect();
        p.hd_tile_content[7] = places[44_000];
        p.hd_spr_con[3] = places[5];
        p.compact_hd_contents();
        assert!(
            p.hd_tile_contents().len() <= 3,
            "{}",
            p.hd_tile_contents().len()
        );
        let named = |place: u16| p.hd_tile_contents()[usize::from(place)][..2].to_vec();
        assert_eq!(named(p.hd_tile_content[7]), 44_000u16.to_le_bytes());
        assert_eq!(named(p.hd_spr_con[3]), 5u16.to_le_bytes());
    }

    /// A picture may end at the skipped dot of an odd frame too, and the next one needs
    /// the same room.
    #[cfg(feature = "hd-pack")]
    #[test]
    fn the_list_is_looked_at_where_an_odd_frame_ends() {
        let mut p = Ppu::new(PpuRegion::Ntsc);
        let mut bus = TestBus::new();
        for n in 0..45_000u16 {
            let mut tile = [0xAA; 16];
            tile[..2].copy_from_slice(&n.to_le_bytes());
            p.hd_contents.place(0, HD_CHR_RAM, || tile);
        }
        p.mask = PpuMask::from_bits_retain(0x18);
        (p.mask_skip_pipe1, p.mask_for_skip_check) = (p.mask, p.mask);
        (p.scanline, p.dot) = (p.region.prerender_line(), 339);
        p.odd_frame = true;
        p.tick(&mut bus);
        assert_eq!((p.scanline, p.dot), (0, 0), "the dot was skipped");
        assert!(!p.hd_contents.is_full());
    }

    #[test]
    fn index_framebuffer_mirrors_rgba_output() {
        // T-110-A1: the parallel palette-index framebuffer must be a faithful
        // index-space mirror of the RGBA framebuffer — for every emitted pixel,
        // `rgba_lut[index] == framebuffer[pixel]`. This is the contract that
        // makes the index buffer a safe, determinism-neutral output: it carries
        // exactly the LUT index used to produce the displayed RGBA.
        let (mut p, mut b) = fresh_ppu();
        // Enable background rendering so the full visible area is emitted.
        p.cpu_write_register(1, 0x08, &mut b); // PPUMASK: show background
        // Run two full frames so every visible pixel has been written.
        for _ in 0..(341 * 262 * 2) {
            p.tick(&mut b);
        }
        let fb = p.framebuffer();
        let idx = p.index_framebuffer();
        assert_eq!(idx.len(), FRAMEBUFFER_PIXELS);
        for (i, &lut_idx) in idx.iter().enumerate() {
            assert!((lut_idx as usize) < 512, "index in range at pixel {i}");
            let expected = p.rgba_lut[lut_idx as usize];
            assert_eq!(
                &fb[i * 4..i * 4 + 4],
                &expected,
                "pixel {i}: index {lut_idx} must reproduce the RGBA output"
            );
        }
    }

    /// `T-PAL-FILTER-PHASE`: "PAL and Dendy instead have an even number of color
    /// cycles per frame, so the color phase alignment does not change from frame to
    /// frame" (`nesdev_wiki/NTSC_video.xhtml`). Undoing a frame end changes nothing
    /// about it either.
    #[test]
    fn the_phase_of_pal_and_dendy_stands_still() {
        for region in [PpuRegion::Pal, PpuRegion::Dendy] {
            let (_, mut b) = fresh_ppu();
            let mut p = Ppu::new(region);
            p.cpu_write_register(1, 0x08, &mut b);
            let mut seen = [0u32; 3];
            for _ in 0..(341 * 312 * 7) {
                p.tick(&mut b);
                if p.take_frame_complete() {
                    seen[usize::from(p.ntsc_phase())] += 1;
                }
            }
            assert!(seen.iter().sum::<u32>() >= 6, "fixture: {seen:?}");
            assert_eq!(seen[1..], [0, 0], "{region:?}: {seen:?}");
            p.frame_complete = true;
            p.drop_frame_end();
            assert_eq!(p.ntsc_phase(), 0);
        }
    }

    #[test]
    fn ntsc_phase_in_range_and_crawls() {
        // The per-frame NTSC phase must stay in 0..=2 (NTSC) and visit more than
        // one value across frames (the dot-crawl the filter reproduces).
        let (mut p, mut b) = fresh_ppu();
        p.cpu_write_register(1, 0x08, &mut b); // rendering on (odd-frame skip active)
        let mut seen = [false; 3];
        for _ in 0..(341 * 262 * 8) {
            p.tick(&mut b);
            if p.take_frame_complete() {
                let ph = p.ntsc_phase();
                assert!(ph <= 2, "NTSC phase {ph} must be 0..=2");
                seen[ph as usize] = true;
            }
        }
        let distinct = seen.iter().filter(|&&s| s).count();
        assert!(
            distinct >= 2,
            "phase must crawl across frames (saw {distinct})"
        );
    }

    #[test]
    fn palette_mirrors_3f10_alias_3f00() {
        let (mut p, mut b) = fresh_ppu();
        p.cpu_write_register(6, 0x3F, &mut b);
        p.cpu_write_register(6, 0x10, &mut b); // v = $3F10
        p.cpu_write_register(7, 0x21, &mut b); // write palette
        // The mirror should land at index 0 (= $3F00).
        assert_eq!(p.palette_ram[0], 0x21);
        assert_eq!(p.palette_ram[0x10], 0); // not actually written
    }

    #[test]
    fn oamdata_write_increments_oamaddr() {
        let (mut p, mut b) = fresh_ppu();
        p.oam_addr = 0x40;
        p.cpu_write_register(4, 0xCC, &mut b);
        assert_eq!(p.oam[0x40], 0xCC);
        assert_eq!(p.oam_addr, 0x41);
    }

    /// v2.9.7 — the A12 stream the PPU reports is the HARDWARE stream, not
    /// MMC3's filtered view of it.
    ///
    /// Standard layout (BG at `$0000`, sprites at `$1000`), rendering on. In
    /// each of the eight 8-dot sprite-fetch slots (dots 257-320) the PPU reads
    /// two garbage nametable bytes (`$2xxx`, A12 low) and then the sprite's two
    /// pattern bytes (`$1xxx`, A12 high). So A12 rises **eight times per
    /// rendered line**: 240 visible lines plus the pre-render line give
    /// `8 * 241 = 1928` per NTSC frame.
    ///
    /// MMC3 sees one of those per line because its filter ignores a rise
    /// unless A12 was low for about three CPU cycles (nine dots). The first
    /// slot's rise follows the long low of the background fetches; every later
    /// slot's rise follows a four-dot low. The same filter, applied here to
    /// the raw stream, must therefore still count exactly 241.
    ///
    /// Until v2.9.7 the PPU never reported the garbage nametable reads, so it
    /// emitted MMC3's view (241 rises) as if it were the stream, and this test
    /// pinned that. Boards that count raw edges were starved eightfold:
    /// Acclaim's MC-ACC (a divide-by-8 on every edge), whose six local test
    /// games lost their status bars, and mapper 91 submapper 0, whose page
    /// says it counts "64 unfiltered rises of PPU A12".
    #[test]
    fn a12_reports_the_hardware_stream_and_an_mmc3_filter_still_sees_241() {
        struct CountingBus {
            chr: [u8; 0x2000],
            dot: u64,
            last_a12: bool,
            low_since: u64,
            raw_rises: u32,
            filtered_rises: u32,
        }
        impl PpuBus for CountingBus {
            fn ppu_read(&mut self, addr: u16) -> u8 {
                if addr < 0x2000 {
                    self.chr[addr as usize]
                } else {
                    0
                }
            }
            fn ppu_write(&mut self, addr: u16, value: u8) {
                if addr < 0x2000 {
                    self.chr[addr as usize] = value;
                }
            }
            fn notify_a12(&mut self, level: bool) {
                if level == self.last_a12 {
                    return;
                }
                if level {
                    self.raw_rises += 1;
                    // MMC3-style filter, in dots: low for at least 9 dots
                    // (three CPU cycles on NTSC).
                    if self.dot.saturating_sub(self.low_since) >= 9 {
                        self.filtered_rises += 1;
                    }
                } else {
                    self.low_since = self.dot;
                }
                self.last_a12 = level;
            }
            fn nametable_address(&self, addr: u16) -> u16 {
                let table = ((addr.wrapping_sub(0x2000)) / 0x0400) & 0x03;
                let local = addr & 0x03FF;
                let phys = u16::from(table >= 2);
                phys * 0x0400 + local
            }
        }
        let mut p = Ppu::new(PpuRegion::Ntsc);
        p.post_reset_mask_remaining = 0;
        let mut b = CountingBus {
            chr: [0u8; 0x2000],
            dot: 0,
            last_a12: false,
            low_since: 0,
            raw_rises: 0,
            filtered_rises: 0,
        };
        p.cpu_write_register(0, PpuCtrl::SPRITE_PATTERN_HIGH.bits(), &mut b);
        p.cpu_write_register(1, (PpuMask::SHOW_BG | PpuMask::SHOW_SPRITE).bits(), &mut b);
        while !(p.scanline() == 0 && p.dot() == 0) {
            p.tick(&mut b);
            b.dot += 1;
        }
        b.raw_rises = 0;
        b.filtered_rises = 0;
        let start_frame = p.frame();
        while p.frame() == start_frame {
            p.tick(&mut b);
            b.dot += 1;
        }
        assert_eq!(b.raw_rises, 8 * 241, "eight A12 rises per rendered line");
        assert_eq!(
            b.filtered_rises, 241,
            "an MMC3-style filter still sees one rise per rendered line"
        );
    }

    /// T-MMC3-BG-A12: with the background at `$1000` and sprites at `$0000`,
    /// the `NESdev` MMC3 page says the counter "should decrement on PPU cycle
    /// 324 of the previous scanline" -- one dot before the pattern-low
    /// fetch's ALE dot (325), the same convention the sprite path follows
    /// (its rises land at 260, the page's figure for the other arrangement).
    /// Until this change the background reported A12 at its READ dot, two
    /// dots later (326, and 6 for the line's own first tile), which put a
    /// rise caught at the first dot of a CPU cycle one cycle late and failed
    /// blargg `4-scanline_timing` at sub-test 9.
    #[test]
    fn background_a12_rises_at_the_mmc3_pages_dot_324() {
        struct RiseBus {
            chr: [u8; 0x2000],
            last_a12: bool,
            rises: alloc::vec::Vec<(i16, u16)>,
        }
        impl PpuBus for RiseBus {
            fn ppu_read(&mut self, addr: u16) -> u8 {
                if addr < 0x2000 {
                    self.chr[addr as usize]
                } else {
                    0
                }
            }
            fn ppu_write(&mut self, _addr: u16, _value: u8) {}
            fn notify_a12(&mut self, level: bool) {
                if level && !self.last_a12 {
                    self.rises.push((0, 0));
                }
                self.last_a12 = level;
            }
            fn nametable_address(&self, addr: u16) -> u16 {
                addr & 0x07FF
            }
        }
        let mut p = Ppu::new(PpuRegion::Ntsc);
        p.post_reset_mask_remaining = 0;
        let mut b = RiseBus {
            chr: [0u8; 0x2000],
            last_a12: false,
            rises: alloc::vec::Vec::new(),
        };
        p.cpu_write_register(0, PpuCtrl::BG_PATTERN_HIGH.bits(), &mut b);
        p.cpu_write_register(1, (PpuMask::SHOW_BG | PpuMask::SHOW_SPRITE).bits(), &mut b);
        // Run to scanline 9, then record lines 9-10.
        while p.scanline() != 9 {
            p.tick(&mut b);
        }
        b.rises.clear();
        // `tick` advances to the next dot and then processes it, so a rise is
        // stamped with the position AFTER the tick that produced it.
        while p.scanline() != 11 {
            let before = b.rises.len();
            p.tick(&mut b);
            if b.rises.len() > before {
                *b.rises.last_mut().unwrap() = (p.scanline(), p.dot());
            }
        }
        // Scanline 10's first tile: the prefetch on line 9, and the line's
        // own fetches (first visible-tile group starts at dot 1).
        let prefetch: alloc::vec::Vec<u16> = b
            .rises
            .iter()
            .filter(|r| r.0 == 9 && r.1 > 320)
            .map(|r| r.1)
            .collect();
        assert_eq!(
            prefetch,
            [324, 332],
            "the next line's two prefetched tiles rise at 324 and 332"
        );
        // A visible line's dot 0 drives "the same CHR address that is later
        // used to fetch the low background tile byte starting at dot 5"
        // (NESdev PPU rendering, "Cycle 0"), so with the background at
        // `$1000` A12 is already high there.
        let first = b.rises.iter().find(|r| r.0 == 10).map(|r| r.1);
        assert_eq!(
            first,
            Some(0),
            "a visible line's dot 0 drives the BG CHR address"
        );
    }

    /// T-MMC3-BG-A12: scanline 0's dot 0 drives the background CHR address
    /// (A12 high with the background at `$1000`) on an EVEN frame, and not on
    /// an odd frame whose pre-render skip "replac[es] the idle tick at the
    /// beginning of the first visible scanline with the last tick of the last
    /// dummy nametable fetch" (`NESdev` PPU rendering). This test is the
    /// exception's only pin: blargg `4-scanline_timing` synchronises with
    /// `sync_vbl_even`, so no ROM in the corpus reaches the odd-frame case,
    /// and removing the exception leaves both 4-scanline ROMs passing
    /// (measured 2026-10-05).
    #[test]
    fn scanline_0_dot_0_drives_bg_chr_only_when_the_skip_did_not_replace_it() {
        struct LevelBus {
            chr: [u8; 0x2000],
            level: bool,
        }
        impl PpuBus for LevelBus {
            fn ppu_read(&mut self, addr: u16) -> u8 {
                if addr < 0x2000 {
                    self.chr[addr as usize]
                } else {
                    0
                }
            }
            fn ppu_write(&mut self, _addr: u16, _value: u8) {}
            fn notify_a12(&mut self, level: bool) {
                self.level = level;
            }
            fn nametable_address(&self, addr: u16) -> u16 {
                addr & 0x07FF
            }
        }
        let mut p = Ppu::new(PpuRegion::Ntsc);
        p.post_reset_mask_remaining = 0;
        let mut b = LevelBus {
            chr: [0u8; 0x2000],
            level: false,
        };
        p.cpu_write_register(0, PpuCtrl::BG_PATTERN_HIGH.bits(), &mut b);
        p.cpu_write_register(1, (PpuMask::SHOW_BG | PpuMask::SHOW_SPRITE).bits(), &mut b);
        let (mut skipped, mut kept) = (0, 0);
        for _ in 0..4 {
            // Run to the end of the pre-render line, remembering the parity
            // of the frame being completed.
            while !(p.scanline() == p.region.prerender_line() && p.dot() == 338) {
                p.tick(&mut b);
            }
            let odd = p.odd_frame;
            // Step until scanline 0's dot 0 has been processed.
            while !(p.scanline() == 0 && p.dot() == 0) {
                p.tick(&mut b);
            }
            if odd {
                assert!(
                    !b.level,
                    "an odd frame's skip replaces dot 0: A12 stays low"
                );
                skipped += 1;
            } else {
                assert!(b.level, "an even frame's dot 0 drives the BG CHR address");
                kept += 1;
            }
        }
        assert!(skipped > 0 && kept > 0, "both parities were exercised");
    }

    #[test]
    fn a12_transitions_notify_bus() {
        let (mut p, mut b) = fresh_ppu();
        // Set v to $1234 (A12 high), then $0234 (A12 low) — two transitions.
        p.cpu_write_register(6, 0x12, &mut b);
        p.cpu_write_register(6, 0x34, &mut b);
        assert_eq!(b.a12_count, 1);
        p.cpu_write_register(6, 0x02, &mut b);
        p.cpu_write_register(6, 0x34, &mut b);
        assert_eq!(b.a12_count, 2);
    }

    /// v3.7.4 (AO-3 probe): with rendering off, a palette update raises A12
    /// exactly once. `$2006 = $3F,$00` puts `v = $3F00` (bit 12 set) on the
    /// address bus, and the `$2007` writes that follow stay in `$3Fxx`, so
    /// A12 does not fall again until the program points `v` at an address
    /// with bit 12 clear (here `$2000`). This is the clock *Astyanax* gives its MMC3 between its two
    /// `$C001` writes (forum t=26832, p310667: "setting $2006 to $3Fxx clocks
    /// the MMC3, but only once"), and the reason its double-write quirk is
    /// reachable here at all.
    #[test]
    fn a_palette_update_with_rendering_off_raises_a12_once() {
        let (mut p, mut b) = fresh_ppu();
        p.cpu_write_register(1, 0x00, &mut b); // rendering off
        p.cpu_write_register(6, 0x3F, &mut b);
        p.cpu_write_register(6, 0x00, &mut b);
        assert_eq!(b.a12_count, 1, "$2006 = $3F00 raises A12");
        assert!(b.last_a12);
        for i in 0..32 {
            p.cpu_write_register(7, i, &mut b);
        }
        assert_eq!(b.a12_count, 1, "$2007 within $3Fxx keeps A12 high");
        p.cpu_write_register(6, 0x20, &mut b);
        p.cpu_write_register(6, 0x00, &mut b);
        assert_eq!(b.a12_count, 2, "pointing v back at $2000 drops it");
        assert!(!b.last_a12);
    }

    // -------------------------------------------------------------------
    // T-23-002: sprite-evaluation FSM with buggy n+m overflow increment.
    // -------------------------------------------------------------------

    /// Regression: 8 in-range sprites must populate secondary OAM and
    /// leave `spr_count == 8` without setting the `SPRITE_OVERFLOW` flag,
    /// PROVIDED the diagonal-read scan over the remaining 56 sprites
    /// never lands on an in-range byte. To pin that condition we fill
    /// the entire off-screen OAM region with 0xF0, so every byte the
    /// buggy `n+m` walk could land on reads as y=240 (out of range).
    #[test]
    fn sprite_eval_8_sprites_no_overflow() {
        let (mut p, _b) = fresh_ppu();
        p.scanline = 0;
        // 8 in-range sprites with non-zero, non-conflicting byte values
        // that don't read as "in-range y" if the diagonal walk hits them.
        for i in 0..8 {
            let base = i * 4;
            p.oam[base] = 0; // y = 0 (in range)
            p.oam[base + 1] = 0xF0; // tile (also out of range if read as y)
            p.oam[base + 2] = 0xF0;
            p.oam[base + 3] = 0xF0;
        }
        // Sprites 8..63: every byte = 0xF0 so diagonal read finds nothing.
        for i in 8..64 {
            for j in 0..4 {
                p.oam[i * 4 + j] = 0xF0;
            }
        }
        run_per_dot_fsm(&mut p);
        assert_eq!(p.spr_count, 8, "exactly 8 in-range sprites must fill");
        assert!(
            !p.status.contains(PpuStatus::SPRITE_OVERFLOW),
            "8 sprites + all-off-screen-remainder is not overflow"
        );
    }

    /// The headline case: 9 in-range sprites must set `SPRITE_OVERFLOW`.
    /// On real hardware the buggy `n+m` increment reads the wrong byte
    /// of sprite #9, but here sprite #9 is in-range and its y-byte
    /// (which the diagonal walk reads first at n=9, m=0 if found==8)
    /// is in-range, so the flag fires.
    #[test]
    fn sprite_eval_9_sprites_sets_overflow() {
        let (mut p, _b) = fresh_ppu();
        p.scanline = 0;
        for i in 0..9 {
            let base = i * 4;
            p.oam[base] = 0; // y = 0 (in range)
            p.oam[base + 1] = 0xF0; // tile (out of range as y)
            p.oam[base + 2] = 0xF0;
            p.oam[base + 3] = 0xF0;
        }
        for i in 9..64 {
            for j in 0..4 {
                p.oam[i * 4 + j] = 0xF0;
            }
        }
        run_per_dot_fsm(&mut p);
        assert_eq!(p.spr_count, 8, "secondary OAM holds first 8 only");
        assert!(
            p.status.contains(PpuStatus::SPRITE_OVERFLOW),
            "9 in-range sprites must set overflow"
        );
    }

    /// Empty OAM: no in-range sprites, no overflow.
    #[test]
    fn sprite_eval_empty_oam_no_overflow() {
        let (mut p, _b) = fresh_ppu();
        p.scanline = 0;
        // Every byte off-screen, so the eval pass never finds anything
        // and never enters overflow-detection mode.
        for byte in &mut p.oam {
            *byte = 0xF0;
        }
        run_per_dot_fsm(&mut p);
        assert_eq!(p.spr_count, 0);
        assert!(!p.status.contains(PpuStatus::SPRITE_OVERFLOW));
    }

    /// The buggy `n+m` increment: when 8 sprites have been found, the
    /// overflow-detection FSM reads `OAM[n*4+m].y` and increments BOTH
    /// `n` and `m` together on each iteration. If sprite #9 is OUT of
    /// range but sprite #10's *non-y byte* (which the bug reads as a
    /// y-coordinate) happens to be in-range, the overflow flag will
    /// fire — that's the documented hardware quirk, not a bug in our
    /// FSM.
    ///
    /// Construct a case where:
    /// - Sprites 0..7 are in-range (fill secondary OAM, found = 8).
    /// - Sprite 8's y is far off-screen (y = 0xF0, normal y-read would
    ///   say not-in-range).
    /// - Sprite 9's TILE byte (byte index 1, which the buggy m=1 read
    ///   when n=9 lands on) is set to a value that, interpreted as y,
    ///   would put the sprite on the next scanline.
    ///
    /// With the buggy FSM the overflow flag fires because the diagonal
    /// read finds sprite 9's tile byte (= 0) as a "y" that maps to a
    /// row in-range for an 8-tall sprite. A correct (non-buggy) FSM
    /// reading sprite #8's y first would NOT fire because sprite 8 is
    /// out of range.
    ///
    /// This test pins the buggy behavior; flipping it to non-buggy
    /// would change the assertion direction.
    #[test]
    fn sprite_eval_buggy_n_plus_m_finds_diagonal_overflow() {
        let (mut p, _b) = fresh_ppu();
        p.scanline = 0;
        // Start with the entire OAM off-screen.
        for byte in &mut p.oam {
            *byte = 0xF0;
        }
        // Sprites 0..7 in-range with all non-y bytes off-screen.
        for i in 0..8 {
            let base = i * 4;
            p.oam[base] = 0; // y = 0 (in range)
            // bytes 1,2,3 keep the 0xF0 fill so a stray read
            // doesn't mis-fire the diagonal test.
        }
        // Sprite 8 y is 0xF0 (from the bulk fill) — out of range.
        // Sprite 9 tile byte (OAM[9*4+1]) is the second diagonal read
        // target (after sprite 8's y). Setting it to 0 (= in-range y)
        // forces the buggy FSM to fire overflow on the SECOND iteration
        // of the inner loop.
        p.oam[9 * 4 + 1] = 0;
        run_per_dot_fsm(&mut p);
        assert_eq!(p.spr_count, 8);
        assert!(
            p.status.contains(PpuStatus::SPRITE_OVERFLOW),
            "buggy n+m increment must find the diagonal-read overflow at sprite 9 byte 1"
        );
    }

    // -------------------------------------------------------------------
    // Sprite-eval FSM regression corpus. Originally introduced as the
    // parallel-implementation firewall gating the B8 swap from single-
    // shot to per-dot FSM. The single-shot collapse was removed in B8c;
    // these tests are now the regression net pinning the FSM's observable
    // output against a straight-line reference implementation
    // (`reference_eval`).
    //
    // The corpus targets:
    //   - Empty OAM (no in-range)
    //   - Exactly 8 in-range (no overflow)
    //   - 9+ in-range (clean overflow)
    //   - Diagonal-read scenarios (sprite N out-of-range, sprite (N+k)'s
    //     non-y byte in-range)
    //   - 8x8 + 8x16 sprite heights
    //   - Boundary scanlines (0, 1, 239, prerender)
    //
    // Random fuzz + structured edge cases combined give 1013 cases.
    // -------------------------------------------------------------------

    /// Tiny xorshift PRNG so the test is hermetic (no `rand` dep).
    struct XorShift(u64);
    impl XorShift {
        const fn new(seed: u64) -> Self {
            Self(if seed == 0 {
                0xDEAD_BEEF_CAFE_BABE
            } else {
                seed
            })
        }
        const fn next_u64(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }
        fn next_u8(&mut self) -> u8 {
            (self.next_u64() & 0xFF) as u8
        }
    }

    /// Snapshot of the observable post-dot-256 state for equivalence
    /// comparison.
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct EvalObservable {
        secondary_oam: [u8; 32],
        spr_count: u8,
        spr_zero_in_line: bool,
        overflow: bool,
    }

    fn observe(p: &Ppu) -> EvalObservable {
        EvalObservable {
            secondary_oam: p.secondary_oam,
            spr_count: p.spr_count,
            spr_zero_in_line: p.spr_zero_in_line,
            overflow: p.status.contains(PpuStatus::SPRITE_OVERFLOW),
        }
    }

    /// Build a fresh PPU and seed `oam`, `scanline`, and `ctrl` from the
    /// given parameters.
    fn build_case(oam: &[u8; 256], scanline: i16, ctrl: PpuCtrl) -> Ppu {
        let mut p = Ppu::new(PpuRegion::Ntsc);
        p.post_reset_mask_remaining = 0;
        p.oam.copy_from_slice(oam);
        p.scanline = scanline;
        p.ctrl = ctrl;
        // Reset the overflow flag so we can observe per-case sets.
        p.status.remove(PpuStatus::SPRITE_OVERFLOW);
        // Pre-fill secondary OAM with a poison value so the per-dot FSM's
        // clear phase is observable (single-shot also starts by writing
        // $FF into all 32 bytes, so the final state must match).
        p.secondary_oam = [0xAA; 32];
        p.spr_count = 0;
        p.spr_zero_in_line = false;
        p
    }

    /// Drive the per-dot FSM through dots 0..=256 on `p`.
    fn run_per_dot_fsm(p: &mut Ppu) {
        for dot in 0..=256u16 {
            p.dot = dot;
            p.tick_sprite_eval_per_dot();
        }
        p.hand_over_sprites();
    }

    /// Run one case through the FSM and assert observable matches the
    /// expected pinned state. The expected state is built by computing
    /// the result in a non-buggy reference implementation (the
    /// `reference_eval` below).
    fn assert_case_matches(label: &str, oam: &[u8; 256], scanline: i16, ctrl: PpuCtrl) {
        let expected = reference_eval(oam, scanline, ctrl);

        let mut pf = build_case(oam, scanline, ctrl);
        run_per_dot_fsm(&mut pf);
        let actual = observe(&pf);

        assert_eq!(
            expected,
            actual,
            "FSM mismatch for case `{label}` \
             (scanline={scanline}, 8x16={}, sprite_zero_y={:#04x})",
            ctrl.contains(PpuCtrl::SPRITE_SIZE_16),
            oam[0],
        );
    }

    /// Reference implementation: a straight-line sprite-eval emulation
    /// matching the 2C02's behavior, used as the golden expected output
    /// for the FSM regression corpus. Originally the FSM was validated
    /// against the old single-shot collapse via the 1013-case equivalence
    /// harness (B8a); after B8c removed the single-shot, this stand-alone
    /// reference plays the same role.
    fn reference_eval(oam: &[u8; 256], scanline: i16, ctrl: PpuCtrl) -> EvalObservable {
        // Y-test convention: see `tick_sprite_eval_per_dot` docstring.
        // Pre-render uses -1 (always-fail), visible uses the current
        // scanline; sprite Y=N renders on scanlines N+1..=N+h.
        let next_line: i16 = if scanline == PpuRegion::Ntsc.prerender_line() {
            -1
        } else {
            scanline
        };
        let sprite_height: i16 = if ctrl.contains(PpuCtrl::SPRITE_SIZE_16) {
            16
        } else {
            8
        };

        let mut secondary_oam = [0xFFu8; 32];
        let mut found = 0u8;
        let mut spr_zero_in_line = false;
        let mut overflow = false;

        let mut n_idx = 0usize;
        while n_idx < 64 {
            let base = n_idx * 4;
            let y = oam[base] as i16;
            let row = next_line - y;
            if row >= 0 && row < sprite_height {
                let sec_base = (found as usize) * 4;
                secondary_oam[sec_base] = oam[base];
                secondary_oam[sec_base + 1] = oam[base + 1];
                secondary_oam[sec_base + 2] = oam[base + 2];
                secondary_oam[sec_base + 3] = oam[base + 3];
                if n_idx == 0 {
                    spr_zero_in_line = true;
                }
                found += 1;
                if found == 8 {
                    n_idx += 1;
                    let mut m = 0u8;
                    while n_idx < 64 {
                        let nb = n_idx * 4 + (m as usize);
                        let by = oam[nb] as i16;
                        let brow = next_line - by;
                        if brow >= 0 && brow < sprite_height {
                            overflow = true;
                            break;
                        }
                        m = (m + 1) & 0x03;
                        n_idx += 1;
                    }
                    break;
                }
            }
            n_idx += 1;
        }

        EvalObservable {
            secondary_oam,
            spr_count: found,
            spr_zero_in_line,
            overflow,
        }
    }

    #[test]
    fn sprite_fsm_equivalence_edge_cases() {
        // 1: empty OAM (all 0xFF y) -> no found, no overflow.
        let mut oam = [0xFFu8; 256];
        assert_case_matches("empty_oam_y_ff", &oam, 0, PpuCtrl::empty());

        // 2: every byte 0xF0 (out of range) -> no found, no overflow.
        oam = [0xF0u8; 256];
        assert_case_matches("empty_oam_y_f0", &oam, 0, PpuCtrl::empty());

        // 3: 8 in-range sprites, all other bytes 0xF0 -> 8 found, no
        // overflow.
        oam = [0xF0u8; 256];
        for i in 0..8 {
            oam[i * 4] = 0;
        }
        assert_case_matches("8_in_range", &oam, 0, PpuCtrl::empty());

        // 4: 9 in-range sprites -> overflow set.
        oam = [0xF0u8; 256];
        for i in 0..9 {
            oam[i * 4] = 0;
        }
        assert_case_matches("9_in_range", &oam, 0, PpuCtrl::empty());

        // 5: 8 in-range + diagonal-read overflow (sprite 9 byte 1 = 0
        // forces buggy n+m to fire).
        oam = [0xF0u8; 256];
        for i in 0..8 {
            oam[i * 4] = 0;
        }
        oam[9 * 4 + 1] = 0;
        assert_case_matches("diagonal_overflow", &oam, 0, PpuCtrl::empty());

        // 6: 8x16 sprite mode.
        oam = [0xF0u8; 256];
        for i in 0..3 {
            oam[i * 4] = 0;
        }
        assert_case_matches("8x16_mode", &oam, 0, PpuCtrl::SPRITE_SIZE_16);

        // 7: pre-render line (evaluates for scanline 0).
        oam = [0xF0u8; 256];
        for i in 0..5 {
            oam[i * 4] = 0;
        }
        let prerender = PpuRegion::Ntsc.prerender_line();
        assert_case_matches("prerender_line", &oam, prerender, PpuCtrl::empty());

        // 8: last visible scanline.
        oam = [0xF0u8; 256];
        for i in 0..2 {
            oam[i * 4] = 239;
        }
        assert_case_matches("scanline_239", &oam, 238, PpuCtrl::empty());

        // 9: sprite zero NOT in range -> spr_zero_in_line must stay false.
        oam = [0xF0u8; 256];
        oam[0] = 0xF0; // sprite 0 out of range
        for i in 1..3 {
            oam[i * 4] = 0;
        }
        assert_case_matches("zero_out_of_range", &oam, 0, PpuCtrl::empty());

        // 10: sprite zero in range but not first -> still must be true
        // because sprite 0 is at OAM index 0.
        oam = [0xF0u8; 256];
        oam[0] = 0; // sprite 0 in range
        for i in 5..10 {
            oam[i * 4] = 0;
        }
        assert_case_matches("zero_in_range_plus_others", &oam, 0, PpuCtrl::empty());

        // 11: exactly 1 in-range at the last possible sprite (sprite 63).
        oam = [0xF0u8; 256];
        oam[63 * 4] = 0;
        assert_case_matches("only_sprite_63", &oam, 0, PpuCtrl::empty());

        // 12: 8 in-range scattered among the 64 entries.
        oam = [0xF0u8; 256];
        for (slot, &n) in [0u8, 5, 11, 18, 27, 35, 44, 55].iter().enumerate() {
            let _ = slot;
            oam[(n as usize) * 4] = 0;
        }
        assert_case_matches("8_scattered", &oam, 0, PpuCtrl::empty());

        // 13: all 64 sprites in range -> 8 found + overflow.
        oam = [0u8; 256];
        for i in 0..64 {
            oam[i * 4] = 0; // y = 0
            oam[i * 4 + 1] = 0xAB;
            oam[i * 4 + 2] = 0xCD;
            oam[i * 4 + 3] = 0xEF;
        }
        assert_case_matches("all_64_in_range", &oam, 0, PpuCtrl::empty());
    }

    #[test]
    fn sprite_fsm_equivalence_randomized_corpus() {
        // 1000 fully-random cases + the 13 edge cases above = 1013 total
        // regression checks. Each invocation runs the FSM on a random
        // OAM/scanline/ctrl seed and asserts observable equality with
        // the straight-line reference implementation.
        const N: usize = 1000;
        let mut rng = XorShift::new(0x1234_5678_9ABC_DEF0);

        for case in 0..N {
            let mut oam = [0u8; 256];
            for b in &mut oam {
                *b = rng.next_u8();
            }
            // Choose scanline from {0..=239, prerender=261}. Use a bias
            // toward 0..=239 since that's the realistic case.
            let r = rng.next_u64();
            let scanline: i16 = if r.trailing_zeros() >= 5 {
                PpuRegion::Ntsc.prerender_line()
            } else {
                ((r >> 8) & 0xFF) as i16 % 240
            };
            // 8x16 mode in 1/4 of cases.
            let ctrl = if rng.next_u64().trailing_zeros() >= 2 {
                PpuCtrl::SPRITE_SIZE_16
            } else {
                PpuCtrl::empty()
            };

            let expected = reference_eval(&oam, scanline, ctrl);

            let mut pf = build_case(&oam, scanline, ctrl);
            run_per_dot_fsm(&mut pf);
            let actual = observe(&pf);

            assert_eq!(
                expected,
                actual,
                "FSM regressed against reference at case #{case} \
                 (scanline={scanline}, 8x16={}, oam[0]={:#04x})",
                ctrl.contains(PpuCtrl::SPRITE_SIZE_16),
                oam[0],
            );
        }
    }

    /// Cascade A reproducer V3: mimics `AccuracyCoin`'s
    /// `VerifySpriteZeroHits` step 2 (the version that EXPECTS a hit).
    /// Sprite 0 at Y=5 X=8 tile $C0. BG tile $C0 at nametable $2C21
    /// (NT 3 col 1 row 1). v = $2C00.
    ///
    /// Tile $C0 has a SINGLE opaque pixel at (col=0, row=0). With v=$2C00,
    /// BG tile at NT 3 position $21 displays at screen pixels (8, 8).
    /// Sprite at (Y=5, X=8) tile $C0 draws at scanline 6 (per nesdev:
    /// sprite occupies scanlines Y+1..Y+8). Sprite tile $C0's only opaque
    /// pixel is (col 0, row 0) → screen (8, 6).
    ///
    /// Sprite (8, 6) vs BG (8, 8) — NO geometric overlap. The test asserts
    /// a hit IS expected here, which is impossible without sprite Y
    /// semantics being different from what nesdev documents. This unit
    /// test makes the discrepancy concrete so it can be investigated
    /// against Mesen2 or other reference emulators.
    #[test]
    fn cascade_a_verify_sprite_zero_hits_step2() {
        let (mut p, mut b) = fresh_ppu();
        // Pin the PPU to (prerender, dot=0) so this diagnostic harness runs
        // through exactly one frame starting from the prerender boundary.
        // Required because Ppu::new() now starts at (prerender, dot=340)
        // per Session-13 Option B (close the +344-dot offset vs Mesen2);
        // without this reset the test's "advance one frame" loop would begin
        // mid-prerender and the sprite-zero-hit window would shift relative
        // to the BG-pipeline cycle-9 reload point this test was designed to
        // characterise (see docs/audit/cascade-a-investigation-2026-05-19.md
        // and docs/audit/session-13-cpu-boot-fix-2026-05-21.md).
        p.dot = 0;
        let tile_c0_base = 0xC0 * 16;
        // Tile $C0: only the (col 0, row 0) pixel is opaque (lo=$80 hi=$80).
        b.chr[tile_c0_base] = 0x80;
        b.chr[tile_c0_base + 8] = 0x80;
        // Tile $24: fully transparent (all-zero bytes already).
        // Fill NT 3 (bank 1 of CIRAM, horizontal mirroring) with $24, then
        // write $C0 at position $21.
        for i in 0..0x400 {
            p.ciram[0x400 + i] = 0x24;
        }
        p.ciram[0x400 + 0x021] = 0xC0;
        // OAM page mimics OAM DMA from a $FF-cleared page + sprite 0 init.
        for i in 0..256 {
            p.oam[i] = 0xFF;
        }
        p.oam[0] = 0x05; // Y = 5 (step 2)
        p.oam[1] = 0xC0; // CHR
        p.oam[2] = 0x03; // ATT
        p.oam[3] = 0x08; // X = 8
        // v = $2C00 (NT 3 top-left).
        p.v = 0x2C00;
        p.t = 0x2C00;
        // PPUCTRL = 0 (both pattern tables at $0000).
        p.ctrl = PpuCtrl::empty();
        // Enable rendering.
        let mask = PpuMask::SHOW_BG
            | PpuMask::SHOW_SPRITE
            | PpuMask::SHOW_BG_LEFT
            | PpuMask::SHOW_SPRITE_LEFT;
        p.mask = mask;
        p.mask_skip_pipe1 = mask;
        p.mask_for_skip_check = mask;
        p.status = PpuStatus::empty();
        // Advance ~1 full frame to allow sprite-zero hit to fire if it should.
        // The flag is sampled on every dot, not after the last one. This frame
        // begins on an odd frame's pre-render line, which the skip shortens, so
        // the last tick is dot 1 of the NEXT pre-render line, which clears it.
        let mut hit = false;
        for _ in 0..(262 * 341) {
            p.tick(&mut b);
            hit |= p.status.contains(PpuStatus::SPRITE_ZERO_HIT);
        }
        // POST-FIX EXPECTATION: with the cycle-9 reload + post-emit shift
        // BG-pipeline correction landed (see
        // `docs/audit/cascade-a-investigation-2026-05-19.md`), tile $C0's
        // single opaque BG pixel lands at screen column 8 (PPU dot 9 of
        // scanline 6), exactly overlapping the sprite-zero opaque pixel
        // at (8, 6) → SPRITE-ZERO HIT must fire.
        //
        // The test ROM's geometry: sprite Y=5 X=8 tile $C0 has its only
        // opaque pixel at sprite-local (col 0, row 0) → screen (8, 6).
        // BG tile $C0 at NT 3 position $21 with v=$2C00 (fine Y=2,
        // coarse Y=0) renders at scanline 6, screen column 8, with its
        // only opaque pixel matching → overlap → hit.
        assert!(
            hit,
            "BG-pipeline fix regression: sprite-zero hit must fire for \
             VerifySpriteZeroHits step 2 (BG opaque at (8,6) overlaps \
             sprite-zero opaque at (8,6)) — see \
             docs/audit/cascade-a-investigation-2026-05-19.md."
        );
    }

    /// Cascade A reproducer V2: start in VBL, enable rendering via the
    /// CPU-visible `$2001` write (with the 2-PPU-clock pipeline delay), do
    /// OAM DMA via the CPU-visible `$2003 + $2004` writes, then advance
    /// past pre-render → scanline 0 → scanline 1. More faithful to the
    /// real ROM execution path than the V1 reproducer.
    #[test]
    fn cascade_a_sprite_zero_hit_y0_x8_via_register_writes() {
        let (mut p, mut b) = fresh_ppu();
        // Load tile $FC into pattern table 0 fully-opaque.
        let tile_fc_base = 0xFC * 16;
        for row in 0..8 {
            b.chr[tile_fc_base + row] = 0xFF;
            b.chr[tile_fc_base + 8 + row] = 0x00;
        }
        // Write nametable $2001 = $FC via $2006 + $2007 (CPU-visible path).
        p.cpu_write_register(6, 0x20, &mut b); // hi
        p.cpu_write_register(6, 0x01, &mut b); // lo (v = $2001)
        p.cpu_write_register(7, 0xFC, &mut b);
        // Reset scroll: v = $2000 via $2006 + $2006.
        p.cpu_write_register(6, 0x20, &mut b);
        p.cpu_write_register(6, 0x00, &mut b);
        // Mimic the ROM's OAM page: ClearPage2 fills with $FF, then
        // InitializeSpriteZero writes sprite 0. So OAM[0..4] is the sprite,
        // OAM[4..256] is $FF (Y=$FF -> off-screen).
        for i in 0..256 {
            p.oam[i] = 0xFF;
        }
        // OAM DMA: write sprite 0 via $2003 (OAMADDR) + $2004 (OAMDATA).
        p.cpu_write_register(3, 0x00, &mut b); // OAMADDR = 0
        p.cpu_write_register(4, 0x00, &mut b); // sprite 0 Y = 0
        p.cpu_write_register(4, 0xFC, &mut b); // sprite 0 CHR = $FC
        p.cpu_write_register(4, 0x00, &mut b); // sprite 0 ATT = 0
        p.cpu_write_register(4, 0x08, &mut b); // sprite 0 X = 8
        // Advance to scanline 241 dot 1 (VBL start) — matches the ROM
        // post-WaitForVBlank position.
        while !(p.scanline == 241 && p.dot == 1) {
            p.tick(&mut b);
        }
        // Enable rendering via $2001 write (BG + SPR + show-left).
        let mask = (PpuMask::SHOW_BG
            | PpuMask::SHOW_SPRITE
            | PpuMask::SHOW_BG_LEFT
            | PpuMask::SHOW_SPRITE_LEFT)
            .bits();
        p.cpu_write_register(1, mask, &mut b);
        // PPUSTATUS may have VBL set; clear sprite-zero-hit start clean.
        p.status.remove(PpuStatus::SPRITE_ZERO_HIT);
        // Now advance through ~30 scanlines (rest of VBL + pre-render +
        // visible 0-9), matching what Clockslide_3000 covers in the ROM.
        for _ in 0..(30 * 341) {
            p.tick(&mut b);
        }
        assert!(
            p.status.contains(PpuStatus::SPRITE_ZERO_HIT),
            "Expected sprite-zero hit set after 30 scanlines past VBL. \
             Actual status=0x{:02X}, scanline={}, dot={}, \
             spr_count={}, spr_zero_in_line={}, \
             spr_x[0]={}, spr_shift_lo[0]=0x{:02X}, spr_shift_hi[0]=0x{:02X}, \
             mask=0x{:02X}, ctrl=0x{:02X}",
            p.status.bits(),
            p.scanline,
            p.dot,
            p.spr_count,
            p.spr_zero_in_line,
            p.spr_x[0],
            p.spr_shift_lo[0],
            p.spr_shift_hi[0],
            p.mask.bits(),
            p.ctrl.bits(),
        );
    }

    /// Cascade A reproducer: the exact `AccuracyCoin TEST_Sprite0Hit_Behavior`
    /// sub-test 1 scenario, constructed directly without going through the
    /// CPU/test-ROM.
    ///
    /// Setup (matches `AccuracyCoin.asm:PREP_SpriteZeroHit` + the test's
    /// pre-state):
    ///
    /// - Sprite 0: `Y=$00, CHR=$FC, ATT=$00, X=$08`.
    /// - BG nametable: `vram[$2001] = $FC` (tile $FC at col=1, row=0).
    /// - CHR pattern table 0, tile $FC, all 8 rows: `lo=$FF / hi=$00`
    ///   (fully opaque pixels of palette colour 1).
    /// - `PPUMASK = $1E` (BG + SPR + `BG_LEFT` + grayscale; the actual
    ///   `PPUMASK_COPY` value the diagnostic probe in
    ///   `crates/rustynes-test-harness/src/accuracy_coin.rs` captures at frame
    ///   3393 — see `docs/audit/accuracycoin-readme-analysis-2026-05-17.md`
    ///   §"Addendum (2026-05-19, session 5)").
    /// - `PPUCTRL = $00` (BG and sprite pattern tables both at `$0000`).
    /// - `v = $2000` (top-left of nametable 0).
    ///
    /// **Expected**: sprite zero hit (PPUSTATUS bit 6) is set by the end
    /// of scanline 1 — sprite pixel (8..15, 1) overlaps BG pixel (8..15,
    /// 1) and both are opaque.
    ///
    /// **Current (2026-05-19, pre-fix)**: this test FAILS. The
    /// diagnostic probe shows PPUSTATUS bit 6 = 0 in the live battery
    /// (full ROM run). This unit test is the isolated reproducer.
    #[test]
    fn cascade_a_sprite_zero_hit_y0_x8_tile_fc_overlap() {
        let (mut p, mut b) = fresh_ppu();
        // 1. Load tile $FC into pattern table 0 with fully-opaque pixels.
        let tile_fc_base = 0xFC * 16;
        for row in 0..8 {
            b.chr[tile_fc_base + row] = 0xFF; // lo plane (palette bit 0)
            b.chr[tile_fc_base + 8 + row] = 0x00; // hi plane (palette bit 1)
        }
        // 2. Write tile $FC into nametable position $2001 (col=1, row=0).
        //    CIRAM bank 0 directly (horizontal mirroring: $2000-$23FF -> ciram[0..0x400]).
        p.ciram[0x001] = 0xFC;
        // 3. Sprite 0: Y=$00, CHR=$FC, ATT=$00, X=$08.
        p.oam[0] = 0x00;
        p.oam[1] = 0xFC;
        p.oam[2] = 0x00;
        p.oam[3] = 0x08;
        // 4. PPUMASK = SHOW_BG | SHOW_SPRITE | SHOW_BG_LEFT | grayscale.
        let mask_bits = PpuMask::SHOW_BG
            | PpuMask::SHOW_SPRITE
            | PpuMask::SHOW_BG_LEFT
            | PpuMask::SHOW_SPRITE_LEFT;
        p.mask = mask_bits;
        // Pipeline the mask through the two skip-check stages so the
        // rendering-enabled signal is stable immediately.
        p.mask_skip_pipe1 = mask_bits;
        p.mask_for_skip_check = mask_bits;
        // 5. PPUCTRL = 0 (BG and sprite both at pattern table 0).
        p.ctrl = PpuCtrl::empty();
        // 6. v = $2000 (top-left of nametable 0).
        p.v = 0x2000;
        // Make sure sprite-zero-hit and VBL start clean.
        p.status = PpuStatus::empty();
        // Pre-render starts; advance ~3 full scanlines so we cross
        // pre-render → scanline 0 → scanline 1 → scanline 2. By the end
        // of scanline 1, the sprite-zero hit should be set.
        // Frame is 262*341 dots. We need at least scanlines 261..=2 = 4
        // scanlines = 4*341 = 1364 dots. Use 1500 for safety.
        for _ in 0..1500 {
            p.tick(&mut b);
        }
        assert!(
            p.status.contains(PpuStatus::SPRITE_ZERO_HIT),
            "Expected sprite-zero hit (PPUSTATUS bit 6) to be set after \
             scanline 1 with sprite 0 at (Y=0, X=8) tile $FC overlapping \
             BG nametable[$2001]=$FC (both fully opaque). \
             Actual status=0x{:02X}, scanline={}, dot={}, \
             spr_count={}, spr_zero_in_line={}, \
             spr_x[0]={}, spr_shift_lo[0]=0x{:02X}, spr_shift_hi[0]=0x{:02X}",
            p.status.bits(),
            p.scanline,
            p.dot,
            p.spr_count,
            p.spr_zero_in_line,
            p.spr_x[0],
            p.spr_shift_lo[0],
            p.spr_shift_hi[0],
        );
    }

    // =========================================================
    // $2002 VBL race-window sweep — Mesen2-independent oracle
    // (Session-18 / C1 attempt 16, PPU axis).
    //
    // The nesdev wiki [`PPU registers`] page documents the race:
    //
    //   "Reading the status register within two cycles of when VBL is
    //    set will return 0 in bit 7 but clear the latch anyway, causing
    //    the program to miss frames."
    //
    //   "Reading PPUSTATUS at the exact start of vertical blank will
    //    return 0 in bit 7 but clear the latch anyway, causing NMI to
    //    not occur that frame."
    //
    // Three documented dot-cohorts straddling scanline 241 dot 1:
    //
    //   * dot < the-VBL-set-dot (i.e. dot 0 of scanline 241, or
    //     earlier): VBL bit is 0 in PPUSTATUS, latch was never set,
    //     suppression DOES happen if read lands on dot 0 of scanline
    //     241 (the one-dot-before window).
    //   * dot == the-VBL-set-dot (= dot 1 of scanline 241): the
    //     "exact start of VBL" window — read returns 0, latch is
    //     cleared, and the in-frame VBL set is suppressed.
    //   * dot > the-VBL-set-dot (dot 2 or later of scanline 241):
    //     read returns 1 (VBL was set), latch is cleared by the
    //     read, no suppression of subsequent VBL/NMI within that
    //     frame because the set already happened.
    //
    // This unit test sweeps the PPU position across that boundary
    // (scanline 240 dot 339 through scanline 241 dot 5) and tabulates
    // the four observables per scenario: (a) the read return value's
    // bit 7, (b) whether suppress_vbl_this_frame got set, (c) whether
    // PPUSTATUS.VBLANK is set inside the PPU after the read, (d) the
    // value the next read of $2002 returns once we tick past dot 1.
    //
    // The test asserts the expected race-window semantics for ALL
    // dot positions. If `RustyNES` honours the nesdev spec, every
    // assertion passes. If not, the failing rows expose the exact
    // boundary off-by-one.
    //
    // After the test the table itself is `println!`'d for human
    // inspection via `--nocapture`.
    /// Loop budget: one full NTSC frame's worth of dots plus a
    /// 1024-dot safety margin, ample to sweep into scanline 242.
    #[cfg(test)]
    const VBL_SWEEP_MAX_TICKS: u32 = 262 * 341 + 1024;

    #[test]
    #[allow(clippy::too_many_lines)]
    #[allow(clippy::items_after_statements)]
    fn vbl_race_window_2002_read_sweep() {
        use alloc::format;
        use alloc::string::String;
        use alloc::vec::Vec;
        // `eprintln!` lives in std; tests run in a `std` cargo unit so
        // this is fine.
        extern crate std;
        use std::eprintln;
        // The window we sweep, in (scanline, dot) pairs, listed in
        // tick-order. We use NTSC (vblank_start_line = 241).
        //
        // Layout choice: scan two extra dots into scanline 240 (the
        // last visible line) so the "VBL never gets set this frame"
        // pre-window is observable; then sweep dots 0..=5 of scanline
        // 241; then sweep two dots into scanline 242 for the post-VBL
        // tail. Total = 2 + 6 + 2 = 10 sample points.
        //
        // We re-create a fresh PPU for each sample-point so the
        // suppression-latch carries no contamination from the prior
        // sample. The PPU's internal state between samples is the
        // confounding factor we MUST isolate.

        #[derive(Debug, Clone, Copy)]
        struct ExpectedRow {
            scanline: i16,
            dot: u16,
            // Bit 7 of the value returned by the $2002 read.
            // None = no specific spec assertion (don't enforce).
            read_bit7: Option<u8>,
            // Whether `suppress_vbl_this_frame` should be set after
            // the read. None = don't enforce.
            suppress_set: Option<bool>,
            // Whether `status.VBLANK` is set after the read (the
            // read always clears it, so this should be `false` for
            // any cohort where the read happens AT or AFTER the set
            // dot; and `false` for cohorts where the set never
            // happened either).
            vblank_after_read: Option<bool>,
        }

        // Per the wiki, the VBL flag is set at scanline 241 dot 1.
        // The "race window" is documented as:
        //   - dot 0 of scanline 241: read returns 0, suppresses VBL set
        //   - dot 1 of scanline 241: read returns 0, suppresses VBL set
        //   - dot 2 of scanline 241: read returns 1, normal clear
        //
        // RustyNES's current impl reads back `dot <= 1` for the
        // suppression branch (see `cpu_read_register` case 2 above:
        // `if self.scanline == self.region.vblank_start_line() &&
        // self.dot <= 1 { self.suppress_vbl_this_frame = true; ... }`).
        //
        // The exact rendering of "read on the same dot as set"
        // depends on whether the set callback in tick() fires
        // BEFORE the read or AFTER. Since the test ticks the PPU
        // to a position FIRST then issues a synchronous read in the
        // same test step, the read sees the post-tick state — i.e.
        // the read on dot 1 of scanline 241 sees VBL set.
        let expected: [ExpectedRow; 10] = [
            ExpectedRow {
                scanline: 240,
                dot: 339,
                read_bit7: Some(0),
                suppress_set: Some(false),
                vblank_after_read: Some(false),
            },
            ExpectedRow {
                scanline: 240,
                dot: 340,
                read_bit7: Some(0),
                suppress_set: Some(false),
                vblank_after_read: Some(false),
            },
            ExpectedRow {
                scanline: 241,
                dot: 0,
                read_bit7: Some(0),
                suppress_set: Some(true),
                vblank_after_read: Some(false),
            },
            ExpectedRow {
                scanline: 241,
                dot: 1,
                // VBL is set on this tick BEFORE the read; the read
                // returns 1 AND `suppress_vbl_this_frame` is latched
                // (RustyNES's `dot <= 1` race window — 2 PPU dots wide).
                //
                // Session-18 / C1 attempt 16 (PPU-axis, rolled back):
                // tightening the predicate to `dot == 0` (matching
                // Mesen2 + nesdev wiki) did not flip the failing
                // `cpu_interrupts_v2/{2,3,5}` tests at the integration
                // layer — the load-bearing axis is the CPU-vs-PPU
                // intra-cycle access interleaving, not the suppression
                // predicate's literal dot range. Restored 2-dot window
                // as the cleaner regression invariant; the unit test
                // documents the actual behavior. See
                // `docs/audit/session-18-c1-attempt16-ppu-axis-rollback-2026-05-22.md`.
                read_bit7: Some(1),
                // R2 (mc-r1-substrate): the dot==0 race window (Mesen2
                // `UpdateStatusFlag:590`) makes the dot-1 read a normal
                // post-set read — no suppression. Default (2-dot window):
                // suppression latches at dot 1 too.
                suppress_set: Some(false),
                vblank_after_read: Some(false),
            },
            ExpectedRow {
                scanline: 241,
                dot: 2,
                read_bit7: Some(1),
                suppress_set: Some(false),
                vblank_after_read: Some(false),
            },
            ExpectedRow {
                scanline: 241,
                dot: 3,
                read_bit7: Some(1),
                suppress_set: Some(false),
                vblank_after_read: Some(false),
            },
            ExpectedRow {
                scanline: 241,
                dot: 4,
                read_bit7: Some(1),
                suppress_set: Some(false),
                vblank_after_read: Some(false),
            },
            ExpectedRow {
                scanline: 241,
                dot: 5,
                read_bit7: Some(1),
                suppress_set: Some(false),
                vblank_after_read: Some(false),
            },
            ExpectedRow {
                scanline: 242,
                dot: 0,
                read_bit7: Some(1),
                suppress_set: Some(false),
                vblank_after_read: Some(false),
            },
            ExpectedRow {
                scanline: 242,
                dot: 1,
                read_bit7: Some(1),
                suppress_set: Some(false),
                vblank_after_read: Some(false),
            },
        ];

        // Per-row capture for human inspection.
        #[derive(Debug)]
        struct ObservedRow {
            scanline: i16,
            dot: u16,
            read_value: u8,
            read_bit7: u8,
            suppress_set_after: bool,
            status_vblank_after: bool,
        }
        let mut observed = Vec::<ObservedRow>::new();

        for row in &expected {
            // Build a fresh PPU and tick it to the target (scanline, dot).
            // Strategy: tick UNTIL we land on the target. Each `tick`
            // call calls `advance_dot()` first, so the post-tick state
            // is (scanline + 1, dot=1 wraparound) etc. Hence we tick
            // until p.scanline()/p.dot() match.
            //
            // Disable rendering so we don't trigger A12 emissions,
            // sprite eval, etc. — keeps the test focused on VBL +
            // $2002.
            let (mut p, mut b) = fresh_ppu();
            // No PPUMASK render bits. No PPUCTRL bits (so NMI off).
            // post_reset_mask_remaining = 0 already (fresh_ppu sets it).
            // Tick to the target. Loop bound is one full NTSC frame plus
            // safety margin (see `VBL_SWEEP_MAX_TICKS` above).
            let mut ticks = 0u32;
            while !(p.scanline == row.scanline && p.dot == row.dot) {
                p.tick(&mut b);
                ticks += 1;
                assert!(
                    ticks < VBL_SWEEP_MAX_TICKS,
                    "could not reach (scanline={}, dot={}) within one frame; \
                     loop bug or scheduler change",
                    row.scanline,
                    row.dot,
                );
            }

            // Issue the $2002 read.
            let read_value = p.cpu_read_register(2, &mut b);
            let read_bit7 = (read_value >> 7) & 1;
            let suppress_set_after = p.suppress_vbl_this_frame;
            let status_vblank_after = p.status.contains(PpuStatus::VBLANK);

            observed.push(ObservedRow {
                scanline: row.scanline,
                dot: row.dot,
                read_value,
                read_bit7,
                suppress_set_after,
                status_vblank_after,
            });
        }

        // Print the table for human inspection (only visible with
        // --nocapture).
        eprintln!();
        eprintln!("=== $2002 VBL race-window sweep ===");
        eprintln!(
            "{:>3} {:>3}  {:>8} {:>7} {:>11} {:>14}",
            "sl", "dot", "read", "bit7", "suppress?", "PPU.VBLANK?",
        );
        for o in &observed {
            eprintln!(
                "{:>3} {:>3}  0x{:02X}     {:>5}    {:>9}    {:>10}",
                o.scanline,
                o.dot,
                o.read_value,
                o.read_bit7,
                o.suppress_set_after,
                o.status_vblank_after,
            );
        }
        eprintln!();

        // Assert the spec — but only on rows where `expected` carries
        // a concrete claim. Rows with `None` are recording-only.
        let mut failures = Vec::<String>::new();
        for (i, row) in expected.iter().enumerate() {
            let obs = &observed[i];
            if let Some(want) = row.read_bit7
                && obs.read_bit7 != want
            {
                failures.push(format!(
                    "(sl={}, dot={}): expected read bit7 = {}, got {}",
                    row.scanline, row.dot, want, obs.read_bit7,
                ));
            }
            if let Some(want) = row.suppress_set
                && obs.suppress_set_after != want
            {
                failures.push(format!(
                    "(sl={}, dot={}): expected suppress_vbl = {}, got {}",
                    row.scanline, row.dot, want, obs.suppress_set_after,
                ));
            }
            if let Some(want) = row.vblank_after_read
                && obs.status_vblank_after != want
            {
                failures.push(format!(
                    "(sl={}, dot={}): expected status.VBLANK after read = {}, got {}",
                    row.scanline, row.dot, want, obs.status_vblank_after,
                ));
            }
        }

        assert!(
            failures.is_empty(),
            "$2002 race-window sweep mismatches vs. nesdev wiki spec:\n  {}",
            failures.join("\n  "),
        );
    }

    // -------------------------------------------------------------------
    // v1.3.x left-edge regression: BG attribute (palette) shift register
    // must stay in lockstep with the BG pattern shift registers through
    // the dots 321-336 pre-fetch boundary.
    //
    // 086ce4d moved the BG pattern pipeline to the Mesen2 cycle-9 reload +
    // post-emit shift model and added an explicit `<<= 8` at pre-fetch
    // dots 328/336 for the 16-bit pattern shifters, but left the 8-bit
    // `at_shift` + 1-bit `at_feed` attribute model untouched. The two
    // pipelines then advanced at different rates across the pre-fetch
    // region, so the palette (attribute) bits drifted one tile out of
    // phase with the pattern bits in the leftmost columns — the source of
    // the "green tint / garbage palette in the left 1-2 columns while
    // scrolling" regression. The fix makes the attribute shifters 16-bit
    // and shift them in lockstep with the pattern shifters.
    // -------------------------------------------------------------------

    /// Render one visible scanline with a SOLID pattern everywhere
    /// (pattern value 1 in every tile) but a per-tile-group ATTRIBUTE
    /// boundary, then return the (pattern, palette) the PPU emitted at
    /// each of the first 24 columns. Because the pattern value is the
    /// same everywhere, any column-to-column change is purely an
    /// attribute (palette) change — which is exactly what the AT shift
    /// register controls. Misalignment between the pattern and attribute
    /// pipelines therefore shows up as the palette boundary landing on
    /// the wrong column.
    ///
    /// Returns a Vec of `(palette_value)` per column 0..24 of the target
    /// scanline (pattern value is always 1, verified internally).
    fn diag_attr_palette_per_column(fine_x: u8, coarse_x: u16) -> alloc::vec::Vec<u8> {
        use alloc::vec::Vec;
        let target_line: usize = 5;
        let (mut p, mut b) = fresh_ppu();

        // Single solid tile: tile 1 = pattern value 1 on all rows.
        for row in 0..8u16 {
            b.chr[(0x0010 + row) as usize] = 0xFF; // lo plane all set
            b.chr[(0x0018 + row) as usize] = 0x00; // hi plane clear -> value 1
        }

        // Nametable 0: every tile = tile 1 (solid). Attribute table sets
        // a palette boundary: tile-column groups 0-1 use palette 1,
        // everything else uses palette 0. Each attribute byte covers a
        // 4x4-tile (32x32px) region split into four 2x2-tile quadrants.
        // We set the top-left quadrant of attribute byte 0 to palette 1.
        for off in 0..0x03C0u16 {
            p.ciram[off as usize] = 0x01; // tile index 1 everywhere
        }
        // Attribute table starts at $23C0 -> CIRAM offset 0x03C0.
        // Byte 0 covers tile columns 0-3, rows 0-3. Bits 1-0 = top-left
        // quadrant (tile cols 0-1, rows 0-1); bits 3-2 = top-right
        // quadrant (tile cols 2-3, rows 0-1). Set TL=palette 1, TR=
        // palette 2, the rest palette 0. This puts an attribute boundary
        // at every 16px (tile-pair) step so coarse-X scroll moves the
        // boundary across the pre-fetch-fed leftmost tile — the exact
        // condition that exposed the 086ce4d AT lockstep regression.
        p.ciram[0x03C0] = 0b00_00_10_01; // TL=pal1, TR=pal2.
        // The target scanline is row 5 -> tile row 0 -> top quadrants.

        // Palettes: pattern value 1...
        //   palette 0 -> $3F01
        //   palette 1 -> $3F05
        //   palette 2 -> $3F09
        p.palette_ram[palette_index(0x3F00)] = 0x0F; // universal
        p.palette_ram[palette_index(0x3F01)] = 0x30; // pal0 value1 = white
        p.palette_ram[palette_index(0x3F05)] = 0x16; // pal1 value1 = red
        p.palette_ram[palette_index(0x3F09)] = 0x2A; // pal2 value1 = green

        // No sprites.
        for i in 0..256 {
            p.oam[i] = 0xF0;
        }

        p.ctrl = PpuCtrl::empty();
        p.mask = PpuMask::SHOW_BG | PpuMask::SHOW_BG_LEFT;

        // Scroll: coarse-X into t bits 0-4, fine-x into p.x.
        p.t = coarse_x & 0x1F;
        p.v = 0;
        p.x = fine_x;

        p.scanline = p.region.prerender_line();
        p.dot = 0;
        p.last_a12_level = false;

        for _ in 0..(341 * (target_line + 2)) {
            p.tick(&mut b);
        }

        let line = target_line;
        let pal0 = crate::palette::nes_color_to_rgba(0x30);
        let pal1 = crate::palette::nes_color_to_rgba(0x16);
        let pal2 = crate::palette::nes_color_to_rgba(0x2A);
        let universal = crate::palette::nes_color_to_rgba(0x0F);
        let mut out = Vec::with_capacity(24);
        for x in 0..24usize {
            let off = (line * 256 + x) * 4;
            let px = [
                p.framebuffer[off],
                p.framebuffer[off + 1],
                p.framebuffer[off + 2],
                p.framebuffer[off + 3],
            ];
            // Map color back to palette index: 0/1/2 = palette, 254 =
            // universal, 255 = unexpected.
            let v = if px == pal0 {
                0u8
            } else if px == pal1 {
                1u8
            } else if px == pal2 {
                2u8
            } else if px == universal {
                254u8
            } else {
                255u8
            };
            out.push(v);
        }
        out
    }

    /// The expected palette index for screen column `x` given a scroll of
    /// `coarse_x` tiles + `fine_x` pixels. Tile column C maps to: 0-1 ->
    /// palette 1, 2-3 -> palette 2, 4+ -> palette 0. With a total left
    /// shift of `coarse_x*8 + fine_x` pixels, screen column `x`
    /// corresponds to source pixel `x + coarse_x*8 + fine_x`, whose tile
    /// column is that pixel / 8.
    fn expected_palette(x: usize, fine_x: u8, coarse_x: u16) -> u8 {
        let src_pixel = x + (coarse_x as usize) * 8 + fine_x as usize;
        let tile_col = src_pixel / 8;
        match tile_col {
            0 | 1 => 1,
            2 | 3 => 2,
            _ => 0,
        }
    }

    /// With NO scroll the palette-1 region must cover exactly tile columns
    /// 0-1 (screen columns 0-15), palette-2 tile columns 2-3 (16-31), and
    /// palette-0 beyond. Visible-region pipeline only; must hold both
    /// before and after the fix.
    #[test]
    fn bg_attribute_boundary_no_scroll() {
        let cols = diag_attr_palette_per_column(0, 0);
        for (x, &v) in cols.iter().enumerate() {
            let want = expected_palette(x, 0, 0);
            assert_eq!(
                v, want,
                "col {x}: expected palette {want}, got {v} (full: {cols:?})"
            );
        }
    }

    /// The palette boundary must stay glued to the pattern across BOTH
    /// fine-X and coarse-X scroll. This is the case the 086ce4d AT-register
    /// regression broke: the pre-fetch `<<= 8` (added for the 16-bit
    /// pattern shifters) was not applied to the 8-bit attribute model, so
    /// the palette drifted one tile relative to the pattern across the
    /// dots 321-336 pre-fetch boundary — wrong palette in the leftmost
    /// tile column (screen columns 0-7). With the 16-bit AT shifters the
    /// boundary tracks the pattern exactly at every scroll value.
    ///
    /// Empirically: on the pre-fix (HEAD) tree the `coarse_x` cases below
    /// mis-paint screen columns 0-7; on the fixed tree every column
    /// matches `expected_palette`.
    #[test]
    fn bg_attribute_boundary_tracks_pattern_under_scroll() {
        for coarse_x in 0..6u16 {
            for fine_x in 0..8u8 {
                let cols = diag_attr_palette_per_column(fine_x, coarse_x);
                for (x, &v) in cols.iter().enumerate() {
                    let want = expected_palette(x, fine_x, coarse_x);
                    assert_eq!(
                        v, want,
                        "coarse_x={coarse_x} fine_x={fine_x} col {x}: \
                         expected palette {want}, got {v}\nfull: {cols:?}\n\
                         (palette boundary must stay glued to the pattern; \
                         a mismatch in columns 0-7 is the 086ce4d \
                         AT-register lockstep regression)"
                    );
                }
            }
        }
    }

    /// v2.7.6 (core audit IMP-06) — the fast render path's history invariant
    /// is checked, not re-imposed.
    ///
    /// The fast body used to write `true` into the three rendering-history
    /// fields, which the guard in `tick` already requires. Those writes were
    /// replaced by a `debug_assert!`. This test enters the fast body with a
    /// history that lags the mask (the first dot after an enable) and requires
    /// the assertion to fire. It has to be a direct unit test: no ROM in the
    /// corpus can reach this state, because the guard's `mask_write_delay`
    /// term alone keeps such dots off the fast path. Deleting every history
    /// term from the guard left `fast_dotloop_diff` green, which is why the
    /// assertion is pinned here rather than through it.
    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(
        expected = "fast render path entered without a stably-enabled rendering history"
    )]
    fn fast_render_path_asserts_its_rendering_history() {
        let (mut p, mut bus) = fresh_ppu();
        p.dot = 1;
        p.prev_rendering_enabled = false;
        p.rendering_enabled_delayed = true;
        p.rendering_enabled_delayed2 = true;
        p.tick_visible_render_fast(&mut bus);
    }
}
