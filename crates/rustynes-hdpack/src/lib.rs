//! HD-pack loader + compositor (and HD audio) for `RustyNES`.
//!
//! This crate holds the Mesen-style HD-pack subsystem — the `hires.txt` loader, the
//! per-frame tile compositor, and the `<bgm>`/`<sfx>` HD-audio decode/mix — extracted
//! from the desktop frontend (v1.8.5) so the **mobile bridge** can reach it too. It
//! is a plain `std` crate (the emulation core is `#![no_std]`, so the loader, which
//! uses `std::io`/`std::path`/`zip`/`png`, cannot live there).
//!
//! It depends only on `rustynes-ppu` (for the `HdTileSource` telemetry type); the
//! compositor takes the framebuffer, the watched-memory snapshot, and a CHR-peek
//! closure as arguments, so it never needs the `Nes`/`rustynes-core`. The desktop
//! frontend re-exports these modules, so existing `crate::hdpack` / `crate::hd_audio`
//! paths keep working.
//!
//! Presentation-only — nothing here touches emulation or the determinism contract.

// v3.8.0 (`T-HDPACK-REGULAR-FILE`) -- the desktop's bounded, regular-file-only
// reader, compiled from its own source file rather than copied, as the mobile
// bridge does with the equalizer. The frontend depends on this crate (and only
// with its `hd-pack` feature), so the dependency cannot run the other way. Only
// `read_limited` and `regular_file_metadata` are used here, hence `dead_code`;
// `unreachable_pub` because the items are public in the frontend.
#[allow(dead_code, unreachable_pub)]
#[path = "../../rustynes-frontend/src/bounded_read.rs"]
mod bounded_read;
pub mod hd_audio;
pub mod hdpack;
