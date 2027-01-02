//! `RustyNES` v2 frontend library — shared between the native
//! `[[bin]]` target (`src/main.rs`) and the wasm32 `cdylib` artifact
//! that `trunk` consumes for the browser build.
//!
//! **Not a library for others.** It exists so that those two targets and the tests
//! share one module tree. It is not published, and what is `pub` here is so for them:
//! it may change in any release. The public Rust API is `rustynes-core` and the chip
//! crate types it re-exports (`VERSION-PLAN.md`).
//!
//! v1.3.0 Sprint 1.2 — restructured from a binary-only crate so the
//! same module tree powers both the desktop binary and the web
//! frontend. All native code paths (`rfd` file dialog, `cpal` audio,
//! `winit::run_app`) are preserved as-is on native; wasm32 routes
//! through `wasm::start` (the `wasm` module is gated
//! `#[cfg(target_arch = "wasm32")]`, so it's absent from native
//! rustdoc — named here as a code span rather than an intra-doc
//! link). It renders the PPU framebuffer to a `<canvas>` via the
//! 2D `ImageData` path and drives the run loop with
//! `requestAnimationFrame`.

#![warn(missing_docs)]

pub mod app;
// v3.7.2 — the desktop application ID and the launcher's startup-notification
// token, with their platform predicate stated in one place. (A `//` comment:
// outer `///` docs here would be merged with the module's own `//!` docs and
// their intra-doc links resolved from the crate root, where they break.)
pub mod desktop_integration;

/// The TLS settings every `ureq` agent in the frontend is built with (the
/// achievement badge fetch and the script `comm.http_*` verbs): rustls over
/// *ring*.
///
/// ureq 3.6 made aws-lc-rs its default rustls provider. With only its
/// `rustls-no-provider` feature enabled (see `Cargo.toml`) it has no provider to
/// fall back on and fails the request instead, so each agent names *ring*, the
/// provider every target has built since v1.8. Per agent, not through a
/// process-wide `CryptoProvider::install_default` that another crate could race.
///
/// `expect(deprecated)`, on that one call: rustls 0.23.48 deprecates `ring::default_provider`
/// because *ring* has no post-quantum key exchange. Adopting aws-lc-rs (and the
/// C build it brings to every desktop, mobile and libretro target) is a
/// maintainer decision recorded in `docs/agents/dependencies.md`, not one a
/// dependency sweep takes on its own. The provider KIND is named too
/// (`TlsProvider::Rustls`, today's default), so a later default or a unified
/// `native-tls` feature cannot switch it underneath the *ring* provider (v3.7.4
/// audit of #696's final Antigravity round).
#[cfg(all(
    not(target_arch = "wasm32"),
    any(feature = "retroachievements", feature = "script-ipc")
))]
pub(crate) fn ring_tls() -> ureq::tls::TlsConfig {
    #[expect(
        deprecated,
        reason = "ring has no post-quantum key exchange; see above"
    )]
    let ring = rustls::crypto::ring::default_provider();
    ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .unversioned_rustls_crypto_provider(std::sync::Arc::new(ring))
        .build()
}

