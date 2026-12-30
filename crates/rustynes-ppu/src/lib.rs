//! Cycle-accurate Ricoh 2C02 PPU implementation.
//!
//! See `docs/ppu-2c02.md` for the implementation spec and
//! `ref-docs/research-report.md` §PPU for the source material.
//!
//! Background rendering, sprite evaluation + rendering, sprite-zero hit,
//! sprite overflow, and the open-bus latch are all implemented at PPU-dot
//! resolution. PPUSTATUS / PPUDATA / PPUSCROLL / PPUADDR register quirks
//! match the test-ROM corpus. The 2-PPU-clock PPUMASK pipeline delay
//! between a mask write and the odd-frame dot-skip check is wired through.
//!
//! Region timing (NTSC vs PAL vs Dendy) is parameterized via
//! [`PpuRegion`]; the structural difference between them is the post-
//! render-to-pre-render scanline span (NTSC: 241..=260; PAL: 241..=310;
//! Dendy: 241..=290).

#![no_std]
// The chip stack carries no `unsafe`; `forbid` makes that a compile-time
// guarantee rather than an observation (core audit section 2.1). The FFI
// and platform `unsafe` lives in the frontend, cheevos and mobile crates.
#![forbid(unsafe_code)]
#![warn(missing_docs)]
// Truncating casts are the canonical encoding for the PPU's 8/16-bit register
// arithmetic; we annotate this once at module level rather than per-line.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_lossless,
    clippy::cast_possible_wrap
)]

extern crate alloc;

mod bus;
mod composite_board;
mod emphasis;
mod emphasis_delta_table;
#[cfg(feature = "ppu-fetch-trace")]
pub mod fetch_trace;
#[cfg(feature = "hd-pack")]
mod hd_contents;
mod palette;
mod palette_decoder;
mod palette_gen;
mod ppu;
#[cfg(feature = "debug-hooks")]
pub mod provenance;
mod raw_signal;
mod registers;
mod snapshot;
#[cfg(feature = "ppu-state-trace")]
pub mod state_trace;

pub use bus::{BgSplitState, ExAttribute, PpuBus};
pub use composite_board::{BOARD_FIR_TAPS, BoardStage, COMPOSITE_SAMPLE_HZ, NTSC_SUBCARRIER_HZ};
#[cfg(feature = "hd-pack")]
pub use hd_contents::HdTileBytes;
pub use palette::{
    NES_PALETTE, PpuPalette, build_rgba_lut, build_rgba_lut_from_base, nes_color_to_rgba,
    palette_color_to_rgba,
};
pub use palette_decoder::{
    DecoderAxes, DecoderPreset, composite_samples as decoder_composite_samples,
    decode_entry as decoder_decode_entry, demodulate as decoder_demodulate,
    generate_decoder_palette,
};
pub use palette_gen::{NtscPaletteParams, generate_base_palette};
pub use ppu::MASK_WRITE_DELAY;
#[cfg(feature = "phi2-write-sweep")]
pub use ppu::OAM2_GATE_LAG;
#[cfg(feature = "phi2-write-sweep")]
pub use ppu::RENDER_GATE_LAG;
#[cfg(feature = "phi2-write-sweep")]
pub use ppu::SCROLL_GATE_LAG;
#[cfg(feature = "phi2-write-sweep")]
pub use ppu::SKIP_GATE_LAG;
#[cfg(feature = "phi2-write-sweep")]
pub use ppu::SPRITE_REARM_LAG;
#[cfg(feature = "phi2-write-sweep")]
pub use ppu::VBL_SET_DOT;
pub use ppu::octal_trace;
pub use ppu::read2007_diag;
#[cfg(feature = "debug-hooks")]
pub use ppu::{DrawingMarks, ProvBgAddrs};
pub use ppu::{
    FRAMEBUFFER_LEN, FRAMEBUFFER_PIXELS, OPEN_BUS_DECAY_DEFAULT_NTSC_CYCLES,
    OPEN_BUS_DECAY_LEGACY_NTSC_CYCLES, OPEN_BUS_DECAY_MAX_NTSC_CYCLES,
    OPEN_BUS_DECAY_MIN_NTSC_CYCLES, PaletteInit, Ppu, PpuRegion, PpuRevision, SCREEN_HEIGHT,
    SCREEN_WIDTH, clamp_open_bus_decay_cycles,
};
#[cfg(feature = "hd-pack")]
pub use ppu::{HD_CHR_RAM, HD_TILE_NONE, HdSprite, HdTileSource};
#[cfg(feature = "debug-hooks")]
pub use provenance::{
    CIRAM_LEN as ATTRIB_CIRAM_LEN, LineScroll, OAM_LEN as ATTRIB_OAM_LEN,
    PALETTE_LEN as ATTRIB_PALETTE_LEN, PATTERN_ADDR_NONE, PixelLayer, PixelProvenance,
    PixelProvenanceFrame, ProvenanceStash, SPRITE_OWNER_NONE, SPRITE_OWNER_UNKNOWN,
    SPRITE_SLOT_NONE, SpriteOwnerFrame, SpriteOwnerPixel, WriteAttrib, WriteAttribution,
};
pub use raw_signal::{
    ATTENUATION, BLACK, LEVELS, PHASES, RAW_ENTRIES, WHITE, composite_voltage,
    generate_raw_signal_lut, in_color_phase, normalize, signal_samples,
};
pub use snapshot::{
    PPU_SNAPSHOT_MIN_VERSION, PPU_SNAPSHOT_SLIM_FLAG, PPU_SNAPSHOT_VERSION, PpuSnapshotError,
};

#[cfg(feature = "ppu-state-trace")]
pub use state_trace::{
    BINARY_MAGIC, HEADER_SIZE, PPU_TRACE_SCHEMA_VERSION, PpuStateRecord, PpuStateTrace,
    PpuTraceConfig, RECORD_SIZE, fnv1a64,
};

/// Returns the crate version string.
#[must_use]
pub const fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_non_empty() {
        assert_ne!(version(), "");
    }
}