/// Test support for the agents built with [`ring_tls`]: asserts that `config`
/// names a rustls provider and that it is *ring*'s (the same key-exchange
/// groups, none of them the post-quantum ML-KEM hybrid aws-lc-rs offers first).
#[cfg(all(
    test,
    not(target_arch = "wasm32"),
    any(feature = "retroachievements", feature = "script-ipc")
))]
pub(crate) fn assert_ring_provider(config: &ureq::config::Config) {
    assert_eq!(
        config.tls_config().provider(),
        ureq::tls::TlsProvider::Rustls
    );
    let provider = config
        .tls_config()
        .unversioned_rustls_crypto_provider()
        .as_ref()
        .expect("the agent names a rustls provider");
    #[expect(deprecated, reason = "ring has no post-quantum key exchange")]
    let ring = rustls::crypto::ring::default_provider();
    let names = |p: &rustls::crypto::CryptoProvider| {
        p.kx_groups
            .iter()
            .map(|g| format!("{:?}", g.name()))
            .collect::<Vec<_>>()
    };
    assert_eq!(names(provider), names(&ring));
    assert!(!names(provider).iter().any(|n| n.contains("MLKEM")));
}
#[cfg(not(target_arch = "wasm32"))]
pub mod after_ui;
/// v2.4.0 item C — one durable, atomic file write shared by every path that
/// persists user data (config, save states, cheats, per-game overlays).
///
/// Extracted from `config::Config::save_to`, whose seven properties took five
/// rounds of review to arrive at. Three other paths were writing user data with
/// the bare truncating call that fix exists to replace — including save states,
/// where the loss is a user's game progress.
pub mod atomic_write;
pub mod audio;
/// v2.9.7 "Tandem" — the battery-save write policy, shared by desktop and web.
///
/// Which cartridges persist, when a comparison is due, and whether a write is
/// needed: decided once, for the desktop `.sav` file and the browser's
/// `IndexedDB` record alike, so the two cannot drift.
pub mod battery_policy;
// v3.5.0 (`FE-04`) — the Multi-Disk Bundler: `.rnbundle` manifests naming a
// set of FDS disks (merged into one disk set) or cartridges (one per slot).
/// v2.7.3 "Hearth" (FE-01) — cartridge battery RAM, persisted to disk.
///
/// Files live at `<data_dir>/battery/<rom_sha256>.sav`. Until this release the
/// desktop kept no in-game save at all outside a save state: nothing here read
/// `Nes::sram()`. Native-only (filesystem); the web build's counterpart is
/// `web_battery` (an IndexedDB record, v2.9.7).
#[cfg(not(target_arch = "wasm32"))]
pub mod battery_save;
/// v3.5.1 — reading a user-named file with a bound and refusing devices and
/// FIFOs. Native-only (filesystem).
#[cfg(not(target_arch = "wasm32"))]
pub mod bounded_read;
#[cfg(not(target_arch = "wasm32"))]
pub mod bundle;
/// v3.6.0 — a ROM inside a `.zip` archive, for the desktop and the browser
/// builds alike (the desktop's v1.2.0 extraction, moved here).
pub mod rom_archive;
/// v2.9.9 (NF-11) — which timeline-changing actions a running movie, netplay
/// session or RA hardcore session refuses.
///
/// One pure rule asked by every dispatch site (menu, hotkey, Save-States
/// manager, browser grid), so a new route to Reset, Power Cycle, a disk swap or
/// a state load cannot bypass the lockout the menu shows.
pub mod session_policy;
/// v2.9.7 "Tandem" — cartridge battery RAM in the browser.
///
/// The state machine (restore gate, write policy, in-flight ordering) behind
/// the wasm build's `IndexedDB` battery record. Compiled on wasm32, and natively
/// under `cfg(test)` so its decisions are tested headless; the `IndexedDB` glue
/// itself is in `wasm_idb`.
#[cfg(any(target_arch = "wasm32", test))]
pub mod web_battery;
/// v3.8.4 — what a read or a write of a save does in the two stores, step by step.
#[cfg(any(target_arch = "wasm32", test))]
pub mod web_keep;
/// v3.8.4 — which message of the signalling server a browser match takes, from whom and when.
#[cfg(any(target_arch = "wasm32", test))]
pub mod web_pairing;
/// v3.8.3 — which of the browser's two stores holds a player's newest bytes.
///
/// And where the next write goes. Compiled like `web_battery`, for the same reason.
#[cfg(any(target_arch = "wasm32", test))]
pub mod web_store;
// v1.7.0 "Forge" H3 — frontend stereo output DSP (panning / Schroeder reverb /
// headphone crossfeed). Bypass-by-default (center pan, 0% reverb, 0 crossfeed)
// reproduces today's mono-duplicated-to-stereo output bit-for-bit.
pub mod audio_dsp;
// v1.6.0 "Studio" Workstream G — A/V (video + synchronized audio) recording.
// A read-only frontend tap on the already-produced framebuffer + drained audio
// that pipes them to an external `ffmpeg` to mux an .mp4/.mkv. Native-only +
// behind the default-OFF `av-record` feature, so the shipped / wasm / `no_std`
// builds are byte-identical with it off. It NEVER mutates the core or the
// per-frame output, so the determinism contract is unaffected.
#[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
pub mod av_record;
// About-dialog input helper (native only; safe Rust, portable across all arches).
#[cfg(not(target_arch = "wasm32"))]
mod about_fx;
pub mod cheats;
// v1.4.0 Workstream H — native CLI (clap 4) + structured help-topic registry.
// Native-only: a browser tab has no terminal, and the clap / clap_complete /
// color-print deps are gated out of the wasm target in `Cargo.toml`.
#[cfg(not(target_arch = "wasm32"))]
pub mod cli;
// v3.5.0 (T-PRESERVE-DUMP-VERIFY) — `rustynes dump-check`, the headless dump
// verification report. Native-only, like the CLI that runs it.
/// v2.3.3 — absolute `CLOCK_MONOTONIC` / `CLOCK_THREAD_CPUTIME_ID` readings,
/// with the frontend's only `clock_gettime` call site.
///
/// Declared unconditionally: the module cfg-gates its own bodies and returns
/// `None` everywhere the clocks are unreachable (wasm, non-unix, `emu-thread`
/// off), so callers need no `cfg` of their own.
pub mod clock;
pub mod config;
pub mod debugger;
#[cfg(not(target_arch = "wasm32"))]
pub mod dump_check;
// v2.3.0 "Datum II" — true multi-viewport tool-window detach: each detached tool
// panel gets its own real OS window with a private egui stack. Native-only (wasm
// is single-canvas and keeps panels docked).
#[cfg(not(target_arch = "wasm32"))]
pub mod detached;
#[cfg(not(target_arch = "wasm32"))]
mod dialogs;
// v3.5.0 (`FE-05`) — what a dropped file is (ROM / movie / FDS BIOS), decided
// once for the desktop's drop handler and both browser builds' drop zones.
pub mod drop_route;
// v3.5.0 (`FE-10`) — the Vs. `DualSystem` cabinet in the `wasm-canvas` embed:
// the DOM-free half, compiled for that build and for the native unit tests.
#[cfg(any(test, all(target_arch = "wasm32", feature = "wasm-canvas")))]
pub mod canvas_dual;
// v2.8.0 Phase 5 — the emulation core extracted from `App` (per-frame
// produce state; the boundary the emulation thread spawns onto).
pub mod emu;
pub mod hdpack_off;
// v2.8.0 Phase 5 increment 3 — the dedicated emulation thread (native,
// behind the default-ON `emu-thread` feature). Single-player frame
// production runs here, off the winit event-loop thread.
#[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
pub mod emu_thread;
// v1.1.0 beta.1 (T-110-A2) — CRT / scanline post-process wgsl pass.
pub mod crt;
// v1.1.0 beta.2 (T-110-D2) — optional graphic EQ output stage (frontend-only).
pub mod eq;
// v1.1.0 — embedded app icon (winit window icon + About dialog). Native-only
// (`png` is in the cfg(not(wasm)) dep table; a browser tab has no window icon).
/// v2.3.4 — the per-game database now lives in its own crate so the coverage
/// harness can apply the same corrections the frontend does. Re-exported under
/// the original path so every `crate::game_db::...` call site is unchanged.
pub use rustynes_gamedb as game_db;
pub mod genie_db;
// v1.7.0 "Forge" Workstream H9 — Game Genie encoder + `.tbl` text tables
// (frontend-only, pure; round-trips through the core decoder).
pub mod genie_encode;
pub mod gfx;
// v2.1.8 "Performance" (A2) — vectorized software palette-index -> RGBA
// blitter, byte-identical to the core's pixel-emit path. Reusable on every
// target (native `wide` SIMD, wasm `+simd128`, scalar fallback); see the module
// docs for why the shipped GPU frame path does not route through it.
pub mod gfx_blit;
// v1.4.0 Workstream H3 — interactive ratatui help browser. Native-only +
// behind the default-on `help-tui` feature (a minimal build can drop it); the
// ratatui / crossterm deps are gated out of the wasm target in `Cargo.toml`.
#[cfg(all(not(target_arch = "wasm32"), feature = "help-tui"))]
pub mod help_tui;
// v1.7.0 "Forge" Workstream D1 — the HistoryViewer: a scrubbable full-session
// timeline over the rewind ring (per-frame input log + periodic start-anchors)
// with export-last-N-seconds-as-`.rnm`. Output-only: it observes the inputs the
// frontend already latched and copies the save-states the core already produced,
// so it cannot perturb the deterministic timeline. Native + `wasm-winit`.
pub mod history_viewer;
// v1.8.9 "Backlog" — input macros / templates: reusable per-frame input patterns
// stamped into the TAStudio piano-roll.
pub mod input_macros;
// v1.8.9 "Backlog" — FDS firmware (disksys.rom) recognition for the Settings FDS
// picker (size + known-hash classification).
pub mod fds_firmware;
pub mod rhythm_firmware;
// v1.8.9 "Backlog" — BasicBot: a save-state-anchored brute-force input search over
// the deterministic core.
pub mod basic_bot;
// v1.2.0 beta.2 (Workstream C3) — HD-pack / mod loader (native-only, default OFF).
#[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
pub mod hdpack;
// v1.6.0 "Studio" Workstream H — HD-pack HD AUDIO: `<bgm>`/`<sfx>` OGG tracks
// mixed into the frontend audio path on the `$4100` control register (output-
// only). Gated with `hdpack` (native-only, default OFF).
#[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
pub mod hd_audio;
// v1.7.0 "Forge" Workstream G5 — HD-Pack BUILDER. The authoring counterpart to
// `hdpack` (which plays packs): an in-emulator recorder that observes the same
// per-frame PPU tile-source telemetry and emits a Mesen-compatible `hires.txt`
// + `tiles.png` starter pack. Output-only + native-only; gated with `hdpack`,
// default OFF. See ADR 0017.
#[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
pub mod hdpack_builder;
#[cfg(not(target_arch = "wasm32"))]
pub mod icon;
pub mod icons;
// v1.7.0 "Forge" Workstream H5 — internationalization (i18n). A lightweight,
// compile-time string-catalog layer (no runtime file I/O / Fluent / ICU, so it
// is wasm-safe and adds only a few KiB). English is the default + fallback, so
// with the default locale every label is byte-identical to v1.6.0. See ADR 0023.
pub mod i18n;
pub mod input;
// v1.5.0 "Lens" Workstream I5 — shared lit-button colour palette for the
// consolidated "Input Display" panel (v1.7.0 "Forge" beta.5, #51).
pub mod input_colors;
// v1.7.0 "Forge" Workstream H9 — movie subtitles → SubRip (`.srt`) export
// (frontend-only, pure; driven by TAStudio markers).
pub mod movie_srt;
pub mod movie_ui;
// v1.2.0 Workstream B — ROM soft-patching (IPS/UPS/BPS). Pure byte ops applied
// to the in-memory ROM at the load chokepoint, before format detection, so the
// patched image flows through the deterministic parse unchanged.
pub mod patch;
// v3.7.0 (`T-HACK-BPS-RECORDER`) — the live-patch recorder: debugger PRG/CHR
// edits as a BPS patch, RAM pins in a raw-cheat sidecar, and regression replay
// of a reference movie against the patched ROM.
pub mod patch_recorder;
// v1.7.0 "Forge" Workstream H4 — per-game `<rom>.json` config overlay (region /
// mapper / mirroring corrections + Vs. DIP switches), layered on the v1.2.0
// game-DB. Frontend-only; an absent file is a no-op, so the default load path
// stays byte-identical and the deterministic core never consults it.
pub mod per_game;
// v2.8.0 Phase 0 — frame-pacing / presentation / audio instrumentation
// (produced vs presented interval histograms, produce cost, audio-queue
// health). Target-agnostic; rendered by the debugger Performance panel.
pub mod perf;
// v1.5.0 "Lens" Workstream H1 — lock-free triple-buffer framebuffer handoff,
// so the present (winit) thread never blocks on the emu mutex to copy the
// produced frame. Native-only (it exists to decouple the dedicated emulation
// thread from the present thread; the wasm builds are single-threaded).
#[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
pub mod present_buffer;
// v2.8.0 — opt-in interval CSV performance logging (the Perf panel's
// "Logging" checkbox). Native-only: it writes files under `perf-logs/`.
#[cfg(not(target_arch = "wasm32"))]
pub mod perf_log;
// v2.8.0 Phase 1 — 4-tap Hermite resampler + Near's dynamic-rate-control
// law (the frontend half of "video master + audio DRC"; the core's sample
// output stays byte-identical).
pub mod resampler;
// v2.8.0 Phase 3 — run-ahead (removes the game's internal input lag via
// muted-frame + snapshot/restore cycles). Native-only at the call site;
// the module itself is target-agnostic and unit-tested headless.
/// v2.3.3 — the platform-neutral face of the compositor refresh source.
///
/// Always present on native; a stub off Wayland. This is what `app.rs` uses,
/// so the Wayland target predicate is stated in exactly one place.
#[cfg(not(target_arch = "wasm32"))]
pub mod presentation_clock;
/// v2.3.3 — empirical display-refresh measurement + divisor selection.
///
/// Lets display-synchronised pacing work on high-refresh panels and on
/// compositors that report no refresh rate at all. Native-only: the wasm
/// frontend is clocked by `requestAnimationFrame`, which is already
/// display-synchronised by construction.
#[cfg(not(target_arch = "wasm32"))]
pub mod refresh_probe;
pub mod runahead;
/// v2.3.3 — the display refresh as reported by a Wayland compositor.
///
/// The refresh source of last resort, for the (common) case where the
/// windowing API declares no refresh rate because the compositor advertises no
/// output global. Gated to exactly the platforms where winit itself compiles
/// its Wayland backend; everywhere else [`presentation_clock`] supplies a stub
/// and the caller keeps the declared-refresh path unchanged.
///
/// This `cfg` is copy 3 of 4; [`presentation_clock`] is the authoritative
/// statement and lists all four. Change them together.
#[cfg(all(
    unix,
    not(any(
        target_os = "redox",
        target_family = "wasm",
        target_os = "android",
        target_os = "ios",
        target_os = "macos"
    ))
))]
pub mod wayland_presentation;
// v2.3.0 — netplay UI state machine + run-loop driver. Native-only: it
// drives a `std::net::UdpSocket` (absent on wasm32). The browser builds
// compile with this module absent and the netplay panel shows a
// "native-only" note.
#[cfg(not(target_arch = "wasm32"))]
pub mod netplay_ui;
pub mod ntsc;
pub mod ntsc_bisqwit;
// v1.6.0 "Studio" Workstream I — shader/filter ecosystem additions: an
// LMP88959-style RGBA composite NTSC/PAL pass, hqNx/xBRZ pixel-art upscaler
// passes, and a constrained RetroArch `.slangp`/`.cgp` preset importer. All
// extend the v1.2.0 composable ShaderStack (ADR 0013) and are output-only.
pub mod ntsc_lmp88959;
pub mod save_state;
pub mod slang_preset;
pub mod upscale;
// v1.2.0 C2 — composable post-process shader stack (ping-pong RT executor +
// `#pragma parameter` model + CRT preset bank). An empty stack falls through to
// the existing direct blit (byte-identical), so this is purely additive.
pub mod shader_pass;
// v1.0.0 — the Save-States manager window (thumbnail grid). Native-only: the
// slot files live on the filesystem; on wasm the slots are in `localStorage`
// and the window is not built (the existing F1/F4 path is untouched).
#[cfg(not(target_arch = "wasm32"))]
pub mod save_states_ui;
// v1.7.0 "Forge" Workstream E1 — the host-mediated `comm.*` IPC bridge
// (native-only, behind `script-ipc`). The component that OWNS every TCP / HTTP /
// WebSocket / memory-mapped-file connection so the Lua sandbox never gets a raw
// socket; off by default, disabled under a locked session. See ADR 0016.
#[cfg(all(not(target_arch = "wasm32"), feature = "script-ipc"))]
pub mod script_host;
// v3.5.0 (CR-02, `T-SPEEDRUN-MEMIF`) — named OS shared memory (POSIX
// `shm_open`, Windows named file mappings), the backing of `comm.mmf*` and of
// the speedrun memory-export interface. Native-only, compiled only when a
// feature that uses it is on.
#[cfg(all(
    not(target_arch = "wasm32"),
    any(feature = "script-ipc", feature = "memif")
))]
pub mod shm;
// v3.5.0 (`T-SPEEDRUN-MEMIF`) — the memory-export block (behind `memif`), the
// speedrun timer's frontend glue, and the headless `rustynes speedrun` command.
// Native-only: shared memory and the CLI do not exist in the browser.
#[cfg(all(not(target_arch = "wasm32"), feature = "memif"))]
pub mod memif;
// v3.8.0 (`T-GHOST-RACE`) — ghost racing and same-seed challenges. Native-only:
// see the platform table in `docs/ghost-racing.md`.
#[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
mod ra_frames;
#[cfg(not(target_arch = "wasm32"))]
pub mod race;
#[cfg(not(target_arch = "wasm32"))]
pub mod speedrun_cli;
// v3.6.0 (`T-AUDIO-STEMS`) — `rustynes stems` and `rustynes nsf-rip`, the
// headless front ends to the core's stem capture and NSF ripper.
#[cfg(not(target_arch = "wasm32"))]
pub mod speedrun_host;
#[cfg(not(target_arch = "wasm32"))]
pub mod stems_cli;
// v3.8.0 (`T-HOMEBREW-HAZARDS`): `rustynes hazards`, which finds what a program
// leaves to the power-on state.
#[cfg(not(target_arch = "wasm32"))]
pub mod hazards;
// v3.8.0 (`T-HOMEBREW-HAZARDS`): `rustynes test-rom`, Lua assertions and
// picture/audio goldens for a homebrew project's CI.
#[cfg(not(target_arch = "wasm32"))]
pub mod output_dir;
#[cfg(not(target_arch = "wasm32"))]
pub mod rom_test;
// v1.4.0 Workstream D (D1) — debugger symbol/label file loading
// (`.sym` / Mesen `.mlb` / FCEUX `.nl`). Frontend display aid only; the parsed
// `address -> label` map annotates the disassembler / breakpoint / trace views
// and never touches the deterministic core.
pub mod symbols;
// v1.0.0 — the always-on desktop UX shell (menu bar, status bar, settings
// window, welcome/about/shortcuts modals). Runs on native + `wasm-winit`; only
// the filesystem-backed actions are native-gated at the dispatch site.
pub mod ui_shell;

// v1.8.9 "Backlog" — the desktop on-screen virtual pad (clickable egui NES
// controller for player 1). Native-only; the browser build has the touch
// overlay (`wasm_touch`) instead.
#[cfg(not(target_arch = "wasm32"))]
pub mod virtual_pad;

// v1.6.0 Workstream A — the TAStudio piano-roll TAS *editor*: a frame-keyed
// save-state greenzone + an editable input log + deterministic seek/edit
// plumbing. The egui piano-roll grid (A2) and branches/projects (A4) layer on
// top of this model.
pub mod tastudio;

// v2.7.3 (frontend audit CON-01) — the two web frontends each declare a
// `#[wasm_bindgen(start)]`, and a cdylib may have only one. `wasm-winit` is a
// default feature, so `--features wasm-canvas` WITHOUT `--no-default-features`
// enabled both, and the build failed late, at wasm-bindgen's duplicate-start
// check, with an error that did not name the cause. Fail at compile time
// instead, saying what to do.
#[cfg(all(
    target_arch = "wasm32",
    feature = "wasm-canvas",
    feature = "wasm-winit"
))]
compile_error!(
    "`wasm-canvas` and `wasm-winit` are mutually exclusive, and `wasm-winit` is a \
     default feature: build the canvas embed with \
     `--no-default-features --features wasm-canvas`"
);

// v1.3.0 Sprint 1.4 — two wasm32 frontends, selected by cargo
// feature (each provides a unique `#[wasm_bindgen(start)]`):
//   - `wasm-winit` (default): the unified winit + wgpu + egui App,
//     same as native (debugger overlay + NTSC filter on the web).
//   - `wasm-canvas`: the lightweight canvas-2D embed mode (Web Audio
//     + localStorage save state, no debugger).
#[cfg(all(target_arch = "wasm32", feature = "wasm-canvas"))]
pub mod wasm;
#[cfg(all(target_arch = "wasm32", feature = "wasm-winit"))]
pub mod wasm_winit;
// Shared Web Audio output for both wasm frontends (Sprint 1.4c).
#[cfg(target_arch = "wasm32")]
pub mod wasm_audio;
// v3.5.0 — one self-freeing `FileReader` read for every browser file picker
// and drop zone (the forgotten per-read closures kept each file's bytes).
#[cfg(target_arch = "wasm32")]
pub mod wasm_file;
// v1.6.0 Sprint 4 — shared browser I/O: localStorage save-states, base64
// codec, Blob downloads, file-picker triggers. Used by both wasm frontends.
#[cfg(target_arch = "wasm32")]
pub mod wasm_io;
// v1.4.0 Workstream E2 — IndexedDB save-state store (async, binary,
// multi-slot, thumbnail-grid-backing) with a localStorage fallback +
// one-time migration. Used by both wasm frontends. wasm-only.
#[cfg(target_arch = "wasm32")]
pub mod wasm_idb;
// v1.4.0 Workstream E2 — the browser Save-States manager (egui thumbnail
// grid backed by the IndexedDB store). wasm-only.
#[cfg(target_arch = "wasm32")]
pub mod wasm_save_states;
// v1.2.0 Workstream F1/F2 — shared on-screen touch input (Pointer-Events
// overlay → button/Power-Pad mask). Read at the late-latch by both wasm
// frontends, so touch is recorded/replayed like a keypress. wasm-only.
#[cfg(target_arch = "wasm32")]
pub mod wasm_touch;
// v1.7.0 "Forge" beta.5 Workstream H6 — shared browser Gamepad API input
// (`navigator.getGamepads()` polled in JS → button mask). Read at the same
// late-latch as touch/keyboard by both wasm frontends. wasm-only.
#[cfg(target_arch = "wasm32")]
pub mod wasm_gamepad;
// v1.7.0 "Forge" beta.5 Workstream H6 — `?settings=` share-links: a curated
// base64url-encoded subset of `Config` read on load + minted for "Copy share
// link". wasm-only. See ADR 0022.
#[cfg(target_arch = "wasm32")]
pub mod wasm_share;
// v1.2.0 Workstream F4 — EXPERIMENTAL wasm Lua engine JS bridge (piccolo). Only
// when the off-by-default `script-wasm` feature is on. See ADR 0012.
#[cfg(all(target_arch = "wasm32", feature = "script-wasm"))]
pub mod wasm_script;
// v2.6.0 — browser netplay over WebRTC (a WebSocket signaling client + the
// RtcPeerConnection / RtcDataChannel handshake yielding a `WebRtcTransport`
// that drives a `RollbackSession`). Compile-verified; a full browser session
// needs the signaling server deployed + two browsers (see `docs/netplay-webrtc.md`).
#[cfg(target_arch = "wasm32")]
pub mod wasm_netplay;
// v2.7.0 — the wasm-only browser netplay lobby UI (egui overlay) that drives
// `wasm_netplay::BrowserNetplay`. wasm-only.
#[cfg(target_arch = "wasm32")]
pub mod wasm_lobby;
// v1.5.0 "Lens" Workstream G — EXPERIMENTAL casual-only browser RetroAchievements
// (ADR 0015). wasm-only + behind the default-OFF `browser-cheevos` feature. It
// bridges to an Emscripten-built rcheevos side module (`web/cheevos/`) rather
// than the native `rustynes-cheevos` C FFI; casual-only is structural (no
// hardcore API). Off by default, so the shipped wasm builds never see it.
#[cfg(all(target_arch = "wasm32", feature = "browser-cheevos"))]
pub mod wasm_cheevos;
