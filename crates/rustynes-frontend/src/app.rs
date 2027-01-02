// SPDX-License-Identifier: GPL-3.0-only
//
// Provenance: attributed on uncertainty to GeraNES (GPL-3.0-only): the replay-interaction lockout (`replayInteractionLocked`, `replayRecordingActive`); until v2.3.0 (`be4fbef0`) the comments below named its source files and identifiers, and that wording is restored beside the present one. This is why the file is GPL-3.0-only (maintainer's decision, 2026-12-19, ADR 0055). See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the derivation record.

//! winit `ApplicationHandler` that drives the emulator + render + audio.
//!
//! # Frame pacing (v2.8.0 Phase 2 — the display-sync matrix)
//!
//! Native pacing is a three-regime matrix (`[graphics] pacing_mode`,
//! resolved in `App::resolve_pacing`):
//!
//! - **display-sync** (`auto` engages it when the monitor refresh is within
//!   0.5% of the console rate): Fifo vsync is the clock — `RedrawRequested`
//!   produces exactly ONE emulated frame per display refresh
//!   (`App::display_sync_produce`), the ≤0.5% speed bend is invisible,
//!   and the audio DRC absorbs the rate difference. Zero beat judder on
//!   matching fixed-refresh panels. An occlusion watchdog in
//!   `about_to_wait` keeps emulation+audio alive when the compositor
//!   throttles redraws; sustained missed presents fall back to wallclock.
//! - **vrr** (user-asserted G-Sync/FreeSync): Fifo + the wall-clock pacer
//!   at the exact console rate; the variable-refresh display follows the
//!   emulator's presents.
//! - **wallclock** (the fallback + high-refresh fixed panels): the
//!   strategy described below — the pre-v2.8.0 behavior.
//!
//! The historical rationale for wall-clock pacing (still the fallback
//! regime): without a skew gate, `PresentMode::Fifo` would tick
//! `Nes::run_frame` at the monitor's refresh rate — fine at 60 Hz, but on
//! a 144 Hz monitor that's `144 / 60.0988 ≈ 2.4×` real-hardware speed.
//!
//! Wall-clock pacing strategy:
//!
//! 1. `next_frame_time = Instant + frame_duration` (per-region, exposed
//!    by `Nes::frame_duration()`).
//! 2. **Native** keeps `ControlFlow::Poll` and blocks to the exact target
//!    inside the pacer with a hybrid *sleep-then-spin* wait: it sleeps
//!    until ~1.5 ms before the target (cheap, no battery burn), then
//!    busy-spins (`std::hint::spin_loop`) the last stretch to the precise
//!    `Instant`. This is deliberately **not** `ControlFlow::WaitUntil`:
//!    winit documents `WaitUntil` wakes as a lower bound, and on
//!    X11/Wayland the wake is serviced by the `calloop` poll dispatch
//!    interleaved with compositor/input events, so its cadence jitters by
//!    several ms. With a non-vsync present mode (`Mailbox`) that jitter is
//!    shown directly as uneven motion — the residual stutter the present-
//!    mode default did not fix. Spinning the last ~1.5 ms removes it.
//! 3. **wasm32** drives production from `requestAnimationFrame`, not from
//!    `ControlFlow`. There is no usable `thread::sleep`/spin in the
//!    browser, and in winit 0.30 the web backend services
//!    `ControlFlow::Poll`/`WaitUntil` via `Scheduler.postTask`/
//!    `setTimeout` — neither is synced to the display refresh, so pacing
//!    production off them jitters. The only vsync-synced signal winit
//!    exposes on the web is `Window::request_redraw()` →
//!    `RedrawRequested` (winit's web backend wires `request_redraw` to
//!    `requestAnimationFrame`). So on wasm32 the frame loop lives in
//!    `RedrawRequested` (`App::pace_and_produce_wasm`): it produces the
//!    frames due by `web_time::Instant` delta (so wall-clock NTSC speed
//!    stays correct on non-60 Hz panels), then re-arms the next rAF via
//!    `request_redraw()` UNCONDITIONALLY (every tick, including the
//!    pre-ROM `nes.is_none()` path — the re-arm is the sole heartbeat;
//!    skipping it on any tick stalls the loop and freezes the canvas).
//!    The idle `ControlFlow` is `Wait`, NOT `Poll`: on winit's web
//!    backend `Poll` reschedules immediately via
//!    `Scheduler.postTask`/`setTimeout(0)`, busy-looping in PARALLEL with
//!    the rAF loop and starving the heavy emulation (the v1.3.2 stutter +
//!    periodic freezes). `Wait` lets the loop sleep until the next rAF
//!    callback, so production is driven purely from `requestAnimationFrame`
//!    with no competing scheduler.
//! 4. On each iteration we drain however many `frame_duration` slots have
//!    elapsed (≤ a small catch-up window of 3 frames; beyond that we
//!    snap to `now` so a hibernated process doesn't run 50 frames in a
//!    burst on resume).
//! 5. Rendering (`RedrawRequested`) only **presents** the latest
//!    framebuffer in the wallclock/vrr regimes; it never advances the
//!    emulator there. The display can therefore re-present the same frame
//!    multiple times on a high-refresh monitor without speeding the
//!    emulator up. (In the display-sync regime, production deliberately
//!    moves INTO `RedrawRequested` — one frame per refresh IS the regime.)
//!
//! Audio is produced once per emulator frame (~735 samples at 44.1 kHz
//! when paced at 60.0988 Hz) and pushed through the DRC resampler stage
//! ([`crate::audio::AudioOutput::push_samples`]) into the lock-free
//! [`crate::audio::SampleQueue`]; the CPAL thread drains at the host
//! rate. Dynamic rate control servos the queue occupancy to the
//! `[audio] latency_ms` target so clock drift never surfaces as pops or
//! silence gaps.
//!
//! Save state, rewind and config persistence: see `save_state.rs`,
//! `config.rs`, and the `rustynes_core::Nes::{snapshot, restore, rewind_*}`
//! API.

// v2.8.0 Phase 5 — `EmuHandle` guard scoping in this module is deliberate
// and explicit: a guard spans exactly the region that needs the core (and
// never a call into another locking helper — the mutex is non-reentrant),
// with the genuinely blocking work (file dialogs, file I/O, the
// debugger-hidden present) already restructured to run with the guard
// dropped. The nursery drop-tightening lint would scatter `drop(guard)`
// calls / rebinds through the remaining short regions without changing
// behavior; readability of the locking regions wins.
#![allow(clippy::significant_drop_tightening)]

// `Path`/`PathBuf` are only used by the native filesystem ROM-load +
// save-state paths; wasm32 loads ROMs via the browser file picker.
use rustynes_core::rustynes_apu::ymf288::RhythmRom;
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

// For the wasm32 `with_canvas` downcast in `create_window`.
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::JsCast;
// v1.3.0 Sprint 1.1 — `Instant` from `web_time` instead of `std::time`.
// On native, `web_time::Instant` IS `std::time::Instant` (re-exported).
// On wasm32, it routes to `Performance.now()`. winit's
// `ControlFlow::WaitUntil(Instant)` expects `web_time::Instant` on
// wasm32, so using this consistently fixes the type mismatch.
use web_time::Instant;

use rustynes_core::{Buttons, InputDevice, Nes};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow};
use winit::window::{Window, WindowId};

#[cfg(not(target_arch = "wasm32"))]
use crate::audio::AudioOutput;
use crate::config::Config;
use crate::debugger::DebuggerOverlay;
use crate::gfx::{Gfx, NES_H, NES_W};
use crate::input::{InputState, SysAction};
#[cfg(not(target_arch = "wasm32"))]
use crate::save_state;
use crate::session_policy::TimelineAction;
use crate::session_policy::hardcore::Feature as HardcoreFeature;
use crate::ui_shell::StatusMessage;

/// v1.3.0 Sprint 1.4 — winit custom user-event type, used by both
/// native and wasm32 (native simply never sends one).
///
/// On wasm32 the wgpu init is async and the ROM arrives via the
/// browser file picker, so neither can be produced synchronously
/// inside `ApplicationHandler::resumed`. Instead they're delivered
/// back into the event loop as user events via an
/// [`winit::event_loop::EventLoopProxy`]. See
/// `docs/audit/v1.3-sprint-1.4-winit-wgpu-unification-2026-05-24.md`.
pub enum AppEvent {
    /// The async `Gfx::new` future resolved (wasm32). Boxed because
    /// `Gfx` is large and clippy flags a big enum variant otherwise.
    GfxReady(Box<Gfx>),
    /// The browser file picker delivered ROM bytes (wasm32), and the file's name.
    RomLoaded(Vec<u8>, String),
    /// v1.6.0 Sprint 4 — the browser file picker delivered `.rnm` movie
    /// bytes (wasm32). Deserialized + played back via the `App`'s movie
    /// state machine (the gesture-driven `<input>` lives in `wasm_winit`).
    MovieLoaded(Vec<u8>),
    /// v2.2.0 — the browser file picker delivered FDS BIOS (`disksys.rom`)
    /// bytes (wasm32). Validated (8 KiB) + stashed for the FDS disk load.
    FdsBiosLoaded(Vec<u8>),
    /// v2.8.0 Phase 5 increment 3 — the dedicated emulation thread produced
    /// a frame; the winit thread does the UI-side housekeeping (perf/HUD
    /// pushes, FDS flush, perf logging, RA drive) + requests a redraw.
    /// Native-only + behind the `emu-thread` feature.
    #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
    EmuFrame,
    /// v3.8.0 (`T-GHOST-RACE`) — a racing worker thread has finished. Native-only.
    #[cfg(not(target_arch = "wasm32"))]
    RaceJobDone,
    /// v3.8.2 — file work a panel asked for has an outcome to show
    /// (`crate::after_ui`). Native-only.
    #[cfg(not(target_arch = "wasm32"))]
    FileWorkDone,
}

/// Default window scale (each NES pixel becomes Nx host pixels at startup).
const INITIAL_SCALE: u32 = 3;

/// v3.7.2 — the desktop application ID; it and the window-attribute helpers
/// live in [`crate::desktop_integration`], the one place their platform
/// predicate is stated.
pub use crate::desktop_integration::DESKTOP_APP_ID;
use crate::desktop_integration::{with_desktop_app_id, with_launch_activation_token};

/// The main window's title: `RustyNES - <game>` with a ROM loaded, plain
/// `RustyNES` with none (a bare launch, v3.7.2) rather than a dangling
/// `RustyNES - `.
fn window_title(rom_label: &str) -> String {
    if rom_label.is_empty() {
        "RustyNES".to_string()
    } else {
        format!("RustyNES - {rom_label}")
    }
}

/// v1.0.0 (UX3 BUG-2) — minimum window WIDTH (logical px) that keeps the
/// always-on chrome readable. The menu bar (File / Emulation / Tools / View /
/// Debug / Help) plus the status bar need a comfortable width; at 1x the NES is
/// only 256 px wide, far too narrow, so View -> Window Size clamps the width up
/// to this floor and the game letterboxes within (exactly like a drag-resize).
#[cfg(not(target_arch = "wasm32"))]
const MIN_CHROME_WIDTH: f64 = 560.0;

/// v1.0.0 (UX3 BUG-2) — the chrome HEIGHT (logical px) reserved above/below the
/// emulated image for the menu bar + status bar. The game area is
/// `NES_H * scale`; the total window height is that plus this allowance so the
/// emulated picture lands near the requested multiple with room for the chrome.
#[cfg(not(target_arch = "wasm32"))]
const CHROME_HEIGHT: f64 = 56.0;

/// The required size of the Famicom Disk System BIOS (`disksys.rom`): 8 KiB.
const FDS_BIOS_SIZE: usize = 8192;

/// v3.8.2 — a power cycle after a movie or another session brought the game's
/// save back (`EmuCore::power_cycle_console`).
const SAVE_IS_BACK: &str = "Power cycled: your own save is back";

/// Detect whether `bytes` is a Famicom Disk System `.fds` disk image.
///
/// Recognizes both container forms the core parser accepts (see
/// `rustynes-mappers::fds`):
/// - the fwNES 16-byte header form, which opens with the ASCII magic
///   `"FDS\x1A"`; and
/// - the headerless raw form, whose first side opens with the disk-info
///   signature `\x01*NINTENDO-HVC*`.
///
/// A standard iNES / NES 2.0 cartridge opens with `"NES\x1A"`, so this never
/// misfires on the `.nes` path — the standard ROM load stays untouched.
#[must_use]
fn is_fds_image(bytes: &[u8]) -> bool {
    bytes.starts_with(b"FDS\x1A") || bytes.starts_with(b"\x01*NINTENDO-HVC*")
}

/// Extract the first NES / FDS / NSF / UNIF entry from a `.zip` archive,
/// returning its base file name and bytes; `None` if the archive is unreadable
/// or holds no such entry. The desktop's entry point to
/// [`crate::rom_archive::extract_rom`], which the browser builds share since
/// v3.6.0 (the browser's list leaves out `.nsf`).
#[cfg(not(target_arch = "wasm32"))]
fn extract_rom_from_zip(zip_bytes: &[u8]) -> Option<(String, Vec<u8>)> {
    crate::rom_archive::extract_rom(zip_bytes, crate::rom_archive::DESKTOP_ROM_EXTENSIONS)
}

#[cfg(not(target_arch = "wasm32"))]
/// Read a ROM file and run the same ingest preprocessing the in-app loader does
/// (`load_rom_from_path`): if the path is a `.zip`, extract the first NES / FDS /
/// NSF entry; then auto-apply a same-stem `.bps` / `.ups` / `.ips` soft-patch
/// (that precedence; highest present wins), before any format detection — so the
/// deterministic parse + the CRC-keyed per-game DB see the extracted / patched
/// image. Returns the processed bytes and a display label (the inner archive
/// entry name when unzipped, else the file name). Used by `App::new` so a ROM
/// passed on argv loads identically to one opened from the menu / drag-drop.
/// Native-only (the in-app menu path handles the running-app case). The wasm
/// `AppEvent::RomLoaded` path does NOT run this, and the two halves have
/// different reasons:
///
/// * **Soft-patching** (`.bps` / `.ups` / `.ips`, that precedence) is keyed on a
///   same-stem sibling file. A browser file picker hands over one file's bytes
///   with no directory to look in and no path to derive a stem from, so there is
///   nothing it could match.
/// * **Zip extraction** is NOT sibling-dependent — a `.zip` selected in a
///   browser is as extractable as one on disk. It is simply not wired up on that
///   path yet.
///
/// The header corrections DO apply there, via
/// [`apply_game_db_header_overrides`] — the half that used to be missing, and
/// which this sentence previously papered over by claiming the wasm path
/// "preprocesses separately" when it preprocessed nothing at all.
///
/// v3.5.0: `App::new` calls [`load_startup_rom`], which also returns the
/// Multi-Disk bundle; this two-value form remains for the tests that pin the
/// zip / patch behaviour.
#[cfg(all(test, not(target_arch = "wasm32")))]
fn load_and_preprocess_rom(rom_path: &Path) -> std::io::Result<(Vec<u8>, String)> {
    load_startup_rom(rom_path).map(|rom| (rom.bytes, rom.label))
}

/// v3.7.2 — the ROM named on the command line, as read from disk: the single
/// source of truth for "this native session was started WITH a ROM".
///
/// `App::new_native` takes an `Option<StartupRom>`, and every startup decision
/// derives from that one `Option` (stored as [`App`]'s `startup_rom_path`):
/// the blank first frame, the window title, and whether `on_gfx_ready` starts
/// the console. Deciding the frame on "was a path given" but the console on
/// "are there bytes" would let an existing 0-byte `empty.nes` fall between
/// them: titled `RustyNES - empty.nes`, then silently shown as the no-ROM
/// shell instead of failing in `start_nes` with "rom is truncated" as v3.7.1
/// did. A supplied ROM, valid or not, always goes through `start_nes`.
#[cfg(not(target_arch = "wasm32"))]
struct StartupRom {
    /// The path as given (the per-game overlay resolves `<rom>.json` beside it).
    path: PathBuf,
    /// The image after bundle / zip extraction and soft-patching; may be empty
    /// or invalid, which `start_nes` reports.
    bytes: Vec<u8>,
    /// The window-title / status label.
    label: String,
    /// The Multi-Disk bundle the image came from, if any (v3.5.0, `FE-04`).
    bundle: Option<crate::bundle::LoadedBundle>,
}

/// [`load_and_preprocess_rom`], also returning the Multi-Disk bundle when
/// `rom_path` is a `.rnbundle` manifest (v3.5.0, `FE-04`): its merged FDS disk
/// set or its first cartridge slot is the image, and the bundle names the label.
#[cfg(not(target_arch = "wasm32"))]
fn load_startup_rom(rom_path: &Path) -> std::io::Result<StartupRom> {
    let (mut bytes, bundle) = crate::bundle::read_rom_or_bundle(rom_path, 0)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))?;
    let mut label = bundle.as_ref().map_or_else(
        || {
            rom_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("rom.nes")
                .to_string()
        },
        crate::bundle::LoadedBundle::label,
    );
    if rom_path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
    {
        match extract_rom_from_zip(&bytes) {
            Some((name, rom)) => {
                eprintln!("rustynes: loaded {name} from archive");
                bytes = rom;
                label = name;
            }
            None => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("no NES/FDS/NSF entry in {}", rom_path.display()),
                ));
            }
        }
    }
    // A bundle's patch belongs to its slot image, not to the manifest.
    let patch_base = crate::bundle::patch_base(rom_path, bundle.as_ref());
    for ext in ["bps", "ups", "ips"] {
        let Some(base) = patch_base.as_deref() else {
            break;
        };
        let patch_path = base.with_extension(ext);
        if patch_path == base {
            continue;
        }
        let Ok(patch_bytes) = crate::bounded_read::read(&patch_path) else {
            continue;
        };
        match crate::patch::detect_and_apply(&bytes, &patch_bytes, ext) {
            Ok(patched) => {
                eprintln!("rustynes: applied {ext} patch: {}", patch_path.display());
                bytes = patched;
            }
            Err(e) => {
                eprintln!("rustynes: {ext} patch {} failed: {e}", patch_path.display());
            }
        }
        break;
    }
    Ok(StartupRom {
        path: rom_path.to_path_buf(),
        bytes,
        label,
        bundle,
    })
}

/// Rewrite an iNES header with every load-time correction, in the order the
/// menu/drag chokepoint applies them: the per-game database first, then the
/// per-game `<rom>.json` overlay stacked on top. Both are keyed on the
/// header-excluded CRC32, which is stable across the rewrite, so the second
/// lookup still finds the same rows.
///
/// v2.3.4 — extracted so the CLI / initial-ROM path can run it too. It could
/// not before: `finish_start_nes` applied only the POST-construction
/// corrections (mirroring, Vs. DIP) and handed `Nes::from_rom` the unrewritten
/// image, so launching `rustynes <rom>` skipped every mapper / submapper /
/// region correction that opening the same ROM from the File menu applied. A
/// ROM that needs one -- Seicross needs submapper 4 to clear its protection
/// loop -- worked one way and hung the other.
///
/// Only the SECOND stage is native-only. See
/// [`apply_game_db_header_overrides`] for why that distinction cost the
/// browser build every header correction for three releases.
#[cfg(not(target_arch = "wasm32"))]
fn apply_load_time_header_overrides(bytes: &mut [u8], path: Option<&std::path::Path>) {
    // One CRC for both stages. `rom_crc32` hashes PRG+CHR and excludes the
    // header, which is the only thing `apply_header_overrides` rewrites, so the
    // key is stable across the first rewrite -- that stability is what lets the
    // overlay stack on the database correction at all. Recomputing it was an
    // O(ROM) pass that could not return a different answer.
    let Some(crc) = apply_game_db_header_overrides(bytes) else {
        return;
    };
    if let Some(cfg) = crate::per_game::resolve(crc, path)
        && !cfg.overrides.is_empty()
    {
        let entry = cfg.overrides.to_game_db_entry(crc, String::new());
        crate::game_db::apply_header_overrides(bytes, &entry);
    }
}

/// Stage one on its own: the vendored per-game database's header corrections.
///
/// Returns the header-excluded CRC32 the lookup used, so a caller that stacks a
/// second correction on top does not pay an O(ROM) pass to recompute a value
/// that cannot have changed.
///
/// **Available on every target, and that is the point.** The database is a table
/// compiled into `rustynes-gamedb`; nothing about it needs a filesystem. Only the
/// *second* stage — the per-game `<rom>.json` overlay — is native-only, and
/// until v2.3.7 that distinction was lost: the whole function was `cfg`-gated
/// off wasm because one of its two halves was, so **the browser build applied no
/// header corrections at all**. Every mapper / submapper / region fix the
/// database ships was silently absent on the web demo — Seicross needs
/// submapper 4 to clear its protection loop and hung there, exactly as it hung
/// on the CLI before v2.3.4 fixed *that* half of the same asymmetry.
///
/// This is the third time this correction has been skipped by a load path that
/// did not go through the File-menu chokepoint (CLI in v2.3.4, the coverage
/// harness in v2.3.4, the browser here). The lesson recorded with the fix: a
/// `cfg` gate inherited from the strictest of several stages is a gate on the
/// whole feature, and nothing tells you which stages did not need it.
///
/// v2.9.8 — a thin name for [`crate::game_db::correct_rom`], the stage-one
/// function every platform now calls (the mobile bridge and the libretro core
/// included, which skipped the database until then). The lookup it runs is
/// `load_time_entry`, not `entry_for_crc`: a vendored row never overrides a
/// NES 2.0 header.
pub(crate) fn apply_game_db_header_overrides(bytes: &mut [u8]) -> Option<u32> {
    crate::game_db::correct_rom(bytes)
}

/// v1.7.0 "Forge" H4 — apply a per-game overlay's post-construction settings
/// to a freshly built console: its mirroring override and its Vs. DIP byte,
/// layered ON TOP of the game-DB / Vs.-DB results so the per-game file has the
/// final say. A no-op for `None` or an inert overlay, so the default path is
/// byte-identical.
///
/// Which values a board takes is [`crate::game_db::set_player_mirroring`]'s to
/// say: four screens nearly everywhere, the others only on a board with hardwired
/// mirroring, because on one that switches its own (MMC1, MMC3, ...) they corrupt
/// rendering (ADR 0031). A value it declines is noted on the console.
///
/// v2.9.9 (NF-23): one function for both native load paths. The command-line
/// load had its own copy WITHOUT the guard, so `rustynes game.nes` applied an
/// override the menu would have declined.
#[cfg(not(target_arch = "wasm32"))]
fn apply_per_game_overlay(nes: &mut Nes, cfg: Option<&crate::per_game::PerGameConfig>) {
    let Some(cfg) = cfg else {
        return;
    };
    if let Some(m) = cfg
        .overrides
        .mirroring
        .as_deref()
        .and_then(crate::per_game::mirroring_from_token)
        && let Err(why) = crate::game_db::set_player_mirroring(nes, Some(m))
    {
        eprintln!("rustynes: ignoring per-game mirroring override ({m:?}): {why}");
    }
    if let Some(dip) = cfg.dip_switches {
        nes.set_vs_dip(dip);
    }
}

/// Tell the tool windows which ROM is loaded.
///
/// v1.2.0 (B4) — the ROM-database editor keys its overlay on the header-excluded
/// CRC. v2.1.3 — the Game Genie picklist matches on either that or the full-file
/// (No-Intro) CRC, so any dump variant of the loaded game finds its codes.
///
/// v3.8.0: one function for both load paths. A game given on the command line, and
/// every game in the browser, is installed by `finish_start_nes`, which set
/// neither, so the editor said "No cartridge loaded" over a running game.
fn key_tools_on_rom(debugger: Option<&mut DebuggerOverlay>, bytes: &[u8]) {
    if let Some(debugger) = debugger {
        debugger.set_rom_crc(crate::game_db::rom_crc32(bytes));
        debugger.set_rom_crc_full(crate::game_db::rom_crc32_full(bytes));
    }
}

/// Hand the game-DB crate its overlay directory, then apply the load-time header
/// corrections to the startup ROM -- in that order, which is the whole point.
///
/// The overlay file is read lazily on the first lookup and cached for the
/// process, so configuring the directory afterwards has no effect and reports no
/// error. Doing both here keeps the ordering in one place instead of relying on
/// two statements in `App::new` staying adjacent.
#[cfg(not(target_arch = "wasm32"))]
fn configure_game_db_and_patch_startup_rom(
    data_dir: Option<std::path::PathBuf>,
    rom_bytes: &mut [u8],
    rom_path: Option<&std::path::Path>,
) {
    // The overlay directory is process-wide state the MENU load path reads
    // too, so it is configured even on a bare launch (no startup ROM): a ROM
    // opened later from the File menu / F12 must see the same game-database
    // overlay a command-line ROM would have.
    if let Some(dir) = data_dir {
        crate::game_db::set_overlay_dir(dir);
    }
    if let Some(rom_path) = rom_path {
        apply_load_time_header_overrides(rom_bytes, Some(rom_path));
    }
}

/// The rewind ring's byte budget and keyframe period from `[rewind]`, or
/// `None` when rewind is off. One definition for every console and cabinet
/// the frontend enables rewind on (v3.1.0; it was written out at three sites
/// before the cabinet made it four).
///
/// The budget is the player's memory limit
/// ([`RewindConfig::budget_bytes`](crate::config::RewindConfig::budget_bytes)). How
/// long it lasts depends on how much of the console's state a game changes.
fn rewind_budget(config: &Config) -> Option<(usize, u32)> {
    config.rewind.enabled.then(|| {
        (
            config.rewind.budget_bytes(),
            config.rewind.keyframe_period.max(1),
        )
    })
}

/// v2.9.8 — every config-derived setting the frontend pushes into a console,
/// applied in one call to a console that has not run since it was built or
/// power-cycled.
///
/// # Why one call, and why before the console is installed
///
/// Until v2.9.8 a ROM load installed the new `Nes` into the shared
/// [`EmuCore`] first and then pushed these settings one `apply_*` call at a
/// time, each taking and releasing the emu lock. The emulation thread runs a
/// frame whenever it can take that lock while `has_rom` is set -- and on a
/// ROM-to-ROM load `has_rom` was already set by the previous game, while on
/// the first load it was set (`set_has_rom(true)`) before the pushes too.
/// Between two pushes the thread could therefore run the new game with part of
/// its power-on configuration missing, and the rest then landed mid-game:
/// `set_power_on_ram` REWRITES work RAM (the configured fill, or zeroes) after
/// the game has written to it, `set_console_model(Famicom)` ends a PPU warm-up
/// the game has already run through, `set_power_up_palette` overwrites palette
/// RAM the game may have set, and the OAM-decay, filter, mask, gain and
/// palette settings are absent for the first frame or frames. The window was
/// widest on a menu load with an HD pack configured, which loads the pack
/// between the install and the pushes. Applying everything to the console
/// BEFORE it is installed closes the window outright, whatever the thread
/// does: the first console the thread can see is already configured.
///
/// The same function re-applies the settings after a Power Cycle, under the
/// same lock as the cycle. Since v2.9.8 `Nes::power_cycle` keeps every setting
/// itself -- the PPU and APU ones it rebuilds with the chips (OAM decay, fast
/// dot path, custom palette, filter, mask, gain) as well as the bus-held ones
/// (PPU revision, power-up palette, power-on RAM fill, console model) -- so
/// for those the re-application is a no-op that rewrites the values the core
/// already holds. What it still does is re-attach the expansion device, which
/// a cold boot unplugs (the per-frame input latch re-attaches it on the next
/// frame anyway), and put the player's configuration back over a movie's
/// options before `do_power_cycle` lays the movie's on top again. Re-applying
/// the power-on fills straight after the cycle rewrites the values the core
/// has just written (the reset sequence writes no RAM) plus the open-bus
/// latch, which the first opcode fetch overwrites -- what every ROM load has
/// always done after the reset in `Nes::from_rom`. Before v2.9.8 the chip
/// settings were lost in the cycle, and the desktop's Power Cycle re-pushed
/// only the channel mask and gain, so the rest stayed lost until the next ROM
/// load or Settings change.
///
/// The overclock is not here: it lives on [`EmuCore`] (applied at the top of
/// each produced frame), and the load paths set it under the install lock.
fn configure_console(config: &crate::config::Config, nes: &mut Nes) {
    configure_console_with_palette(config, palette_for_config(config), nes);
}

/// [`configure_console`] with the palette already resolved. For a caller that
/// holds the emu lock: [`palette_for_config`] may read a `.pal` file, and a
/// stalled drive or network share would then stall the emulation thread on
/// the lock with it (v2.9.8, found in review). The palette depends on the
/// configuration only, so resolving it before the lock changes nothing else.
fn configure_console_with_palette(
    config: &crate::config::Config,
    palette: Option<[[u8; 3]; 64]>,
    nes: &mut Nes,
) {
    nes.set_apu_channel_mask(config.audio.channel_mask);
    nes.set_apu_channel_gain(config.audio.channel_gain);
    nes.set_apu_filter_model(crate::config::parse_filter_model(
        &config.audio.filter_model,
    ));
    nes.set_epsm_louder(config.audio.epsm_louder);
    nes.set_oam_decay(config.emulation.oam_decay);
    push_ppu_hardware_config(config, nes);
    nes.set_console_model(console_model_for(config));
    nes.set_custom_palette(palette);
    #[cfg(not(target_arch = "wasm32"))]
    nes.hold_devices(crate::emu::held_devices(
        nes,
        &crate::emu::FrameInputs::at_rest(config.input.expansion_device),
    ));
}

/// v2.1.7 P5 — the opt-in PPU hardware-revision and power-on knobs from
/// `[emulation]`, plus the fast dot path selector.
///
/// With every knob at its default the core stays byte-identical: the default
/// revision (`Rp2c02H`) models no corruption, the default power-up palette is
/// all-zero, and RAM powers up zeroed. All configured behaviour is
/// deterministic (seeded or uniform fills). `set_power_on_ram` rewrites work
/// RAM, so this is correct only at power-on; a mid-game Settings change goes
/// through `App::apply_fast_dotloop` or `App::apply_console_model` instead.
fn push_ppu_hardware_config(config: &crate::config::Config, nes: &mut Nes) {
    use rustynes_core::{PaletteInit, PowerOnRam, PpuRevision};
    let revision = if config.emulation.ppu_oamaddr_corruption {
        PpuRevision::Rp2c02G
    } else {
        PpuRevision::Rp2c02H
    };
    let palette = if config.emulation.blargg_power_up_palette {
        PaletteInit::Blargg
    } else {
        PaletteInit::Zeroed
    };
    let ram = if config.emulation.randomize_power_on_ram {
        PowerOnRam::Seeded(config.emulation.power_on_ram_seed)
    } else {
        PowerOnRam::Zeroed
    };
    nes.set_ppu_revision(revision);
    nes.set_power_up_palette(palette);
    nes.set_power_on_ram(ram);
    // v2.2.3 — the specialized PPU fast dot path. Unlike the three knobs above
    // this is a performance selector, not an accuracy model: both paths emit
    // the identical frame (pinned every frame by `fast_dotloop_diff`), so
    // pushing it here is purely about honouring the user's escape hatch.
    // Default on.
    nes.set_fast_dotloop(config.emulation.fast_dotloop);
    // v3.1.0 — the MMC3 IRQ revision override (`auto` leaves the header's).
    // A board, not a timing knob: only mapper 4 acts on it.
    nes.set_mmc3_revision_override(config.emulation.mmc3_irq_revision.to_core());
    // v3.7.4 (MD-3) — the PPU open-bus decay, a hardware option (default the
    // cold 2C02G `ppudecay` reading, 21.46 ms).
    nes.set_open_bus_decay_cycles(rustynes_core::clamp_open_bus_decay_cycles(
        config.emulation.ppu_open_bus_decay_cycles,
    ));
    push_chip_revisions(config, nes);
}

/// v3.8.0 — push the chip-revision options that are safe to change mid-game:
/// the 2A03's unexpected reload DMA (ACC-10) and the MMC5A (AO-12). Both are
/// off by default.
fn push_chip_revisions(config: &crate::config::Config, nes: &mut Nes) {
    use rustynes_core::rustynes_mappers::Mmc5Revision;
    nes.set_dmc_unexpected_reload(config.emulation.dmc_unexpected_reload);
    let mmc5 = if config.emulation.mmc5a {
        Mmc5Revision::Mmc5A
    } else {
        Mmc5Revision::Mmc5
    };
    // Compared first: setting the letterless chip drops a running timer.
    if nes.mmc5_revision() != mmc5 {
        nes.set_mmc5_revision(mmc5);
    }
}

/// v2.9.8 — the `[emulation] famicom_console` choice as a
/// [`rustynes_core::ConsoleModel`] (the NES model by default).
const fn console_model_for(config: &crate::config::Config) -> rustynes_core::ConsoleModel {
    if config.emulation.famicom_console {
        rustynes_core::ConsoleModel::Famicom
    } else {
        rustynes_core::ConsoleModel::Nes
    }
}

/// The custom base palette the configuration selects, or `None` for the
/// built-in one.
///
/// In order: the generated NTSC palette when enabled (v2.1.2 F1.4), else the
/// selected entry of the named bank (v1.5.0 D1), else the legacy `.pal` file
/// (v1.1.0 beta.1; native only, as the browser has no file to read). A `.pal`
/// that fails to load falls back to the built-in palette for this session and
/// says so, but leaves `[graphics] palette_file` as configured: the failure may
/// be transient (an unmounted drive, a dropped share), and clearing and saving
/// the config -- what this did until v2.9.3 -- made it permanent. See
/// `load_pal_file`.
fn palette_for_config(config: &crate::config::Config) -> Option<[[u8; 3]; 64]> {
    if config.graphics.ntsc_palette_enabled {
        let params = config.graphics.ntsc_palette.to_params();
        return Some(rustynes_core::rustynes_ppu::generate_base_palette(&params));
    }
    // v3.7.4 VC-2: a decoder-matrix preset, chosen in the palette selector.
    if let Some(preset) = config
        .graphics
        .palette_preset
        .as_deref()
        .and_then(rustynes_core::rustynes_ppu::DecoderPreset::from_id)
    {
        return Some(rustynes_core::rustynes_ppu::generate_decoder_palette(
            preset,
        ));
    }
    if let Some(base) = config
        .graphics
        .active_palette
        .as_ref()
        .and_then(|name| config.graphics.palettes.palettes.get(name))
        .map(crate::config::CustomPalette::to_base)
    {
        return Some(base);
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        config.graphics.palette_file.as_ref().and_then(|path| {
            crate::config::load_pal_file(path)
                .map_err(|reason| eprintln!("rustynes: {reason}; using the built-in palette"))
                .ok()
        })
    }
    #[cfg(target_arch = "wasm32")]
    {
        None
    }
}

/// The region of the game that runs and what is plugged into its two ports, for the replay
/// window and the input display (v3.8.4): a movie, a state or the game's header may have
/// connected something else than the settings say. No device where no single console runs.
fn region_and_ports(nes: Option<&Nes>) -> (rustynes_core::Region, [Option<InputDevice>; 2]) {
    nes.map_or((rustynes_core::Region::Ntsc, [None, None]), |nes| {
        let ports = [0, 1].map(|port| *nes.expansion_device(port));
        (nes.region(), ports)
    })
}

/// Whether the trigger of the light gun in `ports` is pulled, and whether it is aimed at the
/// picture; the gun of port 1, if both have one.
#[cfg(not(target_arch = "wasm32"))]
fn gun_on(ports: [Option<InputDevice>; 2]) -> (bool, bool) {
    use rustynes_core::DeviceInput;
    let gun = ports
        .iter()
        .find_map(|port| match DeviceInput::capture(port) {
            DeviceInput::Zapper { x, y, trigger } | DeviceInput::VsZapper { x, y, trigger } => {
                Some((trigger, x < 256 && y < 240))
            }
            _ => None,
        });
    gun.unwrap_or_default()
}

/// What the settings call the devices in `ports`; both light guns are "Zapper".
fn on_ports(ports: [Option<InputDevice>; 2]) -> [crate::config::ExpansionDevice; 2] {
    use crate::config::ExpansionDevice as Device;
    ports.map(|port| match port {
        None => Device::None,
        Some(InputDevice::Zapper(_)) => Device::Zapper,
        Some(InputDevice::Vaus(_)) => Device::Vaus,
        Some(InputDevice::PowerPad(_)) => Device::PowerPad,
        Some(InputDevice::SnesMouse(_)) => Device::SnesMouse,
        Some(InputDevice::FamilyKeyboard(_)) => Device::FamilyKeyboard,
        Some(InputDevice::FamilyTrainer(_)) => Device::FamilyTrainer,
        Some(InputDevice::SuborKeyboard(_)) => Device::SuborKeyboard,
        Some(InputDevice::KonamiHyperShot(_)) => Device::KonamiHyperShot,
        Some(InputDevice::BandaiHyperShot(_)) => Device::BandaiHyperShot,
        Some(InputDevice::HoriTrack(_)) => Device::HoriTrack,
        Some(InputDevice::NetworkController(_)) => Device::NetworkController,
    })
}

/// v3.8.4 — what the player of a Vs. System game is told as it opens: that its protection
/// is missing, and that it is played with the light gun, which this program connects by
/// itself where it has one ([`crate::emu::device_for`]). A cabinet of two consoles has none.
pub(crate) fn vs_notice(
    nes: &Nes,
    chosen: crate::config::ExpansionDevice,
    two_consoles: bool,
) -> Option<String> {
    let protection = nes
        .vs_protection_notice()
        .map(|_| crate::t!(StatusVsProtectionMissing).to_owned());
    let gun = nes.wants_vs_zapper().then(|| {
        if two_consoles {
            return crate::t!(StatusVsGunTwoConsoles).to_owned();
        }
        #[cfg(not(target_arch = "wasm32"))]
        if crate::emu::device_for(chosen, nes) == crate::config::ExpansionDevice::Zapper {
            return crate::t!(StatusVsGunConnected).to_owned();
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = chosen;
            crate::t!(StatusVsGunNone).to_owned()
        }
        #[cfg(not(target_arch = "wasm32"))]
        crate::t!(StatusVsGunMissing).to_owned()
    });
    match (protection, gun) {
        (Some(a), Some(b)) => Some(format!("{a} {b}")),
        (a, b) => a.or(b),
    }
}

/// v3.7.4 (IN-3) — the largest WAV a tape load reads: a one-hour 16-bit
/// stereo WAV at 48 kHz is about 690 MB.
#[cfg(not(target_arch = "wasm32"))]
const MAX_TAPE_WAV_BYTES: u64 = 768 << 20;

/// `true` when `bytes` is an NSF music file — classic `NESM\x1A` or the
/// extended chunked `NSFE` container (both play through `Nes::from_nsf`).
fn is_nsf_image(bytes: &[u8]) -> bool {
    bytes.starts_with(b"NESM\x1A") || bytes.starts_with(b"NSFE")
}

/// The console of the image a session starts with: a cartridge, or a music file, which
/// until v3.8.3 only the menu's loader took. (A disk needs its BIOS first.)
fn console_to_start(
    bytes: &[u8],
    sample_rate: u32,
) -> Result<Nes, rustynes_core::rustynes_mappers::RomError> {
    if is_nsf_image(bytes) {
        Nes::from_nsf_with_sample_rate(bytes, sample_rate)
    } else {
        Nes::from_rom_with_sample_rate(bytes, sample_rate)
    }
}

/// Parse the (title, artist, copyright) strings from an NSF file for display in
/// the NSF player panel. Delegates to [`rustynes_core::rustynes_mappers::parse_nsf`],
/// which reads the classic `NESM\x1A` header's 32-byte NUL-terminated fields at
/// `$0E` / `$2E` / `$4E` **and** decodes the extended `NSFE` container's `auth`
/// chunk. Using the shared parser (rather than a fixed-offset read here) keeps
/// this correct for both containers: an `NSFE` file's chunk stream is *not*
/// classic-header-shaped, so a raw `$0E`/`$2E`/`$4E` read would surface arbitrary
/// chunk bytes as text. Returns empty strings when the file fails to parse or a
/// field is absent/truncated (`parse_nsf` already trims each field at its first
/// NUL and defaults missing `auth` strings to empty).
fn nsf_header_strings(bytes: &[u8]) -> (String, String, String) {
    match rustynes_core::rustynes_mappers::parse_nsf(bytes) {
        Ok(nsf) => (
            nsf.song_name.to_string(),
            nsf.artist.to_string(),
            nsf.copyright.to_string(),
        ),
        Err(_) => (String::new(), String::new(), String::new()),
    }
}

/// CRC-32 (IEEE) over a byte slice (PNG chunk CRC). Used by [`encode_png_rgba`].
#[cfg(not(target_arch = "wasm32"))]
fn png_crc32(bytes: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Adler-32 (zlib stream check) over a byte slice. Used by [`encode_png_rgba`].
#[cfg(not(target_arch = "wasm32"))]
fn png_adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b): (u32, u32) = (1, 0);
    for &byte in bytes {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

/// Append a length-prefixed, CRC'd PNG chunk to `out`.
#[cfg(not(target_arch = "wasm32"))]
fn png_write_chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
    let len = u32::try_from(data.len()).unwrap_or(u32::MAX);
    out.extend_from_slice(&len.to_be_bytes());
    let start = out.len();
    out.extend_from_slice(&kind);
    out.extend_from_slice(data);
    let crc = png_crc32(&out[start..]);
    out.extend_from_slice(&crc.to_be_bytes());
}

/// v1.0.0 — minimal self-contained PNG encoder for an RGBA8 framebuffer (used
/// by the Take Screenshot menu action). Emits a valid 8-bit truecolor-alpha PNG
/// using zlib STORED (uncompressed) blocks, so it needs no compression crate —
/// the 256x240 NES frame is ~245 KiB, a fine size for a screenshot. Native-only
/// (wasm has no filesystem to write to).
#[cfg(not(target_arch = "wasm32"))]
fn encode_png_rgba(rgba: &[u8], width: u32, height: u32) -> std::io::Result<Vec<u8>> {
    use std::io::{Error, ErrorKind};

    let (w, h) = (width as usize, height as usize);
    if rgba.len() < w * h * 4 {
        return Err(Error::new(ErrorKind::InvalidInput, "framebuffer too small"));
    }

    // Raw image data: one filter byte (0 = None) per scanline + the RGBA row.
    let mut raw = Vec::with_capacity(h * (1 + w * 4));
    for y in 0..h {
        raw.push(0u8);
        let row = &rgba[y * w * 4..(y + 1) * w * 4];
        raw.extend_from_slice(row);
    }

    // zlib wrapper around STORED deflate blocks.
    let mut zlib = Vec::with_capacity(raw.len() + raw.len() / 65535 + 16);
    zlib.extend_from_slice(&[0x78, 0x01]); // zlib header (CM=8, no preset dict).
    let mut idx = 0usize;
    while idx < raw.len() {
        let chunk = (raw.len() - idx).min(0xFFFF);
        let last = idx + chunk >= raw.len();
        zlib.push(u8::from(last)); // BFINAL bit, BTYPE=00 (stored).
        let len = u16::try_from(chunk).unwrap_or(u16::MAX);
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(&raw[idx..idx + chunk]);
        idx += chunk;
    }
    if raw.is_empty() {
        // Degenerate: emit a single empty final stored block.
        zlib.extend_from_slice(&[0x01, 0x00, 0x00, 0xFF, 0xFF]);
    }
    zlib.extend_from_slice(&png_adler32(&raw).to_be_bytes());

    let mut out = Vec::with_capacity(zlib.len() + 64);
    out.extend_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);

    // IHDR: width, height, bit depth 8, color type 6 (RGBA), no interlace.
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    png_write_chunk(&mut out, *b"IHDR", &ihdr);
    png_write_chunk(&mut out, *b"IDAT", &zlib);
    png_write_chunk(&mut out, *b"IEND", &[]);
    Ok(out)
}

/// Native-only precise-pacing spin margin. When the next frame is within
/// this window we busy-spin (`std::hint::spin_loop`) to the exact target
/// `Instant` instead of sleeping. Sleeping covers everything before the
/// margin (cheap, no battery burn); the spin removes the OS-timer /
/// event-loop wake jitter from the last stretch so frame *production* lands
/// on a precise cadence.
///
/// 2 ms comfortably covers the `thread::sleep` slop on a tuned Linux timer
/// plus the coarser `ControlFlow::WaitUntil` / `calloop`-poll wake latency
/// on X11/Wayland (winit's own docs note `WaitUntil` wakes are a lower
/// bound, not precise — see the module-level `Frame pacing` doc). Spinning
/// ~2 ms out of every 16.6 ms frame costs ~12% of one core, still cheap.
///
/// v1.3.x: bumped 1.5 ms -> 2 ms and paired with [`SLEEP_CHUNK`]-capped
/// sleeps (see [`App::block_until_native`]). On a *loaded* or un-tuned host
/// a single `thread::sleep` can overshoot its requested duration by several
/// ms; with the old single-shot `sleep(remaining - margin)` that overshoot
/// could blow straight past `target`, so the precise spin never engaged and
/// the frame was produced late — the residual stutter. Capping each sleep
/// and re-measuring keeps the wait converging on the target even when an
/// individual sleep oversleeps.
#[cfg(not(target_arch = "wasm32"))]
const SPIN_MARGIN: Duration = Duration::from_millis(2);

/// Native-only: maximum length of any single `thread::sleep` inside the
/// sleep-then-spin pacer. Capping the nap (rather than sleeping the whole
/// `remaining - SPIN_MARGIN` in one shot) bounds how far a single OS
/// oversleep can overshoot before [`App::block_until_native`] re-measures
/// `now` and re-decides. 2 ms keeps the loop responsive near the deadline
/// while staying coarse enough that the sleep count per frame is tiny
/// (≈ 7 naps across a 14.6 ms pre-spin window) — negligible overhead.
#[cfg(not(target_arch = "wasm32"))]
const SLEEP_CHUNK: Duration = Duration::from_millis(2);

/// v3.8.2 — why RA hardcore cannot start in the running game
/// (`App::ra_hardcore_must_wait`), in the words for each way of asking.
#[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
struct HardcoreWait {
    /// To a player who ticks the box: what to do first.
    refusal: &'static str,
    /// To one who logs in or power-cycles: the game goes on casual, and until when.
    goes_on: &'static str,
}

/// v2.8.0 Phase 2 — the resolved frame-pacing regime (the canonical
/// display-sync matrix; see `[graphics] pacing_mode` in `config.rs`).
/// Native-only: the wasm rAF loop has its own pacing.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActivePacing {
    /// Wall-clock pacer + configured present mode (Mailbox default) — the
    /// pre-v2.8.0 behavior; right for high-refresh fixed panels.
    Wallclock,
    /// Fifo vsync is the clock: exactly one emulated frame per display
    /// refresh (speed bent <= the skew gate; audio DRC absorbs it). Zero
    /// judder on fixed panels whose refresh matches the console rate.
    Display,
    /// VRR (G-Sync/FreeSync): Fifo + the wall-clock pacer at the exact
    /// console rate; the display follows the emulator's presents.
    Vrr,
}

/// v2.3.3 — everything display-synchronised pacing needs to decide *when* to
/// produce a frame.
///
/// Grouped rather than left as nine loose `App` fields because they are one
/// concern with one lifetime: they are all (re)initialised together whenever
/// `resolve_pacing` runs, and reading any one of them in isolation is
/// meaningless.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug)]
struct DisplaySync {
    /// The refresh in Hz as reported by the compositor
    /// ([`crate::presentation_clock`]), once enough consistent reports have
    /// arrived. Used only when the windowing API declares nothing; a declared
    /// refresh always wins, since it is exact.
    measured_hz: Option<f64>,
    /// Display refreshes per emulated frame. `1` is the pre-v2.3.3 behaviour;
    /// `2` is a 120 Hz panel showing 60 Hz content. Meaningless unless the
    /// active regime is [`ActivePacing::Display`].
    divisor: u32,
    /// Refreshes seen since the last emulated frame was produced.
    refreshes_since_produce: u32,
    /// Presents since pacing was last resolved, gating the sustained-miss
    /// health check past the startup transient.
    presents_since_resolve: u32,
    /// The frame schedule, owned by the WINIT thread.
    ///
    /// Deliberately not `EmuCore::next_frame_time`: this is consulted on every
    /// refresh (120+/s on a high-refresh panel), and reading it through the
    /// emulator mutex put the winit thread in contention with the producer for
    /// the first time — measured at 36 ms `cost` p95 and a console running at
    /// 35 Hz. Keeping it thread-local makes the hot path lock-free.
    next_frame: Option<Instant>,
    /// Cached console frame period, refreshed whenever pacing is resolved.
    /// Safe to cache because a non-1.0 emulation speed forces the wall-clock
    /// regime, so under display-sync this is always the region's base period.
    period: Duration,
}

#[cfg(not(target_arch = "wasm32"))]
impl Default for DisplaySync {
    fn default() -> Self {
        Self {
            measured_hz: None,
            divisor: 1,
            refreshes_since_produce: 0,
            presents_since_resolve: 0,
            next_frame: None,
            // NTSC base period; replaced on the first `resolve_pacing`.
            period: Duration::from_nanos(16_639_267),
        }
    }
}

/// v2.3.3 — name the origin of the refresh figure `resolve_pacing` used, for
/// the perf-log header.
///
/// `declared` is the windowing API (exact, always preferred); `presentation`
/// is the Wayland compositor's own report via [`crate::presentation_clock`];
/// `none` means pacing had no refresh to work with and stayed on the
/// wall-clock pacer. Two captures with the same refresh but different sources
/// are not the same experiment, which the header could not previously express.
#[cfg(not(target_arch = "wasm32"))]
const fn refresh_source_label(declared: Option<f64>, measured: Option<f64>) -> &'static str {
    match (declared, measured) {
        (Some(_), _) => "declared",
        (None, Some(_)) => "presentation",
        (None, None) => "none",
    }
}

/// v2.8.0 Phase 2 — how far the display refresh may deviate from the ROM's
/// nominal rate for display-sync to engage (0.5%: 60.0988 Hz content on a
/// 59.95-60.10 Hz panel run -0.25%..+0.0% — invisible; the audio DRC band
/// is ±0.5% so it absorbs the difference with margin).
#[cfg(not(target_arch = "wasm32"))]
const DISPLAY_SYNC_MAX_SKEW: f64 = 0.005;

/// v2.8.0 Phase 2 — display-sync occlusion watchdog: when `RedrawRequested`
/// stops arriving for this long (minimized / fully occluded window on a
/// frame-callback-throttled compositor), `about_to_wait` produces due
/// frames wall-clock so emulation + audio + netplay keep running.
#[cfg(not(target_arch = "wasm32"))]
const DISPLAY_SYNC_WATCHDOG: Duration = Duration::from_millis(25);

/// v2.3.3 — how many frames of schedule debt display-sync will carry before
/// declaring the schedule stale and snapping it to `now`. Past this the gap is
/// an occlusion / pause / hibernate rather than lateness, and sprinting to
/// close it would fast-forward the game.
#[cfg(not(target_arch = "wasm32"))]
const MAX_DISPLAY_CATCHUP: u32 = 4;

/// v2.3.3 — presents that must elapse after a pacing change before the
/// sustained-miss health check is allowed to judge the regime. At 120 Hz this
/// is ~5 s, which clears window mapping, shader compilation and the GPU clock
/// ramp. The check is sticky for the session, so judging early is expensive.
#[cfg(not(target_arch = "wasm32"))]
const HEALTH_CHECK_GRACE: u32 = 600;

/// v2.3.3 — relative console-rate error at which display-sync gives up and
/// hands back to the wall-clock pacer.
///
/// Set well above the 0.5% audio-DRC band this regime targets, because it is a
/// structural safety net rather than a tuning knob: `display_produce_due` takes
/// its rate from the wall clock, so the only way to breach this is a genuine
/// defect. A tight value here would re-create the sticky false-positive the
/// present-jitter test caused.
#[cfg(not(target_arch = "wasm32"))]
const DISPLAY_SYNC_RATE_FALLBACK: f32 = 0.02;

/// v2.7.3 (SEC-05) — an A/V recording finalising off the winit thread.
#[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
struct AvFinalize {
    /// The `AvRecorder::stop` running on its own thread.
    handle: std::thread::JoinHandle<Result<crate::av_record::Saved, crate::av_record::AvError>>,
    /// Frames recorded, for the completion message.
    frames: u64,
    /// The write that failed and ended it early, if one did.
    broke_off: Option<String>,
}

/// Application state. Constructed in `resumed()` (per winit 0.30 idiom),
/// torn down on exit.
// The app legitimately tracks several independent boolean modes (exit
// request, mouse button, display-sync fallback, run-ahead throttle, ...);
// packing them into bitflags would obscure, not clarify.
#[allow(clippy::struct_excessive_bools)]
pub struct App {
    rom_bytes: Vec<u8>,
    /// v2.9.9 (NF-23) — the command-line ROM's path, so the startup load
    /// resolves the per-game overlay (`<rom>.json` beside the ROM) with it, as
    /// the menu load does and as its own header stage already did.
    ///
    /// v3.7.2 — `None` for a bare launch ([`App::new_without_rom`]). This is
    /// the one record of whether the session STARTED with a ROM; see
    /// `StartupRom` for why nothing may re-derive that from `rom_bytes`.
    #[cfg(not(target_arch = "wasm32"))]
    startup_rom_path: Option<PathBuf>,
    rom_label: String,
    /// v3.5.0 (`FE-04`) — the Multi-Disk bundle the loaded image came from, if
    /// any: its side names label the FDS menu, its slots fill Emulation →
    /// Multicart. Cleared by every load that is not a bundle.
    #[cfg(not(target_arch = "wasm32"))]
    bundle: Option<crate::bundle::LoadedBundle>,
    /// v2.8.0 Phase 5 — the emulation core: ALL per-frame produce state
    /// (the `Nes`, movie, run-ahead, perf, presented framebuffer, pacing
    /// deadlines, …) extracted from `App` into `emu.rs`. `App` keeps the
    /// platform-resident surface (window/gfx, cpal stream, input devices,
    /// config, dialogs) and drives the core from the pacer.
    ///
    /// Increment 2b: shared `Arc<Mutex<_>>` handle ([`crate::emu::EmuHandle`]).
    /// ⚠️ Non-reentrant — see the handle's docs for the guard-scoping rules;
    /// no guard may span a call into another helper that locks.
    emu: crate::emu::EmuHandle,
    /// v2.8.0 Phase 5 — render-path staging copy of the presented
    /// framebuffer, so the common (debugger-hidden) render never holds the
    /// emu lock across the GPU encode + present (Fifo vsync would block the
    /// emulation thread). Reused; never shrinks below one frame.
    present_staging: Vec<u8>,
    /// v1.1.0 beta.1 (T-110-A1) — render-path staging copy of the PPU
    /// palette-index framebuffer (256x240 u16), snapshotted under the same brief
    /// lock as `present_staging` but only while the true composite `NES_NTSC`
    /// filter is active (empty otherwise = zero cost). Paired with
    /// `present_phase`.
    present_index_staging: Vec<u16>,
    /// v1.1.0 beta.1 (T-110-A1) — the per-frame NTSC colour phase (0..=2) that
    /// goes with `present_index_staging`.
    present_phase: u8,
    /// v2.1.2 F2.1 — the composed Vs. `DualSystem` two-screen image (main + sub
    /// arranged side-by-side / stacked), filled under the present lock and blitted
    /// via `Gfx::render_dual`. Empty unless a cabinet is loaded. v2.9.7
    /// "Tandem" — on the wasm-winit build too.
    present_dual: Vec<u8>,
    /// v2.1.2 F2.1 — cached "a Vs. `DualSystem` cabinet is loaded" flag, set at
    /// load / cleared at close, so the per-redraw present path can branch without
    /// taking the emu lock just to check.
    dual_mode: bool,
    gfx: Option<Gfx>,
    /// v1.2.0 beta.2 (Workstream C3) — the active HD-pack compositor, `Some`
    /// only while a pack is loaded for the current ROM. `None` (the default,
    /// and the only state when no pack is configured) means the present path is
    /// byte-identical to the stock build.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    hd_compositor: Option<crate::hdpack::HdCompositor>,
    /// v3.8.2 (S3.9) — which of the captured inputs its picture shows.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    hd_shown: HdShown,
    /// v1.7.0 "Forge" G5 — the active HD-Pack BUILDER recorder, `Some` only
    /// while the user is recording a starter pack. It observes the same per-frame
    /// tile-source + CHR snapshot the compositor consumes (output-only); `None`
    /// (the default) leaves the present path byte-identical to stock.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    hd_pack_builder: Option<crate::hdpack_builder::HdPackBuilder>,
    /// v1.2.0 C3 — scratch staging for the PPU per-pixel HD tile-source
    /// telemetry, copied under the emu lock alongside the framebuffer.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    present_hd_tiles: Vec<rustynes_core::rustynes_ppu::HdTileSource>,
    /// v1.2.0 C3 — snapshot of the 8 KiB PPU pattern space (`$0000..$2000`),
    /// copied under the emu lock so the CPU-heavy HD composite (upscale +
    /// tile-hash + blit) runs *after* the lock is dropped, honouring the
    /// frontend's "never hold the emu lock during heavy work" discipline.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    present_chr_snapshot: HdTileData,
    /// v1.8.9 — the frame's BG scroll `(x, y)` captured under the emu lock, used
    /// to offset parallax HD-pack `<background>` layers in the unlocked composite.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    present_bg_scroll: (i32, i32),
    /// v1.3.0 E1 — per-frame snapshot of the watched memory addresses
    /// referenced by the HD-pack's `<condition>` declarations (Mesen's
    /// `WatchedAddressValues`). Captured under the emu lock at produce time and
    /// read by the compositor after the lock drops, mirroring the CHR snapshot.
    /// Empty when the loaded pack uses no memory conditions.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    present_watched_mem: crate::hdpack::WatchedMemory,
    /// Native audio output (cpal). wasm32 uses the Web Audio path in
    /// `wasm.rs` instead, so this field is native-only.
    #[cfg(not(target_arch = "wasm32"))]
    audio: Option<AudioOutput>,
    input: InputState,
    config: Config,
    /// v3.7.2 — where [`Self::save_config`] persists `config`: the user's
    /// config file in production (`Config::default_path()`), `None` (never
    /// persist) for an `App` built by a unit test.
    ///
    /// Every native settings write in this file goes through `save_config`,
    /// never `Config::save` (which always targets the user's real file), so
    /// a test that builds an `App` and loads a ROM (whose Recent-ROMs update
    /// saves) cannot overwrite the developer's `~/.config/rustynes/config.toml`.
    /// `Config::save` also panics under `cfg(test)`.
    #[cfg(not(target_arch = "wasm32"))]
    config_path: Option<PathBuf>,
    #[cfg(not(target_arch = "wasm32"))]
    data_dir: Option<PathBuf>,
    /// v2.7.3 (frontend audit SEC-05) — an A/V recording being finalised on a
    /// background thread: ffmpeg muxing, which takes seconds to minutes for a
    /// long take and used to run on this (the winit) thread, freezing the
    /// window. Polled by [`Self::poll_av_finalize`]; joined on exit so the
    /// recording still completes.
    #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
    av_finalize: Vec<AvFinalize>,
    /// v3.8.3 — a recorder was handed to the core, and may have ended by itself.
    #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
    av_armed: bool,
    /// v1.5.0 "Lens" Workstream I1 — a **persistent** system clipboard handle
    /// for File -> Copy Screenshot to Clipboard. On X11 / Wayland the clipboard
    /// content is *owned by the live process*: the previous code created a
    /// throwaway `arboard::Clipboard`, called `set_image`, and dropped it
    /// immediately — so on Linux the image vanished the instant the function
    /// returned (the toast still claimed success). Holding the `Clipboard`
    /// instance for the whole session keeps the app available to serve paste
    /// requests, so the copied image actually reaches other applications.
    /// Lazily created on first use (a missing clipboard subsystem is reported,
    /// not fatal). Native-only.
    #[cfg(not(target_arch = "wasm32"))]
    clipboard: Option<arboard::Clipboard>,
    /// Sprint 5-3 debugger overlay (lazily constructed alongside `Gfx`).
    debugger: Option<DebuggerOverlay>,
    /// v2.3.0 "Datum II" — the true multi-viewport tool-window manager: one real OS
    /// window (with its own egui stack + wgpu surface) per detached panel. Empty
    /// until the user detaches a panel; reconciled against
    /// [`DebuggerOverlay::detached_panels`] each event-loop iteration. Native-only
    /// (wasm keeps tool panels docked).
    #[cfg(not(target_arch = "wasm32"))]
    detached: crate::detached::DetachedManager,
    /// v1.1.0 beta.3 (Workstream E) — the Lua scripting engine (native, behind
    /// the `scripting` feature). `None` until a script is loaded. Lives on the
    /// winit thread (mlua is `!Send`); pumped once per redraw under the emu lock.
    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
    script: Option<rustynes_script::ScriptEngine>,
    /// Overlay draw commands the script issued this frame, rendered through the
    /// egui pass and refreshed on each pump.
    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
    script_draws: Vec<rustynes_script::DrawCmd>,
    /// v3.8.3 — what the script painted with `emu:setScreenBuffer` in this redraw's
    /// pump: shown in place of the frame, which was copied before the script ran.
    script_screen: Option<Vec<u8>>,
    /// The `TasEditor` revision (or `None` for no editor) the last pushed
    /// `TasSnapshot` was built from. Lets `pump_scripts` skip the per-frame
    /// rebuild-and-clone of the whole editor when its state is unchanged — an
    /// idle `TAStudio` costs no allocation each frame (the engine keeps the
    /// prior snapshot). Reset when the editor's revision moves or it opens/closes.
    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
    tas_snapshot_revision: Option<u64>,
    /// How many scripts were loaded: the number of the one that runs.
    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
    script_no: u32,
    /// The editor of a test, which has no window and so no debugger to hold one.
    #[cfg(all(test, not(target_arch = "wasm32")))]
    editor_in_test: Option<crate::tastudio::TasEditor>,
    /// v1.7.0 "Forge" Workstream E1 — the host-mediated IPC bridge that OWNS the
    /// `comm.*` TCP / HTTP / WebSocket / memory-mapped-file connections. `None`
    /// until a script is loaded. The Lua sandbox never sees a socket: the engine
    /// queues marshalled `CommCmd`s (gated like `emu.write`), this host does the
    /// I/O off the emu lock, and feeds `CommResult`s back. See ADR 0016.
    #[cfg(all(feature = "script-ipc", not(target_arch = "wasm32")))]
    script_host: Option<crate::script_host::ScriptHost>,
    /// v1.2.0 Workstream F4 — the EXPERIMENTAL wasm Lua engine (piccolo, behind
    /// the `script-wasm` feature). Same shape as the native `script` field but
    /// over the `rustynes_script_wasm` (piccolo) backend; loaded from the
    /// browser via the `wasm_load_script` bridge. See ADR 0012.
    #[cfg(all(feature = "script-wasm", target_arch = "wasm32"))]
    script_wasm: Option<rustynes_script_wasm::ScriptEngine>,
    /// Overlay draw commands the wasm script issued this frame (egui pass).
    #[cfg(all(feature = "script-wasm", target_arch = "wasm32"))]
    script_draws_wasm: Vec<rustynes_script_wasm::DrawCmd>,
    /// v1.0.0 — the always-on desktop UX shell state (menu/status-bar
    /// visibility, settings tab, status toast, mirrored pause/fullscreen
    /// flags). The shell UI itself is built inside the debugger overlay's
    /// single egui pass each frame; this holds its persistent state.
    ui: crate::ui_shell::UiShell,
    /// v1.0.0 — the active save-state slot (0-7) selected from the File menu.
    /// `Save State` / `Load State` use this slot; the per-slot menu items
    /// (`Save to Slot` / `Load from Slot`) target an explicit slot instead.
    active_save_slot: u8,
    /// v1.0.0 — emulation-speed factor (transient, NOT persisted; always
    /// launches at 1.0). Mirrors `EmuCore::speed` (written through
    /// [`Self::set_speed`], which also centers the audio DRC band on the
    /// factor and re-resolves pacing). Read by the status bar / Speed menu.
    speed: f32,
    /// v1.0.0 — the Save-States manager window (thumbnail grid). Native-only
    /// (the slot files live on the filesystem). Surfaces the core's existing
    /// per-slot thumbnails; routes Save / Load through the existing handlers.
    #[cfg(not(target_arch = "wasm32"))]
    save_states_ui: crate::save_states_ui::SaveStatesUi,
    /// v1.8.9 — the desktop on-screen virtual pad (clickable controller for
    /// player 1). Native-only; its held mask folds into `frame_inputs`.
    #[cfg(not(target_arch = "wasm32"))]
    virtual_pad: crate::virtual_pad::VirtualPad,
    /// v1.0.0 — cached previous value of `config.ui.pixel_aspect_correction`,
    /// so a change made in the menu / settings window is detected after the
    /// egui pass and pushed into the gfx letterbox (mirrors the NTSC live-apply
    /// pattern).
    prev_par_correction: bool,
    /// gilrs runtime for gamepad polling. `None` if gilrs fails to
    /// initialize (e.g. no input subsystem available); the emulator
    /// falls back to keyboard-only. Native-only — wasm32 uses
    /// browser gamepad/keyboard events.
    #[cfg(not(target_arch = "wasm32"))]
    gamepad: Option<gilrs::Gilrs>,
    /// wasm32 — proxy for delivering async `Gfx` + ROM bytes back
    /// into the event loop. `None` on native.
    #[cfg(target_arch = "wasm32")]
    proxy: Option<winit::event_loop::EventLoopProxy<AppEvent>>,
    /// The program ends. Set by [`Self::about_to_quit`] once nothing is lost by it.
    should_exit: bool,
    /// v3.8.3 — the player asked to quit (Esc, the menu, window close).
    #[cfg(not(target_arch = "wasm32"))]
    quit_asked: bool,
    /// v3.8.3 — [`Self::shut_down`] has run.
    #[cfg(not(target_arch = "wasm32"))]
    is_shut_down: bool,
    /// v3.8.3 — what waits for the answer in [`crate::ui_shell::UiShell::leave`].
    #[cfg(not(target_arch = "wasm32"))]
    leaving: Option<leave_ops::Leave>,
    /// v3.8.3 — the player has said to go without saving.
    #[cfg(not(target_arch = "wasm32"))]
    let_go: Option<leave_ops::LetGo>,
    /// v3.8.3 — a finished movie that could not be written.
    #[cfg(not(target_arch = "wasm32"))]
    kept_movies: Vec<rustynes_core::Movie>,
    /// v3.8.3 — the hash of the `TAStudio` project last written or opened.
    #[cfg(not(target_arch = "wasm32"))]
    project_in_file: Option<[u8; 32]>,
    /// `true` when emulation was auto-paused because the window lost focus
    /// (the `[ui] pause_on_focus_loss` `QoL`). Only an auto-pause is
    /// auto-resumed on regaining focus — a manual user pause is left alone.
    auto_paused: bool,
    /// v3.8.3 — the game was paused when a netplay session was asked for, and no session
    /// has begun yet.
    #[cfg(not(target_arch = "wasm32"))]
    paused_before_netplay: bool,
    /// v2.8.0 Phase 2 — the resolved pacing regime (config `pacing_mode` ×
    /// measured/declared display refresh × ROM region). Native-only.
    #[cfg(not(target_arch = "wasm32"))]
    active_pacing: ActivePacing,
    /// Sticky display-sync fallback: set when display-sync sustained missed
    /// presents (or was requested with an out-of-band refresh), so the
    /// session stays on the wall-clock pacer until the user re-applies.
    #[cfg(not(target_arch = "wasm32"))]
    display_fallback: bool,
    /// Timestamp of the last `RedrawRequested` seen while display-synced —
    /// the occlusion-watchdog input.
    #[cfg(not(target_arch = "wasm32"))]
    last_redraw: Option<Instant>,
    /// Presents since the last display-sync health check (the sustained-
    /// miss fallback test runs every 60 presents, not every frame).
    #[cfg(not(target_arch = "wasm32"))]
    presents_since_check: u32,
    /// v2.3.3 — display-synchronised pacing state (refresh calibration,
    /// divisor, and the winit-thread-owned frame schedule).
    #[cfg(not(target_arch = "wasm32"))]
    dsync: DisplaySync,
    /// v2.3.3 — the compositor-reported refresh source, where one exists.
    ///
    /// Present only on Wayland with `wp_presentation`; `None` everywhere else,
    /// including X11, Windows and macOS, whose windowing APIs answer the
    /// refresh question directly and never reach this path. See
    /// [`crate::presentation_clock`].
    #[cfg(not(target_arch = "wasm32"))]
    presentation_clock: Option<crate::presentation_clock::PresentationClock>,
    /// v2.3.3 — where `resolve_pacing` got its refresh figure, for the perf-log
    /// header. A capture that cannot say which source it used cannot be
    /// compared against one that used a different one.
    #[cfg(not(target_arch = "wasm32"))]
    refresh_source: &'static str,
    /// v2.3.3 — render-loop cost (winit thread). See [`crate::perf::RenderPerf`].
    #[cfg(not(target_arch = "wasm32"))]
    render_perf: crate::perf::RenderPerf,
    /// v2.3.3 — the spare half of the per-frame trace's double buffer.
    ///
    /// Swapped with `PerfStats`'s recording buffer each produced frame so both
    /// allocations are recycled and the steady state allocates nothing —
    /// recording happens under the emulator mutex, where a `Vec` growth would
    /// perturb the very intervals being traced. Stays empty when the trace is
    /// off. See `PerfStats::swap_trace`.
    ///
    /// Native-gated to match `render_perf` above — the trace is native-only
    /// (it writes files), and the wasm `App` initializer does not construct
    /// either field.
    #[cfg(not(target_arch = "wasm32"))]
    trace_scratch: Vec<crate::perf::FrameEvent>,
    /// v2.8.0 — opt-in interval CSV performance logger, driven by the Perf
    /// panel's "Logging" checkbox (default OFF). Writes under `perf-logs/`.
    #[cfg(not(target_arch = "wasm32"))]
    perf_logger: crate::perf_log::PerfLogger,
    /// v2.8.0 Phase 5 increment 3 — the dedicated emulation thread. Spawned
    /// once `Gfx` + audio are ready; idles until a ROM loads; owns
    /// single-player frame production (the winit thread only presents +
    /// services UI). `None` until spawned. Native-only + `emu-thread`.
    #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
    emu_thread: Option<crate::emu_thread::EmuThread>,
    /// v1.5.0 "Lens" Workstream H1 — lock-free triple-buffer framebuffer
    /// handoff. The emu thread publishes each produced frame into it; the
    /// winit present path takes the freshest frame without ever blocking on
    /// the emu mutex (`docs/frontend.md` "Lock discipline at present").
    /// Shared with the emu thread on `spawn`. Native-only + `emu-thread`.
    #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
    present_buffer: std::sync::Arc<crate::present_buffer::PresentBuffer>,
    /// v3.8.0 (`T-GHOST-RACE`) — see `app/race_ops.rs`.
    #[cfg(not(target_arch = "wasm32"))]
    race_ui: race_ops::RaceUi,
    /// v2.8.0 Phase 5 increment 3 — the `EventLoopProxy` the emu thread uses
    /// to deliver [`AppEvent::EmuFrame`], a racing worker
    /// [`AppEvent::RaceJobDone`], and a file chooser [`AppEvent::FileWorkDone`]. Captured by `run` before `run_app`.
    /// Native-only (wasm uses its own `proxy`).
    #[cfg(not(target_arch = "wasm32"))]
    event_proxy: Option<winit::event_loop::EventLoopProxy<AppEvent>>,
    /// v2.3.0 — netplay (rollback netcode) state machine. Native-only: it
    /// drives a `std::net::UdpSocket` (absent on wasm32). When active it
    /// REPLACES the single-player `run_frame` in `produce_one_frame`; when
    /// idle the produce path is byte-for-byte the single-player path.
    /// Mutually exclusive with movie record/playback (guarded at the start
    /// gestures + the produce hook).
    #[cfg(not(target_arch = "wasm32"))]
    netplay: crate::netplay_ui::NetplayUi,
    /// v2.7.0 — browser (WebRTC) netplay driver + lobby. wasm-only: a browser
    /// cannot open a UDP socket, so this drives the same `RollbackSession` core
    /// over a `WebRtcTransport` brokered through a WebSocket signaling server.
    /// `None` until a ROM is loaded (the session needs the ROM hash). When
    /// active it REPLACES the single-player `run_frame` in the wasm produce
    /// path, exactly as the native `netplay` field does natively.
    #[cfg(target_arch = "wasm32")]
    browser_netplay: Option<crate::wasm_netplay::BrowserNetplay>,
    /// v3.8.4 — whether the last tick of it ran a frame.
    #[cfg(target_arch = "wasm32")]
    browser_netplay_ran: bool,
    /// v3.8.4 — whether the player has been told that it waits for another player.
    #[cfg(target_arch = "wasm32")]
    browser_netplay_waits: bool,
    /// v3.8.0 — a browser netplay session has run on this console and its
    /// cartridge has a save, so the RAM is the session's and nothing saves. Only
    /// installing a console (`Self::install_nes_wasm`) or closing the game clears
    /// it: not a second session, and not a Leave whose reload does not arrive.
    #[cfg(target_arch = "wasm32")]
    netplay_holds_save: bool,
    /// v3.8.0 — how long the session connecting now has waited for the browser to
    /// store the player's save.
    #[cfg(target_arch = "wasm32")]
    netplay_save_wait: crate::web_battery::SaveWait,
    /// v2.7.0 — the wasm netplay lobby UI state (signaling URL / room / players
    /// / pending connect-or-leave request). wasm-only.
    #[cfg(target_arch = "wasm32")]
    wasm_lobby: crate::wasm_lobby::WasmLobbyState,
    /// v2.1.0 — last cursor position in physical window pixels, used to derive
    /// the Zapper aim point / Vaus paddle position. `None` until the first
    /// `CursorMoved`. Native-only input source (mouse).
    #[cfg(not(target_arch = "wasm32"))]
    cursor_pos: Option<(f64, f64)>,
    /// v2.1.0 — current window inner size in physical pixels (tracked from
    /// `Resized`), needed to scale `cursor_pos` into the 256x240 NES screen.
    #[cfg(not(target_arch = "wasm32"))]
    window_size: (u32, u32),
    /// v2.1.0 — whether the left mouse button is currently held (Zapper
    /// trigger / Vaus fire). Native-only.
    #[cfg(not(target_arch = "wasm32"))]
    mouse_pressed: bool,
    /// v1.2.0 Workstream D — whether the RIGHT mouse button is held (SNES mouse
    /// right button). Native-only.
    #[cfg(not(target_arch = "wasm32"))]
    mouse_right_pressed: bool,
    /// v1.2.0 Workstream D — accumulated raw mouse motion since the last frame
    /// latch (`MouseMotion` deltas), consumed + reset by [`Self::frame_inputs`]
    /// when the SNES mouse is the active device. Native-only.
    #[cfg(not(target_arch = "wasm32"))]
    mouse_motion_accum: (f64, f64),
    /// v1.2.0 Workstream D — live Family BASIC keyboard matrix bitmap (one byte
    /// per row), driven by host key events via [`crate::input::family_keyboard_index`].
    /// Native-only.
    #[cfg(not(target_arch = "wasm32"))]
    family_keyboard: [u8; 9],
    /// v2.2.0 — the uploaded Famicom Disk System BIOS (`disksys.rom`) bytes
    /// (wasm32). The browser build has no filesystem prompt, so the user
    /// uploads the BIOS via a `<input type="file">` and it is stashed here for
    /// the FDS disk-load path. `None` until uploaded. wasm-only.
    #[cfg(target_arch = "wasm32")]
    fds_bios_bytes: Option<Vec<u8>>,
    /// v3.8.3 — a disk chosen in the browser before its BIOS, and its name.
    #[cfg(target_arch = "wasm32")]
    disk_without_bios: Option<(Vec<u8>, String)>,
    /// v3.7.5 — the EPSM rhythm ROM uploaded in the browser (wasm32), which has
    /// no file path to keep in the configuration.
    #[cfg(target_arch = "wasm32")]
    rhythm_rom_upload: Option<Vec<u8>>,
    /// v2.7.0 — `RetroAchievements` session. `Some` whenever the
    /// `retroachievements` feature is built (so the login dialog always works;
    /// the `[retroachievements] enabled` flag only gates the startup auto-login,
    /// v2.7.1). Native-only (it links the vendored rcheevos C library). The
    /// per-frame produce hook drives `do_frame`/`idle` (idle + cheap when no
    /// user is logged in), and the hardcore-gating predicate refuses save-state
    /// load / rewind / cheats / RAM-watch.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    ra: Option<rustynes_ra::RaSession>,
    /// v3.8.2 — hardcore has ended and the player's Game Genie codes are still to be
    /// given back ([`Self::give_back_genie_codes`]).
    genie_codes_due: bool,
    /// v1.5.0 "Lens" Workstream G — EXPERIMENTAL casual-only browser
    /// `RetroAchievements` session (ADR 0015). wasm-only + behind the
    /// default-OFF `browser-cheevos` feature. Structurally casual-only (no
    /// hardcore API at any layer); the per-frame drive + UI caveat live here.
    /// `None` until the side module initializes (see `wasm_cheevos`).
    #[cfg(all(target_arch = "wasm32", feature = "browser-cheevos"))]
    browser_ra: Option<crate::wasm_cheevos::BrowserRaSession>,
}

/// Frames to hold a Vs. System coin-insert latch (~50 ms at 60 fps).
const VS_COIN_HOLD_FRAMES: u8 = 3;

/// Resolve the effective Vs. System DIP-switch byte from the config and an
/// optional per-game database entry (v2.7.0).
///
/// Precedence: **explicit config `[vs] dip` > per-game DB default > 0**. The
/// user signals "explicit" via `[vs] dip_set = true` (serde-default `false`, so
/// the DB preset is preferred for in-DB games unless the user opts in). A game
/// not in the DB falls back to the config `dip` (0 by default).
const fn resolve_vs_dip(
    cfg: crate::config::VsConfig,
    db_entry: Option<rustynes_core::VsDbEntry>,
) -> u8 {
    if cfg.dip_set {
        cfg.dip
    } else if let Some(entry) = db_entry {
        entry.vs_dip
    } else {
        cfg.dip
    }
}

/// Warn that a Vs. `DualSystem` title is running as its MAIN console only.
///
/// These titles need two CPUs + two PPUs (Tennis, Mahjong, Wrecking Crew,
/// Balloon Fight). The desktop (since v2.1.2) and the wasm-winit build (since
/// v2.9.7) build the two-console cabinet, so this fires only where one was not
/// built: the cabinet build failed, or the lightweight `wasm-canvas` embed,
/// which has no two-screen present path. `why` says which.
///
/// Until v2.9.7 this fired from `apply_vs_db` on EVERY Vs. `DualSystem` load,
/// saying "the single-system core cannot boot it", which had been false on
/// the desktop since v2.1.2 built the cabinet.
pub(crate) fn warn_dual_system_main_only(why: &str) {
    let note = format!(
        "RustyNES: this is a Vs. DualSystem title (two CPUs / two PPUs, e.g. \
         Tennis / Mahjong / Wrecking Crew / Balloon Fight). {why} Only the MAIN \
         console runs, so the game may not get past its attract screen."
    );
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("{note}");
    #[cfg(target_arch = "wasm32")]
    web_sys::console::warn_1(&wasm_bindgen::JsValue::from_str(&note));
}

/// Whether `nes` is a Vs. `DualSystem` board: the NES 2.0 header says so, or
/// the Vs. database lists its SHA-256 as one.
pub(crate) fn is_dual_system(nes: &Nes) -> bool {
    nes.is_vs_dual_system() || rustynes_core::vs_db::lookup(nes).is_some_and(|e| e.dual_system)
}

/// v1.7.0 "Forge" G4 — the recomputed ROM digests stamped onto an exported TAS
/// movie so it is verifiable on `TASVideos`. Native-only (movie export is a
/// filesystem operation).
#[cfg(not(target_arch = "wasm32"))]
struct MovieRomHashes {
    /// Base64 of the 16 raw MD5 bytes (the `.fm2` `romChecksum` `base64:` value).
    md5_b64: String,
    /// Lower-case hex SHA-1 (the `.bk2` `SHA1` header value).
    sha1: String,
}

/// Standard (RFC 4648) base64-encode `bytes` with `=` padding. A tiny local
/// encoder so the native export path needs no extra base64 dependency (the wasm
/// `base64_encode` uses the browser's `btoa`, which is unavailable on native).
#[cfg(not(target_arch = "wasm32"))]
fn base64_std(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).copied().map_or(0, u32::from);
        let b2 = chunk.get(2).copied().map_or(0, u32::from);
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[((n >> 18) & 0x3F) as usize] as char);
        out.push(ALPHABET[((n >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[((n >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[(n & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// v3.8.2 — an FDS game as [`App::build_fds_nes`] made it.
#[cfg(not(target_arch = "wasm32"))]
struct FdsBoot {
    nes: Nes,
    /// The hash of the original disk: the game's identity, and its save's name.
    pristine: [u8; 32],
    /// The save on disk must not be written while the game runs. It keeps its
    /// identity and plays on without saving.
    keep_save: bool,
    /// What the player should know of the save.
    notice: Option<String>,
}

impl App {
    /// Build an app from a path to a `.nes` file (native).
    ///
    /// # Errors
    ///
    /// Returns an `io::Error` if the file can't be read.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn new(rom_path: &std::path::Path) -> std::io::Result<Self> {
        // The CLI / initial-ROM path must run the same `.zip` extraction +
        // same-stem soft-patching as `load_rom_from_path` (see the helper).
        let startup = load_startup_rom(rom_path)?;
        Ok(Self::new_native(
            Some(startup),
            Config::load_or_default(),
            Config::default_path(),
            Config::default_data_dir(),
        ))
    }

    /// v3.7.2 — build a native app with NO cartridge: the bare launch
    /// (`rustynes` with no ROM argument, as a desktop launcher starts it).
    ///
    /// The result is the same state `close_rom` returns a running
    /// session to: no startup ROM, empty `rom_bytes`, an empty label, no `Nes`
    /// in the [`crate::emu::EmuCore`], and a zeroed full-size present frame
    /// (re-staged in `on_gfx_ready` with its palette-index half once the
    /// active filter is known). Nothing
    /// downstream needs a special case for it, because that no-ROM state has
    /// been a first-class native state since v1.3.0 (the File → Close ROM
    /// item): `on_gfx_ready` skips `start_nes`, the emulation thread is
    /// spawned idle (`has_rom == false`), and `pace_frames` keeps the
    /// always-on egui shell redrawing at ~30 Hz on `WaitUntil`. A ROM then
    /// arrives exactly as it does after a close: File menu, F12, or
    /// drag-and-drop, all through `load_rom_from_path`.
    ///
    /// Before v3.7.2 the native binary had no way to reach this state at
    /// startup (`run_emulator` printed the long help and exited 2), so a
    /// desktop entry's `Exec=rustynes %f` launched without a file failed.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn new_without_rom() -> Self {
        // Infallible: the only fallible step of a native start is reading the
        // startup ROM, and there is none.
        Self::new_native(
            None,
            Config::load_or_default(),
            Config::default_path(),
            Config::default_data_dir(),
        )
    }

    /// The shared native constructor behind [`Self::new`] (a startup ROM,
    /// already read by `load_startup_rom`) and [`Self::new_without_rom`] (a
    /// bare launch). One struct literal for both, so a field added to `App`
    /// cannot be initialised on one path and forgotten on the other. Taking
    /// the already-read `startup` image rather than reading it here keeps this
    /// infallible, so the bare launch needs no impossible error arm.
    ///
    /// `config` and `data_dir` are parameters rather than read here so a unit
    /// test can build an `App` from `Config::default()` and no data directory:
    /// `Config::load_or_default` reads (and may migrate in place) the
    /// developer's real config, and a data directory would install the
    /// process-wide game-DB overlay for every other test in the binary.
    #[cfg(not(target_arch = "wasm32"))]
    // One line per `App` field in the struct literal below; splitting the
    // literal up would scatter the field list rather than shorten anything.
    #[allow(clippy::too_many_lines)]
    fn new_native(
        startup: Option<StartupRom>,
        config: Config,
        config_path: Option<PathBuf>,
        data_dir: Option<PathBuf>,
    ) -> Self {
        // `startup_rom_path` is the ONE record of whether this session starts
        // with a ROM; every decision below and `on_gfx_ready`'s
        // `has_startup_rom` read it, never `rom_bytes.is_empty()` (a supplied
        // 0-byte file must still reach `start_nes` and fail there).
        let (startup_rom_path, mut rom_bytes, rom_label, bundle) = match startup {
            Some(rom) => (Some(rom.path), rom.bytes, rom.label, rom.bundle),
            None => (None, Vec::new(), String::new(), None),
        };
        let input = InputState::from_config(&config.input);
        // v2.3.4 — hand the game-DB crate the overlay directory. It no longer
        // reaches for the user's config dir itself, so that a test harness can
        // link it without inheriting whatever the developer has saved locally.
        configure_game_db_and_patch_startup_rom(
            data_dir.clone(),
            &mut rom_bytes,
            startup_rom_path.as_deref(),
        );
        // Built before `config` moves into the struct literal below.
        #[cfg(feature = "retroachievements")]
        let ra = Self::init_ra_session(&config);
        let ui = crate::ui_shell::UiShell::new(&config);
        let prev_par_correction = config.ui.pixel_aspect_correction;
        // A bare launch presents a zeroed full-size frame from the first
        // redraw, exactly as `close_rom` stages one (`blank_present_staging`):
        // never an empty slice. The palette-index half is staged too (0x0F,
        // the palette's black, not index 0's gray) because a persisted Bisqwit / index-consuming shader
        // config may be active; `on_gfx_ready` re-stages both once the `Gfx`
        // can say whether an index consumer really is
        // (`stage_no_rom_present`).
        let mut present_staging = Vec::new();
        let mut present_index_staging = Vec::new();
        if startup_rom_path.is_none() {
            Self::blank_present_staging(&mut present_staging, &mut present_index_staging, true);
        }
        let mut app = Self {
            rom_bytes,
            startup_rom_path,
            rom_label,
            bundle,
            emu: crate::emu::EmuHandle::new(crate::emu::EmuCore::new()),
            present_staging,
            present_index_staging,
            present_dual: Vec::new(),
            dual_mode: false,
            present_phase: 0,
            gfx: None,
            #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
            hd_compositor: None,
            #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
            hd_shown: HdShown::default(),
            #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
            hd_pack_builder: None,
            #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
            present_hd_tiles: Vec::new(),
            #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
            present_chr_snapshot: HdTileData::default(),
            #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
            present_bg_scroll: (0, 0),
            #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
            present_watched_mem: crate::hdpack::WatchedMemory::new(),
            audio: None,
            input,
            config,
            config_path,
            data_dir,
            #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
            av_finalize: Vec::new(),
            #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
            av_armed: false,
            #[cfg(not(target_arch = "wasm32"))]
            clipboard: None,
            debugger: None,
            #[cfg(not(target_arch = "wasm32"))]
            detached: crate::detached::DetachedManager::default(),
            #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
            script: None,
            #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
            script_draws: Vec::new(),
            script_screen: None,
            #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
            tas_snapshot_revision: None,
            #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
            script_no: 0,
            #[cfg(all(test, not(target_arch = "wasm32")))]
            editor_in_test: None,
            #[cfg(all(feature = "script-ipc", not(target_arch = "wasm32")))]
            script_host: None,
            #[cfg(all(feature = "script-wasm", target_arch = "wasm32"))]
            script_wasm: None,
            #[cfg(all(feature = "script-wasm", target_arch = "wasm32"))]
            script_draws_wasm: Vec::new(),
            ui,
            active_save_slot: 0,
            speed: 1.0,
            save_states_ui: crate::save_states_ui::SaveStatesUi::default(),
            virtual_pad: crate::virtual_pad::VirtualPad::default(),
            prev_par_correction,
            gamepad: gilrs::Gilrs::new()
                .map_err(|e| {
                    eprintln!("rustynes: gamepad subsystem disabled: {e}");
                })
                .ok(),
            should_exit: false,
            quit_asked: false,
            is_shut_down: false,
            leaving: None,
            let_go: None,
            kept_movies: Vec::new(),
            project_in_file: None,
            auto_paused: false,
            paused_before_netplay: false,
            // Placeholder until `resumed()` reads the cartridge region;
            // any reasonable default (NTSC) keeps `WaitUntil` math sane
            // before the ROM is loaded.
            active_pacing: ActivePacing::Wallclock,
            display_fallback: false,
            #[cfg(not(target_arch = "wasm32"))]
            dsync: DisplaySync::default(),
            #[cfg(not(target_arch = "wasm32"))]
            presentation_clock: None,
            #[cfg(not(target_arch = "wasm32"))]
            refresh_source: "none",
            #[cfg(not(target_arch = "wasm32"))]
            render_perf: crate::perf::RenderPerf::default(),
            #[cfg(not(target_arch = "wasm32"))]
            trace_scratch: Vec::new(),
            last_redraw: None,
            presents_since_check: 0,
            perf_logger: crate::perf_log::PerfLogger::default(),
            #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
            emu_thread: None,
            #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
            present_buffer: crate::present_buffer::PresentBuffer::new(),
            #[cfg(not(target_arch = "wasm32"))]
            race_ui: race_ops::RaceUi::default(),
            #[cfg(not(target_arch = "wasm32"))]
            event_proxy: None,
            netplay: crate::netplay_ui::NetplayUi::default(),
            cursor_pos: None,
            window_size: (NES_W * INITIAL_SCALE, NES_H * INITIAL_SCALE),
            mouse_pressed: false,
            #[cfg(not(target_arch = "wasm32"))]
            mouse_right_pressed: false,
            #[cfg(not(target_arch = "wasm32"))]
            mouse_motion_accum: (0.0, 0.0),
            #[cfg(not(target_arch = "wasm32"))]
            family_keyboard: [0; 9],
            #[cfg(feature = "retroachievements")]
            ra: Some(ra),
            genie_codes_due: false,
        };
        if let Some(notice) = app.unread_config_notice() {
            app.ui.set_status(notice);
        }
        app
    }

    /// v2.7.0 — build the `RetroAchievements` session. When the
    /// `retroachievements` feature is compiled in, the session is **always**
    /// created so the login dialog works the first time (the `enabled` flag only
    /// gates the startup *auto-login* from a saved token — NOT whether the
    /// session exists; otherwise a first-time user could never log in, since
    /// `enabled` is only set true *after* a successful login). The per-frame RA
    /// drive idles cheaply when no user is logged in / no game is loaded.
    /// Native-only + feature-gated.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    fn init_ra_session(config: &Config) -> rustynes_ra::RaSession {
        // v3.7.2 — the constructor's own config, passed in (it used to be
        // re-read from disk here), so a test-built `App` never reads the
        // developer's saved RetroAchievements login.
        // v1.8.6 — map the frontend's `RetroAchievementsConfig` onto the
        // host-agnostic `rustynes_ra::RaConfig` (the `host` field is not part of
        // the session's config surface — rcheevos uses its default host).
        let ra_config = Self::ra_config_from(&config.retroachievements);
        // No test reaches the real server.
        let session = if cfg!(test) {
            rustynes_ra::RaSession::without_network(&ra_config)
        } else {
            rustynes_ra::RaSession::new(&ra_config)
        };
        Self::sign_in(session, &ra_config)
    }

    /// Log a new session in with the saved token, if there is one.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    fn sign_in(
        mut session: rustynes_ra::RaSession,
        config: &rustynes_ra::RaConfig,
    ) -> rustynes_ra::RaSession {
        // A no-op unless `enabled` + a saved username/token.
        session.auto_login(config);
        // v3.8.2 — with a saved login hardcore is in force before any game is, so
        // signing in resets nothing.
        let _ = session.start_hardcore();
        session
    }

    /// Map the persisted frontend `RetroAchievementsConfig` onto the
    /// host-agnostic [`rustynes_ra::RaConfig`] the session consumes.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    fn ra_config_from(c: &crate::config::RetroAchievementsConfig) -> rustynes_ra::RaConfig {
        rustynes_ra::RaConfig {
            enabled: c.enabled,
            username: c.username.clone(),
            token: c.token.clone(),
            hardcore: c.hardcore,
        }
    }

    /// v1.3.0 Sprint 1.4 — build an empty app for wasm32 (no ROM
    /// yet; it arrives via the browser file picker as an
    /// [`AppEvent::RomLoaded`]). Config is the in-memory default
    /// (no filesystem on the web). The `proxy` is wired by `run`.
    #[cfg(target_arch = "wasm32")]
    #[must_use]
    pub fn new_empty(proxy: winit::event_loop::EventLoopProxy<AppEvent>) -> Self {
        // v1.7.0 "Forge" beta.5 Workstream H6 — apply any `?settings=` share-link
        // over the in-memory default (no filesystem on the web). Falls back to the
        // plain default when there is no/invalid blob.
        let config = crate::wasm_share::config_from_url_or_default();
        crate::wasm_share::publish_live(&config);
        let input = InputState::from_config(&config.input);
        let ui = crate::ui_shell::UiShell::new(&config);
        let prev_par_correction = config.ui.pixel_aspect_correction;
        Self {
            rom_bytes: Vec::new(),
            rom_label: "(no ROM)".to_string(),
            emu: crate::emu::EmuHandle::new(crate::emu::EmuCore::new()),
            present_staging: Vec::new(),
            present_index_staging: Vec::new(),
            present_dual: Vec::new(),
            dual_mode: false,
            present_phase: 0,
            gfx: None,
            #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
            hd_compositor: None,
            #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
            hd_shown: HdShown::default(),
            #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
            hd_pack_builder: None,
            #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
            present_hd_tiles: Vec::new(),
            #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
            present_chr_snapshot: HdTileData::default(),
            #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
            present_bg_scroll: (0, 0),
            #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
            present_watched_mem: crate::hdpack::WatchedMemory::new(),
            input,
            config,
            debugger: None,
            #[cfg(not(target_arch = "wasm32"))]
            detached: crate::detached::DetachedManager::default(),
            #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
            script: None,
            #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
            script_draws: Vec::new(),
            script_screen: None,
            #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
            tas_snapshot_revision: None,
            #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
            script_no: 0,
            #[cfg(all(test, not(target_arch = "wasm32")))]
            editor_in_test: None,
            #[cfg(all(feature = "script-ipc", not(target_arch = "wasm32")))]
            script_host: None,
            #[cfg(all(feature = "script-wasm", target_arch = "wasm32"))]
            script_wasm: None,
            #[cfg(all(feature = "script-wasm", target_arch = "wasm32"))]
            script_draws_wasm: Vec::new(),
            ui,
            active_save_slot: 0,
            speed: 1.0,
            prev_par_correction,
            proxy: Some(proxy),
            should_exit: false,
            auto_paused: false,
            genie_codes_due: false,
            browser_netplay: None,
            browser_netplay_ran: false,
            browser_netplay_waits: false,
            netplay_holds_save: false,
            netplay_save_wait: crate::web_battery::SaveWait::default(),
            wasm_lobby: crate::wasm_lobby::WasmLobbyState::default(),
            fds_bios_bytes: None,
            disk_without_bios: None,
            #[cfg(target_arch = "wasm32")]
            rhythm_rom_upload: None,
            // v1.5.0 Workstream G — start with the casual-only browser RA session
            // created (un-initialized); `init` loads the side module lazily.
            #[cfg(feature = "browser-cheevos")]
            browser_ra: Some(crate::wasm_cheevos::BrowserRaSession::new()),
        }
    }

    fn create_window(&self, event_loop: &ActiveEventLoop) -> Result<Arc<Window>, String> {
        let attrs = Window::default_attributes()
            .with_title(window_title(&self.rom_label))
            .with_inner_size(LogicalSize::new(
                NES_W * INITIAL_SCALE,
                NES_H * INITIAL_SCALE,
            ));
        // v3.7.2 — the Wayland `app_id` / X11 `WM_CLASS`, so the desktop shell
        // matches this window to the shipped `rustynes.desktop`, and the
        // launcher's activation token, which ends its launch feedback.
        let attrs = with_desktop_app_id(attrs);
        let attrs = with_launch_activation_token(attrs, event_loop);

        // v1.1.0 — set the taskbar / title-bar icon from the embedded app icon
        // (native only; a browser tab has no window icon). `None` if decode
        // fails — the window just falls back to the platform default.
        #[cfg(not(target_arch = "wasm32"))]
        let attrs = attrs.with_window_icon(crate::icon::window_icon());

        // v1.3.0 Sprint 1.4 — on wasm32, render INTO the existing
        // `<canvas id="nes-canvas">` from index.html (so its CSS
        // sizing + the page layout apply) rather than letting winit
        // create a detached canvas. Per the winit 0.30 web platform
        // docs, this is `WindowAttributesExtWebSys::with_canvas`.
        #[cfg(target_arch = "wasm32")]
        let attrs = {
            use winit::platform::web::WindowAttributesExtWebSys;
            let canvas = web_sys::window()
                .and_then(|w| w.document())
                .and_then(|d| d.get_element_by_id("nes-canvas"))
                .and_then(|el| el.dyn_into::<web_sys::HtmlCanvasElement>().ok());
            if canvas.is_none() {
                return Err("missing <canvas id=\"nes-canvas\">".to_string());
            }
            attrs.with_canvas(canvas)
        };

        event_loop
            .create_window(attrs)
            .map(Arc::new)
            .map_err(|e| e.to_string())
    }

    /// Open the rfd file dialog. On selection, hand off to
    /// [`Self::load_rom_from_path`]. No-op if the dialog returns `None`
    /// (user cancelled).
    ///
    /// v1.3.0 Sprint 1.1 — rfd is native-only (it depends on
    /// `xdg-portal`/`AppKit`/`COM`); on wasm32 the ROM picker uses
    /// the browser-native `<input type="file">` path wired by
    /// Sprint 1.3. This function is a no-op on wasm32.
    #[cfg(not(target_arch = "wasm32"))]
    fn open_rom_dialog(&mut self) {
        let Some(path) = crate::dialogs::FileDialog::new()
            .add_filter(
                "NES / FDS / UNIF image",
                &["nes", "fds", "qd", "unf", "unif"],
            )
            // v3.5.0 (`FE-04`) — a Multi-Disk bundle opens like a ROM.
            .add_filter("Multi-Disk bundle", &[crate::bundle::BUNDLE_EXTENSION])
            .pick_file()
        else {
            return;
        };
        self.load_rom_from_path(&path);
    }

    /// v3.5.0 (`FE-04`) — the open bundle's menu facts: the disk side names
    /// (FDS bundle), the slot names and the loaded slot (cartridge bundle).
    /// All empty / `None` without a bundle, and always on wasm.
    #[cfg_attr(
        target_arch = "wasm32",
        allow(clippy::unused_self, clippy::missing_const_for_fn)
    )]
    fn bundle_menu_facts(&self) -> (Vec<String>, Vec<String>, Option<usize>) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(b) = self.bundle.as_ref() {
            return match b.bundle.kind {
                crate::bundle::BundleKind::Fds => (b.side_names.clone(), Vec::new(), None),
                crate::bundle::BundleKind::Cartridge => (
                    Vec::new(),
                    b.bundle.slots.iter().map(|s| s.name.clone()).collect(),
                    Some(b.current),
                ),
            };
        }
        (Vec::new(), Vec::new(), None)
    }

    /// v3.5.0 (`FE-04`) — File → New Multi-Disk Bundle…: pick the images (all
    /// FDS disks, or all cartridges), choose where to save the manifest, write
    /// it (each slot named by its file's stem; rename them in the file) and
    /// open it. A failure is shown on the status line; nothing is written
    /// unless both dialogs complete.
    #[cfg(not(target_arch = "wasm32"))]
    fn new_bundle_dialog(&mut self) {
        let Some(images) = crate::dialogs::FileDialog::new()
            .set_title("Choose the disks or cartridges, in order")
            .add_filter(
                "FDS disk / NES cartridge",
                &["fds", "qd", "nes", "unf", "unif"],
            )
            .pick_files()
        else {
            return;
        };
        let Some(first) = images.first() else {
            return;
        };
        let dir = first.parent().map_or_default(Path::to_path_buf);
        let stem = first
            .file_stem()
            .map_or_else(|| "bundle".to_owned(), |s| s.to_string_lossy().into_owned());
        let Some(manifest) = crate::dialogs::FileDialog::new()
            .set_title("Save the Multi-Disk bundle")
            .set_directory(&dir)
            .set_file_name(format!("{stem}.{}", crate::bundle::BUNDLE_EXTENSION))
            .add_filter("Multi-Disk bundle", &[crate::bundle::BUNDLE_EXTENSION])
            .save_file()
        else {
            return;
        };
        let name = manifest
            .file_stem()
            .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
        let manifest_dir = manifest.parent().map_or_default(Path::to_path_buf);
        let text = match crate::bundle::manifest_text_for(&name, &manifest_dir, &images) {
            Ok(text) => text,
            Err(e) => {
                // Nothing is written: an existing file at that path is kept.
                self.ui
                    .set_status(StatusMessage::error(format!("Cannot make the bundle: {e}")));
                return;
            }
        };
        if let Err(e) = crate::atomic_write::write_atomic(&manifest, text.as_bytes()) {
            self.ui.set_status(StatusMessage::error(format!(
                "Could not write {}: {e}",
                manifest.display()
            )));
            return;
        }
        self.load_rom_from_path(&manifest);
    }

    /// Apply the Vs. System per-game database (v2.7.0) to a freshly built
    /// `Nes`, then apply the effective DIP switches.
    ///
    /// Looks up the ROM in [`rustynes_core::vs_db`] (by its header-independent
    /// identity first, then its whole-image hash). When found, the DB's
    /// PPU type is applied unconditionally (it is authoritative for the output
    /// palette — iNES-1.0 dumps default to the 2C03 and need the DB to pick the
    /// right 2C04-000x / 2C05 LUT). The DIP follows a precedence chain:
    /// explicit `[vs] dip` config > per-game DB default > 0. This is a no-op on
    /// non-Vs. carts (`set_vs_ppu_type` / `set_vs_dip` ignore them) and changes
    /// nothing about normal NES play.
    fn apply_vs_db(&self, nes: &mut Nes) {
        let db_entry = rustynes_core::vs_db::lookup(nes);
        // The DB is authoritative for the palette: apply its PPU type whenever
        // the ROM is in the DB, independent of the DIP precedence below.
        if let Some(entry) = db_entry {
            nes.set_vs_ppu_type(entry.vs_ppu_type);
        }
        // v2.9.7 — the "Vs. DualSystem" note no longer fires here. It said the
        // core could not boot such a cart, which stopped being true when the
        // load paths began building the two-console cabinet; it now fires
        // only where no cabinet is built (`warn_dual_system_main_only`).
        let dip = resolve_vs_dip(self.config.vs, db_entry);
        nes.set_vs_dip(dip);
    }

    /// v2.1.2 F2.1 / v2.9.7 "Tandem" — build the two-console Vs. `DualSystem`
    /// cabinet for a cartridge whose probe `nes` is a `DualSystem` board, with
    /// the Vs. database's PPU palette + DIP applied to BOTH consoles. `None`
    /// for any other cartridge, and (with a warning) when the build fails, in
    /// which case the caller runs the probe as the main console alone.
    ///
    /// Shared by the desktop's `load_rom_from_path` (where it was inline from
    /// v2.1.2) and, from v2.9.7, the wasm-winit load path, so the browser
    /// detects the same cabinets by the same rule. The caller excludes FDS and
    /// NSF images, which are never Vs. boards.
    ///
    /// v2.9.8 — both consoles also get the game database's mirroring
    /// correction ([`crate::game_db::correct_console`]) and the whole power-on
    /// configuration ([`configure_console`]), before the cabinet is installed.
    /// Until v2.9.8 a cabinet got neither: the load paths applied both to the
    /// probe console, which a cabinet discards.
    ///
    /// v3.1.0 (`T-PS-dual-runahead`) — and the cabinet's rewind ring, from the
    /// same `[rewind]` settings a single console gets ([`rewind_budget`]).
    fn build_dual_cabinet(
        &self,
        nes: &Nes,
        bytes: &[u8],
        sample_rate: u32,
    ) -> Option<Box<rustynes_core::VsDualSystem>> {
        if !is_dual_system(nes) {
            return None;
        }
        match rustynes_core::VsDualSystem::from_rom_with_sample_rate(bytes, sample_rate) {
            Ok(mut vs) => {
                self.apply_vs_db(vs.main_mut());
                self.apply_vs_db(vs.sub_mut());
                let pair: [&mut Nes; 2] = vs.split_mut().into();
                for console in pair {
                    Self::apply_game_db(console, bytes);
                    configure_console(&self.config, console);
                }
                if let Some((max_bytes, keyframe_period)) = rewind_budget(&self.config) {
                    vs.enable_rewind_with(max_bytes, keyframe_period);
                }
                Some(Box::new(vs))
            }
            Err(e) => {
                warn_dual_system_main_only(&format!(
                    "The two-console cabinet failed to build ({e})."
                ));
                None
            }
        }
    }

    /// v2.9.8 — the one cabinet decision every ROM load path makes: the Vs.
    /// `DualSystem` cabinet for `bytes` (whose probe console is `nes`), or
    /// `None` to install `nes` as a single console.
    ///
    /// FDS and NSF images are never Vs. boards and are excluded here, by their
    /// magic, before [`Self::build_dual_cabinet`] reads the probe. Every load
    /// path asks this and nothing else: the menu, drag-and-drop and Recent
    /// ROMs (all through `load_rom_from_path`), a ROM given on the command line
    /// (`finish_start_nes`), and the browser (`install_nes_wasm`). Until v2.9.8
    /// the command-line path did not ask at all and installed a cabinet image
    /// as a single console, which runs the main CPU alone and never completes
    /// the boot handshake with the sub.
    fn cabinet_for_image(
        &self,
        nes: &Nes,
        bytes: &[u8],
        sample_rate: u32,
    ) -> Option<Box<rustynes_core::VsDualSystem>> {
        // The browser loads no NSF (`Nes::from_rom` rejects one before this
        // point), and `is_nsf_image` is native-only.
        #[cfg(not(target_arch = "wasm32"))]
        if is_nsf_image(bytes) {
            return None;
        }
        if is_fds_image(bytes) {
            return None;
        }
        self.build_dual_cabinet(nes, bytes, sample_rate)
    }

    /// v1.1.0 beta.1 (T-110-B4) — apply the per-game database's nametable
    /// mirroring override (a load-time fix for a wrong iNES mirroring flag),
    /// keyed on the ROM's CRC32. A no-op when the ROM is not listed (or not an
    /// iNES image — e.g. FDS), so the default path is byte-identical. The core
    /// test suites never call this, so `AccuracyCoin` / the oracle are unaffected.
    ///
    /// v2.9.8 — the body is [`crate::game_db::correct_console`], stage two of
    /// the load-time correction path every platform shares. It carries the
    /// hardwired-mirroring guard: a static override on a mapper that controls
    /// its own mirroring (MMC1/3/5, `AxROM`, VRC, …) corrupts rendering — Wizards
    /// & Warriors' spurious `Horizontal` blanked its status-bar split and hung
    /// the game.
    fn apply_game_db(nes: &mut Nes, bytes: &[u8]) {
        if let Some(crc) = crate::game_db::rom_crc32(bytes) {
            crate::game_db::correct_console(nes, crc);
        }
    }

    /// Replace the current ROM with the one at `path`. Reuses the
    /// existing audio queue and rebuilds the `Nes` (and rewind ring if
    /// enabled) against the new cartridge. On any error, the old `Nes`
    /// is preserved so the running session isn't lost.
    ///
    /// Native-only (filesystem). On wasm32 the ROM arrives as
    /// [`AppEvent::RomLoaded`] from the browser file picker.
    /// v1.3.0 — close the current ROM: tear down the `Nes` and return to the
    /// no-ROM state (the inverse of the install in [`Self::load_rom_from_path`]).
    /// The menu gates this behind a loaded ROM + no active netplay session.
    fn close_rom(&mut self) {
        // v3.8.2 — a write queued for the game is still that game's.
        #[cfg(not(target_arch = "wasm32"))]
        self.run_after_ui();
        #[cfg(not(target_arch = "wasm32"))]
        let Some(_still) = self.may_leave_game(&leave_ops::Leave::CloseRom) else {
            return;
        };
        // v3.8.3 — a match does not go on over no game, nor over another
        // (`load_rom_at`). The menu has no such entries during one; a key and a dropped file
        // are not asked.
        #[cfg(not(target_arch = "wasm32"))]
        self.end_netplay();
        #[cfg(target_arch = "wasm32")]
        {
            self.leave_browser_netplay();
            self.netplay_holds_save = false;
            // Nor does a disk that waits for its BIOS start after this.
            self.disk_without_bios = None;
        }
        {
            let mut guard = self.emu.lock();
            let emu = &mut *guard;
            // `clear_rom` rather than clearing `nes`/`dual` by hand: it also
            // drops the cached `mapper_name`, which otherwise outlives the ROM
            // it described. Harmless today only because the status path is
            // guarded on a ROM being present — exactly the kind of coupling
            // that stops being harmless quietly.
            // v2.7.3 (FE-01) — the final battery write goes before the ROM.
            #[cfg(not(target_arch = "wasm32"))]
            emu.detach_battery();
            // v2.9.9 (NF-16) — detach wrote the disk; no game, no key.
            #[cfg(not(target_arch = "wasm32"))]
            emu.bind_fds_save(None, None);
            // v2.9.7 — and the browser's, handed to IndexedDB (the bytes are
            // copied now, so clearing the ROM cannot change them).
            #[cfg(target_arch = "wasm32")]
            for write in emu.detach_web_battery() {
                crate::wasm_idb::spawn_battery_write(write);
            }
            emu.clear_rom();
            emu.perf.clear();
            emu.present_fb.clear();
            emu.present_fb_sub.clear();
            emu.audio_buf.clear();
            emu.next_frame_time = None;
        }
        self.dual_mode = false;
        // v3.5.0 — a closed bundle offers no Multicart slots: left set, the
        // menu kept listing them and a pick reloaded the closed bundle
        // (CodeRabbit on #624).
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.bundle = None;
        }
        // v2.9.9 (NF-12) — `clear_rom` ended any movie; offer a recording.
        self.deliver_interrupted_recording();
        // v1.6.0 "Studio" A2 — a TAStudio session anchors on the closed ROM; end it.
        if let Some(d) = self.debugger.as_mut() {
            d.clear_tas_editor();
            // v2.3.6 — analysis results are bound to the ROM they were derived
            // from. Left standing they describe a cartridge that is no longer
            // loaded: a Latency Oracle report with its Apply button still live
            // (PR #385 review), or a 2,048-entry RAM Atlas that looks like a map.
            d.clear_rom_bound_analysis();
        }
        // Stop the dedicated emulation thread from producing frames.
        #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
        if let Some(thread) = self.emu_thread.as_ref() {
            thread.control().set_has_rom(false);
        }
        self.rom_label = String::new();
        self.rom_bytes = Vec::new();
        // v1.7.1 — present a clean BLANK screen on close, not a frozen last
        // frame and never an empty slice. Reset the lock-free triple buffer so
        // `has_published()` reports "no frame" (the present path then falls
        // through to the zeroed-staging branch instead of re-presenting a
        // stale slot), and replace `present_staging` with a valid zeroed
        // `NES_W*NES_H*4` frame so the next upload uploads black, not nothing.
        #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
        self.present_buffer.reset();
        self.stage_no_rom_present();
        #[cfg(not(target_arch = "wasm32"))]
        self.apply_per_game_shader(None);
        // Drop the sibling presentation buffers too, so a stale frame can't be
        // re-presented after the ROM is closed.
        // v3.8.2 (S4.3) — and the pack itself: kept, the next redraw composited
        // the black picture with no tile sources and panicked, and its music went
        // on into the next game.
        #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
        self.drop_hd_pack();
        // v3.7.2 — and the title says so, as on a bare launch (it kept the
        // closed game's name before).
        if let Some(gfx) = self.gfx.as_ref() {
            gfx.window.set_title(&window_title(&self.rom_label));
        }
        self.apply_audio_gain();
        self.ui.set_status(StatusMessage::info("ROM closed"));
    }

    /// Stage the no-ROM present frame: a zeroed full-size RGBA frame and, when
    /// the active filter consumes palette indices, a zeroed (black) index
    /// frame. Shared by `close_rom` and, v3.7.2, by `on_gfx_ready` on a bare
    /// launch, which is the first point the `Gfx` can say whether an index
    /// consumer (the Bisqwit NTSC filter, an index-reading shader stack) is
    /// active.
    ///
    /// v3.0.1 — the palette-index half is blanked, not merely cleared: an
    /// empty slice makes `Gfx` skip the upload and keep the last game frame
    /// (or, on a bare launch, an uninitialised index-0 texture) on screen.
    fn stage_no_rom_present(&mut self) {
        let want_index = self
            .gfx
            .as_ref()
            .is_some_and(|g| g.ntsc_bisqwit_active() || g.shader_stack_needs_index());
        self.present_index_staging.clear();
        Self::blank_present_staging(
            &mut self.present_staging,
            &mut self.present_index_staging,
            want_index,
        );
    }

    /// v3.7.2 — persist `self.config` to `self.config_path` (native), or not at
    /// all when that is `None` (a test-built `App`). The only way code in this
    /// file saves settings; see the `config_path` field for why.
    ///
    /// # Errors
    ///
    /// As [`Config::save_to`].
    // On wasm32 the body is a constant `Ok(())` (there is no config file), so
    // the lints for that shape are allowed there; the native body is not.
    #[cfg_attr(
        target_arch = "wasm32",
        allow(
            clippy::unused_self,
            clippy::missing_const_for_fn,
            clippy::unnecessary_wraps
        )
    )]
    fn save_config(&self) -> Result<(), crate::config::ConfigError> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.config_path
                .as_deref()
                .map_or(Ok(()), |path| self.config.save_to(path))
        }
        // The browser has no config file: nothing to persist. (Not
        // `self.config.save()`, which refuses with a panic in unit tests.)
        #[cfg(target_arch = "wasm32")]
        {
            Ok(())
        }
    }

    /// [`Self::save_config`] for the sites that have no caller to hand an
    /// error to (menu toggles, `RetroAchievements` login/logout, the recent-ROM
    /// list): a failure is reported on stderr, as the periodic auto-save does,
    /// instead of being dropped. Returns whether the save succeeded.
    ///
    /// v3.7.4 audit (#695's final Antigravity round): these sites used
    /// `let _ = self.save_config();`, and since v3.7.2 a save also stages and
    /// rotates the owner-only backups, so a failed backup, rotation or fsync
    /// vanished without a word (a `RetroAchievements` token change included).
    ///
    /// The failure is also put in the status bar (#719 review: the desktop
    /// launcher runs without a terminal, so stderr alone reached nobody), and
    /// written to stderr without `eprintln!`, which panics if stderr is a
    /// closed or full pipe: a failed save must not end the session. A caller
    /// that reports its own success sets that status BEFORE calling this, so
    /// a failure replaces it rather than the other way round.
    fn save_config_or_warn(&mut self) -> bool {
        match self.save_config() {
            Ok(()) => true,
            Err(e) => {
                use std::io::Write as _;
                let _ = writeln!(
                    std::io::stderr(),
                    "rustynes: saving the settings failed: {e}"
                );
                self.ui
                    .set_status(crate::ui_shell::StatusMessage::error(format!(
                        "Saving the settings failed: {e}"
                    )));
                false
            }
        }
    }

    /// v3.7.2 — whether this native session was started WITH a ROM argument,
    /// whatever its bytes turn out to be. `on_gfx_ready` starts the console
    /// exactly when this is true, so an empty or invalid file fails in
    /// `start_nes` as it did in v3.7.1, and only a true bare launch opens the
    /// no-ROM shell. Read from `startup_rom_path`, the one record of it.
    #[cfg(not(target_arch = "wasm32"))]
    const fn has_startup_rom(&self) -> bool {
        self.startup_rom_path.is_some()
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn load_rom_from_path(&mut self, path: &Path) {
        self.load_rom_at(path, 0);
    }

    /// [`Self::load_rom_from_path`] with a Multi-Disk bundle slot (v3.5.0,
    /// `FE-04`): `slot` picks the cartridge of a cartridge bundle and is
    /// ignored for anything else. A `.rnbundle` reads as its merged FDS disk
    /// set or its chosen cartridge (`bundle::read_rom_or_bundle`); every other
    /// step is the ordinary load.
    #[cfg(not(target_arch = "wasm32"))]
    #[allow(clippy::too_many_lines)] // sequential per-format load + device/cheat/DB setup
    fn load_rom_at(&mut self, path: &Path, slot: usize) {
        // v3.8.2 — a write queued for the game that runs is that game's, and the file
        // may be one this load reads (the same game again, with its cheats).
        #[cfg(not(target_arch = "wasm32"))]
        self.run_after_ui();
        let (mut bytes, loaded_bundle) = match crate::bundle::read_rom_or_bundle(path, slot) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("rustynes: failed to read {}: {e}", path.display());
                // (audit m3) surface the failure in the status bar (a Recent-ROM
                // whose file vanished is the common case).
                self.ui.set_status(crate::ui_shell::StatusMessage::new(
                    format!("Failed to open ROM: {e}"),
                    egui::Color32::from_rgb(230, 90, 90),
                    std::time::Duration::from_secs(4),
                ));
                return;
            }
        };
        // v3.8.3 — the game that runs is saved and stands still from here on. An FDS disk
        // that is opened again is built from its save below: a write the game made after
        // that read was lost under the next one of the new console.
        let leave = leave_ops::Leave::Open {
            path: path.to_path_buf(),
            slot,
        };
        let Some(_still) = self.may_leave_game(&leave) else {
            return;
        };
        // v1.2.0 Workstream B — load a ROM straight out of a `.zip` archive:
        // extract the first NES / FDS / NSF entry, then continue exactly as for
        // a bare file (soft-patching + the deterministic parse see the extracted
        // image). A same-stem patch beside the `.zip` still resolves below.
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
        {
            if let Some((name, rom)) = extract_rom_from_zip(&bytes) {
                bytes = rom;
                self.ui.set_status(crate::ui_shell::StatusMessage::new(
                    format!("Loaded {name} from archive"),
                    egui::Color32::from_rgb(120, 200, 120),
                    std::time::Duration::from_secs(3),
                ));
            } else {
                eprintln!("rustynes: no NES/FDS/NSF entry in {}", path.display());
                self.ui.set_status(crate::ui_shell::StatusMessage::new(
                    "No ROM found inside the .zip archive".to_string(),
                    egui::Color32::from_rgb(230, 90, 90),
                    std::time::Duration::from_secs(4),
                ));
                return;
            }
        }
        // v1.2.0 Workstream B — auto-apply a same-stem soft-patch sitting beside
        // the ROM (`.bps`/`.ups`/`.ips`, in that precedence), BEFORE any format
        // detection, so the patched image flows through the deterministic parse
        // unchanged (save-states / netplay / oracle all see the patched bytes).
        // Only the highest-precedence patch present is applied; a malformed
        // patch is surfaced and the unpatched ROM still loads.
        // A bundle's patch belongs to its slot image, not to the manifest
        // (`bundle::patch_base`).
        let patch_base = crate::bundle::patch_base(path, loaded_bundle.as_ref());
        for ext in ["bps", "ups", "ips"] {
            let Some(base) = patch_base.as_deref() else {
                break;
            };
            let patch_path = base.with_extension(ext);
            if patch_path == base {
                continue;
            }
            let Ok(patch_bytes) = crate::bounded_read::read(&patch_path) else {
                continue;
            };
            match crate::patch::detect_and_apply(&bytes, &patch_bytes, ext) {
                Ok(patched) => {
                    bytes = patched;
                    self.ui.set_status(crate::ui_shell::StatusMessage::new(
                        format!("Applied {ext} patch: {}", patch_path.display()),
                        egui::Color32::from_rgb(120, 200, 120),
                        std::time::Duration::from_secs(3),
                    ));
                }
                Err(e) => {
                    eprintln!("rustynes: {ext} patch {} failed: {e}", patch_path.display());
                    self.ui.set_status(crate::ui_shell::StatusMessage::new(
                        format!("Patch failed ({ext}): {e}"),
                        egui::Color32::from_rgb(230, 90, 90),
                        std::time::Duration::from_secs(4),
                    ));
                }
            }
            break;
        }
        // v1.2.0 Workstream B — apply the per-game DB's region / mapper /
        // submapper corrections by rewriting the iNES header BEFORE the core
        // parses it (keyed on the header-excluded CRC32, so stable across the
        // rewrite). Mirroring / Vs. corrections apply post-construction below.
        // Frontend-only: the core test suites never patch, so the oracle is
        // byte-identical.
        //
        // v2.3.4 — both stages now live in `apply_load_time_header_overrides`
        // so the CLI / initial-ROM path runs exactly the same sequence. The
        // per-game `<rom>.json` overlay (v1.7.0 H4) stacks on the game-DB
        // corrections inside the helper; its mirroring / DIP are still applied
        // post-construction below. Absent / inert data ⇒ no-op ⇒ byte-identical.
        apply_load_time_header_overrides(&mut bytes, Some(path));
        let rom_crc = crate::game_db::rom_crc32(&bytes);
        let per_game = rom_crc.and_then(|crc| crate::per_game::resolve(crc, Some(path)));
        let sample_rate = self.audio.as_ref().map_or(44_100, |a| a.sample_rate);
        // v2.2.0 — a Famicom Disk System `.fds` image needs the disksys.rom
        // BIOS + the writable-disk save path; the standard cartridge `.nes`
        // path is unchanged. Detect by the disk-image magic (never matches a
        // `"NES\x1A"` cartridge).
        // v2.9.9 (NF-16) — the incoming disk's pristine hash, bound to its
        // `.fds.sav` at the install below, AFTER the outgoing game's final disk
        // write. Until v2.9.9 the key was set here, while the previous game was
        // still running, so a flush in between wrote the old disk under the
        // new game's name. `None` for a cartridge or an NSF.
        #[cfg(not(target_arch = "wasm32"))]
        let mut fds_key: Option<[u8; 32]> = None;
        let (mut fds_keep, mut fds_notice) = (false, None);
        let mut nes = if is_nsf_image(&bytes) {
            // v1.1.0 beta.2 — NSF music file: no cartridge, no CHR; a synthetic
            // driver runs init/play through the standard lockstep loop.
            match Nes::from_nsf_with_sample_rate(&bytes, sample_rate) {
                Ok(n) => n,
                Err(e) => {
                    eprintln!("rustynes: failed to load NSF {}: {e}", path.display());
                    self.ui.set_status(crate::ui_shell::StatusMessage::new(
                        format!("Failed to load NSF: {e}"),
                        egui::Color32::from_rgb(230, 90, 90),
                        std::time::Duration::from_secs(4),
                    ));
                    return;
                }
            }
        } else if is_fds_image(&bytes) {
            match self.build_fds_nes(&bytes, sample_rate) {
                Some(boot) => {
                    fds_key = Some(boot.pristine);
                    (fds_keep, fds_notice) = (boot.keep_save, boot.notice);
                    boot.nes
                }
                // BIOS cancelled / wrong size / unparseable disk: keep the
                // running session (already logged), don't crash.
                None => return,
            }
        } else {
            match Nes::from_rom_with_sample_rate(&bytes, sample_rate) {
                Ok(n) => n,
                Err(e) => {
                    eprintln!("rustynes: failed to load ROM {}: {e}", path.display());
                    self.ui.set_status(crate::ui_shell::StatusMessage::new(
                        format!("Failed to load ROM: {e}"),
                        egui::Color32::from_rgb(230, 90, 90),
                        std::time::Duration::from_secs(4),
                    ));
                    return;
                }
            }
        };
        // v2.1.2 F2.1 — Vs. `DualSystem` cabinet detection (native, cartridge
        // ROMs only). When the probe `nes` above is a DualSystem board, build the
        // real two-console cabinet from the same bytes and apply the Vs.-DB DIP +
        // RGB palette to BOTH consoles; the probe `nes` becomes a discarded
        // throwaway (its single-console post-setup below is harmless). The install
        // block routes this into `EmuCore::dual`. The browser has no file path
        // and so never reaches this function; its load path builds the cabinet
        // in `install_nes_wasm` (v2.9.7) with the same `build_dual_cabinet`.
        #[cfg(not(target_arch = "wasm32"))]
        let dual_cabinet = self.cabinet_for_image(&nes, &bytes, sample_rate);
        if let Some((max_bytes, keyframe_period)) = rewind_budget(&self.config) {
            nes.enable_rewind_with(max_bytes, keyframe_period);
        }
        // v1.7.0 — arm the Four Score 4-player adapter per config. Off by
        // default, so `$4016`/`$4017` reads stay byte-identical to two
        // controllers until the user enables it in the rebind UI.
        nes.set_four_score(self.config.input.four_score);
        // v2.5.0 — apply the Vs. System DIP switches (no-op for non-Vs. games).
        // v2.7.0 — the per-game DB supplies the correct PPU palette + a DIP
        // preset (explicit config dip wins over the DB; see `apply_vs_db`).
        self.apply_vs_db(&mut nes);
        Self::apply_game_db(&mut nes, &bytes);
        // v1.7.0 "Forge" Workstream H4 — apply the per-game overlay's
        // post-construction settings, layered ON TOP of the game-DB / Vs.-DB
        // results above so the per-game file has the final say: an explicit
        // mirroring override wins over the game-DB mirroring, and an explicit
        // DIP value wins over the `[vs] dip` / Vs.-DB precedence. Both flow
        // through the same core setters the game-DB editor uses; a no-op for a
        // non-Vs. cart / absent override, so the default path is byte-identical.
        apply_per_game_overlay(&mut nes, per_game.as_ref());
        // v2.9.8 — every power-on setting (mask, gain, filter, OAM decay, PPU
        // revision, power-up palette, power-on RAM, fast dot path, console
        // model, palette, expansion device) and the persisted cheats go onto
        // the console BEFORE it is installed. They used to be pushed after the
        // install lock was released, one lock at a time, while the emulation
        // thread was free to run the new game (`has_rom` was already set by the
        // previous one); see `configure_console`. For a two-console cabinet the
        // probe `nes` is discarded: `build_dual_cabinet` configured both of its
        // consoles the same way, and since v2.9.9 the live Settings applies
        // reach both too (`EmuCore::for_each_console`).
        configure_console(&self.config, &mut nes);
        let rhythm_notice = self.install_rhythm_rom(&mut nes);
        let vs_notice = self.vs_notice(&nes, dual_cabinet.is_some());
        #[cfg(not(target_arch = "wasm32"))]
        let raw_cheats = if dual_cabinet.is_none() {
            Some(self.load_rom_cheats(&mut nes, fds_key))
        } else {
            None
        };
        key_tools_on_rom(self.debugger.as_mut(), &bytes);

        self.rom_label = loaded_bundle.as_ref().map_or_else(
            || {
                path.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("rom.nes")
                    .to_string()
            },
            crate::bundle::LoadedBundle::label,
        );
        self.bundle = loaded_bundle;
        self.rom_bytes = bytes;
        // v2.1.2 F2.1 — cache the dual flag for the per-redraw present branch.
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.dual_mode = dual_cabinet.is_some();
        }
        #[cfg(not(target_arch = "wasm32"))]
        let data_dir = self.data_dir.clone();
        #[cfg(not(target_arch = "wasm32"))]
        // The new game is built: a load that failed has left the running one its look.
        self.apply_per_game_shader(per_game.as_ref());
        let battery_notice;
        // v3.7.2 — whether a console was installed before this load. When none
        // was (the first ROM after a bare launch, or after File > Close ROM),
        // this load is the session's first install and must resolve the
        // pacing regime itself; see below.
        #[cfg(not(target_arch = "wasm32"))]
        let had_console;
        #[cfg(not(target_arch = "wasm32"))]
        let rate_changed;
        #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
        let hardcore_began;
        // v3.8.3 — as in `close_rom`, now that there is a game to take its place.
        #[cfg(not(target_arch = "wasm32"))]
        self.end_netplay();
        {
            // By a handle of its own: the last step below needs all of `self`.
            let core = self.emu.clone();
            let mut guard = core.lock();
            let emu = &mut *guard;
            #[cfg(not(target_arch = "wasm32"))]
            {
                had_console = emu.is_loaded();
            }
            // v2.7.3 (FE-01) — the outgoing cartridge's final battery write,
            // before its `Nes` is replaced.
            #[cfg(not(target_arch = "wasm32"))]
            emu.detach_battery();
            // v2.9.9 (NF-16) — the outgoing disk is written; bind the incoming.
            #[cfg(not(target_arch = "wasm32"))]
            {
                let dir = data_dir.as_deref().filter(|_| !fds_keep);
                emu.bind_fds_save(fds_key, dir);
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                rate_changed = emu.frame_duration != nes.frame_duration();
            }
            emu.frame_duration = nes.frame_duration();
            emu.next_frame_time = Some(Instant::now() + emu.frame_duration);
            emu.audio_buf.clear();
            emu.perf.clear();
            emu.present_fb.clear();
            emu.present_fb_sub.clear();
            // v3.8.2 (S4.3) — the last game's HD-pack music stops with it, under
            // the lock the new console goes in with.
            #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
            emu.drop_hd_pack();
            // v1.7.0 "Forge" D1 — a new ROM starts a fresh session timeline.
            emu.history.clear();
            // v1.7.0 "Forge" H4 — a new ROM starts a fresh lag-frame tally.
            emu.reset_lag_frames();
            // v2.1.2 F2.1 — install a Vs. `DualSystem` cabinet into `dual`
            // (mutually exclusive with `nes`), else the single console. The probe
            // `nes` is dropped in the dual case.
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(vs) = dual_cabinet {
                emu.set_dual(vs);
            } else {
                emu.set_nes(nes);
            }
            #[cfg(target_arch = "wasm32")]
            {
                emu.set_nes(nes);
            }
            // v3.7.0 — the live-patch recorder records against this image
            // (none for a cabinet, an FDS disk or an NSF).
            emu.start_rom_patch(&self.rom_bytes);
            // v2.9.8 — the two settings that live on `EmuCore` rather than on
            // the console, set under the install lock for the same reason the
            // console was configured before it: the emulation thread cannot
            // take the lock until they are in place. The overclock applies at
            // the top of each produced frame (v2.9.7).
            emu.overclock_scanlines = self.config.enhancements.overclock_scanlines;
            emu.cpu_overclock = self.config.enhancements.cpu_overclock;
            emu.disable_sprite_limit = self.config.enhancements.disable_sprite_limit;
            emu.disable_game_corrections = self.config.enhancements.disable_game_corrections;
            #[cfg(not(target_arch = "wasm32"))]
            if let Some(raw) = raw_cheats {
                emu.raw_cheats = raw;
            }
            // v2.7.3 (FE-01) — load the incoming cartridge's `.sav` under the
            // same lock, so the emulation thread cannot run a frame first.
            #[cfg(not(target_arch = "wasm32"))]
            {
                battery_notice = emu.attach_battery(data_dir.as_deref());
            }
            // v3.8.2 — a hardcore that waited for this, under the same lock.
            #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
            {
                hardcore_began = self.start_ra_hardcore_with_new_game();
            }
            // v3.8.3 — and whatever else has changed since a frame ran last.
            #[cfg(feature = "emu-thread")]
            self.publish_shared_input();
        }
        #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
        if hardcore_began {
            self.stop_what_hardcore_forbids();
        }
        #[cfg(not(target_arch = "wasm32"))]
        let save_notice = battery_notice.or(fds_notice);
        // v2.9.9 (NF-12) — the install ended any movie session; a recording
        // of the outgoing game is offered for saving.
        self.deliver_interrupted_recording();
        // v1.6.0 "Studio" A2 — the new ROM invalidates any TAStudio session
        // (it anchored on the previous game); end it so the editor can't
        // replay inputs/branches against a different `Nes`.
        if let Some(d) = self.debugger.as_mut() {
            d.clear_tas_editor();
            // v2.3.6 — analysis results are bound to the ROM they were derived
            // from. Left standing they describe a cartridge that is no longer
            // loaded: a Latency Oracle report with its Apply button still live
            // (PR #385 review), or a 2,048-entry RAM Atlas that looks like a map.
            d.clear_rom_bound_analysis();
        }
        // v3.7.2 — with no console before this load, no regime has been
        // resolved for ANY game: after a bare launch `active_pacing` is still
        // the constructor's `Wallclock` placeholder, because the startup
        // path's `resolve_pacing` (in `finish_start_nes`) never ran. Without
        // this the first menu-loaded game kept wall-clock pacing whatever
        // `[graphics] pacing_mode` said (on Windows with "vrr", VRR never
        // engaged; on Wayland only the presentation-clock re-resolve rescued
        // it by coincidence). Resolved here: AFTER the install lock above set
        // `frame_duration` from the new console (the rate `resolve_pacing`
        // matches against the refresh), and BEFORE `set_has_rom(true)` below
        // lets the emulation thread produce (`resolve_pacing` publishes the
        // regime to it). A reload over a running game keeps its regime, unless
        // the game runs at another rate (v3.8.3): a PAL game loaded after an
        // NTSC one on a 60 Hz display kept one frame per refresh, a fifth too
        // fast, and the other way round it kept the wall clock.
        #[cfg(not(target_arch = "wasm32"))]
        if !had_console || rate_changed {
            self.resolve_pacing();
        }
        // v2.8.0 Phase 5 increment 3 — a reload keeps the pacing regime but
        // may change the region (NTSC<->PAL frame duration); refresh the
        // emulation thread's frame + keep `has_rom` set. The thread may run
        // the new console from the moment the install lock above is released
        // (on a reload `has_rom` is still set from the previous game), which
        // is why every power-on setting went onto the console before the
        // install (v2.9.8; see `configure_console`). Nothing below changes
        // emulated state: the HD pack, the Settings label, RetroAchievements
        // and the NSF panel are host-side.
        #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
        {
            self.publish_emu_thread_regime();
            if let Some(thread) = self.emu_thread.as_ref() {
                thread.control().set_has_rom(true);
            }
        }
        // v1.2.0 C3 — auto-load a configured HD-pack for this ROM (no-op when
        // none is configured, so the default presentation is byte-identical).
        #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
        self.maybe_load_hd_pack_for_rom();
        // v1.4.0 Workstream C — refresh the Settings panel's expansion-audio chip
        // label so the expansion-channel volume slider matches the loaded mapper.
        self.refresh_expansion_audio_chip();
        // v2.7.0 — (re)identify the ROM with RetroAchievements + load its saved
        // progress sidecar. No-op when no RA session is active.
        #[cfg(feature = "retroachievements")]
        self.load_ra_game();
        self.show_music_player();
        if let Some(gfx) = self.gfx.as_ref() {
            gfx.window.set_title(&window_title(&self.rom_label));
        }
        // v1.0.0 — record the ROM in the File -> Recent MRU list and surface a
        // status toast. Resuming from a user pause is intentional: loading a ROM
        // is an explicit "start playing this" gesture.
        self.config.recent_roms.add(path.to_path_buf());
        if self.ui.paused {
            self.set_paused(false);
        }
        self.apply_audio_gain();
        let loaded = format!("Loaded: {}", self.rom_label);
        // An EPSM game's drum notice goes with it: one status line at a time.
        // A save that is not used comes first: until v3.8.2 "Loaded" replaced it.
        self.ui.set_status(match (save_notice, rhythm_notice) {
            (Some(notice), _) => StatusMessage::error(notice),
            (None, Some(notice)) => {
                crate::ui_shell::StatusMessage::info(format!("{loaded}. {notice}"))
            }
            (None, None) => crate::ui_shell::StatusMessage::success(loaded),
        });
        // After the "Loaded" status, so a failed save's error replaces it
        // (#719 review), and before the Vs. notice, which is added to either.
        self.save_config_or_warn();
        self.ui.also_say(vs_notice);
        eprintln!("rustynes: loaded {}", path.display());
    }

    /// v2.9.9 (NF-16) — the FDS key `start_nes` bound before
    /// `finish_start_nes` runs (the first game, so nothing else is running).
    /// The lock is released before the caller reads the cheat file.
    #[cfg(not(target_arch = "wasm32"))]
    fn bound_fds_key(&self) -> Option<[u8; 32]> {
        self.emu.lock().fds_disk_sha256
    }

    /// v1.6.0 — load the persisted cheat list for the console about to be
    /// installed: apply every ENABLED Game Genie code to `nes`, seed the
    /// debugger's cheat panel with both lists + the per-ROM persistence
    /// context, and return the enabled raw RAM cheats for the caller to store
    /// in `EmuCore::raw_cheats` under the install lock. Native-only — the wasm32
    /// build has no filesystem, so no cheats are persisted there (the
    /// in-memory panel still works).
    ///
    /// v2.9.8 — runs on the console BEFORE it is installed (it was
    /// `apply_cheats_for_current_rom`, run after), so the codes are in force
    /// from the first frame the emulation thread can produce, as the raw list's
    /// own comment always claimed. With no data directory it returns an empty
    /// list, where the old function returned early and left the PREVIOUS
    /// game's raw cheats armed against the new one.
    #[cfg(not(target_arch = "wasm32"))]
    fn load_rom_cheats(
        &mut self,
        nes: &mut Nes,
        fds_key: Option<[u8; 32]>,
    ) -> Vec<crate::cheats::RawCheat> {
        let Some(dir) = self.data_dir.as_ref() else {
            return Vec::new();
        };
        // v2.9.9 (NF-17) — keyed on the save identity, which for an FDS disk
        // is the pristine image (`fds_key`, from `build_fds_nes`), so a disk
        // save does not lose the cheat file.
        let rom_sha256 = crate::emu::save_identity(nes, fds_key);
        let loaded = crate::cheats::load(dir, &rom_sha256);
        nes.clear_genie_codes();
        for entry in &loaded.genie {
            if entry.enabled
                && let Err(e) = nes.add_genie_code(&entry.code)
            {
                eprintln!("rustynes: cheat {} skipped: {e}", entry.code);
            }
        }
        // v1.7.0 — the per-frame raw-cheat list from this ROM's enabled entries,
        // so they apply from frame 1 (before the panel's first pull).
        let raw = loaded.raw.iter().filter(|c| c.enabled).cloned().collect();
        if let Some(debugger) = self.debugger.as_mut() {
            debugger.set_cheat_persist(dir.clone(), rom_sha256, loaded.genie, loaded.raw);
        }
        raw
    }

    /// What to say of a config file, or entries in it, that could not be read, if there
    /// are any. Which ones, and why, is in the log.
    #[cfg(not(target_arch = "wasm32"))]
    fn unread_config_notice(&self) -> Option<StatusMessage> {
        if self.config.kept_file.is_some() {
            return Some(StatusMessage::error(
                "config.toml is damaged and no copy could be made; settings will not be saved",
            ));
        }
        let unread = self.config.unread_entries();
        (unread > 0).then(|| {
            StatusMessage::error(format!(
                "config.toml: entries that could not be read, left as they are: {unread}"
            ))
        })
    }

    /// v2.1.9 B6 — per-game shader preset. A named preset in the per-game
    /// overlay is resolved against the user preset bank (then the built-ins)
    /// and applied to the live shader stack, so a game can auto-select a CRT
    /// look on load. Presentation-only: `None` / unknown-name applies nothing,
    /// so the default load path stays byte-identical (and the core untouched).
    /// For the menu load and, since v3.8.2, the ROM given on the command line. Also
    /// since v3.8.2 it holds for that game only ([`Config::set_game_stack`]).
    #[cfg(not(target_arch = "wasm32"))]
    fn apply_per_game_shader(&mut self, per_game: Option<&crate::per_game::PerGameConfig>) {
        let stack = per_game
            .and_then(|c| c.shader_preset.as_deref())
            .and_then(|name| self.config.graphics.shader_presets.resolve(name));
        if self.config.set_game_stack(stack)
            && let Some(gfx) = self.gfx.as_mut()
        {
            gfx.set_stack_ntsc_knobs(Self::ntsc_knobs_from(&self.config.graphics));
            Self::apply_post_process(gfx, &self.config.graphics);
        }
    }

    /// Whether a redraw needs the HD inputs, so that the lock-free framebuffer
    /// handoff, which carries only the picture, will not do. v3.8.2 (S4.4): the
    /// Builder counts too. With the emulation thread and no pack loaded it was
    /// never shown a frame, and captured nothing.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    fn hd_in_use(&self) -> bool {
        self.hd_compositor.is_some()
            || self
                .hd_pack_builder
                .as_ref()
                .is_some_and(crate::hdpack_builder::HdPackBuilder::active)
    }

    /// Copy what the HD-pack compositor and the HD-Pack Builder read of the
    /// presented frame: the per-pixel tile sources, the 8 KiB of tiles and, for a
    /// pack, the memory its conditions watch (a finite set the pack declares;
    /// every peek is free of side effects). Both render branches call it with the
    /// emulator lock held. It does nothing while neither is in use, and it is the
    /// one place that turns the produce-time capture on and off.
    ///
    /// v3.8.2 (S4.4) — one function for both: the branch taken with a tool panel
    /// open had left the Builder out.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    fn snapshot_hd_inputs(
        emu: &mut crate::emu::EmuCore,
        (comp, building): (Option<&crate::hdpack::HdCompositor>, bool),
        tiles: &mut Vec<rustynes_core::rustynes_ppu::HdTileSource>,
        chr: &mut HdTileData,
        watched: &mut crate::hdpack::WatchedMemory,
        scroll: &mut (i32, i32),
        shown: &mut HdShown,
    ) {
        let wanted = comp.is_some() || building;
        emu.set_hd_capture(wanted);
        let Some(nes) = emu.nes.as_mut().filter(|_| wanted) else {
            return;
        };
        // A picture put there without a capture, by a loaded state, is one more to draw.
        shown.new |= Self::refresh(&mut shown.picture, &emu.present_fb);
        // v1.8.9 — the frame's BG scroll, for parallax `<background>` layers.
        let now = nes.hd_bg_scroll();
        // v1.8.9 — the CHR of the visible frame, in step with `present_fb` and the tile
        // sources, so run-ahead doesn't flicker animated tiles; a live peek before the
        // first capture lands. v1.3.0 E1 — and the watched memory, of the same frame.
        let seen = &emu.hd_seen;
        if seen.captured {
            // Whatever is captured is shown, so the inputs, 3.4 MB of them, need no
            // comparing: this runs under the emulator lock.
            shown.new |= core::mem::replace(&mut shown.taken, seen.taken) != seen.taken;
            if !shown.new {
                return;
            }
            shown.frame = seen.frame;
            *scroll = seen.scroll;
            chr.bytes.clone_from(&seen.chr);
            chr.ids.clone_from(&seen.ids);
            watched.clone_from(&seen.watched);
            tiles.clone_from(&seen.tiles);
        } else {
            let frame = nes.frame();
            shown.new |= core::mem::replace(&mut shown.frame, frame) != frame;
            shown.new |= core::mem::replace(scroll, now) != now;
            shown.new |= Self::refresh(tiles, nes.hd_tile_source());
            shown.new |= Self::refresh(&mut chr.ids, nes.hd_tile_content_ids());
            shown.new |= crate::emu::EmuCore::peek_chr(&mut chr.bytes, nes);
            if let Some(comp) = comp {
                shown.new |=
                    crate::emu::EmuCore::peek_watched(comp.watched_addresses(), watched, nes);
            }
        }
    }

    /// Make `to` the same as `from`; whether it was not.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    fn refresh<T: Copy + PartialEq>(to: &mut Vec<T>, from: &[T]) -> bool {
        if to == from {
            return false;
        }
        to.clear();
        to.extend_from_slice(from);
        true
    }

    /// Run the HD-pack compositor on the captured frame, for both render
    /// branches; the size of its picture, or `None` for the stock one. Call it
    /// with the emulator lock released: this is the heavy part.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    fn composite_hd_frame(
        comp: Option<&mut crate::hdpack::HdCompositor>,
        (picture, tiles): (&[u8], &[rustynes_core::rustynes_ppu::HdTileSource]),
        chr: &HdTileData,
        watched: &crate::hdpack::WatchedMemory,
        scroll: (i32, i32),
        shown: &mut HdShown,
    ) -> Option<(u32, u32)> {
        // Both buffers whole, or nothing: with no game there is a black picture
        // and no tile sources, and the compositor indexes one by the other.
        let pixels = (NES_W * NES_H) as usize;
        if tiles.len() != pixels || picture.len() != pixels * 4 {
            shown.drawn = None;
            return None;
        }
        let Some(comp) = comp else {
            // The builder's frame: captured, and nothing to draw. Left `new`, it would be
            // copied again at every redraw.
            (shown.new, shown.drawn) = (false, None);
            return None;
        };
        // v3.8.2 (S3.9) — a redraw that shows what the last one did keeps its picture:
        // every second one at 120 Hz, and all of them while the game is paused. Its size
        // cannot have changed: that is the pack's scale and `<overscan>`, fixed in
        // `HdCompositor::new`, and another pack forgets what was shown. The player's own
        // overscan is applied by `Gfx`, at every present.
        if !shown.new && shown.drawn.is_some() {
            return Some(comp.dimensions());
        }
        (shown.new, shown.drawn) = (false, Some(shown.frame));
        shown.pictures += 1;
        #[allow(clippy::cast_possible_truncation)] // it counts round, as the pack's own did
        comp.set_frame_number(shown.frame as u32);
        comp.set_frame_scroll(scroll.0, scroll.1);
        comp.composite_fetched(picture, tiles, chr.fetched(), watched);
        Some(comp.dimensions())
    }

    /// v3.8.2 (S4.3) — take the HD pack away, picture and music together. The
    /// saved per-ROM mapping is not touched.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    fn drop_hd_pack(&mut self) {
        self.hd_compositor = None;
        self.hd_shown.forget();
        self.present_hd_tiles.clear();
        self.present_chr_snapshot = HdTileData::default();
        {
            let mut emu = self.emu.lock();
            emu.drop_hd_pack();
            // Every change of game comes through here.
            if let Some(builder) = self.hd_pack_builder.as_mut() {
                builder.rom_changed(emu.nes.as_ref().map(rustynes_core::Nes::rom_sha256));
            }
            // On again, before the next frame can run, if the Builder records on.
            emu.set_hd_capture(self.hd_in_use());
        }
    }

    /// v1.2.0 beta.2 (Workstream C3) — load the HD-pack configured for the
    /// current ROM (if any) into a compositor, after taking the last game's away.
    /// With no entry for the loaded ROM's hash the default presentation is
    /// byte-identical.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    fn maybe_load_hd_pack_for_rom(&mut self) {
        self.drop_hd_pack();
        let key = {
            let guard = self.emu.lock();
            let Some(nes) = guard.nes.as_ref() else {
                return;
            };
            crate::save_state::hex_sha256(nes.rom_sha256())
        };
        let Some(path) = self.config.graphics.hd_packs.get(&key).cloned() else {
            return;
        };
        self.load_hd_pack_from_path(&path);
    }

    /// v3.8.2 (S3.1) — make the emulator's HD capture match whether anything
    /// uses it: a loaded pack or the recording builder. Call it after either
    /// changes. The present path repeats it under its own lock before reading,
    /// so this one is what stops the work when nothing takes that path: with no
    /// pack the frame comes from the lock-free handoff.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    fn sync_hd_capture(&self) {
        self.emu.lock().set_hd_capture(self.hd_in_use());
    }

    /// v1.2.0 C3 — open a folder/zip picker, load the HD-pack, and persist the
    /// per-ROM mapping. Native + feature-gated.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    fn load_hd_pack_dialog(&mut self) {
        let has_rom = self.emu.lock().nes.is_some();
        if !has_rom {
            self.ui.set_status(crate::ui_shell::StatusMessage::new(
                "Load a ROM before loading an HD pack".to_string(),
                egui::Color32::from_rgb(230, 180, 90),
                std::time::Duration::from_secs(4),
            ));
            return;
        }
        // Accept either a pack folder (containing hires.txt) or a .zip archive.
        let picked = crate::dialogs::FileDialog::new()
            .set_title("Select HD-pack folder or .zip")
            .add_filter("HD pack archive", &["zip"])
            .pick_folder()
            .or_else(|| {
                crate::dialogs::FileDialog::new()
                    .set_title("Select HD-pack .zip")
                    .add_filter("HD pack archive", &["zip"])
                    .pick_file()
            });
        let Some(path) = picked else {
            return;
        };
        if self.load_hd_pack_from_path(&path) {
            // Persist the per-ROM mapping.
            let key = {
                let guard = self.emu.lock();
                guard
                    .nes
                    .as_ref()
                    .map(|n| crate::save_state::hex_sha256(n.rom_sha256()))
            };
            if let Some(key) = key {
                self.config.graphics.hd_packs.insert(key, path);
                self.save_config_or_warn();
            }
        }
    }

    /// v1.2.0 C3 — load a pack from an explicit path into the compositor and
    /// surface the result. Returns `true` on success.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    fn load_hd_pack_from_path(&mut self, path: &Path) -> bool {
        if let Some(pack) = crate::hdpack::HdPack::load(path) {
            let rules = pack.rule_count();
            let scale = pack.scale();
            // v1.6.0 H — HD audio: decode the pack's `<bgm>`/`<sfx>` OGG tracks
            // (folder packs only — a `.zip` pack's audio is a future extension)
            // and install a frontend-side mixer on the shared `EmuCore`. The
            // mixer is an OUTPUT-ONLY tap; `None` (no audio decls / a zip pack /
            // all tracks failed to decode) leaves the audio path byte-identical.
            let audio_tracks = if path.is_dir() {
                let rate = self.audio.as_ref().map_or(44_100, |a| a.sample_rate);
                crate::hd_audio::decode_tracks_from_folder(path, pack.audio_decls(), rate)
            } else {
                Vec::new()
            };
            let track_count = audio_tracks.len();
            let comp = crate::hdpack::HdCompositor::new(pack);
            {
                let rate = self.audio.as_ref().map_or(44_100, |a| a.sample_rate);
                self.emu.lock().set_hd_pack(
                    crate::hd_audio::HdAudioMixer::new(audio_tracks, rate),
                    comp.watched_addresses().to_vec(),
                );
            }
            self.hd_compositor = Some(comp);
            self.hd_shown.forget();
            self.sync_hd_capture();
            let audio_note = if track_count > 0 {
                format!(", {track_count} audio tracks")
            } else {
                String::new()
            };
            self.ui
                .set_status(crate::ui_shell::StatusMessage::success(format!(
                    "HD pack loaded: {rules} tiles, {scale}x{audio_note}"
                )));
            true
        } else {
            self.drop_hd_pack();
            self.ui.set_status(crate::ui_shell::StatusMessage::new(
                "No usable hires.txt rules found in HD pack".to_string(),
                egui::Color32::from_rgb(230, 90, 90),
                std::time::Duration::from_secs(4),
            ));
            false
        }
    }

    /// v1.2.0 C3 — unload the active HD-pack and drop the per-ROM mapping.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    fn unload_hd_pack(&mut self) {
        // v1.6.0 H — the HD-audio mixer too, so the audio path returns to
        // byte-identical stock output.
        self.drop_hd_pack();
        let key = {
            let guard = self.emu.lock();
            guard
                .nes
                .as_ref()
                .map(|n| crate::save_state::hex_sha256(n.rom_sha256()))
        };
        // The success status first, so a failed save's error replaces it.
        self.ui.set_status(crate::ui_shell::StatusMessage::success(
            "HD pack unloaded".to_string(),
        ));
        if let Some(key) = key
            && self.config.graphics.hd_packs.remove(&key).is_some()
        {
            self.save_config_or_warn();
        }
    }

    /// v1.7.0 "Forge" G5 — start recording an HD-pack STARTER pack from live
    /// play. The recorder observes the per-frame tile-source + CHR snapshot in
    /// the present path (output-only) and accumulates the distinct tiles the
    /// game draws. No-op if already recording or no ROM is loaded.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    fn hd_pack_builder_start(&mut self) {
        if self.hd_pack_builder.is_some() {
            return;
        }
        let rom = self.emu.lock().nes.as_ref().map(|nes| *nes.rom_sha256());
        let Some(rom) = rom else {
            self.ui.set_status(crate::ui_shell::StatusMessage::error(
                "Load a ROM before building an HD pack".to_string(),
            ));
            return;
        };
        self.hd_pack_builder = Some(crate::hdpack_builder::HdPackBuilder::new(rom));
        self.sync_hd_capture();
        self.ui.set_status(StatusMessage::info(
            "HD-Pack Builder recording — play through the scenes you want to capture".to_string(),
        ));
    }

    /// v1.7.0 "Forge" G5 — stop the HD-Pack Builder and write the captured
    /// `hires.txt` + `tiles.png` starter pack to a folder the user picks. No-op
    /// if not recording.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    fn hd_pack_builder_stop(&mut self) {
        let Some(builder) = self.hd_pack_builder.as_ref() else {
            return;
        };
        let tiles = builder.tile_count();
        if tiles == 0 {
            self.hd_pack_builder = None;
            self.sync_hd_capture();
            self.ui.set_status(crate::ui_shell::StatusMessage::error(
                "HD-Pack Builder captured no tiles (was anything rendered?)".to_string(),
            ));
            return;
        }
        let mut dialog = crate::dialogs::FileDialog::new().set_file_name("MyHdPack");
        if let Some(d) = self.data_dir.clone() {
            dialog = dialog.set_directory(d);
        }
        let dir = dialog.pick_folder();
        // v3.8.2 — a cancelled save asks before it throws the capture away. Where
        // no such dialog can be shown the answer is "no".
        let discard = dir.is_none()
            && crate::dialogs::MessageDialog::new()
                .set_title("HD-Pack Builder")
                .set_description(format!("Discard the {tiles} captured tile(s)?"))
                .set_buttons(crate::dialogs::MessageButtons::YesNo)
                .show()
                == crate::dialogs::MessageDialogResult::Yes;
        self.finish_hd_pack(dir.as_deref(), discard);
    }

    /// Write the captured tiles to `dir`, or with none chosen keep recording, or
    /// `discard` them. v3.8.2 (S4.4) — the capture is let go only once it is
    /// written or given up: a cancelled dialog or a full disk used to lose it.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    fn finish_hd_pack(&mut self, dir: Option<&Path>, discard: bool) {
        let Some(builder) = self.hd_pack_builder.as_ref() else {
            return;
        };
        // It waits while another game is loaded.
        let kept = if builder.active() {
            "still recording"
        } else {
            "the capture is kept"
        };
        let status = match dir.map(|dir| (dir, builder.write_pack(dir))) {
            Some((dir, Ok(n))) => {
                self.hd_pack_builder = None;
                StatusMessage::success(format!("HD pack written: {n} tile(s) -> {}", dir.display()))
            }
            Some((_, Err(e))) => {
                StatusMessage::error(format!("HD-Pack Builder write failed, {kept}: {e}"))
            }
            None if discard => {
                self.hd_pack_builder = None;
                StatusMessage::info("HD-Pack Builder capture discarded".to_string())
            }
            None => StatusMessage::info(format!("HD-Pack Builder: nothing saved, {kept}")),
        };
        self.sync_hd_capture();
        self.ui.set_status(status);
    }

    /// Per-ROM FDS writable-disk save directory (`<data_dir>/fds-saves/`).
    /// Returns `None` if no data dir is available.
    #[cfg(not(target_arch = "wasm32"))]
    fn fds_saves_dir(&self) -> Option<PathBuf> {
        self.data_dir.as_ref().map(|d| d.join("fds-saves"))
    }

    /// The on-disk path of the `.fds.sav` writable-disk file for a given disk
    /// SHA-256 (`<data_dir>/fds-saves/<hex>.fds.sav`). `None` if no data dir.
    #[cfg(not(target_arch = "wasm32"))]
    fn fds_save_path(&self, rom_sha256: &[u8; 32]) -> Option<PathBuf> {
        self.fds_saves_dir().map(|d| {
            d.join(format!(
                "{}.fds.sav",
                crate::save_state::hex_sha256(rom_sha256)
            ))
        })
    }

    /// Resolve the FDS BIOS (`disksys.rom`) bytes.
    ///
    /// Uses the configured [`crate::config::FdsConfig::bios_path`] when it
    /// points at a readable 8 KiB file. Otherwise prompts the user once via an
    /// `rfd` file dialog, validates the selection is exactly 8 KiB, and
    /// persists the chosen path to the config file. Returns `None` (with a
    /// clear status message) when the user cancels or the file is the wrong
    /// size, so the caller can abort the load without crashing. Native-only.
    #[cfg(not(target_arch = "wasm32"))]
    fn resolve_fds_bios(&mut self) -> Option<Vec<u8>> {
        // 1) Try the configured path first.
        if let Some(path) = self.config.fds.bios_path.clone() {
            match crate::bounded_read::read(&path) {
                Ok(bytes) if bytes.len() == FDS_BIOS_SIZE => return Some(bytes),
                Ok(bytes) => eprintln!(
                    "rustynes: configured FDS BIOS {} is {} bytes (expected {FDS_BIOS_SIZE}); re-prompting",
                    path.display(),
                    bytes.len()
                ),
                Err(e) => eprintln!(
                    "rustynes: configured FDS BIOS {} unreadable ({e}); re-prompting",
                    path.display()
                ),
            }
        }

        // 2) Prompt for it.
        let Some(path) = crate::dialogs::FileDialog::new()
            .set_title("Select Famicom Disk System BIOS (disksys.rom)")
            .add_filter("FDS BIOS", &["rom", "bin"])
            .pick_file()
        else {
            eprintln!("rustynes: FDS BIOS selection cancelled; cannot load disk image");
            return None;
        };
        let bytes = match crate::bounded_read::read(&path) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("rustynes: failed to read FDS BIOS {}: {e}", path.display());
                return None;
            }
        };
        if bytes.len() != FDS_BIOS_SIZE {
            eprintln!(
                "rustynes: FDS BIOS {} is {} bytes; the disksys.rom BIOS must be exactly {FDS_BIOS_SIZE} bytes",
                path.display(),
                bytes.len()
            );
            return None;
        }
        // Persist the validated path so we never prompt again.
        self.config.fds.bios_path = Some(path.clone());
        if let Err(e) = self.save_config() {
            eprintln!("rustynes: could not persist FDS BIOS path: {e}");
        } else {
            eprintln!("rustynes: FDS BIOS path saved -> {}", path.display());
        }
        Some(bytes)
    }

    /// Construct an FDS `Nes` from `disk_bytes` (+ a resolved BIOS), preferring
    /// any persisted writable-disk `.fds.sav` so prior in-game writes carry
    /// over. On success, returns the console with the ORIGINAL disk image's
    /// SHA-256, which the caller binds with `EmuCore::bind_fds_save` at the
    /// install (v2.9.9: no longer written to the core here, while the previous
    /// game still runs), so the `.fds.sav` and the game's save identity stay
    /// keyed by the same hash even though the running `Nes` may have been
    /// reloaded from the saved bytes. Returns `None` (logging) if BIOS
    /// resolution is cancelled or the disk/BIOS fails to parse. Native-only
    /// (filesystem + rfd).
    #[cfg(not(target_arch = "wasm32"))]
    fn build_fds_nes(&mut self, disk_bytes: &[u8], sample_rate: u32) -> Option<FdsBoot> {
        use std::io::ErrorKind::{NotADirectory, NotFound};
        let bios = self.resolve_fds_bios()?;
        // Build from the ORIGINAL disk first so `rom_sha256()` reports the
        // canonical hash; that is the key under which the `.fds.sav` is stored.
        let nes = match Nes::from_disk_with_sample_rate(disk_bytes, &bios, sample_rate) {
            Ok(n) => n,
            Err(e) => {
                eprintln!("rustynes: failed to load FDS disk image: {e}");
                return None;
            }
        };
        let original_sha = *nes.rom_sha256();

        // If a writable-disk save exists, reload the `Nes` from the SAVED
        // (already-modified) `.fds` bytes so prior in-game writes persist. The
        // saved image is a full `.fds` container, so this is the simplest
        // correct restore. We keep `fds_disk_sha256` = the original hash so the
        // save keeps the same on-disk key, and (v2.9.9, NF-17) the console
        // reports that hash as its `rom_sha256` too, so a disk save does not
        // move the game's slots, cheats, movies, netplay or per-game keys.
        let (mut keep_save, mut notice) = (false, None);
        let path = self.fds_save_path(&original_sha);
        let saved = path.as_deref().map(crate::bounded_read::read);
        if let (Some(path), Some(Err(e))) = (&path, &saved)
            && !matches!(e.kind(), NotFound | NotADirectory)
        {
            // Not the same as no save: the game's first write would put the disk as
            // it was bought over the player's file, which a rename does without
            // asking that file's permissions.
            eprintln!(
                "rustynes: the disk save {} cannot be read, and will not be written: {e}",
                path.display()
            );
            keep_save = true;
            notice = Some(format!(
                "Disk save could not be read; this session will not save: {e}"
            ));
        }
        if let (Some(path), Some(Ok(saved))) = (path, saved) {
            // A save with fewer sides is a damaged one, though it parses (v3.8.4).
            let boot = nes.check_disk_save(&saved).and_then(|()| {
                crate::emu::boot_saved_disk(&saved, &bios, sample_rate, original_sha)
            });
            match boot {
                Ok(n) => {
                    eprintln!("rustynes: restored FDS writable disk from save");
                    return Some(FdsBoot {
                        nes: n,
                        pristine: original_sha,
                        keep_save: false,
                        notice: None,
                    });
                }
                Err(e) => {
                    // v3.8.2 — the game's next disk write replaces it, so a copy is
                    // kept. Without one it may be the player's only save: then
                    // nothing writes it while this game runs.
                    eprintln!("rustynes: FDS save corrupt ({e}); starting from the original disk");
                    notice = Some(match crate::atomic_write::set_aside(&path, &saved) {
                        Ok(_) => "The disk save is damaged; the game starts from the original disk (a copy is kept beside it)".to_owned(),
                        Err(e) => {
                            eprintln!(
                                "rustynes: no copy of {} could be made, and it will not be written: {e}",
                                path.display()
                            );
                            keep_save = true;
                            format!("Disk save is damaged and no copy could be made; this session will not save: {e}")
                        }
                    });
                }
            }
        }
        Some(FdsBoot {
            nes,
            pristine: original_sha,
            keep_save,
            notice,
        })
    }

    /// The once-per-produced-frame host I/O: flush the FDS writable disk
    /// (v2.2.0; a `disk_is_dirty()` check when clean or non-FDS) and the
    /// cartridge's battery RAM (v2.7.3, FE-01; compared once a second), and
    /// reopen a dead audio stream (v2.7.3, DESK-04; retried every 2 s).
    #[cfg(not(target_arch = "wasm32"))]
    fn per_frame_host_io(&mut self) {
        self.flush_fds_save(false);
        self.flush_battery();
        self.recover_audio();
        #[cfg(feature = "av-record")]
        self.collect_ended_av();
    }

    /// v2.7.3 (FE-01) — the periodic battery write. The copy is taken under a
    /// brief lock and written with it RELEASED: `write_atomic` fsyncs, and
    /// holding the emulator across that stalled the emulation thread for as
    /// long as the disk took (review on #551).
    #[cfg(not(target_arch = "wasm32"))]
    fn flush_battery(&mut self) {
        self.write_battery(false);
    }

    /// The write that is due, or with `now` any there is.
    #[cfg(not(target_arch = "wasm32"))]
    fn write_battery(&mut self, now: bool) {
        let Some(mut write) = self.emu.lock().battery_due_write(now) else {
            return;
        };
        let result = write.write();
        let notice = self.emu.lock().battery_written(write, &result);
        if let Some(notice) = notice {
            self.ui.set_status(StatusMessage::error(notice));
        }
    }

    /// v2.7.3 (frontend audit DESK-04) — when the audio stream has died
    /// (device unplugged, Bluetooth dropped, audio server restarted), rebuild
    /// it over the same queue, at most once every two seconds. Before this,
    /// audio stayed silent until the app was restarted.
    #[cfg(not(target_arch = "wasm32"))]
    fn recover_audio(&mut self) {
        if let Some(audio) = self.audio.as_mut()
            && audio.stream_failed()
            && audio.try_reopen()
        {
            self.ui
                .set_status(StatusMessage::info("Audio output reconnected"));
        }
    }

    /// Write the FDS writable disk to its `.fds.sav` if a write is due (see
    /// [`crate::emu::EmuCore::fds_due_write`]): `force` checks now (a disk
    /// swap, quit), otherwise the check runs once a second. v2.9.9 (NF-16):
    /// the copy is taken under a brief lock and written with it RELEASED, as
    /// the battery is -- `write_atomic` fsyncs, and this used to run after
    /// every produced frame with the emulation thread waiting on the lock.
    #[cfg(not(target_arch = "wasm32"))]
    fn flush_fds_save(&mut self, force: bool) {
        let Some(write) = self.emu.lock().fds_due_write(force) else {
            return;
        };
        let result = write.write();
        let notice = self.emu.lock().fds_written(&write, &result);
        if let Some(notice) = notice {
            self.ui.set_status(StatusMessage::error(notice));
        }
    }

    /// Cycle the inserted FDS disk side: ejected -> side 0 -> side 1 -> ... ->
    /// wrap back to ejected. A no-op for non-FDS games. Flushes any pending
    /// writes to the `.fds.sav` (native) before swapping so they aren't lost.
    fn cycle_disk_side(&mut self) {
        let next = self.emu.lock().next_disk_side();
        if let Some(next) = next {
            self.set_disk_side(next);
        }
    }

    /// v3.2.0 — swipe `code` through the Datach barcode reader and report the
    /// outcome on the status line. The core validates the digits again at its
    /// boundary; a refusal there (malformed code, no reader) is shown, never
    /// silently dropped. Callers have already asked `session_policy`.
    fn scan_barcode(&mut self, code: &str) {
        let result = {
            let mut guard = self.emu.lock();
            let emu = &mut *guard;
            let Some(nes) = emu.nes.as_mut() else {
                return;
            };
            let r = nes.scan_barcode(code);
            // v3.5.0 — no longer clears the history timeline: a `.rnm`
            // records the scan since format 7 (`ExtraInput::barcode`), and the
            // history viewer captures it through `FrameInput::held_on`, so a
            // clip spanning it replays it. (Cleared from v3.2.0, `CodeRabbit`
            // on #604, while a movie could not carry it.)
            r
        };
        let message = match result {
            Ok(()) => StatusMessage::info(crate::tf!(ShellBarcodeScanned, code)),
            Err(rustynes_core::BarcodeScanError::Malformed(e)) => {
                StatusMessage::error(crate::ui_shell::barcode_error_text(e))
            }
            Err(e) => StatusMessage::error(e.to_string()),
        };
        self.ui.set_status(message);
    }

    /// v3.7.4 (IN-3) — run one Data Recorder transport call on the loaded
    /// console. Callers have already asked `session_policy`.
    fn tape_control(&self, f: impl FnOnce(&mut Nes)) {
        let mut guard = self.emu.lock();
        if let Some(nes) = guard.nes.as_mut() {
            f(nes);
        }
    }

    /// v3.7.4 (IN-3) — pick a WAV and put it on the tape (attaching the
    /// recorder). A file the loader cannot read is reported, never half-loaded.
    #[cfg(not(target_arch = "wasm32"))]
    fn tape_load_wav(&mut self) {
        let Some(path) = crate::dialogs::FileDialog::new()
            .add_filter("WAV tape", &["wav"])
            .pick_file()
        else {
            return;
        };
        // Refuse a file larger than any one-hour tape before reading it.
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > MAX_TAPE_WAV_BYTES) {
            self.ui.set_status(StatusMessage::error(
                "Tape load failed: the file is larger than a one-hour tape".to_string(),
            ));
            return;
        }
        let message = match std::fs::read(&path) {
            Err(e) => StatusMessage::error(format!("Tape load failed: {e}")),
            Ok(bytes) => {
                let mut guard = self.emu.lock();
                match guard.nes.as_mut().map(|nes| nes.tape_load_wav(&bytes)) {
                    None => return,
                    Some(Ok(())) => StatusMessage::info(format!(
                        "Tape loaded: {}",
                        path.file_name()
                            .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
                    )),
                    Some(Err(e)) => StatusMessage::error(format!("Tape load failed: {e}")),
                }
            }
        };
        self.ui.set_status(message);
    }

    /// v3.7.4 (IN-3) — save the tape (with any recording in progress) as a
    /// WAV.
    #[cfg(not(target_arch = "wasm32"))]
    fn tape_save_wav(&mut self) {
        let wav = self.emu.lock().nes.as_ref().and_then(Nes::tape_to_wav);
        let Some(wav) = wav else {
            return;
        };
        let Some(path) = crate::dialogs::FileDialog::new()
            .add_filter("WAV tape", &["wav"])
            .set_file_name("tape.wav")
            .save_file()
        else {
            return;
        };
        let message = match crate::atomic_write::write_atomic(&path, &wav) {
            Ok(()) => StatusMessage::info("Tape saved".to_string()),
            Err(e) => StatusMessage::error(format!("Tape save failed: {e}")),
        };
        self.ui.set_status(message);
    }

    /// v1.8.9 — insert a specific FDS disk side (`Some(i)`) or eject (`None`) — the
    /// Multi-Disk submenu's direct counterpart to [`Self::cycle_disk_side`] (a
    /// multi-disk game prompts "insert side N"). An out-of-range side is ignored.
    /// Since v3.5.0 a movie records the swap and the history timeline keeps
    /// it (`EmuCore::swap_disk`; it cleared the timeline under
    /// `T-HISTORY-DISK-SWAP`, v3.3.0 to v3.4.x).
    #[cfg_attr(
        target_arch = "wasm32",
        allow(clippy::needless_pass_by_ref_mut) // the desktop's half needs it
    )]
    fn set_disk_side(&mut self, side: Option<usize>) {
        // Flush before swapping so an in-progress write isn't lost across the
        // eject. Native-only (the wasm build has no `.fds.sav` filesystem).
        #[cfg(not(target_arch = "wasm32"))]
        self.flush_fds_save(true);
        let Some(count) = self.emu.lock().swap_disk(side) else {
            return; // no FDS game, or a stale menu click past the side count.
        };
        match side {
            Some(s) => eprintln!("rustynes: FDS disk -> Side {}/{count}", s + 1),
            None => eprintln!("rustynes: FDS disk ejected"),
        }
    }

    /// Drain any pending gilrs events into the input state. Called once
    /// per pacer iteration. Cheap when no pad is connected — just a hash
    /// lookup of the connected-devices list. Native-only (gilrs);
    /// wasm32 uses browser gamepad/keyboard events.
    #[cfg(not(target_arch = "wasm32"))]
    fn pump_gamepad(&mut self) {
        let Some(gilrs) = self.gamepad.as_mut() else {
            return;
        };
        // v1.0.0 — surface controller hot-plug as a status toast. The events
        // were previously consumed silently; collect any to report after the
        // drain so the toast set can borrow `self.ui` without the gilrs borrow.
        let mut hotplug: Option<&'static str> = None;
        while let Some(ev) = gilrs.next_event() {
            match ev.event {
                gilrs::EventType::Connected => hotplug = Some("Controller connected"),
                gilrs::EventType::Disconnected => hotplug = Some("Controller disconnected"),
                _ => {}
            }
            self.input.handle_gamepad_event(ev.id, &ev.event);
            // If the input rebind modal is listening for a pad button,
            // feed the event there so it can capture the binding.
            if let Some(debugger) = self.debugger.as_mut() {
                debugger.maybe_capture_gamepad(&ev.event);
            }
        }
        if let Some(msg) = hotplug {
            self.ui.set_status(StatusMessage::info(msg));
        }
    }

    /// Save state to a filesystem slot. Native-only; wasm32 uses the
    /// `localStorage` path in `wasm.rs` (F1).
    #[cfg(not(target_arch = "wasm32"))]
    fn handle_save_state(&mut self, slot: u8) -> Result<(), String> {
        // Snapshot under a short lock; the file write runs with it dropped.
        // v2.9.7 (`T-PS-dual-savestate`): `save_state_blob` covers a Vs.
        // DualSystem cabinet too (both consoles, one "RVSD" container); before,
        // F1 with a cabinet loaded returned here and saved nothing.
        let snapshot = self.emu.lock().save_state_blob();
        let Some((rom_sha256, blob)) = snapshot else {
            return Err("No game loaded".into());
        };
        let Some(dir) = self.data_dir.as_ref() else {
            eprintln!("rustynes: no data directory available; save state skipped");
            return Err("No data directory".into());
        };
        match save_state::save_to_slot(dir, &rom_sha256, slot, &blob) {
            Ok(path) => {
                eprintln!("rustynes: saved state -> {}", path.display());
                // Whatever asked for it, the open window shows the new save.
                self.save_states_ui.invalidate_slot(slot);
                Ok(())
            }
            Err(e) => {
                eprintln!("rustynes: save state failed: {e}");
                Err(format!("Save state failed: {e}"))
            }
        }
    }

    /// Load state from a filesystem slot. Native-only (see
    /// [`Self::handle_save_state`]).
    #[cfg(not(target_arch = "wasm32"))]
    fn handle_load_state(&self, slot: u8) -> Result<(), String> {
        // Read the ROM key under a short lock; the file read runs with it
        // dropped; the restore takes a second short lock. v2.9.7: the key and
        // the restore both cover a Vs. DualSystem cabinet.
        let Some(rom_sha256) = self.emu.lock().loaded_rom_sha256() else {
            return Err("No game loaded".into());
        };
        let Some(dir) = self.data_dir.as_ref() else {
            eprintln!("rustynes: no data directory available; load state skipped");
            return Err("No data directory".into());
        };
        match save_state::load_from_slot(dir, &rom_sha256, slot) {
            Ok(blob) => {
                // Bind first so the emu lock drops before the log line.
                let restored = self.emu.lock().restore_state_blob(&blob);
                match restored {
                    Ok(()) => {
                        eprintln!("rustynes: loaded state from slot {slot}");
                        Ok(())
                    }
                    // A state from v2.9.7 or earlier lands here, and its
                    // message says why it is refused.
                    Err(e) => {
                        eprintln!("rustynes: restore failed: {e}");
                        Err(format!("State refused: {e}"))
                    }
                }
            }
            Err(e) => {
                eprintln!("rustynes: load state failed: {e}");
                Err(format!("Load state failed: {e}"))
            }
        }
    }

    /// v2.9.8 — put a save / load outcome on the status line: `ok` on
    /// success, the handler's own message (which names a refused state's
    /// reason) on failure. Every native save and load site goes through this,
    /// so none can report a success it did not have.
    #[cfg(not(target_arch = "wasm32"))]
    fn report_state_result(&mut self, result: Result<(), String>, ok: String) {
        self.ui.set_status(match result {
            Ok(()) => StatusMessage::success(ok),
            Err(e) => StatusMessage::error(e),
        });
    }

    /// The game's picture as it is now ([`crate::emu::EmuCore::picture`]).
    #[cfg(not(target_arch = "wasm32"))]
    fn game_picture(&self) -> Option<(Vec<u8>, u32, u32)> {
        let layout = &self.config.graphics.dual_screen_layout;
        let layout = crate::gfx::DualLayout::from_config(layout);
        self.emu.lock().picture(layout)
    }

    /// v1.0.0 — capture the current framebuffer to a PNG under
    /// `<data_dir>/screenshots/<rom>-<utc>.png` and toast the path. Native-only
    /// (the wasm build has no filesystem; the menu item is gated out there).
    #[cfg(not(target_arch = "wasm32"))]
    fn take_screenshot(&mut self) {
        // Copy the framebuffer under a brief lock; the encode + write run with
        // the guard dropped.
        let Some((frame, width, height)) = self.game_picture() else {
            self.ui
                .set_status(StatusMessage::info("Screenshot: no ROM loaded"));
            return;
        };
        let Some(dir) = self.data_dir.as_ref() else {
            self.ui
                .set_status(StatusMessage::info("Screenshot: no data directory"));
            return;
        };
        let shots = dir.join("screenshots");
        if let Err(e) = std::fs::create_dir_all(&shots) {
            eprintln!("rustynes: screenshot dir create failed: {e}");
            self.ui
                .set_status(StatusMessage::info("Screenshot failed (mkdir)"));
            return;
        }
        // Build a filesystem-safe stem from the ROM label + a UTC timestamp.
        let stem: String = self
            .rom_label
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let path = shots.join(format!("{stem}-{secs}.png"));
        match encode_png_rgba(&frame, width, height) {
            Ok(png) => match crate::atomic_write::write_atomic(&path, &png) {
                Ok(()) => {
                    eprintln!("rustynes: screenshot -> {}", path.display());
                    self.ui.set_status(StatusMessage::success(format!(
                        "Screenshot saved: {}",
                        path.display()
                    )));
                }
                Err(e) => {
                    eprintln!("rustynes: screenshot write failed: {e}");
                    self.ui
                        .set_status(StatusMessage::info("Screenshot failed (write)"));
                }
            },
            Err(e) => {
                eprintln!("rustynes: screenshot encode failed: {e}");
                self.ui
                    .set_status(StatusMessage::info("Screenshot failed (encode)"));
            }
        }
    }

    /// v1.0.0 — copy the current framebuffer to the system clipboard as a raw
    /// RGBA8 image (the NES's native 256x240, or a cabinet's two), in addition to the
    /// save-to-PNG path. Native-only (the wasm build has no `arboard` / system
    /// clipboard for images; the menu item is gated out there). Reuses the same
    /// brief-lock framebuffer grab as [`Self::take_screenshot`]. The `arboard`
    /// error path is handled with a toast — it never panics.
    #[cfg(not(target_arch = "wasm32"))]
    fn screenshot_to_clipboard(&mut self) {
        // Copy the framebuffer under a brief lock; the clipboard set runs with
        // the guard dropped.
        let Some((frame, width, height)) = self.game_picture() else {
            self.ui
                .set_status(StatusMessage::info("Clipboard: no ROM loaded"));
            return;
        };
        // `arboard` wants the bytes as `Cow<[u8]>`; the picture is already
        // tightly-packed RGBA8.
        let image = arboard::ImageData {
            width: width as usize,
            height: height as usize,
            bytes: std::borrow::Cow::Owned(frame),
        };
        // v1.5.0 I1 — use the PERSISTENT clipboard handle (lazily created). On
        // X11 / Wayland the clipboard content lives in the owning process, so a
        // throwaway `Clipboard` dropped at the end of this function would clear
        // the image immediately (the original no-op bug). The session-long
        // `App.clipboard` keeps us available to serve paste requests.
        if self.clipboard.is_none() {
            match arboard::Clipboard::new() {
                Ok(cb) => self.clipboard = Some(cb),
                Err(e) => {
                    eprintln!("rustynes: clipboard unavailable: {e}");
                    self.ui
                        .set_status(StatusMessage::info("Clipboard unavailable"));
                    return;
                }
            }
        }
        // SAFETY of the unwrap: just ensured `Some` above (or returned).
        let cb = self
            .clipboard
            .as_mut()
            .expect("clipboard initialized above");
        match cb.set_image(image) {
            Ok(()) => {
                self.ui
                    .set_status(StatusMessage::success("Screenshot copied to clipboard"));
            }
            Err(e) => {
                eprintln!("rustynes: clipboard screenshot failed: {e}");
                self.ui
                    .set_status(StatusMessage::info("Clipboard copy failed"));
            }
        }
    }

    /// Per-ROM movies directory (`<data_dir>/movies/`). Created lazily on
    /// first save. Returns `None` if no data dir is available.
    #[cfg(not(target_arch = "wasm32"))]
    fn movies_dir(&self) -> Option<PathBuf> {
        self.data_dir.as_ref().map(|d| d.join("movies"))
    }

    /// v1.6.0 "Studio" Workstream G — A/V recordings directory
    /// (`<data_dir>/recordings/`). Returns `None` if no data dir is available.
    #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
    fn recordings_dir(&self) -> Option<PathBuf> {
        self.data_dir.as_ref().map(|d| d.join("recordings"))
    }

    /// v1.6.0 "Studio" Workstream G — whether an A/V recording is currently
    /// armed. Always `false` on wasm or a build without the `av-record`
    /// feature (so the menu item / status reporting compile target-agnostically).
    #[must_use]
    #[cfg_attr(
        not(all(not(target_arch = "wasm32"), feature = "av-record")),
        allow(clippy::unused_self, clippy::missing_const_for_fn)
    )]
    fn av_recording_active(&self) -> bool {
        #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
        let active = self.emu.lock().av_recorder.is_some();
        #[cfg(not(all(not(target_arch = "wasm32"), feature = "av-record")))]
        let active = false;
        active
    }

    /// v2.7.3 (SEC-05) — report a background A/V finalize once it is done.
    /// With `wait`, block until it is (the exit path, so a quit does not
    /// abandon ffmpeg half-way and lose the take).
    #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
    fn poll_av_finalize(&mut self, wait: bool) {
        while let Some(at) = self
            .av_finalize
            .iter()
            .position(|f| wait || f.handle.is_finished())
        {
            let AvFinalize {
                handle,
                frames,
                broke_off,
            } = self.av_finalize.remove(at);
            let status = match handle.join() {
                Ok(Ok(crate::av_record::Saved { path, lost })) => {
                    eprintln!(
                        "rustynes: A/V recording -> {} ({frames} frames)",
                        path.display()
                    );
                    broke_off.or(lost).map_or_else(
                        || StatusMessage::success(crate::tf!(AvSaved, path.display())),
                        |why| StatusMessage::error(crate::tf!(AvSavedUpTo, why, path.display())),
                    )
                }
                Ok(Err(e)) => {
                    eprintln!("rustynes: A/V recording finalize failed: {e}");
                    StatusMessage::error(crate::tf!(AvFailed, e))
                }
                Err(_) => {
                    eprintln!("rustynes: A/V recording finalize thread panicked");
                    StatusMessage::error(crate::tf!(AvFailed, "?"))
                }
            };
            self.ui.set_status(status);
            // A quit may have waited for this.
            if self.leaving == Some(leave_ops::Leave::Quit) {
                self.settle_leaving();
            }
        }
    }

    /// v3.8.3 — end the A/V recording under way, if there is one, and see to one that has
    /// ended by itself: its game went, or a write failed. Both are encoded.
    #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
    fn finish_av_recording(&mut self) {
        let (ended, running) = {
            let mut emu = self.emu.lock();
            (emu.take_ended_av_recording(), emu.av_recorder.take())
        };
        self.av_armed = false;
        for (recorder, why) in ended {
            self.encode_av(recorder, why);
        }
        if let Some(recorder) = running {
            self.encode_av(recorder, None);
        }
    }

    /// v3.8.3 — see to an A/V recording that has ended by itself. Asked after every frame,
    /// so without a recording it does not go near the emulator lock.
    #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
    fn collect_ended_av(&mut self) {
        if !self.av_armed {
            return;
        }
        let ended = {
            let mut emu = self.emu.lock();
            self.av_armed = emu.av_recorder.is_some();
            emu.take_ended_av_recording()
        };
        for (recorder, why) in ended {
            self.encode_av(recorder, why);
        }
    }

    /// Encode `recorder` on a thread of its own. v2.7.3 (SEC-05): `stop` waits for ffmpeg
    /// to mux, seconds to minutes for a long take, and it used to freeze the window for
    /// the whole encode. `broke_off` is why the recording ended early, if it did.
    #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
    fn encode_av(&mut self, recorder: crate::av_record::AvRecorder, broke_off: Option<String>) {
        use std::sync::{Arc, Mutex, PoisonError};
        let frames = recorder.frames();
        // Not moved into the thread: one that does not start would drop it, and its files.
        let ours = Arc::new(Mutex::new(Some(recorder)));
        let theirs = Arc::clone(&ours);
        let status = match std::thread::Builder::new()
            .name("av-finalize".into())
            .spawn(move || {
                let mut slot = theirs.lock().unwrap_or_else(PoisonError::into_inner);
                let recorder = slot.take().expect("nobody else takes it");
                drop(slot);
                recorder.stop()
            }) {
            Ok(handle) => {
                let status = broke_off.as_ref().map_or_else(
                    || StatusMessage::info(crate::t!(AvFinishing)),
                    |why| StatusMessage::error(crate::tf!(AvBrokeOff, why)),
                );
                self.av_finalize.push(AvFinalize {
                    handle,
                    frames,
                    broke_off,
                });
                status
            }
            Err(e) => {
                let mut slot = ours.lock().unwrap_or_else(PoisonError::into_inner);
                let why = e.to_string();
                let why = slot.take().map_or_else(|| why.clone(), |r| r.give_up(&why));
                eprintln!("rustynes: A/V recording finalize thread failed: {why}");
                StatusMessage::error(crate::tf!(AvFailed, why))
            }
        };
        self.ui.set_status(status);
    }

    /// v1.6.0 "Studio" Workstream G — toggle A/V recording (native).
    ///
    /// **Start**: open a `.mp4` / `.mkv` save dialog, then arm an
    /// [`crate::av_record::AvRecorder`] (an `ffmpeg`-piped video + audio
    /// recorder) keyed to the loaded ROM's region frame rate + the audio device
    /// sample rate. If `ffmpeg` is absent the arm fails gracefully with a toast
    /// and emulation continues untouched. **Stop**: finalize the in-progress
    /// recording (flush, close the pipe, wait for `ffmpeg` to mux) and toast the
    /// output path. The recorder is a READ-ONLY tap on the produced framebuffer
    /// + drained audio — it never advances the emulator, so determinism holds.
    #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
    fn handle_av_record_toggle(&mut self) {
        use crate::av_record::{AvParams, AvRecorder};
        if self.av_recording_active() {
            self.finish_av_recording();
            return;
        }
        // One that has just ended by itself comes first.
        self.collect_ended_av();
        // Two takes do not share files (v3.8.3), but one with the same name would end up
        // under the other, whichever is encoded first.
        if !self.av_finalize.is_empty() {
            self.ui.set_status(StatusMessage::info(
                "A/V recording: still finishing the previous recording",
            ));
            return;
        }

        // Start path: need a loaded ROM. Capture the region frame duration +
        // sample rate under a brief lock; the dialog + spawn run unlocked.
        let frame_nanos = {
            let guard = self.emu.lock();
            if guard.nes.is_none() {
                drop(guard);
                self.ui
                    .set_status(StatusMessage::info("A/V recording: no ROM loaded"));
                return;
            }
            guard.frame_duration.as_nanos()
        };
        // Exact rational fps = 1e9 / frame_nanos (drift-free over a long take).
        let fps_num: u32 = 1_000_000_000;
        let fps_den: u32 = u32::try_from(frame_nanos).unwrap_or(16_639_267);
        let sample_rate = self.audio.as_ref().map_or(44_100, |a| a.sample_rate);

        let dir = self.recordings_dir();
        if let Some(d) = dir.as_ref() {
            let _ = std::fs::create_dir_all(d);
        }
        // Filesystem-safe default name from the ROM label + a UTC timestamp.
        let stem: String = self
            .rom_label
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        // v2.1.9 — GIF (animated, video-only) and WAV (audio-only) join the A/V
        // containers; the chosen extension selects the pipeline in
        // `av_record::ffmpeg_args` (Container::from_path).
        let mut dialog = crate::dialogs::FileDialog::new()
            .add_filter("Video (MP4/MKV)", &["mp4", "mkv"])
            .add_filter("Animated GIF", &["gif"])
            .add_filter("Audio (WAV)", &["wav"])
            .set_file_name(format!("{stem}-{secs}.mp4"));
        if let Some(d) = dir {
            dialog = dialog.set_directory(d);
        }
        let Some(out_path) = dialog.save_file() else {
            eprintln!("rustynes: A/V recording cancelled");
            return;
        };

        // Codec-depth options (encoder / CRF / preset / audio bitrate). The
        // v1.8.9 — read the persisted codec-depth picker (Settings -> Recording).
        // Unknown ids fall back to the defaults (H.264 / CRF 18 / veryfast / 192k),
        // reproducing the prior fixed pipeline.
        let rec = &self.config.recording;
        let opts = crate::av_record::AvRecordOptions::from_parts(
            &rec.video_codec,
            rec.crf,
            &rec.preset,
            rec.audio_bitrate_k,
        )
        .with_audio_offset_ms(rec.audio_offset_ms);
        let params = AvParams::new(out_path.clone(), sample_rate, fps_num, fps_den, opts);
        match AvRecorder::start(params) {
            Ok(recorder) => {
                self.emu.lock().av_recorder = Some(recorder);
                self.av_armed = true;
                eprintln!("rustynes: A/V recording armed -> {}", out_path.display());
                self.ui.set_status(StatusMessage::success(format!(
                    "Recording A/V to {}",
                    out_path.display()
                )));
            }
            Err(e) => {
                eprintln!("rustynes: A/V recording could not start: {e}");
                self.ui.set_status(StatusMessage::info(
                    "A/V recording unavailable (no ffmpeg?)",
                ));
            }
        }
    }

    /// `F6` — toggle TAS movie recording (native).
    ///
    /// **Start**: power-cycle the running `Nes` and begin recording from
    /// that fresh power-on (the most portable start point). **Stop**:
    /// finish the movie, serialize it, and prompt for a `.rnm` save path
    /// via the rfd dialog. No-op if no ROM is loaded.
    #[cfg(not(target_arch = "wasm32"))]
    fn handle_movie_record_toggle(&mut self) {
        if self.emu.lock().movie.is_recording() {
            // Finish under a short lock; the (blocking) rfd save dialog runs
            // with the guard dropped.
            let finished = self.race_change_picture(crate::emu::EmuCore::finish_recording);
            // Now, not at the next turn of the event loop: the dialog holds that up,
            // and the emulation thread plays on.
            self.give_back_genie_codes();
            if let Some(movie) = finished {
                self.deliver_movie(movie);
            }
        } else {
            if self.refuse_movie_action(false) || self.offer_kept_movie() {
                return;
            }
            let mut guard = self.emu.lock();
            // v3.7.0 — no recording over live ROM edits
            // (`EmuCore::recording_refusal`).
            if let Some(why) = guard.recording_refusal() {
                drop(guard);
                eprintln!("rustynes: movie record refused: {why}");
                self.ui
                    .set_status(StatusMessage::error(format!("Recording refused: {why}")));
                return;
            }
            // v3.4.0 (`T-RA-HARDCORE`) — a recording captures the core's Game
            // Genie codes and holds them every frame. Hardcore runs every frame
            // without them (`EmuCore::produce_one_frame`), but a Reset or Power
            // Cycle re-applies the panel's list between frames, so a recording
            // started then would carry codes its run never had and replay
            // differently. Start it without them.
            let hardcore = crate::session_policy::hardcore::refuses(
                HardcoreFeature::Cheats,
                self.ra_hardcore_blocks(),
            );
            // v2.9.0 — the recording starts from cleared save RAM, which must
            // not reach the `.sav` (`EmuCore::start_sandboxed_session`).
            let began = guard.start_sandboxed_session(|emu| {
                // v3.6.2 — the options configured now, not the ones the last
                // produced frame applied (`EmuCore::prepare_power_on_recording`).
                emu.prepare_power_on_recording();
                let Some(nes) = emu.nes.as_mut() else {
                    return false;
                };
                if hardcore {
                    nes.clear_genie_codes();
                }
                // v3.8.2 — attested whatever run-ahead is set to: while a movie
                // records, no frame runs ahead (`EmuCore::effective_run_ahead`).
                emu.movie.start_recording_power_on(nes, true);
                true
            });
            if !began {
                drop(guard);
                self.refuse_for_unwritten_save();
                return;
            }
            // Reset frame pacing so the power-cycle's first frame is due now.
            guard.next_frame_time = Some(Instant::now());
            eprintln!("rustynes: movie recording started (power-on)");
        }
    }

    /// v3.8.3 — whether a movie key has to be refused, and say why on the screen. The
    /// menu greys these cases, and the keys did not ask: F7 and F8 during a recording
    /// threw it away without a word. `over_recording`: this would end one.
    #[cfg(not(target_arch = "wasm32"))]
    fn refuse_movie_action(&mut self, over_recording: bool) -> bool {
        // v2.3.0 — movies and netplay are mutually exclusive.
        let why = if self.netplay.is_active() {
            crate::t!(MovieRefusedNetplay)
        } else {
            let emu = self.emu.lock();
            if emu.dual.is_some() {
                crate::t!(MovieRefusedCabinet)
            } else if emu.nes.is_none() {
                crate::t!(MovieRefusedNoGame)
            // (A race has its own answer: `EmuCore::session_refusal`.)
            } else if over_recording && emu.movie.is_recording() && !emu.race.is_active() {
                crate::t!(MovieRefusedRecording)
            } else {
                return false;
            }
        };
        eprintln!("rustynes: {why}");
        self.ui.set_status(StatusMessage::info(why));
        true
    }

    /// `F7` — toggle TAS movie playback (native).
    ///
    /// **Start**: open a `.rnm` file via the rfd dialog, deserialize it,
    /// seek the running `Nes` to the movie's start point, and begin
    /// playback (the movie's input overrides live input). **Stop**: end
    /// playback and return control to live input.
    #[cfg(not(target_arch = "wasm32"))]
    fn handle_movie_play_toggle(&mut self) {
        if self.emu.lock().movie.is_playing() {
            let mut guard = self.emu.lock();
            let emu = &mut *guard;
            emu.movie.stop_playback(emu.nes.as_mut());
            eprintln!("rustynes: movie playback stopped");
            return;
        }
        if self.refuse_movie_action(true) {
            return;
        }
        // v3.4.0 — RA hardcore prohibits recorded-input playback.
        if self.refuse_hardcore(HardcoreFeature::MoviePlayback) {
            return;
        }
        let Some(path) = crate::dialogs::FileDialog::new()
            .add_filter("RustyNES movie", &["rnm"])
            .set_directory(self.movies_dir().unwrap_or_else(|| PathBuf::from(".")))
            .pick_file()
        else {
            return;
        };
        let bytes = match crate::bounded_read::read(&path) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("rustynes: movie open failed {}: {e}", path.display());
                self.ui
                    .set_status(StatusMessage::error(crate::tf!(MovieNotOpened, e)));
                return;
            }
        };
        let movie = match rustynes_core::Movie::deserialize(&bytes) {
            Ok(m) => m,
            Err(e) => {
                // v2.9.8: on screen, not only on stderr. A movie from before
                // this release is refused HERE, and its message says to
                // re-record it; the release notes promise the player sees it.
                eprintln!("rustynes: movie parse failed {}: {e}", path.display());
                self.ui
                    .set_status(StatusMessage::error(format!("Movie refused: {e}")));
                return;
            }
        };
        let mut guard = self.emu.lock();
        if guard.nes.is_none() {
            eprintln!("rustynes: movie play: no ROM loaded");
            return;
        }
        // v3.7.0 (#646 review) — no playback over live ROM edits.
        if let Some(why) = guard.session_refusal() {
            drop(guard);
            eprintln!("rustynes: movie play refused: {why}");
            self.ui
                .set_status(StatusMessage::error(format!("Playback refused: {why}")));
            return;
        }
        let total = movie.len();
        // v2.9.0 — the seek replaces the save RAM with the movie's, which
        // must not reach the `.sav` (`EmuCore::start_sandboxed_session`).
        let mut seek_error = None;
        let began = guard.start_sandboxed_session(|emu| {
            // Review round 9 on #640: the player's options are captured
            // below and put back when playback stops, so take the
            // configured ones, as every other paused capture does.
            emu.sync_idle_player_options();
            let Some(nes) = emu.nes.as_mut() else {
                return false;
            };
            if let Err(e) = emu.movie.start_playback(nes, movie) {
                eprintln!("rustynes: movie seek failed: {e}");
                seek_error = Some(e);
                return false;
            }
            true
        });
        if !began {
            drop(guard);
            if let Some(e) = seek_error {
                self.ui
                    .set_status(StatusMessage::error(format!("Movie refused: {e}")));
            } else {
                self.refuse_for_unwritten_save();
            }
            return;
        }
        // The seek (power-cycle or restore) reset emulator state; restart
        // the frame clock so the first replayed frame is due now.
        guard.next_frame_time = Some(Instant::now());
        eprintln!(
            "rustynes: movie playback started ({total} frames) from {}",
            path.display()
        );
    }

    /// `F8` — branch the current state into a new recording (native).
    ///
    /// Stops any in-progress playback and begins recording a new movie
    /// from `nes`'s current state (an embedded save-state start point), so
    /// the user can diverge from a replayed run and record their own
    /// continuation. No-op if no ROM is loaded.
    #[cfg(not(target_arch = "wasm32"))]
    fn handle_movie_branch(&mut self) {
        if self.refuse_movie_action(true) {
            return;
        }
        if self.offer_kept_movie() {
            return;
        }
        let mut guard = self.emu.lock();
        // v3.7.0 — no recording over live ROM edits
        // (`EmuCore::recording_refusal`).
        if let Some(why) = guard.recording_refusal() {
            drop(guard);
            eprintln!("rustynes: movie branch refused: {why}");
            self.ui
                .set_status(StatusMessage::error(format!("Recording refused: {why}")));
            return;
        }
        let emu = &mut *guard;
        // v3.6.2 (Antigravity on #640) — from idle, the options configured
        // now; under playback the movie's own (`sync_idle_player_options`).
        emu.sync_idle_player_options();
        let Some(nes) = emu.nes.as_mut() else {
            eprintln!("rustynes: movie branch: no ROM loaded");
            return;
        };
        // v3.4.0 — no Game Genie code in a hardcore recording (see the
        // power-on path).
        if crate::session_policy::hardcore::refuses(
            HardcoreFeature::Cheats,
            self.ra_hardcore_blocks(),
        ) {
            nes.clear_genie_codes();
        }
        emu.movie.start_recording_branch(nes, true);
        eprintln!("rustynes: movie branch — recording from current state");
    }

    /// v3.8.0 — say that a session did not start because the game's save could
    /// not be written, if that is why ([`EmuCore::start_sandboxed_session`]).
    fn refuse_for_unwritten_save(&mut self) {
        if self.emu.lock().save_is_unwritten() {
            let why = format!("Not started: {}", crate::emu::SAVE_UNWRITTEN);
            eprintln!("rustynes: {why}");
            self.ui.set_status(StatusMessage::error(why));
        }
    }

    /// v3.8.0 — take the console for a netplay session: every one begins here
    /// ([`crate::emu::claim_for_netplay`]). `None` with the reason said, and the
    /// game running on, when it cannot be had.
    #[cfg(not(target_arch = "wasm32"))]
    fn claim_for_netplay(&mut self) -> Option<rustynes_netplay::SessionIdentity> {
        // A session this would have replaced goes on, and keeps its pause.
        let in_session = self.netplay.is_active();
        let claimed = crate::emu::claim_for_netplay(&self.emu, &|on| {
            self.pause_emu_thread_for_netplay(on || in_session);
        });
        match claimed {
            Ok(identity) => {
                // v3.8.3 — a session cannot be paused, and paced past the player's pause;
                // but the sound went on standing still, for good. The pause comes back if
                // no session comes of this (`Self::end_netplay`), unless it was the lost
                // focus that paused.
                if self.ui.paused {
                    self.paused_before_netplay = !self.auto_paused;
                    self.auto_paused = false;
                    self.set_paused(false);
                }
                Some(identity)
            }
            Err(why) => {
                self.refuse_netplay(why);
                None
            }
        }
    }

    /// v3.8.3 — say on the screen why no netplay session starts. Most of the reasons were
    /// on stderr only, and the button looked dead.
    #[cfg(not(target_arch = "wasm32"))]
    fn refuse_netplay(&mut self, why: &str) {
        eprintln!("rustynes: netplay refused: {why}");
        self.ui
            .set_status(StatusMessage::error(crate::tf!(NpRefused, why)));
    }

    /// v3.8.3 — the one way out of netplay on the desktop: the Leave button, a save that
    /// cannot be written, closing the game, opening another, and the end of the program all
    /// come through here, and nothing else calls [`crate::netplay_ui::NetplayUi::leave`].
    ///
    /// Until then the session has the console, also one that failed: the game stands still,
    /// and what is set waits. A session that takes another's place has it from that one, so
    /// nothing ends between the two.
    #[cfg(not(target_arch = "wasm32"))]
    fn end_netplay(&mut self) {
        if !self.netplay.is_active() {
            return;
        }
        self.netplay.leave();
        // Before the emulation thread has the game again: it ran some frames of a game that
        // was to stay paused, with the settings of the session.
        self.apply_what_netplay_held_back();
        if std::mem::take(&mut self.paused_before_netplay) {
            // Hardcore has no say: this is the pause of before, and no frame has run since.
            self.now_paused(true);
        }
        // v2.8.0 Phase 5 increment 3 — netplay released: resume the
        // emulation thread (single-player produce returns to it). The
        // thread also re-bases its pacer from `next_frame_time`.
        #[cfg(feature = "emu-thread")]
        if let Some(thread) = self.emu_thread.as_ref() {
            self.emu.lock().next_frame_time = Some(Instant::now());
            thread.control().set_netplay_paused(false);
        }
        // Clear the HUD back to Idle.
        if let Some(debugger) = self.debugger.as_mut() {
            debugger.set_netplay_status(netplay_status_view(&self.netplay.status()));
        }
    }

    /// v3.8.0 — leave a netplay session that cannot go on because the game's
    /// save could not be written, before it replaces the save RAM.
    #[cfg(not(target_arch = "wasm32"))]
    fn leave_netplay_for_unwritten_save(&mut self) {
        self.end_netplay();
        self.refuse_for_unwritten_save();
    }

    /// v2.9.9 (NF-12) — save a recording that a ROM install or Close ROM
    /// ended (`EmuCore::end_movie_session`), through the same path a stopped
    /// recording takes: the `.rnm` save dialog natively, a download in the
    /// browser. A no-op when nothing was interrupted. Called after the install
    /// lock is released, so the (blocking) native dialog never holds it.
    fn deliver_interrupted_recording(&mut self) {
        #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
        self.collect_ended_av();
        let Some(movie) = self.emu.lock().take_interrupted_recording() else {
            return;
        };
        self.ui.set_status(StatusMessage::info(format!(
            "Movie recording ended by the ROM change ({} frames)",
            movie.len()
        )));
        #[cfg(not(target_arch = "wasm32"))]
        self.deliver_movie(movie);
        #[cfg(target_arch = "wasm32")]
        save_movie_wasm(&movie);
    }

    /// Ask for the `.rnm` file a recording goes to (native). Defaults the directory to
    /// `<data_dir>/movies/`.
    #[cfg(not(target_arch = "wasm32"))]
    fn ask_for_movie_file(&self) -> Option<PathBuf> {
        let dir = self.movies_dir();
        if let Some(d) = dir.as_ref() {
            // Best-effort: create the movies dir so the dialog opens there.
            let _ = std::fs::create_dir_all(d);
        }
        let mut dialog = crate::dialogs::FileDialog::new()
            .add_filter("RustyNES movie", &["rnm"])
            .set_file_name("movie.rnm");
        if let Some(d) = dir {
            dialog = dialog.set_directory(d);
        }
        dialog.save_file()
    }

    /// v1.6.0 B1 — import an external TAS movie (FCEUX `.fm2` / `BizHawk` `.bk2`)
    /// and begin playback against the running ROM.
    ///
    /// `.fm2` is flat text; `.bk2` is a ZIP whose `Header.txt` + `Input Log.txt`
    /// members are read out and handed to the `no_std` core parser. Both produce
    /// a [`StartPoint::PowerOn`](rustynes_core::StartPoint) movie that replays
    /// from the **canonical movie-import power-on alignment** (a deterministic
    /// zeroed-RAM cold boot via `seek_to_start`), so imports never desync. The
    /// running ROM's SHA-256 is stamped onto the imported movie as its
    /// authoritative identity (the external formats carry only MD5 / SHA-1).
    #[cfg(not(target_arch = "wasm32"))]
    fn handle_movie_import(&mut self) {
        // v2.2.9 "Studio II": every outcome now lands on the on-screen status line
        // (was `eprintln!` to a terminal nobody sees — the "imported a `.bk2` and
        // nothing happened, with no error" NESdev-forum report). A malformed /
        // wrong-order / savestate-anchored movie now tells the user *why*.
        if self.netplay.is_active() {
            self.ui.set_status(StatusMessage::info(
                "Leave netplay before importing a movie",
            ));
            return;
        }
        // v3.4.0 — an import plays the movie back, which RA hardcore prohibits.
        if self.refuse_hardcore(HardcoreFeature::MoviePlayback) {
            return;
        }
        let Some(path) = crate::dialogs::FileDialog::new()
            .add_filter("TAS movie", &["fm2", "bk2", "fcm", "fmv", "vmv"])
            .set_directory(self.movies_dir().unwrap_or_else(|| PathBuf::from(".")))
            .pick_file()
        else {
            return;
        };
        // The imported movie inherits the running ROM's identity, so a ROM must
        // be loaded first. We grab the hash under a short lock, then parse +
        // play under a second lock (the file read + parse hold no lock).
        let rom_sha = {
            let guard = self.emu.lock();
            let Some(nes) = guard.nes.as_ref() else {
                drop(guard);
                self.ui
                    .set_status(StatusMessage::info("Load a ROM before importing a movie"));
                return;
            };
            *nes.rom_sha256()
        };
        let movie = match Self::parse_movie_file(&path, rom_sha) {
            Ok(m) => m,
            Err(e) => {
                self.ui
                    .set_status(StatusMessage::info(format!("Movie import failed: {e}")));
                return;
            }
        };
        let total = movie.len();
        {
            let mut guard = self.emu.lock();
            // v3.7.0 (#646 review) — no playback over live ROM edits.
            if let Some(why) = guard.session_refusal() {
                drop(guard);
                eprintln!("rustynes: movie import refused: {why}");
                self.ui
                    .set_status(StatusMessage::error(format!("Playback refused: {why}")));
                return;
            }
            // v2.9.0 — see `EmuCore::start_sandboxed_session`.
            let mut seek_error = None;
            let began = guard.start_sandboxed_session(|emu| {
                // Review round 9 on #640: see `handle_movie_play_toggle`.
                emu.sync_idle_player_options();
                let Some(nes) = emu.nes.as_mut() else {
                    return false;
                };
                if let Err(e) = emu.movie.start_playback(nes, movie) {
                    seek_error = Some(e);
                    return false;
                }
                true
            });
            if !began {
                drop(guard);
                if let Some(e) = seek_error {
                    self.ui.set_status(StatusMessage::info(format!(
                        "Movie import failed (wrong ROM?): {e}"
                    )));
                } else {
                    self.refuse_for_unwritten_save();
                }
                return;
            }
            guard.next_frame_time = Some(Instant::now());
        }
        self.ui.set_status(StatusMessage::success(format!(
            "Movie playing ({total} frames)"
        )));
    }

    /// Parse a `.fm2` / `.bk2` movie file into a [`Movie`], stamping `rom_sha` as
    /// its identity. `.bk2` ZIP handling stays frontend-side (the core stays
    /// `no_std`); the text members are parsed by the core.
    #[cfg(not(target_arch = "wasm32"))]
    fn parse_movie_file(
        path: &std::path::Path,
        rom_sha: [u8; 32],
    ) -> Result<rustynes_core::Movie, String> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        match ext.as_str() {
            "bk2" => {
                let bytes = crate::bounded_read::read(path).map_err(|e| e.to_string())?;
                let (header, input_log) = Self::read_bk2_members(&bytes)?;
                let (movie, _meta) =
                    rustynes_core::bk2_interop::import_bk2(&header, &input_log, rom_sha)
                        .map_err(|e| e.to_string())?;
                Ok(movie)
            }
            // v1.7.0 "Forge" G4 — legacy binary TAS containers. Each is a small
            // binary header + per-frame input; the core parses bytes -> Movie and
            // reuses the canonical power-on alignment (so replay is bit-identical).
            "fcm" | "fmv" | "vmv" | "mc2" => {
                let bytes = crate::bounded_read::read(path).map_err(|e| e.to_string())?;
                let (movie, _meta) = match ext.as_str() {
                    "fcm" => rustynes_core::import_fcm(&bytes, rom_sha),
                    "fmv" => rustynes_core::import_fmv(&bytes, rom_sha),
                    "vmv" => rustynes_core::import_vmv(&bytes, rom_sha),
                    // `.mc2` is a PC Engine format, not NES — rejected cleanly.
                    _ => rustynes_core::import_mc2(&bytes, rom_sha),
                }
                .map_err(|e| e.to_string())?;
                Ok(movie)
            }
            // `.fm2` (or any other extension): flat text.
            _ => {
                let text = crate::bounded_read::read_to_string(path).map_err(|e| e.to_string())?;
                let (movie, _meta) = rustynes_core::movie_interop::import_fm2(&text, rom_sha)
                    .map_err(|e| e.to_string())?;
                Ok(movie)
            }
        }
    }

    /// Read the `Header.txt` + `Input Log.txt` members out of a `.bk2` ZIP.
    #[cfg(not(target_arch = "wasm32"))]
    fn read_bk2_members(zip_bytes: &[u8]) -> Result<(String, String), String> {
        use std::io::Read as _;
        // A `.bk2`'s text members are small; cap the read so a corrupt / hostile
        // archive can't OOM the host (same guard as the ROM zip path).
        const MAX_MEMBER_BYTES: u64 = 64 * 1024 * 1024;
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip_bytes))
            .map_err(|e| format!("not a valid .bk2 zip: {e}"))?;
        let read_member =
            |archive: &mut zip::ZipArchive<_>, name: &str| -> Result<String, String> {
                let f = archive
                    .by_name(name)
                    .map_err(|_| format!(".bk2 missing `{name}`"))?;
                if f.size() > MAX_MEMBER_BYTES {
                    return Err(format!(".bk2 member `{name}` is implausibly large"));
                }
                let mut s = String::new();
                f.take(MAX_MEMBER_BYTES)
                    .read_to_string(&mut s)
                    .map_err(|e| format!(".bk2 member `{name}` read failed: {e}"))?;
                Ok(s)
            };
        let header = read_member(&mut archive, rustynes_core::bk2_interop::BK2_HEADER_MEMBER)?;
        let input_log = read_member(
            &mut archive,
            rustynes_core::bk2_interop::BK2_INPUT_LOG_MEMBER,
        )?;
        Ok((header, input_log))
    }

    /// v1.6.0 B1 / v1.7.0 G4 — export the current recording / loaded movie to an
    /// external TAS movie file. The chosen extension (`.fm2` / `.bk2`) selects the
    /// format; `.bk2` is packed into a ZIP frontend-side. The matching ROM
    /// checksum (MD5 for `.fm2`, SHA-1 for `.bk2`) is recomputed and stamped on so
    /// the movie is verifiable on `TASVideos`.
    #[cfg(not(target_arch = "wasm32"))]
    fn handle_movie_export(&mut self) {
        // Prefer an open, non-empty TAStudio edit — it carries the TAS
        // re-record count (and is the most likely thing a user means by
        // "export" while the piano-roll is up). Else a snapshot of the
        // in-progress recording, else the loaded playback movie.
        //
        // v2.9.9 (NF-20): a SNAPSHOT -- the recording keeps going. This used to
        // end the recording here, before the dialog, so cancelling the export
        // threw the whole recording away.
        let movie = {
            let tas_movie = self
                .debugger
                .as_ref()
                .and_then(crate::debugger::DebuggerOverlay::tas_editor)
                .filter(|ed| !ed.is_empty())
                .and_then(|ed| {
                    let guard = self.emu.lock();
                    guard.nes.as_ref().map(|nes| ed.to_movie(nes))
                });
            tas_movie.or_else(|| {
                let guard = self.emu.lock();
                guard
                    .movie
                    .recording_snapshot()
                    .or_else(|| guard.movie.playing_movie())
            })
        };
        let Some(movie) = movie else {
            eprintln!("rustynes: movie export: nothing to export");
            self.ui
                .set_status(StatusMessage::info("No movie to export"));
            return;
        };
        let dir = self.movies_dir();
        if let Some(d) = dir.as_ref() {
            let _ = std::fs::create_dir_all(d);
        }
        let mut dialog = crate::dialogs::FileDialog::new()
            .add_filter("TAS movie (FCEUX/BizHawk)", &["fm2", "bk2"])
            .set_file_name("movie.bk2");
        if let Some(d) = dir {
            dialog = dialog.set_directory(d);
        }
        let Some(path) = dialog.save_file() else {
            eprintln!("rustynes: movie export cancelled");
            self.ui
                .set_status(StatusMessage::info("Movie export cancelled"));
            return;
        };
        // v1.7.0 "Forge" G4 — recompute the ROM digests the interchange formats
        // verify against (`.fm2` wants an MD5 `romChecksum`, `.bk2` a SHA-1) from
        // the loaded ROM, so an exported RustyNES movie is checkable on TASVideos.
        let hashes = self.movie_rom_hashes();
        if let Err(e) = Self::write_movie_file(&path, &movie, hashes.as_ref()) {
            eprintln!("rustynes: movie export failed {}: {e}", path.display());
            self.ui
                .set_status(StatusMessage::error(format!("Movie export failed: {e}")));
        } else {
            eprintln!(
                "rustynes: exported movie ({} frames) -> {}",
                movie.len(),
                path.display()
            );
            self.ui.set_status(StatusMessage::success(format!(
                "Movie exported ({} frames)",
                movie.len()
            )));
        }
    }

    /// v1.7.0 "Forge" Workstream H9 — export the current `TAStudio` movie's
    /// markers as a `SubRip` (`.srt`) subtitle track, frame-exact at the
    /// region's frame rate, for muxing into an `A/V` dump. Requires the
    /// `TAStudio` editor to be open with at least one named marker; otherwise it
    /// reports and returns.
    #[cfg(not(target_arch = "wasm32"))]
    fn handle_movie_export_subtitles(&mut self) {
        let markers: Vec<(u64, String)> = self
            .debugger
            .as_ref()
            .and_then(crate::debugger::DebuggerOverlay::tas_editor)
            .map_or_default(|editor| {
                editor
                    .markers()
                    .map(|(f, l)| (f as u64, l.to_owned()))
                    .collect()
            });
        if markers.iter().all(|(_, l)| l.trim().is_empty()) {
            self.ui.set_status(StatusMessage::info(
                "Subtitle export: no TAStudio markers to export",
            ));
            return;
        }

        // The region's exact rational frame rate (the A/V recorder convention:
        // fps = 1e9 / frame_nanos). `movie_srt` consumes (num, den) directly.
        let frame_nanos = self.emu.lock().frame_duration.as_nanos();
        let fps_num: u32 = 1_000_000_000;
        let fps_den: u32 = u32::try_from(frame_nanos).unwrap_or(16_639_267);
        // A ~2s tail for the final marker's cue.
        let tail_frames = u64::from(fps_num) / u64::from(fps_den.max(1)) * 2;
        let srt = crate::movie_srt::markers_to_srt(markers, fps_num, fps_den, tail_frames.max(1));

        let dir = self.movies_dir();
        if let Some(d) = dir.as_ref() {
            let _ = std::fs::create_dir_all(d);
        }
        let mut dialog = crate::dialogs::FileDialog::new()
            .add_filter("SubRip subtitles", &["srt"])
            .set_file_name("movie.srt");
        if let Some(d) = dir {
            dialog = dialog.set_directory(d);
        }
        let Some(path) = dialog.save_file() else {
            eprintln!("rustynes: subtitle export cancelled");
            return;
        };
        match crate::atomic_write::write_atomic(&path, srt.as_bytes()) {
            Ok(()) => {
                self.ui.set_status(StatusMessage::success(format!(
                    "Subtitles -> {}",
                    path.display()
                )));
            }
            Err(e) => {
                self.ui
                    .set_status(StatusMessage::error(format!("Subtitle export failed: {e}")));
            }
        }
    }

    /// v1.7.0 "Forge" G4 — recompute the legacy/interchange ROM digests from the
    /// loaded ROM bytes for movie export: the MD5 a `.fm2` `romChecksum` uses and
    /// the SHA-1 a `.bk2` `SHA1` header uses. Returns `None` when no ROM is
    /// loaded. Both are rendered as the lower-case hex the formats expect.
    #[cfg(not(target_arch = "wasm32"))]
    fn movie_rom_hashes(&self) -> Option<MovieRomHashes> {
        use md5::Md5;
        use sha1::Sha1;
        // md-5 / sha1 are on the RustCrypto 0.11 `digest` trait family; pull
        // `Digest` from one of them (NOT `sha2`, which the core keeps on 0.10 for
        // its no_std Sha256) so the `Md5::digest` / `Sha1::digest` calls resolve.
        use sha1::Digest as _;
        if self.rom_bytes.is_empty() {
            return None;
        }
        // `.fm2`'s `romChecksum` convention is `base64:<base64 of the 16 raw MD5
        // bytes>`; `.bk2`'s `SHA1` is lower-case hex.
        let md5_b64 = base64_std(Md5::digest(&self.rom_bytes).as_slice());
        let sha1 = hex::encode(Sha1::digest(&self.rom_bytes));
        Some(MovieRomHashes { md5_b64, sha1 })
    }

    /// v1.7.0 "Forge" Workstream D1 — export the trailing `seconds` of the live
    /// session timeline (the `HistoryViewer` over the rewind ring) as a replayable
    /// `.rnm` clip. The clip starts at the nearest start-anchor at-or-before the
    /// window and replays bit-identically (its `StartPoint` is a real
    /// save-state + the recorded input stream).
    #[cfg(not(target_arch = "wasm32"))]
    ///
    /// v2.9.9 (NF-20): every outcome reaches the status line, not stderr only.
    fn handle_history_export_clip(&mut self, seconds: f64) {
        let movie = {
            let guard = self.emu.lock();
            // The region frame rate (NTSC ~60, PAL/Dendy ~50) for seconds->frames.
            let fps = guard.nes.as_ref().map_or(60.0, |nes| {
                let d = nes.frame_duration().as_secs_f64();
                if d > 0.0 { 1.0 / d } else { 60.0 }
            });
            guard.history.export_last_seconds(seconds, fps)
        };
        let movie = match movie {
            Ok(m) => m,
            Err(e) => {
                eprintln!("rustynes: history clip export: {e}");
                self.ui
                    .set_status(StatusMessage::error(format!("Clip export: {e}")));
                return;
            }
        };
        let dir = self.movies_dir();
        if let Some(d) = dir.as_ref() {
            let _ = std::fs::create_dir_all(d);
        }
        let mut dialog = crate::dialogs::FileDialog::new()
            .add_filter("RustyNES movie", &["rnm"])
            .set_file_name("clip.rnm");
        if let Some(d) = dir {
            dialog = dialog.set_directory(d);
        }
        let Some(path) = dialog.save_file() else {
            eprintln!("rustynes: history clip export cancelled");
            self.ui
                .set_status(StatusMessage::info("Clip export cancelled"));
            return;
        };
        let status = match crate::atomic_write::write_atomic(&path, &movie.serialize()) {
            Ok(()) => {
                eprintln!(
                    "rustynes: exported {:.0}s history clip ({} frames) -> {}",
                    seconds,
                    movie.len(),
                    path.display()
                );
                StatusMessage::success(format!("Clip exported ({} frames)", movie.len()))
            }
            Err(e) => {
                eprintln!(
                    "rustynes: history clip export failed {}: {e}",
                    path.display()
                );
                StatusMessage::error(format!("Clip export failed: {e}"))
            }
        };
        self.ui.set_status(status);
    }

    /// Serialize `movie` to a `.fm2` / `.bk2` file (extension selects the
    /// format). `.bk2` packs the core's two text members into a ZIP. When `hashes`
    /// is supplied, the export carries the matching ROM checksum so the movie is
    /// verifiable on `TASVideos`.
    #[cfg(not(target_arch = "wasm32"))]
    fn write_movie_file(
        path: &std::path::Path,
        movie: &rustynes_core::Movie,
        hashes: Option<&MovieRomHashes>,
    ) -> Result<(), String> {
        // The export file's stem doubles as the ROM/game name the formats record.
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .map(std::string::ToString::to_string);
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext == "fm2" {
            let opts = rustynes_core::movie_interop::Fm2ExportOpts {
                rom_filename: name.map(|n| format!("{n}.nes")),
                rom_checksum_md5: hashes.map(|h| format!("base64:{}", h.md5_b64)),
                rerecord_count: u64::from(movie.rerecord_count),
                ..Default::default()
            };
            let text = rustynes_core::movie_interop::export_fm2(movie, &opts)
                .map_err(|e| e.to_string())?;
            crate::atomic_write::write_atomic(path, text.as_bytes()).map_err(|e| e.to_string())
        } else {
            // `.bk2` (the default): pack the two text members into a ZIP.
            let opts = rustynes_core::bk2_interop::Bk2ExportOpts {
                game_name: name,
                sha1: hashes.map(|h| h.sha1.clone()),
                rerecord_count: u64::from(movie.rerecord_count),
                ..Default::default()
            };
            let parts =
                rustynes_core::bk2_interop::export_bk2(movie, &opts).map_err(|e| e.to_string())?;
            let bytes = Self::pack_bk2_zip(&parts)?;
            crate::atomic_write::write_atomic(path, &bytes).map_err(|e| e.to_string())
        }
    }

    /// Pack a `.bk2`'s `Header.txt` + `Input Log.txt` text members into a ZIP.
    #[cfg(not(target_arch = "wasm32"))]
    fn pack_bk2_zip(parts: &rustynes_core::bk2_interop::Bk2Text) -> Result<Vec<u8>, String> {
        use std::io::Write as _;
        let mut buf = Vec::new();
        {
            let mut w = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            w.start_file(rustynes_core::bk2_interop::BK2_HEADER_MEMBER, opts)
                .map_err(|e| e.to_string())?;
            w.write_all(parts.header.as_bytes())
                .map_err(|e| e.to_string())?;
            w.start_file(rustynes_core::bk2_interop::BK2_INPUT_LOG_MEMBER, opts)
                .map_err(|e| e.to_string())?;
            w.write_all(parts.input_log.as_bytes())
                .map_err(|e| e.to_string())?;
            w.finish().map_err(|e| e.to_string())?;
        }
        Ok(buf)
    }

    /// v1.6.0 "Studio" A2 — lazily start a `TAStudio` session when the window is
    /// first opened on a loaded ROM. No-op if a session is already active or no
    /// ROM is loaded.
    ///
    /// v2.9.0 (NF-10, maintainer decision): the project's frame-0 anchor is a
    /// clean POWER-ON, so opening the panel restarts the game. Until v2.9.0 the
    /// running state became the anchor ("non-destructive: we do not power-cycle
    /// the running game"), while the project still exported as a power-on movie,
    /// which then replayed from somewhere other than what was edited.
    fn ensure_tas_editor(&mut self) {
        use crate::debugger::DebuggerOverlay;
        // Greenzone budget + keyframe spacing for the editing session. 256 MiB
        // holds a generous run of save-states; the editor LRU-evicts past it.
        const TAS_GREENZONE_BUDGET: usize = 256 << 20;
        const TAS_CAPTURE_INTERVAL: usize = 16;

        if self
            .debugger
            .as_ref()
            .is_none_or(DebuggerOverlay::tas_active)
        {
            return; // no overlay to host it, or a session already exists
        }
        // v2.9.0 — opening the panel power-cycles the console, so it must not
        // happen under a session that owns the timeline. A movie being played
        // or recorded would continue from a state it never recorded, and a
        // netplay peer would desync on the spot (Copilot on #561). Recording
        // and playback already refuse to start under netplay; this is the same
        // rule for the one path that also resets the console.
        #[cfg(target_arch = "wasm32")]
        let netplay_active = self
            .browser_netplay
            .as_ref()
            .is_some_and(crate::wasm_netplay::BrowserNetplay::is_active);
        #[cfg(not(target_arch = "wasm32"))]
        let netplay_active = self.netplay.is_active();
        let busy = if netplay_active {
            Some("leave netplay")
        } else if self.replay_interaction_locked() {
            Some("stop the movie")
        } else {
            None
        };
        if let Some(what) = busy {
            self.ui.set_status(StatusMessage::info(format!(
                "TAStudio restarts the game from power-on; {what} first"
            )));
            return;
        }
        // v3.7.0 — a TAStudio project exports a power-on movie of the clean
        // image's identity, so it is a recording: none over live ROM edits
        // (`EmuCore::recording_refusal`).
        let refused = self.emu.lock().recording_refusal();
        if let Some(why) = refused {
            self.ui
                .set_status(StatusMessage::error(format!("TAStudio refused: {why}")));
            return;
        }
        let channel_mask = self.config.audio.channel_mask;
        let channel_gain = self.config.audio.channel_gain;
        let debugger = &mut self.debugger;
        let editor = {
            let mut guard = self.emu.lock();
            let mut editor = None;
            // v2.9.0 — the power-on clears the save RAM, which must not reach
            // the `.sav` (`EmuCore::start_sandboxed_session`).
            let began = guard.start_sandboxed_session(|emu| {
                let Some(nes) = emu.nes.as_mut() else {
                    return false; // no ROM loaded — nothing to anchor on
                };
                // v2.9.0 NF-10 (maintainer decision): anchor on a clean
                // power-on, the state the project's exported power-on movie
                // starts from. Until v2.9.0 this anchored on the RUNNING game,
                // so an export replayed from somewhere other than what was
                // edited. Opening the panel therefore restarts the game, like
                // starting a recording.
                editor = Some(crate::tastudio::TasEditor::new_from_power_on(
                    nes,
                    TAS_GREENZONE_BUDGET,
                    TAS_CAPTURE_INTERVAL,
                ));
                // The power cycle rebuilt the APU at its defaults; re-push the
                // user's per-channel mute mask and gain, as `do_power_cycle`
                // does (output-only; defaults are byte-identical).
                nes.set_apu_channel_mask(channel_mask);
                nes.set_apu_channel_gain(channel_gain);
                // The rest of what `do_power_cycle` does after a cold boot
                // (CodeRabbit on #561): re-apply the enabled Game Genie codes,
                // which the rebuilt console no longer carries, or the Cheats
                // panel shows codes the core does not apply; and drop the
                // stale call stack and access counters.
                if let Some(debugger) = debugger.as_mut() {
                    debugger.reapply_genie_codes(nes);
                    debugger.reset_debug_telemetry();
                }
                // A cold boot restarts the session timeline and the pacing, as
                // `do_power_cycle` and a power-on recording do.
                emu.history.clear();
                emu.reset_lag_frames();
                emu.next_frame_time = Some(Instant::now());
                true
            });
            editor.filter(|_| began)
        };
        let Some(editor) = editor else {
            self.refuse_for_unwritten_save();
            return;
        };
        eprintln!("rustynes: TAStudio opened -- the console restarted from power-on (frame 0)");
        #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
        self.reset_ra();
        if let Some(d) = self.debugger.as_mut() {
            d.set_tas_editor(editor);
        }
    }

    /// v1.6.0 "Studio" A2 — apply the `TAStudio` panel's queued requests after the
    /// egui pass. Edits/seeks touch the `TasEditor` (and, for seek / branch, the
    /// `Nes`) under the emu lock; seeking re-derives state by replaying inputs,
    /// so determinism is preserved (no new non-deterministic surface).
    // One arm for each kind of edit.
    #[allow(clippy::too_many_lines)]
    fn handle_tas_requests(&mut self) {
        use crate::debugger::TasRequest;
        let reqs = match self.debugger.as_mut() {
            Some(d) => d.take_tas_requests(),
            None => return,
        };
        if reqs.is_empty() {
            return;
        }
        // First pass, no lock: the `.rnmproj` file ops open a native dialog
        // (and are no-ops on wasm). Everything else is an editor/`Nes` edit —
        // collect those so we take the emu lock ONCE for the whole batch
        // (drag-paint emits many `SetInput`s per frame; per-request locking
        // would thrash the mutex, mirroring how replay-seek holds it once).
        let mut edits = Vec::with_capacity(reqs.len());
        for req in reqs {
            match req {
                TasRequest::SaveProject => {
                    #[cfg(not(target_arch = "wasm32"))]
                    self.save_tas_project();
                }
                TasRequest::LoadProject => {
                    #[cfg(not(target_arch = "wasm32"))]
                    self.load_tas_project();
                }
                // In its place among the file requests: a name left by a click
                // on Save belongs in the file, and one left by a click on Load
                // to the project being replaced.
                TasRequest::SetBranchText { idx, text } => {
                    let editor = self
                        .debugger
                        .as_mut()
                        .and_then(DebuggerOverlay::tas_editor_mut);
                    if let Some(ed) = editor {
                        ed.set_branch_text(idx, text);
                    }
                }
                edit => edits.push(edit),
            }
        }
        if edits.is_empty() {
            return;
        }
        let mut guard = self.emu.lock();
        let emu = &mut *guard;
        let Some(nes) = emu.nes.as_mut() else { return };
        let Some(ed) = self
            .debugger
            .as_mut()
            .and_then(DebuggerOverlay::tas_editor_mut)
        else {
            return;
        };
        // v2.2.9 "Studio II": track whether any edit mutated the input log /
        // timeline before the cursor, so we can re-derive the running `Nes` with a
        // SINGLE deterministic re-seek after the batch (drag-paint emits many
        // `SetInput`s per frame; per-edit seeks would replay repeatedly). This
        // mirrors the scripting path (`apply_tas_commands`).
        let mut input_dirty = false;
        // An edit of the project alone leaves the console where it is.
        let moved = edits.iter().any(TasRequest::moves_the_console);
        for edit in edits {
            match edit {
                TasRequest::Seek(f) => {
                    // An explicit seek re-derives the `Nes` itself and subsumes any
                    // pending edit re-seek.
                    input_dirty = false;
                    ed.seek(nes, f);
                }
                TasRequest::SetInput { frame, input } => {
                    input_dirty |= ed.set_input(frame, input);
                }
                TasRequest::SetMarker { frame, label } => ed.set_marker(frame, label),
                TasRequest::RemoveMarker(f) => ed.remove_marker(f),
                TasRequest::InsertFrame(f) => {
                    ed.insert_frame(f);
                    input_dirty = true;
                }
                TasRequest::DeleteFrame(f) => {
                    ed.delete_frame(f);
                    input_dirty = true;
                }
                TasRequest::CreateBranch => {
                    // It seeks to the cursor itself, so the branch captures the
                    // state the pending edits lead to.
                    input_dirty = false;
                    ed.create_branch(nes);
                }
                TasRequest::LoadBranch(i) => {
                    // Same ordering: flush pending edits before the load restores a
                    // (different) branch's snapshot, so nothing is silently dropped.
                    if input_dirty {
                        ed.seek(nes, ed.cursor());
                    }
                    input_dirty = false;
                    ed.load_branch(i, nes);
                }
                TasRequest::DeleteBranch(i) => ed.delete_branch(i),
                TasRequest::SaveBranch(i) => {
                    // As for `CreateBranch`; a number with no branch does nothing.
                    if ed.save_branch(i, nes) {
                        input_dirty = false;
                    }
                }
                TasRequest::MergeBranch { from, first, last } => {
                    let changed = ed.merge_timelines(Some(from), None, first..=last);
                    input_dirty |= changed.is_some_and(|n| n > 0);
                }
                TasRequest::StampMacro { start, frames } => {
                    ed.stamp_macro(start, &frames);
                    input_dirty = true;
                }
                // v2.1.10 "Creator Tools" (B8) — set / move / clear the
                // force-greenzone range. The forced frames are captured as the
                // editor next seeks / records across them.
                TasRequest::SetForcedGreenzone(range) => ed.set_forced_greenzone_range(range),
                // Handled in the first pass (outside the lock — they open dialogs).
                TasRequest::SaveProject
                | TasRequest::LoadProject
                | TasRequest::SetBranchText { .. } => {}
            }
        }
        // Flush the batched input/timeline edits with one deterministic re-seek so
        // a piano-roll edit is immediately reflected in the running emulator and the
        // displayed frame. Without this, `SetInput` only mutated the editor's
        // input_log and the `Nes` never re-derived — the "TAStudio inputs do not
        // seem to be connected up to the rest of the program" report from NESdev.
        if input_dirty {
            let cursor = ed.cursor();
            ed.seek(nes, cursor);
        }
        // It has other tiles then than those captured.
        if moved || input_dirty {
            emu.seeked();
        }
    }

    /// v1.6.0 "Studio" A2 — write the active `TAStudio` project to a chosen
    /// `.rnmproj` file (native file dialog).
    #[cfg(not(target_arch = "wasm32"))]
    fn save_tas_project(&mut self) {
        use crate::debugger::DebuggerOverlay;
        let Some(bytes) = self
            .debugger
            .as_mut()
            .and_then(DebuggerOverlay::tas_editor_mut)
            .map(|e| e.to_rnmproj())
        else {
            return;
        };
        // A project the loader would refuse is not written (v3.5.1 review):
        // the two share `MAX_TAS_PROJECT`.
        if bytes.len() as u64 > crate::bounded_read::MAX_TAS_PROJECT {
            // On screen as well as on stderr (CodeRabbit on #630).
            self.ui
                .set_status(crate::ui_shell::StatusMessage::error(format!(
                    "TAStudio project is over the {} MiB limit; not saved",
                    crate::bounded_read::MAX_TAS_PROJECT / (1024 * 1024)
                )));
            eprintln!(
                "rustynes: TAStudio project is {} bytes, over the {} MiB a project may be; not saved",
                bytes.len(),
                crate::bounded_read::MAX_TAS_PROJECT / (1024 * 1024)
            );
            return;
        }
        // ...and the same for what it DECODES to (v3.6.1, Copilot on #639):
        // the loader refuses a project past `RNMPROJ_DECODE_BUDGET`, so a save
        // that ignored it could replace a loadable project with one the app
        // cannot reopen. The check is the loader's own pre-pass.
        if let Err(e) = crate::tastudio::rnmproj_decoded_cost_within(
            &bytes,
            crate::tastudio::RNMPROJ_DECODE_BUDGET,
        ) {
            self.ui
                .set_status(crate::ui_shell::StatusMessage::error(format!(
                    "TAStudio project would not load again ({e}); not saved"
                )));
            eprintln!("rustynes: TAStudio project not saved: {e}");
            return;
        }
        let Some(path) = crate::dialogs::FileDialog::new()
            .add_filter("TAStudio project", &["rnmproj"])
            .set_file_name("project.rnmproj")
            .save_file()
        else {
            return;
        };
        let status = match crate::atomic_write::write_atomic(&path, &bytes) {
            Ok(()) => {
                self.project_is_in_file(&bytes);
                StatusMessage::success(crate::tf!(ProjectSaved, path.display()))
            }
            Err(e) => {
                eprintln!(
                    "rustynes: TAStudio project save failed {}: {e}",
                    path.display()
                );
                StatusMessage::error(crate::tf!(ProjectNotSaved, e))
            }
        };
        self.ui.set_status(status);
    }

    /// v1.6.0 "Studio" A2 — load a `.rnmproj` project into the active session.
    #[cfg(not(target_arch = "wasm32"))]
    fn load_tas_project(&mut self) {
        use crate::debugger::DebuggerOverlay;
        let Some(path) = crate::dialogs::FileDialog::new()
            .add_filter("TAStudio project", &["rnmproj"])
            .pick_file()
        else {
            return;
        };
        let bytes =
            match crate::bounded_read::read_limited(&path, crate::bounded_read::MAX_TAS_PROJECT) {
                Ok(b) => b,
                Err(e) => {
                    // On screen as well as on stderr (v3.6.1, Antigravity on
                    // #639): a desktop launch has no terminal to show stderr.
                    self.ui
                        .set_status(crate::ui_shell::StatusMessage::error(format!(
                            "TAStudio project not opened: {e}"
                        )));
                    eprintln!(
                        "rustynes: TAStudio project read failed {}: {e}",
                        path.display()
                    );
                    return;
                }
            };
        let refused = self
            .debugger
            .as_mut()
            .and_then(DebuggerOverlay::tas_editor_mut)
            .and_then(|e| e.load_rnmproj(&bytes).err());
        if let Some(err) = refused {
            // A malformed project, and since v3.6.1 one past the decode budget,
            // is refused with the editor unchanged; say so where the user is
            // looking.
            self.ui
                .set_status(crate::ui_shell::StatusMessage::error(format!(
                    "TAStudio project not opened: {err}"
                )));
            eprintln!("rustynes: TAStudio project parse failed: {err}");
            return;
        }
        // As it would be written now, which is how it is compared.
        let bytes = self
            .debugger
            .as_ref()
            .and_then(DebuggerOverlay::tas_editor)
            .map(crate::tastudio::TasEditor::to_rnmproj);
        if let Some(bytes) = bytes {
            self.project_is_in_file(&bytes);
        }
    }

    /// v1.5.0 "Lens" Workstream C2 — dispatch a Replay / TAS window action.
    ///
    /// Record / Play / Branch reuse the existing F6/F7/F8 menu handlers (so the
    /// window and the shortcuts share one code path). Stop maps to the active
    /// mode's toggle (stop-recording goes through the save path; stop-playback
    /// releases live input). Seek deterministically re-derives playback state by
    /// replaying the recorded inputs (`MovieUi::seek_playback`) under the emu
    /// lock — replay stays bit-identical, no new determinism surface.
    fn handle_replay_request(
        &mut self,
        req: crate::debugger::ReplayRequest,
        event_loop: &ActiveEventLoop,
    ) {
        use crate::debugger::ReplayRequest;
        match req {
            ReplayRequest::RecordToggle => {
                self.dispatch_menu_action(
                    crate::ui_shell::MenuAction::MovieRecordToggle,
                    event_loop,
                );
            }
            ReplayRequest::PlayToggle => {
                self.dispatch_menu_action(crate::ui_shell::MenuAction::MoviePlayToggle, event_loop);
            }
            ReplayRequest::Branch => {
                self.dispatch_menu_action(crate::ui_shell::MenuAction::MovieBranch, event_loop);
            }
            ReplayRequest::Stop => {
                let (recording, playing) = {
                    let emu = self.emu.lock();
                    (emu.movie.is_recording(), emu.movie.is_playing())
                };
                if recording {
                    // Route through the record toggle so the recording is saved
                    // rather than silently dropped.
                    self.dispatch_menu_action(
                        crate::ui_shell::MenuAction::MovieRecordToggle,
                        event_loop,
                    );
                } else if playing {
                    let mut guard = self.emu.lock();
                    let emu = &mut *guard;
                    emu.movie.stop_playback(emu.nes.as_mut());
                }
            }
            ReplayRequest::Seek(target) => {
                let mut guard = self.emu.lock();
                let emu = &mut *guard;
                // Split the borrows: `nes` and `movie` are distinct fields.
                let seeked = match emu.nes.as_mut() {
                    Some(nes) => emu.movie.seek_playback(nes, target),
                    None => false,
                };
                if seeked {
                    emu.leave_split_frame();
                    emu.seeked();
                    // The seek re-derived emulator state; restart the frame
                    // clock so the next replayed frame is due now.
                    emu.next_frame_time = Some(Instant::now());
                }
            }
        }
    }

    /// v1.6.0 Sprint 4 / v1.4.0 E2 — F1 save state to `IndexedDB` (wasm32).
    ///
    /// The browser counterpart of [`Self::handle_save_state`]: serialize the
    /// running `Nes` and persist it to `IndexedDB` keyed by the ROM SHA-256
    /// and the active slot (binary, no base64 bloat). Falls back to
    /// `localStorage` if `IndexedDB` is unavailable. The snapshot is captured
    /// synchronously (under the lock); the async IDB write is then driven on
    /// the microtask queue via `spawn_local`, so the hotkey handler returns
    /// immediately and never holds the emu lock across an `.await`.
    /// No-op if no ROM is loaded.
    #[cfg(target_arch = "wasm32")]
    fn handle_save_state_wasm(&self, slot: u8) {
        // v2.9.7: `save_state_blob` covers a Vs. DualSystem cabinet too (the
        // "RVSD" container), as on the desktop. The slot store holds bytes, and
        // the grid's thumbnail read (`Nes::extract_thumbnail(..).ok().flatten()`)
        // shows a placeholder for a cabinet slot, as the desktop grid does.
        let Some((sha, blob)) = self.emu.lock().save_state_blob() else {
            crate::wasm_io::log("save state: no ROM loaded");
            crate::wasm_idb::push_state_notice(false, "No game loaded".into());
            return;
        };
        // v2.9.9 (NF-19) — the task reports what actually happened; the
        // caller showed only "Saving state...". A quota failure used to show
        // "State saved".
        let stored = crate::wasm_idb::put_state(sha, slot, blob);
        wasm_bindgen_futures::spawn_local(async move {
            let (ok, text) = match stored.await {
                Ok(doubt) => {
                    crate::wasm_save_states::state_was_stored(sha);
                    let saved = format!("Saved to slot {}", slot + 1);
                    match doubt {
                        None => (true, saved),
                        Some(why) => (false, format!("{saved}, but {why}")),
                    }
                }
                Err(e) => (false, format!("Save state failed: {e}")),
            };
            crate::wasm_idb::push_state_notice(ok, text);
        });
    }

    /// v1.6.0 Sprint 4 / v1.4.0 E2 — F4 load state from `IndexedDB` (wasm32).
    ///
    /// The browser counterpart of [`Self::handle_load_state`]: read the
    /// per-ROM active-slot blob back from `IndexedDB` (or from an old build's
    /// `localStorage`). The read takes as long as the browser likes, so the state
    /// is restored by [`Self::restore_read_states`] on the tick it is there.
    #[cfg(target_arch = "wasm32")]
    fn handle_load_state_wasm(&self, slot: u8) {
        let Some(sha) = self.emu.lock().loaded_rom_sha256() else {
            crate::wasm_io::log("load state: no ROM loaded");
            crate::wasm_idb::push_state_notice(false, "No game loaded".into());
            return;
        };
        crate::wasm_idb::spawn_state_read(sha, slot);
    }

    /// Restore the states that the browser has read since the last tick
    /// ([`Self::handle_load_state_wasm`]).
    ///
    /// Whether a state may be loaded is asked AGAIN here (v3.8.3): a recording, a
    /// playback or a netplay session can have begun while the browser read, and the
    /// state would have been put into its timeline. So can another game.
    ///
    /// v2.9.9 (NF-19) — every outcome is queued for the status line; an empty slot, a
    /// refused state or a ROM change used to show "State loaded".
    #[cfg(target_arch = "wasm32")]
    fn restore_read_states(&mut self) {
        for read in crate::wasm_idb::take_loaded_states() {
            let slot = read.slot + 1;
            // v2.9.7: the key and the restore cover a Vs. DualSystem cabinet too.
            let same_game = self.emu.lock().loaded_rom_sha256() == Some(read.sha);
            let (ok, text) = match read.found {
                _ if !same_game => (
                    false,
                    "State not loaded: the game changed during the read".into(),
                ),
                Err(why) => (false, format!("Slot {slot} could not be read: {why}")),
                Ok(None) => (false, format!("No saved state in slot {slot}")),
                Ok(Some(blob)) => {
                    if self.refuse_timeline_action(TimelineAction::LoadState) {
                        continue;
                    }
                    let restored = self.emu.lock().restore_state_blob(&blob);
                    match restored {
                        Ok(()) => (true, format!("Loaded from slot {slot}")),
                        Err(e) => (false, format!("State refused: {e}")),
                    }
                }
            };
            crate::wasm_io::log(&format!("load state: {text}"));
            crate::wasm_idb::push_state_notice(ok, text);
        }
    }

    /// v1.6.0 Sprint 4 — F6 toggle TAS movie recording (wasm32).
    ///
    /// The browser counterpart of [`Self::handle_movie_record_toggle`].
    /// **Start**: power-cycle the running `Nes` and record from that fresh
    /// power-on. **Stop**: finish the movie, serialize it, and trigger a
    /// browser download of the `.rnm` bytes (the `rfd` save dialog has no
    /// web equivalent). No-op if no ROM is loaded.
    #[cfg(target_arch = "wasm32")]
    fn handle_movie_record_toggle_wasm(&self) {
        let recording = self.emu.lock().movie.is_recording();
        if !recording && let Some(movie) = crate::wasm_io::take_unsaved_movie() {
            save_movie_bytes_wasm(movie, StatusMessage::success(crate::t!(MovieWrittenNow)));
            return;
        }
        let mut guard = self.emu.lock();
        let emu = &mut *guard;
        if emu.movie.is_recording() {
            let Some(movie) = emu.finish_recording() else {
                return;
            };
            drop(guard);
            save_movie_wasm(&movie);
        } else {
            // v2.9.9 (NF-11) — see the native record path. `netplay_is_active`
            // reads `browser_netplay`, not the emu lock held here.
            if self.netplay_is_active() {
                crate::wasm_io::log("leave netplay before recording a movie");
                return;
            }
            // v3.7.0 — no recording over live ROM edits
            // (`EmuCore::recording_refusal`).
            if let Some(why) = emu.recording_refusal() {
                crate::wasm_io::log(&format!("movie record refused: {why}"));
                return;
            }
            // v3.8.0 — the recording starts from cleared save RAM, which must
            // not reach the browser's record, as on the desktop.
            let began = emu.start_sandboxed_session(|emu| {
                // v3.6.2 — the options configured now, not the ones the last
                // produced frame applied (`EmuCore::prepare_power_on_recording`).
                emu.prepare_power_on_recording();
                let Some(nes) = emu.nes.as_mut() else {
                    return false;
                };
                // v3.8.2 — attested whatever run-ahead is set to: while a movie
                // records, no frame runs ahead (`EmuCore::effective_run_ahead`).
                emu.movie.start_recording_power_on(nes, true);
                true
            });
            if !began {
                crate::wasm_io::log("movie record: no ROM loaded");
                return;
            }
            emu.next_frame_time = Some(Instant::now());
            crate::wasm_io::log("movie recording started (power-on)");
        }
    }

    /// v1.6.0 Sprint 4 — F7 toggle TAS movie playback (wasm32).
    ///
    /// The browser counterpart of [`Self::handle_movie_play_toggle`].
    /// **Stop**: end playback and return to live input. **Start**: open the
    /// hidden `.rnm` file picker (wired in `wasm_winit`); when the bytes
    /// arrive as [`AppEvent::MovieLoaded`] they're deserialized + played by
    /// [`Self::start_movie_from_bytes`]. The `.click()` runs inside this
    /// hotkey handler (a user gesture), satisfying the browser file-picker
    /// policy.
    #[cfg(target_arch = "wasm32")]
    fn handle_movie_play_toggle_wasm(&self) {
        let mut guard = self.emu.lock();
        if guard.movie.is_playing() {
            let emu = &mut *guard;
            emu.movie.stop_playback(emu.nes.as_mut());
            crate::wasm_io::log("movie playback stopped");
            return;
        }
        drop(guard);
        // v2.9.9 (NF-11) — movies and netplay are mutually exclusive in the
        // browser too: the native handlers have refused since v2.3.0.
        if self.netplay_is_active() {
            refuse_movie_in_netplay();
            return;
        }
        crate::wasm_io::click_file_input("rnm-input");
    }

    /// v1.6.0 Sprint 4 — F8 branch the current state into a new recording
    /// (wasm32). The browser counterpart of [`Self::handle_movie_branch`].
    #[cfg(target_arch = "wasm32")]
    fn handle_movie_branch_wasm(&self) {
        // v2.9.9 (NF-11) — see the native branch.
        if self.netplay_is_active() {
            crate::wasm_io::log("leave netplay before branching a movie");
            return;
        }
        let mut guard = self.emu.lock();
        let emu = &mut *guard;
        // v3.7.0 — no recording over live ROM edits
        // (`EmuCore::recording_refusal`).
        if let Some(why) = emu.recording_refusal() {
            crate::wasm_io::log(&format!("movie branch refused: {why}"));
            return;
        }
        // v3.6.2 (Antigravity on #640) — from idle, the options configured
        // now; under playback the movie's own (`sync_idle_player_options`).
        emu.sync_idle_player_options();
        let Some(nes) = emu.nes.as_mut() else {
            crate::wasm_io::log("movie branch: no ROM loaded");
            return;
        };
        emu.movie.start_recording_branch(nes, true);
        crate::wasm_io::log("movie branch — recording from current state");
    }

    /// v1.6.0 Sprint 4 — deserialize uploaded `.rnm` bytes, seek the running
    /// `Nes` to the movie's start point, and begin playback (wasm32). Driven
    /// by [`AppEvent::MovieLoaded`] from the browser file picker.
    #[cfg(target_arch = "wasm32")]
    fn start_movie_from_bytes(&self, bytes: &[u8]) {
        // A dropped file does not pass the F7 handler's refusal.
        if self.netplay_is_active() {
            refuse_movie_in_netplay();
            return;
        }
        let movie = match rustynes_core::Movie::deserialize(bytes) {
            Ok(m) => m,
            Err(e) => {
                crate::wasm_io::log(&format!("movie parse failed: {e:?}"));
                return;
            }
        };
        let mut guard = self.emu.lock();
        let emu = &mut *guard;
        // v3.7.0 (#646 review) — no playback over live ROM edits.
        if let Some(why) = emu.session_refusal() {
            crate::wasm_io::log(&format!("movie playback refused: {why}"));
            return;
        }
        let total = movie.len();
        // v3.8.0 — the seek replaces the save RAM with the movie's, which must
        // not reach the browser's record, as on the desktop.
        let began = emu.start_sandboxed_session(|emu| {
            // Review round 9 on #640: see `handle_movie_play_toggle`.
            emu.sync_idle_player_options();
            let Some(nes) = emu.nes.as_mut() else {
                crate::wasm_io::log("movie play: no ROM loaded");
                return false;
            };
            if let Err(e) = emu.movie.start_playback(nes, movie) {
                crate::wasm_io::log(&format!("movie seek failed: {e}"));
                return false;
            }
            true
        });
        if !began {
            return;
        }
        // The seek (power-cycle or restore) reset emulator state; restart the
        // frame clock so the first replayed frame is due now.
        emu.next_frame_time = Some(Instant::now());
        crate::wasm_io::log(&format!("movie playback started ({total} frames)"));
    }

    /// v2.2.0 — accept uploaded FDS BIOS (`disksys.rom`) bytes (wasm32).
    ///
    /// Validates the upload is exactly 8 KiB and stashes it for the FDS disk
    /// load path. Driven by [`AppEvent::FdsBiosLoaded`] from the browser
    /// BIOS-upload `<input>`. If a `.fds` disk is already pending (the user
    /// picked the disk before the BIOS), this kicks off the deferred load.
    #[cfg(target_arch = "wasm32")]
    fn set_fds_bios_wasm(&mut self, bytes: Vec<u8>, event_loop: &ActiveEventLoop) {
        // v3.7.5 — the EPSM's rhythm ROM is also 8 KiB; its fingerprint tells
        // them apart. A drop cannot know which it is until the bytes are read.
        if crate::rhythm_firmware::is_rhythm_rom(&bytes) {
            crate::wasm_io::log("EPSM rhythm ROM accepted (8192 bytes)");
            self.rhythm_rom_upload = Some(bytes);
            self.apply_epsm_rhythm_rom();
            // On screen too: an EPSM game may be showing that its drums are
            // silent, and nothing else would replace that notice.
            self.ui
                .set_status(crate::ui_shell::StatusMessage::success(crate::t!(
                    SetRhythmRecognized
                )));
            return;
        }
        if bytes.len() != FDS_BIOS_SIZE {
            crate::wasm_io::log(&format!(
                "FDS BIOS upload is {} bytes; disksys.rom must be exactly {FDS_BIOS_SIZE} bytes",
                bytes.len()
            ));
            return;
        }
        crate::wasm_io::log("FDS BIOS accepted (8192 bytes)");
        self.fds_bios_bytes = Some(bytes);
        // A disk that was chosen before its BIOS starts now, also when another game
        // runs meanwhile.
        if let Some((disk, name)) = self.disk_without_bios.take() {
            self.user_event(event_loop, AppEvent::RomLoaded(disk, name));
        }
    }

    /// v2.2.0 — build an FDS `Nes` from `self.rom_bytes` (the uploaded disk)
    /// plus the uploaded BIOS (wasm32). There is no writable-disk `.fds.sav`
    /// on wasm (no filesystem). Returns `None` (logging a hint) when the BIOS
    /// has not been uploaded yet, so the caller keeps waiting.
    #[cfg(target_arch = "wasm32")]
    fn build_fds_nes_wasm(&self, sample_rate: u32) -> Option<Nes> {
        let Some(bios) = self.fds_bios_bytes.clone() else {
            crate::wasm_io::log(
                "FDS disk loaded, but no BIOS yet — upload disksys.rom via the FDS BIOS button",
            );
            return None;
        };
        match Nes::from_disk_with_sample_rate(&self.rom_bytes, &bios, sample_rate) {
            Ok(n) => Some(n),
            Err(e) => {
                crate::wasm_io::log(&format!("failed to load FDS disk image: {e:?}"));
                None
            }
        }
    }

    /// Push the latest input state into the running emulator (controllers +
    /// expansion devices) — see [`crate::emu::EmuCore::latch`].
    ///
    /// v3.8.3: not into a console that netplay runs. The session gives it the players'
    /// pads, and nothing else is exchanged: the microphone key, or a mouse, mat or
    /// keyboard, reached this side's console alone and the peers parted. Nor when the
    /// emulation thread runs the game, which latches what is published to it.
    fn latch_input(&self) {
        if self.netplay_is_active() {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.emu_thread_drives() {
            return;
        }
        let inputs = self.frame_inputs();
        self.emu.lock().latch(&inputs);
    }

    /// v1.5.0 "Lens" Workstream C2 — build the read-only port-topology +
    /// timebase snapshot for the Replay / TAS window from the host config +
    /// the cartridge `region`. Frontend-only; never touches the replay path.
    fn build_replay_info(
        &self,
        (region, ports): (rustynes_core::Region, [Option<InputDevice>; 2]),
    ) -> crate::movie_ui::ReplayInfo {
        use crate::config::ExpansionDevice;
        let (region_label, region_hz) = match region {
            rustynes_core::Region::Pal => ("PAL", 50),
            rustynes_core::Region::Dendy => ("Dendy", 50),
            rustynes_core::Region::Ntsc => ("NTSC", 60),
        };
        let label = |port: Option<InputDevice>| match (port, on_ports([port, None])[0]) {
            (Some(InputDevice::Zapper(gun)), _) if gun.is_vs() => "Vs. light gun",
            (_, ExpansionDevice::None) => "Standard pad",
            (_, ExpansionDevice::NetworkController) => "Network Controller",
            (_, ExpansionDevice::Zapper) => "Zapper",
            (_, ExpansionDevice::Vaus) => "Arkanoid Vaus",
            (_, ExpansionDevice::PowerPad) => "Power Pad",
            (_, ExpansionDevice::SnesMouse) => "SNES mouse",
            (_, ExpansionDevice::FamilyKeyboard) => "Family BASIC keyboard",
            (_, ExpansionDevice::FamilyTrainer) => "Family Trainer mat",
            (_, ExpansionDevice::SuborKeyboard) => "Subor keyboard",
            (_, ExpansionDevice::KonamiHyperShot) => "Konami Hyper Shot",
            (_, ExpansionDevice::BandaiHyperShot) => "Bandai Hyper Shot",
            (_, ExpansionDevice::HoriTrack) => "Hori Track",
        };
        let [port1, port2] = ports.map(label);
        crate::movie_ui::ReplayInfo {
            region: region_label,
            region_hz,
            port1,
            port2,
            four_score: self.config.input.four_score,
        }
    }

    /// v2.1.0 — connect the device that was chosen anew, and nothing else
    /// ([`rustynes_core::Nes::hold_devices`]). The next live frame does the same; this is for
    /// what is shown until then. A ROM load and a power cycle go through
    /// [`configure_console`] (v2.9.8), before the console runs.
    #[cfg(not(target_arch = "wasm32"))]
    fn sync_expansion_device(&self) {
        if self.netplay_is_active() {
            return; // `apply_what_netplay_held_back`
        }
        // The mouse's motion is the next frame's.
        let inputs = crate::emu::FrameInputs {
            mouse_delta: (0, 0),
            ..self.frame_inputs()
        };
        let mut guard = self.emu.lock();
        if guard.movie.is_playing() {
            return; // its devices are its own; the player's come with the next live frame
        }
        if let Some(nes) = guard.nes.as_mut() {
            nes.hold_devices(crate::emu::held_devices(nes, &inputs));
        }
    }

    /// The pointer over the game: where it is, and its buttons, for whatever device takes
    /// them. Which device that is, is not asked here: a gun that the game's header had
    /// connected by itself is aimed as one the player chose (v3.8.4).
    #[cfg(not(target_arch = "wasm32"))]
    fn pointer_event(&mut self, event: &winit::event::WindowEvent) {
        use winit::event::WindowEvent;
        match *event {
            WindowEvent::CursorMoved { position, .. } => {
                // v1.2.0 Workstream D — accumulate the SNES-mouse relative motion
                // from the cursor delta, scaled to NES pixels (the window maps to
                // the 256x240 screen). Drained per produced/published frame.
                if let Some((px, py)) = self.cursor_pos {
                    let (ww, wh) = self.window_size;
                    let dx = (position.x - px) * 256.0 / f64::from(ww.max(1));
                    let dy = (position.y - py) * 240.0 / f64::from(wh.max(1));
                    self.mouse_motion_accum.0 += dx;
                    self.mouse_motion_accum.1 += dy;
                }
                // Track the cursor for the Zapper aim / Vaus paddle position.
                self.cursor_pos = Some((position.x, position.y));
            }
            WindowEvent::MouseInput { state, button, .. } => {
                // v1.0.0 — a click on the always-on shell (a menu / window /
                // status bar) must not also fire the Zapper / Vaus. Skip the NES
                // mouse-press when egui claimed the pointer.
                let egui_pointer = self
                    .debugger
                    .as_ref()
                    .is_some_and(DebuggerOverlay::wants_egui_input);
                // v3.8.3 — a release counts wherever the pointer is by then.
                let egui_pointer = egui_pointer && state == winit::event::ElementState::Pressed;
                if button == winit::event::MouseButton::Left && !egui_pointer {
                    self.mouse_pressed = state == winit::event::ElementState::Pressed;
                    // v2.3.6 workstream 0, defect 2 — clicking the game view pins
                    // that pixel in the Pixel Provenance inspector. The NES image
                    // is a raw wgpu blit rather than an egui widget, so there is
                    // no `Response` to hit-test; the conversion inverts the blit's
                    // own letterbox/crop transform (`gfx::window_to_nes_pixel`) so
                    // it is correct at any window size, aspect setting and
                    // overscan crop. A click on a letterbox bar maps to `None` and
                    // pins nothing, rather than silently pinning an edge pixel.
                    if state == winit::event::ElementState::Pressed
                        && let Some((cx, cy)) = self.cursor_pos
                        && self
                            .debugger
                            .as_ref()
                            .is_some_and(DebuggerOverlay::provenance_open)
                        && let Some((nx, ny)) = crate::gfx::window_to_nes_pixel(
                            self.window_size.0,
                            self.window_size.1,
                            self.config.ui.pixel_aspect_correction,
                            crate::gfx::effective_overscan(
                                self.config.graphics.hide_overscan,
                                self.config.graphics.overscan,
                            ),
                            cx,
                            cy,
                        )
                        && let Some(dbg) = self.debugger.as_mut()
                    {
                        dbg.set_provenance_pick(nx, ny);
                    }
                }
                // v1.2.0 Workstream D — the SNES mouse's right button.
                if button == winit::event::MouseButton::Right && !egui_pointer {
                    self.mouse_right_pressed = state == winit::event::ElementState::Pressed;
                }
            }
            _ => {}
        }
    }

    /// A key for the game: the pads, the devices, and the system keys, of which the
    /// action is returned.
    fn game_key(
        &mut self,
        key: winit::keyboard::PhysicalKey,
        state: winit::event::ElementState,
    ) -> Option<SysAction> {
        // v1.2.0 Workstream D — Family BASIC keyboard matrix: map the
        // host key to a matrix index and set/clear the row bit. Tracked
        // unconditionally (cheap); consumed only when a Family BASIC
        // keyboard is the active device. Native-only.
        #[cfg(not(target_arch = "wasm32"))]
        if let winit::keyboard::PhysicalKey::Code(code) = key {
            // v3.5.0 (`FE-07`): the live, rebindable layout.
            let pressed = state == winit::event::ElementState::Pressed;
            for idx in self.input.family_keyboard_positions(code) {
                let (row, bit) = (idx / 8, 1u8 << (idx % 8));
                if pressed {
                    self.family_keyboard[row] |= bit;
                } else {
                    self.family_keyboard[row] &= !bit;
                }
            }
        }
        let action = self.input.handle_key(key, state);
        self.input_changed();
        action
    }

    /// What is held has changed: the game sees it with its next frame.
    #[cfg_attr(
        target_arch = "wasm32",
        allow(clippy::needless_pass_by_ref_mut) // the desktop's half needs it
    )]
    fn input_changed(&mut self) {
        // v2.8.0 Phase 5 increment 3 — when the emu thread drives, publish
        // the new input into its SharedInput immediately so a key press
        // doesn't wait a full frame for the next `EmuFrame` republish; the
        // direct latch is the synchronous-path write.
        #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
        self.publish_shared_input();
        self.latch_input();
    }

    /// v3.8.3 — the window has lost the keyboard and the mouse, and will not hear of what
    /// is let go from here on. A gamepad is not the window's, and stays as it is.
    fn let_go_of_everything(&mut self) {
        self.input.release_keys();
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.mouse_pressed = false;
            self.mouse_right_pressed = false;
            self.family_keyboard = [0; 9];
        }
        self.input_changed();
    }

    /// v3.8.3 — the settings of the console itself that were changed while netplay ran it.
    /// They are part of what the peers agreed on, so a change on one side parted them. They
    /// wait until the session is over. Only what a change in the Settings applies to a
    /// running game: the power-on options are no such thing, and applying them clears the
    /// work RAM.
    fn apply_what_netplay_held_back(&self) {
        {
            let mut guard = self.emu.lock();
            if let Some(nes) = guard.nes.as_mut() {
                nes.set_four_score(self.config.input.four_score);
                self.apply_vs_db(nes);
            }
        }
        self.apply_oam_decay();
        self.apply_console_model();
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.sync_expansion_device();
        }
    }

    /// Advance the emulator by exactly one frame. Netplay (native UDP /
    /// browser WebRTC) is routed here — an active session OWNS frame
    /// advancement; otherwise the single-player produce lives in
    /// [`crate::emu::EmuCore::produce_one_frame`].
    /// v1.0.0 — whether a netplay session is active, in a cfg-uniform way (the
    /// native `netplay` field and the wasm `browser_netplay` field are mutually
    /// exclusive). Used by the shell-frame capture + the Pause gate.
    // Const on native (where `is_active` is const) but not on wasm (`is_some_and`
    // is not const-stable), so it can't be uniformly `const fn`.
    #[allow(clippy::missing_const_for_fn)]
    #[must_use]
    fn netplay_is_active(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.netplay.is_active()
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.browser_netplay
                .as_ref()
                .is_some_and(crate::wasm_netplay::BrowserNetplay::is_active)
        }
    }

    fn produce_one_frame(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        if self.netplay.is_active() {
            self.produce_one_frame_netplay();
            // Not `do_frame`: a rollback may take the frame back, so it earns nothing.
            #[cfg(feature = "retroachievements")]
            self.poll_ra_login();
            return;
        }
        #[cfg(target_arch = "wasm32")]
        if self
            .browser_netplay
            .as_ref()
            .is_some_and(crate::wasm_netplay::BrowserNetplay::is_active)
        {
            self.produce_one_frame_browser_netplay();
            return;
        }
        let inputs = self.frame_inputs();
        // Scope the sink borrows of `self.audio` / `self.ra` so they end
        // before `apply_produce_fx` re-borrows `self`.
        let fx = {
            #[cfg(not(target_arch = "wasm32"))]
            let mut sinks = Self::sync_sinks(
                &mut self.audio,
                #[cfg(feature = "retroachievements")]
                &mut self.ra,
            );
            #[cfg(target_arch = "wasm32")]
            let mut sinks = crate::emu::FrameSinks {
                _marker: core::marker::PhantomData,
            };
            self.emu.lock().produce_one_frame(&inputs, &mut sinks)
        };
        self.apply_produce_fx(fx);
        // v1.2.0 Workstream D — the frame consumed this frame's mouse motion.
        #[cfg(not(target_arch = "wasm32"))]
        self.drain_mouse_motion();
    }

    /// v2.8.0 Phase 5 — build the synchronous (winit-thread) drive's
    /// [`crate::emu::FrameSinks`] from disjoint field borrows: the live
    /// `!Send` [`AudioOutput`] coerced to `&mut dyn AudioSink`, plus the RA
    /// session. Taking the fields directly (not `&mut self`) keeps the two
    /// borrows disjoint. Native-only.
    #[cfg(not(target_arch = "wasm32"))]
    // The shared `'a` ties two params on the RA build; on the default build
    // only `audio` remains, so clippy sees an elidable single lifetime. The
    // `'a` is genuinely used by the cfg-gated `ra` param under the feature, so
    // it must stay declared; suppress the elision lints only on the non-feature
    // path (Rust 1.96 renamed `needless_lifetimes` -> `elidable_lifetime_names`
    // for this case, so allow both).
    #[cfg_attr(
        not(feature = "retroachievements"),
        allow(clippy::needless_lifetimes, clippy::elidable_lifetime_names)
    )]
    fn sync_sinks<'a>(
        audio: &'a mut Option<AudioOutput>,
        #[cfg(feature = "retroachievements")] ra: &'a mut Option<rustynes_ra::RaSession>,
    ) -> crate::emu::FrameSinks<'a> {
        crate::emu::FrameSinks {
            audio: audio
                .as_mut()
                .map(|a| a as &mut dyn crate::audio::AudioSink),
            #[cfg(feature = "retroachievements")]
            ra: ra.as_mut(),
        }
    }

    /// v1.5.0 "Lens" Workstream A1 — build the live Input Miniatures snapshot
    /// from the host-side input state: the standard pads (already computed) plus
    /// the port-2 / expansion device + its live button/axis state. Frontend-only
    /// (reads the same `self.input` / cursor / mouse state the emulator is fed);
    /// no core touch, no determinism surface. Native-only — the expansion-device
    /// live state (cursor / mouse / family-keyboard) is in `cfg(not(wasm32))`
    /// fields; the wasm builds push a pads-only snapshot inline at the call site.
    #[cfg(not(target_arch = "wasm32"))]
    fn input_miniatures_snapshot(
        &self,
        pads: [Buttons; 4],
        players: usize,
        plugged: [Option<InputDevice>; 2],
    ) -> crate::debugger::MiniaturesSnapshot {
        use crate::debugger::{ExpansionMini, MiniaturesSnapshot};
        let (port, expansion) = {
            use crate::config::ExpansionDevice;
            // Map the cursor X into 0..=255 for the Vaus paddle. The knob keeps the
            // full-window sweep, matching the Vaus branch of `mouse_nes` for the reason
            // given there.
            let knob = self.cursor_pos.map_or(0x80u8, |(cx, _)| {
                let nx = (cx / f64::from(self.window_size.0.max(1))) * 256.0;
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let knob = nx.clamp(0.0, 255.0) as u8;
                knob
            });
            #[allow(clippy::cast_possible_truncation)]
            let (mdx, mdy) = {
                let (ax, ay) = self.mouse_motion_accum;
                (
                    ax.clamp(-127.0, 127.0) as i16,
                    ay.clamp(-127.0, 127.0) as i16,
                )
            };
            let kb_pressed = u8::try_from(
                self.family_keyboard
                    .iter()
                    .map(|b| b.count_ones())
                    .sum::<u32>(),
            )
            .unwrap_or(u8::MAX);
            let khs = self.input.konami_hyper_shot();
            // What is plugged in, which a movie or the game's header may have chosen, and
            // not what the settings say (v3.8.4). There is room for one: port 1's first.
            let (port, shown) = match on_ports(plugged) {
                [ExpansionDevice::None, second] => (1, second),
                [first, _] => (0, first),
            };
            let drawn = match shown {
                ExpansionDevice::None => ExpansionMini::None,
                // As the game has it, which during a movie is not the mouse.
                ExpansionDevice::Zapper => {
                    let (trigger, on_screen) = gun_on(plugged);
                    ExpansionMini::Zapper { trigger, on_screen }
                }
                ExpansionDevice::Vaus => ExpansionMini::Vaus {
                    knob,
                    button: self.mouse_pressed,
                },
                ExpansionDevice::SnesMouse => ExpansionMini::SnesMouse {
                    left: self.mouse_pressed,
                    right: self.mouse_right_pressed,
                    dx: mdx,
                    dy: mdy,
                },
                ExpansionDevice::PowerPad => ExpansionMini::PowerPad {
                    mask: self.input.power_pad(),
                    family_trainer: false,
                },
                ExpansionDevice::FamilyTrainer => ExpansionMini::PowerPad {
                    mask: self.input.power_pad(),
                    family_trainer: true,
                },
                ExpansionDevice::FamilyKeyboard => ExpansionMini::Keyboard {
                    pressed: kb_pressed,
                    subor: false,
                },
                ExpansionDevice::SuborKeyboard => ExpansionMini::Keyboard {
                    pressed: kb_pressed,
                    subor: true,
                },
                ExpansionDevice::KonamiHyperShot => ExpansionMini::KonamiHyperShot {
                    p1_run: khs & 0x01 != 0,
                    p1_jump: khs & 0x02 != 0,
                    p2_run: khs & 0x04 != 0,
                    p2_jump: khs & 0x08 != 0,
                },
                ExpansionDevice::BandaiHyperShot => ExpansionMini::BandaiHyperShot {
                    mask: self.input.bandai_hyper_shot(),
                },
                ExpansionDevice::HoriTrack => ExpansionMini::HoriTrack { dx: mdx, dy: mdy },
                ExpansionDevice::NetworkController => ExpansionMini::NetworkController {
                    keys: self.input.network_keys(),
                },
            };
            (port, drawn)
        };
        MiniaturesSnapshot {
            pads,
            players,
            expansion,
            port,
        }
    }

    /// Build the per-pace input snapshot for the emulation core from the
    /// winit-thread-resident input state (keyboard maps, gilrs, mouse).
    // One flat field-by-field struct literal; its length is the input count.
    #[allow(clippy::too_many_lines)]
    fn frame_inputs(&self) -> crate::emu::FrameInputs {
        let hardcore_blocked = self.ra_hardcore_blocks();
        // v1.2.0 Workstream F1/F2 — fold the on-screen touch overlay into the
        // per-frame snapshot. The touch buttons OR into the routed port and the
        // Power Pad mat mask ORs into `power_pad`; this is read at the SAME
        // late-latch a keypress is, so touch is recorded/replayed identically by
        // TAS movies + netplay. No-op when nothing is touched (byte-identical).
        #[cfg(target_arch = "wasm32")]
        let mut buttons = [
            self.input.player1(),
            self.input.player2(),
            self.input.player3(),
            self.input.player4(),
        ];
        #[cfg(target_arch = "wasm32")]
        {
            buttons[crate::wasm_touch::touch_target_port()] |= crate::wasm_touch::touch_buttons();
            // v1.7.0 "Forge" beta.5 Workstream H6 — fold the browser Gamepad API
            // poll into player 1 (the Xbox-style native USB-pad binding), at the
            // SAME late-latch the touch overlay + keyboard use. Empty when no pad
            // is connected, so this is byte-identical to the keyboard-only path.
            buttons[0] |= crate::wasm_gamepad::gamepad_buttons();
        }
        #[cfg(not(target_arch = "wasm32"))]
        let mut buttons = [
            self.input.player1(),
            self.input.player2(),
            self.input.player3(),
            self.input.player4(),
        ];
        // Fold the desktop on-screen virtual pad into player 1, at the SAME
        // late-latch the keyboard / gamepad use, so an on-screen press records +
        // replays identically in TAS movies and netplay. Empty (byte-identical)
        // when the pad window is closed or no button is held.
        #[cfg(not(target_arch = "wasm32"))]
        {
            buttons[0] |= self.virtual_pad.mask();
        }
        // v2.9.2 (audit AUD-08) — `player1()..player4()` are already SOCD-
        // cleaned, but the folds above can add the opposite of a held
        // direction (keyboard Left + on-screen Right), so clean the combined
        // live mask once more. Idempotent; a no-op when the user allows
        // opposing directions. Movie playback, TAStudio and Lua overrides are
        // applied later, in `EmuCore::latch`, and never pass through here.
        crate::emu::FrameInputs {
            buttons: self.input.clean_all_directions(buttons),
            four_score: self.config.input.four_score,
            // v2.2.0 "Capstone" — Famicom microphone hold-to-talk (native only;
            // no key source on wasm). Byte-identical when released.
            #[cfg(not(target_arch = "wasm32"))]
            microphone: self.input.microphone(),
            #[cfg(target_arch = "wasm32")]
            microphone: false,
            // v2.7.0 — RA hardcore disables rewind; fold the gate here.
            rewind_held: self.input.rewind_held() && !hardcore_blocked,
            hardcore_blocked,
            run_ahead: self.config.input.run_ahead,
            #[cfg(not(target_arch = "wasm32"))]
            expansion: self.config.input.expansion_device,
            // Map the cursor (physical window px) to the 256x240 NES screen.
            //
            // v2.3.6 workstream 0, defect 2 — the ZAPPER aim now inverts the
            // blit's real letterbox/crop transform instead of stretching the
            // image across the whole window. The old comment here claimed
            // "letterbox bars read as off-screen — the correct Zapper 'no light'
            // behavior", but a full-window stretch cannot produce that: every
            // position in a bar mapped onto a real, wrong NES pixel, so the light
            // sensor read a hit where the screen showed a black bar, and the aim
            // was off by the bar size everywhere else. `(u16::MAX, u16::MAX)` is
            // the established off-screen sentinel, so a bar is now genuinely dark.
            //
            // v1.5.0 D4 — the Vaus paddle keeps the full-window sweep with its
            // pointer-scale gain, deliberately. A knob has no "off-screen" state,
            // and making it jump to the sentinel (or stick) when the cursor
            // crosses a bar would be worse, not more correct; how far the hand
            // travels per knob turn is a feel decision no oracle adjudicates, so
            // it is left exactly as it was rather than changed in passing.
            #[cfg(not(target_arch = "wasm32"))]
            mouse_nes: self.cursor_pos.map_or((u16::MAX, u16::MAX), |(cx, cy)| {
                if matches!(
                    self.config.input.expansion_device,
                    crate::config::ExpansionDevice::Vaus
                ) {
                    let (ww, wh) = self.window_size;
                    let scale = f64::from(self.config.input.pointer_scale.clamp(0.1, 8.0));
                    let raw_x = (cx / f64::from(ww.max(1))) * 256.0;
                    let mapped_x = (raw_x - 128.0).mul_add(scale, 128.0);
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    let x = mapped_x.clamp(0.0, 255.0) as u16;
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    let y = ((cy / f64::from(wh.max(1))) * 240.0).clamp(0.0, 239.0) as u16;
                    return (x, y);
                }
                crate::gfx::window_to_nes_pixel(
                    self.window_size.0,
                    self.window_size.1,
                    self.config.ui.pixel_aspect_correction,
                    crate::gfx::effective_overscan(
                        self.config.graphics.hide_overscan,
                        self.config.graphics.overscan,
                    ),
                    cx,
                    cy,
                )
                .unwrap_or((u16::MAX, u16::MAX))
            }),
            #[cfg(not(target_arch = "wasm32"))]
            mouse_pressed: self.mouse_pressed,
            turbo_mask: self.turbo_mask(),
            turbo_period: self.config.input.turbo_period,
            opposing_directions: self.config.input.allow_opposing_directions,
            // v1.2.0 Workstream F1 — OR the touch Power Pad mat mask into the
            // keyboard-driven one (native keymap on wasm-winit + touch overlay).
            #[cfg(target_arch = "wasm32")]
            power_pad: self.input.power_pad() | crate::wasm_touch::touch_power_pad(),
            // v1.5.0 D4 — remap the mat mask for the selected Power Pad layout
            // side (Side A = identity, byte-identical).
            #[cfg(not(target_arch = "wasm32"))]
            power_pad: self
                .config
                .input
                .power_pad_layout
                .remap_mask(self.input.power_pad()),
            // v1.2.0 Workstream F2 — the Power Pad is the active wasm device when
            // the touch UI selected it (gates the wasm-only latch arm in
            // `EmuCore::latch`; native keys off `expansion` instead).
            #[cfg(target_arch = "wasm32")]
            power_pad_active: crate::wasm_touch::touch_power_pad_active(),
            // v1.2.0 Workstream D — SNES mouse: report the motion accumulated
            // since the last frame latch (drained by the produce / publish path).
            #[cfg(not(target_arch = "wasm32"))]
            mouse_delta: self.mouse_delta(),
            #[cfg(not(target_arch = "wasm32"))]
            mouse_right: self.mouse_right_pressed,
            #[cfg(not(target_arch = "wasm32"))]
            mouse_sensitivity: self.config.input.mouse_sensitivity.min(2),
            #[cfg(not(target_arch = "wasm32"))]
            family_keyboard: self.family_keyboard,
            // v1.3.0 Workstream F1 — Konami / Bandai Hyper Shot masks. Consumed
            // only by their expansion-device arms; 0 otherwise (byte-identical).
            #[cfg(not(target_arch = "wasm32"))]
            konami_hyper_shot: self.input.konami_hyper_shot(),
            #[cfg(not(target_arch = "wasm32"))]
            bandai_hyper_shot: self.input.bandai_hyper_shot(),
            #[cfg(not(target_arch = "wasm32"))]
            network_keys: self.input.network_keys(),
        }
    }

    /// v1.2.0 Workstream D — take the motion [`Self::frame_inputs`] has just handed over
    /// out of the accumulator. Called after every produce and publish, so that each NES
    /// poll sees only that frame's motion (a real serial mouse reports
    /// movement-since-last-strobe). v3.8.3: what one report cannot hold, and the part of a
    /// pixel, stay for the next one; they were thrown away. Native-only.
    #[cfg(not(target_arch = "wasm32"))]
    fn drain_mouse_motion(&mut self) {
        let (dx, dy) = self.mouse_delta();
        let scale = f64::from(self.config.input.pointer_scale.clamp(0.1, 8.0));
        let left = |sum: f64, taken: i16| {
            // At most a few reports, or the pointer goes on when the hand has stopped.
            (sum - f64::from(taken) / scale).clamp(-400.0 / scale, 400.0 / scale)
        };
        let (x, y) = self.mouse_motion_accum;
        self.mouse_motion_accum = (left(x, dx), left(y, dy));
    }

    /// The motion since the last frame, as one report of the mouse. v1.5.0 D4 — scaled by
    /// the pointer-speed multiplier (1.0 = the prior 1:1 motion, byte-identical) before
    /// the ±127 clamp the serial mouse reports.
    #[cfg(not(target_arch = "wasm32"))]
    #[allow(clippy::cast_possible_truncation)]
    fn mouse_delta(&self) -> (i16, i16) {
        let (ax, ay) = self.mouse_motion_accum;
        let scale = f64::from(self.config.input.pointer_scale.clamp(0.1, 8.0));
        (
            (ax * scale).clamp(-127.0, 127.0) as i16,
            (ay * scale).clamp(-127.0, 127.0) as i16,
        )
    }

    /// v1.1.0 beta.1 (T-110-B2) — the configured turbo/autofire button mask
    /// (empty = off). The gate itself is applied at latch keyed on the emulated
    /// frame; this just resolves which buttons participate.
    fn turbo_mask(&self) -> Buttons {
        let mut m = Buttons::empty();
        if self.config.input.turbo_a {
            m |= Buttons::A;
        }
        if self.config.input.turbo_b {
            m |= Buttons::B;
        }
        m
    }

    /// v2.8.0 Phase 5 increment 3 — `true` when the dedicated emulation
    /// thread owns single-player frame production (spawned + a ROM loaded +
    /// netplay inactive). When it does, the winit thread's synchronous
    /// produce paths (`pace_frames` single-player branch,
    /// `display_sync_produce`) stand down and only present; netplay always
    /// runs synchronously (the thread is paused). Always `false` when the
    /// `emu-thread` feature is off (the synchronous Phases 0-4 drive).
    #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
    const fn emu_thread_drives(&self) -> bool {
        self.emu_thread.is_some() && !self.netplay.is_active()
    }

    /// `emu_thread_drives` stub for the native build with the `emu-thread`
    /// feature OFF (the synchronous A/B path); production is always
    /// synchronous. wasm has no caller (its produce paths are all
    /// `not(target_arch = "wasm32")`-excluded), so no stub is needed there.
    #[cfg(all(not(target_arch = "wasm32"), not(feature = "emu-thread")))]
    #[allow(clippy::unused_self)]
    const fn emu_thread_drives(&self) -> bool {
        false
    }

    /// v2.8.0 Phase 5 increment 3 — publish the latest input snapshot into
    /// the emulation thread's lock-free [`crate::emu_thread::SharedInput`]
    /// so the next produced frame latches it. No-op when the thread isn't
    /// spawned. Native-only + `emu-thread`.
    #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
    fn publish_shared_input(&mut self) {
        if let Some(thread) = self.emu_thread.as_ref() {
            thread.shared_input().publish(&self.frame_inputs());
            // Fast-forward is a control-block flag (not part of the per-frame
            // input snapshot), so push the live held state alongside.
            thread
                .control()
                .set_fast_forward(self.input.fast_forward_held());
        }
        // v1.2.0 Workstream D — the published snapshot carried this frame's
        // mouse motion; drain so the next publish reports only new movement.
        self.drain_mouse_motion();
    }

    /// v2.8.0 Phase 5 increment 3 — publish the active pacing regime + the
    /// current per-region frame duration to the emulation thread's control
    /// block. Called from `resolve_pacing` and the ROM-reload path. No-op
    /// when the thread isn't spawned. Native-only + `emu-thread`.
    #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
    fn publish_emu_thread_regime(&self) {
        if let Some(thread) = self.emu_thread.as_ref() {
            let regime = match self.active_pacing {
                ActivePacing::Wallclock => crate::emu_thread::regime::WALLCLOCK,
                ActivePacing::Display => crate::emu_thread::regime::DISPLAY,
                ActivePacing::Vrr => crate::emu_thread::regime::VRR,
            };
            thread
                .control()
                .set_regime(regime, self.emu.lock().frame_duration);
        }
    }

    /// v2.8.0 Phase 5 increment 3 — spawn the dedicated emulation thread once
    /// `Gfx` + audio are ready. The thread is given the shared
    /// [`crate::emu::EmuHandle`], a `Send` [`crate::audio::AudioProducer`]
    /// made from the cpal output (the stream + consumer callback stay here),
    /// and the proxy for [`AppEvent::EmuFrame`]. It idles until a ROM loads
    /// (`finish_start_nes` flips `set_has_rom`). No-op if already spawned or
    /// the proxy is missing.
    #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
    fn spawn_emu_thread(&mut self) {
        if self.emu_thread.is_some() {
            return;
        }
        let Some(proxy) = self.event_proxy.clone() else {
            eprintln!("rustynes: emu thread not spawned (no event-loop proxy)");
            return;
        };
        let producer = self
            .audio
            .as_ref()
            .map(|a| a.make_producer(self.config.audio.drc));
        let control = std::sync::Arc::new(crate::emu_thread::EmuControl::new());
        // v3.8.3 — with what holds now, hardcore above all: a saved login has begun it by
        // here, and the thread's first frame ran on "nothing is refused".
        let shared_input = std::sync::Arc::new(self.new_shared_input());
        // v1.5.0 H1 — the emu thread publishes produced frames into this
        // shared handoff; the present path takes them lock-free.
        self.present_buffer.reset();
        self.emu_thread = Some(crate::emu_thread::EmuThread::spawn(
            self.emu.clone(),
            producer,
            proxy,
            control,
            shared_input,
            std::sync::Arc::clone(&self.present_buffer),
        ));
    }

    /// What the emulation thread finds published when it starts.
    #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
    fn new_shared_input(&self) -> crate::emu_thread::SharedInput {
        let shared = crate::emu_thread::SharedInput::default();
        shared.publish(&self.frame_inputs());
        shared
    }

    /// v2.8.0 Phase 5 increment 3 — handle [`AppEvent::EmuFrame`]: the emu
    /// thread just produced a frame, so the winit thread does the UI-side
    /// housekeeping (perf/HUD/FDS/perf-log pushes), drives RA (it stays on
    /// this thread), republishes input for the next frame, and requests a
    /// redraw. Native-only + `emu-thread`.
    #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
    fn on_emu_frame(&mut self) {
        // v2.7.3 (DESK-03) — let the thread post the next wakeup. First, so a
        // frame produced while this handler runs still gets one.
        if let Some(thread) = self.emu_thread.as_ref() {
            thread.control().frame_event_handled();
        }
        // RA stays on the winit thread (`rc_client` is single-threaded): the
        // emu thread produced with `ra: None`, so evaluate here the frames it
        // finished since the last time, each on the memory it left (v3.8.3,
        // `ra_frames`) — mirroring the synchronous path's in-produce RA drive +
        // `apply_produce_fx`.
        #[cfg(feature = "retroachievements")]
        self.poll_ra();
        // v3.8.2 (S4.1) — after RA has been driven, as the synchronous path drives
        // it inside the produce.
        if let Some(thread) = self.emu_thread.as_ref() {
            let control = std::sync::Arc::clone(thread.control());
            self.deliver_break_stop(&control);
        }
        self.post_produce_housekeeping();
        self.pump_gamepad();
        self.publish_shared_input();
        if let Some(gfx) = self.gfx.as_ref() {
            gfx.window.request_redraw();
        }
    }

    /// v3.8.2 (S4.1) — a breakpoint stopped the emulation thread: pause and open
    /// the debugger, then let the thread go. In that order, or it could run a
    /// frame between the two.
    #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
    fn deliver_break_stop(&mut self, control: &crate::emu_thread::EmuControl) {
        if let Some((stop, console)) = control.break_stop() {
            // Not for a game closed or replaced in the meantime: the next one
            // would pause with this one's address.
            if self.emu.lock().installs() == console {
                self.stop_at_break(stop);
            }
            control.release_break_stop();
        }
    }

    /// Act on the UI-thread side effects a core produce surfaced (RA status
    /// push + login-edge token persistence / game identify).
    // On the default build (RA feature off) the body is empty, so self/fx
    // are unused and the fn is const-able — all artifacts of the cfg.
    #[allow(
        clippy::needless_pass_by_value,
        clippy::needless_pass_by_ref_mut,
        clippy::unused_self,
        clippy::missing_const_for_fn,
        unused_variables
    )]
    fn apply_produce_fx(&mut self, fx: crate::emu::ProduceFx) {
        if let Some(stop) = fx.break_stop() {
            self.stop_at_break(stop);
        }
        #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
        {
            self.settle_ra();
            if fx.ra_polled {
                self.show_ra_status();
            }
        }
    }

    /// Give the windows the RA session as it is now. After [`Self::settle_ra`],
    /// which may change it.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    fn show_ra_status(&mut self) {
        if let (Some(ra), Some(debugger)) = (self.ra.as_ref(), self.debugger.as_mut()) {
            debugger.set_cheevos_status(crate::debugger::CheevosStatusView::from_session(ra));
        }
    }

    /// Poll the RA session between frames, with those the emulation thread has finished
    /// since the last time, if there are any.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    fn poll_ra(&mut self) {
        {
            let mut guard = self.emu.lock();
            if let Some(ra) = self.ra.as_mut() {
                crate::emu::drive_ra_frames(&mut guard, ra);
            }
        }
        self.settle_ra();
        self.show_ra_status();
    }

    /// v3.8.2 — while no frame of a single game runs (no game, paused, or netplay, where
    /// frames are not evaluated) nothing else polls RA,
    /// so a login under way would not end, nor the hardcore that a saved one
    /// brings, nor would the game's achievements arrive after it. Also keeps the
    /// achievements window up to date.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    fn poll_ra_login(&mut self) {
        let Some(ra) = self.ra.as_mut() else { return };
        if ra.waits_for_server() {
            self.poll_ra();
            return;
        }
        ra.expire_toasts();
        self.show_ra_status();
    }

    /// Act on what a poll of the RA session changed: a login that has just
    /// succeeded, and a hardcore that has ended.
    ///
    /// After a login: keep the new token, and identify the running game, which
    /// could not be loaded into `rc_client` before it.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    fn settle_ra(&mut self) {
        let Some(ra) = self.ra.as_mut() else { return };
        let logged_in = ra.take_just_logged_in();
        if ra.take_hardcore_lifted() {
            self.publish_ra_hardcore();
            self.genie_codes_due = true;
        }
        self.give_back_genie_codes();
        if logged_in {
            self.persist_ra_token_if_new();
            self.start_ra_hardcore_if_due(false);
            // Not again if it has it (the same account, or it was asked for while the
            // login was under way): that would lose the running game's progress.
            if self
                .ra
                .as_ref()
                .is_some_and(rustynes_ra::RaSession::needs_game)
            {
                self.load_ra_game();
            }
        }
    }

    /// v3.8.2 — why hardcore cannot start now: it power-cycles the game, and that
    /// would destroy what the player is doing.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    fn ra_hardcore_must_wait(&self) -> Option<HardcoreWait> {
        const NEXT: &str =
            "This game goes on without hardcore, which starts at the next Power Cycle or game";
        let (recording, playing) = self.movie_session();
        let owners = crate::session_policy::SessionOwners {
            recording,
            playing,
            netplay: self.netplay_is_active(),
            hardcore: false,
        };
        if crate::session_policy::refusal(TimelineAction::PowerCycle, owners).is_some() {
            return Some(HardcoreWait {
                refusal: "Stop the movie or netplay session before enabling hardcore",
                goes_on: NEXT,
            });
        }
        if self.emu.lock().race.is_active() {
            return Some(HardcoreWait {
                refusal: "End the ghost race before enabling hardcore",
                goes_on: NEXT,
            });
        }
        // A `TAStudio` session outlives its window, and a Power Cycle does not end it.
        if self
            .debugger
            .as_ref()
            .is_some_and(crate::debugger::DebuggerOverlay::tas_active)
        {
            return Some(HardcoreWait {
                refusal: "Save the TAStudio project and load the game again before enabling hardcore",
                goes_on: "This game goes on without hardcore, as TAStudio has it: save the project \
                          and load the game again to start it",
            });
        }
        // v3.7.0 (security review): live ROM edits are refused WHILE hardcore is
        // on, but starting it only power-cycles, and `Nes::power_cycle` keeps the
        // mapper and its edited buffers. So a ROM patched before would run in
        // hardcore. Refuse rather than revert: reverting would discard unsaved
        // edits.
        self.emu.lock().has_rom_edits().then_some(HardcoreWait {
            refusal: "Save the patch and load the patched ROM, or Reset edits, before enabling \
                      hardcore",
            goes_on: "This game goes on without hardcore, as it has unsaved ROM edits: save the \
                      patch and load the patched ROM, or Reset edits and Power Cycle",
        })
    }

    /// v3.8.2 — put RA hardcore in force if it is due (`RaSession::hardcore_due`:
    /// wanted, and logged in or logging in with a saved token). With a game running
    /// this is the only way in, and it resets it, so nothing done before it counts.
    /// ([`Self::start_ra_hardcore_with_new_game`] is the way in with a new one.)
    ///
    /// Asked when that may have changed (a login, the panel's switch) and at the
    /// player's own Power Cycle (`asked`). Only a login that has succeeded costs a
    /// running game: while a saved one is tried, nothing is restarted unless the
    /// player asks for it. If it has to wait ([`Self::ra_hardcore_must_wait`]) the
    /// game stays a casual one, whose unlocks rcheevos reports as casual.
    ///
    /// Returns whether it power-cycled the game.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    fn start_ra_hardcore_if_due(&mut self, asked: bool) -> bool {
        let Some(ra) = self.ra.as_ref().filter(|ra| ra.hardcore_due()) else {
            return false;
        };
        let logged_in = ra.login == rustynes_ra::LoginState::LoggedIn;
        let running = self.emu.lock().nes.is_some();
        if running && !asked && !logged_in {
            return false;
        }
        if let Some(wait) = self.ra_hardcore_must_wait() {
            self.tell_about_hardcore(wait.goes_on);
            return false;
        }
        if !self.arm_ra_hardcore() {
            return false;
        }
        self.stop_what_hardcore_forbids();
        if running {
            self.do_power_cycle();
            self.tell_about_hardcore(if asked {
                "Power cycled: hardcore mode is on"
            } else {
                "Hardcore mode is on, so the game was restarted"
            });
        }
        running
    }

    /// v3.8.2 — hardcore for a game that is being installed, if it is due. It has run
    /// no frame, so there is nothing to reset and nothing to say: installing it has
    /// ended the movie, the race, the `TAStudio` session and the ROM edits of the one
    /// before, and the achievement runtime is about to load it.
    ///
    /// Called with the core locked, before the emulation thread can run the game; it
    /// takes no lock. The caller calls [`Self::stop_what_hardcore_forbids`] after.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    fn start_ra_hardcore_with_new_game(&mut self) -> bool {
        !self.netplay.is_active() && self.arm_ra_hardcore()
    }

    /// Set the flag, and tell everybody. The caller resets the console.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    fn arm_ra_hardcore(&mut self) -> bool {
        let started = self
            .ra
            .as_mut()
            .is_some_and(rustynes_ra::RaSession::start_hardcore);
        if started {
            self.publish_ra_hardcore();
        }
        started
    }

    /// End what may be under way and is not allowed in hardcore, beside what the
    /// frame itself drops (`EmuCore::produce_one_frame`).
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    fn stop_what_hardcore_forbids(&mut self) {
        // A search for the player's character, or its question.
        self.race_ui.find.stop();
        #[cfg(feature = "scripting")]
        if self.script.is_some() {
            self.handle_script_action(crate::debugger::ScriptAction::Stop);
        }
        if self.speed < 1.0 {
            self.set_speed(1.0);
        }
    }

    /// Without the RA feature nothing is ever due.
    #[cfg(not(all(not(target_arch = "wasm32"), feature = "retroachievements")))]
    #[allow(clippy::unused_self, clippy::needless_pass_by_ref_mut)]
    const fn start_ra_hardcore_if_due(&mut self, _asked: bool) -> bool {
        false
    }

    /// The player's Power Cycle, which starts a hardcore that waited. Returns whether
    /// the caller has to say that it was done: not when hardcore has said something.
    fn power_cycle_by_player(&mut self) -> bool {
        if self.start_ra_hardcore_if_due(true) {
            return false;
        }
        self.do_power_cycle();
        #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
        if self
            .ra
            .as_ref()
            .is_some_and(rustynes_ra::RaSession::hardcore_due)
        {
            return false; // still waiting, and it has said for what
        }
        true
    }

    /// Say `what` on the status line and, as that may be hidden, where the
    /// unlocks are shown.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    fn tell_about_hardcore(&mut self, what: &str) {
        if let Some(ra) = self.ra.as_mut() {
            ra.notify(what);
        }
        self.ui.set_status(StatusMessage::info(what));
    }

    /// Tell the windows and the emulation thread that hardcore has begun or ended.
    ///
    /// To be called before the console is changed on account of it. The thread may
    /// take its next turn as soon as the console is let go, and would run it on what
    /// it was told last: a first frame in hardcore with cheats, or, after the end,
    /// one that clears the codes just given back.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    fn publish_ra_hardcore(&mut self) {
        let active = self.ra_hardcore_blocks();
        if let Some(debugger) = self.debugger.as_mut() {
            debugger.set_hardcore_active(active);
        }
        #[cfg(feature = "emu-thread")]
        self.publish_shared_input();
    }

    /// Whether the player's Game Genie codes may not go into the console now.
    ///
    /// Codes change the program. Under a movie or a `TAStudio` project they would
    /// make it another one than was recorded, and a netplay peer would part from the
    /// other. So they wait until nothing of the kind has the console, as they do in
    /// hardcore, which allows none.
    fn genie_codes_must_wait(&self) -> bool {
        let (recording, playing) = self.movie_session();
        self.ra_hardcore_blocks()
            || self.netplay_is_active()
            || recording
            || playing
            || self
                .debugger
                .as_ref()
                .is_some_and(crate::debugger::DebuggerOverlay::tas_active)
    }

    /// Put the player's Game Genie codes into the core once they may go there, if
    /// they are not in it: hardcore had removed them (`EmuCore::produce_one_frame`),
    /// or the Cheats window was edited while they had to wait.
    ///
    /// Asked at every turn of the event loop, so also while the game is paused:
    /// whatever ends (a movie, a session, `TAStudio`) needs no call of its own.
    fn give_back_genie_codes(&mut self) {
        let due = self.genie_codes_due
            || self
                .debugger
                .as_ref()
                .is_some_and(crate::debugger::DebuggerOverlay::genie_codes_wait);
        if !due || self.genie_codes_must_wait() {
            return;
        }
        self.genie_codes_due = false;
        let mut guard = self.emu.lock();
        if let (Some(debugger), Some(nes)) = (self.debugger.as_mut(), guard.nes.as_mut()) {
            debugger.reapply_genie_codes(nes);
        }
    }

    /// The debugger stopped the game: pause, open the CPU panel and say where.
    /// One place for the synchronous drive and the emulation thread's.
    fn stop_at_break(&mut self, stop: crate::emu::BreakStop) {
        self.set_paused(true);
        if !self.ui.paused {
            // Refused (netplay, hardcore's pause limit): it has said why, and the
            // game goes on.
            return;
        }
        if let Some(d) = self.debugger.as_mut() {
            d.open_chip_panel(crate::debugger::ChipPanel::Cpu);
        }
        // v1.1.0 beta.2 (Workstream C) — a breakpoint fired: the user lands on the
        // stopped PC.
        if let Some(pc) = stop.pc {
            self.ui.set_status(StatusMessage::info(format!(
                "Breakpoint hit at ${pc:04X} — paused"
            )));
        }
        // v1.4.0 Workstream D (D2) — an event-driven breakpoint fired: report the
        // kind + timing context.
        if let Some(hit) = stop.event {
            self.ui.set_status(StatusMessage::info(format!(
                "Event breakpoint: {} (${:04X}) — frame {} cyc {} sl {} dot {} — paused",
                hit.kind.label(),
                hit.addr,
                hit.frame,
                hit.cycle,
                hit.scanline,
                hit.dot
            )));
        }
    }

    /// v2.7.0 — `true` when `RetroAchievements` hardcore is in force, so the
    /// "soft" affordances (save-state load, rewind,
    /// cheats, frame-advance, RAM-watch) must be refused. Never without a login
    /// (v3.8.2; the `rustynes_ra` crate docs have the table). Always `false` when
    /// the `retroachievements` feature is off or no session is active, so every
    /// gated site is a no-op on the default build.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    fn ra_hardcore_blocks(&self) -> bool {
        self.ra
            .as_ref()
            .is_some_and(rustynes_ra::RaSession::hardcore_blocks)
    }

    /// v2.7.0 — the hardcore-gating predicate, always `false` when the
    /// `retroachievements` feature is not built (no RA session can exist), so
    /// the gated sites compile to plain no-ops on the default build.
    #[cfg(not(all(not(target_arch = "wasm32"), feature = "retroachievements")))]
    #[allow(clippy::unused_self)]
    const fn ra_hardcore_blocks(&self) -> bool {
        false
    }

    /// v1.7.0 "Forge" H2 — hardcore pause-gating. rcheevos throttles how often
    /// the player may pause in hardcore (to prevent pause-abuse). Returns
    /// `Some(frames_remaining)` when a pause must be deferred, or `None` when a
    /// pause is allowed right now. In softcore / no-game / feature-off this is
    /// always `None` (a pause is always allowed). Only call when actually trying
    /// to pause — the rcheevos call is stateful.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    fn ra_pause_gate(&mut self) -> Option<u32> {
        self.ra.as_mut().and_then(|ra| {
            let (allowed, frames) = ra.can_pause();
            if allowed { None } else { Some(frames) }
        })
    }

    /// v1.7.0 "Forge" H2 — the pause-gating predicate, always `None` when the
    /// `retroachievements` feature is not built, so `set_paused` compiles to the
    /// unchanged path on the default build.
    #[cfg(not(all(not(target_arch = "wasm32"), feature = "retroachievements")))]
    #[allow(clippy::unused_self, clippy::needless_pass_by_ref_mut)]
    const fn ra_pause_gate(&mut self) -> Option<u32> {
        None
    }

    /// PR #75 review (H1) — load-state restores the timeline, so it is forbidden
    /// while a TAS movie is RECORDING (it would rewrite the recording) OR PLAYING
    /// BACK (it would desync playback). The File menu greys "Load State" /
    /// "Load from Slot" out under this same condition (`ui_shell::rom_interactive`
    /// = `rom && !replay_locked`), but the hotkey + `MenuAction` dispatch must
    /// honour it too — otherwise the greyed item is bypassable via the bound key.
    /// Behaviour-parity note: the `GeraNES` reference emulator applies an
    /// equivalent replay-interaction lockout (observed as a black-box oracle; no
    /// code derived from it).
    ///
    /// Restored 2026-12-19 (v3.8.0): until v2.3.0 (`be4fbef0`) this read "Mirrors `GeraNES`
    /// `replayInteractionLocked` / `replayRecordingActive`." Those are names from its source, so
    /// "observed as a black-box oracle; no code derived from it" is not established.
    fn replay_interaction_locked(&self) -> bool {
        let (recording, playing) = self.movie_session();
        recording || playing
    }

    /// Drop a coin into Vs. acceptor #1 (the main cabinet's on a
    /// `DualSystem`) and hold it for `VS_COIN_HOLD_FRAMES`; a no-op on a
    /// non-Vs. game. Callers have asked `session_policy` first (v3.5.0: one
    /// body for the menu item and the hotkey, which were two copies).
    fn insert_vs_coin(&self) {
        let mut guard = self.emu.lock();
        let emu = &mut *guard;
        if let Some(nes) = emu.nes.as_mut() {
            nes.insert_coin(0);
            emu.vs_coin_frames = VS_COIN_HOLD_FRAMES;
        } else if let Some(dual) = emu.dual.as_mut() {
            // v2.1.2 F2.1 — coin into the MAIN cabinet acceptor.
            dual.insert_coin(0);
            emu.vs_coin_frames = VS_COIN_HOLD_FRAMES;
        }
    }

    /// v3.5.0 — whether a movie is (recording, playing), for
    /// `session_policy`: a recording allows the inputs it records.
    fn movie_session(&self) -> (bool, bool) {
        let emu = self.emu.lock();
        (emu.movie.is_recording(), emu.movie.is_playing())
    }

    /// v2.9.9 (NF-11) — refuse `action` when a movie, a netplay session or RA
    /// hardcore owns the timeline; returns `true` (and puts the reason on the
    /// status line) when refused, `false` when the caller may proceed.
    ///
    /// Every dispatch site of a Reset, Power Cycle, disk change or state load
    /// calls this first — the hotkeys, the menu, the Save-States manager and
    /// the browser grid alike. Before v2.9.9 only the menu greyed these, so the
    /// bound key reached the same handler unguarded (F3 during a recording
    /// made a movie that no longer replays). The rule itself is
    /// [`crate::session_policy::refusal`]; this only gathers the three owners
    /// from the live session.
    fn refuse_timeline_action(&mut self, action: TimelineAction) -> bool {
        let (recording, playing) = self.movie_session();
        let owners = crate::session_policy::SessionOwners {
            recording,
            playing,
            netplay: self.netplay_is_active(),
            hardcore: self.ra_hardcore_blocks(),
        };
        match crate::session_policy::refusal(action, owners) {
            Some(reason) => {
                self.ui
                    .set_status(StatusMessage::info(reason.message(action)));
                true
            }
            None => false,
        }
    }

    /// v3.4.0 (`T-RA-HARDCORE`) — refuse `feature` when RA hardcore forbids
    /// it; returns `true` (with the reason on the status line) when refused.
    ///
    /// The rule is `session_policy::hardcore` (the table the mobile bridge
    /// enforces too); this only supplies the live hardcore flag. Every start
    /// site of a forbidden feature asks it: frame advance, a slowdown, movie
    /// playback and movie import, and a Lua script load. The rules that must
    /// also hold for a feature ALREADY running when hardcore takes effect are
    /// enforced where the frame runs (`EmuCore::produce_one_frame`: playback,
    /// Game Genie codes, rewind, raw cheats, pokes; `EmuCore::effective_frame_duration`:
    /// slowdown), in `pump_scripts` (a running script is stopped) and in the
    /// debugger overlay (forbidden windows close).
    fn refuse_hardcore(&mut self, feature: HardcoreFeature) -> bool {
        if crate::session_policy::hardcore::refuses(feature, self.ra_hardcore_blocks()) {
            self.ui.set_status(StatusMessage::info(
                crate::session_policy::hardcore::refusal_message(feature),
            ));
            true
        } else {
            false
        }
    }

    /// v2.7.0 — the per-ROM RA progress sidecar directory
    /// (`<data_dir>/ra-progress/`). `None` if no data dir is available.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    fn ra_progress_dir(&self) -> Option<PathBuf> {
        self.data_dir.as_ref().map(|d| d.join("ra-progress"))
    }

    /// v2.7.0 — the on-disk path of the RA progress sidecar for a given ROM
    /// SHA-256 (`<data_dir>/ra-progress/<hex>.rap`). `None` if no data dir.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    fn ra_progress_path(&self, rom_sha256: &[u8; 32]) -> Option<PathBuf> {
        self.ra_progress_dir()
            .map(|d| d.join(format!("{}.rap", crate::save_state::hex_sha256(rom_sha256))))
    }

    /// v2.7.0 — identify the freshly-loaded ROM with `RetroAchievements` and
    /// queue its saved progress sidecar (applied once the async load
    /// completes). No-op when no RA session is active. Native-only +
    /// feature-gated.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    fn load_ra_game(&mut self) {
        // Save the OUTGOING game's progress before switching ROMs.
        self.save_ra_progress();
        // Read the rom hash + sidecar path before borrowing `self.ra` mutably.
        let Some(rom_sha256) = self.emu.lock().nes.as_ref().map(|n| *n.rom_sha256()) else {
            return;
        };
        let sidecar = self
            .ra_progress_path(&rom_sha256)
            .and_then(|p| std::fs::read(p).ok());
        // The ROM bytes RA hashes are `self.rom_bytes` (set on every load).
        let rom = self.rom_bytes.clone();
        if let Some(ra) = self.ra.as_mut() {
            ra.begin_load_game(&rom, rom_sha256, sidecar);
        }
    }

    /// v2.7.0 — save the RA progress sidecar for the current game (on ROM
    /// close / exit). No-op when no RA session is active or no game loaded.
    /// Native-only + feature-gated.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    fn save_ra_progress(&mut self) {
        let Some(sha) = self
            .ra
            .as_ref()
            .and_then(rustynes_ra::RaSession::game_sha256)
        else {
            return;
        };
        let Some(path) = self.ra_progress_path(&sha) else {
            return;
        };
        let blob = self
            .ra
            .as_mut()
            .map(rustynes_ra::RaSession::serialize_progress);
        if let Some(blob) = blob {
            if blob.is_empty() {
                return;
            }
            // A failed create_dir_all makes the write below fail too, but with
            // a bare "not found"; say which directory could not be made.
            if let Some(parent) = path.parent()
                && let Err(e) = std::fs::create_dir_all(parent)
            {
                eprintln!(
                    "rustynes: cannot create RA progress dir {}: {e}",
                    parent.display()
                );
            }
            if let Err(e) = crate::atomic_write::write_atomic(&path, &blob) {
                eprintln!("rustynes: failed to save RA progress: {e}");
            }
        }
    }

    /// v2.7.0 — act on a cheevos panel request (login / logout / hardcore).
    /// Persists the returned login token / hardcore flag to config. Native-only
    /// + feature-gated.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    fn handle_cheevos_request(&mut self, req: crate::debugger::CheevosRequest) {
        use crate::debugger::CheevosRequest;
        let Some(ra) = self.ra.as_mut() else { return };
        match req {
            CheevosRequest::LoginPassword { username, password } => {
                ra.begin_login_password(&username, &password);
                // Persist the username now; the token is written after login
                // succeeds (polled in `persist_ra_token_if_new`).
                self.config.retroachievements.username = username;
                self.config.retroachievements.enabled = true;
                self.save_config_or_warn();
            }
            CheevosRequest::Logout => {
                ra.logout();
                self.settle_ra();
                self.config.retroachievements.token.clear();
                self.config.retroachievements.enabled = false;
                self.save_config_or_warn();
            }
            CheevosRequest::SetHardcore(on) => self.set_ra_hardcore(on),
        }
    }

    /// v3.4.0 (`T-RA-HARDCORE`) — switch RA hardcore on or off from the
    /// achievements panel.
    ///
    /// RA: "Switching from casual mode to hardcore mode is not allowed
    /// mid-session. This action must result in a full reset of the game.
    /// Switching from hardcore mode to casual mode is allowed mid-session"
    /// (compliance requirements, section B; section G lists "the ability to
    /// switch to hardcore mode without a reset of the game" as an automatic
    /// rejection). For a player who is logged in, turning it ON therefore:
    ///
    /// 1. is refused while a movie or a netplay session owns the timeline
    ///    (the reset would break the recording / desync the peer; the player
    ///    stops it first, the same refusal a Power Cycle gets);
    /// 2. stops a running Lua script and lifts any slowdown, so nothing
    ///    forbidden survives into the hardcore session; and
    /// 3. power-cycles a running game (a cold boot, not a soft reset: a soft
    ///    reset keeps the RAM a casual session prepared), which also calls
    ///    `rc_client_reset` and so re-enables achievement processing, which
    ///    rcheevos suspends from the switch until that reset.
    ///
    /// Without a login it is only remembered (v3.8.2): a login starts it, in the
    /// same way. Turning it OFF ends it at once.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    fn set_ra_hardcore(&mut self, on: bool) {
        let wait = on.then(|| self.ra_hardcore_must_wait()).flatten();
        let Some(ra) = self.ra.as_mut() else { return };
        let before = ra.hardcore_wanted();
        ra.set_hardcore_wanted(on);
        if ra.hardcore_due()
            && let Some(wait) = wait
        {
            // Not switched on, nor off if it was wanted and is waiting already.
            ra.set_hardcore_wanted(before);
            self.ui.set_status(StatusMessage::info(wait.refusal));
            return;
        }
        if on && !ra.hardcore_due() && !ra.hardcore_blocks() {
            self.ui.set_status(StatusMessage::info(
                "Hardcore mode will start when you log in",
            ));
        }
        self.config.retroachievements.hardcore = on;
        self.start_ra_hardcore_if_due(false);
        self.settle_ra();
        // Last, after any status above, so a failed save's error replaces it
        // (#719 review).
        self.save_config_or_warn();
    }

    /// v2.7.0 — if a login just completed, persist the returned token to config
    /// (so the next launch can token-login). Cheap: only writes when the token
    /// changed. Native-only + feature-gated.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    fn persist_ra_token_if_new(&mut self) {
        let Some(token) = self
            .ra
            .as_ref()
            .and_then(rustynes_ra::RaSession::user_token)
        else {
            return;
        };
        if !token.is_empty() && self.config.retroachievements.token != token {
            self.config.retroachievements.token = token;
            self.config.retroachievements.enabled = true;
            if let Some(name) = self
                .ra
                .as_ref()
                .and_then(rustynes_ra::RaSession::user_info)
                .map(|u| u.username)
            {
                self.config.retroachievements.username = name;
            }
            self.save_config_or_warn();
        }
    }

    /// Reset the running emulator (and keep `RetroAchievements` in sync when the
    /// feature is active — Reset is always allowed, even in hardcore).
    fn do_reset(&mut self) {
        {
            let mut guard = self.emu.lock();
            guard.leave_split_frame();
            // v3.8.3 — a cabinet's Reset button is on both of its consoles.
            if let Some(dual) = guard.dual.as_mut() {
                for console in <[&mut Nes; 2]>::from(dual.split_mut()) {
                    console.reset();
                }
            }
            if let Some(nes) = guard.nes.as_mut() {
                nes.reset();
                // v1.0.0 (UX3 BUG-3) — re-apply the configured Game Genie codes
                // to the post-reset core (disjoint borrow: `guard.nes` + the
                // separate `debugger` field), so cheats keep working across a
                // Reset even with the Cheats panel closed. A no-op when no codes
                // are enabled (the no-cheat path stays byte-identical).
                if let Some(debugger) = self.debugger.as_mut() {
                    debugger.reapply_genie_codes(nes);
                    // v1.7.0 "Forge" Workstream C (C1/C2) — the reconstructed
                    // call stack + access counters are stale after a reset.
                    debugger.reset_debug_telemetry();
                }
            }
            // v1.7.0 "Forge" H4 — a reset starts a fresh lag-frame tally.
            guard.reset_lag_frames();
            // v2.9.9 (NF-13) — and a fresh history timeline: a `.rnm` records
            // input only, so a clip spanning the Reset could not replay it.
            guard.history.clear();
            // v3.8.2 — for the same reason a recording that spans it is unattested.
            guard.movie.invalidate_attestation();
        }
        // v2.1.10 "Creator Tools" (B9) — notify any Lua `reset` event callbacks.
        // Output-only (no `Nes`), fired outside the emu lock; a callback raise is
        // logged to the script console rather than aborting the reset.
        #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
        if let Some(engine) = self.script.as_mut()
            && engine.needs_reset_event()
            && let Err(e) = engine.fire_reset()
            && let Some(dbg) = self.debugger.as_mut()
        {
            dbg.script_panel().set_error(format!("reset event: {e}"));
        }
        #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
        self.reset_ra();
    }

    /// v1.0.0 — dispatch a UX-shell [`crate::ui_shell::MenuAction`]. Run AFTER
    /// the egui pass (the build closure cannot hold `&mut self`).
    #[allow(clippy::too_many_lines)]
    fn dispatch_menu_action(
        &mut self,
        action: crate::ui_shell::MenuAction,
        event_loop: &ActiveEventLoop,
    ) {
        use crate::ui_shell::{MenuAction, StatusMessage};
        match action {
            MenuAction::OpenRom => {
                #[cfg(not(target_arch = "wasm32"))]
                self.open_rom_dialog();
            }
            MenuAction::LoadRom(path) => {
                // The Recent-ROMs menu is native-only (filesystem paths), so on
                // wasm this arm is unreachable — drop the payload to keep the
                // match exhaustive without an unused binding.
                #[cfg(not(target_arch = "wasm32"))]
                self.load_rom_from_path(&path);
                #[cfg(target_arch = "wasm32")]
                let _ = path;
            }
            MenuAction::ClearRecent => {
                self.config.recent_roms.paths.clear();
                // The status first, so a failed save's error replaces it.
                self.ui
                    .set_status(StatusMessage::info("Recent ROMs cleared"));
                #[cfg(not(target_arch = "wasm32"))]
                self.save_config_or_warn();
            }
            MenuAction::CloseRom => {
                self.close_rom();
            }
            MenuAction::SaveState => {
                // v2.9.8: the toast reports what happened. It used to say
                // "State saved" / "State loaded" whatever the outcome, so a
                // refused state looked like a successful load.
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let result = self.handle_save_state(self.active_save_slot);
                    self.report_state_result(result, "State saved".into());
                }
                // The browser write is asynchronous: a neutral status now, the
                // real outcome when the task finishes (v2.9.9, NF-19).
                #[cfg(target_arch = "wasm32")]
                {
                    self.handle_save_state_wasm(self.active_save_slot);
                    self.ui.set_status(StatusMessage::info("Saving state..."));
                }
            }
            MenuAction::LoadState => {
                if !self.refuse_timeline_action(TimelineAction::LoadState) {
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        let result = self.handle_load_state(self.active_save_slot);
                        self.report_state_result(result, "State loaded".into());
                    }
                    // The browser read is asynchronous; see the save above.
                    #[cfg(target_arch = "wasm32")]
                    {
                        self.handle_load_state_wasm(self.active_save_slot);
                        self.ui.set_status(StatusMessage::info("Loading state..."));
                    }
                }
            }
            MenuAction::Quit => self.quit(event_loop),
            #[cfg(not(target_arch = "wasm32"))]
            MenuAction::Leave(answer) => self.answer_leaving(answer),
            MenuAction::TogglePause => {
                // A manual pause/resume takes ownership of the pause state, so
                // a subsequent focus-regain must not auto-resume it (and a
                // manual resume clears any pending auto-pause flag).
                self.auto_paused = false;
                self.set_paused(!self.ui.paused);
            }
            MenuAction::Reset => {
                if !self.refuse_timeline_action(TimelineAction::Reset) {
                    self.do_reset();
                    self.ui.set_status(StatusMessage::info("Reset"));
                }
            }
            MenuAction::PowerCycle => {
                if !self.refuse_timeline_action(TimelineAction::PowerCycle)
                    && self.power_cycle_by_player()
                {
                    self.ui.set_status(StatusMessage::info("Power cycled"));
                }
            }
            MenuAction::ToggleFullscreen => {
                self.toggle_fullscreen();
            }
            MenuAction::ToggleMenuBar => {
                self.ui.menu_visible = !self.ui.menu_visible;
            }
            MenuAction::SetWindowScale(scale) => {
                self.set_window_scale(scale);
            }
            MenuAction::CycleDiskSide => {
                if !self.refuse_timeline_action(TimelineAction::DiskSwap) {
                    self.cycle_disk_side();
                }
            }
            MenuAction::SelectBundleSlot(slot) => {
                // v3.5.0 (`FE-04`) — a cartridge-bundle slot is a ROM load of
                // that slot through the manifest, so the bundle stays open.
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(manifest) = self.bundle.as_ref().map(|b| b.bundle.manifest_path.clone())
                {
                    self.load_rom_at(&manifest, slot);
                }
                #[cfg(target_arch = "wasm32")]
                let _ = slot;
            }
            MenuAction::NewBundle => {
                #[cfg(not(target_arch = "wasm32"))]
                self.new_bundle_dialog();
            }
            MenuAction::SetDiskSide(side) => {
                if !self.refuse_timeline_action(TimelineAction::DiskSwap) {
                    self.set_disk_side(side);
                }
            }
            MenuAction::ScanBarcode(code) => {
                // v3.2.0 — a Datach scan is not in a movie's or netplay's
                // input stream, so it is refused (with the reason) while
                // either owns the timeline, like a disk swap.
                if !self.refuse_timeline_action(TimelineAction::BarcodeScan) {
                    self.scan_barcode(&code);
                }
            }
            // v3.7.4 (IN-3) — the Data Recorder. The transport is recorded in
            // a movie (`ExtraInput::tape`), so a recording allows it; a tape
            // load changes the medium, which no movie carries.
            MenuAction::TapeAttach(on) => {
                if !self.refuse_timeline_action(TimelineAction::TapeTransport) {
                    self.tape_control(|nes| nes.set_data_recorder_attached(on));
                }
            }
            MenuAction::TapeMode(mode) => {
                if !self.refuse_timeline_action(TimelineAction::TapeTransport) {
                    self.tape_control(|nes| nes.set_tape_mode(mode));
                }
            }
            MenuAction::TapeRewind => {
                if !self.refuse_timeline_action(TimelineAction::TapeTransport) {
                    self.tape_control(Nes::tape_rewind);
                }
            }
            MenuAction::TapeLoadWav => {
                if !self.refuse_timeline_action(TimelineAction::TapeLoad) {
                    #[cfg(not(target_arch = "wasm32"))]
                    self.tape_load_wav();
                }
            }
            MenuAction::TapeSaveWav => {
                #[cfg(not(target_arch = "wasm32"))]
                self.tape_save_wav();
            }
            MenuAction::Screenshot => {
                #[cfg(not(target_arch = "wasm32"))]
                self.take_screenshot();
            }
            MenuAction::ScreenshotToClipboard => {
                #[cfg(not(target_arch = "wasm32"))]
                self.screenshot_to_clipboard();
            }
            MenuAction::SetSaveSlot(slot) => {
                self.active_save_slot = slot;
                self.ui
                    .set_status(StatusMessage::info(format!("Save slot {}", slot + 1)));
            }
            MenuAction::SaveStateSlot(slot) => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let result = self.handle_save_state(slot);
                    self.report_state_result(result, format!("Saved to slot {}", slot + 1));
                }
                #[cfg(target_arch = "wasm32")]
                {
                    self.handle_save_state_wasm(slot);
                    self.ui.set_status(StatusMessage::info("Saving state..."));
                }
            }
            MenuAction::LoadStateSlot(slot) => {
                if !self.refuse_timeline_action(TimelineAction::LoadState) {
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        let result = self.handle_load_state(slot);
                        self.report_state_result(result, format!("Loaded from slot {}", slot + 1));
                    }
                    #[cfg(target_arch = "wasm32")]
                    {
                        self.handle_load_state_wasm(slot);
                        self.ui.set_status(StatusMessage::info("Loading state..."));
                    }
                }
            }
            MenuAction::MovieRecordToggle => {
                #[cfg(not(target_arch = "wasm32"))]
                self.handle_movie_record_toggle();
                #[cfg(target_arch = "wasm32")]
                self.handle_movie_record_toggle_wasm();
            }
            MenuAction::MoviePlayToggle => {
                #[cfg(not(target_arch = "wasm32"))]
                self.handle_movie_play_toggle();
                #[cfg(target_arch = "wasm32")]
                self.handle_movie_play_toggle_wasm();
            }
            #[cfg(not(target_arch = "wasm32"))]
            MenuAction::Race(r) => self.handle_race_request(r),
            MenuAction::MovieBranch => {
                #[cfg(not(target_arch = "wasm32"))]
                self.handle_movie_branch();
                #[cfg(target_arch = "wasm32")]
                self.handle_movie_branch_wasm();
            }
            MenuAction::MovieImport => {
                #[cfg(not(target_arch = "wasm32"))]
                self.handle_movie_import();
            }
            MenuAction::MovieExport => {
                #[cfg(not(target_arch = "wasm32"))]
                self.handle_movie_export();
            }
            MenuAction::MovieExportSubtitles => {
                #[cfg(not(target_arch = "wasm32"))]
                self.handle_movie_export_subtitles();
            }
            MenuAction::HistoryExportClip { seconds } => {
                #[cfg(not(target_arch = "wasm32"))]
                self.handle_history_export_clip(seconds);
                #[cfg(target_arch = "wasm32")]
                let _ = seconds;
            }
            MenuAction::FrameAdvance => {
                self.request_frame_advance();
            }
            MenuAction::ToggleVirtualPad => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    self.virtual_pad.visible = !self.virtual_pad.visible;
                }
            }
            MenuAction::OpenSaveStates => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    // Force a fresh rebuild on the next egui pass (which has the
                    // `ctx` needed to upload thumbnail textures).
                    self.save_states_ui.invalidate_all();
                    self.save_states_ui.open = true;
                    if let Some(gfx) = self.gfx.as_ref() {
                        gfx.window.request_redraw();
                    }
                }
                #[cfg(target_arch = "wasm32")]
                {
                    // v1.4.0 E2 — open the browser Save-States grid and kick
                    // off the async IndexedDB slot scan for the current ROM.
                    let sha = self.emu.lock().loaded_rom_sha256();
                    crate::wasm_save_states::open(sha);
                    if let Some(gfx) = self.gfx.as_ref() {
                        gfx.window.request_redraw();
                    }
                }
            }
            MenuAction::SetSpeed(speed) => {
                self.set_speed(speed);
            }
            MenuAction::SetOverscan(on) => {
                if let Some(gfx) = self.gfx.as_mut() {
                    gfx.set_hide_overscan(on);
                    gfx.window.request_redraw();
                }
            }
            MenuAction::AvRecordToggle => {
                #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
                self.handle_av_record_toggle();
            }
            MenuAction::InsertCoin => {
                // v3.5.0 — recorded by a movie; refused during playback and
                // netplay (`session_policy`).
                if !self.refuse_timeline_action(TimelineAction::InsertCoin) {
                    self.insert_vs_coin();
                }
            }
            MenuAction::OpenPanel(panel) => {
                // v1.6.0 "Studio" A2 — opening TAStudio on a loaded ROM starts a
                // session by anchoring the editor on the current emulator state.
                if panel == crate::debugger::ToolPanel::TasStudio {
                    self.ensure_tas_editor();
                }
                // wasm32: `Netplay` means the BROWSER lobby, not the UDP panel.
                // A browser cannot open a UDP socket, so `netplay_panel` renders
                // only a "native-only" note there -- routing to it would offer
                // the user a window that says it does not work. The lobby is an
                // `App`-owned window rather than a `ToolPanel`, and it draws
                // inside the overlay's egui frame, so the overlay has to be
                // forced visible exactly as `open_chip_panel` does.
                #[cfg(target_arch = "wasm32")]
                if panel == crate::debugger::ToolPanel::Netplay {
                    self.wasm_lobby.open = true;
                    if let Some(d) = self.debugger.as_mut() {
                        d.force_visible();
                    }
                    return;
                }
                if let Some(d) = self.debugger.as_mut() {
                    d.open_panel(panel);
                }
            }
            MenuAction::OpenChipPanel(panel) => {
                if let Some(d) = self.debugger.as_mut() {
                    d.open_chip_panel(panel);
                }
            }
            MenuAction::LoadHdPack => {
                #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                self.load_hd_pack_dialog();
            }
            MenuAction::UnloadHdPack => {
                #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                self.unload_hd_pack();
            }
            MenuAction::HdPackBuilderStart => {
                #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                self.hd_pack_builder_start();
            }
            MenuAction::HdPackBuilderStop => {
                #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                self.hd_pack_builder_stop();
            }
            MenuAction::LoadSymbols => {
                #[cfg(not(target_arch = "wasm32"))]
                self.load_symbols_dialog();
            }
            MenuAction::ClearSymbols => {
                if let Some(d) = self.debugger.as_mut() {
                    d.clear_symbols();
                }
                #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
                self.refresh_script_symbols();
            }
            MenuAction::OpenDocumentation => {
                // v1.5.0 "Lens" Workstream I10 — open the in-app Documentation
                // browser. Native-only (the panel reuses the native `cli` topic
                // registry); the wasm dispatch is a no-op.
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(d) = self.debugger.as_mut() {
                    d.open_documentation();
                }
            }
        }
    }

    /// v1.4.0 Workstream D (D1) — pick a symbol/label file (`.sym` / Mesen
    /// `.mlb` / FCEUX `.nl`), parse it, and merge its labels into the debugger's
    /// annotation map. Display-only (the deterministic core is untouched);
    /// native-only (it reads a picked file). No-op if the debugger isn't built.
    #[cfg(not(target_arch = "wasm32"))]
    fn load_symbols_dialog(&mut self) {
        let Some(path) = crate::dialogs::FileDialog::new()
            .add_filter("Symbol / source-map files", &["sym", "mlb", "nl", "dbg"])
            .add_filter("All files", &["*"])
            .pick_file()
        else {
            return;
        };
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase);
        // v1.7.0 "Forge" Workstream C (C3) — a ca65/cc65 `.dbg` file maps source
        // lines (handled separately from the name-only symbol formats).
        if ext.as_deref() == Some("dbg") {
            self.load_source_map_file(&path);
            return;
        }
        let format = ext
            .as_deref()
            .and_then(crate::symbols::SymbolFormat::from_extension);
        let Some(format) = format else {
            self.ui.set_status(crate::ui_shell::StatusMessage::error(
                "Unrecognized file extension (expected .sym / .mlb / .nl / .dbg)",
            ));
            return;
        };
        let text = match crate::bounded_read::read_to_string(&path) {
            Ok(t) => t,
            Err(e) => {
                self.ui
                    .set_status(crate::ui_shell::StatusMessage::error(format!(
                        "symbol load failed: {e}"
                    )));
                return;
            }
        };
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("symbols")
            .to_owned();
        if let Some(d) = self.debugger.as_mut() {
            d.load_symbols(&name, &text, format);
            d.open_chip_panel(crate::debugger::ChipPanel::Cpu);
            self.ui
                .set_status(StatusMessage::info(format!("Loaded symbols from {name}")));
        }
        // v1.5.0 B4 — push the freshly-loaded labels into a running Lua script's
        // `sym:` query tables (no-op if no script is loaded). The dev/TAS symbol
        // bridge is native-only (mlua); guard the call to match
        // `refresh_script_symbols`'s own `not(wasm32)` cfg so a wasm32 +
        // `scripting` build doesn't reference a method that isn't compiled.
        #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
        self.refresh_script_symbols();
    }

    /// v1.7.0 "Forge" Workstream C (C3) — read a ca65/cc65 `.dbg` file and load
    /// its `address -> (source file, line)` mapping into the debugger's source
    /// map (annotates the disassembly). Display-only; never touches the core.
    #[cfg(not(target_arch = "wasm32"))]
    fn load_source_map_file(&mut self, path: &std::path::Path) {
        let text = match crate::bounded_read::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                self.ui
                    .set_status(crate::ui_shell::StatusMessage::error(format!(
                        "source map load failed: {e}"
                    )));
                return;
            }
        };
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("debug")
            .to_owned();
        if let Some(d) = self.debugger.as_mut() {
            d.load_source_map(&name, &text);
            d.open_chip_panel(crate::debugger::ChipPanel::Cpu);
            self.ui.set_status(StatusMessage::info(format!(
                "Loaded source map from {name}"
            )));
        }
    }

    /// v1.5.0 Workstream B (B4) — push the debugger's current symbol map into a
    /// running Lua script's `sym:` query tables. Called after a symbol load /
    /// clear so `sym:addr` / `sym:name` track the loaded labels. Read-only on the
    /// engine side; never perturbs the deterministic core. No-op without a script.
    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
    fn refresh_script_symbols(&self) {
        let Some(engine) = self.script.as_ref() else {
            return;
        };
        let pairs = self
            .debugger
            .as_ref()
            .map_or_default(crate::debugger::DebuggerOverlay::symbol_pairs);
        engine.set_symbols(&pairs);
    }

    /// v1.0.0 — the emulation-speed presets surfaced in the Emulation -> Speed
    /// submenu and stepped through by the Speed Up / Down keys. 100% (`1.0`)
    /// is the determinism-safe default the app always launches at.
    const SPEED_PRESETS: [f32; 7] = [0.25, 0.5, 0.75, 1.0, 1.5, 2.0, 3.0];

    /// v1.0.0 — apply the configured master volume / mute to the live audio
    /// output gain (the single cpal consume point). Cheap, called at startup, on
    /// every volume / mute edit and, since v3.8.2, whenever a game is loaded or
    /// closed: which of the "Game" and "Menu" volumes counts depends on that, and
    /// asked at startup alone it was always "Menu". No-op when audio is disabled.
    #[cfg(not(target_arch = "wasm32"))]
    fn apply_audio_gain(&self) {
        if let Some(audio) = self.audio.as_ref() {
            // v1.7.0 H3 — fold in the per-context mixer legs (master ×
            // game/menu). All the new legs default to 1.0, so this equals
            // `effective_gain()` until a per-context slider moves — the default
            // output stays byte-identical.
            let in_game = {
                let emu = self.emu.lock();
                emu.nes.is_some() || emu.dual.is_some()
            };
            audio
                .queue
                .set_gain(self.config.audio.effective_gain_for(in_game));
        }
    }

    /// v3.8.2 — the browser's: Volume and Mute did nothing there. (It has no
    /// per-context volumes.)
    #[cfg(target_arch = "wasm32")]
    fn apply_audio_gain(&self) {
        crate::wasm_audio::set_gain(self.config.audio.effective_gain());
    }

    /// The per-frame logs `engine`'s registered callbacks need of the core.
    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
    fn script_log_needs(engine: &rustynes_script::ScriptEngine) -> crate::debugger::LogNeeds {
        crate::debugger::LogNeeds {
            exec: engine.needs_exec_log(),
            access: engine.needs_access_log(),
            interrupt: engine.needs_interrupt_log(),
        }
    }

    /// v1.1.0 beta.3 (Workstream E, T-110-E5) — pump the Lua engine once this
    /// redraw: handle a console action, then (if a script is loaded) run its
    /// callbacks against the live `Nes` under the emu lock and apply the
    /// resulting log / control / draw output.
    ///
    /// mlua is `!Send`, so the engine lives on this (winit) thread and is
    /// pumped at display rate; the access/trace logs hold the most-recent
    /// emulated frame. Script writes are gated off in a locked / deterministic
    /// session (netplay / TAS replay / RA-hardcore), like the cheat path.
    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
    fn pump_scripts(&mut self, lock_wait: &mut Duration) {
        // Of this redraw alone; there may be no console to paint on by now.
        self.script_screen = None;
        // Console action (load / reload / stop) — taken without holding the
        // debugger borrow across the `&mut self` handler.
        let action = self
            .debugger
            .as_mut()
            .and_then(|d| d.script_panel().take_action());
        if let Some(action) = action {
            self.handle_script_action(action);
        }

        let running = self.script.is_some();
        let listener = running.then_some(self.script_no);
        if let Some(editor) = self.scripted_editor_mut() {
            editor.listen(listener);
        }
        if !running {
            return;
        }

        // v3.4.0 — RA hardcore prohibits scripting, not just script writes.
        if self.stop_script_for_hardcore() {
            return;
        }

        // These reads don't need the emu lock, so resolve them first to keep
        // the lock window below tight (and non-reentrant).
        let netplay_locked = self.netplay.is_active() || self.ra_hardcore_blocks();

        // v1.7.0 "Forge" Workstream B (B1) — push a read-only snapshot of the
        // live TAStudio editor so the script's `tastudio.*` query API resolves
        // against current editor state (the `set_symbols` host-push pattern).
        // Built before borrowing `self.script` so the two `&self`/`&mut self`
        // borrows don't overlap. Only rebuilt (and re-cloned) when the editor's
        // edit revision moved or it opened/closed — an idle TAStudio costs no
        // per-frame clone of the whole input log + lag vector + markers +
        // branches; the engine retains the previously-pushed snapshot.
        self.refresh_tas_snapshot();
        let engine = self.script.as_mut().expect("checked is_some");

        // Pump under ONE emu lock with the live Nes, collecting the outputs
        // (gemini #48: a single lock, dropped before applying control commands).
        // M2: only `on_frame` needs the live `Nes`, so the lock is held *just*
        // around it; the log/control/draw drains touch engine-side buffers only
        // and run after the guard drops, minimizing contention with the
        // emulation thread.
        let mut err = None;
        // The combined write-gate, assigned once inside the lock so the SetInput
        // control application below reuses the EXACT same condition as
        // `emu.write` (T-110-E2). Every path that reaches the later read has run
        // through the block (the early `return` exits the whole function).
        // v1.7.0 "Forge" E1 — feed back any host-fulfilled IPC results BEFORE
        // the pump, so a script polling `comm.receive()` sees this frame's
        // replies. The host (`script_host`) did the I/O off the emu lock; here
        // we only move already-marshalled plain values into the engine. Done
        // before the lock window so it never extends lock hold time.
        #[cfg(feature = "script-ipc")]
        if let Some(host) = self.script_host.as_ref() {
            for result in host.drain_results() {
                engine.push_comm_result(result);
            }
        }

        let writes_locked;
        // v2.1.10 "Creator Tools" (B9) — captured inside the lock (needs the live
        // `Nes`), fired after the lock drops (firing re-enters Lua but needs no
        // `Nes`). `Some(frame)` when the PPU's sprite-0 hit flag was set during
        // this frame — read non-destructively via `peek($2002)` (the debug-peek
        // path does NOT clear the latch), so the check never perturbs the
        // deterministic run.
        let mut sprite0_hit_frame: Option<usize> = None;
        {
            let mut guard = self.emu.lock_timed(lock_wait);
            // Read the movie flags before the `nes` borrow — a `MutexGuard`
            // deref borrows the whole guard, so the two can't overlap.
            let movie_locked = guard.movie.is_playing() || guard.movie.is_recording();
            writes_locked = netplay_locked || movie_locked;
            let Some(nes) = guard.nes.as_mut() else {
                return;
            };
            // Determinism gate (same policy as the raw-RAM cheat path). It also
            // gates the new `comm.*` IPC + the `client.*` mutators identically.
            engine.set_writes_locked(writes_locked);
            // Enable the per-frame exec / access logs the registered callbacks
            // need. The exec log is independent of the Trace Logger panel's
            // `set_trace_enabled`, so scripting never fights the user's trace
            // setting (Copilot #48).
            // T-110-E1 — and the interrupt-service log for onNmi/onIrq.
            //
            // v3.8.2 — with what the debugger's windows need of the same logs: a
            // script without an onExec used to switch the Watch window's off.
            let script_logs = Self::script_log_needs(engine);
            // The overlay comes with the window, before the first redraw and so before
            // this, and stays. Without it nobody would switch a log off again, so none
            // is switched on.
            if let Some(debugger) = self.debugger.as_mut() {
                debugger.switch_logs(nes, script_logs);
            }
            if let Err(e) = engine.on_frame(nes) {
                err = Some(e.to_string());
            }
            self.script_screen = engine
                .take_screen_painted()
                .then(|| nes.framebuffer().to_vec());
            // v2.1.10 (B9) — sample the sprite-0 hit verdict for the `spriteZeroHit`
            // event only when a script armed it (no cost otherwise). PPUSTATUS
            // bit 6 (`0x40`) is the sprite-0 hit flag; it is set once the hit
            // occurs and persists until the pre-render line clears it, so a single
            // post-frame non-destructive read answers "did a sprite-0 hit fire
            // this frame".
            if engine.needs_sprite_zero_hit_event() && (nes.peek(0x2002) & 0x40) != 0 {
                #[allow(clippy::cast_possible_truncation)] // frame count fits usize
                {
                    sprite0_hit_frame = Some(nes.frame() as usize);
                }
            }
        } // emu lock dropped here

        // v2.1.10 (B9) — fire the sprite-0 hit event outside the lock (the
        // callbacks are output-only and need no `Nes`). A raise is surfaced the
        // same way an `on_frame` raise is.
        if let Some(frame) = sprite0_hit_frame
            && let Err(e) = engine.fire_sprite_zero_hit(frame)
        {
            err = Some(e.to_string());
        }

        // Drain engine-side buffers (no `Nes` access) outside the lock (M2).
        #[allow(unused_mut)] // appended to only under `script-ipc` (NF-08).
        let mut log = engine.drain_log();
        let controls = engine.drain_controls();
        let draws = engine.drain_draws();
        // v1.7.0 "Forge" E2 — the `client.*` automation verbs this frame.
        let clients = engine.drain_clients();
        // v1.7.0 "Forge" E1 — the host-mediated `comm.*` IPC requests. The
        // engine already dropped them at the source if `writes_locked`, so this
        // is empty under a locked session; forward the rest to the host bridge,
        // which owns the connection and does the I/O off this lock.
        #[cfg(feature = "script-ipc")]
        {
            let comm = engine.drain_comm();
            // v2.9.0 re-audit NF-08: never blocks; a refused request is
            // answered as a failed one, and the console says why.
            if let Some(host) = self.script_host.as_ref()
                && let Some(note) = host.forward(comm, engine)
            {
                log.push(note);
            }
        }

        // Feed the console + stash the overlay draws (engine borrow ended).
        if let Some(dbg) = self.debugger.as_mut() {
            let p = dbg.script_panel();
            p.push_log(log);
            if let Some(e) = err {
                p.set_error(e);
            }
        }
        self.script_draws = draws;

        // v1.7.0 "Forge" Workstream B (B1) — drain + apply the `tastudio.*`
        // editor commands. They were already gated AT THE SOURCE (the script
        // crate drops every mutator when `writes_locked`), so an empty drain
        // under lock is the expected case; the host applies whatever the v1.6.0
        // editor model supports.
        let engine = self.script.as_mut().expect("checked is_some");
        let tas_cmds = engine.drain_tas_commands();
        if !tas_cmds.is_empty() {
            self.apply_tas_commands(&tas_cmds);
        }
        // The callbacks look the event up in the snapshot, so it is taken anew first: the
        // commands above may have moved the cursor or renumbered the branches.
        self.refresh_tas_snapshot();
        self.fire_tas_events();
        self.ask_for_tas_cells();

        // Apply control commands (these `&mut self` methods re-lock the emu).
        // `writes_locked` is the same gate `emu.write` uses; SetInput honors it.
        for cmd in &controls {
            self.apply_script_control(cmd, writes_locked);
        }

        // v1.7.0 "Forge" E2 — apply the `client.*` automation verbs. The
        // state-changing verbs (reboot / cheats) were already dropped at the
        // source when locked; this re-checks `writes_locked` as defence in depth.
        for cmd in &clients {
            self.apply_script_client(cmd, writes_locked);
        }
    }

    /// Give the script's `tastudio.*` queries the editor as it is, if it changed since
    /// they last got it.
    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
    fn refresh_tas_snapshot(&mut self) {
        if self.script.is_none() {
            return;
        }
        let editor = self.scripted_editor();
        let editor_revision = editor.map(crate::tastudio::TasEditor::revision);
        if editor_revision != self.tas_snapshot_revision {
            // Empty when no editor session exists, so a script's `tastudio:engaged()` is
            // `false` and every query returns its `nil` / empty form.
            let tas_snapshot = editor.map_or_default(crate::tastudio::script::snapshot);
            if let Some(engine) = self.script.as_mut() {
                engine.set_tas_snapshot(tas_snapshot);
            }
            self.tas_snapshot_revision = editor_revision;
        }
    }

    /// v3.8.2 (`T-LUA-TAS-EVENTS`) — tell the script what its commands and the
    /// player's edits since the last frame did, outside the emulator lock.
    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
    fn fire_tas_events(&mut self) {
        let editor = self.scripted_editor_mut();
        let events = editor.map(crate::tastudio::TasEditor::take_events);
        if let (Some(engine), Some(events)) = (self.script.as_ref(), events)
            && let Err(e) = crate::tastudio::script::fire(engine, &events)
            && let Some(dbg) = self.debugger.as_mut()
        {
            dbg.script_panel().set_error(e.to_string());
        }
    }

    /// v3.8.3 (`T-LUA-TAS-CELLS`) — ask the script how the cells look that the piano roll
    /// has shown and nobody has asked about, for its next pass.
    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
    fn ask_for_tas_cells(&mut self) {
        let revision = self
            .scripted_editor()
            .map(crate::tastudio::TasEditor::revision);
        let (Some(engine), Some(dbg)) = (self.script.as_ref(), self.debugger.as_mut()) else {
            return;
        };
        let again = engine.take_clear_icon_cache();
        let cells = dbg.tas_cells();
        let Some(revision) = revision.filter(|_| engine.needs_tas_cell_query()) else {
            cells.clear();
            return;
        };
        if again {
            cells.ask_again();
        }
        if let Err(e) = ask_for_cells(engine, cells, (self.script_no, revision)) {
            dbg.script_panel().set_error(e.to_string());
        }
    }

    /// The `TAStudio` editor a script talks to, if there is one.
    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
    fn scripted_editor(&self) -> Option<&crate::tastudio::TasEditor> {
        #[cfg(test)]
        if self.editor_in_test.is_some() {
            return self.editor_in_test.as_ref();
        }
        self.debugger.as_ref().and_then(DebuggerOverlay::tas_editor)
    }

    /// [`Self::scripted_editor`], to change it.
    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
    const fn scripted_editor_mut(&mut self) -> Option<&mut crate::tastudio::TasEditor> {
        #[cfg(test)]
        if self.editor_in_test.is_some() {
            return self.editor_in_test.as_mut();
        }
        match self.debugger.as_mut() {
            Some(d) => d.tas_editor_mut(),
            None => None,
        }
    }

    /// v1.7.0 "Forge" Workstream B (B1) — apply the drained `tastudio.*` editor
    /// commands to the live `TasEditor`. Every command was already gated at the
    /// source (dropped by the script crate under a locked session), so this
    /// path runs only for an unlocked session. What each command does is in
    /// [`crate::tastudio::script::apply`].
    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
    fn apply_tas_commands(&mut self, cmds: &[rustynes_script::TasCmd]) {
        let emu = self.emu.clone();
        let mut guard = emu.lock();
        let (Some(nes), Some(editor)) = (guard.nes.as_mut(), self.scripted_editor_mut()) else {
            return;
        };
        crate::tastudio::script::apply(editor, nes, cmds);
    }

    /// v1.6.0 "Studio" Workstream C — drive the debugger Watch panel's
    /// per-frame observational replay (conditional breakpoints + read/write/exec
    /// watchpoints + watch window + conditional trace). Runs after a frame is
    /// produced, under the emu lock, exactly like [`Self::pump_scripts`]; it only
    /// *reads* the just-finished frame's exec/access logs, so determinism is
    /// unaffected. Runs on every build (the frontend always pulls `debug-hooks`),
    /// so it is not behind the `scripting` gate.
    // `std::time::Duration` spelled out: this function is compiled on wasm too,
    // where the `Duration` import is cfg'd away.
    /// v2.3.3 F12 — the emulator-touching half of the Watch-panel replay, run
    /// from inside a lock the caller ALREADY holds.
    ///
    /// Split from the reaction below so this can live in
    /// `post_produce_housekeeping`'s existing lock scope rather than taking its
    /// own acquisition on the redraw path. Returns
    /// `(step_satisfied, step_still_pending)`.
    ///
    /// `wants_emu_pump` gates the work: with the overlay hidden and no
    /// watchpoints, breakpoints, heatmap, trace or pending step — the common
    /// case — every consumer here is a no-op, and the predicate says so without
    /// touching the emulator.
    #[cfg(not(target_arch = "wasm32"))]
    fn pump_watchpoints_locked(
        debugger: Option<&mut DebuggerOverlay>,
        emu: &mut crate::emu::EmuCore,
        script: crate::debugger::LogNeeds,
    ) -> (bool, bool) {
        let Some(dbg) = debugger else {
            return (false, false);
        };
        if !dbg.wants_emu_pump(script) {
            return (false, false);
        }
        let Some(nes) = emu.nes.as_mut() else {
            return (false, false);
        };
        dbg.pump_watchpoints(nes, script);
        (dbg.take_step_satisfied(), dbg.step_pending())
    }

    /// v2.3.3 F12 — the reaction to a step verb, run AFTER the emulator lock is
    /// released (it pauses, opens a panel and sets a status line, none of which
    /// needs the core).
    #[cfg(not(target_arch = "wasm32"))]
    fn apply_watchpoint_step(&mut self, step_satisfied: bool, step_still_pending: bool) {
        if step_satisfied {
            self.set_paused(true);
            if let Some(d) = self.debugger.as_mut() {
                d.open_chip_panel(crate::debugger::ChipPanel::Cpu);
            }
            self.ui
                .set_status(StatusMessage::info("Step complete — paused".to_owned()));
        } else if step_still_pending && self.ui.paused {
            // The step verb isn't satisfied yet: keep advancing frame-by-frame
            // (the user is paused; this drives the step to completion without
            // resuming free-running play).
            self.request_frame_advance();
        }
    }

    /// v1.2.0 Workstream F4 — load a Lua script into the EXPERIMENTAL wasm
    /// (piccolo) engine, replacing any running one. Called from the
    /// `wasm_load_script` JS bridge. Logs to the browser console; piccolo is
    /// not byte-parity with the native mlua engine (ADR 0012).
    #[cfg(all(feature = "script-wasm", target_arch = "wasm32"))]
    pub fn load_script_wasm(&mut self, src: &str) {
        self.script_wasm = None;
        self.script_draws_wasm.clear();
        let mut engine = match rustynes_script_wasm::ScriptEngine::new() {
            Ok(e) => e,
            Err(e) => {
                Self::wasm_console_warn(&format!("[script] engine init failed: {e}"));
                return;
            }
        };
        match engine.load(src) {
            Ok(()) => {
                self.script_wasm = Some(engine);
                Self::wasm_console_warn("[script] loaded (experimental piccolo backend)");
            }
            Err(e) => Self::wasm_console_warn(&format!("[script] load error: {e}")),
        }
    }

    /// v1.2.0 Workstream F4 — pump the EXPERIMENTAL wasm (piccolo) engine for
    /// one produced frame: gate writes under a browser-netplay session, run the
    /// `onFrame` callbacks under the live `Nes`, then stash the overlay draws +
    /// surface log/errors to the browser console. Mirrors the native
    /// [`Self::pump_scripts`] minus the native-only console / file-dialog UI.
    #[cfg(all(feature = "script-wasm", target_arch = "wasm32"))]
    fn pump_scripts_wasm(&mut self) {
        // A JS `rustynes_load_script` / `rustynes_stop_script` arrives via the
        // `wasm_script` thread-local bridge; apply it before pumping.
        if let Some(src) = crate::wasm_script::take_pending() {
            if src.is_empty() {
                self.script_wasm = None;
                self.script_draws_wasm.clear();
                Self::wasm_console_warn("[script] stopped");
            } else {
                self.load_script_wasm(&src);
            }
        }
        if self.script_wasm.is_none() {
            return;
        }
        // Browser netplay is the wasm analog of the native lock (TAS / movie
        // replay is native-only on wasm), so it is the sole write-gate here.
        let netplay_locked = self
            .browser_netplay
            .as_ref()
            .is_some_and(crate::wasm_netplay::BrowserNetplay::is_active);
        let engine = self.script_wasm.as_mut().expect("checked is_some");
        let mut err = None;
        {
            let mut guard = self.emu.lock();
            let movie_locked = guard.movie.is_playing() || guard.movie.is_recording();
            let writes_locked = netplay_locked || movie_locked;
            let Some(nes) = guard.nes.as_mut() else {
                return;
            };
            engine.set_writes_locked(writes_locked);
            if let Err(e) = engine.on_frame(nes) {
                err = Some(e.to_string());
            }
        }
        let log = engine.drain_log();
        let controls = engine.drain_controls();
        self.script_draws_wasm = engine.drain_draws();
        for line in log {
            Self::wasm_console_warn(&format!("[script] {line}"));
        }
        if let Some(e) = err {
            Self::wasm_console_warn(&format!("[script] runtime error: {e}"));
        }
        for cmd in controls {
            self.apply_script_control_wasm(&cmd);
        }
    }

    /// v3.8.4 — [`Self::apply_script_control`] in the browser, through the handlers of the
    /// keys. Until then every command was dropped without a word.
    ///
    /// The lock is asked for again here: what the script did in this very frame, or a session
    /// that began meanwhile, counts. A state is asked about once more when its read ends
    /// ([`Self::restore_read_states`]). `RetroAchievements` hardcore belongs in here as on the
    /// desktop, once the browser has it (`T-BROWSER-RA-WIRING`).
    #[cfg(all(target_arch = "wasm32", feature = "script-wasm"))]
    fn apply_script_control_wasm(&mut self, cmd: &rustynes_script_wasm::ControlCmd) {
        use rustynes_script_wasm::ControlCmd;
        let writes_locked = self.netplay_is_active() || {
            let emu = self.emu.lock();
            emu.movie.is_playing() || emu.movie.is_recording()
        };
        match cmd {
            ControlCmd::Pause => self.set_paused(true),
            // As on the desktop: a state in another slot would be stored where nothing shows it.
            ControlCmd::SaveState(slot) | ControlCmd::LoadState(slot)
                if *slot >= crate::save_state::NUM_SLOTS =>
            {
                Self::wasm_console_warn(&format!("[script] there is no slot {slot}"));
            }
            ControlCmd::SaveState(slot) => self.handle_save_state_wasm(*slot),
            ControlCmd::LoadState(slot) => {
                if !writes_locked {
                    self.handle_load_state_wasm(*slot);
                }
            }
            ControlCmd::SetInput { port, buttons } => {
                if !writes_locked
                    && let Some(held) = self
                        .emu
                        .lock()
                        .script_input_override
                        .get_mut(usize::from(*port))
                {
                    *held = Some(*buttons);
                }
            }
            ControlCmd::Screenshot => {
                Self::wasm_console_warn("[script] takeScreenshot is for the desktop only");
            }
        }
    }

    /// v1.5.0 "Lens" Workstream G — paint the loud, persistent casual-only
    /// browser `RetroAchievements` caveat (ADR 0015) as a top banner. `banner`
    /// is `None` only if the session was dropped; otherwise it always says
    /// casual-only + experimental (and, when the auth proxy is not configured,
    /// that login + unlocks are unavailable). The banner is intentionally
    /// unmissable: hardcore is native-only and the browser path is experimental.
    #[cfg(all(target_arch = "wasm32", feature = "browser-cheevos"))]
    fn paint_browser_ra_caveat(ctx: &egui::Context, banner: Option<&'static str>) {
        let Some(text) = banner else { return };
        egui::Window::new("RetroAchievements (browser)")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 8.0))
            .show(ctx, |ui| {
                ui.colored_label(egui::Color32::from_rgb(0xFF, 0xB0, 0x40), text);
            });
    }

    /// v1.2.0 Workstream F4 — paint the wasm script's overlay draws through the
    /// egui pass. Mirrors [`Self::paint_script_overlay`] for the
    /// `rustynes_script_wasm::DrawCmd` type (the two `DrawCmd`s are distinct
    /// because the wasm engine is a separate crate alias).
    #[cfg(all(feature = "script-wasm", target_arch = "wasm32"))]
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        clippy::suboptimal_flops
    )]
    fn paint_script_overlay_wasm(
        ctx: &egui::Context,
        draws: &[rustynes_script_wasm::DrawCmd],
        par_8_7: bool,
        hide_overscan: bool,
    ) {
        use rustynes_script_wasm::DrawCmd;
        if draws.is_empty() {
            return;
        }
        let screen = ctx.content_rect();
        let crop_top = if hide_overscan { 8.0 } else { 0.0 };
        let visible_h = if hide_overscan { 224.0 } else { 240.0 };
        let img_w = if par_8_7 { 256.0 * 8.0 / 7.0 } else { 256.0 };
        let nes_aspect = img_w / visible_h;
        let win_aspect = screen.width() / screen.height().max(1.0);
        let (game_w, game_h) = if win_aspect > nes_aspect {
            (screen.height() * nes_aspect, screen.height())
        } else {
            (screen.width(), screen.width() / nes_aspect)
        };
        let origin_x = screen.min.x + (screen.width() - game_w) * 0.5;
        let origin_y = screen.min.y + (screen.height() - game_h) * 0.5;
        let sx = game_w / 256.0;
        let sy = game_h / visible_h;
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("lua_script_overlay_wasm"),
        ));
        let col = |c: u32| {
            egui::Color32::from_rgba_unmultiplied(
                (c >> 24) as u8,
                (c >> 16) as u8,
                (c >> 8) as u8,
                c as u8,
            )
        };
        let p = |x: i32, y: i32| {
            egui::pos2(
                origin_x + x as f32 * sx,
                origin_y + (y as f32 - crop_top) * sy,
            )
        };
        for d in draws {
            match d {
                DrawCmd::Text { x, y, color, text } => {
                    painter.text(
                        p(*x, *y),
                        egui::Align2::LEFT_TOP,
                        text,
                        egui::FontId::monospace(10.0 * sy.max(1.0)),
                        col(*color),
                    );
                }
                DrawCmd::Rect { x, y, w, h, color } => {
                    painter.rect_filled(
                        egui::Rect::from_min_size(
                            p(*x, *y),
                            egui::vec2(*w as f32 * sx, *h as f32 * sy),
                        ),
                        0.0,
                        col(*color),
                    );
                }
                DrawCmd::Pixel { x, y, color } => {
                    painter.rect_filled(
                        egui::Rect::from_min_size(p(*x, *y), egui::vec2(sx.max(1.0), sy.max(1.0))),
                        0.0,
                        col(*color),
                    );
                }
                // v2.1.10 "Creator Tools" (B9) — the `emu.drawLine` overlay
                // primitive: a straight segment in NES framebuffer space, mapped
                // through the same `p()` scaling as the other primitives and
                // stroked at ~1 NES pixel wide (scaled to the current zoom).
                DrawCmd::Line {
                    x1,
                    y1,
                    x2,
                    y2,
                    color,
                } => {
                    painter.line_segment(
                        [p(*x1, *y1), p(*x2, *y2)],
                        egui::Stroke::new(sy.max(1.0), col(*color)),
                    );
                }
            }
        }
    }

    /// Best-effort browser-console warn (wasm script logging sink).
    #[cfg(all(feature = "script-wasm", target_arch = "wasm32"))]
    fn wasm_console_warn(msg: &str) {
        web_sys::console::warn_1(&wasm_bindgen::JsValue::from_str(msg));
    }

    /// v3.4.0 — stop a running script when RA hardcore is active (RA:
    /// "scripting ... strictly prohibited"), with the same teardown as the
    /// console's Stop, before its next callback. Returns `true` when it
    /// stopped one. Called at the top of every `pump_scripts`, so a script
    /// still running when hardcore takes effect runs no further frame.
    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
    fn stop_script_for_hardcore(&mut self) -> bool {
        if self.script.is_none()
            || !crate::session_policy::hardcore::refuses(
                HardcoreFeature::Scripting,
                self.ra_hardcore_blocks(),
            )
        {
            return false;
        }
        self.handle_script_action(crate::debugger::ScriptAction::Stop);
        if let Some(dbg) = self.debugger.as_mut() {
            dbg.script_panel()
                .push_log(["[stopped: RetroAchievements hardcore mode]".to_owned()]);
        }
        true
    }

    /// Handle a console load/reload/stop request.
    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
    fn handle_script_action(&mut self, action: crate::debugger::ScriptAction) {
        use crate::debugger::ScriptAction;
        match action {
            ScriptAction::Load => {
                if let Some(path) = crate::dialogs::FileDialog::new()
                    .add_filter("Lua script", &["lua"])
                    .pick_file()
                {
                    self.load_script_from_path(&path);
                }
            }
            ScriptAction::Reload => {
                let label = self
                    .debugger
                    .as_mut()
                    .map_or_default(|d| d.script_panel().loaded_label().to_owned());
                if !label.is_empty() {
                    self.load_script_from_path(&PathBuf::from(label));
                }
            }
            ScriptAction::Stop => {
                self.script = None;
                // v2.9.0 re-audit NF-08: a stopped script's `comm.*` backlog
                // must stop too. Dropping the host cancels it (bounded: a
                // request in flight is detached, not waited for); before,
                // the host outlived the script until the next load.
                #[cfg(feature = "script-ipc")]
                {
                    self.script_host = None;
                }
                self.script_draws.clear();
                self.script_screen = None;
                if let Some(dbg) = self.debugger.as_mut() {
                    dbg.tas_cells().clear();
                    let p = dbg.script_panel();
                    p.set_unloaded();
                    p.push_log(["[script stopped]".to_owned()]);
                }
            }
        }
    }

    /// Read + load a `.lua` file into a fresh engine, reporting to the console.
    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
    fn load_script_from_path(&mut self, path: &Path) {
        // v3.4.0 — RA hardcore prohibits scripting: refuse before anything
        // runs, with the reason in the console as well as on the status line.
        if self.refuse_hardcore(HardcoreFeature::Scripting) {
            if let Some(dbg) = self.debugger.as_mut() {
                dbg.script_panel().set_error(
                    "Lua scripting is disabled in RetroAchievements hardcore mode".into(),
                );
            }
            return;
        }
        // Drop any running script up front so a failed (re)load can't leave the
        // old script's callbacks + overlay running behind an error (gemini #48).
        self.script = None;
        // The new one has not been given the editor yet, whatever the last one had, and is
        // not told of what happened there before it (`TasEditor::listen`).
        self.tas_snapshot_revision = None;
        self.script_no = self.script_no.wrapping_add(1);
        self.script_draws.clear();
        self.script_screen = None;
        if let Some(dbg) = self.debugger.as_mut() {
            dbg.tas_cells().clear();
        }
        let src = match crate::bounded_read::read_to_string(path) {
            Ok(s) => s,
            Err(e) => {
                if let Some(dbg) = self.debugger.as_mut() {
                    dbg.script_panel().set_error(format!("read failed: {e}"));
                }
                return;
            }
        };
        let mut engine = match rustynes_script::ScriptEngine::new() {
            Ok(e) => e,
            Err(e) => {
                if let Some(dbg) = self.debugger.as_mut() {
                    dbg.script_panel().set_error(format!("engine init: {e}"));
                }
                return;
            }
        };
        // v1.7.0 "Forge" Workstream B (B3) — point `emu.getScriptDataFolder()`
        // at a sandboxed `scripts/` dir under the app data dir (created lazily by
        // a script that writes there). The clean persist-without-arbitrary-FS
        // path; never touches deterministic state.
        if let Some(dir) = crate::config::Config::default_data_dir() {
            let scripts = dir.join("scripts");
            engine.set_script_data_folder(Some(scripts.display().to_string()));
        }
        match engine.load(&src) {
            Ok(()) => {
                let cbs = engine.frame_callback_count();
                // v1.5.0 B4 — seed the engine's `sym:` query tables with any
                // already-loaded debugger symbols (read-only; never deterministic).
                if let Some(dbg) = self.debugger.as_ref() {
                    let pairs = dbg.symbol_pairs();
                    if !pairs.is_empty() {
                        engine.set_symbols(&pairs);
                    }
                }
                self.script = Some(engine);
                // v1.7.0 "Forge" E1 — spawn the host-mediated IPC bridge that
                // owns the `comm.*` connections (off the emu lock). The Lua
                // sandbox never gets a socket; the host marshals plain values.
                #[cfg(feature = "script-ipc")]
                {
                    self.script_host = Some(crate::script_host::ScriptHost::new());
                }
                if let Some(dbg) = self.debugger.as_mut() {
                    let p = dbg.script_panel();
                    p.set_loaded(path.display().to_string(), cbs);
                    p.push_log([format!("[loaded {}]", path.display())]);
                    dbg.open_chip_panel(crate::debugger::ChipPanel::Script);
                }
            }
            Err(e) => {
                if let Some(dbg) = self.debugger.as_mut() {
                    dbg.script_panel().set_error(format!("load error: {e}"));
                    dbg.open_chip_panel(crate::debugger::ChipPanel::Script);
                }
            }
        }
    }

    /// Paint the script's overlay draw commands through the egui pass, mapped
    /// onto the **actual letterboxed game rect** (L3): the NES image is fit into
    /// the window preserving its (optionally 8:7-corrected) aspect, matching the
    /// wgpu blit's `letterbox_uniform`, so script HUD coords line up with game
    /// pixels. `par_8_7` / `hide_overscan` mirror the live present settings.
    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        clippy::suboptimal_flops
    )] // color byte-extract + px coord mapping.
    fn paint_script_overlay(
        ctx: &egui::Context,
        draws: &[rustynes_script::DrawCmd],
        par_8_7: bool,
        hide_overscan: bool,
    ) {
        use rustynes_script::DrawCmd;
        if draws.is_empty() {
            return;
        }
        let screen = ctx.content_rect();
        // Visible NES region + its display aspect (replicates gfx letterbox).
        let crop_top = if hide_overscan { 8.0 } else { 0.0 };
        let visible_h = if hide_overscan { 224.0 } else { 240.0 };
        let img_w = if par_8_7 { 256.0 * 8.0 / 7.0 } else { 256.0 };
        let nes_aspect = img_w / visible_h;
        let win_aspect = screen.width() / screen.height().max(1.0);
        // Fit the NES image into the window, preserving aspect, centered.
        let (game_w, game_h) = if win_aspect > nes_aspect {
            (screen.height() * nes_aspect, screen.height())
        } else {
            (screen.width(), screen.width() / nes_aspect)
        };
        let origin_x = screen.min.x + (screen.width() - game_w) * 0.5;
        let origin_y = screen.min.y + (screen.height() - game_h) * 0.5;
        // One framebuffer pixel in screen points (x over 256, y over visible_h).
        let sx = game_w / 256.0;
        let sy = game_h / visible_h;
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("lua_script_overlay"),
        ));
        let col = |c: u32| {
            egui::Color32::from_rgba_unmultiplied(
                (c >> 24) as u8,
                (c >> 16) as u8,
                (c >> 8) as u8,
                c as u8,
            )
        };
        // Map a framebuffer coord into the game rect (y is relative to the
        // visible window so overscan-cropped scanlines map correctly).
        let p = |x: i32, y: i32| {
            egui::pos2(
                origin_x + x as f32 * sx,
                origin_y + (y as f32 - crop_top) * sy,
            )
        };
        for d in draws {
            match d {
                DrawCmd::Text { x, y, color, text } => {
                    painter.text(
                        p(*x, *y),
                        egui::Align2::LEFT_TOP,
                        text,
                        egui::FontId::monospace(10.0 * sy.max(1.0)),
                        col(*color),
                    );
                }
                DrawCmd::Rect { x, y, w, h, color } => {
                    painter.rect_filled(
                        egui::Rect::from_min_size(
                            p(*x, *y),
                            egui::vec2(*w as f32 * sx, *h as f32 * sy),
                        ),
                        0.0,
                        col(*color),
                    );
                }
                DrawCmd::Pixel { x, y, color } => {
                    painter.rect_filled(
                        egui::Rect::from_min_size(p(*x, *y), egui::vec2(sx.max(1.0), sy.max(1.0))),
                        0.0,
                        col(*color),
                    );
                }
                // v2.1.10 "Creator Tools" (B9) — the `emu.drawLine` overlay
                // primitive: a straight segment in NES framebuffer space, mapped
                // through the same `p()` scaling as the other primitives and
                // stroked at ~1 NES pixel wide (scaled to the current zoom).
                DrawCmd::Line {
                    x1,
                    y1,
                    x2,
                    y2,
                    color,
                } => {
                    painter.line_segment(
                        [p(*x1, *y1), p(*x2, *y2)],
                        egui::Stroke::new(sy.max(1.0), col(*color)),
                    );
                }
            }
        }
    }

    /// Apply one script-issued control command to the emulator.
    ///
    /// `writes_locked` is the SAME determinism gate `emu.write` uses
    /// (`netplay_locked || movie_locked`, which already folds in
    /// `ra_hardcore_blocks()` via `netplay_locked`). `SetInput` honors it so a
    /// script can never perturb a netplay / TAS-replay / RA-hardcore session.
    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
    fn apply_script_control(&mut self, cmd: &rustynes_script::ControlCmd, writes_locked: bool) {
        use rustynes_script::ControlCmd;
        match cmd {
            ControlCmd::Pause => self.set_paused(true),
            // A script's saves and loads report only failures: a script can
            // save every frame, and a success toast each time would bury the
            // status line.
            ControlCmd::SaveState(slot) => {
                if let Err(e) = self.handle_save_state(*slot) {
                    self.ui.set_status(StatusMessage::error(e));
                }
            }
            // v2.9.9 (NF-11) — a script's load honours the same determinism
            // gate `SetInput` does (`writes_locked` folds netplay, a movie and
            // hardcore together); before this it checked hardcore only, so a
            // script could rewrite a recording's timeline under it.
            ControlCmd::LoadState(slot) => {
                if !writes_locked && let Err(e) = self.handle_load_state(*slot) {
                    self.ui.set_status(StatusMessage::error(e));
                }
            }
            // v1.2.0 (T-110-E2) — stash the per-port override on the core; it is
            // merged at the next `EmuCore::latch` (the deterministic late-latch
            // point a real keypress enters at) and consumed there. GATED
            // identically to `emu.write`: under lock the override is NEVER
            // stored, so `latch` stays byte-identical and a locked / replayed
            // session is provably unperturbed.
            ControlCmd::SetInput { port, buttons } => {
                if writes_locked {
                    return;
                }
                if *port < 2 {
                    self.emu.lock().script_input_override[*port as usize] = Some(*buttons);
                }
            }
            // v1.7.0 "Forge" Workstream B (B3) — `emu.takeScreenshot()`: write
            // the current frame to a PNG (the host owns the encoder). A
            // read-only side effect, so it is NOT write-gated.
            ControlCmd::Screenshot => self.take_screenshot(),
        }
    }

    /// v1.7.0 "Forge" Workstream E2 — apply one drained `client.*` automation
    /// verb. Mirrors [`Self::apply_script_control`]: the host stays the single
    /// owner of window / tool / capture / cheat state. The observational verbs
    /// (open tool, screenshot, window size, speed, frameskip, A/V pause) are
    /// presentation-only and never perturb the deterministic core; the
    /// state-changing verbs (`reboot_core`, cheats) re-check `writes_locked` as
    /// defence in depth — the engine already dropped them at the source when
    /// locked (so a netplay / TAS / RA-hardcore session is provably unperturbed).
    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
    fn apply_script_client(&mut self, cmd: &rustynes_script::ClientCmd, writes_locked: bool) {
        use rustynes_script::ClientCmd;
        match cmd {
            ClientCmd::OpenTool(name) => {
                let panel = match name.to_ascii_lowercase().as_str() {
                    "cpu" => Some(crate::debugger::ChipPanel::Cpu),
                    "ppu" => Some(crate::debugger::ChipPanel::Ppu),
                    "oam" => Some(crate::debugger::ChipPanel::Oam),
                    "apu" => Some(crate::debugger::ChipPanel::Apu),
                    "memory" | "hex" => Some(crate::debugger::ChipPanel::Memory),
                    "mapper" => Some(crate::debugger::ChipPanel::Mapper),
                    "trace" => Some(crate::debugger::ChipPanel::Trace),
                    "watch" => Some(crate::debugger::ChipPanel::Watch),
                    "events" => Some(crate::debugger::ChipPanel::Events),
                    "script" | "lua" => Some(crate::debugger::ChipPanel::Script),
                    _ => None,
                };
                if let (Some(panel), Some(dbg)) = (panel, self.debugger.as_mut()) {
                    dbg.open_chip_panel(panel);
                }
            }
            ClientCmd::Screenshot => self.take_screenshot(),
            ClientCmd::ScreenshotToClipboard => self.screenshot_to_clipboard(),
            ClientCmd::SetWindowSize(scale) => self.set_window_scale(*scale),
            ClientCmd::SpeedMode(pct) => {
                // `pct` is a percentage (100 = realtime); `set_speed` clamps.
                #[allow(clippy::cast_precision_loss)]
                self.set_speed(*pct as f32 / 100.0);
            }
            ClientCmd::FrameSkip(n) => {
                // v2.9.7 — accepted and deliberately ignored. In emulators
                // where a frame-skip exists, it saves the cost of RENDERING
                // skipped frames. Here there is none to save: the PPU must
                // produce every pixel for accuracy (sprite-0 hit, mid-frame
                // effects), and presentation is already decoupled from
                // emulation. The presenter shows only the latest frame at the
                // display's refresh, so frames the display cannot show are
                // dropped already. Holding a stale image would only look worse.
                // `client.speedmode` is the speed control. Logged so a
                // BizHawk-style script learns this instead of assuming it
                // took effect.
                if let Some(dbg) = self.debugger.as_mut() {
                    dbg.script_panel().push_log([format!(
                        "[client.frameskip({n}) ignored: every frame is rendered for accuracy, \
                         and the display already shows only the latest; use \
                         client.speedmode for speed]"
                    )]);
                }
            }
            ClientCmd::PauseAv | ClientCmd::UnpauseAv => {
                // The A/V recorder is start/stop only (no pause); surface the
                // intent without faking a capability.
                if let Some(dbg) = self.debugger.as_mut() {
                    dbg.script_panel()
                        .push_log(["[client A/V pause — recorder is start/stop only]".to_string()]);
                }
            }
            ClientCmd::RebootCore => {
                if !writes_locked {
                    self.do_power_cycle();
                }
            }
            ClientCmd::AddCheat(code) => {
                if !writes_locked {
                    let mut guard = self.emu.lock();
                    if let Some(nes) = guard.nes.as_mut()
                        && let Err(e) = nes.add_genie_code(code)
                    {
                        drop(guard);
                        if let Some(dbg) = self.debugger.as_mut() {
                            dbg.script_panel()
                                .push_log([format!("[client.addcheat {code} skipped: {e}]")]);
                        }
                    }
                }
            }
            ClientCmd::RemoveCheat(code) => {
                if !writes_locked {
                    let mut guard = self.emu.lock();
                    if let Some(nes) = guard.nes.as_mut() {
                        nes.remove_genie_code(code);
                    }
                }
            }
        }
    }

    /// v1.1.0 beta.2 (T-110-D2) — push the configured graphic-EQ params into the
    /// shared audio queue; the producer rebuilds its biquads on the next push.
    /// Applied at startup + on every EQ edit. Off (default) = byte-identical
    /// output. No-op when audio is disabled.
    #[cfg(not(target_arch = "wasm32"))]
    fn apply_audio_eq(&self) {
        if let Some(audio) = self.audio.as_ref() {
            // v1.7.0 H3 — push both the 5-band and 20-band gains + the mode flag.
            // Flat / off (the default) is byte-identical to a no-EQ build.
            audio.queue.set_eq_full(
                self.config.audio.eq_enabled,
                self.config.audio.eq_20_band,
                self.config.audio.eq_bands,
                self.config.audio.eq_bands_20,
            );
        }
    }

    /// v1.7.0 "Forge" H3 — push the configured stereo output DSP params
    /// (per-channel pan, reverb mix/room, headphone crossfeed) into the shared
    /// audio queue; the cpal callback rebuilds its reverb on the next change.
    /// Applied at startup + on every edit. Center pan / 0 reverb / 0 crossfeed
    /// (the default) is a true bypass → byte-identical output. No-op when audio
    /// is disabled.
    #[cfg(not(target_arch = "wasm32"))]
    fn apply_stereo_dsp(&self) {
        if let Some(audio) = self.audio.as_ref() {
            audio.queue.set_stereo(
                self.config.audio.pan,
                self.config.audio.reverb_mix,
                self.config.audio.reverb_room,
                self.config.audio.crossfeed,
            );
        }
    }

    /// v1.0.0 — push the configured per-APU-channel enable mask into the core
    /// under the emu lock (respecting the lock discipline). A UI playback
    /// overlay: the default `0x3F` (all six channels on) is byte-identical to
    /// today's mixer output, so the deterministic per-frame audio is unchanged
    /// unless a channel is explicitly muted. Cheap; called at startup and on
    /// every channel-checkbox edit. A fresh ROM load (a new APU boots all-on)
    /// pushes it through [`configure_console`] (v2.9.8), before the console
    /// runs; a Power Cycle keeps it in the core since v2.9.8.
    fn apply_apu_channel_mask(&self) {
        let mask = self.config.audio.channel_mask;
        self.emu
            .lock()
            .for_each_console(|nes| nes.set_apu_channel_mask(mask));
    }

    /// v1.4.0 Workstream C — push the configured per-APU-channel output gain into
    /// the running core (under the emu lock, respecting the lock discipline). A UI
    /// mixing overlay generalizing [`Self::apply_apu_channel_mask`]: the default
    /// (all `1.0`) is byte-identical to today's mixer output, so the deterministic
    /// per-frame audio + the oracle stay byte-identical unless a slider is moved.
    /// Cheap; called at startup and on every gain-slider edit. A fresh ROM load
    /// (a new APU boots at unity) pushes it through [`configure_console`]
    /// (v2.9.8), before the console runs; a Power Cycle keeps it in the core
    /// since v2.9.8.
    fn apply_apu_channel_gain(&self) {
        let gain = self.config.audio.channel_gain;
        self.emu
            .lock()
            .for_each_console(|nes| nes.set_apu_channel_gain(gain));
    }

    /// v2.1.3 — push the configured APU analog output-filter model to the core.
    /// Default `"nes"`; `"famicom"` / `"clean"` high-pass lower, for a fuller
    /// low end.
    /// Called at startup and on a Settings change; a ROM load and a Power Cycle
    /// push it through [`configure_console`] (v2.9.8). Before v2.9.8 the Power
    /// Cycle neither re-pushed it nor kept it, so the rebuilt APU ran the
    /// default filter; the core now keeps it across the cycle.
    fn apply_apu_filter_model(&self) {
        let model = crate::config::parse_filter_model(&self.config.audio.filter_model);
        self.emu
            .lock()
            .for_each_console(|nes| nes.set_apu_filter_model(model));
    }

    /// v3.7.5 — the user's EPSM rhythm ROM, read from where the configuration
    /// (or, in the browser, the last upload) says, and whether it is the
    /// expected one. `Ok(None)` when none is set; `Err` says why the one set
    /// cannot be used.
    fn rhythm_rom(&self) -> Result<Option<(RhythmRom, bool)>, String> {
        #[cfg(target_arch = "wasm32")]
        let bytes = match &self.rhythm_rom_upload {
            Some(bytes) => bytes.clone(),
            None => return Ok(None),
        };
        #[cfg(not(target_arch = "wasm32"))]
        let bytes = match &self.config.audio.epsm_rhythm_rom {
            Some(path) => crate::rhythm_firmware::read(path).map_err(|e| e.describe())?,
            None => return Ok(None),
        };
        let recognised = crate::rhythm_firmware::is_rhythm_rom(&bytes);
        crate::rhythm_firmware::to_core(&bytes)
            .map(|rom| Some((rom, recognised)))
            .ok_or_else(|| crate::tf!(StatusRhythmWrongSize, bytes.len()))
    }

    /// v3.7.5 — the ROM to install, from [`Self::rhythm_rom`]'s answer.
    fn usable(found: &Result<Option<(RhythmRom, bool)>, String>) -> Option<RhythmRom> {
        found
            .as_ref()
            .ok()
            .and_then(Option::as_ref)
            .map(|(rom, _)| rom.clone())
    }

    /// v3.7.5 — what to tell the player about an EPSM game's drums, if anything.
    fn rhythm_notice(found: &Result<Option<(RhythmRom, bool)>, String>) -> Option<String> {
        match found {
            Ok(Some((_, true))) => None,
            Ok(Some((_, false))) => Some(crate::t!(StatusRhythmUnverified).to_owned()),
            #[cfg(not(target_arch = "wasm32"))]
            Ok(None) => Some(crate::t!(StatusEpsmNoRhythm).to_owned()),
            #[cfg(target_arch = "wasm32")]
            Ok(None) => Some(crate::t!(StatusEpsmNoRhythmWeb).to_owned()),
            Err(why) => Some(crate::tf!(StatusEpsmRhythmUnusable, why)),
        }
    }

    /// [`vs_notice`] for the device the player chose.
    fn vs_notice(&self, nes: &Nes, two_consoles: bool) -> Option<String> {
        vs_notice(nes, self.config.input.expansion_device, two_consoles)
    }

    /// v3.7.5 — give `nes` the user's rhythm ROM if it has an EPSM. Returns the
    /// notice for a game whose drums cannot play as they should, which the
    /// caller shows with its "Loaded" status: set here, that status would
    /// replace it before anyone saw it.
    fn install_rhythm_rom(&self, nes: &mut Nes) -> Option<String> {
        nes.epsm()?;
        let found = self.rhythm_rom();
        nes.set_epsm_rhythm_rom(Self::usable(&found));
        Self::rhythm_notice(&found)
    }

    /// v3.7.5 — the rhythm ROM setting changed: install the new file in every
    /// running console. A file that cannot be used is said so, rather than
    /// silently leaving the drums silent.
    fn apply_epsm_rhythm_rom(&mut self) {
        let found = self.rhythm_rom();
        let rom = Self::usable(&found);
        self.emu
            .lock()
            .for_each_console(|nes| nes.set_epsm_rhythm_rom(rom.clone()));
        if let Err(why) = &found {
            self.ui
                .set_status(crate::ui_shell::StatusMessage::error(crate::tf!(
                    StatusEpsmRhythmUnusable,
                    why
                )));
        }
    }

    /// v3.7.5 — push the "Louder EPSM" switch (`[audio] epsm_louder`) to the
    /// core. Called at startup and on a Settings change; a ROM load and a Power
    /// Cycle push it through [`configure_console`].
    fn apply_epsm_louder(&self) {
        let louder = self.config.audio.epsm_louder;
        self.emu
            .lock()
            .for_each_console(|nes| nes.set_epsm_louder(louder));
    }

    /// v2.1.4 F2.3 — push the configured optional OAM-decay accuracy toggle to the
    /// core. `false` (the default) is byte-identical to a decay-free core; `true`
    /// models the 2C02's dynamic sprite-RAM decay (NTSC/Dendy only). Called at
    /// startup and on a Settings change; a ROM load and a Power Cycle push it
    /// through [`configure_console`] (v2.9.8). Before v2.9.8 the Power Cycle
    /// neither re-pushed it nor kept it, so the rebuilt PPU ran with the decay
    /// model off; the core now keeps it across the cycle.
    fn apply_oam_decay(&self) {
        if self.netplay_is_active() {
            return; // `apply_what_netplay_held_back`
        }
        let enabled = self.config.emulation.oam_decay;
        self.emu
            .lock()
            .for_each_console(|nes| nes.set_oam_decay(enabled));
    }

    /// v2.9.7 — hand the configured overclock (`[enhancements]
    /// overclock_scanlines`) to the emulator. `EmuCore` applies it at the top of
    /// every produced frame through `effective_extra_scanlines`, which clamps it
    /// and holds stock timing while a movie records or plays; netplay's drive
    /// sites force stock timing separately. Called at startup and on a Settings
    /// change; the ROM load paths set the field under their install lock
    /// (v2.9.8), and a Power Cycle leaves it alone (it is not console state).
    fn apply_overclock(&self) {
        let lines = self.config.enhancements.overclock_scanlines;
        let cpu = self.config.enhancements.cpu_overclock;
        let sprites = self.config.enhancements.disable_sprite_limit;
        let corrections_off = self.config.enhancements.disable_game_corrections;
        let mut emu = self.emu.lock();
        emu.overclock_scanlines = lines;
        // v3.1.0 — the CPU-multiplier overclock and the sprite-limit option
        // ride the same push.
        emu.cpu_overclock = cpu;
        emu.disable_sprite_limit = sprites;
        emu.disable_game_corrections = corrections_off;
    }

    /// v2.1.7 P5 — push the opt-in PPU hardware-revision + power-on knobs from
    /// `[emulation]` config into the running core ([`push_ppu_hardware_config`]
    /// under the emu lock). Called at startup, before any ROM is loaded; a ROM
    /// load and a Power Cycle apply the same knobs through [`configure_console`]
    /// (v2.9.8), to a console that has not yet run. It rewrites work RAM, so it
    /// is never the path for a mid-game change. Native-only: the browser's
    /// startup has no such push (its first console is configured on load).
    #[cfg(not(target_arch = "wasm32"))]
    fn apply_ppu_hardware_config(&self) {
        let mut guard = self.emu.lock();
        if let Some(nes) = guard.nes.as_mut() {
            push_ppu_hardware_config(&self.config, nes);
        }
    }

    /// v2.9.8 — push ONLY the `[emulation] fast_dotloop` selector into the
    /// core, for a mid-game Settings change.
    ///
    /// The live toggle used to call [`Self::apply_ppu_hardware_config`], whose
    /// `set_power_on_ram` re-applies the power-on fill to the 2 KiB work RAM
    /// (zero-filling it by default). Flipping the checkbox mid-game therefore
    /// wiped the running game's RAM, a performance switch with a destructive
    /// side effect. The other knobs that function pushes are power-on state
    /// and are only correct at load, power-cycle and startup.
    fn apply_fast_dotloop(&self) {
        let on = self.config.emulation.fast_dotloop;
        self.emu
            .lock()
            .for_each_console(|nes| nes.set_fast_dotloop(on));
    }

    /// v2.9.8 — push the `[emulation] famicom_console` choice into the core as
    /// a [`rustynes_core::ConsoleModel`]. Called at startup and on a Settings
    /// change; a ROM load and a Power Cycle apply it through
    /// [`configure_console`], before the console runs, which gives the Famicom
    /// power-on (the PPU's warm-up already over). Selected mid-game it ends any
    /// warm-up still running and changes what the next Reset does. Off (the
    /// NES model) is byte-identical.
    ///
    /// Kept apart from [`Self::apply_ppu_hardware_config`] on purpose: that
    /// function also re-applies the power-on work-RAM fill, which rewrites
    /// work RAM, so it must not run on a mid-game Settings change for this knob.
    fn apply_console_model(&self) {
        if self.netplay_is_active() {
            return; // `apply_what_netplay_held_back`
        }
        let model = console_model_for(&self.config);
        self.emu
            .lock()
            .for_each_console(|nes| nes.set_console_model(model));
    }

    /// v3.7.4 (MD-3) — push `[emulation] ppu_open_bus_decay_cycles` into the
    /// running console(s) after a Settings change. Safe mid-game: it writes
    /// no RAM, and a bit group already counting keeps its count.
    ///
    /// Not while a netplay session or a movie is running (v3.7.4 review): the
    /// decay is a hardware option both peers agreed on in the handshake, the
    /// session never re-checks it, and it is not in a snapshot, so a live
    /// change would desync the peers and re-run rolled-back frames under the
    /// new timing; a movie holds its own recorded value. The stored setting
    /// then takes effect at the next ROM load or power cycle
    /// (`push_ppu_hardware_config`).
    fn apply_open_bus_decay(&self) {
        let decay = rustynes_core::clamp_open_bus_decay_cycles(
            self.config.emulation.ppu_open_bus_decay_cycles,
        );
        if self.netplay_is_active() {
            eprintln!(
                "rustynes: open-bus decay change deferred: netplay peers must keep \
                 the hardware options they agreed on; it applies at the next ROM load"
            );
            return;
        }
        let mut emu = self.emu.lock();
        if emu.movie.is_recording() || emu.movie.is_playing() {
            eprintln!(
                "rustynes: open-bus decay change deferred while a movie records or \
                 plays; it applies at the next ROM load"
            );
            return;
        }
        emu.for_each_console(|nes| nes.set_open_bus_decay_cycles(decay));
    }

    /// v3.8.0 — push the chip-revision options ([`push_chip_revisions`]) into
    /// the running console(s) after a Settings change. Deferred to the next ROM
    /// load or power cycle while netplay or a movie runs, for the reasons
    /// [`Self::apply_open_bus_decay`] gives: they are hardware options the
    /// peers agreed on, and a snapshot does not carry them.
    fn apply_chip_revisions(&self) {
        let mut emu = self.emu.lock();
        if self.netplay_is_active() || emu.movie.is_recording() || emu.movie.is_playing() {
            eprintln!(
                "rustynes: chip-revision change deferred while netplay or a movie \
                 runs; it applies at the next ROM load"
            );
            return;
        }
        emu.for_each_console(|nes| push_chip_revisions(&self.config, nes));
    }

    /// v1.4.0 Workstream C — query the loaded mapper's expansion-audio chip name
    /// from the core and push it into the Settings panel, so the Audio tab shows
    /// the expansion-channel volume slider only for boards with on-cart audio.
    /// Called on each ROM load (after the `Nes` is built) and at startup.
    fn refresh_expansion_audio_chip(&mut self) {
        let chip = {
            let guard = self.emu.lock();
            guard.nes.as_ref().and_then(Nes::expansion_audio_chip)
        };
        if let Some(debugger) = self.debugger.as_mut() {
            debugger.set_expansion_audio_chip(chip);
        }
    }

    /// v1.5.0 "Lens" Workstream D1 — apply the configured palette to the
    /// running core: the generated NTSC palette, else the active named
    /// palette, else the legacy `.pal` file, else the built-in one (see
    /// [`palette_for_config`], which a ROM load and a Power Cycle reach through
    /// [`configure_console`] since v2.9.8). Called at startup and on a Settings
    /// change. Presentation-only; built-in/unselected is byte-identical.
    fn apply_active_palette(&self) {
        // v3.7.4 VC-2 (review): `None` is applied on every target. The browser
        // used to return early here (it reads no `.pal`, so `None` only ever
        // meant "nothing selected"), which left a decoder preset or named
        // palette installed after the selector went back to Built-in.
        // Applying `None` restores the built-in palette there too.
        let pal = palette_for_config(&self.config);
        // v2.9.9 (NF-22) — both consoles of a cabinet, as at load.
        self.emu
            .lock()
            .for_each_console(|nes| nes.set_custom_palette(pal));
    }

    /// v1.1.0 beta.1 — open a `.pal` file dialog; on a valid pick, apply it to the
    /// core + persist the path. Native-only (rfd's native picker).
    #[cfg(not(target_arch = "wasm32"))]
    fn pick_palette_dialog(&mut self) {
        let Some(path) = crate::dialogs::FileDialog::new()
            .add_filter("NES palette", &["pal"])
            .pick_file()
        else {
            return;
        };
        let Some(pal) = crate::bounded_read::read(&path)
            .ok()
            .and_then(|b| crate::config::parse_pal(&b))
        else {
            eprintln!(
                "rustynes: {} is not a valid .pal (>= 192 bytes)",
                path.display()
            );
            return;
        };
        self.install_pal_file(&path, pal);
    }

    /// Apply a valid, already-parsed `.pal` to the core and select it. Split
    /// from [`Self::pick_palette_dialog`] so the selection rule is testable
    /// without a file dialog.
    #[cfg(not(target_arch = "wasm32"))]
    fn install_pal_file(&mut self, path: &std::path::Path, pal: [[u8; 3]; 64]) {
        // Both consoles of a Vs. cabinet, as `apply_active_palette` does.
        self.emu
            .lock()
            .for_each_console(|nes| nes.set_custom_palette(Some(pal)));
        self.config.graphics.palette_file = Some(path.to_path_buf());
        // v3.7.4 VC-2 (review): a loaded `.pal` replaces a decoder preset,
        // which `palette_for_config` would otherwise re-apply over it on the
        // next ROM load. (A cancelled or invalid pick returns before this,
        // leaving the selection alone.)
        self.config.graphics.palette_preset = None;
        if let Err(e) = self.save_config() {
            eprintln!("rustynes: could not persist palette path: {e}");
        } else {
            eprintln!("rustynes: palette loaded -> {}", path.display());
        }
    }

    /// v1.1.0 beta.1 — clear the custom palette back to the built-in one + persist.
    #[cfg(not(target_arch = "wasm32"))]
    fn clear_palette(&mut self) {
        self.config.graphics.palette_file = None;
        // v3.7.4 VC-2 (review): apply what is still selected (a decoder preset,
        // a named palette, the generated palette) rather than forcing the
        // built-in, so the picture matches the selector; with nothing selected
        // this is `None`, the built-in, as before.
        self.apply_active_palette();
        self.save_config_or_warn();
    }

    /// v1.0.0 — set the emulation-speed factor (one of [`Self::SPEED_PRESETS`],
    /// but any positive value is accepted + clamped by the core). Writes
    /// through to `EmuCore::speed`, centers the audio DRC band on the factor
    /// (so the resampler consumes `speed`x input — natural pitch shift, no
    /// overrun), re-resolves pacing (display-sync can't represent a fractional
    /// rate, so a non-1.0 speed forces wall-clock), and rebases the pacer so
    /// the change takes effect without a catch-up burst.
    fn set_speed(&mut self, speed: f32) {
        let speed = speed.clamp(0.05, 16.0);
        // v3.4.0 — RA hardcore refuses a speed below 100% (fast forward stays
        // allowed). The pacer enforces the same floor whatever set the factor
        // (`EmuCore::effective_frame_duration`); this keeps the menu, the
        // hotkeys and the audio ratio from showing a speed that is not run.
        if speed < 1.0 && self.refuse_hardcore(HardcoreFeature::Slowdown) {
            return;
        }
        self.speed = speed;
        {
            let mut guard = self.emu.lock();
            guard.speed = speed;
            // Rebase so the new period applies from "now" (no burst / no stall).
            guard.next_frame_time = Some(Instant::now());
        }
        // Center the audio DRC band on the speed factor so alt-speed audio is
        // pitch-shifted + glitch-free (the shared queue carries this across to
        // the emu thread's producer). Native-only; wasm uses its own ring.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(audio) = self.audio.as_ref() {
            audio.queue.set_base_ratio(speed);
        }
        // Display-sync ⇄ wallclock depends on whether speed == 1.0.
        #[cfg(not(target_arch = "wasm32"))]
        self.resolve_pacing();
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let pct = (speed * 100.0).round() as u32;
        self.ui
            .set_status(StatusMessage::info(format!("Speed {pct}%")));
        if let Some(gfx) = self.gfx.as_ref() {
            gfx.window.request_redraw();
        }
    }

    /// v1.0.0 — step the speed up (`+1`) or down (`-1`) through
    /// [`Self::SPEED_PRESETS`]. Snaps to the nearest preset first so a custom
    /// value still steps sensibly; clamps at the ends.
    fn step_speed(&mut self, up: bool) {
        // Find the current preset index (nearest preset to the live speed).
        let mut idx = 0usize;
        let mut best = f32::INFINITY;
        for (i, &p) in Self::SPEED_PRESETS.iter().enumerate() {
            let d = (p - self.speed).abs();
            if d < best {
                best = d;
                idx = i;
            }
        }
        let last = Self::SPEED_PRESETS.len() - 1;
        let next = if up {
            (idx + 1).min(last)
        } else {
            idx.saturating_sub(1)
        };
        self.set_speed(Self::SPEED_PRESETS[next]);
    }

    /// v1.0.0 — pause or resume emulation from the UX shell. On the emu-thread
    /// path this flips the thread's atomic gate; on the synchronous native +
    /// wasm paths the produce loop checks `self.ui.paused` directly.
    fn set_paused(&mut self, paused: bool) {
        // v1.0.0 (BUG-4) — refuse to pause during a netplay session (it would
        // stall the rollback loop and desync the peer). Resume is always honored.
        if paused && self.netplay_is_active() {
            self.ui
                .set_status(StatusMessage::info("Cannot pause during netplay"));
            return;
        }
        // v1.7.0 "Forge" H2 — hardcore pause-gating: rcheevos throttles pausing
        // in hardcore to prevent pause-abuse. Defer the pause when not yet
        // allowed, telling the user how long remains. No-op in softcore /
        // feature-off (resume is always honored).
        if paused && let Some(frames) = self.ra_pause_gate() {
            // Use the loaded ROM's region frame duration (NTSC ~60, PAL/Dendy
            // ~50 Hz) so the remaining-time hint is correct off-NTSC, rather
            // than a hardcoded 60 fps. Fall back to ~60 Hz if no ROM is loaded.
            let frame_secs = self.emu.lock().frame_duration.as_secs_f64();
            let frame_secs = if frame_secs > 0.0 {
                frame_secs
            } else {
                1.0 / 60.0
            };
            let secs = f64::from(frames) * frame_secs;
            self.ui.set_status(StatusMessage::info(format!(
                "Pause held by hardcore mode ({secs:.1}s remaining)"
            )));
            return;
        }
        self.now_paused(paused);
    }

    /// [`Self::set_paused`] once nothing is against it.
    fn now_paused(&mut self, paused: bool) {
        self.ui.paused = paused;
        // v1.7.1 — engage a sticky audio pause gate so the cpal callback plays
        // silence WITHOUT draining the buffered tail. Otherwise the producer
        // stops pushing while the callback keeps consuming: the ring drains and
        // the first short fill counts one (sticky) underrun — the spurious "one
        // underrun on resume" from the perf logs. The gate is sticky because
        // `pop_or_silence` would otherwise re-open the start-gate the instant
        // `avail >= start_threshold` (true in steady state at pause time) and
        // keep draining (#152 review). On resume we clear the gate so the
        // normal threshold-gated startup re-opens once the producer has
        // refilled — with the buffered tail intact. No-op effect when never
        // pausing, so steady-state playback is byte-identical.
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(audio) = self.audio.as_ref() {
            if paused {
                audio.queue.gate_for_pause();
            } else {
                audio.queue.resume_from_pause();
            }
        }
        #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
        if let Some(thread) = self.emu_thread.as_ref() {
            thread.control().set_user_paused(paused);
            // v1.0.0 (BUG-1) — on resume, wake the parked emu thread so it
            // observes the cleared flag immediately (instead of after its idle
            // park timeout).
            if !paused {
                thread.unpark();
            }
        }
        // v1.0.0 (BUG-1) — on resume, rebase the pacer to "now" so the producer
        // does not burst-catch-up the frames that elapsed while paused (mirrors
        // the netplay-leave rebase).
        //
        // v1.7.1 — rebasing `next_frame_time` makes `now - next` ~0 on the first
        // produce, so the emu-thread stall-threshold guard does NOT fire
        // `break_phase()`. The produced/presented interval rings still hold the
        // pre-pause `last` timestamp, so the very next `record_produced` would
        // log the *entire pause duration* as one frame interval — the spurious
        // `produced_max_ms` spike (675 ms / 1395 ms in the captured logs). Break
        // the interval phase here so the paused wall-clock gap is dropped, not
        // counted as a produced/presented frame time or a catch-up burst.
        if !paused {
            let mut guard = self.emu.lock();
            guard.next_frame_time = Some(Instant::now());
            guard.perf.break_phase();
        }
        self.ui.set_status(StatusMessage::info(if paused {
            "Paused"
        } else {
            "Resumed"
        }));
        // Keep the render loop alive so the status bar / overlay stay
        // responsive while paused.
        if let Some(gfx) = self.gfx.as_ref() {
            gfx.window.request_redraw();
        }
    }

    /// The player asks to end the program. On the desktop v3.8.3 asks back first if
    /// anything is not saved (`app/leave_ops.rs`), in the `about_to_wait` that follows.
    #[cfg_attr(not(target_arch = "wasm32"), allow(clippy::missing_const_for_fn))]
    fn quit(&mut self, event_loop: &ActiveEventLoop) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = event_loop;
            self.ask_to_quit();
        }
        #[cfg(target_arch = "wasm32")]
        {
            self.should_exit = true;
            event_loop.exit();
        }
    }

    /// v1.5.0 "Lens" Workstream I2 — run a resolved system action. Extracted
    /// from the keyboard-event handler so BOTH the normal path (key not claimed
    /// by egui) and the global-hotkey path (key claimed by egui — `Tab` Fast
    /// Forward, `\` Frame Advance — routed via `handle_system_key`) dispatch
    /// through one place. `event_loop` is needed only for the `Quit` exit.
    fn dispatch_sys_action(&mut self, act: SysAction, event_loop: &ActiveEventLoop) {
        match act {
            SysAction::Quit => {
                // v1.0.0 (BUG-3) — Esc (the Quit bind) must not hard-quit while
                // fullscreen: exit fullscreen first, only quit from windowed.
                if self.ui.fullscreen {
                    self.toggle_fullscreen();
                } else {
                    self.quit(event_loop);
                }
            }
            SysAction::SaveState => {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let result = self.handle_save_state(self.active_save_slot);
                    self.report_state_result(result, "State saved".into());
                }
                #[cfg(target_arch = "wasm32")]
                self.handle_save_state_wasm(self.active_save_slot);
            }
            SysAction::LoadState => {
                // v2.7.0 — load-state disabled in RA hardcore mode; PR #75 (H1)
                // — also disabled while a movie records/plays (matches the greyed
                // menu item, so the hotkey can't bypass it); v2.9.9 (NF-11) —
                // and during netplay, through the one shared rule.
                if !self.refuse_timeline_action(TimelineAction::LoadState) {
                    // v2.9.8: the hotkey reported nothing, so a refused state
                    // (one from v2.9.7 or earlier) failed in silence.
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        let result = self.handle_load_state(self.active_save_slot);
                        self.report_state_result(result, "State loaded".into());
                    }
                    #[cfg(target_arch = "wasm32")]
                    self.handle_load_state_wasm(self.active_save_slot);
                }
            }
            SysAction::Rewind | SysAction::FastForward => {
                // No-op here. `InputState` already toggled the held flag; the
                // per-frame rewind step runs in `about_to_wait`, and the
                // fast-forward state is picked up via `publish_shared_input` (emu
                // thread) or read directly on the sync / wasm produce paths.
            }
            // v2.9.9 (NF-11) — the hotkeys obey the same lockout the menu's
            // greyed items show; before this, F2 / F3 / F9 reached the handler
            // during a recording, a playback or a netplay session.
            SysAction::Reset => {
                if !self.refuse_timeline_action(TimelineAction::Reset) {
                    self.do_reset();
                }
            }
            SysAction::PowerCycle => {
                if !self.refuse_timeline_action(TimelineAction::PowerCycle) {
                    self.power_cycle_by_player();
                }
            }
            SysAction::ToggleDebug => {
                // v1.7.0 "Forge" beta.5 (#55) — the backtick (`` ` ``) key no
                // longer toggles the debugger overlay: every chip inspector now
                // opens directly from the Debug menu (v1.7.1 also removed the
                // vestigial Debug -> Show Debugger toggle). The key now toggles
                // the status-bar RetroAchievements read-out between its compact
                // and long-form variants — the only distinct content the retired
                // toolbar HUD carried.
                self.ui.ra_detail = !self.ui.ra_detail;
            }
            SysAction::OpenRom => {
                #[cfg(not(target_arch = "wasm32"))]
                self.open_rom_dialog();
                // On wasm32, ROM loading is wired through the browser-native
                // `<input type="file">` path; the in-app OpenRom action no-ops.
            }
            SysAction::MovieRecordToggle => {
                #[cfg(not(target_arch = "wasm32"))]
                self.handle_movie_record_toggle();
                #[cfg(target_arch = "wasm32")]
                self.handle_movie_record_toggle_wasm();
            }
            SysAction::MoviePlayToggle => {
                #[cfg(not(target_arch = "wasm32"))]
                self.handle_movie_play_toggle();
                #[cfg(target_arch = "wasm32")]
                self.handle_movie_play_toggle_wasm();
            }
            SysAction::MovieBranch => {
                #[cfg(not(target_arch = "wasm32"))]
                self.handle_movie_branch();
                #[cfg(target_arch = "wasm32")]
                self.handle_movie_branch_wasm();
            }
            SysAction::DiskSwap => {
                if !self.refuse_timeline_action(TimelineAction::DiskSwap) {
                    self.cycle_disk_side();
                }
            }
            SysAction::InsertCoin => {
                // v2.5.0 — insert a Vs. System coin (acceptor #1). No-op for
                // non-Vs. games. The coin latch clears a few frames later.
                // v3.5.0 — recorded by a movie, refused during playback and
                // netplay (the hotkey reached netplay unguarded and desynced it).
                if !self.refuse_timeline_action(TimelineAction::InsertCoin) {
                    self.insert_vs_coin();
                }
            }
            key @ (SysAction::RaceRestart | SysAction::RaceGhostOff) => {
                #[cfg(not(target_arch = "wasm32"))]
                self.race_key(key);
                #[cfg(target_arch = "wasm32")]
                let _ = key;
            }
            SysAction::ToggleFullscreen => self.toggle_fullscreen(),
            SysAction::ToggleMenuBar => {
                self.ui.menu_visible = !self.ui.menu_visible;
                if let Some(gfx) = self.gfx.as_ref() {
                    gfx.window.request_redraw();
                }
            }
            SysAction::FrameAdvance => self.request_frame_advance(),
            SysAction::TogglePause => {
                // UX3 BUG-1 — the keyboard path to pause/resume (same as the
                // Emulation -> Pause menu item).
                self.set_paused(!self.ui.paused);
            }
            SysAction::SpeedUp => self.step_speed(true),
            SysAction::SpeedDown => self.step_speed(false),
            SysAction::SpeedReset => self.set_speed(1.0),
        }
    }

    /// Step the emulator exactly one frame. Only meaningful while paused
    /// (a single-step while running is a no-op so a stray press can't perturb
    /// live cadence) and never during a netplay session (it would desync the
    /// peer). Works on all three produce paths:
    /// - emu-thread: bump the control-block counter + `unpark` the thread so
    ///   its idle gate produces one unthrottled frame and re-parks;
    /// - synchronous native: produce one frame inline here;
    /// - wasm: produce one frame inline + re-arm the rAF loop.
    fn request_frame_advance(&mut self) {
        if !self.ui.paused || self.netplay_is_active() {
            return;
        }
        // v3.4.0 — RA hardcore: "Slowdown and frame advance are disabled".
        if self.refuse_hardcore(HardcoreFeature::FrameAdvance) {
            return;
        }
        // Make sure the core has the latest input for this stepped frame.
        #[cfg(not(target_arch = "wasm32"))]
        self.pump_gamepad();
        self.latch_input();

        #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
        {
            if self.emu_thread.is_some() {
                // Publish the freshly-latched input into the SharedInput too,
                // so the stepped frame sees the current buttons.
                self.publish_shared_input();
                if let Some(thread) = self.emu_thread.as_ref() {
                    thread.control().request_frame_advance();
                    thread.unpark();
                }
                return;
            }
            self.frame_advance_inline();
        }
        #[cfg(not(all(not(target_arch = "wasm32"), feature = "emu-thread")))]
        self.frame_advance_inline();
    }

    /// Produce exactly one frame synchronously (the synchronous-native + wasm
    /// frame-advance step). Shared by the non-emu-thread paths.
    fn frame_advance_inline(&mut self) {
        let now = Instant::now();
        self.emu.lock().finish_getting_ready();
        self.produce_one_frame();
        {
            let mut guard = self.emu.lock();
            let emu = &mut *guard;
            emu.perf.record_produce_cost(now.elapsed());
            emu.perf.record_produced(Instant::now());
            // Stay paused: rebase the pacer to "now" so resuming play later
            // doesn't burst-catch-up the stepped frame's interval.
            emu.next_frame_time = Some(Instant::now());
        }
        #[cfg(not(target_arch = "wasm32"))]
        self.post_produce_housekeeping();
        if let Some(gfx) = self.gfx.as_ref() {
            gfx.window.request_redraw();
        }
    }

    /// v1.0.0 — toggle borderless fullscreen, tracking the state on the shell.
    fn toggle_fullscreen(&mut self) {
        self.ui.fullscreen = !self.ui.fullscreen;
        if let Some(gfx) = self.gfx.as_ref() {
            let mode = if self.ui.fullscreen {
                Some(winit::window::Fullscreen::Borderless(None))
            } else {
                None
            };
            gfx.window.set_fullscreen(mode);
        }
    }

    /// v1.0.0 — resize the window to `scale`x the NES resolution (View > Window
    /// Size). Exits fullscreen first (a fixed size while fullscreen is moot) and
    /// adds a small allowance for the menu + status bars so the emulated image
    /// area lands near the requested multiple. Native only.
    #[cfg(not(target_arch = "wasm32"))]
    fn set_window_scale(&mut self, scale: u32) {
        if self.ui.fullscreen {
            self.toggle_fullscreen();
        }
        let scale = scale.clamp(1, 8);
        // v1.0.0 (UX3 BUG-2) — the chrome (menu + status bars) is drawn as an
        // egui overlay at a FIXED readable size on top of the window; the game
        // letterboxes into whatever space is left (the drag-resize path already
        // does this correctly). So the requested size only needs to (a) be wide
        // enough that the menu bar isn't clipped — clamp the width up to
        // `MIN_CHROME_WIDTH` (at 1x the raw `NES_W * scale` of 256 px is far too
        // narrow, which clipped the menu and offset its hit-areas, the "mouse
        // desync") — and (b) leave `CHROME_HEIGHT` for the bars above the
        // `NES_H * scale` game area.
        let w = f64::from(NES_W * scale).max(MIN_CHROME_WIDTH);
        let h = f64::from(NES_H * scale) + CHROME_HEIGHT;
        let requested = winit::dpi::LogicalSize::new(w, h);
        // winit MAY return the granted physical size synchronously (in which
        // case no `Resized` event follows); otherwise the request triggers a
        // `Resized` that `window_event` feeds to egui + `gfx.resize`. Handle the
        // synchronous case here so egui's pointer hit-test stays aligned with the
        // render in both cases.
        let granted = self
            .gfx
            .as_ref()
            .and_then(|gfx| gfx.window.request_inner_size(requested));
        if let Some(granted) = granted {
            self.window_size = (granted.width.max(1), granted.height.max(1));
            if let Some(gfx) = self.gfx.as_mut() {
                gfx.resize(granted.width, granted.height);
            }
            if let Some(gfx) = self.gfx.as_ref() {
                gfx.window.request_redraw();
            }
        }
    }

    /// wasm: the canvas size is controlled by the page, not the app.
    #[cfg(target_arch = "wasm32")]
    #[allow(clippy::unused_self)]
    const fn set_window_scale(&self, _scale: u32) {}

    /// Power-cycle the running emulator (and keep `RetroAchievements` in sync).
    fn do_power_cycle(&mut self) {
        // Resolved before the lock: it may read a `.pal` file.
        let palette = palette_for_config(&self.config);
        let netplay = self.netplay_is_active();
        // v3.8.3 — a list that was edited while it had to wait (TAStudio, a session)
        // goes on waiting. The core keeps the codes it has over a power cycle.
        let codes_wait = self.genie_codes_must_wait();
        // v3.8.2 — once a movie or another session has ended, this gives the
        // game its own save back (`EmuCore::power_cycle_console`).
        let save_back;
        {
            let mut guard = self.emu.lock();
            let emu = &mut *guard;
            emu.leave_split_frame();
            #[cfg(not(target_arch = "wasm32"))]
            {
                save_back = emu.power_cycle_console(netplay);
            }
            #[cfg(target_arch = "wasm32")]
            {
                save_back = emu.web_power_cycle_console(netplay);
            }
            if let Some(nes) = emu.nes.as_mut() {
                // v1.0.0 (UX3 BUG-3) — re-apply the configured Game Genie codes
                // to the freshly cold-booted core (disjoint borrow: `emu.nes` +
                // the `debugger` field) so cheats keep working across a Power-
                // Cycle even with the Cheats panel closed. A no-op when no codes
                // are enabled (the no-cheat path stays byte-identical).
                if let Some(debugger) = self.debugger.as_mut() {
                    if !codes_wait {
                        debugger.reapply_genie_codes(nes);
                    }
                    // v1.7.0 "Forge" Workstream C (C1/C2) — drop the stale call
                    // stack + access counters across a cold boot.
                    debugger.reset_debug_telemetry();
                }
                // v2.9.8 — `power_cycle` keeps every setting (the core carries
                // the PPU and APU ones across the rebuild), but unplugs the
                // expansion device (which the per-frame input latch
                // re-attaches regardless). Re-apply the whole configuration
                // under this same lock, so the emulation thread never runs the
                // cold-booted console without the device, and so the player's
                // configuration is in place for a running movie's options to
                // be laid over below. For the settings the core kept this
                // rewrites the values it already holds; for the power-on fills
                // it rewrites what the cycle just wrote (the reset sequence
                // writes no RAM), plus the open-bus latch, which the first
                // opcode fetch overwrites -- what every ROM load has always
                // done after `from_rom`'s reset.
                configure_console_with_palette(&self.config, palette, nes);
                // ... and then a running movie's options on top, power-on
                // fills included (`HardwareOptions::apply`): the movie, not the
                // player's Settings, decides how its run behaves, and
                // `MovieUi::before_frame` re-asserts all but the fills every
                // frame. Without this the player's fills, written just above,
                // would have refilled RAM under a replay recorded with others;
                // before v2.9.8 the cycle simply kept the movie's stored fills.
                if let Some(options) = emu.movie.held_options() {
                    let held = options.apply(nes);
                    debug_assert!(held.is_ok(), "a parsed movie's options re-apply");
                }
            }
            // v2.9.8 — a Vs. `DualSystem` cabinet (installed in `emu.dual`,
            // with `emu.nes` empty) is cycled as a whole: cycling its two
            // consoles one by one would drop the cabinet wiring their mappers
            // carry, so the sub would run the main's program. Each console is
            // then configured exactly as a single console is above, a running
            // movie's options last. Until v2.9.8 the Power Cycle did nothing
            // to a cabinet. A cabinet carries no cheats and no debugger
            // telemetry (ADR 0032), so those two steps have no counterpart.
            if let Some(dual) = emu.dual.as_mut() {
                dual.power_cycle();
                let pair: [&mut Nes; 2] = dual.split_mut().into();
                for console in pair {
                    configure_console_with_palette(&self.config, palette, console);
                    if let Some(options) = emu.movie.held_options() {
                        let held = options.apply(console);
                        debug_assert!(held.is_ok(), "a parsed movie's options re-apply");
                    }
                }
            }
            // v1.7.0 "Forge" D1 — a cold boot restarts the session timeline.
            emu.history.clear();
            // v3.8.2 — a movie does not hold it either (`do_reset`).
            emu.movie.invalidate_attestation();
            // v1.7.0 "Forge" H4 — a cold boot restarts the lag-frame tally.
            emu.reset_lag_frames();
        }
        // v1.0.0 (BUG-7) — a cold boot should RUN: clear any prior pause so the
        // status bar doesn't read "Paused" with a freshly-booted, running core.
        // (Reset / warm boot leaves the pause state alone — it's a softer action
        // and a paused user likely wants to stay paused across a reset.)
        if self.ui.paused {
            self.set_paused(false);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if save_back {
            self.ui.set_status(StatusMessage::info(SAVE_IS_BACK));
        }
        #[cfg(target_arch = "wasm32")]
        if let Some(sha) = save_back {
            self.spawn_web_battery_restore(sha, Some(SAVE_IS_BACK));
        }
        #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
        self.reset_ra();
    }

    /// v2.7.0 — propagate an emulator reset/power-cycle into the RA session so
    /// achievement state is reset alongside. Disjoint borrow of `ra` + `nes`.
    /// Native-only + feature-gated.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    fn reset_ra(&mut self) {
        let Some(ra) = self.ra.as_mut() else { return };
        let mut guard = self.emu.lock();
        guard.forget_ra_frames();
        let Some(nes) = guard.nes.as_mut() else {
            return;
        };
        ra.reset(&mut |a| nes.cpu_bus_peek(a));
    }

    /// v2.3.0 — the netplay produce path, used in place of the single-player
    /// `produce_one_frame` body while a session is active. Feeds this peer's
    /// LOCAL input (`player1()` — the keyboard/gamepad, routed to the right
    /// NES port by the session's `local_player`) and ticks the rollback
    /// session, which advances the emulator (or stalls for time-sync). On a
    /// produced frame the APU samples are drained into the cpal queue exactly
    /// as the single-player path does; on a stall (or while connecting / on
    /// error) no frame is produced and no audio is pushed. Native-only.
    #[cfg(not(target_arch = "wasm32"))]
    fn produce_one_frame_netplay(&mut self) {
        let raw_local = self.input.player1();
        let turbo_mask = self.turbo_mask();
        let turbo_period = self.config.input.turbo_period;
        // v3.2.0: never block the UI thread here. The emulation thread idles
        // during netplay, so the core is held only briefly by another thread
        // (a present copy); if it is, this tick is skipped and the previous
        // frame stays on screen. The rollback session sees that as one slow
        // frame. A poisoned lock is recovered, not treated as held.
        let Some(mut guard) = self.emu.try_lock() else {
            return;
        };
        let emu = &mut *guard;
        let Some(nes) = emu.nes.as_mut() else {
            return;
        };
        // v1.1.0 beta.1 (T-110-B2) — expand turbo on the LOCAL input before it
        // is sent: the gated bits are what cross the wire + are stored in the
        // rollback ring, so both peers replay them verbatim (deterministic).
        let local = crate::emu::apply_turbo(raw_local, nes.frame(), turbo_mask, turbo_period);
        // v2.9.0 — the session starts from cleared save RAM (see
        // `NetplayUi::tick_connecting`), which must not reach the `.sav`. The
        // power-on happens INSIDE the tick that completes the handshake, so
        // write any pending save on every connecting tick (nothing emulates
        // then, so only the first can find a change) and release the file the
        // moment the session exists (`EmuCore::start_sandboxed_session`'s two
        // halves, split across the tick).
        if self.netplay.waits_to_begin() {
            // Claimed with the save written (`Self::claim_for_netplay`), and the
            // emulation thread parked since. Should anything have changed it all
            // the same and it cannot be written, there is no session.
            if !emu.flush_battery_now() {
                drop(guard);
                self.leave_netplay_for_unwritten_save();
                return;
            }
        }
        let Some(nes) = emu.nes.as_mut() else {
            return;
        };
        // v2.9.7 — every peer runs the same timeline, so a local overclock
        // never applies under netplay.
        crate::emu::force_stock_timing(nes);
        let tick = self.netplay.tick(nes, local);
        // v3.8.2: the game as it was just before that power-on, taken there and not
        // before every tick: on a disk it is a snapshot of the whole console.
        if let Some(before) = self.netplay.take_before_session() {
            emu.release_battery_for_session(before);
            self.paused_before_netplay = false;
        }
        let Some(nes) = emu.nes.as_mut() else {
            return;
        };

        // Push the freshly produced frame's audio, mirroring the single-player
        // path. Only on an actual produced frame (a connecting / stalled / error
        // tick advances nothing, so there are no new samples to drain).
        if tick.produced_frame {
            // v3.8.2 — an HD pack reads the tiles of this frame, not those captured by
            // the last frame before the session.
            #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
            crate::emu::EmuCore::capture_hd(&mut emu.hd_seen, &emu.hd_watched, emu.hd_capture, nes);
            let n = crate::emu::EmuCore::take_audio(nes, &mut emu.audio_buf);
            if let Some(audio) = &mut self.audio {
                // v1.6.0 H — HD-pack HD audio: peek `$4100` to `$4106` (side-effect-free;
                // `$4100` alone until v3.8.3, so a pack's volume and effects were lost)
                // and mix the selected OGG track into the drained buffer in
                // place before the DRC stage. Output-only; skipped when no audio
                // pack is loaded. Disjoint field borrows: `nes` is `emu.nes`,
                // the mixer + buffer are other `emu` fields.
                #[cfg(feature = "hd-pack")]
                if let Some(mixer) = emu.hd_audio.as_mut() {
                    let regs = crate::emu::EmuCore::peek_hd_audio_regs(nes);
                    mixer.mix_registers(&mut emu.audio_buf[..n], regs);
                }
                // v2.8.0 Phase 1 — through the DRC resampler stage.
                audio.push_samples(&emu.audio_buf[..n]);
            }
            // v2.8.0 Phase 3 — refresh the presented framebuffer.
            emu.present_fb.clear();
            emu.present_fb.extend_from_slice(nes.framebuffer());
        }

        // Surface the latest status into the debugger HUD + panel.
        let status = self.netplay.status();
        if let Some(debugger) = self.debugger.as_mut() {
            debugger.set_netplay_status(netplay_status_view(&status));
        }
    }

    /// v2.7.0 — the browser (WebRTC) netplay produce path, used in place of the
    /// single-player wasm frame body while a browser session is active. Feeds
    /// this peer's LOCAL input (`player1()` — keyboard/gamepad) and ticks the
    /// rollback session over the WebRTC data channel; the session advances the
    /// emulator (or stalls / connects). The freshly produced frame's audio is
    /// pushed into the Web Audio ring exactly as the single-player wasm path
    /// does. The lobby's status line is refreshed from the driver's phase +
    /// message. wasm-only.
    #[cfg(target_arch = "wasm32")]
    fn produce_one_frame_browser_netplay(&mut self) {
        let raw_local = self.input.player1();
        let turbo_mask = self.turbo_mask();
        let turbo_period = self.config.input.turbo_period;
        let mut guard = self.emu.lock();
        let emu = &mut *guard;
        // v3.8.0 — as on the desktop (`Self::produce_one_frame_netplay`): the
        // tick that completes the handshake clears the save RAM, so it waits
        // for the browser to have stored the game's save, and lets the record
        // go after it. Connect writes that save; `Self::web_battery_tick`, which
        // counts these ticks though no frame runs, writes it again within a second
        // if the browser refuses it.
        let connecting = self.browser_netplay.as_ref().is_some_and(|d| {
            matches!(
                d.phase(),
                crate::wasm_netplay::BrowserNetplayPhase::Connecting
            )
        });
        if connecting {
            let stored = emu.web_save_is_stored();
            match self.netplay_save_wait.tick(stored, Instant::now()) {
                crate::web_battery::SaveGate::Open => {}
                crate::web_battery::SaveGate::Wait => {
                    self.wasm_lobby.set_status(
                        crate::wasm_netplay::BrowserNetplayPhase::Connecting,
                        "waiting for the browser to store your save".to_string(),
                    );
                    return;
                }
                crate::web_battery::SaveGate::GiveUp => {
                    // The game goes on, and goes on trying to save.
                    drop(guard);
                    // Short, because the status bar cuts a long line off.
                    self.end_browser_connection("your save is not stored");
                    return;
                }
            }
        }
        let (Some(driver), Some(nes)) = (self.browser_netplay.as_mut(), emu.nes.as_mut()) else {
            return;
        };
        // v1.1.0 beta.1 (T-110-B2) — expand turbo on the local input keyed on
        // the emulated frame, so the bits sent to the peer replay verbatim.
        let local = crate::emu::apply_turbo(raw_local, nes.frame(), turbo_mask, turbo_period);
        let had_cleared_ram = driver.has_cleared_ram();
        // v2.9.7 — every peer runs the same timeline, so a local overclock
        // never applies under netplay.
        crate::emu::force_stock_timing(nes);
        let ran = driver.tick(nes, local);
        // On an actual produced frame, push this frame's APU samples into the
        // shared Web Audio ring (mirrors the single-player wasm path). A
        // connecting / stalled / error tick advances nothing.
        if ran {
            let n = crate::emu::EmuCore::take_audio(nes, &mut emu.audio_buf);
            crate::wasm_audio::push_samples(&emu.audio_buf[..n]);
            // v2.8.0 Phase 3 — refresh the presented framebuffer.
            emu.present_fb.clear();
            emu.present_fb.extend_from_slice(nes.framebuffer());
        }
        // Surface the latest status into the lobby UI.
        let phase = driver.phase();
        let in_game = phase == crate::wasm_netplay::BrowserNetplayPhase::InGame;
        let waits = in_game && driver.waits();
        let message = if waits {
            "waiting for the other player".into()
        } else if in_game {
            String::new()
        } else {
            driver.message()
        };
        let seat = driver.seat();
        // Asked of the driver, not read off the phase: a connection that failed
        // before the RAM was cleared leaves the player's save alone, and saving
        // has to go on.
        if driver.has_cleared_ram() && !had_cleared_ram {
            emu.release_battery_for_session(crate::emu::BeforeSession::default());
            // Not "was a save bound": after a movie, or a session before this one
            // on the same console, none is, and the player's is as far away.
            self.netplay_holds_save |= emu
                .nes
                .as_ref()
                .is_some_and(crate::battery_policy::persists);
        }
        self.wasm_lobby.set_status(phase, message);
        self.wasm_lobby.set_seat(seat);
        self.browser_netplay_ran = ran;
        // Once each time: the picture stands, and the lobby need not be open.
        if waits && !self.browser_netplay_waits {
            self.ui.set_status(StatusMessage::info(
                "Netplay: waiting for the other player (nothing runs in a tab that is not in front)",
            ));
        }
        self.browser_netplay_waits = waits;
    }

    /// v3.8.0 — end a connection that did not become a session. The game goes on
    /// as if it had not been tried; the lobby keeps `why`, and takes another try.
    #[cfg(target_arch = "wasm32")]
    fn end_browser_connection(&mut self, why: &str) {
        self.leave_browser_netplay();
        let why = format!("Netplay ended: {why}");
        self.ui.set_status(StatusMessage::error(why.clone()));
        self.wasm_lobby
            .set_status(crate::wasm_netplay::BrowserNetplayPhase::Error, why);
    }

    /// v3.8.0 — act on a browser connection or session that has failed, before
    /// anything asks whether one is running
    /// ([`crate::session_policy::netplay_failed`]).
    #[cfg(target_arch = "wasm32")]
    fn settle_failed_browser_netplay(&mut self) {
        let Some(driver) = self.browser_netplay.as_ref() else {
            return;
        };
        if driver.phase() == crate::wasm_netplay::BrowserNetplayPhase::Error
            && crate::session_policy::netplay_failed(driver.has_cleared_ram())
                == crate::session_policy::AfterFailure::PlayOn
        {
            let why = driver.message();
            self.end_browser_connection(&why);
        }
    }

    /// v3.8.0 — end the browser netplay session, if there is one.
    #[cfg(target_arch = "wasm32")]
    fn leave_browser_netplay(&mut self) {
        if let Some(mut driver) = self.browser_netplay.take() {
            driver.leave();
        }
        self.wasm_lobby.set_status(
            crate::wasm_netplay::BrowserNetplayPhase::Idle,
            String::new(),
        );
    }

    /// v2.7.0 — act on a browser-netplay lobby request (connect / leave). A
    /// Connect is rejected (logged) when no ROM is loaded (the session needs the
    /// ROM hash for the handshake). wasm-only.
    #[cfg(target_arch = "wasm32")]
    fn handle_lobby_request(&mut self, req: crate::wasm_lobby::LobbyRequest) {
        use crate::wasm_lobby::LobbyRequest;
        match req {
            LobbyRequest::Leave => {
                self.leave_browser_netplay();
                if self.netplay_holds_save {
                    // The status bar says that saving is off until the save is
                    // back, which `Self::install_nes_wasm` says when it is; if
                    // the reload below does not arrive, that stays there.
                    // The picker's own path: a new console, its save read back
                    // from the browser, and nothing of the session left in the
                    // work RAM, the save RAM or the rewind buffer.
                    let sent = self.proxy.as_ref().is_some_and(|proxy| {
                        let game =
                            AppEvent::RomLoaded(self.rom_bytes.clone(), self.rom_label.clone());
                        proxy.send_event(game).is_ok()
                    });
                    if !sent {
                        crate::wasm_io::log("rustynes: the game was not loaded again");
                    }
                }
            }
            LobbyRequest::Connect {
                signaling_url,
                room,
                host: _,
                num_players,
            } => {
                let refused = self.emu.lock().session_refusal();
                if let Some(why) = refused {
                    // In the lobby, where the player has just pressed Connect (v3.8.4).
                    self.end_browser_connection(why);
                    return;
                }
                // As on the desktop: a session clears the console a movie runs on.
                let movie = {
                    let emu = self.emu.lock();
                    emu.movie.is_playing() || emu.movie.is_recording()
                };
                if movie {
                    self.ui.set_status(StatusMessage::error(
                        "Netplay refused: stop the movie first",
                    ));
                    return;
                }
                let Some(identity) = self.emu.lock().netplay_identity() else {
                    self.end_browser_connection("load a game first");
                    return;
                };
                // Never two: one replaced without this kept its connections open.
                self.leave_browser_netplay();
                self.netplay_save_wait = crate::web_battery::SaveWait::default();
                // The session waits for this write to be stored.
                let written = self.emu.lock().flush_battery_now();
                if !written {
                    self.refuse_for_unwritten_save();
                    return;
                }
                let mut driver = crate::wasm_netplay::BrowserNetplay::new(identity);
                driver.set_num_players(num_players);
                let ice = self.config.netplay.stun_servers.clone();
                // v3.4.0: hosted TURN credentials when a hosted base is set.
                let turn_url = self.config.netplay.hosted_turn_url();
                match driver.connect(&signaling_url, &room, &ice, turn_url.as_deref()) {
                    Ok(()) => {
                        self.browser_netplay = Some(driver);
                    }
                    Err(e) => {
                        self.wasm_lobby.set_status(
                            crate::wasm_netplay::BrowserNetplayPhase::Error,
                            format!("connect failed: {e:?}"),
                        );
                    }
                }
            }
        }
    }

    /// v3.7.0 (`T-NETPLAY-EDGE-SPECTATE`) — the spectate-relay publish URL
    /// for the next hosted session, when `[netplay] edge_publish` is on and a
    /// hosted base and a valid match id are set. The key is this peer's kept
    /// `edge_publish_key` (minted and saved on first use), not a fresh one:
    /// the relay keeps a match id for its first key, so a fresh key per
    /// session locked a host out of its own match id after a restart. With
    /// the match id empty each session gets a fresh random one, not stored
    /// (v3.7.1), returned with the URL so the netplay panel shows it.
    #[cfg(not(target_arch = "wasm32"))]
    fn edge_publish_url(&mut self) -> Option<(String, String)> {
        let np = &self.config.netplay;
        let base = np.edge_publish.then(|| np.hosted_base()).flatten()?;
        let (key, minted_key) = self.config.netplay.edge_publish_key_or_mint();
        // Saved here, before the `?` below, so a minted key persists even if
        // no URL is built; a failure then keeps the status bar (#719 review:
        // the spectator notice below would otherwise replace the error).
        let saved = !minted_key || self.save_config_or_warn();
        // Viewers present no key, so an empty match id is minted random
        // (unguessable) for this session only, and announced so the host can
        // pass it on.
        let (match_id, minted_id) = self.config.netplay.edge_match_for_session();
        // The URL first: a base or key `spectate_url` refuses publishes
        // nothing, so the id must not be announced as watchable (#648, agy).
        let url = rustynes_netplay::spectate_url(&base, &match_id, Some(&key))?;
        if minted_id && saved {
            self.ui.set_status(StatusMessage::info(format!(
                "Spectators can watch this match through the relay with id {match_id} \
                 (a new id each match)"
            )));
        }
        Some((url, match_id))
    }

    /// v3.7.0 — watch `match_id` through the hosted relay: the same ROM,
    /// emu-thread and cold-boot plumbing as a direct spectate.
    #[cfg(not(target_arch = "wasm32"))]
    fn start_edge_spectate(&mut self, match_id: &str) {
        let Some(url) = self
            .config
            .netplay
            .hosted_base()
            .and_then(|base| rustynes_netplay::spectate_url(&base, match_id, None))
        else {
            self.refuse_netplay(crate::t!(NpEdgeNeeds));
            return;
        };
        let Some(identity) = self.claim_for_netplay() else {
            return;
        };
        self.netplay.start_edge_spectate(&url, identity);
    }

    /// v2.3.0 — act on a netplay panel request (host / join / leave).
    ///
    /// Host = player 0 (P1); joiner = player 1 (P2). A host/join is rejected
    /// (logged) when no ROM is loaded, when a TAS movie is recording/playing
    /// (netplay is mutually exclusive with movies), or when the peer address
    /// fails to parse. Native-only.
    #[cfg(not(target_arch = "wasm32"))]
    fn handle_netplay_request(&mut self, req: crate::debugger::NetplayRequest) {
        use crate::debugger::NetplayRequest;
        match req {
            NetplayRequest::Leave => self.end_netplay(),
            NetplayRequest::Host { .. }
            | NetplayRequest::Join { .. }
            | NetplayRequest::Spectate { .. }
            | NetplayRequest::EdgeSpectate { .. }
                if self.emu.lock().nes.is_none() =>
            {
                let why = if self.emu.lock().dual.is_some() {
                    crate::t!(MovieRefusedCabinet)
                } else {
                    crate::t!(NpNeedsGame)
                };
                self.refuse_netplay(why);
            }
            // v3.7.0 (#646 review) — no session over live ROM edits: the
            // identity names the clean ROM, the console runs the edited one.
            NetplayRequest::Host { .. }
            | NetplayRequest::Join { .. }
            | NetplayRequest::Spectate { .. }
            | NetplayRequest::EdgeSpectate { .. }
                if self.emu.lock().session_refusal().is_some() =>
            {
                let why = self.emu.lock().session_refusal().unwrap_or_default();
                self.refuse_netplay(why);
            }
            NetplayRequest::Host { .. }
            | NetplayRequest::Join { .. }
            | NetplayRequest::Spectate { .. }
            | NetplayRequest::EdgeSpectate { .. }
                if {
                    let emu = self.emu.lock();
                    emu.movie.is_recording() || emu.movie.is_playing()
                } =>
            {
                self.refuse_netplay(crate::t!(NpMovieRuns));
            }
            NetplayRequest::Host { port, num_players } => {
                // v2.8.0 Phase 5 increment 3 — this pauses the emulation thread
                // BEFORE the session takes over: netplay drives the core
                // synchronously on the winit thread; the two must never both
                // produce.
                let Some(identity) = self.claim_for_netplay() else {
                    return;
                };
                // Host "listen" mode: bind the local port and learn the joiner's
                // address from its first Sync — no remote to pre-enter or parse.
                self.netplay
                    .set_desync_forensics(self.config.netplay.desync_forensics);
                // v3.7.0 — publish to the spectate relay, with the kept key.
                let publish = self.edge_publish_url();
                self.netplay.set_edge_publish(publish);
                self.netplay.start_host(port, num_players, identity);
            }
            NetplayRequest::Join { remote } => match remote.parse::<std::net::SocketAddr>() {
                Ok(addr) => {
                    let Some(identity) = self.claim_for_netplay() else {
                        return;
                    };
                    self.netplay
                        .set_desync_forensics(self.config.netplay.desync_forensics);
                    self.netplay.start_join(addr, identity);
                }
                Err(_) => self.refuse_netplay(&crate::tf!(NpBadAddress, remote)),
            },
            // v3.7.0 (`T-NETPLAY-EDGE-SPECTATE`) — watch through the hosted
            // relay: the same ROM, emu-thread and cold-boot plumbing as a
            // direct spectate.
            NetplayRequest::EdgeSpectate { match_id } => self.start_edge_spectate(&match_id),
            // v1.7.0 H8 — read-only spectator: same ROM + emu-thread plumbing as
            // Join, but the spectator never authors input (see `start_spectate`).
            NetplayRequest::Spectate { remote } => match remote.parse::<std::net::SocketAddr>() {
                Ok(addr) => {
                    let Some(identity) = self.claim_for_netplay() else {
                        return;
                    };
                    self.netplay.start_spectate(addr, identity);
                }
                Err(_) => self.refuse_netplay(&crate::tf!(NpBadAddress, remote)),
            },
        }
    }

    /// v2.8.0 Phase 5 increment 3 — pause the emulation thread for a netplay
    /// session, or let it run again. The thread checks the flag under the emu
    /// lock before it touches the core, so whoever takes the lock after setting
    /// it finds the console as it will stay: the thread is parked, or blocked on
    /// the lock and about to park. Without the thread there is nothing to pause.
    #[cfg(not(target_arch = "wasm32"))]
    #[cfg_attr(
        not(feature = "emu-thread"),
        allow(clippy::unused_self, clippy::missing_const_for_fn)
    )]
    fn pause_emu_thread_for_netplay(&self, on: bool) {
        #[cfg(feature = "emu-thread")]
        if let Some(thread) = self.emu_thread.as_ref() {
            thread.control().set_netplay_paused(on);
        }
        #[cfg(not(feature = "emu-thread"))]
        let _ = on;
    }

    /// Native hybrid sleep-then-spin wait to a precise `target` `Instant`.
    ///
    /// Sleeps until [`SPIN_MARGIN`] before `target` (releasing the core),
    /// then busy-spins to the exact instant. This blocks the event-loop
    /// thread on purpose — paired with `ControlFlow::Poll`, frame
    /// production therefore lands on a precise cadence free of the
    /// `WaitUntil`/`calloop`-poll wake jitter. wasm32 must never call this
    /// (no real `thread::sleep`/spin in the browser); see `pace_frames`.
    #[cfg(not(target_arch = "wasm32"))]
    fn block_until_native(target: Instant) {
        loop {
            let now = Instant::now();
            if now >= target {
                return;
            }
            let remaining = target - now;
            if remaining > SPIN_MARGIN {
                // Sleep in `SLEEP_CHUNK`-capped naps, not one big
                // `sleep(remaining - SPIN_MARGIN)`. A single OS oversleep
                // (common on a loaded/un-tuned host) could otherwise
                // overshoot `target` entirely, so the precise spin below
                // would never run and the frame would land late — the
                // residual stutter. Capping + re-measuring keeps the wait
                // converging on `target`; the spin still owns the final
                // `SPIN_MARGIN`.
                // `remaining > SPIN_MARGIN` is guaranteed by the branch, so
                // this never saturates to zero — `saturating_sub` just keeps
                // the subtraction panic-free (clippy::unchecked_time_subtraction).
                let nap = remaining.saturating_sub(SPIN_MARGIN).min(SLEEP_CHUNK);
                std::thread::sleep(nap);
            } else {
                std::hint::spin_loop();
            }
        }
    }

    /// Wall-clock pacer. Called from `about_to_wait`.
    ///
    /// **Native** blocks to the exact `next_frame_time` (hybrid
    /// sleep+spin) and then produces the frame here, so the production
    /// cadence is precise; it stays on `ControlFlow::Poll` so
    /// `about_to_wait` re-runs immediately and the spin owns the cadence.
    /// If at least one `frame_duration` has elapsed it produces enough
    /// frames to catch up (capped at `MAX_CATCHUP_FRAMES`).
    ///
    /// **wasm32** does NOT produce frames here. In winit 0.30 the browser
    /// backend services `ControlFlow::Poll`/`WaitUntil` via
    /// `Scheduler.postTask`/`setTimeout` — neither is synced to the
    /// display's vsync, so pacing production off them jitters (the Pages
    /// stutter). The only vsync-synced (`requestAnimationFrame`) signal
    /// winit exposes is `Window::request_redraw()` → `RedrawRequested`.
    /// So on wasm32 the frame loop is driven from `RedrawRequested`
    /// (see [`Self::pace_and_produce_wasm`]); `pace_frames` only idles the
    /// event loop on `ControlFlow::Wait` and lets that rAF loop run.
    /// `Wait` (not `Poll`) is load-bearing: `Poll` busy-loops on the web
    /// backend in parallel with rAF, starving the emulation — the v1.3.2
    /// regression. Input is latched in `pace_and_produce_wasm`, just
    /// before production.
    // On wasm32 the body only reads `self` (the rAF-driven
    // `RedrawRequested` handler owns mutation); `&mut self` is required by
    // the native body + the `about_to_wait` caller, so allow the lint there.
    #[cfg_attr(target_arch = "wasm32", allow(clippy::needless_pass_by_ref_mut))]
    fn pace_frames(&mut self, event_loop: &ActiveEventLoop) {
        self.give_back_genie_codes(); // cheap: takes the lock only if some are due
        // v2.3.0 "Datum II" (perf) — answer "is a ROM loaded?" WITHOUT taking the
        // emulator mutex. This runs on every `about_to_wait` iteration (a tight spin
        // in the wall-clock `Poll` regime), and the emulation thread holds that mutex
        // for its whole latch+produce region — so the old unconditional
        // `self.emu.lock()` here could block the UI thread for up to a full produce
        // (~4 ms), every iteration. `EmuControl::has_rom` is the same fact as a
        // lock-free atomic, written by `App` at the very points it starts/stops the
        // thread. When no emulation thread exists (feature off, or not yet spawned)
        // fall back to the original locked read so behaviour is unchanged there.
        #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
        let no_rom = match self.emu_thread.as_ref() {
            Some(thread) => !thread.control().has_rom(),
            None => !self.emu.lock().is_loaded(),
        };
        #[cfg(not(all(not(target_arch = "wasm32"), feature = "emu-thread")))]
        let no_rom = !self.emu.lock().is_loaded();
        if no_rom {
            #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
            self.poll_ra_login();
            // v1.0.0 — no ROM yet: keep the always-on UX shell (menu/status
            // bar/welcome modal) drawing + interactive. Re-render at ~30 Hz via
            // `WaitUntil` (so status toasts fade smoothly) rather than an
            // immediate `request_redraw` busy-loop. Native only; the wasm rAF
            // loop re-arms itself unconditionally in `pace_and_produce_wasm`.
            #[cfg(not(target_arch = "wasm32"))]
            {
                event_loop.set_control_flow(ControlFlow::WaitUntil(
                    Instant::now() + Duration::from_millis(33),
                ));
                if let Some(gfx) = self.gfx.as_ref() {
                    gfx.window.request_redraw();
                }
            }
            return;
        }

        // wasm32: the rAF-driven `RedrawRequested` handler owns frame
        // production + input latching + presentation. Here we idle the
        // event loop with `ControlFlow::Wait` — NOT `Poll`. On winit's web
        // backend `Poll` reschedules the loop immediately via
        // `Scheduler.postTask`/`setTimeout(0)`, which runs a busy-loop in
        // PARALLEL with the rAF redraw loop: two schedulers competing for
        // the single wasm main thread, starving the (heavy) emulation —
        // the severe v1.3.2 stutter + periodic freezes. With `Wait` the
        // event loop sleeps until the next event; the ONLY heartbeat is
        // the `request_redraw()` self-reschedule inside
        // `pace_and_produce_wasm` (which winit wires to
        // `requestAnimationFrame`), so production is driven purely from
        // rAF with no competing busy-loop.
        // (No `return` needed: the native block below is cfg'd out on
        // wasm32, so this is the function tail.)
        #[cfg(target_arch = "wasm32")]
        event_loop.set_control_flow(ControlFlow::Wait);

        #[cfg(not(target_arch = "wasm32"))]
        {
            // v1.0.0 (UX3 BUG-1) — user-paused (Emulation -> Pause) with a ROM
            // loaded and netplay inactive: the producer (emu thread OR the
            // synchronous pacer) is stopped, so it sends no `EmuFrame` pings and
            // re-arms no redraws. Without an independent heartbeat the menu bar
            // never repaints, so the "Resume" click (or a hover) is never
            // serviced and pause looks frozen. Drive the shell at ~30 Hz here
            // with `WaitUntil` + `request_redraw` so the menu stays fully
            // interactive while paused; the producer stays idle (no frames). This
            // MUST run before the `emu_thread_drives()` stand-down below — when
            // the thread drives, the parked thread is exactly what stops the
            // pings, so the winit thread has to own the paused redraw cadence.
            // (BUG-4) NEVER pause while netplay is active (stalling the rollback
            // session desyncs the peer); the Pause menu item is disabled then too.
            if self.ui.paused && !self.netplay.is_active() {
                #[cfg(feature = "retroachievements")]
                self.poll_ra_login();
                event_loop.set_control_flow(ControlFlow::WaitUntil(
                    Instant::now() + Duration::from_millis(33),
                ));
                if let Some(gfx) = self.gfx.as_ref() {
                    gfx.window.request_redraw();
                }
                return;
            }

            // v2.8.0 Phase 5 increment 3 — when the dedicated emulation
            // thread owns single-player production, the winit thread does NOT
            // produce here: it idles until the next event (an input, a
            // resize, or the thread's `EmuFrame` ping). `ControlFlow::Wait`
            // (not `Poll`) keeps this thread off the CPU so it never
            // contends with the producing thread.
            // v2.3.3 F7 — the display-sync OCCLUSION WATCHDOG was unreachable
            // in every shipped build. This early return fires whenever the
            // emulation thread drives (the default `emu-thread` feature with
            // netplay off, i.e. essentially always), and it sat ABOVE the
            // `ActivePacing::Display` branch below — so under display-sync the
            // watchdog never ran and the control flow was a bare `Wait`. If a
            // compositor stops delivering frame callbacks (minimised, fully
            // occluded), the redraw loop is the ONLY thing re-arming itself
            // via `display_sync_after_present`, so it stops dead and takes
            // emulation and audio with it, with nothing scheduled to wake the
            // loop back up. Display-sync now falls through to its own branch,
            // which re-kicks the redraw and schedules a bounded wake-up.
            if self.emu_thread_drives() && self.active_pacing != ActivePacing::Display {
                event_loop.set_control_flow(ControlFlow::Wait);
                return;
            }

            // Fast-forward (synchronous-native path): skip the pacer block and
            // produce a capped burst of frames UNTHROTTLED with audio muted.
            // Applies in every (non-netplay) regime; netplay always takes the
            // exact-rate one-frame-per-pace path below. Stay on `Poll` so the
            // burst repeats immediately next `about_to_wait`.
            if self.input.fast_forward_held() && !self.netplay.is_active() {
                // v2.3.3 (PR #357 review) — the emulation thread fast-forwards
                // ITSELF: `publish_shared_input` pushes `set_fast_forward` into
                // the control block, and the thread's own loop drains ticks and
                // produces unthrottled. So the winit thread must not also
                // produce here.
                //
                // This became reachable when the v2.3.3 F7 watchdog fix relaxed
                // the `emu_thread_drives()` early return above to let
                // `ActivePacing::Display` fall through — which was necessary for
                // the watchdog, but dropped this branch's protection as a side
                // effect. Two producers advancing one `Nes` gives double-speed
                // advancement, doubled audio pushes, and a rewind ring fed from
                // two threads. The watchdog branch below took the same guard for
                // the same reason; this one was missed.
                if !self.emu_thread_drives() {
                    self.pump_gamepad();
                    self.latch_input();
                    self.produce_fast_forward_frames();
                    self.post_produce_housekeeping();
                }
                if let Some(gfx) = self.gfx.as_ref() {
                    gfx.window.request_redraw();
                }
                event_loop.set_control_flow(ControlFlow::Poll);
                return;
            }

            // v2.8.0 Phase 2 — display-sync regime: frame production is
            // driven from `RedrawRequested` (one emulated frame per display
            // refresh, paced by Fifo backpressure). Here `about_to_wait`
            // only runs the OCCLUSION WATCHDOG: when redraws stop arriving
            // (minimized / fully occluded window on a frame-callback-
            // throttled compositor), produce due frames wall-clock so
            // emulation + audio keep running, and re-kick the redraw loop.
            // Netplay always takes the wall-clock path below (its session
            // needs the exact console rate + one-frame-per-pace).
            if self.active_pacing == ActivePacing::Display && !self.netplay.is_active() {
                let now = Instant::now();
                let stalled = self
                    .last_redraw
                    .is_none_or(|t| now.duration_since(t) > DISPLAY_SYNC_WATCHDOG);
                if stalled {
                    // v2.3.3 F7 — who produces depends on who owns production.
                    // With the emulation thread driving, producing here would
                    // run frames on the winit thread AS WELL, double-advancing
                    // the console; that thread has its own pacer and only
                    // needs the redraw loop restarted. Without it, the winit
                    // thread is the producer and must catch up itself, which
                    // is the original (previously unreachable) behaviour.
                    if !self.emu_thread_drives() {
                        self.pump_gamepad();
                        self.latch_input();
                        let next = self.emu.lock().next_frame_time.unwrap_or(now);
                        self.produce_due_frames(now, next);
                        self.post_produce_housekeeping();
                    }
                    if let Some(gfx) = self.gfx.as_ref() {
                        gfx.window.request_redraw();
                    }
                }
                // Wake again within the watchdog window even with no OS
                // events (the redraw loop itself normally generates them).
                event_loop.set_control_flow(ControlFlow::WaitUntil(now + DISPLAY_SYNC_WATCHDOG));
                return;
            }

            let next = self.emu.lock().next_frame_time.unwrap_or_else(Instant::now);

            // Block precisely to the target with sleep+spin so frame
            // production happens on an even cadence.
            if Instant::now() < next {
                Self::block_until_native(next);
            }

            // v2.8.0 Phase 2 — LATE input latch: poll devices AFTER the
            // pacer block, immediately before `run_frame` consumes them.
            // Latching before the block (the old order) aged inputs by up
            // to a full frame before emulation even saw them.
            self.pump_gamepad();
            self.latch_input();

            let now = Instant::now();
            // Netplay (like the wasm path, commit 7dc0331) must advance the
            // rollback session by AT MOST ONE frame per pace: the normal
            // `produce_due_frames` catch-up burst (up to MAX_CATCHUP_FRAMES) and
            // its snap-forward would step the session several frames at once or
            // jump the local frame counter, desyncing the peer — which is
            // exactly the native two-instance desync. Advance one frame and pace
            // to ~60 Hz (snap-forward WITHOUT a burst if behind); the session's
            // own stall / frame-advantage keeps the peers time-synced.
            if self.netplay.is_active() {
                let t0 = Instant::now();
                self.produce_one_frame();
                let mut guard = self.emu.lock();
                let emu = &mut *guard;
                emu.perf.record_produce_cost(t0.elapsed());
                emu.perf.record_produced(now);
                let stepped = next + emu.frame_duration;
                emu.next_frame_time = Some(if stepped <= now { now } else { stepped });
            } else {
                self.produce_due_frames(now, next);
            }

            self.post_produce_housekeeping();

            // Ask the OS to present the freshly produced frame; rendering
            // happens in `RedrawRequested` (decoupled from emu pacing).
            if let Some(gfx) = self.gfx.as_ref() {
                gfx.window.request_redraw();
            }

            // Stay in `Poll` so `about_to_wait` re-runs immediately and
            // `block_until_native` does the precise wait for the next
            // frame (no event-loop suspension; the spin owns the cadence).
            event_loop.set_control_flow(ControlFlow::Poll);
        }
    }

    /// v2.3.3 — arm the per-frame trace, if requested. Default off; see
    /// `perf_log::FRAME_TRACE_ENV`.
    ///
    /// Extracted from `on_gfx_ready` only to keep that function inside the line
    /// budget; it is called at the same point and does nothing else.
    #[cfg(not(target_arch = "wasm32"))]
    fn arm_frame_trace(&mut self) {
        if !crate::perf_log::frame_trace_requested() {
            return;
        }
        self.emu
            .lock()
            .perf
            .enable_trace(Instant::now(), Self::monotonic_now_ns());
        // Compositor-reported SCANOUT instants, the only measurement that
        // answers what the display actually showed — present-return timestamps
        // describe queue submission under triple-buffered Fifo.
        if let Some(clock) = self.presentation_clock.as_mut() {
            clock.enable_scanout_trace();
        }
        // Hand the logger the clock anchor BEFORE the trace file opens, so the
        // header can state whether the two halves are joinable.
        let anchor = self.emu.lock().perf.trace_origin_mono_ns();
        let clk = self
            .presentation_clock
            .as_ref()
            .and_then(crate::presentation_clock::PresentationClock::clock_id);
        self.perf_logger.set_trace_anchor(anchor, clk);
    }

    /// v2.3.3 — this thread's consumed CPU time in nanoseconds
    /// (`CLOCK_THREAD_CPUTIME_ID`), or `None` where unavailable.
    ///
    /// The instrument that separates WORK from DESCHEDULING. `rwork` is wall
    /// time, so a redraw that sat 27 ms off-CPU and one that computed for 27 ms
    /// are identical to it. Differencing this across the same span gives the CPU
    /// time actually consumed: wall much greater than CPU means the thread was
    /// descheduled, wall approximately equal to CPU means real computation.
    ///
    /// Thread-local by definition — this is the WINIT thread's reading, which is
    /// only meaningful because the span it brackets runs on that same thread.
    /// Delegates to [`crate::clock`] (one `clock_gettime` site).
    #[cfg(not(target_arch = "wasm32"))]
    fn thread_cpu_now_ns() -> Option<u64> {
        crate::clock::thread_cpu_now_ns()
    }

    /// v2.3.3 — `CLOCK_MONOTONIC` in nanoseconds, or `None` where unavailable.
    ///
    /// The anchor that lets the per-frame trace's produce/present rows be compared
    /// to its compositor `scanout` rows. Delegates to [`crate::clock`], which owns
    /// the single `clock_gettime` call site — F15 needed the same reading on the
    /// emulation thread, and duplicating it would have duplicated an `unsafe`
    /// block and its safety argument.
    #[cfg(not(target_arch = "wasm32"))]
    fn monotonic_now_ns() -> Option<u64> {
        crate::clock::monotonic_now_ns()
    }

    /// v2.3.3 F22/F23 — copy the run-ahead throttle's diagnostic state into the
    /// view.
    ///
    /// Extracted because the wiring outgrew `post_produce_housekeeping`'s line
    /// budget (103/100). Raising the limit would have been the easy fix and the
    /// wrong one: these seven fields are one coherent group — the throttle's
    /// state, its two transition counters, and what each arm saw when it last
    /// fired — and they belong together under a name rather than inline in a
    /// function that is about something else.
    #[cfg(not(target_arch = "wasm32"))]
    const fn fill_throttle_perf(view: &mut crate::perf::PerfView, emu: &crate::emu::EmuCore) {
        view.run_ahead_throttled = emu.runahead_throttled;
        view.runahead_toggles = emu.runahead_throttle_toggles;
        view.runahead_engages = emu.runahead_engages;
        view.runahead_releases = emu.runahead_releases;
        view.thr_engage_cost_ms = emu.thr_engage_cost_ms;
        view.thr_release_cost_ms = emu.thr_release_cost_ms;
        view.thr_release_pred_ms = emu.thr_release_pred_ms;
    }

    /// v2.3.3 — fill the [`crate::perf::PerfView`] fields that live on the
    /// WINIT thread rather than behind the emulator mutex.
    ///
    /// Both sources here are deliberately lock-free. The render series are
    /// `App`-local because the render loop runs on this thread; the display-tick
    /// counters are read straight off the control block's atomics. Routing
    /// either through `emu.lock()` would add an acquisition per produced frame
    /// to a purely diagnostic path — measurement perturbing the thing measured,
    /// which is the failure this whole investigation is chasing.
    #[cfg(not(target_arch = "wasm32"))]
    fn fill_winit_thread_perf(&self, perf_view: &mut crate::perf::PerfView) {
        let r = self.render_perf.stats();
        perf_view.render_ui = r.ui;
        perf_view.render_gpu = r.gpu;
        perf_view.render_total = r.total;
        perf_view.render_wait = r.wait;
        perf_view.render_work = r.work;
        perf_view.render_lock = r.lock;
        perf_view.render_cpu = r.cpu;
        perf_view.present_lat = r.present_lat;
        #[cfg(feature = "debug-hooks")]
        {
            perf_view.lock_gap_hits = r.lock_gap_hits;
            perf_view.lock_gap_obs = r.lock_gap_obs;
        }
        // F16 — how many frames the compositor composited but never scanned
        // out, cumulative. A rising count means THIS SURFACE IS NOT BEING SHOWN;
        // it is the signal that distinguishes that from "this compositor reports
        // no refresh", which no other metric separates.
        //
        // Deliberately not phrased as "why display-sync did not engage": discards
        // stop the MEASURED refresh from settling, but `resolve_pacing` prefers a
        // DECLARED refresh from `current_monitor()` when one exists, so pacing
        // only falls back when both are absent. `map_or(0, ...)` also yields 0
        // when there is no presentation clock at all, so zero means "nothing
        // discarded OR nothing to ask" — pair it with `refresh_source`.
        perf_view.present_discarded = self
            .presentation_clock
            .as_ref()
            .map_or(0, crate::presentation_clock::PresentationClock::discarded);
        // Only the `emu-thread` half is conditional here — the function itself
        // already carries the target gate.
        #[cfg(feature = "emu-thread")]
        if let Some(thread) = self.emu_thread.as_ref() {
            let (ok, timeout, dropped) = thread.control().tick_counts();
            perf_view.tick_ok = ok;
            perf_view.tick_timeout = timeout;
            perf_view.tick_dropped = dropped;
        }
    }

    /// v3.4.0 — whether this housekeeping pass builds the full
    /// [`crate::perf::PerfView`]: a panel that reads it is open, or the perf
    /// log is due a row. See the comment at the call in
    /// `post_produce_housekeeping`.
    fn perf_view_wanted(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        if self.perf_logger.row_due() {
            return true;
        }
        self.debugger
            .as_ref()
            .is_some_and(DebuggerOverlay::perf_view_wanted)
    }

    /// v2.8.0 Phase 3 — feed the run-ahead budget throttle, every produced
    /// frame. It reads the produce-cost median and count: from the full view
    /// when one was built, else from that one window alone (v3.4.0).
    #[cfg(not(target_arch = "wasm32"))]
    fn feed_runahead_throttle(
        emu: &mut crate::emu::EmuCore,
        view: Option<&crate::perf::PerfView>,
        run_ahead: u32,
    ) {
        let produce_cost = view.map_or_else(|| emu.perf.produce_cost_stats(), |v| v.produce_cost);
        emu.update_runahead_throttle(produce_cost.p50_ms, produce_cost.count, run_ahead);
    }

    /// The [`crate::perf::PerfView`] fields that live on `App` rather than
    /// behind the emulator lock: the pacing label, the audio servo, the present
    /// mode and GPU time, and the winit thread's render series. Called only
    /// when housekeeping builds the full view (v3.4.0).
    #[cfg(not(target_arch = "wasm32"))]
    fn fill_app_side_perf(&self, perf_view: &mut crate::perf::PerfView) {
        perf_view.pacing = self.pacing_label();
        // v1.5.0 H8 — the live audio DRC servo ratio + latency setpoint.
        if let Some(audio) = self.audio.as_ref() {
            perf_view.drc_ratio = audio.drc_ratio_now();
            perf_view.audio_latency_target_ms = audio.latency_target_ms();
        }
        if let Some(gfx) = self.gfx.as_ref() {
            perf_view.present_mode = format!("{:?}", gfx.effective_present_mode());
            perf_view.present_mode_fell_back = gfx.present_mode_fell_back();
            perf_view.gpu_ms = gfx.last_gpu_pass_ms();
        }
        self.fill_winit_thread_perf(perf_view);
    }

    /// v2.8.0 Phase 2 — per-produced-frame housekeeping shared by the
    /// wall-clock pacer (`pace_frames`) and the display-sync redraw path:
    /// FDS save flush + audio-health refresh + perf/fps/movie pushes into
    /// the debugger + the raw-cheat pull.
    /// v2.8.0 — reconcile the perf logger with the panel checkbox. v3.8.2: returns
    /// whether this turn writes a row (`PerfLogger::turn`), and is asked before anything
    /// is collected for one.
    #[cfg(not(target_arch = "wasm32"))]
    fn turn_perf_logger(&mut self) -> bool {
        let log_enabled = self
            .debugger
            .as_ref()
            .is_some_and(DebuggerOverlay::perf_logging_enabled);
        let log_ctx = self
            .perf_logger
            .wants_start(log_enabled, &self.rom_label)
            .then(|| self.perf_log_context());
        self.perf_logger
            .turn(log_enabled, &self.rom_label, || log_ctx.unwrap_or_default())
    }

    #[cfg(not(target_arch = "wasm32"))]
    // One per-frame pump, read top to bottom; v3.7.0's recorder status and
    // save request took it past the limit.
    #[allow(clippy::too_many_lines)]
    fn post_produce_housekeeping(&mut self) {
        // v2.3.0 "Datum II" — refresh detached tool windows once per produced
        // frame, but only those whose content actually changes: `Live` panels
        // every frame, `Throttled` panels at ~10 Hz, and static `OnInteraction`
        // panels not at all here (they repaint from egui's own repaint request on
        // interaction). Keeps a wall of detached panels cheap.
        //
        // This lives HERE rather than in `on_emu_frame` because that function is
        // compiled only under the `emu-thread` feature. The synchronous
        // production paths (`pace_frames`, the display-sync redraw) run this
        // function instead, so anchoring the tick to `on_emu_frame` froze every
        // detached window's `Live`/`Throttled` refresh in an `emu-thread`-off
        // build. `post_produce_housekeeping` is the one point both regimes share.
        self.detached.request_redraw_tick();

        // Persist cartridge saves; reopen a dead audio stream (DESK-04).
        self.per_frame_host_io();

        // Push the measured fps + movie status into the debugger so the
        // user can read them from the top toolbar. One scoped lock builds
        // the whole perf snapshot (the gfx fields are App-resident and are
        // filled in after the guard drops).
        //
        // v3.4.0 — the full snapshot is built only when something reads it:
        // the Performance or Latency panel is open, or the perf log is due to
        // write its once-a-second row. Building it copies and sorts every
        // 600-sample stats window, the emulator-side ones under this lock, and
        // a live profile measured that at 11.6% of the winit thread while the
        // log keeps one view a second and a closed panel keeps none. The
        // run-ahead throttle reads one window's median and is fed every frame
        // either way; the fps readout uses an unsorted mean.
        //
        // v3.8.2 — the log first: whether this turn writes a row is decided once.
        let row = self.turn_perf_logger();
        let logging = self.perf_logger.is_active();
        let want_view = self.perf_view_wanted();
        let (
            fps,
            movie_status,
            region,
            mut perf_view,
            trace_events,
            step_satisfied,
            step_still_pending,
        ) = {
            let mut guard = self.emu.lock();
            let emu = &mut *guard;
            // v3.8.2 — at every turn, whether or not a panel is open: this is also what
            // stops the race's measuring when the log has stopped.
            let race_perf = emu.race_perf_row(logging, row);
            // v2.8.0 Phase 0 — refresh the audio-queue health + snapshot
            // the perf view for the Performance panel.
            if let Some(audio) = self.audio.as_ref() {
                emu.perf.audio = crate::perf::AudioHealth {
                    queued_samples: audio.queue.len(),
                    sample_rate: audio.sample_rate,
                    underruns: audio.queue.underruns(),
                    overrun_dropped: audio.queue.overrun_dropped(),
                };
            }
            let mut view = if want_view {
                emu.perf.view()
            } else {
                crate::perf::PerfView::default()
            };
            view.target_ms = emu.frame_duration.as_secs_f32() * 1000.0;
            // v2.3.3 — drain the per-frame trace under the SAME lock that is
            // already held (an O(1) `Vec` swap), and write it to disk after the
            // guard drops. Doing the file I/O here would stall the producer and
            // corrupt the very intervals being traced.
            //
            // A SWAP with a buffer owned by `App`, not a take: the two `Vec`s
            // are recycled forever, so neither the recording side (which runs
            // under this lock) nor this drain ever allocates in steady state.
            // No-op when the trace is off.
            let mut trace_events = std::mem::take(&mut self.trace_scratch);
            emu.perf.swap_trace(&mut trace_events);

            // v2.3.3 F12 — the Watch-panel replay runs HERE, inside the lock
            // this path already holds, instead of taking its own on every
            // redraw. Once per produced frame is also the correct cadence: at
            // divisor 2 the old redraw-path call replayed each frame's logs
            // twice.
            #[cfg(feature = "scripting")]
            let script_logs = self.script.as_ref().map_or_default(Self::script_log_needs);
            #[cfg(not(feature = "scripting"))]
            let script_logs = crate::debugger::LogNeeds::default();
            let (step_satisfied, step_still_pending) =
                Self::pump_watchpoints_locked(self.debugger.as_mut(), emu, script_logs);
            // v2.8.0 Phase 3 — feed the run-ahead budget throttle. Keyed off
            // the median (steady-state) produce cost, not the p95 tail (which
            // on the emu thread is OS-deschedule noise, not run-ahead cost).
            Self::feed_runahead_throttle(
                emu,
                want_view.then_some(&view),
                self.config.input.run_ahead,
            );
            // v1.5.0 "Lens" Workstream H8 — surface the run-ahead + rewind
            // state the Performance panel/log previously omitted, captured
            // under the same lock as the perf view.
            view.run_ahead = crate::runahead::depth_here(self.config.input.run_ahead);
            Self::fill_throttle_perf(&mut view, emu);
            view.race = race_perf;
            view.rewind_enabled = self.config.rewind.enabled;
            view.rewind_frames = emu.nes.as_ref().map_or(0, rustynes_core::Nes::rewind_len);
            let region = region_and_ports(emu.nes.as_ref());
            (
                emu.current_fps(),
                emu.movie.status(),
                region,
                view,
                trace_events,
                step_satisfied,
                step_still_pending,
            )
        };
        // Outside the lock: pausing / panel / status need no core access.
        self.apply_watchpoint_step(step_satisfied, step_still_pending);
        // Written outside the lock — see the drain comment above. Empty (and
        // therefore a no-op) unless the trace is enabled.
        self.perf_logger.record_trace(&trace_events);
        // Hand the buffer back for reuse; `swap_trace` clears it on the way in,
        // so the allocation survives and nothing is retained between frames.
        self.trace_scratch = trace_events;
        let replay_info = self.build_replay_info(region);
        if want_view {
            self.fill_app_side_perf(&mut perf_view);
        }
        if row {
            (perf_view.race.ui, perf_view.race.panel_presents) = self.take_race_ui_cost();
        }
        // v2.8.0 — opt-in perf logging (the Perf panel "Logging" checkbox):
        // reconcile the logger with the checkbox, append the interval row,
        // and reflect the destination/error back into the panel. The row is
        // offered only when the view was built (v3.4.0); `sync` still runs
        // every frame so the checkbox starts and stops the log at once.
        if row {
            self.perf_logger.record(&perf_view);
        }
        let log_note = self.perf_logger.note();
        // v1.1.0 beta.1 (Workstream B) — push the held-button snapshot for the
        // input-display HUD (P1..P4; 4 players shown only with Four Score).
        let input_players = if self.config.input.four_score { 4 } else { 2 };
        let input_pads = [
            self.input.player1(),
            self.input.player2(),
            self.input.player3(),
            self.input.player4(),
        ];
        // v1.5.0 "Lens" Workstream A1 — build the live Input Miniatures snapshot
        // (standard pads + whatever non-standard device occupies port 2) from the
        // host-side input state. Frontend-only; no core touch. Native resolves the
        // expansion device; wasm pushes a pads-only snapshot (the expansion live
        // state is native-only).
        #[cfg(not(target_arch = "wasm32"))]
        let miniatures = self.input_miniatures_snapshot(input_pads, input_players, region.1);
        #[cfg(target_arch = "wasm32")]
        let miniatures = crate::debugger::MiniaturesSnapshot {
            pads: input_pads,
            players: input_players,
            expansion: crate::debugger::ExpansionMini::None,
            port: 1,
        };
        if let Some(debugger) = self.debugger.as_mut() {
            debugger.set_fps(fps);
            // v1.7.0 "Forge" beta.5 (#51) — the single consolidated "Input
            // Display" panel (standard pads + active expansion device).
            debugger.set_input_display(miniatures);
            debugger.set_movie_status(movie_status);
            debugger.set_replay_info(movie_status, replay_info);
            debugger.set_perf_log_note(log_note);
            if want_view {
                debugger.set_perf_view(perf_view);
            }
            // v1.7.0 — pull the live enabled raw-cheat list edited in the
            // cheat panel so the next produce iteration pokes the current
            // set (mirrors the fps / movie-status pull pattern).
            let raw_cheats = debugger.enabled_raw_cheats();
            // v1.7.0 "Forge" Workstream A1 — harvest the one-shot debugger
            // writeback edits (tile/CHR, palette, nametable, OAM, hex) queued
            // by the editing panels. They land in the SAME gated post-frame
            // poke stage as the raw cheats, under the SAME `emu.write` gate.
            let debug_pokes = debugger.take_debug_pokes();
            // v3.7.0 (`T-HACK-BPS-RECORDER`) — "Save patch..." from the memory
            // panel: the recorder is cloned under the brief lock below and the
            // files are written after it drops, never inside the egui closure.
            let save_patch = debugger.take_save_patch_request();
            // v3.7.0 — ROM writes are refused while a TAStudio session is open.
            let tas_active = debugger.tas_active();
            // Republish the combined write gate (netplay / RA-hardcore / TAS
            // replay or record) computed from the EXACT same condition
            // `emu.write` uses, so the produce path drops the edits when
            // locked (locked = no-op = byte-identical).
            let netplay_locked = self.netplay_is_active() || self.ra_hardcore_blocks();
            let mut guard = self.emu.lock();
            let movie_locked = guard.movie.is_playing() || guard.movie.is_recording();
            let locked = netplay_locked || movie_locked;
            guard.writes_locked = locked;
            guard.tas_session_active = tas_active;
            let patch_to_save = save_patch
                .then(|| guard.rom_patch.clone())
                .flatten()
                .map(|rec| (rec, raw_cheats.clone()));
            guard.raw_cheats = raw_cheats;
            guard.debug_pokes.extend(debug_pokes);
            let patch_info = crate::debugger::RomPatchInfo {
                recording: guard.rom_patch.is_some(),
                writes: guard.rom_writes,
                last: guard.rom_write_status.clone(),
            };
            drop(guard);
            if let Some(d) = self.debugger.as_mut() {
                d.set_rom_patch_info(patch_info);
            }
            self.publish_debugger_write_gate(locked);
            if let Some((rec, pins)) = patch_to_save {
                self.save_live_patch(&rec, &pins);
            }
        }
    }

    /// v3.7.0 (`T-HACK-BPS-RECORDER`) — ask where to save the live-patch
    /// recorder's BPS patch and write it (and its RAM-pin sidecar when `pins`
    /// are enabled) with `patch_recorder::write_patch_files`, reporting the
    /// outcome on the status bar. Runs with no emu lock held.
    #[cfg(not(target_arch = "wasm32"))]
    fn save_live_patch(
        &mut self,
        rec: &crate::patch_recorder::PatchRecorder,
        pins: &[crate::cheats::RawCheat],
    ) {
        let stem = std::path::Path::new(&self.rom_label)
            .file_stem()
            .map_or_else(|| "patch".to_string(), |s| s.to_string_lossy().into_owned());
        let Some(path) = crate::dialogs::FileDialog::new()
            .add_filter("BPS patch", &["bps"])
            .set_file_name(format!("{stem}.bps"))
            .save_file()
        else {
            return;
        };
        let msg = match crate::patch_recorder::write_patch_files(rec, pins, &path) {
            Ok(written) => StatusMessage::info(format!(
                "Saved {}",
                written
                    .iter()
                    .map(|p| p.display().to_string())
                    .collect::<Vec<_>>()
                    .join(" + ")
            )),
            Err(e) => StatusMessage::error(format!("Save patch failed: {e}")),
        };
        self.ui.set_status(msg);
    }

    /// v2.3.6 — mirror the combined write gate onto the debugger overlay.
    ///
    /// The RAM Atlas needs the same predicate `emu.write` uses: it advances the
    /// live `Nes` and pokes work RAM, so under netplay or a TAS record/replay it
    /// would diverge a timeline other peers are lockstepped to, and under
    /// RA-hardcore it is precisely the write the mode exists to forbid. Passed the
    /// already-computed value rather than re-deriving it, so the two consumers
    /// cannot drift apart. (PR #392 review.)
    #[cfg(not(target_arch = "wasm32"))]
    const fn publish_debugger_write_gate(&mut self, locked: bool) {
        if let Some(d) = self.debugger.as_mut() {
            d.set_writes_locked(locked);
        }
    }

    /// v2.8.0 — the static run context written into a perf-log header: the
    /// game identity plus every configuration axis that shapes the numbers
    /// in the rows (pacing, present mode, audio, run-ahead, rewind,
    /// display, build). Built once per log-file start, not per frame.
    #[cfg(not(target_arch = "wasm32"))]
    fn perf_log_context(&self) -> crate::perf_log::PerfLogContext {
        // One short lock pulls the emu-side facts; the string building below
        // runs with the guard dropped.
        let (target_ms, runahead_throttled, rom_sha256) = {
            let emu = self.emu.lock();
            (
                emu.frame_duration.as_secs_f32() * 1000.0,
                emu.runahead_throttled,
                emu.nes
                    .as_ref()
                    .map(|n| crate::save_state::hex_sha256(n.rom_sha256())),
            )
        };
        let monitor_hz = self
            .gfx
            .as_ref()
            .and_then(|g| g.window.current_monitor())
            .and_then(|m| m.refresh_rate_millihertz())
            .map_or_else(
                || "unknown".to_string(),
                |mhz| format!("{:.3}", f64::from(mhz) / 1000.0),
            );
        let mut settings: Vec<(&'static str, String)> = vec![
            ("version", env!("CARGO_PKG_VERSION").to_string()),
            (
                "build",
                if cfg!(debug_assertions) {
                    "debug".to_string()
                } else {
                    "release".to_string()
                },
            ),
            (
                "os",
                format!("{} {}", std::env::consts::OS, std::env::consts::ARCH),
            ),
            ("target_ms", format!("{target_ms:.3}")),
            ("monitor_refresh_hz", monitor_hz),
            // v2.3.3 — what the calibration actually found, and the divisor it
            // led to. Without these a capture cannot distinguish "the
            // compositor reported nothing and we measured 119.99 Hz" from
            // "the compositor reported nothing and we gave up", which are very
            // different runs that otherwise look identical in the log.
            (
                "measured_refresh_hz",
                self.dsync
                    .measured_hz
                    .map_or_else(|| "none".to_string(), |hz| format!("{hz:.3}")),
            ),
            // v2.3.3 — `declared` (the windowing API answered), `presentation`
            // (the Wayland compositor reported it) or `none`. Two captures with
            // the same `measured_refresh_hz` but different sources are not the
            // same experiment, and the previous header could not tell them
            // apart.
            ("refresh_source", self.refresh_source.to_string()),
            ("display_divisor", self.dsync.divisor.to_string()),
            ("pacing_mode", self.config.graphics.pacing_mode.clone()),
            ("pacing_active", self.pacing_label()),
            (
                "present_mode_pref",
                self.config.graphics.present_mode.clone(),
            ),
            (
                "max_frame_latency",
                self.config.graphics.max_frame_latency.to_string(),
            ),
            ("ntsc_filter", self.config.graphics.ntsc_filter.clone()),
            (
                "audio_sample_rate_pref",
                self.config.audio.sample_rate.to_string(),
            ),
            (
                "audio_sample_rate",
                self.audio
                    .as_ref()
                    .map_or_else(|| "none".to_string(), |a| a.sample_rate.to_string()),
            ),
            ("audio_latency_ms", self.config.audio.latency_ms.to_string()),
            ("audio_drc", self.config.audio.drc.to_string()),
            ("run_ahead", self.config.input.run_ahead.to_string()),
            ("run_ahead_throttled", runahead_throttled.to_string()),
            ("rewind_enabled", self.config.rewind.enabled.to_string()),
        ];
        if let Some(gfx) = self.gfx.as_ref() {
            settings.push((
                "present_mode_effective",
                format!("{:?}", gfx.effective_present_mode()),
            ));
        }
        crate::perf_log::PerfLogContext {
            rom_label: self.rom_label.clone(),
            rom_sha256,
            settings,
        }
    }

    /// v2.8.0 Phase 2 — resolve the pacing regime from `[graphics]
    /// pacing_mode` × the monitor's declared refresh × the ROM's nominal
    /// rate, and apply the matching present mode to the surface.
    ///
    /// - `display` engages only when the refresh is within
    ///   [`DISPLAY_SYNC_MAX_SKEW`] of the console rate — one frame per
    ///   refresh at 144 Hz would run the game 2.4× fast, so an out-of-band
    ///   request falls back to `wallclock` with a warning.
    /// - The sticky [`Self::display_fallback`] (sustained missed presents)
    ///   also forces `wallclock` until the user re-applies the setting.
    /// - Netplay is handled at use sites (it always paces wall-clock).
    #[cfg(not(target_arch = "wasm32"))]
    fn resolve_pacing(&mut self) {
        let mode = self.config.graphics.pacing_mode.to_ascii_lowercase();
        let nominal_hz = 1.0 / self.emu.lock().frame_duration.as_secs_f64();
        // v2.3.3 — a DECLARED refresh always wins: it is exact. The fallback
        // exists for the (common) case where the compositor advertises no
        // output global at all, which is precisely when `current_monitor()`
        // yields `None` — see [`crate::wayland_presentation`] for why that is
        // the compositor's own report and not a measurement.
        let declared_hz = self
            .gfx
            .as_ref()
            .and_then(|g| g.window.current_monitor())
            .and_then(|m| m.refresh_rate_millihertz())
            .map(|mhz| f64::from(mhz) / 1000.0);
        let refresh_hz = declared_hz.or(self.dsync.measured_hz);
        self.refresh_source = refresh_source_label(declared_hz, self.dsync.measured_hz);

        // v2.3.3 — display-sync is no longer restricted to one emulated frame
        // per refresh. `best_divisor` finds the integer N with refresh/N
        // closest to the console rate, so a 120 Hz panel locks at N = 2
        // instead of being rejected outright (which is what sent every
        // high-refresh host to the free-running wall-clock pacer, and is the
        // root cause investigated in docs/performance.md v2.3.3 F1). A panel
        // with no integer relationship — 144 Hz, 75 Hz — still yields `None`
        // and still falls back, which remains the correct answer for it.
        let divisor = refresh_hz.and_then(|hz| {
            crate::refresh_probe::best_divisor(hz, nominal_hz, DISPLAY_SYNC_MAX_SKEW)
        });
        let within_skew = divisor.is_some();

        // v1.0.0 — at a non-100% emulation speed the target rate is no longer
        // an integer multiple of the display refresh, so display-sync (one
        // emulated frame per refresh) cannot represent it. Force the
        // wall-clock pacer for the duration; speed 1.0 restores the configured
        // regime. (Same idea as the sustained-miss display-sync fallback.)
        #[allow(clippy::float_cmp)] // 1.0 is the exact preset value.
        let speed_locks_wallclock = self.emu.lock().speed != 1.0;

        let want = if speed_locks_wallclock {
            ActivePacing::Wallclock
        } else {
            match mode.as_str() {
                "display" => {
                    if within_skew && !self.display_fallback {
                        ActivePacing::Display
                    } else {
                        if !within_skew {
                            eprintln!(
                                // The tolerance is formatted from the constant the
                                // gate actually uses, so tuning `DISPLAY_SYNC_MAX_SKEW`
                                // cannot leave this diagnostic quoting a stale figure —
                                // it is the only signal a user gets about why
                                // display-sync refused to engage.
                                "rustynes: pacing_mode=display requested but no integer \
                                 number of refreshes ({}) matches the console rate \
                                 ({nominal_hz:.4} Hz) within {:.1}% — using wallclock pacing.",
                                refresh_hz.map_or_else(
                                    || "refresh unknown".to_string(),
                                    |hz| format!("{hz:.3} Hz")
                                ),
                                DISPLAY_SYNC_MAX_SKEW * 100.0
                            );
                        }
                        ActivePacing::Wallclock
                    }
                }
                // v2.3.3 — honour the sticky fallback here as well: VRR can
                // now set it (see `display_sync_after_present`), and a regime
                // that just proved it cannot hold cadence must not be
                // re-entered on the next resolve.
                "vrr" => {
                    if self.display_fallback {
                        ActivePacing::Wallclock
                    } else {
                        ActivePacing::Vrr
                    }
                }
                "wallclock" => ActivePacing::Wallclock,
                // "auto" (and anything unrecognized): display-sync when the
                // panel matches the console rate, else the wall-clock pacer.
                _ => {
                    if within_skew && !self.display_fallback {
                        ActivePacing::Display
                    } else {
                        ActivePacing::Wallclock
                    }
                }
            }
        };

        self.active_pacing = want;
        // Only meaningful under Display; kept at 1 elsewhere so a stale
        // divisor can never gate the wall-clock or VRR produce paths.
        self.dsync.divisor = if want == ActivePacing::Display {
            divisor.unwrap_or(1)
        } else {
            1
        };
        self.dsync.refreshes_since_produce = 0;
        // Cache the schedule inputs for the lock-free due check, and restart
        // the schedule so a regime change never inherits a stale deadline.
        self.dsync.period = self.emu.lock().effective_frame_duration();
        self.dsync.next_frame = None;
        self.last_redraw = None;
        self.presents_since_check = 0;
        self.dsync.presents_since_resolve = 0;
        // v2.8.0 Phase 5 increment 3 — publish the regime + per-region frame
        // duration to the emulation thread so its pacer matches.
        #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
        self.publish_emu_thread_regime();
        if let Some(gfx) = self.gfx.as_mut() {
            match want {
                // Display-sync + VRR both ride Fifo (always supported):
                // display-sync uses it as the clock; VRR presents at the
                // console rate and the variable-refresh display follows.
                ActivePacing::Display | ActivePacing::Vrr => {
                    let _ = gfx.set_present_mode(wgpu::PresentMode::Fifo);
                }
                // Wallclock restores the configured preference (Mailbox
                // default) so the pacer is the single timing authority.
                ActivePacing::Wallclock => {
                    gfx.apply_present_mode_pref(&self.config.graphics.present_mode);
                }
            }
        }
        eprintln!(
            "rustynes: pacing = {} (config \"{}\", console {nominal_hz:.4} Hz, refresh {})",
            self.pacing_label(),
            self.config.graphics.pacing_mode,
            refresh_hz.map_or_else(
                || "unknown".to_string(),
                |hz| format!(
                    "{hz:.3} Hz{}",
                    if declared_hz.is_some() {
                        " (declared)"
                    } else {
                        " (measured)"
                    }
                )
            ),
        );
    }

    /// v2.8.0 Phase 2 — the display-sync produce step, run at the top of
    /// `RedrawRequested`: exactly ONE emulated frame per redraw, before the
    /// present. Fifo backpressure paces the loop at the display refresh
    /// (within 0.5% of the console rate by the skew gate); input is latched
    /// here — the latest possible point before `run_frame`. No-op outside
    /// the display regime (and during netplay, which paces wall-clock).
    #[cfg(not(target_arch = "wasm32"))]
    fn display_sync_produce(&mut self, lock_wait: &mut Duration) {
        // v2.8.0 Phase 5 increment 3 — when the emulation thread drives, it
        // produces the display-regime frame on the present tick
        // (`display_sync_after_present` notifies it); the winit thread only
        // presents. Stand down.
        if self.emu_thread_drives() {
            return;
        }
        if self.active_pacing != ActivePacing::Display
            || self.netplay.is_active()
            || self.ui.paused
            || !self.emu.lock_timed(lock_wait).is_loaded()
        {
            return;
        }
        self.last_redraw = Some(Instant::now());
        // v2.3.3 — with a divisor > 1 this redraw may be one of the N-1
        // refreshes that only re-present the current frame. Counting here (and
        // in `display_sync_after_present` for the threaded path) is what turns
        // "one frame per refresh" into "one frame per N refreshes", so a
        // 120 Hz panel runs 60 Hz content at the right speed instead of double.
        if !self.display_produce_due() {
            return;
        }
        self.pump_gamepad();
        self.latch_input();
        let t0 = Instant::now();
        self.produce_one_frame();
        {
            let mut guard = self.emu.lock_timed(lock_wait);
            let emu = &mut *guard;
            emu.perf.record_produce_cost(t0.elapsed());
            emu.perf.record_produced(Instant::now());
            // Keep the watchdog base fresh so an occlusion stall resumes
            // from "now", not from minutes ago.
            emu.next_frame_time = Some(Instant::now() + emu.frame_duration);
        }
        self.post_produce_housekeeping();
    }

    /// v2.8.0 Phase 2 — display-sync self-drive + health check, run after a
    /// successful present: re-arm the next redraw (Fifo backpressure makes
    /// the loop run at exactly the display refresh) and, every 60 presents,
    /// verify the cadence is actually being held — sustained misses (p95 of
    /// presented intervals > 1.5× the frame target) fall back to the
    /// wall-clock pacer, sticky for the session.
    #[cfg(not(target_arch = "wasm32"))]
    fn display_sync_after_present(&mut self) {
        // v2.3.3 — VRR rides this path too, purely for the sustained-miss
        // health check below. Measured on a NON-variable-refresh display,
        // `pacing_mode = "vrr"` collapsed to 49.74 ms presented (~20 fps) with
        // 1170 dropped frames in 40 s and never recovered, because it had no
        // fallback of the kind display-sync carries. It does now.
        if !matches!(
            self.active_pacing,
            ActivePacing::Display | ActivePacing::Vrr
        ) || self.netplay.is_active()
        {
            return;
        }
        let is_display = self.active_pacing == ActivePacing::Display;
        // v2.8.0 Phase 5 increment 3 — in threaded display mode the present
        // is the clock: ping the emulation thread to produce the next frame.
        // (When the thread is off, the winit thread produces it in
        // `display_sync_produce` on the redraw this re-arms.)
        // v2.3.3 — tick the divisor first: on a 120 Hz panel only every
        // second present asks the emulation thread for a frame. The redraw is
        // re-armed unconditionally below, because Fifo needs a continuous
        // request stream to keep clocking even on the refreshes that produce
        // nothing.
        if is_display {
            // v2.3.3 (PR #357 review) — `display_produce_due` is a STATEFUL
            // mutator: it advances `dsync.next_frame` and resets
            // `refreshes_since_produce`. Exactly ONE path per redraw may call
            // it, and which one owns it is precisely `emu_thread_drives()` —
            // the same predicate `display_sync_produce` stands down on.
            //
            // When the thread does not drive, `display_sync_produce` already
            // ticked the divisor for this redraw and produced the frame. A
            // second call here consumed a frame slot while producing nothing:
            // at divisor 2 the discarded call sees the count the produce path
            // just reset, increments it, and on the following refresh finds
            // `too_early` cleared and returns `true` — advancing the schedule
            // by a full period with no frame behind it. The wall clock is the
            // RATE authority, so it then runs ahead of frame production and
            // the console runs SLOW, on exactly the high-refresh panel this
            // regime exists to serve. Divisor 1 escaped only because the
            // `overdue` guard papered over the oscillating count.
            if self.emu_thread_drives() {
                #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
                if self.display_produce_due()
                    && let Some(thread) = self.emu_thread.as_ref()
                {
                    thread.notify_present();
                }
            }
            // Re-armed unconditionally: Fifo needs a continuous request stream
            // to keep clocking, including on the refreshes that produce
            // nothing.
            if let Some(gfx) = self.gfx.as_ref() {
                gfx.window.request_redraw();
            }
        }
        self.presents_since_check += 1;
        self.dsync.presents_since_resolve = self.dsync.presents_since_resolve.saturating_add(1);
        // v2.3.3 — do not judge the regime during the startup transient.
        // Window mapping, shader compilation and the GPU's own clock ramp (a
        // measured ~7 s at P8 before it reaches P0) all produce present
        // hiccups that have nothing to do with whether the regime can hold
        // cadence. The old check ran from 2 s in and was sticky for the
        // session, so one startup stall permanently downgraded the run — seen
        // once in three captures, costing 77 dropped frames against 0.
        if self.presents_since_check >= 60
            && self.dsync.presents_since_resolve >= HEALTH_CHECK_GRACE
        {
            self.presents_since_check = 0;
            let (presented, produced, target) = {
                let emu = self.emu.lock();
                let v = emu.perf.view();
                (
                    v.presented,
                    v.produced,
                    emu.frame_duration.as_secs_f32() * 1000.0,
                )
            };
            // v2.3.3 — WHAT this check measures, and why it changed twice.
            //
            // It used to trip on presented-interval p95 in every regime. That
            // is a proxy, and on a real workload it fired while display-sync
            // was *winning*: measured on Super Mario Bros at run_ahead = 1,
            // display-sync dropped 6-15 frames per 45 s and the wall-clock
            // pacer it fell back to dropped 61-147. The threshold sat right on
            // the boundary (p95 25.3-25.4 ms against a 24.96 ms limit), so
            // whether a session got the good regime came down to run-to-run
            // variance — and the fallback is sticky, so one unlucky sample
            // downgraded the whole session to the worse behaviour.
            //
            // Present jitter is the wrong instrument for display-sync, for the
            // same reason the p99 and cost_p95 gates were wrong: it reports the
            // host's compositor rather than whether the regime is working. Under
            // display-sync every produced frame is presented, so irregular
            // presents cost some evenness but never the console's speed —
            // `display_produce_due` keeps the wall clock as the rate authority.
            // What would actually be a failure is the console running at the
            // wrong rate, so that is what is tested.
            //
            // VRR is the opposite case and keeps the present-based test: there
            // the emulator produces correctly at the console rate while the
            // display shows something else entirely (measured at 49.74 ms
            // presented, ~20 fps, with the produced rate a healthy 16.64 ms),
            // so only the present series can see that failure.
            let unhealthy = if is_display {
                let rate_skew = if produced.mean_ms > 0.0 {
                    ((produced.mean_ms - target) / target).abs()
                } else {
                    0.0
                };
                produced.count >= 240 && rate_skew > DISPLAY_SYNC_RATE_FALLBACK
            } else {
                presented.count >= 240 && presented.p95_ms > target * 1.5
            };
            let stats = presented;
            if unhealthy {
                self.display_fallback = true;
                if is_display {
                    eprintln!(
                        "rustynes: display-sync is not holding console rate \
                         (produced {:.2} ms vs {:.2} ms target) — falling back to \
                         wallclock pacing for this session.",
                        produced.mean_ms, target
                    );
                } else {
                    eprintln!(
                        "rustynes: vrr is missing presents (p95 {:.2} ms vs \
                         {:.2} ms target) — falling back to wallclock pacing for \
                         this session.",
                        stats.p95_ms, target
                    );
                }
                self.resolve_pacing();
            }
        }
    }

    /// v2.8.0 Phase 3 — one-time backfill of the presented framebuffer when
    /// a redraw arrives before the first produce (associated fn so the
    /// caller's disjoint `nes` borrow stays simple).
    fn backfill_present_fb(present_fb: &mut Vec<u8>, nes: &Nes) {
        if present_fb.is_empty() {
            present_fb.extend_from_slice(nes.framebuffer());
        }
    }

    /// Fill the present staging with a BLACK NES frame: a zeroed
    /// `NES_W*NES_H*4` RGBA image and, when `want_index` (the true composite
    /// `NES_NTSC` filter, or a shader pass that samples the index texture), a
    /// full `NES_W*NES_H` palette-index frame of colour `$0F` (black, no
    /// emphasis).
    ///
    /// The index half matters because `Gfx` skips the index upload on a length
    /// mismatch and keeps the texture's previous contents. Until v3.0.1 the
    /// no-ROM paths refilled only the RGBA half and `close_rom` cleared the
    /// index half to empty, so with the Bisqwit filter on, the last game frame
    /// stayed on screen after the ROM was closed instead of black.
    fn blank_present_staging(rgba: &mut Vec<u8>, index: &mut Vec<u16>, want_index: bool) {
        rgba.clear();
        rgba.resize((NES_W * NES_H * 4) as usize, 0);
        if want_index {
            index.clear();
            index.resize((NES_W * NES_H) as usize, 0x0F);
        }
    }

    /// v1.1.0 beta.1 (T-110-A1) — select the gfx NTSC post-pass to match the
    /// `[graphics] ntsc_filter` mode, keeping the two NTSC filters mutually
    /// exclusive: `"composite-rt"` = the true composite Bisqwit filter,
    /// `"off"` = neither, any other non-`"off"` value = the simplified blur.
    fn apply_ntsc_mode(gfx: &mut Gfx, graphics: &crate::config::GraphicsConfig) {
        match graphics.ntsc_filter.as_str() {
            "off" => {
                gfx.disable_ntsc();
                gfx.disable_ntsc_bisqwit();
            }
            "composite-rt" => {
                gfx.disable_ntsc();
                gfx.enable_ntsc_bisqwit();
                // v1.2.0 C1 — seed the live picture knobs on enable (default 0 =
                // byte-identical to the pre-C1 decode).
                gfx.set_ntsc_bisqwit_knobs(Self::ntsc_knobs_from(graphics));
            }
            _ => {
                gfx.disable_ntsc_bisqwit();
                gfx.enable_ntsc();
            }
        }
    }

    /// v1.2.0 C1 — build the live Bisqwit NTSC picture knobs from the graphics
    /// config. Defaults (all 0) decode byte-identically to the pre-C1 filter.
    const fn ntsc_knobs_from(
        graphics: &crate::config::GraphicsConfig,
    ) -> crate::ntsc_bisqwit::NtscKnobs {
        crate::ntsc_bisqwit::NtscKnobs {
            contrast: graphics.ntsc_contrast,
            saturation: graphics.ntsc_saturation,
            brightness: graphics.ntsc_brightness,
            hue: graphics.ntsc_hue,
        }
    }

    /// v2.3.3 — decide whether THIS refresh is the one that should produce an
    /// emulated frame.
    ///
    /// # The display governs phase; the wall clock governs rate
    ///
    /// The obvious implementation — produce on every `N`th refresh — was
    /// measured and rejected. It makes the console's speed a function of the
    /// *render loop's* reliability: on the reporting host presents landed at
    /// 116-119 Hz rather than the panel's 119.991, and since production was
    /// tied 1:2 to presents the console inherited the shortfall exactly
    /// (`produced/presented` measured 1.996). The result was a console running
    /// 1.4-3.4% slow with audio underruns — well outside the 0.5% skew band
    /// this regime promises, and *invisible* to the existing health check,
    /// which validates presented jitter but never rate.
    ///
    /// So the wall-clock schedule stays the rate authority (exactly
    /// `effective_frame_duration` per frame, accumulated rather than rebased,
    /// so there is no drift), and the display only decides *when* within that
    /// schedule a frame is produced. A refresh that arrives slightly before
    /// the frame is due still produces it — being half a FRAME PERIOD early
    /// beats being most of a frame late, which is what re-introduces the beat
    /// this whole regime exists to remove. (The window is half the console
    /// frame period, `period / 2`, not half a display refresh: a `slack` field
    /// documented as the latter was cached but never read, and was deleted in
    /// the PR #357 review rather than left to contradict the code.)
    ///
    /// A missed present therefore no longer slows the console: the next
    /// refresh simply finds the frame overdue and produces it.
    #[cfg(not(target_arch = "wasm32"))]
    fn display_produce_due(&mut self) -> bool {
        let now = Instant::now();
        let period = self.dsync.period;
        let Some(next) = self.dsync.next_frame else {
            // First refresh after engaging / a ROM load: start the schedule
            // here and produce immediately.
            self.dsync.next_frame = Some(now + period);
            self.dsync.refreshes_since_produce = 0;
            return true;
        };
        // v2.3.3 F6 — the PHASE source is a refresh COUNT, not a wall-clock
        // comparison. Deciding `now + tolerance >= next` afresh on every refresh
        // put the decision boundary half a refresh from the refresh grid, so
        // ordinary jitter in when `RedrawRequested` fires flipped it between
        // "this refresh" and "the next one" — producing alternating ~8 ms and
        // ~25 ms intervals against a perfect 16.64 ms mean. That measured as a
        // `produced` p95 of 27-33 ms on every ROM (twice the frame period, and
        // worse than the wall-clock pacer it replaced), and content advancing
        // 8 ms then 25 ms is a visible back-and-forth shudder in a scrolling
        // game. Counting refreshes makes the common case exact and immune to
        // that jitter.
        let due_by_count = self.dsync.refreshes_since_produce + 1 >= self.dsync.divisor;
        // The wall clock stays the RATE authority, now as two guards rather
        // than as the trigger. Without the first, a refresh grid that is
        // slightly faster than the console rate runs the console fast — which
        // is exactly what `run_ahead = 0` measured at +0.22/+0.34/+0.60% in an
        // order-controlled A/B/A. Without the second, a render loop that drops
        // refreshes slows the console, which is the 1.4-3.4% error described
        // above and the reason plain "every Nth refresh" was rejected.
        let too_early = now + period / 2 < next;
        let overdue = now >= next;
        if !((due_by_count && !too_early) || overdue) {
            self.dsync.refreshes_since_produce += 1;
            return false;
        }
        // Accumulate, never rebase — rebasing to `now` every frame would
        // quantise the console rate to the refresh rate, which is the 1.4-3.4%
        // speed error this function exists to avoid.
        let mut target = next + period;
        // Past MAX_DISPLAY_CATCHUP the schedule is stale (occlusion, pause,
        // hibernate) rather than late, so snap rather than sprint.
        if target + period * MAX_DISPLAY_CATCHUP < now {
            target = now + period;
        }
        self.dsync.next_frame = Some(target);
        self.dsync.refreshes_since_produce = 0;
        true
    }

    /// Human-readable active-pacing label for the Performance panel.
    #[cfg(not(target_arch = "wasm32"))]
    fn pacing_label(&self) -> String {
        let base = match self.active_pacing {
            ActivePacing::Wallclock => "wallclock".to_string(),
            // v2.3.3 — surface the divisor: "display-sync /2" is the
            // difference between a 120 Hz panel locked correctly and one
            // running the console at double speed, and the panel should not
            // make the reader guess which happened.
            ActivePacing::Display if self.dsync.divisor > 1 => {
                format!("display-sync /{}", self.dsync.divisor)
            }
            ActivePacing::Display => "display-sync".to_string(),
            ActivePacing::Vrr => "vrr".to_string(),
        };
        if self.display_fallback && self.active_pacing == ActivePacing::Wallclock {
            format!("{base} (display-sync fell back)")
        } else {
            base
        }
    }

    /// Produce the elapsed frame slots (see
    /// [`crate::emu::EmuCore::produce_due_frames`]) and apply the surfaced
    /// UI side effects.
    fn produce_due_frames(&mut self, now: Instant, next: Instant) {
        let inputs = self.frame_inputs();
        // Scope the sink borrows of `self.audio` / `self.ra` so they end
        // before `apply_produce_fx` re-borrows `self`.
        let fx = {
            #[cfg(not(target_arch = "wasm32"))]
            let mut sinks = Self::sync_sinks(
                &mut self.audio,
                #[cfg(feature = "retroachievements")]
                &mut self.ra,
            );
            #[cfg(target_arch = "wasm32")]
            let mut sinks = crate::emu::FrameSinks {
                _marker: core::marker::PhantomData,
            };
            self.emu
                .lock()
                .produce_due_frames(now, next, &inputs, &mut sinks)
        };
        self.apply_produce_fx(fx);
        #[cfg(not(target_arch = "wasm32"))]
        self.drain_mouse_motion();
    }

    /// Maximum frames to produce per pace iteration while fast-forwarding, so
    /// a held fast-forward key can never wedge the UI (the event loop still
    /// services input/resize/redraw between iterations).
    const FAST_FORWARD_MAX_FRAMES: u32 = 8;

    /// Produce up to [`Self::FAST_FORWARD_MAX_FRAMES`] frames back-to-back,
    /// UNTHROTTLED, with audio MUTED on the native lock-free ring (a `None`
    /// audio sink), so the producer can run ahead without overrunning the ring
    /// (the cpal callback plays its underrun-silence). Rebases the pacer to
    /// `now` after the burst so releasing fast-forward doesn't catch-up burst.
    /// The synchronous-native + wasm fast-forward drive. (On wasm the audio
    /// ring is a thread-local `AudioWorklet` ring that drops overruns, so the
    /// produced samples are simply discarded by the ring under fast-forward.)
    fn produce_fast_forward_frames(&mut self) {
        for _ in 0..Self::FAST_FORWARD_MAX_FRAMES {
            let t0 = Instant::now();
            // Each frame, for a frame can end in a login that starts hardcore.
            let inputs = self.frame_inputs();
            let fx = {
                // Mute audio: pass `None` so the produce path pushes no
                // samples into the ring (native). RA still drives.
                #[cfg(not(target_arch = "wasm32"))]
                let mut sinks = crate::emu::FrameSinks {
                    audio: None,
                    #[cfg(feature = "retroachievements")]
                    ra: self.ra.as_mut(),
                };
                #[cfg(target_arch = "wasm32")]
                let mut sinks = crate::emu::FrameSinks {
                    _marker: core::marker::PhantomData,
                };
                self.emu.lock().produce_one_frame(&inputs, &mut sinks)
            };
            // v3.8.2 (S4.1) — the rest of the burst would run past a stop.
            let stopped = fx.break_stop().is_some();
            self.apply_produce_fx(fx);
            // The mouse has moved in this frame, and not again in the next one.
            #[cfg(not(target_arch = "wasm32"))]
            if self.mouse_delta() != (0, 0) {
                self.drain_mouse_motion();
                self.latch_input();
            }
            let mut guard = self.emu.lock();
            let emu = &mut *guard;
            emu.perf.record_produce_cost(t0.elapsed());
            emu.perf.record_produced(Instant::now());
            if stopped {
                break;
            }
        }
        // Rebase so leaving fast-forward resumes paced play from "now".
        self.emu.lock().next_frame_time = Some(Instant::now());
    }

    /// v2.8.0 Phase 6 — whether the wasm rAF cadence matches the console rate
    /// closely enough to engage one-frame-per-rAF display-sync. `true` when
    /// the measured presented (rAF) interval is within 3% of the console
    /// frame period — i.e. a ~60 Hz panel showing 60.0988 Hz content (the
    /// audio DRC absorbs the sub-percent difference). On 120/144 Hz panels the
    /// cadence is far off, so the wall-clock-delta catch-up stays. The looser
    /// 3% gate (vs native's 0.5%) reflects the browser rAF's coarser timing.
    #[cfg(target_arch = "wasm32")]
    fn wasm_display_sync(&self) -> bool {
        let (presented, target_ms) = {
            let emu = self.emu.lock();
            (
                emu.perf.view().presented,
                emu.frame_duration.as_secs_f32() * 1000.0,
            )
        };
        presented.count >= 60
            && target_ms > 0.0
            && ((presented.p50_ms - target_ms) / target_ms).abs() <= 0.03
    }

    /// wasm32 rAF-driven pacing step, run from `RedrawRequested` (which
    /// winit delivers on `requestAnimationFrame`, i.e. display-refresh
    /// synced). Latches input, produces the frames that are due by
    /// `web_time::Instant` delta (catch-up capped), updates the fps
    /// readout, and re-arms the next rAF via `request_redraw()` so the
    /// loop keeps stepping ~once per refresh. Producing by elapsed-time
    /// delta (not one-frame-per-rAF unconditionally) keeps wall-clock
    /// NTSC speed correct on non-60 Hz panels.
    #[cfg(target_arch = "wasm32")]
    // One per-frame browser pump; v3.7.0's recorder status took it one line
    // past the limit.
    #[allow(clippy::too_many_lines)]
    fn pace_and_produce_wasm(&mut self) {
        // Produce the due frames only when a ROM is loaded; the
        // `request_redraw()` re-arm at the end runs UNCONDITIONALLY (even
        // on the `nes.is_none()` pre-ROM path) so the rAF loop never dies.
        // If any tick failed to re-arm, winit's web backend would stop
        // calling `requestAnimationFrame` and the canvas would freeze.
        self.settle_failed_browser_netplay();
        let session = self.netplay_is_active();
        // It has ended, however it did.
        if std::mem::replace(&mut self.wasm_lobby.session, session) && !session {
            self.apply_what_netplay_held_back();
        }
        // v1.0.0 (BUG-4) — never honor pause while a browser netplay session is
        // active (it would stall the rollback session and desync the peer).
        let netplay_active = self
            .browser_netplay
            .as_ref()
            .is_some_and(crate::wasm_netplay::BrowserNetplay::is_active);
        if self.emu.lock().is_loaded() && (!self.ui.paused || netplay_active) {
            // The browser-sourced input is latched just before producing, and only then
            // (v3.8.4): a callback that runs no frame used up what a script holds down.
            let now = Instant::now();
            // v2.8.0 Phase 6 — rAF display-sync: when the measured rAF cadence
            // matches the console rate (a ~60 Hz panel), produce exactly one
            // frame per rAF and let the audio DRC absorb the sub-percent rate
            // difference — eliminating the wall-clock-vs-rAF beat that dups /
            // drops a frame every ~9 s. Off during netplay (one-frame-per-tick
            // is driven below) and on non-60 Hz panels (wall-clock catch-up).
            let display_sync = !netplay_active && self.wasm_display_sync();
            // Fast-forward: outside netplay, run a capped burst unthrottled.
            let fast_forward = !netplay_active && self.input.fast_forward_held();

            // A tick that was due, and whether it ran a frame: a netplay session that
            // connects or waits for another player runs none (v3.8.4; until then those
            // counted in the speed shown and called a script's `onFrame`).
            let mut ran = true;
            let produced = if netplay_active {
                // Browser netplay must advance the rollback session by AT MOST
                // ONE frame per tick: the normal `produce_due_frames` catch-up
                // burst (and its snap-forward) would step the session several
                // frames at once or jump the local frame counter, desyncing the
                // peer. Advance one frame and pace to ~60 Hz, snapping forward
                // (without a burst) if we fell behind — e.g. a backgrounded,
                // rAF-throttled tab. The session's own stall / frame-advantage
                // keeps the two peers time-synced.
                let next = self.emu.lock().next_frame_time.unwrap_or(now);
                if now >= next {
                    let t0 = Instant::now();
                    self.browser_netplay_ran = false;
                    self.latch_input();
                    self.produce_one_frame();
                    ran = self.browser_netplay_ran;
                    let mut guard = self.emu.lock();
                    let emu = &mut *guard;
                    if ran {
                        emu.perf.record_produce_cost(t0.elapsed());
                        emu.perf.record_produced(now);
                    }
                    let stepped = next + emu.frame_duration;
                    emu.next_frame_time = Some(if stepped <= now { now } else { stepped });
                    true
                } else {
                    false
                }
            } else if fast_forward {
                // Fast-forward: produce a capped burst back-to-back this rAF
                // tick (the cap stops a held key from wedging the page). The
                // AudioWorklet ring drops overruns, so the extra frames'
                // samples are simply discarded under fast-forward.
                self.latch_input();
                self.produce_fast_forward_frames();
                true
            } else if display_sync {
                // One frame per rAF — the present is the clock (winit delivers
                // RedrawRequested on requestAnimationFrame).
                let t0 = Instant::now();
                self.latch_input();
                self.produce_one_frame();
                let mut guard = self.emu.lock();
                let emu = &mut *guard;
                emu.perf.record_produce_cost(t0.elapsed());
                emu.perf.record_produced(now);
                // v1.0.0 — speed-scaled period (1.0 = console rate).
                emu.next_frame_time = Some(now + emu.effective_frame_duration());
                true
            } else {
                let next = self.emu.lock().next_frame_time.unwrap_or(now);
                if now >= next {
                    self.latch_input();
                    self.produce_due_frames(now, next);
                    true
                } else {
                    false
                }
            };

            // v2.9.7 "Tandem" — the browser battery record: drain finished
            // writes every tick, count and write only on a produced one.
            self.web_battery_tick(produced);

            if produced {
                // v1.2.0 Workstream F4 — pump the EXPERIMENTAL wasm Lua engine
                // for this produced frame (after the frame, before present), so
                // its overlay draws are ready for the egui pass.
                #[cfg(feature = "script-wasm")]
                if ran {
                    self.pump_scripts_wasm();
                }
                #[cfg(not(feature = "script-wasm"))]
                let _ = ran;

                // v1.7.0 "Forge" beta.5 Workstream H6 — refresh the live
                // share-link snapshot so "Copy share link" reflects any settings
                // the user changed this frame. Cheap (flat primitives + one
                // String clone); no determinism surface.
                crate::wasm_share::publish_live(&self.config);

                // v3.8.2 (S3.11) — as on the desktop since v3.4.0: the view sorts six
                // rings of 600, so it is made only for a panel that shows it.
                let want_view = self.perf_view_wanted();
                let (fps, movie_status, region, mut perf_view) = {
                    let emu = self.emu.lock();
                    let mut view = if want_view {
                        emu.perf.view()
                    } else {
                        crate::perf::PerfView::default()
                    };
                    view.target_ms = emu.frame_duration.as_secs_f32() * 1000.0;
                    let region = region_and_ports(emu.nes.as_ref());
                    (emu.current_fps(), emu.movie.status(), region, view)
                };
                let replay_info = self.build_replay_info(region);
                if want_view {
                    perf_view.pacing = if display_sync { "raf-display" } else { "raf" }.into();
                    // v2.8.0 Phase 6 — wire the AudioWorklet ring health into the
                    // Perf panel (occupancy / underruns / overruns), the wasm
                    // analog of the native cpal queue counters.
                    let (queued_samples, sample_rate, underruns, overrun_dropped) =
                        crate::wasm_audio::audio_health();
                    perf_view.audio = crate::perf::AudioHealth {
                        queued_samples,
                        sample_rate,
                        underruns,
                        overrun_dropped,
                    };
                    if let Some(gfx) = self.gfx.as_ref() {
                        perf_view.present_mode = format!("{:?}", gfx.effective_present_mode());
                        perf_view.present_mode_fell_back = gfx.present_mode_fell_back();
                        perf_view.gpu_ms = gfx.last_gpu_pass_ms();
                    }
                }
                if let Some(debugger) = self.debugger.as_mut() {
                    debugger.set_fps(fps);
                    debugger.set_movie_status(movie_status);
                    debugger.set_replay_info(movie_status, replay_info);
                    if want_view {
                        debugger.set_perf_view(perf_view);
                    }
                    // v1.7.0 — pull the live enabled raw-cheat list edited in
                    // the cheat panel so the next produce iteration pokes the
                    // current set (mirrors the fps / movie-status pull).
                    let raw_cheats = debugger.enabled_raw_cheats();
                    // v1.7.0 "Forge" Workstream A1 — harvest the one-shot
                    // debugger writeback edits + republish the write gate (TAS
                    // replay/record; wasm has no native netplay/RA-hardcore).
                    let debug_pokes = debugger.take_debug_pokes();
                    let mut guard = self.emu.lock();
                    let locked = guard.movie.is_playing() || guard.movie.is_recording();
                    guard.writes_locked = locked;
                    guard.raw_cheats = raw_cheats;
                    guard.debug_pokes.extend(debug_pokes);
                    // v3.7.0 — the ROM views' recorder status. ROM edits work
                    // in the browser; "Save patch..." is desktop-only (the
                    // request is dropped here), recorded as such in
                    // `docs/live-patch-recorder.md`.
                    let _ = debugger.take_save_patch_request();
                    guard.tas_session_active = debugger.tas_active();
                    debugger.set_rom_patch_info(crate::debugger::RomPatchInfo {
                        recording: guard.rom_patch.is_some(),
                        writes: guard.rom_writes,
                        last: guard.rom_write_status.clone(),
                    });
                    // v2.3.6 — the RAM Atlas needs the same gate: it advances the
                    // live `Nes` and pokes work RAM, which would diverge a TAS
                    // timeline being recorded or replayed. Mirrored here as well as
                    // on the native path, because `post_produce_housekeeping` — the
                    // native republish site — is `cfg(not(wasm32))`, so relying on
                    // it alone would leave the wasm build ungated while every
                    // native gate looked correct. (PR #392 review.)
                    debugger.set_writes_locked(locked);
                }
            }
        } else {
            // v3.8.0 — paused, or with no game: the browser still finishes writes
            // and reads, and what comes of them ("your own save is back") is not
            // kept until the game runs again.
            self.web_battery_tick(false);
        }
        // Re-arm the next rAF tick. `request_redraw()` -> winit's web
        // backend `requestAnimationFrame`, so the next `RedrawRequested`
        // fires on the next display refresh (smooth, vsync-paced
        // production). This self-reschedule is the SOLE heartbeat of the
        // wasm frame loop — it MUST run on every tick, including the
        // pre-ROM `nes.is_none()` path, or the loop stalls.
        if let Some(gfx) = self.gfx.as_ref() {
            gfx.window.request_redraw();
        }
    }

    /// Put the shader stack in use or, where it is empty, the CRT or NTSC filter of the
    /// config: a stack turns those off, so without it they have to be set again.
    fn apply_post_process(gfx: &mut Gfx, graphics: &crate::config::GraphicsConfig) {
        if !gfx.apply_shader_stack(&graphics.shader_stack) {
            if graphics.crt_filter {
                gfx.enable_crt(graphics.crt_scanline);
            } else {
                Self::apply_ntsc_mode(gfx, graphics);
            }
        }
    }

    /// v1.3.0 Sprint 1.4 — shared post-wgpu-init setup, called by
    /// `resumed` on native and by `user_event(GfxReady)` on wasm32.
    /// Installs the NTSC filter + egui debugger, then starts the
    /// emulator. On native the NES is created here (the ROM bytes are
    /// present from `App::new`); on wasm32 the NES is deferred until
    /// an `AppEvent::RomLoaded` arrives (the browser file picker).
    fn on_gfx_ready(&mut self, mut gfx: Gfx, event_loop: &ActiveEventLoop) {
        // Sprint 5-3 — optional NTSC filter. v1.1.0 beta.1 — optional CRT filter
        // (mutually exclusive with NTSC; CRT wins if both are somehow configured).
        // v1.2.0 C2 — a non-empty composable shader stack takes priority over the
        // legacy single-select filters and OWNS the post-process path; an empty
        // stack (the default) leaves the legacy chain in place, byte-identically.
        if self.config.graphics.shader_stack.has_enabled_passes() {
            gfx.set_stack_ntsc_knobs(Self::ntsc_knobs_from(&self.config.graphics));
        }
        Self::apply_post_process(&mut gfx, &self.config.graphics);
        // Sprint 5-3 — egui debugger overlay.
        let surface_format = gfx.surface_format();
        let mut debugger = DebuggerOverlay::new(&gfx.device, gfx.window.as_ref(), surface_format);
        // v1.7.0 "Forge" H3 — populate the Audio settings device picker with the
        // enumerated cpal output devices (native-only; cheap one-time scan).
        #[cfg(not(target_arch = "wasm32"))]
        debugger.set_audio_output_devices(AudioOutput::output_device_names());
        // v2.8.0 Phase 0 — surface a present-mode fallback instead of
        // silently double-gating the wall-clock pacer against vsync.
        if gfx.present_mode_fell_back() {
            debugger.set_present_mode_warning(Some(format!(
                "\"{}\" is not supported here — running Fifo (vsync). Expect a \
                 periodic hitch every ~10 s on a 60 Hz panel.",
                self.config.graphics.present_mode
            )));
        }
        // v2.3.3 — attach the compositor refresh source, if this is a Wayland
        // session that offers one. Constructed here rather than lazily because
        // it needs the surface, which only exists once `Gfx` does. `None` is
        // the ordinary result off Wayland and is not reported: the declared
        // refresh path is unchanged on every platform that answers.
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.presentation_clock =
                crate::presentation_clock::PresentationClock::new(&gfx.window);
        }
        self.gfx = Some(gfx);
        self.debugger = Some(debugger);

        // v1.5.0 "Lens" Workstream H7 — `RUSTYNES_PERF_LOG=1` auto-enables the
        // perf-logging checkbox at launch so a scripted SMB capture
        // (`scripts/perf/perf_capture.sh`) produces a CSV without UI
        // interaction; the regression gate then parses `produced_max` /
        // `underruns` / `catchup_bursts` from it. No effect when unset.
        #[cfg(not(target_arch = "wasm32"))]
        if std::env::var_os("RUSTYNES_PERF_LOG").is_some()
            && let Some(debugger) = self.debugger.as_mut()
        {
            debugger.force_perf_logging();
        }

        // v2.3.3 — arm the per-frame trace at the same point, so the trace and
        // the summary CSV cover the same window. Default off; see
        // `perf_log::FRAME_TRACE_ENV`.
        #[cfg(not(target_arch = "wasm32"))]
        self.arm_frame_trace();

        #[cfg(not(target_arch = "wasm32"))]
        {
            // Native: cpal audio + NES from the ROM bytes loaded in `new`.
            // v2.8.0 Phase 1 — the `[audio]` config is finally wired: the
            // preferred sample rate is requested from the device (falling
            // back to its default), and the latency target + DRC toggle
            // configure the resampler stage.
            // v1.5.0 "Lens" Workstream H4 — on a high-refresh panel the
            // wall-clock pacer's catch-up bursts dump several frames of audio
            // into the ring at once, so a 60 ms target underruns on the
            // recovery dip. Bump the effective latency target a one-time +20 ms
            // when the monitor refresh is well above the console rate, giving
            // the ring headroom to ride out a burst (capped by `try_new`'s
            // 250 ms clamp). The user's configured `[audio] latency_ms` is the
            // floor; this only ever raises it, and only for high-refresh hosts.
            let latency_ms = {
                let refresh_hz = self
                    .gfx
                    .as_ref()
                    .and_then(|g| g.window.current_monitor())
                    .and_then(|m| m.refresh_rate_millihertz())
                    .map_or(60.0, |mhz| f64::from(mhz) / 1000.0);
                if refresh_hz > 75.0 {
                    self.config.audio.latency_ms.saturating_add(20)
                } else {
                    self.config.audio.latency_ms
                }
            };
            let audio = match AudioOutput::try_new(
                Some(self.config.audio.sample_rate),
                latency_ms,
                self.config.audio.drc,
                self.config.audio.output_device.as_deref(),
            ) {
                Ok(a) => Some(a),
                Err(e) => {
                    eprintln!("rustynes: audio disabled: {e}");
                    None
                }
            };
            let sample_rate = audio.as_ref().map_or(44_100, |a| a.sample_rate);
            self.audio = audio;
            // v1.0.0 — apply the persisted master volume / mute to the output
            // gain now that the queue exists. Default (1.0, not muted) is a
            // no-op so the default sound is byte-identical.
            self.apply_audio_gain();
            // v1.1.0 beta.2 — apply the persisted graphic-EQ params (off by
            // default → byte-identical).
            self.apply_audio_eq();
            // v1.7.0 H3 — apply the persisted stereo DSP params (center pan /
            // 0 reverb / 0 crossfeed by default → bypass, byte-identical).
            self.apply_stereo_dsp();
            // v1.0.0 — push the persisted per-APU-channel mute mask to the core
            // (no-op if no ROM is loaded yet; re-applied on each ROM load).
            // Default 0x3F (all on) leaves the deterministic audio unchanged.
            self.apply_apu_channel_mask();
            // v1.4.0 Workstream C — push the persisted per-APU-channel gain.
            // Default (all 1.0) leaves the deterministic audio unchanged.
            self.apply_apu_channel_gain();
            self.apply_apu_filter_model();
            self.apply_epsm_louder();
            // v2.1.4 F2.3 — push the persisted OAM-decay toggle (no-op if no ROM
            // is loaded yet; re-applied on each ROM load). Off = byte-identical.
            self.apply_oam_decay();
            // v2.9.7 — and the overclock, applied from the next frame.
            self.apply_overclock();
            // v2.1.7 P5 — push the persisted PPU-revision / power-up-palette /
            // power-on-RAM knobs (no-op if no ROM yet). All-off = byte-identical.
            self.apply_ppu_hardware_config();
            // v2.9.8 — and the console model (no-op if no ROM yet; NES default).
            self.apply_console_model();
            // v1.1.0 beta.1 / v1.5.0 D1 — re-apply the active palette (named
            // bank entry, else legacy .pal / built-in).
            self.apply_active_palette();
            // v2.8.0 Phase 5 increment 3 — spawn the emulation thread (it
            // idles until `start_nes` flips its `has_rom`). The `Send` audio
            // producer is made from `self.audio` here, so it must precede
            // `start_nes` (which sets `has_rom` and lets the thread run).
            #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
            self.spawn_emu_thread();
            // v3.7.2 — a bare launch (`App::new_without_rom`) has no cartridge
            // to start: leave the console uninstalled and the thread idle, the
            // state `close_rom` returns to. `pace_frames` then keeps the egui
            // shell drawing, and the menu / F12 / drag-and-drop load the first
            // ROM through `load_rom_from_path`. The test is `has_startup_rom`
            // (was a ROM GIVEN), never `rom_bytes.is_empty()`: a supplied 0-byte
            // or invalid file must still reach `start_nes` and fail there with
            // its reason, as in v3.7.1, not fall into the no-ROM shell.
            if self.has_startup_rom() {
                let _ = self.start_nes(sample_rate, event_loop);
            } else {
                // The index half can only be decided now that `Gfx` exists.
                self.stage_no_rom_present();
                let hint = StatusMessage::info("No ROM loaded: File > Open or F12");
                self.ui
                    .set_status(self.unread_config_notice().unwrap_or(hint));
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            // wasm32: audio is the Web Audio path (Sprint 1.4a, in
            // `wasm.rs`); the NES waits for `AppEvent::RomLoaded`
            // unless bytes are somehow already present.
            if self.rom_bytes.is_empty() {
                // Idle the event loop on `Wait` (NOT the bootstrap `Poll`,
                // which busy-loops on winit's web backend) and kick the
                // first rAF. `pace_and_produce_wasm` re-arms unconditionally
                // from here on, so the rAF heartbeat stays alive even before
                // a ROM is loaded.
                event_loop.set_control_flow(ControlFlow::Wait);
                if let Some(g) = &self.gfx {
                    g.window.request_redraw();
                }
            } else {
                let _ = self.start_nes(44_100, event_loop);
            }
        }
    }

    /// Create the `Nes` from `self.rom_bytes` at `sample_rate`, wire
    /// rewind + frame timing, and schedule the first frame. Shared by
    /// the native `on_gfx_ready` and the wasm `RomLoaded` path.
    fn start_nes(&mut self, sample_rate: u32, event_loop: &ActiveEventLoop) -> bool {
        // v2.2.0 — FDS path: build from the disk image + the disksys.rom BIOS.
        // The standard cartridge path is unchanged. wasm32 resolves the BIOS
        // from the in-memory `fds_bios_bytes` upload (no filesystem prompt).
        #[cfg(not(target_arch = "wasm32"))]
        if is_fds_image(&self.rom_bytes) {
            let disk = std::mem::take(&mut self.rom_bytes);
            let built = self.build_fds_nes(&disk, sample_rate);
            self.rom_bytes = disk;
            if let Some(boot) = built {
                // The first game: nothing is running yet, so the key can be
                // bound before `finish_start_nes` installs the console.
                let data_dir = self.data_dir.clone();
                let dir = data_dir.as_deref().filter(|_| !boot.keep_save);
                self.emu.lock().bind_fds_save(Some(boot.pristine), dir);
                self.finish_start_nes(boot.nes, sample_rate, event_loop);
                if let Some(notice) = boot.notice {
                    self.ui.add_status(StatusMessage::error(notice));
                }
                return true;
            }
            // BIOS cancelled / wrong size: a startup FDS load can't proceed.
            // Native: fatal (no running session yet).
            event_loop.exit();
            return false;
        }
        #[cfg(target_arch = "wasm32")]
        if is_fds_image(&self.rom_bytes) {
            // wasm: if the BIOS isn't uploaded yet, keep waiting (the user can
            // upload it, which then retries the build via `set_fds_bios_wasm`).
            if let Some(nes) = self.build_fds_nes_wasm(sample_rate) {
                self.finish_start_nes(nes, sample_rate, event_loop);
                return true;
            }
            return false;
        }

        let nes = match console_to_start(&self.rom_bytes, sample_rate) {
            Ok(n) => n,
            Err(e) => {
                eprintln!("rustynes: failed to load ROM: {e}");
                // A bad ROM at native startup is fatal; on wasm32 we
                // just keep waiting for another file-picker selection.
                #[cfg(not(target_arch = "wasm32"))]
                event_loop.exit();
                return false;
            }
        };
        // v2.2.0 — clear any prior FDS save key (standard cartridge path).
        #[cfg(not(target_arch = "wasm32"))]
        self.emu.lock().bind_fds_save(None, None);
        self.finish_start_nes(nes, sample_rate, event_loop);
        true
    }

    /// v2.9.7 "Tandem" — install a freshly built console in the browser: the
    /// outgoing cartridge's final battery write, the Vs. `DualSystem` cabinet
    /// when the ROM is one (plan item 5), and the restore of the incoming
    /// cartridge's battery record (plan item 4).
    ///
    /// # The cabinet
    ///
    /// Until v2.9.7 the browser installed every ROM as a single console, and a
    /// `DualSystem` title only logged a console warning: it ran the main
    /// console alone and rarely got past its attract screen. The detection is
    /// now the desktop's (`build_dual_cabinet`), and the cabinet runs through
    /// the same `EmuCore` dual produce path and the same two-screen blit
    /// (`Gfx::render_dual`, `[graphics] dual_screen_layout`). Input is the
    /// desktop's too: P1/P2 drive the main console, P3/P4 the sub, and Insert
    /// Coin feeds the main acceptor. FDS images are never Vs. boards.
    ///
    /// # The battery record
    ///
    /// The final write for the outgoing cartridge is taken BEFORE its `Nes` is
    /// replaced. The incoming cartridge, if it persists, is gated
    /// (`EmuCore::produce_one_frame` produces nothing) until the asynchronous
    /// `IndexedDB` read lands in `EmuCore::restore_web_battery`; every outcome of
    /// the read releases the gate.
    #[cfg(target_arch = "wasm32")]
    fn install_nes_wasm(&mut self, nes: Nes) {
        // v3.8.0 — a session belongs to the cartridge it began with. Left
        // running, it would drive the new game past the gate below, before that
        // game's own save is in its RAM.
        self.leave_browser_netplay();
        // Another game's save is not "your own save" of the one just left.
        let same_game = {
            let emu = self.emu.lock();
            let before = emu.nes.as_ref().map(Nes::rom_sha256);
            before == Some(nes.rom_sha256())
        };
        let after_netplay = core::mem::take(&mut self.netplay_holds_save) && same_game;
        let sample_rate = crate::wasm_audio::sample_rate().unwrap_or(44_100);
        let cabinet = self.cabinet_for_image(&nes, &self.rom_bytes, sample_rate);
        self.dual_mode = cabinet.is_some();
        let restore = {
            let mut guard = self.emu.lock();
            let emu = &mut *guard;
            for write in emu.detach_web_battery() {
                crate::wasm_idb::spawn_battery_write(write);
            }
            if let Some(vs) = cabinet {
                emu.present_fb_sub.clear();
                emu.set_dual(vs);
            } else {
                emu.set_nes(nes);
            }
            // v3.7.0 — the live-patch recorder's clean image.
            emu.start_rom_patch(&self.rom_bytes);
            emu.begin_web_battery()
        };
        // v2.9.9 (NF-12) — every browser load lands here; a recording the
        // install ended is handed to a download.
        self.deliver_interrupted_recording();
        if self.dual_mode {
            crate::wasm_io::log(
                "Vs. DualSystem cabinet: both consoles run (P1/P2 main, P3/P4 sub); \
                 save states, rewind, movies and netplay are not available for it",
            );
            self.ui.set_status(StatusMessage::info(
                "Vs. DualSystem: two consoles, both screens (P1/P2 main, P3/P4 sub)",
            ));
        }
        if let Some(sha) = restore {
            let said = after_netplay.then_some("Netplay ended: your own save is back");
            self.spawn_web_battery_restore(sha, said);
        }
    }

    /// Read `sha`'s record from the browser and hand it to the game, which waits
    /// for it (`EmuCore::restore_web_battery`). `said` is shown once the save is
    /// bound.
    #[cfg(target_arch = "wasm32")]
    fn spawn_web_battery_restore(&self, sha: [u8; 32], said: Option<&'static str>) {
        use crate::web_battery::{Home, Records};
        let emu = self.emu.clone();
        let (shares, longer) = emu.lock().nes.as_ref().map_or((false, None), |nes| {
            (nes.shared_save_len() > 0, nes.longer_save_len())
        });
        let load = emu.lock().web_battery.load();
        // After the last write of the game that was here before, which may be the same one.
        let own_place = crate::wasm_idb::battery_place(Home::Game(sha));
        let unit_place = shares.then(|| crate::wasm_idb::battery_place(Home::MainUnit));
        wasm_bindgen_futures::spawn_local(async move {
            let read = async |place, home: Home, longer: Option<usize>| {
                let held = emu.lock().web_battery.held(home).map(<[u8]>::to_vec);
                match crate::wasm_idb::get_battery(place, home, held.as_deref(), longer).await {
                    Ok(found) => (Ok(found.bytes), Some(found.session), found.apart),
                    Err(why) => (Err(why), None, false),
                }
            };
            let (own, own_session, own_apart) = read(own_place, Home::Game(sha), longer).await;
            let (unit, unit_session, unit_apart) = if let Some(place) = unit_place {
                read(place, Home::MainUnit, None).await
            } else {
                (Ok(None), None, false)
            };
            let homes = [(Home::Game(sha), own_apart), (Home::MainUnit, unit_apart)];
            let apart: Vec<_> = homes
                .into_iter()
                .filter_map(|(h, a)| a.then_some(h))
                .collect();
            let kept_beside = !apart.is_empty();
            let records = Records { own, unit, apart };
            let (accepted, notice) = {
                let mut emu = emu.lock();
                if emu.web_battery.load() != load {
                    return; // the game was loaded again, and that load reads for itself
                }
                emu.restore_web_battery(sha, records)
            };
            let sessions = [
                (Home::Game(sha), own_session),
                (Home::MainUnit, unit_session),
            ];
            for (home, session) in sessions {
                if accepted
                    && emu.lock().web_battery.is_armed_for(home)
                    && let Some(session) = session
                {
                    crate::wasm_idb::begin_session(home, session);
                }
            }
            if let Some(notice) = notice {
                crate::wasm_io::log(&notice);
                crate::wasm_idb::push_battery_notice(notice);
            } else if accepted && kept_beside {
                crate::wasm_idb::push_battery_notice(
                    "The browser's save store opens again: the game goes on from the save in it. \
                     What was played meanwhile is kept beside that save"
                        .into(),
                );
            } else if let Some(text) = said
                && emu.lock().web_battery.is_armed_for(Home::Game(sha))
            {
                crate::wasm_idb::push_state_notice(true, text.into());
            }
        });
    }

    /// v2.9.7 "Tandem" — the browser's per-tick battery work, the counterpart
    /// of the desktop's `per_frame_host_io` battery flush: report finished
    /// `IndexedDB` writes to the state machine and surface any message the
    /// asynchronous tasks raised (every tick), and, on a tick that `produced`
    /// a frame, hand the write that is due (the shared once-a-second,
    /// only-when-changed policy) to `IndexedDB`. Counting only produced ticks
    /// keeps the period in emulated frames, as on the desktop.
    #[cfg(target_arch = "wasm32")]
    fn web_battery_tick(&mut self, produced: bool) {
        self.restore_read_states();
        let mut notices = crate::wasm_idb::take_battery_notices();
        let write = {
            let mut guard = self.emu.lock();
            for (done, ok) in crate::wasm_idb::take_battery_completions() {
                if let Some(n) = guard.web_battery_written(done, ok) {
                    notices.push(n);
                }
            }
            if guard.web_battery.take_dropped() > 0 {
                notices
                    .push("An earlier game's battery save could not be stored and is lost".into());
            }
            let due = if produced {
                guard.web_battery_due(false)
            } else {
                Vec::new()
            };
            [due, guard.web_battery_retry(false)]
        };
        for write in write.into_iter().flatten() {
            crate::wasm_idb::spawn_battery_write(write);
        }
        // v2.9.9 (NF-19) — the outcomes of the asynchronous state saves and
        // loads, shown when their task finishes rather than claimed when it
        // starts.
        for notice in crate::wasm_idb::take_state_notices() {
            self.ui.set_status(notice);
        }
        // After those: the status bar has one message, and a refused save of the
        // game is said once.
        for notice in notices {
            self.ui.set_status(StatusMessage::error(notice));
        }
    }

    /// v2.9.7 "Tandem" — flush the battery record when the page is hidden.
    ///
    /// A browser gives a closing or backgrounded tab no reliable last chance:
    /// `beforeunload` and `unload` are skipped on mobile and by the
    /// back/forward cache, and an asynchronous `IndexedDB` write started from
    /// them may never run. `visibilitychange` to `hidden` is the event the
    /// platform documents as the last one guaranteed to fire, and it fires
    /// BEFORE the page is torn down, so the write it starts gets to complete.
    /// `pagehide` is registered as well for the browsers that skip the
    /// visibility change on a bfcache navigation. A forced write that finds
    /// nothing changed is skipped, so the two firing together cost nothing.
    ///
    /// Registered once, when the graphics context is ready. The closures live
    /// for the page (`forget`), which is the lifetime they need.
    #[cfg(target_arch = "wasm32")]
    fn install_battery_page_hide_flush(&self) {
        use wasm_bindgen::JsCast;
        let Some(window) = web_sys::window() else {
            return;
        };
        let document = window.document();
        for event in ["visibilitychange", "pagehide"] {
            let emu = self.emu.clone();
            let handler = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
                move |_: web_sys::Event| {
                    let hidden = web_sys::window()
                        .and_then(|w| w.document())
                        .is_some_and(|d| d.hidden());
                    if !hidden && event == "visibilitychange" {
                        return;
                    }
                    let writes = {
                        let mut emu = emu.lock();
                        let mut writes = emu.web_battery_retry_all();
                        writes.extend(emu.web_battery_due(true));
                        writes
                    };
                    for write in writes {
                        crate::wasm_idb::spawn_battery_write(write);
                    }
                },
            );
            // `visibilitychange` fires on the document, `pagehide` on the window.
            let target: Option<&web_sys::EventTarget> = if event == "visibilitychange" {
                document.as_ref().map(AsRef::as_ref)
            } else {
                Some(window.as_ref())
            };
            if let Some(target) = target {
                let _ = target
                    .add_event_listener_with_callback(event, handler.as_ref().unchecked_ref());
            }
            handler.forget();
        }
    }

    /// v1.1.0 beta.2 — for an NSF music file, feed the header metadata to the NSF player
    /// panel and pop it open (the framebuffer is blank, so the panel is the primary UI).
    fn show_music_player(&mut self) {
        if !is_nsf_image(&self.rom_bytes) {
            return;
        }
        let (title, artist, copyright) = nsf_header_strings(&self.rom_bytes);
        if let Some(d) = self.debugger.as_mut() {
            d.set_nsf_metadata(title, artist, copyright);
            d.open_chip_panel(crate::debugger::ChipPanel::Nsf);
        }
    }

    /// Common post-construction wiring shared by the cartridge + FDS branches
    /// of [`Self::start_nes`]: rewind ring, Four Score, the per-game and
    /// power-on configuration ([`configure_console`]) and the cheats, all
    /// before the console is installed, then frame timing and the first redraw
    /// kick.
    // `&mut self` is only exercised by the native body (`resolve_pacing` /
    // `load_rom_cheats`); the wasm build mutates through the emu lock alone —
    // a cfg artifact.
    #[cfg_attr(target_arch = "wasm32", allow(clippy::needless_pass_by_ref_mut))]
    fn finish_start_nes(&mut self, mut nes: Nes, sample_rate: u32, event_loop: &ActiveEventLoop) {
        // v2.9.8 — a Vs. `DualSystem` image given on the command line becomes
        // the two-console cabinet, by the same decision the menu load makes
        // (`cabinet_for_image`); the probe `nes` then supplies only the frame
        // timing below, exactly as in `load_rom_from_path`. Until v2.9.8 this
        // path installed every image as a single console. The browser builds
        // its cabinet in `install_nes_wasm`, from the same decision.
        #[cfg(not(target_arch = "wasm32"))]
        let dual_cabinet = self.cabinet_for_image(&nes, &self.rom_bytes, sample_rate);
        // The browser has no light gun for one console either, so what is said of it below is
        // the same for two.
        #[cfg(target_arch = "wasm32")]
        let (dual_cabinet, _) = (None::<()>, sample_rate);
        if let Some((max_bytes, keyframe_period)) = rewind_budget(&self.config) {
            nes.enable_rewind_with(max_bytes, keyframe_period);
        }
        // v1.7.0 — arm the Four Score 4-player adapter per config (off by
        // default; two-controller path stays byte-identical when off).
        nes.set_four_score(self.config.input.four_score);
        // v2.5.0 — apply the Vs. System DIP switches (no-op for non-Vs. games).
        // v2.7.0 — per-game DB palette + DIP preset (explicit config dip wins).
        self.apply_vs_db(&mut nes);
        // v1.1.0 beta.1 (T-110-B4) — per-game nametable mirroring override.
        Self::apply_game_db(&mut nes, &self.rom_bytes);
        key_tools_on_rom(self.debugger.as_mut(), &self.rom_bytes);
        // v1.7.0 "Forge" Workstream H4 — the per-game overlay's
        // post-construction settings (mirroring / Vs. DIP) for the startup ROM
        // too, layered on top of the game-DB / Vs.-DB results above. Its
        // header `overrides` were applied in `App::new`
        // (`configure_game_db_and_patch_startup_rom`). v2.9.9 (NF-23): through
        // the menu path's function, so the hardwired-mirroring guard applies
        // here as well, and resolved with the ROM's path like the header stage.
        #[cfg(not(target_arch = "wasm32"))]
        {
            let per_game = crate::game_db::rom_crc32(&self.rom_bytes)
                .and_then(|crc| crate::per_game::resolve(crc, self.startup_rom_path.as_deref()));
            apply_per_game_overlay(&mut nes, per_game.as_ref());
            self.apply_per_game_shader(per_game.as_ref());
        }
        // v2.9.8 — every power-on setting and the persisted cheats go onto the
        // console BEFORE it is installed, as on the menu load path (see
        // `configure_console`): once `set_has_rom(true)` below lets the
        // emulation thread run, it must find the console already configured.
        // These were pushed after that point, one lock at a time, until v2.9.8.
        configure_console(&self.config, &mut nes);
        if let Some(notice) = self.install_rhythm_rom(&mut nes) {
            self.ui.add_status(StatusMessage::info(notice));
        }
        // Said at the end: what comes until then may set the line anew.
        let vs_notice = self.vs_notice(&nes, dual_cabinet.is_some());
        // A cabinet's consoles carry no cheats, as on the menu load path.
        #[cfg(not(target_arch = "wasm32"))]
        let raw_cheats = if dual_cabinet.is_none() {
            Some(self.load_rom_cheats(&mut nes, self.bound_fds_key()))
        } else {
            None
        };
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.dual_mode = dual_cabinet.is_some();
        }
        {
            let mut guard = self.emu.lock();
            let emu = &mut *guard;
            // v2.9.8 — the overclock lives on `EmuCore` (applied at the top of
            // each produced frame); set before the console is installed.
            emu.overclock_scanlines = self.config.enhancements.overclock_scanlines;
            emu.cpu_overclock = self.config.enhancements.cpu_overclock;
            emu.disable_sprite_limit = self.config.enhancements.disable_sprite_limit;
            emu.disable_game_corrections = self.config.enhancements.disable_game_corrections;
            // Capture the cartridge's nominal frame duration — consults the
            // cartridge region (NTSC: ~16.64 ms, PAL/Dendy: ~20 ms).
            emu.frame_duration = nes.frame_duration();
            emu.next_frame_time = Some(Instant::now() + emu.frame_duration);
            // v2.8.0 Phase 0 — fresh perf rings for the new ROM (and don't
            // log the load gap as a giant frame interval).
            emu.perf.clear();
            // v2.8.0 Phase 3 — drop the previous ROM's presented frame (the
            // render path backfills from the new `Nes` until the first
            // produce).
            emu.present_fb.clear();
        }
        // v2.8.0 Phase 2 — resolve the pacing regime for this ROM's region
        // against the monitor refresh (native; the wasm rAF loop is its own
        // regime). Locks internally, so the cluster guard above is dropped.
        #[cfg(not(target_arch = "wasm32"))]
        self.resolve_pacing();
        #[cfg(not(target_arch = "wasm32"))]
        let battery_notice = {
            let mut guard = self.emu.lock();
            if let Some(vs) = dual_cabinet {
                guard.present_fb_sub.clear();
                guard.set_dual(vs);
            } else {
                guard.set_nes(nes);
            }
            // v3.7.0 — the live-patch recorder's clean image.
            guard.start_rom_patch(&self.rom_bytes);
            if let Some(raw) = raw_cheats {
                guard.raw_cheats = raw;
            }
            // v2.7.3 (FE-01) — the initial ROM's `.sav`, before its first frame.
            guard.attach_battery(self.data_dir.as_deref())
        };
        #[cfg(target_arch = "wasm32")]
        self.install_nes_wasm(nes);
        self.apply_audio_gain();
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(notice) = battery_notice {
            self.ui.add_status(StatusMessage::error(notice));
        }
        // v1.6.0 "Studio" A2 — a fresh ROM here invalidates any prior TAStudio
        // session (it anchored on the previous `Nes`).
        if let Some(d) = self.debugger.as_mut() {
            d.clear_tas_editor();
            // v2.3.6 — analysis results are bound to the ROM they were derived
            // from. Left standing they describe a cartridge that is no longer
            // loaded: a Latency Oracle report with its Apply button still live
            // (PR #385 review), or a 2,048-entry RAM Atlas that looks like a map.
            d.clear_rom_bound_analysis();
        }
        // v2.8.0 Phase 5 increment 3 — let the (idle) emulation thread start
        // producing now that the core holds a ROM. Set AFTER `nes` is in
        // place so the thread never produces on an empty core; `resolve_pacing`
        // above already published the regime + frame duration, and the console
        // was configured before it was installed (v2.9.8), so the first frame
        // the thread can produce already has every power-on setting.
        #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
        self.publish_shared_input();
        #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
        if let Some(thread) = self.emu_thread.as_ref() {
            thread.control().set_has_rom(true);
        }
        // v3.8.2 — and its HD pack, which only a menu load brought in before.
        #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
        self.maybe_load_hd_pack_for_rom();
        // v1.0.0 — a new ROM was loaded: drop the Save-States manager's cached
        // thumbnail textures so the next open rebuilds for the new game (and
        // the old game's GPU textures are freed).
        #[cfg(not(target_arch = "wasm32"))]
        self.save_states_ui.invalidate_all();
        // v1.4.0 Workstream C — refresh the Settings panel's expansion-audio chip
        // label so the expansion-channel volume slider matches the loaded mapper.
        self.refresh_expansion_audio_chip();
        // v2.7.0 — identify the ROM with RetroAchievements + load its progress
        // sidecar. No-op when no RA session is active.
        #[cfg(feature = "retroachievements")]
        self.load_ra_game();
        self.show_music_player();
        self.ui.also_say(vs_notice);
        // First frame kick. On native this redraw just presents; the
        // wall-clock pacer in `about_to_wait` drives production. On wasm32
        // this is the FIRST `requestAnimationFrame` of the rAF-driven
        // frame loop — `RedrawRequested` -> `pace_and_produce_wasm` then
        // re-arms each subsequent rAF.
        if let Some(g) = &self.gfx {
            g.window.request_redraw();
        }
        // Native: arm `WaitUntil(next)` so the event loop sleeps until the
        // first frame is due (the pacer flips it back to `Poll`). wasm32:
        // use `Wait` so the event loop idles between rAF callbacks — the
        // rAF self-reschedule (via `request_redraw`) is the SOLE heartbeat.
        // `Poll` here would busy-loop in parallel with rAF (two schedulers
        // on one main thread), starving the emulation (the v1.3.2 stutter).
        #[cfg(not(target_arch = "wasm32"))]
        {
            let next_frame_time = self.emu.lock().next_frame_time;
            if let Some(target) = next_frame_time {
                event_loop.set_control_flow(ControlFlow::WaitUntil(target));
            }
        }
        #[cfg(target_arch = "wasm32")]
        event_loop.set_control_flow(ControlFlow::Wait);
    }
}

/// Ask `engine` about the cells that `cells` wants, `of` this script and revision. An
/// error ends it: that cell counts as answered, or it would be raised in every redraw.
#[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
fn ask_for_cells(
    engine: &rustynes_script::ScriptEngine,
    cells: &mut crate::debugger::tas_cells::TasCells,
    of: (u32, u64),
) -> Result<(), rustynes_script::ScriptError> {
    for (frame, column) in cells.wanted(of.0, of.1) {
        let said = engine.query_tas_cell(frame, column);
        let (look, result) = match said {
            Ok(said) => (
                crate::debugger::tas_cells::CellLook {
                    background: said.bg,
                    text: said.text,
                    icon: said.icon,
                },
                Ok(()),
            ),
            Err(e) => (crate::debugger::tas_cells::CellLook::default(), Err(e)),
        };
        cells.answer((frame, column), look);
        result?;
    }
    Ok(())
}

/// v2.3.0 — convert the netplay UI's status into the debugger's
/// (target-agnostic) view struct for the HUD + panel. Native-only (the source
/// `NetplayStatus` lives in the native-only `netplay_ui` module).
#[cfg(not(target_arch = "wasm32"))]
fn netplay_status_view(s: &crate::netplay_ui::NetplayStatus) -> crate::debugger::NetplayStatusView {
    use crate::debugger::NetplayPhaseView;
    use crate::netplay_ui::NetplayPhase;
    let phase = match s.phase {
        NetplayPhase::Idle => NetplayPhaseView::Idle,
        NetplayPhase::Connecting => NetplayPhaseView::Connecting,
        NetplayPhase::InGame => NetplayPhaseView::InGame,
        NetplayPhase::Spectating => NetplayPhaseView::Spectating,
        NetplayPhase::Error => NetplayPhaseView::Error,
    };
    crate::debugger::NetplayStatusView {
        phase,
        is_host: s.is_host,
        current_frame: s.current_frame,
        confirmed_frame: s.confirmed_frame,
        rolled_back: s.rolled_back,
        resimulated_frames: s.resimulated_frames,
        stalled: s.stalled,
        ping_ms: s.ping_ms,
        spectator_pending: s.spectator_pending,
        message: s.message.clone(),
        relay_note: s.relay_note.clone(),
        relay_match: s.relay_match.clone(),
        diagnostics: s.diagnostics.clone(),
    }
}

/// v2.3.0 "Datum II" — the multi-viewport tool-window detach plumbing (native).
///
/// These methods keep the detached-window set (`self.detached`) in sync with the
/// debugger's "detached panels" set and drive one render per detached window per
/// frame. All of it is native-only: wasm is single-canvas and keeps panels docked.
#[cfg(not(target_arch = "wasm32"))]
impl App {
    /// Handle a window event addressed to a DETACHED tool window (routed here from
    /// [`ApplicationHandler::window_event`] before the main-window path runs).
    fn handle_detached_window_event(&mut self, window_id: WindowId, event: &WindowEvent) {
        // Feed the window's own egui integration first (pointer / keyboard / focus);
        // `repaint` is true when that input changed something egui needs to redraw.
        let repaint = self.detached.on_window_event(window_id, event);
        match event {
            // The OS window's close button reattaches the panel to the main window:
            // drop it from the debugger's detached set, then close the window (the
            // panel reappears docked next frame).
            WindowEvent::CloseRequested => {
                if let Some(pid) = self.detached.panel_of(window_id)
                    && let Some(dbg) = self.debugger.as_mut()
                {
                    dbg.detached_panels_mut().remove(pid);
                }
                self.detached.close(window_id);
            }
            WindowEvent::Resized(sz) => {
                if let Some(gfx) = self.gfx.as_ref() {
                    self.detached
                        .resize(window_id, sz.width, sz.height, &gfx.device);
                }
            }
            WindowEvent::RedrawRequested => self.render_detached_window(window_id),
            // Any other event (pointer / keyboard / focus): repaint ONLY if egui
            // asked to, so an idle detached window does not spin. The per-frame live
            // refresh is driven from `on_emu_frame`, not from here.
            _ => {
                if repaint {
                    self.detached.request_redraw(window_id);
                }
            }
        }
    }

    /// v3.8.2 (S3.6) — do the file work the panels asked for since the last call, and
    /// what follows from it. From `about_to_wait`, before the game changes, and when
    /// the loop has ended: no pass is running there and nothing holds the emulator
    /// lock.
    #[cfg(not(target_arch = "wasm32"))]
    fn run_after_ui(&mut self) {
        use crate::after_ui::{Choosers, forget_outcomes, is_queued, is_unsettled, run, settle};
        // An answer in the Ghost Race window saves or removes a file as well. It needs
        // more than the panels, so it is not in the queue, but its time is the same.
        self.race_settle_answer();
        // Nobody would be there to answer one.
        let choosers = if self.should_exit {
            Choosers::Drop
        } else {
            Choosers::Open
        };
        let mut settled = false;
        // What follows can be a save of the settings, and is done here too.
        while is_unsettled() || is_queued() {
            if is_queued() {
                let proxy = self.event_proxy.clone();
                let wake = move || {
                    if let Some(proxy) = &proxy {
                        // An error means the loop has ended, and with it the window.
                        let _ = proxy.send_event(AppEvent::FileWorkDone);
                    }
                };
                run(
                    choosers,
                    || self.save_config().map_err(|e| e.to_string()),
                    wake,
                );
            }
            if !is_unsettled() {
                continue;
            }
            if let Some(debugger) = self.debugger.as_mut() {
                settled = true;
                let mut emu = self.emu.lock();
                settle(&mut debugger.panels(&mut self.config, emu.nes.as_mut()));
            } else {
                forget_outcomes();
            }
        }
        if settled {
            if let Some(gfx) = self.gfx.as_ref() {
                gfx.window.request_redraw();
            }
            self.detached.request_redraw_all();
        }
    }

    /// The loop has ended, and with it `about_to_wait`: write what is still queued, a
    /// setting that was being dragged when the program was closed, and what the player
    /// has chosen a file for. That last is waited for, though not for ever.
    #[cfg(not(target_arch = "wasm32"))]
    fn write_what_is_left(&mut self) {
        const LIMIT: Duration = Duration::from_secs(20);
        self.should_exit = true;
        self.ui.save_unsaved_settings(&self.config);
        if let Some(debugger) = self.debugger.as_mut() {
            debugger.save_changes();
        }
        self.run_after_ui();
        let left = crate::after_ui::wait_for_accepted(LIMIT);
        if left > 0 {
            use std::io::Write as _;
            let _ = writeln!(
                std::io::stderr(),
                "rustynes: {left} file(s) were still being written after {} s; check them",
                LIMIT.as_secs()
            );
        }
        self.run_after_ui();
    }

    /// Render one detached tool window: lock the emulator, then re-run the single
    /// target panel into that window's own egui context/surface.
    fn render_detached_window(&mut self, window_id: WindowId) {
        let Some(target) = self.detached.panel_of(window_id) else {
            return;
        };
        // Bind disjoint `self` fields to locals so the borrow checker sees the
        // detached-manager render (`&mut self.detached`) and the panel body's
        // borrows (`self.debugger` / `self.config` / `self.emu`) as non-overlapping.
        let Some(gfx) = self.gfx.as_ref() else {
            return;
        };
        let device = &gfx.device;
        let queue = &gfx.queue;
        let Some(dbg) = self.debugger.as_mut() else {
            return;
        };
        let config = &mut self.config;
        // Phase 1 — run the panel UI while holding the emulator lock (the panel body
        // borrows `&mut Nes`). The lock is scoped to JUST this block.
        let prepared = {
            let mut emu = self.emu.lock();
            let mut nes = emu.nes.as_mut();
            self.detached.render_ui(window_id, |ui| {
                dbg.render_detached_body(ui, target, nes.as_deref_mut(), config);
            })
        };
        // Phase 2 — paint + present with the emulator lock RELEASED, so the
        // vsync-blocking present never stalls the emulation thread (this is the fix
        // for the "slows to a crawl, worse per detached window" report).
        if let Some(prepared) = prepared {
            self.detached.present(window_id, device, queue, prepared);
        }
    }

    /// Reconcile the open detached windows against the debugger's detached-panel
    /// set: open a real OS window for each newly-detached panel and close the
    /// window of any panel that was reattached. Cheap and idempotent; called once
    /// per event-loop iteration from [`ApplicationHandler::about_to_wait`].
    fn reconcile_detached(&mut self, event_loop: &ActiveEventLoop) {
        // FAST PATH (perf): this runs on EVERY `about_to_wait` iteration — which in
        // the wall-clock `Poll` regime is a tight spin — so it must not allocate when
        // nothing changed, which is essentially always. Compare set sizes and
        // membership without building anything; only the rare real transition
        // (a panel just detached or reattached) falls through to the slow path.
        match self.debugger.as_ref() {
            Some(dbg) => {
                let want = dbg.detached_panels();
                if want.len() == self.detached.len() && self.detached.all_panels_in(want) {
                    return;
                }
            }
            // No debugger: nothing can be detached, so just close any strays.
            None => {
                if self.detached.is_empty() {
                    return;
                }
            }
        }

        let desired: Vec<&'static str> = self
            .debugger
            .as_ref()
            .map_or_default(|d| d.detached_panels().iter().copied().collect());
        // Open windows for panels detached since the last reconcile.
        //
        // On failure the panel is REATTACHED rather than left pending. Without
        // that, `id` stays in the debugger's detached set while `has_panel(id)`
        // stays false, so this loop retries the failing create on every single
        // `about_to_wait` iteration — thousands of times a second, each one
        // writing a line to stderr. Dropping it back to docked degrades to the
        // pre-v2.3.0 behaviour (the panel still works, just in-window), reports
        // once, and cannot spin.
        let mut failed: Vec<&'static str> = Vec::new();
        for &id in &desired {
            if !self.detached.has_panel(id) {
                let (title, default_size) = crate::debugger::detached_window_meta(id);
                // Prefer the size captured from the docked window at detach time
                // (exact match); fall back to the per-panel default.
                let size = crate::debugger::take_detached_size(id).unwrap_or(default_size);
                let refresh = crate::debugger::detached_refresh(id);
                if let Some(gfx) = self.gfx.as_ref()
                    && let Err(e) = self
                        .detached
                        .create(event_loop, gfx, id, title, size, refresh)
                {
                    eprintln!(
                        "rustynes: failed to open detached window for '{id}': {e} \
                         (panel stays docked)"
                    );
                    failed.push(id);
                }
            }
        }
        if !failed.is_empty()
            && let Some(dbg) = self.debugger.as_mut()
        {
            for id in failed {
                dbg.detached_panels_mut().remove(id);
            }
        }
        // Close windows for panels reattached since the last reconcile.
        for id in self.detached.detached_ids() {
            if !desired.contains(&id) {
                self.detached.close_by_panel(id);
            }
        }
    }
}

impl ApplicationHandler<AppEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gfx.is_some() {
            return;
        }
        // Window + GPU surface.
        let window = match self.create_window(event_loop) {
            Ok(w) => w,
            Err(e) => {
                eprintln!("rustynes: failed to create window: {e}");
                event_loop.exit();
                return;
            }
        };
        // v1.3.0 Sprint 1.4 — `Gfx::new` is async so the same path
        // works on wasm32. Native drives it to completion via
        // `pollster::block_on` and continues synchronously; wasm32
        // spawns the future and delivers the result back through the
        // `EventLoopProxy<AppEvent>` (handled in `user_event`).
        #[cfg(not(target_arch = "wasm32"))]
        match pollster::block_on(Gfx::new(
            window,
            &self.config.graphics.present_mode,
            self.config.graphics.max_frame_latency,
            self.config.ui.pixel_aspect_correction,
            self.config.graphics.hide_overscan,
        )) {
            Ok(gfx) => self.on_gfx_ready(gfx, event_loop),
            Err(e) => {
                eprintln!("rustynes: failed to init wgpu: {e}");
                event_loop.exit();
            }
        }
        #[cfg(target_arch = "wasm32")]
        if let Some(proxy) = self.proxy.clone() {
            let present_mode = self.config.graphics.present_mode.clone();
            let max_frame_latency = self.config.graphics.max_frame_latency;
            let par_correction = self.config.ui.pixel_aspect_correction;
            let hide_overscan = self.config.graphics.hide_overscan;
            wasm_bindgen_futures::spawn_local(async move {
                match Gfx::new(
                    window,
                    &present_mode,
                    max_frame_latency,
                    par_correction,
                    hide_overscan,
                )
                .await
                {
                    Ok(gfx) => {
                        let _ = proxy.send_event(AppEvent::GfxReady(Box::new(gfx)));
                    }
                    Err(e) => {
                        web_sys::console::error_1(
                            &format!("rustynes: wgpu init failed: {e}").into(),
                        );
                        crate::wasm_io::no_graphics();
                    }
                }
            });
        }
    }

    /// wasm32 — async `Gfx` + browser ROM bytes arrive here.
    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::GfxReady(gfx) => {
                self.on_gfx_ready(*gfx, event_loop);
                // v2.9.7 "Tandem" — flush the browser battery record when the
                // page is hidden. Once: the graphics context is built once.
                #[cfg(target_arch = "wasm32")]
                self.install_battery_page_hide_flush();
            }
            AppEvent::RomLoaded(bytes, mut file) => {
                // v3.6.0 — a picked or dropped `.zip` is unpacked first, as the
                // desktop's File -> Open has done since v1.2.0. The browser
                // hands over bytes with no name, so the archive is recognised by
                // its signature (`rom_archive::is_zip`). An archive with nothing
                // loadable in it is reported and the running game is left alone,
                // as a refused drop is.
                let bytes = match crate::rom_archive::unpack_for_web(bytes) {
                    Ok((rom, name)) => {
                        if let Some(name) = name {
                            #[cfg(target_arch = "wasm32")]
                            web_sys::console::log_1(&wasm_bindgen::JsValue::from_str(&format!(
                                "loaded {name} from the archive"
                            )));
                            self.ui.set_status(crate::ui_shell::StatusMessage::new(
                                format!("Loaded {name} from archive"),
                                egui::Color32::from_rgb(120, 200, 120),
                                std::time::Duration::from_secs(3),
                            ));
                            file = name;
                        }
                        rom
                    }
                    Err(msg) => {
                        #[cfg(target_arch = "wasm32")]
                        web_sys::console::warn_1(&wasm_bindgen::JsValue::from_str(&msg));
                        self.ui.set_status(crate::ui_shell::StatusMessage::new(
                            msg,
                            egui::Color32::from_rgb(230, 90, 90),
                            std::time::Duration::from_secs(5),
                        ));
                        return;
                    }
                };
                // v3.8.3 — the game there is goes on if this one does not start, so its
                // image and name are kept until then. They were replaced at once: what
                // reads them later (the disassembler, a ROM edit, the reload after
                // netplay) then worked on a file that was never the game.
                let before = (
                    std::mem::replace(&mut self.rom_bytes, bytes),
                    std::mem::replace(&mut self.rom_label, file),
                );
                // v2.3.7 — apply the per-game database's header corrections
                // BEFORE `start_nes` hands the bytes to `Nes::from_rom`, which
                // is the only moment the header still matters.
                //
                // This arm is the browser's ONLY ROM entry point, and until now
                // it did none of this: the helper it needed was `cfg`-gated off
                // wasm because its second stage (the `<rom>.json` overlay) reads
                // a filesystem, so the first stage — a compiled-in table that
                // needs nothing — went with it. The native File-menu and CLI
                // paths both correct the header; the web demo did not.
                //
                // Only the database stage runs here. The overlay stage has no
                // meaning in a browser (there is no `<rom>.json` to find), so it
                // is not a gap, and `apply_load_time_header_overrides` stays
                // native-only for that reason alone.
                // The returned CRC is discarded because nothing stacks on it
                // here (the overlay stage is native-only).
                //
                // `None` MUST NOT abort the load. It means "not a parseable iNES
                // image", and that includes the formats this arm legitimately
                // goes on to load: `rom_crc32` requires the `NES\x1A` magic, so
                // an FDS disk (`FDS\x1A`) returns `None` and is then handled by
                // `start_nes`'s wasm FDS branch. Treating `None` as a failure
                // would make the browser refuse every FDS image. A genuinely
                // malformed cartridge is rejected by `Nes::from_rom` below, with
                // a better message than this stage could produce.
                // `let _` is deliberate, and it is what clippy permits: an
                // explicit `match`/`if let` on this was tried and rejected by
                // `clippy::single_match` (the enforced gate), which is right --
                // there is genuinely nothing to do in either arm.
                //
                // `None` MUST NOT abort the load. `rom_crc32` requires the
                // `NES\x1A` magic, so an FDS disk (`FDS\x1A`) returns `None` and
                // is then handled by `start_nes`'s wasm FDS branch. Treating it
                // as failure would make the browser refuse every FDS image. A
                // genuinely malformed cartridge is rejected by `Nes::from_rom`
                // below, with a better message than this stage could produce.
                let _ = apply_game_db_header_overrides(&mut self.rom_bytes);
                // Match the AudioContext's actual sample rate (set up
                // by `wasm_winit::start`'s file-picker gesture) so the
                // APU output needs no resampling. Falls back to
                // 44.1 kHz if audio init failed. The `wasm_audio`
                // module only exists on wasm32; this arm is only ever
                // reached there (native never sends a user event), but
                // it's compiled on both, so gate the calls.
                #[cfg(target_arch = "wasm32")]
                let sr = {
                    crate::wasm_audio::clear_ring();
                    crate::wasm_audio::sample_rate().unwrap_or(44_100)
                };
                #[cfg(not(target_arch = "wasm32"))]
                let sr = 44_100;
                let started = self.start_nes(sr, event_loop);
                #[cfg(target_arch = "wasm32")]
                let bios = self.fds_bios_bytes.is_some();
                #[cfg(not(target_arch = "wasm32"))]
                let bios = true;
                let waiting = if started {
                    None
                } else {
                    let refused = (
                        std::mem::replace(&mut self.rom_bytes, before.0),
                        std::mem::replace(&mut self.rom_label, before.1),
                    );
                    let waits = is_fds_image(&refused.0) && !bios;
                    let said = if waits {
                        "This disk needs the FDS BIOS: choose disksys.rom above, and it starts"
                            .to_string()
                    } else {
                        format!("{} could not be loaded", refused.1)
                    };
                    self.ui.set_status(StatusMessage::error(said));
                    waits.then_some(refused)
                };
                #[cfg(target_arch = "wasm32")]
                {
                    self.disk_without_bios = waiting;
                }
                #[cfg(not(target_arch = "wasm32"))]
                drop(waiting);
                // The browser netplay lobby is NOT opened here. It used to be:
                // loading a ROM force-opened it on every wasm session, so the
                // pane appeared unbidden the moment a game started. The stated
                // reason was that the WebRTC handshake needs the ROM hash --
                // true, and an argument for *enabling* the menu entry once a ROM
                // is loaded, not for opening a window nobody asked for. It was
                // also the only way to reach the lobby at all, because the
                // Netplay menu item was `cfg(not(wasm32))`; that is fixed in
                // `ui_shell.rs`, so the lobby is now opened the same way every
                // other panel is.
            }
            AppEvent::MovieLoaded(bytes) => {
                // v1.6.0 Sprint 4 — uploaded `.rnm` movie bytes (wasm32).
                // Native never sends this event; gate the call so the
                // method is only referenced where it's compiled.
                #[cfg(target_arch = "wasm32")]
                self.start_movie_from_bytes(&bytes);
                #[cfg(not(target_arch = "wasm32"))]
                let _ = bytes;
            }
            AppEvent::FdsBiosLoaded(bytes) => {
                // v2.2.0 — uploaded FDS BIOS bytes (wasm32). Native never
                // sends this event (it prompts via rfd instead).
                #[cfg(target_arch = "wasm32")]
                self.set_fds_bios_wasm(bytes, event_loop);
                #[cfg(not(target_arch = "wasm32"))]
                let _ = bytes;
            }
            // v2.8.0 Phase 5 increment 3 — the emulation thread produced a
            // frame: do the winit-side housekeeping + request a redraw.
            #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
            AppEvent::EmuFrame => self.on_emu_frame(),
            #[cfg(not(target_arch = "wasm32"))]
            AppEvent::RaceJobDone => self.race_tick(),
            #[cfg(not(target_arch = "wasm32"))]
            // `about_to_wait` follows, and settles it.
            AppEvent::FileWorkDone => {}
        }
    }

    // Event-loop dispatch is naturally branchy; the retroachievements
    // feature's extra cfg arms tip cognitive_complexity one over the
    // threshold on that build flavour.
    #[allow(clippy::too_many_lines, clippy::cognitive_complexity)]
    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        // v2.3.0 "Datum II" — a detached tool window owns its own egui stack +
        // surface, so route its events to the detached manager and never fall
        // through to the main window's handler.
        #[cfg(not(target_arch = "wasm32"))]
        if self.detached.contains_window(window_id) {
            self.handle_detached_window_event(window_id, &event);
            return;
        }
        #[cfg(target_arch = "wasm32")]
        let _ = window_id;
        // Forward to the debugger overlay first; if it consumed the event
        // (e.g. egui textbox focus) we still let the system bindings see
        // it so global hotkeys keep working.
        let egui_consumed =
            if let (Some(debugger), Some(gfx)) = (self.debugger.as_mut(), self.gfx.as_ref()) {
                debugger.on_window_event(gfx.window.as_ref(), &event)
            } else {
                false
            };

        // v1.0.0 (BUG-1) — native redraw pump. The frame loop is a
        // self-sustaining produce -> `EmuFrame` -> `request_redraw` ping-pong;
        // when paused (or pre-ROM idle) the emu thread parks and stops sending
        // `EmuFrame`, so no redraw is ever re-armed. egui only repaints inside
        // `RedrawRequested`, so without this an input event (e.g. clicking
        // "Resume") would never reach the shell. Pump a redraw whenever egui
        // wants to repaint after processing this event. wasm self-arms its rAF
        // loop, so this is native-only.
        #[cfg(not(target_arch = "wasm32"))]
        if let (Some(debugger), Some(gfx)) = (self.debugger.as_ref(), self.gfx.as_ref())
            && debugger.egui_wants_repaint()
        {
            gfx.window.request_redraw();
        }

        match event {
            WindowEvent::CloseRequested => self.quit(event_loop),
            WindowEvent::Resized(size) => {
                if let Some(gfx) = &mut self.gfx {
                    gfx.resize(size.width, size.height);
                }
                #[cfg(not(target_arch = "wasm32"))]
                {
                    self.window_size = (size.width.max(1), size.height.max(1));
                }
            }
            #[cfg(not(target_arch = "wasm32"))]
            WindowEvent::CursorMoved { .. } | WindowEvent::MouseInput { .. } => {
                self.pointer_event(&event);
            }
            WindowEvent::DroppedFile(path) => {
                // Native filesystem drag-and-drop. winit's web backend never
                // delivers this event; the browser builds listen for the DOM
                // `drop` event themselves (v3.5.0, `crate::drop_route`).
                #[cfg(not(target_arch = "wasm32"))]
                {
                    // Accept any path with a `.nes` / `.fds` / `.unf` / `.unif`
                    // extension (case-insensitive). v2.2.0 added `.fds`; v1.6.0
                    // (E2) added the UNIF container. v3.5.0: the list lives in
                    // `drop_route::is_rom_name`, shared with the browser drop.
                    let name = path.file_name().map_or_default(|n| n.to_string_lossy());
                    // v3.5.0 (`FE-04`): a Multi-Disk bundle drops like a ROM
                    // (desktop only; the browser has no paths to resolve).
                    let ok = crate::drop_route::is_rom_name(&name)
                        || crate::bundle::is_bundle_path(&path);
                    if ok {
                        self.load_rom_from_path(&path);
                    } else {
                        eprintln!(
                            "rustynes: ignored dropped file (not a .nes / .fds image): {}",
                            path.display()
                        );
                    }
                }
                #[cfg(target_arch = "wasm32")]
                let _ = path;
            }
            WindowEvent::KeyboardInput { event, .. } => {
                // v3.8.3 — a key let go is let go, whatever has the keyboard by then. A
                // window that opened while it was down swallowed the release, and the
                // button stayed held until the key was pressed again.
                if event.state == winit::event::ElementState::Released {
                    if let Some(action) = self.game_key(event.physical_key, event.state) {
                        self.dispatch_sys_action(action, event_loop);
                    }
                    return;
                }
                // If the debugger is capturing a key for rebinding, route
                // every key press there and skip emulator input.
                let dbg_capturing = self
                    .debugger
                    .as_ref()
                    .is_some_and(DebuggerOverlay::wants_keyboard);
                if dbg_capturing {
                    return;
                }
                // v1.0.0 — when the shell is interacting with this key, do NOT
                // also drive the NES controller / system hotkeys from it. The
                // always-on shell is interactive even with the debugger overlay
                // hidden. Three independent gates:
                //   - `wants_egui_input`: a settings text field is focused (the
                //     PREVIOUS-frame state — kept for the focused-field steady
                //     state).
                //   - (BUG-5) `shell_is_capturing`: an egui MENU / popup / modal
                //     is open. A dropped menu has no focused text widget, so the
                //     gate above misses it — arrows/Z/X/Enter would otherwise
                //     drive the NES while the menu is down.
                //   - (BUG-6) `egui_consumed`: THIS event was claimed by egui
                //     this frame. `wants_egui_input` reflects the previous
                //     `ctx.run`, so the first keystroke into a freshly-focused
                //     field is still false there; the current-event flag closes
                //     that one-frame leak.
                let shell_window_open = self.ui.show_settings_window
                    || self.ui.show_about
                    || self.ui.show_shortcuts
                    || self.ui.show_welcome
                    || self.ui.leave.is_some();
                // v1.5.0 "Lens" Workstream I2 — split the "egui is busy" gate into
                // two distinct levels:
                //   - `text_input`: a real text widget has keyboard focus (a
                //     settings field, the Lua console, a search box, ...) OR a
                //     modal shell window is open. Here NOTHING reaches the
                //     emulator — neither the NES controller nor global hotkeys —
                //     because the keystroke is genuinely text the user is typing.
                //   - `egui_busy`: egui passively consumed the key (e.g. `Tab`,
                //     which egui claims for menu-bar / widget focus navigation) or
                //     a menu/popup is merely dropped. Here the NES controller is
                //     still suppressed (a key under an open menu must not drive the
                //     pad), but GLOBAL HOTKEYS MUST STILL FIRE — this is the I2 bug
                //     fix: `Tab` (Fast Forward) and `\` (Frame Advance) were eaten
                //     by egui's focus navigation before ever reaching the hotkey
                //     path. We now route them through `handle_system_key` (system
                //     bindings only — never the per-player NES maps).
                let text_input = shell_window_open
                    || self
                        .debugger
                        .as_ref()
                        .is_some_and(DebuggerOverlay::wants_egui_input);
                let egui_busy = egui_consumed
                    || self
                        .debugger
                        .as_ref()
                        .is_some_and(DebuggerOverlay::shell_is_capturing);
                if text_input {
                    return;
                }
                if egui_busy {
                    // System hotkeys only (FF / Frame Advance / save-state / ...).
                    // No NES controller bits, no Family BASIC matrix update.
                    let action = self
                        .input
                        .handle_system_key(event.physical_key, event.state);
                    if let Some(act) = action {
                        self.dispatch_sys_action(act, event_loop);
                    }
                    // Publish the (possibly changed) held-key state for the emu
                    // thread, but do NOT latch NES controller input from this key.
                    #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
                    self.publish_shared_input();
                    return;
                }
                // BUG-6 — reaching here means this key was NOT claimed by egui as
                // text input, so the NES controller may latch it.
                if let Some(act) = self.game_key(event.physical_key, event.state) {
                    self.dispatch_sys_action(act, event_loop);
                }
            }
            WindowEvent::Focused(focused) => {
                if !focused {
                    self.let_go_of_everything();
                }
                // Pause-on-focus-loss (opt-in): auto-pause when the window
                // loses focus and auto-resume when it regains focus. Never
                // fights a manual user pause (only auto-resume what auto-pause
                // paused), and never auto-pauses during a netplay session
                // (stalling the rollback loop would desync the peer).
                if self.config.ui.pause_on_focus_loss && !self.netplay_is_active() {
                    if focused {
                        if self.auto_paused {
                            self.auto_paused = false;
                            self.set_paused(false);
                        }
                    } else if !self.ui.paused {
                        self.set_paused(true);
                        // `set_paused` refuses during netplay (guarded above)
                        // — only mark the auto-pause if it actually took.
                        self.auto_paused = self.ui.paused;
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                // v1.3.0 Workstream B (B1) — timestamp the display-refresh
                // SIGNAL here, at the instant this RedrawRequested fired, and
                // feed THAT to `record_presented` on a successful present below
                // (not `Instant::now()` taken after `surface.present()` returns).
                // The post-present timestamp folded GPU-submit + vsync-gate +
                // coalesced-RedrawRequested jitter into the "Presented" series —
                // the cause of the panel "bottoming out then rushing to catch
                // up" while "Produced" stayed flat. The redraw signal is the
                // display's own refresh tick, so present-to-present deltas now
                // measure the display cadence. (Still recorded only on an actual
                // present — the Ok arm — so a skipped/early-returned redraw is
                // not counted as a presented frame.)
                let redraw_signal = Instant::now();
                // v3.8.1 — on the web, size the surface to the canvas before
                // drawing. The surface is configured once when `Gfx` arrives
                // (from `inner_size()`, 1x1 while the canvas has no layout yet),
                // and the `Resized` that would correct it does not come: winit
                // applies the `request_inner_size` CSS size itself, so its
                // resize observer sees no change to report. The canvas then
                // stayed 1x1 (wgpu sets its drawing buffer from the surface
                // configuration), and every frame was drawn into one pixel and
                // stretched over 768x720, a flat grey with no picture (seen in
                // Chrome, 2026-12-21: one `configure`, `canvas.width = 1`, no
                // second). A comparison per redraw is two integer compares;
                // `resize` runs only when the sizes differ.
                #[cfg(target_arch = "wasm32")]
                if let Some(gfx) = self.gfx.as_mut() {
                    let size = gfx.window.inner_size();
                    if size.width > 0
                        && size.height > 0
                        && (size.width, size.height) != (gfx.config.width, gfx.config.height)
                    {
                        gfx.resize(size.width, size.height);
                    }
                }
                // v2.3.3 — CPU time at the same instant, so the `rwork` span can
                // be split into computation vs time spent off-CPU.
                #[cfg(not(target_arch = "wasm32"))]
                let cpu_at_signal = Self::thread_cpu_now_ns();
                #[cfg(not(target_arch = "wasm32"))]
                let cpu_at_dispatch: Option<u64>;
                // v2.3.3 — refresh calibration. Both calls are cheap
                // early-returns once an estimate has settled (or immediately
                // and forever off Wayland, where `presentation_clock` is
                // `None`). Deliberately here rather than after the present:
                // the request must be in flight before the compositor commits
                // this frame, and `poll` only drains what winit's socket reads
                // have already delivered, so neither blocks.
                // Split into three statements so the `&mut self.presentation_clock`
                // borrow ends before `resolve_pacing` needs `&mut self`.
                #[cfg(not(target_arch = "wasm32"))]
                let hz = self.presentation_clock.as_mut().and_then(|clock| {
                    clock.request_feedback();
                    clock.poll()
                });
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(hz) = hz {
                    eprintln!("rustynes: compositor reports a {hz:.3} Hz display refresh.");
                    self.dsync.measured_hz = Some(hz);
                    // Re-resolve ONCE, on success. `poll` answers exactly once
                    // per session, so the regime cannot oscillate — the failure
                    // mode that made the previous, retry-based attempt worse
                    // than leaving pacing alone.
                    self.resolve_pacing();
                }
                // Drained AFTER `poll`, because `poll` is what dispatches the
                // Wayland queue — draining earlier would read a buffer this
                // frame had not filled yet. Empty unless the trace is on.
                #[cfg(not(target_arch = "wasm32"))]
                let scanouts = self
                    .presentation_clock
                    .as_mut()
                    // Via the platform-neutral shim, not the Wayland module
                    // directly — that indirection is the whole point of
                    // `presentation_clock` and this call site must stay
                    // target-agnostic.
                    .map_or_else(
                        Vec::new,
                        crate::presentation_clock::PresentationClock::drain_scanouts,
                    );
                #[cfg(not(target_arch = "wasm32"))]
                self.perf_logger.record_scanouts(&scanouts);
                // v2.3.3 — the compositor's clock domain, recorded HERE rather
                // than in the header, because at header-writing time the
                // Wayland registry has not answered yet and the id is still
                // `None` (see `PerfLogger::note_clock_id`). By the first drain
                // the `wp_presentation` global is necessarily bound — the
                // scanouts came through it — so the id is available. Costs one
                // `bool` test per redraw after the single write.
                #[cfg(not(target_arch = "wasm32"))]
                self.perf_logger.note_clock_id(
                    self.presentation_clock
                        .as_ref()
                        .and_then(crate::presentation_clock::PresentationClock::clock_id),
                );
                // Native: rendering is decoupled from emulation — this
                // branch only presents the most recent framebuffer.
                // Emulator advance happens in `about_to_wait` on a
                // wall-clock schedule, so a 144 Hz monitor can re-present
                // the same frame multiple times without speeding the NES
                // up (which is what the old "run a frame per redraw" loop
                // did wrong).
                //
                // wasm32: this branch is the rAF-driven heartbeat. winit's
                // web backend delivers `RedrawRequested` on
                // `requestAnimationFrame`, so we advance the emulator here
                // (display-refresh synced — the fix for the Pages stutter)
                // and then present. `pace_and_produce_wasm` re-arms the
                // next rAF via `request_redraw()`.
                #[cfg(target_arch = "wasm32")]
                self.pace_and_produce_wasm();

                // v2.3.3 — total time this redraw spends BLOCKED on the
                // emulator mutex, summed over EVERY acquisition in the measured
                // window. Subtracted out of render work so that series means
                // work alone; see `EmuHandle::lock_timed`.
                //
                // Declared HERE, at the top of the window, not just before the
                // render branches: `display_sync_produce`, `pump_scripts` and
                // `pump_watchpoints` below each acquire the mutex too, and the
                // first version of this accumulator started after them. It
                // therefore under-reported, which matters because the
                // conclusion drawn from `rlock` was that the winit thread does
                // not block — a conclusion an incomplete measurement cannot
                // support. Caught in review on PR #358.
                //
                // Deliberately NOT cfg-gated even though only the native build
                // reads it: the acquisition sites are shared between native and
                // wasm, so gating the binding leaves those sites referencing a
                // name that does not exist on wasm (which broke both wasm
                // builds once already this release). Fully qualified because the
                // `Duration` import is itself native-only.
                let mut lock_wait = std::time::Duration::ZERO;
                // v2.3.9 item C — publish stamp of the frame this redraw will show.
                // Declared in the same scope as `lock_wait` and for the same reason:
                // it is set inside one render branch and consumed after the present,
                // so a narrower scope would not reach `record_redraw`. Set only on
                // the lock-free handoff path — the only path where a frame crosses a
                // thread boundary and can therefore wait.
                //
                // Deliberately UNANNOTATED. The type comes from `take_into`,
                // which returns `web_time::Instant` — the crate's Instant
                // everywhere in this file. Writing `Option<std::time::Instant>`
                // here compiles only because `web_time` re-exports std's type on
                // native, and this line is native-only; naming std's type would
                // be a second, coincidentally-equal spelling of one thing.
                // (Review on #412 proposed the inference form. Its stated reason
                // was that the annotation fails to build — it does not — but the
                // suggestion is right for this reason instead.)
                #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
                let mut present_stamp = None;

                // v2.8.0 Phase 2 — display-sync regime (native): produce
                // exactly one emulated frame per redraw, BEFORE presenting.
                #[cfg(not(target_arch = "wasm32"))]
                self.display_sync_produce(&mut lock_wait);

                // v1.1.0 beta.3 (Workstream E) — pump the Lua engine for this
                // redraw (after the frame is produced, before present), so its
                // overlay draws are ready for the egui pass below.
                #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
                self.pump_scripts(&mut lock_wait);

                // v2.3.3 F12 — the debugger Watch-panel replay used to run HERE,
                // once per redraw, taking the emulator mutex unconditionally.
                // Two things were wrong with that. It was the dominant source of
                // winit-thread lock contention (`rlock` p95 8.7 ms against an
                // 8.334 ms refresh period — enough to miss the refresh, which is
                // how 34.7% of frames ended up displayed for the wrong
                // duration). And at divisor 2 there are two redraws per produced
                // frame, so it REPLAYED EACH FRAME'S LOGS TWICE.
                //
                // It now runs from `post_produce_housekeeping`, inside the lock
                // that path already holds — once per produced frame, which is
                // both the correct cadence for per-frame telemetry and zero
                // additional acquisitions on the redraw path.

                // v2.8.0 Phase 3 — the renderer presents `present_fb` (the
                // harvested per-frame framebuffer; with run-ahead it is the
                // VISIBLE future frame while `nes` holds the persistent
                // one). Backfill once if a redraw arrives before the first
                // produce; afterwards this never allocates (the historical
                // per-render `to_vec()` is gone).
                //
                // v2.8.0 Phase 5 — lock policy: when the debugger overlay is
                // VISIBLE its egui pass needs `&mut Nes`, so the emu lock is
                // held across the render (acceptable while actively
                // debugging). When HIDDEN — the common path — the presented
                // framebuffer is copied into the App staging buffer under a
                // brief lock that is DROPPED before the GPU encode +
                // present, so Fifo vsync backpressure can never block the
                // emulation side of the lock.
                // v1.0.0 — the egui pass now runs EVERY frame so the always-on
                // UX shell (menu bar / status bar / settings / modals) draws
                // whether or not the debugger overlay is toggled on. The shell
                // build closure never touches the emu lock; the conditional
                // debugger panels (which DO read `nes`) only build when the
                // overlay is visible.
                //
                // Lock policy is unchanged from v2.8.0 Phase 5: a VISIBLE
                // overlay holds the lock across the render (its panels need
                // `&mut Nes`); the common HIDDEN path copies the framebuffer
                // into the App staging buffer under a brief lock that is DROPPED
                // before the GPU encode + present.
                let dbg_visible = self
                    .debugger
                    .as_ref()
                    .is_some_and(DebuggerOverlay::is_visible);

                // The shell's status bar + menu IA need a snapshot of core
                // facts (rom loaded, fps, disk sides, Vs flag, mapper / region
                // labels). Capture them under a brief lock BEFORE the egui pass
                // so the build closure never re-locks. The owned `String`s live
                // in locals that outlive `shell_frame` (which borrows them).
                let (facts, fps, mapper_name, movie_recording, movie_playing, lag_frames) = {
                    let emu = self.emu.lock();
                    (
                        emu.game_facts(),
                        emu.current_fps(),
                        // v2.3.3 F3 — read the name cached at ROM load rather than
                        // rebuilding it from `mapper_info()` here. See
                        // `EmuCore::mapper_name`.
                        emu.mapper_name.clone(),
                        emu.movie.is_recording(),
                        emu.movie.is_playing(),
                        // v1.7.0 H4 — running lag-frame tally (independent of `nes`).
                        emu.lag_frames(),
                    )
                };
                let rom_loaded = facts.is_some();
                let mapper_label = if rom_loaded {
                    mapper_name
                } else {
                    String::new()
                };
                let netplay_active = self.netplay_is_active();
                if let Some(debugger) = self.debugger.as_mut() {
                    debugger.set_timeline_owned(netplay_active || movie_recording || movie_playing);
                }
                // v3.7.4 (IN-3) — the Data Recorder's transport for the menu.
                let (tape, saving_is_off) = {
                    let emu = self.emu.lock();
                    let tape = emu.nes.as_ref().and_then(Nes::tape_mode);
                    (tape, emu.saving_is_off())
                };
                let run_ahead = crate::runahead::depth_here(self.config.input.run_ahead);
                // Keep the shell's save-slot mirror in sync with the app's.
                self.ui.active_slot = self.active_save_slot;
                // v3.5.0 (`FE-04`) — the open Multi-Disk bundle's names.
                let (bundle_side_names, bundle_slots, bundle_slot) = self.bundle_menu_facts();
                let shell_frame = crate::ui_shell::ShellFrame {
                    rom_label: &self.rom_label,
                    rom_loaded,
                    cabinet: facts.is_some_and(|f| f.cabinet),
                    fps,
                    netplay_active,
                    disk_sides: facts.map_or(0, |f| f.disk_sides),
                    inserted_disk_side: facts.and_then(|f| f.inserted_disk_side),
                    disk_side_names: &bundle_side_names,
                    bundle_slots: &bundle_slots,
                    bundle_slot,
                    vs_system: facts.is_some_and(|f| f.vs_system),
                    // v3.2.0 — a Datach cart (shows "Scan Barcode...").
                    barcode_reader: facts.is_some_and(|f| f.barcode_reader),
                    tape,
                    mapper_label: &mapper_label,
                    region_label: facts.map_or("", |f| f.region),
                    run_ahead,
                    speed: self.speed,
                    paused: self.ui.paused,
                    movie_recording,
                    movie_playing,
                    saving_is_off,
                    // v1.6.0 "Studio" Workstream G — A/V recording armed flag
                    // (drives the Tools menu Record/Stop label). Always false on
                    // wasm / builds without the `av-record` feature.
                    av_recording: self.av_recording_active(),
                    // v1.7.0 "Forge" G5 — HD-Pack Builder recording flag (drives
                    // the HD Pack menu Start/Stop label). Always false on wasm /
                    // builds without the `hd-pack` feature.
                    hd_pack_building: {
                        #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                        {
                            self.hd_pack_builder.is_some()
                        }
                        #[cfg(not(all(feature = "hd-pack", not(target_arch = "wasm32"))))]
                        {
                            false
                        }
                    },
                    fast_forwarding: self.input.fast_forward_held(),
                    // v1.5.0 I7 — RA readout for the status bar (None unless the
                    // feature is on AND logged in). v1.7.0 "Forge" beta.5 (#55) —
                    // the backtick-toggled `ui.ra_detail` flag selects the
                    // long-form line (name/score/rich-presence/trackers) over the
                    // compact one.
                    ra_status: self.debugger.as_ref().and_then(|d| {
                        if self.ui.ra_detail {
                            d.ra_status_long()
                        } else {
                            d.ra_status_line()
                        }
                    }),
                    // v1.7.0 "Forge" beta.5 (#55) — the netplay read-out moved
                    // from the retired toolbar HUD to the status bar.
                    netplay_detail: self
                        .debugger
                        .as_ref()
                        .and_then(DebuggerOverlay::netplay_status_line),
                    // v1.7.0 "Forge" H4 — surface the lag-frame count only while a
                    // ROM is loaded (no ROM ⇒ no meaningful tally ⇒ hidden).
                    lag_frames: rom_loaded.then_some(lag_frames),
                };

                let mut shell_out = crate::ui_shell::ShellOutput::default();
                // v2.3.3 — render-loop cost. `ui_cost` is only set on the
                // LOCKED branch (the one that builds the egui shell against
                // `&mut Nes`); the common hidden-overlay branch leaves it
                // `None` and only the GPU + total phases are recorded.
                #[cfg(not(target_arch = "wasm32"))]
                let mut ui_cost: Option<Duration> = None;
                // v3.7.1 (`T-FRONTEND-HIDDEN-REDRAW`): the lock-gap observation
                // is taken at the egui pass but RECORDED only once the frame is
                // known to have been presented, below: its question is the
                // debugger read's consistency with the PRESENTED frame, and a
                // skipped redraw (a hidden window) presents none.
                #[cfg(feature = "debug-hooks")]
                let mut lock_gap_sample: Option<bool> = None;
                // v1.0.0 — Save-States manager inputs, captured BEFORE the
                // render branches so the `extra` egui closure can render it
                // without re-locking the emu (the locked branch holds the
                // guard across the pass). Native-only.
                #[cfg(not(target_arch = "wasm32"))]
                // v2.9.7: `loaded_rom_sha256` so a Vs. DualSystem cabinet's
                // slots show in the grid too.
                let ss_sha: Option<[u8; 32]> =
                    self.emu.lock_timed(&mut lock_wait).loaded_rom_sha256();
                #[cfg(not(target_arch = "wasm32"))]
                let ss_dir: Option<PathBuf> = self.data_dir.clone();
                #[cfg(not(target_arch = "wasm32"))]
                let ss_slot = self.active_save_slot;
                #[cfg(not(target_arch = "wasm32"))]
                let race_osd = self.race_ui.osd.clone();
                // v3.8.3 — read here: not in the interface pass, nor under the core's lock.
                #[cfg(not(target_arch = "wasm32"))]
                self.save_states_ui.read_slots(ss_dir.as_deref(), ss_sha);
                // v1.4.0 E2 — the wasm Save-States grid needs only the active
                // slot + a rom-loaded flag (its slot data is held in the
                // `wasm_save_states` thread-local, populated by the async scan).
                #[cfg(target_arch = "wasm32")]
                let ss_slot_wasm = self.active_save_slot;
                #[cfg(target_arch = "wasm32")]
                let ss_game_wasm = self.emu.lock().loaded_rom_sha256();
                // v1.0.0 — render-branch selection: take the LOCKED branch (which
                // passes a live `&mut Nes` to the egui pass) when EITHER the deep
                // overlay is visible OR a tool panel that reads `nes` (Cheats) is
                // open. Otherwise take the staging branch (no `nes`). This keeps
                // the Cheats panel functional with the overlay off without ever
                // taking a SECOND emu lock inside the egui closure.
                // v2.1.2 F2.1 — a Vs. `DualSystem` cabinet never takes the
                // `needs_nes` (single-`Nes` debugger / HD) branch; it composes both
                // console screens in the common branch below. The debugger + HD are
                // scoped out in dual mode (ADR 0032).
                let needs_nes = !self.dual_mode
                    && (dbg_visible
                        || self
                            .debugger
                            .as_ref()
                            .is_some_and(DebuggerOverlay::any_nes_tool_open));
                // v1.1.0 beta.1 (T-110-A1) — snapshot the palette-index
                // framebuffer + phase only while the true composite `NES_NTSC`
                // filter is active (zero cost otherwise). v1.2.0 C2 — also when a
                // leading composite-rt pass is active in the shader stack.
                // v2.1.2 F2.2 — `want_index` gates the (expensive) palette-index
                // framebuffer copy; `want_phase` gates the (cheap `u8`) colour-
                // phase snapshot. They differ because LMP88959 needs the live
                // phase for dot-crawl but samples RGBA (no index), so a Lmp-only
                // stack wants the phase without the index upload.
                let (want_index, want_phase) = self.gfx.as_ref().map_or((false, false), |g| {
                    let idx = g.ntsc_bisqwit_active() || g.shader_stack_needs_index();
                    (idx, idx || g.shader_stack_needs_phase())
                });
                // The early-return arm guarantees both `gfx` and `debugger` are
                // `Some` in the later arms, but the `as_mut().expect(...)` must be
                // deferred into those arms: binding them up front would hold a
                // `&mut self.gfx` / `&mut self.debugger` borrow across the emu-lock
                // acquire + the `&mut self.config` / `&mut self.ui` borrows below.
                // So the guard-then-expect is intentional, not a redundant unwrap.
                // v2.3.3 F8 — bracket the GPU submission + present so WORK and
                // WAIT can be told apart. `total` alone cannot: under Fifo a
                // present that blocks until vblank is correct behaviour, and a
                // 16 ms `total` p95 reads identically whether the loop stalled
                // or simply waited. Render work is `rtot - rwait`.
                // Declared here, ASSIGNED in each render branch immediately
                // before the GPU call — everything between this point and there
                // (framebuffer copy, HD composite, the phase-1 egui build that
                // holds the emulator lock) is work, not waiting, and an
                // initialiser here would silently fold all of it into `rwait`.
                // That is exactly the defect the PR #357 review caught. Leaving
                // it uninitialised makes the compiler prove every path to
                // `record_redraw` sets it: add a third render branch without a
                // restart and this stops compiling rather than mis-measuring.
                #[cfg(not(target_arch = "wasm32"))]
                let t_present: Instant;
                #[allow(clippy::unnecessary_unwrap)]
                let render_result = if self.debugger.is_none() || self.gfx.is_none() {
                    // No overlay yet (pre-`resumed`): nothing to render.
                    return;
                } else if needs_nes {
                    // v1.7.1 (#154 review) — snapshot ALL HD-composite inputs into
                    // owned locals under a BRIEF lock, then DROP the guard before the
                    // CPU-heavy `comp.composite` runs (the frontend discipline: never
                    // hold the emu lock during heavy work — see docs/frontend.md). This
                    // scope mirrors the common `else` branch exactly; the only reason
                    // this branch later re-takes the lock is that the debugger pass
                    // needs a live `&mut Nes`, which the common branch does not.
                    // v2.3.9 item B — the emulator's cumulative cycle for the frame
                    // whose framebuffer this pass will copy.
                    //
                    // Read on ACQUIRING the lock, a few lines before the copy itself
                    // rather than at it. Equivalent, and worth stating why rather
                    // than leaving it to be re-derived: the emulator cannot advance
                    // while this guard is held, so every reading taken anywhere
                    // inside this scope names the same frame. The earlier wording
                    // said "at the moment the framebuffer is copied", which was
                    // close enough to be misleading — review on #409 asked, which
                    // means the next reader would have too.
                    //
                    // Declared outside the scope so it outlives the guard and can be
                    // compared at the egui pass; see `RenderPerf::record_lock_gap`.
                    #[cfg(feature = "debug-hooks")]
                    let cycle_at_fb: Option<u64>;
                    {
                        let mut guard = self.emu.lock_timed(&mut lock_wait);
                        let emu = &mut *guard;
                        #[cfg(feature = "debug-hooks")]
                        {
                            cycle_at_fb = emu.nes.as_ref().map(rustynes_core::Nes::cycle);
                        }
                        // Backfill the presented framebuffer into staging under the
                        // held lock (a ROM may or may not be loaded). The debugger
                        // panels read `nes` from the re-acquired lock below. v1.7.1
                        // (#3): bound `as_mut` so the HD-snapshot peeks (`peek_ppu` /
                        // `ppu_bus_peek` / `cpu_bus_peek` all take `&mut self`,
                        // side-effect-free) can run here; the framebuffer backfill
                        // reborrows it shared.
                        if let Some(nes) = emu.nes.as_mut() {
                            Self::backfill_present_fb(&mut emu.present_fb, nes);
                            self.present_staging.clear();
                            self.present_staging.extend_from_slice(&emu.present_fb);
                            if want_index {
                                self.present_index_staging.clear();
                                self.present_index_staging
                                    .extend_from_slice(nes.index_framebuffer());
                            }
                            if want_phase {
                                self.present_phase = nes.ntsc_phase();
                            }
                            // The HD-pack inputs, while the lock is held; the
                            // composite runs after it drops.
                            #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                            Self::snapshot_hd_inputs(
                                emu,
                                (
                                    self.hd_compositor.as_ref(),
                                    self.hd_pack_builder
                                        .as_ref()
                                        .is_some_and(crate::hdpack_builder::HdPackBuilder::active),
                                ),
                                &mut self.present_hd_tiles,
                                &mut self.present_chr_snapshot,
                                &mut self.present_watched_mem,
                                &mut self.present_bg_scroll,
                                &mut self.hd_shown,
                            );
                        } else {
                            Self::blank_present_staging(
                                &mut self.present_staging,
                                &mut self.present_index_staging,
                                want_index,
                            );
                        }
                        // `guard` drops here, releasing the emu lock BEFORE the
                        // CPU-heavy composite below.
                    }
                    // v1.7.1 (#154 review) — lock dropped: run the CPU-heavy HD
                    // composite off the captured snapshots, exactly like the common
                    // `else` branch. The `chr_peek` closure reads the local snapshot,
                    // so no `Nes` borrow is held; the `&mut self.hd_compositor` +
                    // `&self.present_*` borrows are disjoint from the emu lock.
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    let hd_dims = Self::composite_hd_frame(
                        self.hd_compositor.as_mut(),
                        (&self.present_staging, &self.present_hd_tiles),
                        &self.present_chr_snapshot,
                        &self.present_watched_mem,
                        self.present_bg_scroll,
                        &mut self.hd_shown,
                    );
                    // v1.7.0 "Forge" G5 — feed the HD-Pack BUILDER the same
                    // already-captured snapshots (the *native* framebuffer, the
                    // per-pixel tile-source, and the CHR snapshot). Output-only:
                    // it records distinct tiles + their native pixels and mutates
                    // nothing, so the present path stays byte-identical. Runs after
                    // the lock drops (CPU-heavy hashing) like the composite.
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    if let Some(builder) = self.hd_pack_builder.as_mut() {
                        let fetched = self.present_chr_snapshot.fetched();
                        builder.observe(&self.present_staging, &self.present_hd_tiles, fetched);
                    }
                    // v2.3.0 "Datum II" (perf) — the emulator lock is NOT taken here.
                    // It is acquired below, scoped to phase 1 (the egui UI build, the
                    // only part needing `&mut Nes`) and released before phase 2 (the
                    // GPU work).
                    //
                    // Through v2.2.9 a guard taken at this point stayed alive "until
                    // after the present call", so this branch owned the emulator mutex
                    // across `Surface::get_current_texture` — a blocking wait for a
                    // free swapchain image, up to a full display refresh — plus the
                    // encode, submit, and present. Whenever the overlay or any
                    // `nes`-reading tool panel was open, the emulation thread parked on
                    // `emu.lock()` in `drive_wallclock` / `drive_one` for that entire
                    // window and could not produce a frame: the measured cause of the
                    // stutter and the high produced-interval p99 (worse per additional
                    // detached window, each of which added its own acquisition).
                    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
                    let script_draws = &self.script_draws;
                    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
                    let script_par = self.config.ui.pixel_aspect_correction;
                    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
                    let script_overscan = self.config.graphics.hide_overscan;
                    #[cfg(all(feature = "script-wasm", target_arch = "wasm32"))]
                    let script_draws_wasm = &self.script_draws_wasm;
                    #[cfg(all(feature = "script-wasm", target_arch = "wasm32"))]
                    let script_par_wasm = self.config.ui.pixel_aspect_correction;
                    #[cfg(all(feature = "script-wasm", target_arch = "wasm32"))]
                    let script_overscan_wasm = self.config.graphics.hide_overscan;
                    // v1.7.1 (#3) — borrow the composited HD frame (a disjoint
                    // field) before the `gfx` borrow so the present can hand it off.
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    let hd_frame: Option<&[u8]> = hd_dims
                        .and(self.hd_compositor.as_ref())
                        .map(crate::hdpack::HdCompositor::frame);
                    // v1.5.0 A4 — the HD pixel inspector, as in the common branch.
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    let hd_pixel_open = self
                        .debugger
                        .as_ref()
                        .is_some_and(crate::debugger::DebuggerOverlay::hd_pixel_open);
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    let mut hd_pixel_state = self
                        .debugger
                        .as_ref()
                        .map(crate::debugger::DebuggerOverlay::hd_pixel_state);
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    let hd_comp_ref = self.hd_compositor.as_ref();
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    let hd_fb = &self.present_staging;
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    let hd_ts = &self.present_hd_tiles;
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    let hd_watched = &self.present_watched_mem;
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    let hd_chr = self.present_chr_snapshot.fetched();
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    let mut hd_pixel_open_after = hd_pixel_open;
                    let gfx = self.gfx.as_mut().expect("checked above");
                    let debugger = self
                        .debugger
                        .as_mut()
                        .expect("dbg_visible implies a debugger");
                    let window = gfx.window.clone();
                    let config = &mut self.config;
                    let ui_shell = &mut self.ui;
                    // wasm-only: draw the browser-netplay lobby into the same
                    // egui frame (the `App` owns the lobby state). Native passes
                    // the Save-States manager window instead.
                    #[cfg(target_arch = "wasm32")]
                    let wasm_lobby = &mut self.wasm_lobby;
                    // v1.5.0 Workstream G — capture the casual-only browser RA
                    // caveat (ADR 0015) as a &'static str before the render
                    // closure so it doesn't fight the other field borrows.
                    #[cfg(all(target_arch = "wasm32", feature = "browser-cheevos"))]
                    let browser_ra_caveat = self
                        .browser_ra
                        .as_ref()
                        .map(crate::wasm_cheevos::BrowserRaSession::caveat_banner);
                    #[cfg(not(target_arch = "wasm32"))]
                    let save_states_ui = &mut self.save_states_ui;
                    #[cfg(not(target_arch = "wasm32"))]
                    let virtual_pad = &mut self.virtual_pad;
                    let index_arg = want_index.then_some(self.present_index_staging.as_slice());
                    // v3.8.3 — what a script painted takes the frame's place, an HD
                    // pack's as well.
                    let painted = self.script_screen.as_deref();
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    let hd_dims = hd_dims.filter(|_| painted.is_none());
                    let shown = painted.unwrap_or(&self.present_staging);
                    let video_phase = self.present_phase;
                    // ---- PHASE 1 — build the egui UI under a SCOPED emulator lock ----
                    // `run_shell_ui` is the only phase that needs `&mut Nes`, so the
                    // guard lives exactly as long as this block and is released before
                    // any GPU work happens.
                    let prepared = {
                        #[cfg(target_arch = "wasm32")]
                        let extra = |ctx: &egui::Context, cfg: &mut crate::config::Config| {
                            crate::wasm_lobby::show(ctx, wasm_lobby, cfg);
                            // v1.5.0 Workstream G — the casual-only browser RA caveat.
                            #[cfg(feature = "browser-cheevos")]
                            Self::paint_browser_ra_caveat(ctx, browser_ra_caveat);
                            // v1.4.0 E2 — the browser Save-States thumbnail grid.
                            crate::wasm_save_states::show(ctx, ss_slot_wasm, ss_game_wasm);
                            #[cfg(feature = "script-wasm")]
                            Self::paint_script_overlay_wasm(
                                ctx,
                                script_draws_wasm,
                                script_par_wasm,
                                script_overscan_wasm,
                            );
                        };
                        #[cfg(not(target_arch = "wasm32"))]
                        let extra = |ctx: &egui::Context, _cfg: &mut crate::config::Config| {
                            save_states_ui.show(ctx, ss_slot, rom_loaded);
                            // v1.8.9 — the on-screen virtual pad (a floating
                            // egui window; no-op + empty mask when hidden).
                            virtual_pad.show(ctx);
                            // Desktop only, like all of this closure.
                            #[cfg(not(target_arch = "wasm32"))]
                            if let Some(osd) = &race_osd {
                                osd.show(ctx);
                            }
                            #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
                            Self::paint_script_overlay(
                                ctx,
                                script_draws,
                                script_par,
                                script_overscan,
                            );
                            // v1.5.0 "Lens" Workstream A4 — HD-pack pixel inspector,
                            // rendered here (not in the debugger pass) so it can
                            // read the captured compositor + per-frame snapshots.
                            #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                            if hd_pixel_open && let Some(state) = hd_pixel_state.as_mut() {
                                crate::debugger::hd_pixel_panel::show(
                                    ctx,
                                    &mut hd_pixel_open_after,
                                    state,
                                    hd_comp_ref.is_some(),
                                    hd_comp_ref,
                                    hd_fb,
                                    hd_ts,
                                    hd_watched,
                                    hd_chr,
                                );
                            }
                        };
                        // v2.3.3 — the UI-phase clock exists only where
                        // `ui_cost` does. On wasm the render loop is the rAF
                        // heartbeat and `RenderPerf` is not compiled, so
                        // timing it here would be a use of an undeclared
                        // binding (which is exactly what it was).
                        // v2.3.3 — the acquire is timed into `lock_wait` and
                        // `t_ui` starts AFTER it, so `rui` is the egui build
                        // alone. Starting the UI clock before the acquire would
                        // fold producer blocking into the UI phase, which is the
                        // same defect the F8 wait clock had.
                        let mut guard = self.emu.lock_timed(&mut lock_wait);
                        // v2.3.9 item B — did the emulation thread take the lock
                        // in the gap since the framebuffer copy? Recorded BEFORE
                        // `run_shell_ui`, because that is the read whose
                        // consistency with the presented frame is in question.
                        // Both sides must be `Some` for the comparison to mean
                        // anything: a redraw with no ROM loaded is not an
                        // observation, and counting it would dilute the rate
                        // toward zero — the denominator has to be redraws where
                        // the race COULD have fired.
                        #[cfg(feature = "debug-hooks")]
                        if let (Some(before), Some(now)) = (
                            cycle_at_fb,
                            guard.nes.as_ref().map(rustynes_core::Nes::cycle),
                        ) {
                            lock_gap_sample = Some(before != now);
                        }
                        #[cfg(not(target_arch = "wasm32"))]
                        let t_ui = Instant::now();
                        let nes_for_render = guard.nes.as_mut();
                        let (out, prepared) = debugger.run_shell_ui(
                            &window,
                            nes_for_render,
                            config,
                            ui_shell,
                            &shell_frame,
                            extra,
                        );
                        shell_out = out;
                        #[cfg(not(target_arch = "wasm32"))]
                        {
                            ui_cost = Some(t_ui.elapsed());
                        }
                        prepared
                    };
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    if hd_pixel_open && let Some(state) = hd_pixel_state {
                        debugger.set_hd_pixel_state(state, hd_pixel_open_after);
                    }
                    // ---- PHASE 2 — paint it, with the emulator lock RELEASED ----
                    // Runs inside `Gfx`'s render (after the blocking swapchain
                    // acquire), so the emulation thread is free to produce throughout.
                    //
                    // Debug builds arm a marker for the whole phase: any
                    // `EmuHandle::lock` reached from here trips a `debug_assert`,
                    // so a future panel that re-locks inside the paint path fails
                    // loudly instead of silently restoring the stall this split
                    // removed. Zero cost in release.
                    #[cfg(all(debug_assertions, not(target_arch = "wasm32")))]
                    let _gpu_phase = crate::emu::GpuPhaseGuard::enter();
                    // v2.7.3 (frontend audit DESK-01) — upload egui's texture
                    // delta NOW, before `Gfx` acquires the swapchain image. The
                    // delta is one-shot: the frame above is the only time egui
                    // hands over a new font-atlas page or image. The paint below
                    // runs only if the acquire succeeds, so on a Lost / Outdated
                    // / Timeout frame the uploads used to be dropped with
                    // `prepared`, and every later frame drew with texture ids the
                    // renderer had never seen, garbled until restart. The frees
                    // are applied after the render, whatever it returned (as
                    // `detached.rs` already does), so a skipped frame no longer
                    // leaks the textures egui released either. The hidden-
                    // overlay path is not affected: it builds the egui frame
                    // inside the paint closure, and egui keeps undelivered
                    // updates until a frame actually runs.
                    let mut prepared = prepared;
                    let texture_frees =
                        debugger.upload_shell_textures(&gfx.device, &gfx.queue, &mut prepared);
                    let painter = &mut *debugger;
                    let overlay = move |device: &wgpu::Device,
                                        queue: &wgpu::Queue,
                                        encoder: &mut wgpu::CommandEncoder,
                                        view: &wgpu::TextureView,
                                        size: (u32, u32)| {
                        painter.paint_shell(device, queue, encoder, view, size, prepared);
                    };
                    // v2.3.3 F8 (PR #357 review) — restart the WAIT clock here.
                    // Started before the branch, it spanned the framebuffer
                    // copy, the HD composite and the whole phase-1 egui build
                    // (which holds the emulator lock), so `rwait` reported UI +
                    // composite + GPU + present and `rtot - rwait` collapsed to
                    // the produce hook and the pumps. That inverted the split
                    // the F8 instrument exists to make.
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        t_present = Instant::now();
                        cpu_at_dispatch = Self::thread_cpu_now_ns();
                    }
                    // v1.7.1 (#3) — present the upscaled HD buffer when a pack
                    // composited this redraw (the deep-overlay panels still draw on
                    // top via `overlay`); else the stock NES-resolution present path
                    // (byte-identical to before).
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    let render_result = match (hd_dims, hd_frame) {
                        (Some((w, h)), Some(frame)) => gfx.render_hd_with_overlay(
                            (frame, self.hd_shown.pictures),
                            w,
                            h,
                            overlay,
                        ),
                        _ => gfx.render_with_overlay(shown, index_arg, video_phase, overlay),
                    };
                    #[cfg(not(all(feature = "hd-pack", not(target_arch = "wasm32"))))]
                    let render_result =
                        gfx.render_with_overlay(shown, index_arg, video_phase, overlay);
                    debugger.free_shell_textures(texture_frees);
                    render_result
                } else {
                    // Common path: copy the presented framebuffer under a brief
                    // lock, DROP the guard, then encode + present from staging.
                    // v1.5.0 H1 — when the dedicated emu thread is producing AND
                    // this present needs nothing from the live `Nes` beyond the
                    // RGBA framebuffer (no NTSC composite-rt index buffer, no live
                    // colour phase, no HD pack), take the freshest frame from the
                    // lock-free handoff and skip the emu mutex entirely — so the
                    // present thread never blocks on the ~8.5 ms
                    // `produce_one_frame`. The bytes are the same deterministic
                    // `present_fb` the locked path copied; only the
                    // synchronization changed.
                    //
                    // v2.1.2 F2.2 — gate on `!want_phase`, not `!want_index`:
                    // `want_index` implies `want_phase`, and an LMP88959-only stack
                    // wants the live phase without the index buffer. The phase is
                    // captured only under the emu lock (the handoff carries just the
                    // framebuffer), so a phase-consuming pass MUST take the locked
                    // path or `present_phase` would freeze and the dot-crawl stall.
                    // v2.1.2 F2.1 — when a cabinet is loaded, the composed
                    // two-screen dimensions (else `None` → the single present).
                    let mut dual_present_dims: Option<(u32, u32)> = None;
                    #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
                    let lockfree_fb = {
                        #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                        let hd_active = self.hd_in_use();
                        #[cfg(not(all(feature = "hd-pack", not(target_arch = "wasm32"))))]
                        let hd_active = false;
                        self.emu_thread_drives()
                            && !want_phase
                            && !hd_active
                            // v2.1.2 F2.1 — dual needs BOTH framebuffers from the
                            // lock (the handoff carries only the main screen).
                            && !self.dual_mode
                            && self.present_buffer.has_published()
                    };
                    #[cfg(not(all(not(target_arch = "wasm32"), feature = "emu-thread")))]
                    let lockfree_fb = false;
                    if lockfree_fb {
                        // Lock-free: refresh staging from the handoff if a new
                        // frame arrived; otherwise keep the previously presented
                        // staging (the display simply re-presents it).
                        #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
                        {
                            // v2.3.9 — the publish stamp of the frame this redraw
                            // will show, carried to the end of the handler so the
                            // recorded latency spans produce -> VISIBLE rather than
                            // produce -> taken. `None` when nothing new arrived, in
                            // which case this redraw re-presents the previous frame
                            // and contributes no sample: its age would be measured
                            // from a publish two redraws ago and describe the
                            // display's cadence rather than the pipeline's latency.
                            let taken = self.present_buffer.take_into(&mut self.present_staging);
                            present_stamp = taken;
                            if taken.is_none() && self.present_staging.is_empty() {
                                self.present_staging.resize((NES_W * NES_H * 4) as usize, 0);
                            }
                        }
                    } else {
                        let mut guard = self.emu.lock_timed(&mut lock_wait);
                        let emu = &mut *guard;
                        // v2.1.2 F2.1 — Vs. `DualSystem`: compose the two harvested
                        // console framebuffers (main = `present_fb`, sub =
                        // `present_fb_sub`) into `present_dual` per the configured
                        // layout, under the same brief lock. `emu.dual`/`emu.nes` are
                        // mutually exclusive, so this replaces the single fill.
                        // v2.9.7 "Tandem" — on wasm-winit too.
                        if emu.dual.is_some() {
                            let layout = crate::gfx::DualLayout::from_config(
                                &self.config.graphics.dual_screen_layout,
                            );
                            dual_present_dims = Some(crate::gfx::compose_dual_into(
                                &mut self.present_dual,
                                &emu.present_fb,
                                &emu.present_fb_sub,
                                layout,
                            ));
                        }
                        if let Some(nes) = emu.nes.as_mut() {
                            Self::backfill_present_fb(&mut emu.present_fb, nes);
                            self.present_staging.clear();
                            self.present_staging.extend_from_slice(&emu.present_fb);
                            if want_index {
                                self.present_index_staging.clear();
                                self.present_index_staging
                                    .extend_from_slice(nes.index_framebuffer());
                            }
                            if want_phase {
                                self.present_phase = nes.ntsc_phase();
                            }
                            // The HD-pack inputs, while the lock is held; the
                            // composite runs after it drops.
                            #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                            Self::snapshot_hd_inputs(
                                emu,
                                (
                                    self.hd_compositor.as_ref(),
                                    self.hd_pack_builder
                                        .as_ref()
                                        .is_some_and(crate::hdpack_builder::HdPackBuilder::active),
                                ),
                                &mut self.present_hd_tiles,
                                &mut self.present_chr_snapshot,
                                &mut self.present_watched_mem,
                                &mut self.present_bg_scroll,
                                &mut self.hd_shown,
                            );
                        } else {
                            // No ROM: present a black NES image (the shell still
                            // draws on top) -- the index half too, when the
                            // Bisqwit filter or an index-sampling pass is on.
                            Self::blank_present_staging(
                                &mut self.present_staging,
                                &mut self.present_index_staging,
                                want_index,
                            );
                        }
                    }
                    // v1.2.0 C3 — lock dropped: now run the CPU-heavy HD composite
                    // off the captured snapshots (framebuffer + tile-source + CHR).
                    // `chr_peek` reads the local snapshot, so no `Nes` borrow is held.
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    let hd_dims = Self::composite_hd_frame(
                        self.hd_compositor.as_mut(),
                        (&self.present_staging, &self.present_hd_tiles),
                        &self.present_chr_snapshot,
                        &self.present_watched_mem,
                        self.present_bg_scroll,
                        &mut self.hd_shown,
                    );
                    // v1.7.0 "Forge" G5 — feed the HD-Pack BUILDER the same
                    // already-captured snapshots (the *native* framebuffer, the
                    // per-pixel tile-source, and the CHR snapshot). Output-only:
                    // it records distinct tiles + their native pixels and mutates
                    // nothing, so the present path stays byte-identical. Runs after
                    // the lock drops (CPU-heavy hashing) like the composite.
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    if let Some(builder) = self.hd_pack_builder.as_mut() {
                        let fetched = self.present_chr_snapshot.fetched();
                        builder.observe(&self.present_staging, &self.present_hd_tiles, fetched);
                    }
                    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
                    let script_draws = &self.script_draws;
                    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
                    let script_par = self.config.ui.pixel_aspect_correction;
                    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
                    let script_overscan = self.config.graphics.hide_overscan;
                    #[cfg(all(feature = "script-wasm", target_arch = "wasm32"))]
                    let script_draws_wasm = &self.script_draws_wasm;
                    #[cfg(all(feature = "script-wasm", target_arch = "wasm32"))]
                    let script_par_wasm = self.config.ui.pixel_aspect_correction;
                    #[cfg(all(feature = "script-wasm", target_arch = "wasm32"))]
                    let script_overscan_wasm = self.config.graphics.hide_overscan;
                    // v1.2.0 C3 — borrow the composited HD frame (disjoint field)
                    // before the `gfx` borrow so the HD branch can hand it off.
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    let hd_frame: Option<&[u8]> = hd_dims
                        .and(self.hd_compositor.as_ref())
                        .map(crate::hdpack::HdCompositor::frame);
                    // v1.5.0 "Lens" Workstream A4 — extract the HD pixel-inspector
                    // open flag + a clone of its state so the `extra` egui closure
                    // can render it against the captured per-frame snapshots
                    // (borrow-disjoint from the debugger's own `render_shell` pass,
                    // which `extra` runs inside). Written back after render_shell.
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    let hd_pixel_open = self
                        .debugger
                        .as_ref()
                        .is_some_and(crate::debugger::DebuggerOverlay::hd_pixel_open);
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    let mut hd_pixel_state = self
                        .debugger
                        .as_ref()
                        .map(crate::debugger::DebuggerOverlay::hd_pixel_state);
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    let hd_comp_ref = self.hd_compositor.as_ref();
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    let hd_fb = &self.present_staging;
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    let hd_ts = &self.present_hd_tiles;
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    let hd_watched = &self.present_watched_mem;
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    let hd_chr = self.present_chr_snapshot.fetched();
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    let mut hd_pixel_open_after = hd_pixel_open;
                    let gfx = self.gfx.as_mut().expect("checked above");
                    let debugger = self.debugger.as_mut().expect("checked above");
                    let window = gfx.window.clone();
                    let config = &mut self.config;
                    let ui_shell = &mut self.ui;
                    #[cfg(target_arch = "wasm32")]
                    let wasm_lobby = &mut self.wasm_lobby;
                    // v1.5.0 Workstream G — capture the casual-only browser RA
                    // caveat (ADR 0015) before the render closure (see above).
                    #[cfg(all(target_arch = "wasm32", feature = "browser-cheevos"))]
                    let browser_ra_caveat = self
                        .browser_ra
                        .as_ref()
                        .map(crate::wasm_cheevos::BrowserRaSession::caveat_banner);
                    #[cfg(not(target_arch = "wasm32"))]
                    let save_states_ui = &mut self.save_states_ui;
                    #[cfg(not(target_arch = "wasm32"))]
                    let virtual_pad = &mut self.virtual_pad;
                    let index_arg = want_index.then_some(self.present_index_staging.as_slice());
                    // v3.8.3 — what a script painted takes the frame's place, an HD
                    // pack's as well.
                    let painted = self.script_screen.as_deref();
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    let hd_dims = hd_dims.filter(|_| painted.is_none());
                    let shown = painted.unwrap_or(&self.present_staging);
                    let video_phase = self.present_phase;
                    let overlay = |device: &wgpu::Device,
                                   queue: &wgpu::Queue,
                                   encoder: &mut wgpu::CommandEncoder,
                                   view: &wgpu::TextureView,
                                   size: (u32, u32)| {
                        #[cfg(target_arch = "wasm32")]
                        let extra = |ctx: &egui::Context, cfg: &mut crate::config::Config| {
                            crate::wasm_lobby::show(ctx, wasm_lobby, cfg);
                            // v1.5.0 Workstream G — the casual-only browser RA caveat.
                            #[cfg(feature = "browser-cheevos")]
                            Self::paint_browser_ra_caveat(ctx, browser_ra_caveat);
                            // v1.4.0 E2 — the browser Save-States thumbnail grid.
                            crate::wasm_save_states::show(ctx, ss_slot_wasm, ss_game_wasm);
                            #[cfg(feature = "script-wasm")]
                            Self::paint_script_overlay_wasm(
                                ctx,
                                script_draws_wasm,
                                script_par_wasm,
                                script_overscan_wasm,
                            );
                        };
                        #[cfg(not(target_arch = "wasm32"))]
                        let extra = |ctx: &egui::Context, _cfg: &mut crate::config::Config| {
                            save_states_ui.show(ctx, ss_slot, rom_loaded);
                            // v1.8.9 — the on-screen virtual pad (a floating
                            // egui window; no-op + empty mask when hidden).
                            virtual_pad.show(ctx);
                            // Desktop only, like all of this closure.
                            #[cfg(not(target_arch = "wasm32"))]
                            if let Some(osd) = &race_osd {
                                osd.show(ctx);
                            }
                            #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
                            Self::paint_script_overlay(
                                ctx,
                                script_draws,
                                script_par,
                                script_overscan,
                            );
                            // v1.5.0 "Lens" Workstream A4 — HD-pack pixel inspector,
                            // rendered here (not in the debugger pass) so it can
                            // read the captured compositor + per-frame snapshots.
                            #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                            if hd_pixel_open && let Some(state) = hd_pixel_state.as_mut() {
                                crate::debugger::hd_pixel_panel::show(
                                    ctx,
                                    &mut hd_pixel_open_after,
                                    state,
                                    hd_comp_ref.is_some(),
                                    hd_comp_ref,
                                    hd_fb,
                                    hd_ts,
                                    hd_watched,
                                    hd_chr,
                                );
                            }
                        };
                        // Debugger panels are skipped (overlay hidden) so
                        // `nes = None` is correct even though a ROM may exist.
                        //
                        // v3.4.0 — `render_shell`'s two halves, called here
                        // directly so the egui build can be timed into `rui`.
                        // Until v3.4.0 `ui_cost` was set only on the locked
                        // branch, so on this branch, the one taken whenever the
                        // overlay and tool panels are closed (the normal case),
                        // `rui` read 0.000 although the menu and status bars are
                        // built every frame. `render_shell` is exactly these two
                        // calls, so behaviour is unchanged. This span runs inside
                        // the `overlay` closure, after the `t_present` restart,
                        // so it is ALSO inside `rwait` (docs/performance.md);
                        // `rui` here is a component of `rwait`, not of `rwork`.
                        #[cfg(not(target_arch = "wasm32"))]
                        let t_ui = Instant::now();
                        let (out, prepared) = debugger.run_shell_ui(
                            &window,
                            None,
                            config,
                            ui_shell,
                            &shell_frame,
                            extra,
                        );
                        #[cfg(not(target_arch = "wasm32"))]
                        {
                            ui_cost = Some(t_ui.elapsed());
                        }
                        shell_out = out;
                        debugger.paint_shell(device, queue, encoder, view, size, prepared);
                    };
                    // v1.2.0 C3 — when an HD-pack frame was composited this
                    // redraw, present the upscaled buffer through the dedicated
                    // HD blit; otherwise the stock NES-resolution present path
                    // (byte-identical to before).
                    // v2.3.3 F8 (PR #357 review) — restart the WAIT clock here;
                    // see the matching restart in the `needs_nes` branch above.
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        t_present = Instant::now();
                        cpu_at_dispatch = Self::thread_cpu_now_ns();
                    }
                    // v2.1.2 F2.1 — a Vs. `DualSystem` cabinet presents the composed
                    // two-screen image via the dedicated dynamic blit first.
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    let render_result = if let Some((dw, dh)) = dual_present_dims {
                        gfx.render_dual(&self.present_dual, dw, dh, overlay)
                    } else {
                        match (hd_dims, hd_frame) {
                            (Some((w, h)), Some(frame)) => gfx.render_hd_with_overlay(
                                (frame, self.hd_shown.pictures),
                                w,
                                h,
                                overlay,
                            ),
                            _ => gfx.render_with_overlay(shown, index_arg, video_phase, overlay),
                        }
                    };
                    #[cfg(all(not(feature = "hd-pack"), not(target_arch = "wasm32")))]
                    let render_result = if let Some((dw, dh)) = dual_present_dims {
                        gfx.render_dual(&self.present_dual, dw, dh, overlay)
                    } else {
                        gfx.render_with_overlay(shown, index_arg, video_phase, overlay)
                    };
                    // v2.9.7 "Tandem" — the browser presents a Vs. `DualSystem`
                    // cabinet through the same two-screen blit as the desktop.
                    #[cfg(target_arch = "wasm32")]
                    let render_result = if let Some((dw, dh)) = dual_present_dims {
                        gfx.render_dual(&self.present_dual, dw, dh, overlay)
                    } else {
                        gfx.render_with_overlay(shown, index_arg, video_phase, overlay)
                    };
                    // v1.5.0 A4 — write the HD pixel-inspector state (px/py/blend)
                    // + the (possibly closed) open flag back into the debugger now
                    // that the `extra` closure that mutated the clone is consumed.
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    if hd_pixel_open && let Some(state) = hd_pixel_state {
                        debugger.set_hd_pixel_state(state, hd_pixel_open_after);
                    }
                    render_result
                };
                // v2.3.3 — record the render-loop phases. `total` spans the
                // whole handler from the redraw signal, so it includes the
                // produce hook, the script/watchpoint pumps, the egui pass and
                // the GPU work: the full budget one display refresh has to fit
                // into. `gfx.last_gpu_pass_ms()` supplies the GPU phase.
                // Only a frame that was presented is a sample (v3.7.1,
                // Antigravity on #655). A skipped redraw (a hidden window, a
                // frame not ready) put nothing on screen, so its near-zero
                // work, the previous frame's GPU time and a "produce ->
                // VISIBLE" latency for a frame nobody saw would each skew the
                // percentiles this exists to report.
                #[cfg(not(target_arch = "wasm32"))]
                if render_result.is_ok() {
                    if let Some(d) = ui_cost {
                        self.render_perf.record_ui(d);
                    }
                    if let Some(gpu_ms) = self.gfx.as_ref().and_then(Gfx::last_gpu_pass_ms)
                        && gpu_ms > 0.0
                    {
                        self.render_perf
                            .record_gpu(Duration::from_secs_f32(gpu_ms / 1000.0));
                    }
                    // Paired so the derived work sample comes from this redraw's
                    // own total, wait and lock-blocking, never from different
                    // redraws.
                    // CPU consumed between the redraw signal and the GPU
                    // dispatch — the same span `rwork` covers, so `rwork - rcpu`
                    // is time spent off-CPU rather than computing.
                    let cpu_span = cpu_at_signal
                        .zip(cpu_at_dispatch)
                        .map(|(a, b)| std::time::Duration::from_nanos(b.saturating_sub(a)));
                    self.render_perf.record_redraw(
                        redraw_signal.elapsed(),
                        t_present.elapsed(),
                        lock_wait,
                        cpu_span,
                    );
                    // v2.3.9 item C — produce -> VISIBLE latency, as ONE sample.
                    //
                    // Recorded here, after the present, so the sample spans the
                    // whole pipeline: the frame's publish on the emulation thread,
                    // its wait in the handoff, this redraw's work, and the blocking
                    // present that puts it on screen.
                    //
                    // One series rather than a sum of `work`, `lock` and `wait`,
                    // because summing percentiles is not the percentile of the sum
                    // — the same defect `RenderPerf::work` exists to avoid, in the
                    // addition direction. A distribution has to be built from
                    // per-sample totals, which is what this is.
                    #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
                    if let Some(published) = present_stamp {
                        self.render_perf.record_present_latency(published.elapsed());
                    }
                }
                #[cfg(feature = "debug-hooks")]
                if render_result.is_ok()
                    && let Some(advanced) = lock_gap_sample
                {
                    self.render_perf.record_lock_gap(advanced);
                }
                // A frame that was not drawn still had uploads staged for it:
                // the debugger panels' shell textures, which egui hands over
                // exactly once and which must therefore be applied before the
                // acquire, not skipped (`detached.rs` has the same rule). wgpu
                // stages a write until the next `queue.submit`, and a hidden
                // window returns before its submit on every redraw, so an empty
                // submit schedules them now instead of letting them pile up for
                // as long as the window stays hidden (v3.7.1,
                // `T-FRONTEND-HIDDEN-REDRAW`; wgpu's `Queue` docs give
                // `queue.submit([])` as the way to schedule staged writes).
                if render_result.is_err()
                    && let Some(gfx) = self.gfx.as_ref()
                {
                    gfx.queue.submit([]);
                }
                match render_result {
                    Ok(()) => {
                        // v2.8.0 Phase 0 — the display-visible cadence. The
                        // produced-frame histogram alone cannot see judder;
                        // this one can (present-to-present deltas). v1.3.0 B1:
                        // use the redraw-signal timestamp captured at the top of
                        // this arm, not a post-present `Instant::now()`, so the
                        // metric tracks the display refresh and not submit/vsync
                        // jitter.
                        self.emu.lock().perf.record_presented(redraw_signal);
                        // v2.8.0 Phase 2 — display-sync self-drive + health.
                        #[cfg(not(target_arch = "wasm32"))]
                        self.display_sync_after_present();
                    }
                    Err(crate::gfx::PresentError::Reconfigure) => {
                        if let Some(gfx) = self.gfx.as_mut() {
                            let size = gfx.window.inner_size();
                            gfx.resize(size.width, size.height);
                        }
                    }
                    // v3.7.1: a hidden window (macOS reports `Occluded` while
                    // it is minimised, covered, on another Space or on a
                    // sleeping display) and a frame not ready in time are
                    // states, not faults. The display-sync watchdog keeps
                    // redrawing so emulation, audio and netplay run on, and
                    // each of those redraws used to print a line here.
                    Err(e) if e.is_expected() => {}
                    Err(e) => eprintln!("rustynes: render error: {e}"),
                }

                // v1.0.0 — dispatch the UX-shell menu action chosen this frame.
                // Deferred to here (after the egui pass) because the action
                // handlers need `&mut self`, which the build closure cannot hold
                // (it borrows `&mut self.config` / `&mut self.ui`).
                if let Some(action) = shell_out.action.take() {
                    self.dispatch_menu_action(action, event_loop);
                }

                // v1.0.0 — push a pixel-aspect-correction change (made in the
                // menu / settings window) into the gfx letterbox. Mirrors the
                // NTSC live-apply pattern: cache the previous value and act on a
                // transition.
                if self.config.ui.pixel_aspect_correction != self.prev_par_correction {
                    self.prev_par_correction = self.config.ui.pixel_aspect_correction;
                    if let Some(gfx) = self.gfx.as_mut() {
                        gfx.set_pixel_aspect(self.config.ui.pixel_aspect_correction);
                    }
                }

                // If the rebind modal changed a binding (or reset to
                // defaults) this frame, rebuild the live input maps so it
                // takes effect immediately instead of after a restart.
                if self
                    .debugger
                    .as_mut()
                    .is_some_and(DebuggerOverlay::take_input_bindings_dirty)
                {
                    self.input.reload_bindings(&self.config.input);
                    // v3.5.1: the Family BASIC matrix is the app's half of
                    // the keyboard-held state `reload_bindings` releases; a
                    // key held across a rebind would otherwise stay down.
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        self.family_keyboard = [0; 9];
                    }
                    // Publish the released state to the emulation thread at
                    // once: paused, it produces no `EmuFrame` to republish on,
                    // so the first frame after resuming would still see the old
                    // held buttons and fast-forward (CodeRabbit on #630).
                    #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
                    self.publish_shared_input();
                    // v1.7.0 — the Four Score checkbox flags the bindings
                    // dirty too, so push its (possibly changed) state to
                    // the running `Nes` here on the same reload path.
                    // v2.7.0 — re-apply Four Score + the effective DIP (and the
                    // DB palette, idempotent) so a live DIP edit takes effect;
                    // explicit config dip wins over the DB preset. Edited in
                    // place under one lock: `apply_vs_db` takes `&self` and reads
                    // config only, so it shares the borrow with the guard.
                    // v2.9.9 (NF-12): this used to take the `Nes` out and put it
                    // back through `set_nes`, which now ends the movie session
                    // (it is the install point) -- a binding edit must not.
                    // v3.8.3: nor does it change the console of a netplay session.
                    let mut guard = self.emu.lock();
                    if let Some(nes) = guard.nes.as_mut().filter(|_| !self.netplay_is_active()) {
                        nes.set_four_score(self.config.input.four_score);
                        self.apply_vs_db(nes);
                    }
                    drop(guard);
                    // v2.1.0 — the expansion-device menu selection also flags
                    // the bindings dirty; re-sync the attached device here.
                    #[cfg(not(target_arch = "wasm32"))]
                    self.sync_expansion_device();
                    // v1.5.0 "Lens" Workstream I3 — PERSIST the config when any
                    // input binding changed. The Settings window already
                    // auto-saves via its before/after config snapshot, but the
                    // STANDALONE Tools -> Input window has no such wrapper, so a
                    // rebind there used to apply live yet never reach disk (the
                    // old "Save to disk" button was the only persistence path).
                    // Saving on the same dirty edge makes the per-setting
                    // auto-save fire for every Input control in BOTH windows, so
                    // the button is no longer needed for persistence (it was
                    // relabelled to "Export config..." for its real, distinct
                    // function). Native-only (no filesystem on wasm).
                    #[cfg(not(target_arch = "wasm32"))]
                    if let Err(e) = self.save_config() {
                        eprintln!("rustynes: config auto-save failed: {e}");
                    }
                }

                // v1.7.0 — apply the settings panel's live-applicable edits
                // (NTSC filter toggle + rewind enable) this frame so they
                // take effect immediately. Present mode / sample rate /
                // rewind capacity are persisted-only (they need a surface /
                // stream / ring rebuild) and are labelled "(restart to
                // apply)" in the panel, so they are not handled here.
                let settings = self
                    .debugger
                    .as_mut()
                    .map_or_default(DebuggerOverlay::take_settings_apply);
                if settings.ntsc_filter
                    && let Some(gfx) = self.gfx.as_mut()
                {
                    // CRT (if on) takes render priority; selecting any NTSC
                    // mode turns CRT off so the settings stay coherent.
                    if self.config.graphics.ntsc_filter != "off" {
                        gfx.disable_crt();
                        self.config.graphics.crt_filter = false;
                    }
                    Self::apply_ntsc_mode(gfx, &self.config.graphics);
                }
                // v1.0.0 — master volume / mute live-apply (the output gain).
                if settings.audio_gain {
                    self.apply_audio_gain();
                }
                // v1.1.0 beta.2 — graphic-EQ live-apply (frontend output stage).
                #[cfg(not(target_arch = "wasm32"))]
                if settings.audio_eq {
                    self.apply_audio_eq();
                }
                // v1.7.0 H3 — stereo DSP live-apply (pan / reverb / crossfeed,
                // a frontend output stage; bypass-by-default is byte-identical).
                #[cfg(not(target_arch = "wasm32"))]
                if settings.audio_stereo {
                    self.apply_stereo_dsp();
                }
                // v1.0.0 / v1.5.0 D2 — overscan crop live-apply (the gfx
                // letterbox UV rect): push BOTH the legacy toggle and the
                // per-side crop. The gfx combines them via `effective_overscan`.
                if settings.overscan
                    && let Some(gfx) = self.gfx.as_mut()
                {
                    gfx.set_hide_overscan(self.config.graphics.hide_overscan);
                    gfx.set_overscan(self.config.graphics.overscan);
                }
                // v1.1.0 beta.1 — CRT filter live-apply. CRT and NTSC are
                // mutually exclusive at render time; turning CRT on drops NTSC so
                // the settings stay coherent.
                if settings.crt_filter
                    && let Some(gfx) = self.gfx.as_mut()
                {
                    if self.config.graphics.crt_filter {
                        // CRT and NTSC are mutually exclusive; enabling CRT
                        // turns the NTSC filter off in the config too, so the
                        // settings stay coherent (and a later CRT-off
                        // restores "no filter", not a stale NTSC mode).
                        gfx.enable_crt(self.config.graphics.crt_scanline);
                        gfx.disable_ntsc();
                        gfx.disable_ntsc_bisqwit();
                        self.config.graphics.ntsc_filter = "off".to_string();
                    } else {
                        // Turning CRT off restores whatever NTSC mode the
                        // config now holds (normally "off" → no filter).
                        gfx.disable_crt();
                        Self::apply_ntsc_mode(gfx, &self.config.graphics);
                    }
                    self.save_config_or_warn();
                }
                if settings.crt_scanline
                    && let Some(gfx) = self.gfx.as_mut()
                {
                    gfx.set_crt_scanline(self.config.graphics.crt_scanline);
                }
                // v1.2.0 C1 — Bisqwit-NTSC picture-knob live-apply (output-only;
                // defaults decode byte-identically to the pre-C1 filter).
                if settings.ntsc_knobs
                    && let Some(gfx) = self.gfx.as_mut()
                {
                    gfx.set_ntsc_bisqwit_knobs(Self::ntsc_knobs_from(&self.config.graphics));
                }
                // v1.2.0 C2 — composable shader-stack live-apply. Rebuild the gfx
                // ping-pong stack from `[graphics] shader_stack`; an empty /
                // all-disabled stack rebuilds to the byte-identical direct blit.
                // When a leading composite-rt pass is present its live picture
                // knobs are forwarded too.
                if settings.shader_stack
                    && let Some(gfx) = self.gfx.as_mut()
                {
                    gfx.set_stack_ntsc_knobs(Self::ntsc_knobs_from(&self.config.graphics));
                    Self::apply_post_process(gfx, &self.config.graphics);
                }
                // v3.7.2 — with no console loaded nothing else re-stages the
                // present frame, so switching into an index-reading filter (the
                // Bisqwit NTSC filter, an index shader stack) from the empty shell
                // would show index 0's gray, and switching out of one would keep a
                // stale index half. Re-stage the blank frame for the new filter.
                if settings.ntsc_filter || settings.crt_filter || settings.shader_stack {
                    let no_console = {
                        let emu = self.emu.lock();
                        emu.nes.is_none() && emu.dual.is_none()
                    };
                    if no_console {
                        self.stage_no_rom_present();
                    }
                }
                // v1.1.0 beta.1 — custom .pal palette: the file dialog + apply run
                // here (after the egui pass), never inside the settings closure.
                // Native-only (rfd / filesystem).
                #[cfg(not(target_arch = "wasm32"))]
                if settings.palette_pick {
                    self.pick_palette_dialog();
                }
                #[cfg(not(target_arch = "wasm32"))]
                if settings.palette_clear {
                    self.clear_palette();
                }
                // v1.5.0 D1 — named-palette select / edit live-apply: resolve the
                // active base palette and push it to the core (or clear it).
                if settings.palette_select {
                    self.apply_active_palette();
                }
                // v1.0.0 — per-APU-channel mute live-apply: push the mask into
                // the core under the emu lock. Default mask = byte-identical.
                if settings.apu_channels {
                    self.apply_apu_channel_mask();
                }
                // v1.4.0 Workstream C — per-APU-channel gain live-apply: push the
                // gains into the core under the emu lock. Default (all 1.0) =
                // byte-identical.
                if settings.apu_channel_gain {
                    self.apply_apu_channel_gain();
                }
                if settings.apu_filter_model {
                    self.apply_apu_filter_model();
                }
                if settings.epsm_louder {
                    self.apply_epsm_louder();
                }
                if settings.epsm_rhythm_rom {
                    self.apply_epsm_rhythm_rom();
                }
                // v2.1.4 F2.3 — OAM-decay toggle live-apply: push the new state
                // into the core under the emu lock. Off (default) = byte-identical.
                if settings.oam_decay {
                    self.apply_oam_decay();
                }
                // v2.9.7 — overclock live-apply; the emulator picks it up on
                // its next frame.
                if settings.overclock {
                    self.apply_overclock();
                }
                // v2.2.3 — PPU fast-dot-path toggle live-apply. Either setting
                // emits the identical frame. v2.9.8: this pushes the selector
                // alone. It used to go through `apply_ppu_hardware_config`,
                // whose power-on RAM fill wiped the running game's work RAM.
                if settings.fast_dotloop {
                    self.apply_fast_dotloop();
                }
                // v2.9.8 — console-model live-apply (its own path, so the
                // power-on RAM fill is not re-run mid-game).
                if settings.console_model {
                    self.apply_console_model();
                }
                // v3.7.4 (MD-3) — open-bus decay live-apply, its own flag so a
                // console-model change does not re-push it (and vice versa).
                if settings.open_bus_decay {
                    self.apply_open_bus_decay();
                }
                if settings.chip_revisions {
                    self.apply_chip_revisions();
                }
                // v1.0.0 — act on a Save-States manager Save / Load click this
                // frame, routing through the existing slot handlers; a Save
                // invalidates that slot's cached thumbnail so the grid refreshes.
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(req) = self.save_states_ui.take_request() {
                    use crate::save_states_ui::SaveStateRequest;
                    match req {
                        SaveStateRequest::Save(slot) => {
                            let result = self.handle_save_state(slot);
                            self.report_state_result(result, format!("Saved to slot {}", slot + 1));
                        }
                        // v2.9.9 (NF-11) — the manager checked hardcore only;
                        // a movie or netplay session now refuses it too.
                        SaveStateRequest::Load(slot) => {
                            if !self.refuse_timeline_action(TimelineAction::LoadState) {
                                let result = self.handle_load_state(slot);
                                self.report_state_result(
                                    result,
                                    format!("Loaded from slot {}", slot + 1),
                                );
                            }
                        }
                    }
                }
                // v1.4.0 E2 — act on a browser Save-States grid click this frame,
                // routing through the same async IndexedDB save/load path the
                // F1/F4 hotkeys use. A Save that is stored re-scans the grid, so the
                // new thumbnail shows (`wasm_save_states::state_was_stored`); a Load is
                // replay-locked like every other load path.
                #[cfg(target_arch = "wasm32")]
                if let Some(req) = crate::wasm_save_states::take_request() {
                    use crate::wasm_save_states::SlotRequest;
                    match req {
                        SlotRequest::Save(slot) => {
                            self.handle_save_state_wasm(slot);
                            self.ui.set_status(StatusMessage::info("Saving state..."));
                        }
                        SlotRequest::Load(slot) => {
                            if !self.refuse_timeline_action(TimelineAction::LoadState) {
                                self.handle_load_state_wasm(slot);
                                self.ui.set_status(StatusMessage::info("Loading state..."));
                            }
                        }
                    }
                }
                if settings.rewind_enabled {
                    let mut guard = self.emu.lock();
                    let budget = rewind_budget(&self.config);
                    if let Some(nes) = guard.nes.as_mut() {
                        if let Some((max_bytes, keyframe_period)) = budget {
                            nes.enable_rewind_with(max_bytes, keyframe_period);
                        } else {
                            nes.disable_rewind();
                        }
                    }
                    // v3.1.0 — a loaded cabinet follows the same setting.
                    if let Some(dual) = guard.dual.as_mut() {
                        if let Some((max_bytes, keyframe_period)) = budget {
                            dual.enable_rewind_with(max_bytes, keyframe_period);
                        } else {
                            dual.disable_rewind();
                        }
                    }
                }
                // v2.8.0 Phase 2 — re-resolve the pacing regime live when
                // the user changed `pacing_mode` in the settings panel. An
                // explicit re-apply also clears the sticky fallback so the
                // user can retry display-sync.
                #[cfg(not(target_arch = "wasm32"))]
                if settings.pacing_mode {
                    self.display_fallback = false;
                    self.resolve_pacing();
                    // A switch INTO display-sync needs a redraw to start the
                    // self-driving loop.
                    if let Some(gfx) = self.gfx.as_ref() {
                        gfx.window.request_redraw();
                    }
                }

                // v2.3.0 — act on a netplay host/join/leave the user clicked
                // in the netplay panel this frame. Native-only (UDP socket).
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(req) = self
                    .debugger
                    .as_mut()
                    .and_then(DebuggerOverlay::take_netplay_request)
                {
                    self.handle_netplay_request(req);
                }

                // v3.8.0 (`T-GHOST-RACE`) — the Ghost Race window, and keeping
                // a finished run (`app/race_ops.rs`).
                #[cfg(not(target_arch = "wasm32"))]
                self.race_tick();

                // v2.7.0 — act on a browser-netplay lobby connect/leave the user
                // clicked this frame. wasm-only (WebRTC over a signaling server).
                #[cfg(target_arch = "wasm32")]
                if let Some(req) = self.wasm_lobby.take_request() {
                    self.handle_lobby_request(req);
                }

                // v2.7.0 — act on a RetroAchievements login/logout/hardcore
                // request the user clicked in the cheevos panel this frame, and
                // persist a freshly-issued login token. Native-only +
                // feature-gated.
                #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
                {
                    if let Some(req) = self
                        .debugger
                        .as_mut()
                        .and_then(DebuggerOverlay::take_cheevos_request)
                    {
                        self.handle_cheevos_request(req);
                    }
                    self.persist_ra_token_if_new();
                }

                // v1.5.0 "Lens" Workstream C2 — act on a Replay / TAS window
                // button (record/play/branch/stop/seek) clicked this frame.
                if let Some(req) = self
                    .debugger
                    .as_mut()
                    .and_then(DebuggerOverlay::take_replay_request)
                {
                    self.handle_replay_request(req, event_loop);
                }

                // v1.6.0 "Studio" A2 — apply any TAStudio piano-roll edits /
                // seeks queued by the panel this frame (under the emu lock).
                self.handle_tas_requests();
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // v3.8.2 — before anything else, quitting included: a setting changed in
        // the last pass is still to be written.
        #[cfg(not(target_arch = "wasm32"))]
        self.run_after_ui();
        #[cfg(not(target_arch = "wasm32"))]
        if self.about_to_quit() {
            event_loop.exit();
            return;
        }
        #[cfg(target_arch = "wasm32")]
        if self.should_exit {
            event_loop.exit();
            return;
        }
        // v2.3.0 "Datum II" — keep the detached tool windows in sync with the
        // debugger's detached-panel set (open a real OS window for a newly-detached
        // panel, close a reattached one). NOTE: the live per-frame repaint is driven
        // from `on_emu_frame` (once per produced emulator frame), NOT here — issuing
        // `request_redraw` every `about_to_wait` iteration made the detached windows
        // spin at max rate and starved emulation ("slows to a crawl").
        #[cfg(not(target_arch = "wasm32"))]
        self.reconcile_detached(event_loop);
        // v2.7.3 (SEC-05) — report a finished background A/V finalize. Here,
        // not per produced frame, so it is reported while paused too.
        #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
        self.poll_av_finalize(false);
        // Wall-clock pacer. Native: produce up to one frame (with bounded
        // catch-up) and stay on `Poll`; the actual present happens on the
        // resulting `RedrawRequested`. wasm32: this is a no-op keep-alive
        // (`Poll`) — production runs in the rAF-driven `RedrawRequested`.
        self.pace_frames(event_loop);
        #[cfg(not(target_arch = "wasm32"))]
        self.race_wake(event_loop);
    }
}

/// Drive the native run loop. Consumes the [`App`] and the `EventLoop`.
///
/// v1.3.0 Sprint 1.4 — the event loop is now typed
/// `EventLoop<AppEvent>` (via `with_user_event`) so the same `App`
/// `ApplicationHandler<AppEvent>` impl serves both native and wasm32.
/// Native never sends a user event (it creates `Gfx` synchronously);
/// the typed loop is functionally identical to the old untyped one
/// here.
///
/// # Errors
///
/// Propagates the winit run error.
#[cfg(not(target_arch = "wasm32"))]
pub fn run(rom_path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    run_with(rom_path, &crate::speedrun_host::SpeedrunOptions::default())
}

/// [`run`], with the v3.5.0 speedrun options (`--splits`, `--memif`): the
/// timer and the memory-export block are installed on the emulation core
/// before the first frame (`EmuCore::speedrun`).
///
/// # Errors
///
/// As [`run`], plus a splits file or block that cannot be set up.
#[cfg(not(target_arch = "wasm32"))]
pub fn run_with(
    rom_path: &Path,
    speedrun: &crate::speedrun_host::SpeedrunOptions,
) -> Result<(), Box<dyn std::error::Error>> {
    drive_native(|| {
        let app = App::new(rom_path)?;
        if speedrun.is_active() {
            app.emu.lock().speedrun = Some(crate::speedrun_host::SpeedrunHost::new(speedrun)?);
        }
        Ok(app)
    })
}

/// v3.7.2 — the bare launch: run the native loop with NO cartridge. The
/// window opens on the always-on egui shell ([`App::new_without_rom`]) and
/// the first ROM comes from the File menu, F12 or drag-and-drop.
///
/// A separate entry point rather than an `Option` on [`run_with`], so the
/// speedrun options cannot be passed without a ROM: they time a run from its
/// first frame, and with no startup ROM there is no run
/// ([`crate::cli::Cli::windowed_launch`] refuses `--splits` / `--memif` with
/// no ROM for the same reason).
///
/// # Errors
///
/// Propagates the winit run error.
#[cfg(not(target_arch = "wasm32"))]
pub fn run_without_rom() -> Result<(), Box<dyn std::error::Error>> {
    drive_native(|| Ok(App::new_without_rom()))
}

/// The native run loop shared by [`run_with`] and [`run_without_rom`]: build
/// the typed event loop first (as before v3.7.2), then the `App`, then hand it
/// the emulation thread's proxy and run.
#[cfg(not(target_arch = "wasm32"))]
fn drive_native(
    make_app: impl FnOnce() -> Result<App, Box<dyn std::error::Error>>,
) -> Result<(), Box<dyn std::error::Error>> {
    use winit::event_loop::EventLoop;
    let event_loop = EventLoop::<AppEvent>::with_user_event().build()?;
    // Initial control flow is `Poll` so `resumed()` runs immediately;
    // after the ROM is loaded, the wall-clock pacer switches to
    // `WaitUntil(next_frame_time)` to avoid burning CPU between frames.
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = make_app()?;
    // v2.8.0 Phase 5 increment 3 — hand the app the proxy the emulation
    // thread uses to deliver `AppEvent::EmuFrame` back into this loop.
    #[cfg(not(target_arch = "wasm32"))]
    {
        app.event_proxy = Some(event_loop.create_proxy());
    }
    let ended = event_loop.run_app(&mut app);
    // Nothing to do if the loop ended the way it should.
    app.shut_down();
    app.write_what_is_left();
    ended?;
    Ok(())
}

/// Drive the wasm32 run loop.
///
/// Builds the typed event loop, wires the `EventLoopProxy<AppEvent>`
/// into a fresh [`App`], and spawns it via
/// `EventLoopExtWebSys::spawn_app` (non-blocking — `run_app` would
/// block the browser event loop forever). The returned proxy is what
/// `wasm_winit.rs` uses to deliver browser ROM bytes as
/// [`AppEvent::RomLoaded`].
///
/// # Panics
///
/// Panics if the event loop can't be constructed (the browser lacks
/// the APIs winit needs) — surfaced via `console_error_panic_hook`.
#[cfg(target_arch = "wasm32")]
#[must_use]
pub fn run_wasm() -> winit::event_loop::EventLoopProxy<AppEvent> {
    use winit::event_loop::EventLoop;
    use winit::platform::web::EventLoopExtWebSys;
    let event_loop = EventLoop::<AppEvent>::with_user_event()
        .build()
        .expect("build event loop");
    event_loop.set_control_flow(ControlFlow::Poll);
    let proxy = event_loop.create_proxy();
    let app = App::new_empty(proxy.clone());
    event_loop.spawn_app(app);
    proxy
}

/// The tiles of the picture on the screen by what was in them when they were fetched
/// (v3.8.3): the owned form of [`crate::hdpack::HdFetched`].
#[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
#[derive(Clone, Default, PartialEq, Eq)]
struct HdTileData {
    ids: Vec<u16>,
    bytes: Vec<u8>,
}

#[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
impl HdTileData {
    fn fetched(&self) -> crate::hdpack::HdFetched<'_> {
        crate::hdpack::HdFetched {
            ids: &self.ids,
            bytes: &self.bytes,
        }
    }
}

/// v3.8.2 (S3.9) — what the HD compositor's picture shows, so that a redraw with
/// nothing new to show does not draw it again.
#[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
#[derive(Debug, Default)]
struct HdShown {
    /// The picture last captured; the other inputs are in `App`'s `present_*`.
    picture: Vec<u8>,
    /// The emulated frame last captured.
    frame: u64,
    /// Which capture that was ([`crate::emu::HdSeen::taken`]).
    taken: u64,
    /// Whether an input changed since the picture was drawn.
    new: bool,
    /// The frame it was drawn for, if there is one.
    drawn: Option<u64>,
    /// How many were drawn, by any pack since the program started: the number of the
    /// picture there is ([`Gfx::render_hd_with_overlay`]).
    pictures: u64,
}

#[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
impl HdShown {
    /// Nothing is captured or drawn. The count goes on, so that no two pictures have
    /// one number.
    fn forget(&mut self) {
        let pictures = self.pictures;
        *self = Self {
            pictures,
            ..Self::default()
        };
    }
}

/// v3.8.2 (S4.14) — what the player reads when a recording has been written:
/// also that it cannot be checked by a replay (`rustynes verify`), and why.
fn movie_saved_status(movie: &rustynes_core::Movie) -> StatusMessage {
    if movie.attestation.is_some() {
        return StatusMessage::success(crate::tf!(MovieSaved, movie.len()));
    }
    let text = crate::tf!(MovieSavedUnattested, movie.len());
    StatusMessage::new(
        text,
        egui::Color32::WHITE,
        core::time::Duration::from_secs(8),
    )
}

/// Hand a finished recording to the player: a real "Save As" dialog where the browser has
/// one (the File System Access API), a download elsewhere. The status line says how it
/// ended when it has ended (v3.8.2: it said "saved" as the dialog opened, also for one
/// then cancelled).
#[cfg(target_arch = "wasm32")]
fn save_movie_wasm(movie: &rustynes_core::Movie) {
    let bytes = movie.serialize();
    crate::wasm_io::log(&format!(
        "movie finished ({} frames, {} bytes) — save triggered",
        movie.len(),
        bytes.len(),
    ));
    save_movie_bytes_wasm(bytes, movie_saved_status(movie));
}

/// The dialog or download of [`save_movie_wasm`], which says `saved` when it is.
#[cfg(target_arch = "wasm32")]
fn save_movie_bytes_wasm(bytes: Vec<u8>, saved: StatusMessage) {
    use crate::wasm_io::SaveOutcome;
    crate::wasm_io::save_movie(bytes, |outcome| {
        crate::wasm_idb::push_status(match outcome {
            SaveOutcome::Saved => saved,
            SaveOutcome::Cancelled => StatusMessage::info(crate::t!(MovieNotSaved)),
            SaveOutcome::Failed => StatusMessage::error(crate::t!(MovieNotWritten)),
        });
    });
}

/// v3.8.0 — say on screen why a movie does not play during browser netplay,
/// whether it was dropped on the page or asked for with the key.
#[cfg(target_arch = "wasm32")]
fn refuse_movie_in_netplay() {
    let why = "Leave netplay before playing a movie";
    crate::wasm_io::log(why);
    crate::wasm_idb::push_state_notice(false, why.into());
}

// v3.8.0 (`T-GHOST-RACE`) — the ghost-race handlers, kept out of this file.
#[cfg(not(target_arch = "wasm32"))]
mod find_ops;
#[cfg(not(target_arch = "wasm32"))]
mod leave_ops;
#[cfg(not(target_arch = "wasm32"))]
mod race_ops;

#[cfg(all(test, not(target_arch = "wasm32")))]
mod cabinet_tests;
#[cfg(all(test, not(target_arch = "wasm32"), feature = "retroachievements"))]
mod hardcore_tests;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod leave_tests;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod netplay_tests;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod shell_tests;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod vs_tests;

#[cfg(test)]
mod tests {
    use super::{apply_load_time_header_overrides, apply_per_game_overlay};
    use rustynes_core::Nes;

    /// v3.7.2 — the window's `app_id` and the shipped desktop entry must agree,
    /// or `KWin` / Mutter cannot match the open window to its launcher (wrong
    /// taskbar icon, a launch spinner that never ends). The entry is the file
    /// the release workflow copies into the Linux archive.
    ///
    /// Read at RUN time from `CARGO_MANIFEST_DIR`, not with `include_str!`: the
    /// asset lives outside this crate's directory, and this crate is not
    /// `publish = false`, so an `include_str!` reaching out of the package
    /// would break `cargo package`'s verification build.
    /// v3.7.4 VC-2 (review) — the legacy `.pal` paths and a decoder preset:
    /// loading a `.pal` drops the preset (so a reload keeps the file), and
    /// clearing the `.pal` re-applies what is still selected instead of
    /// forcing the built-in.
    #[test]
    fn legacy_pal_load_and_clear_respect_the_preset() {
        use rustynes_core::rustynes_ppu::{DecoderPreset, generate_decoder_palette};
        let mut app = test_app(None);
        app.load_rom_at(&nestest_path(), 0);
        let live = |app: &super::App| {
            app.emu
                .lock()
                .nes
                .as_ref()
                .expect("a ROM is loaded")
                .custom_palette()
        };
        let jp = generate_decoder_palette(DecoderPreset::Cxa1870sJapan);

        // A preset is selected and a `.pal` is loaded over it.
        app.config.graphics.palette_preset = Some("cxa1870s-japan".to_string());
        let file = [[7u8, 8, 9]; 64];
        app.install_pal_file(std::path::Path::new("/nonexistent/x.pal"), file);
        assert_eq!(live(&app), Some(file));
        assert_eq!(app.config.graphics.palette_preset, None, "the file wins");

        // A preset selected while the file is still set, then "Clear .pal":
        // the picture follows the selector.
        app.config.graphics.palette_preset = Some("cxa1870s-japan".to_string());
        app.clear_palette();
        assert_eq!(app.config.graphics.palette_file, None);
        assert_eq!(
            live(&app),
            Some(jp),
            "the preset is applied, not the built-in"
        );

        // Nothing selected: clearing gives the built-in, as before.
        app.config.graphics.palette_preset = None;
        app.clear_palette();
        assert_eq!(live(&app), None);
    }

    /// v3.7.4 VC-2 — palette resolution: the default stays the built-in (no
    /// override, byte-identical), a decoder preset yields its decoded base, the
    /// generated NTSC palette still takes precedence, and an unknown preset id
    /// falls through as if unset.
    #[test]
    fn palette_for_config_resolves_decoder_presets() {
        use rustynes_core::rustynes_ppu::{DecoderPreset, generate_decoder_palette};
        let mut config = crate::config::Config::default();
        assert_eq!(super::palette_for_config(&config), None);
        config.graphics.palette_preset = Some("cxa1870s-japan".to_string());
        assert_eq!(
            super::palette_for_config(&config),
            Some(generate_decoder_palette(DecoderPreset::Cxa1870sJapan))
        );
        config.graphics.ntsc_palette_enabled = true;
        let generated = super::palette_for_config(&config);
        assert_ne!(
            generated,
            Some(generate_decoder_palette(DecoderPreset::Cxa1870sJapan))
        );
        config.graphics.ntsc_palette_enabled = false;
        config.graphics.palette_preset = Some("not-a-preset".to_string());
        assert_eq!(super::palette_for_config(&config), None);
    }

    #[test]
    fn the_desktop_entry_names_the_app_id() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets/RustyNES_Icon_Pack/linux/rustynes.desktop");
        let entry = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        let value = |key: &str| {
            entry
                .lines()
                .find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
                .unwrap_or_else(|| panic!("rustynes.desktop has no {key}="))
        };
        assert_eq!(value("StartupWMClass"), super::DESKTOP_APP_ID);
        assert_eq!(value("StartupNotify"), "true");
        // `%f` is optional in the spec: a launcher may start the entry with no
        // file at all, which is the bare launch.
        assert_eq!(value("Exec"), "rustynes %f");
        let mime = value("MimeType");
        assert!(
            mime.split(';').any(|m| m == "application/x-nes-rom"),
            "{mime}"
        );
        assert!(
            mime.split(';').any(|m| m == "application/x-fds-disk"),
            "{mime}"
        );
    }

    /// v3.8.2 — which of the "Game" and "Menu" volumes counts is asked wherever the
    /// answer changes. A sound device is needed to hear it, so the three places are
    /// read from the source.
    #[test]
    fn loading_or_closing_a_game_picks_its_volume() {
        for (name, after) in [
            ("load_rom_at", "core.lock()"),
            ("finish_start_nes", "guard.set_nes(nes)"),
            ("close_rom", "emu.clear_rom()"),
        ] {
            let body = include_str!("app.rs")
                .split(&format!("\n    fn {name}("))
                .nth(1)
                .and_then(|s| s.split("\n    }\n").next())
                .expect("there");
            let asked = body.find("self.apply_audio_gain();").expect(name);
            assert!(body.find(after).is_some_and(|at| at < asked), "{name}");
        }
    }

    /// An `App` built from defaults only: `Config::default()`, NO config
    /// destination (`save_config` persists nothing) and no data directory, so
    /// the test neither reads nor writes the developer's config, writes no
    /// battery / cheat / RA-progress file, and installs no process-wide
    /// game-DB overlay (see `App::new_native`).
    /// No window, GPU or audio device is involved; `on_gfx_ready` never runs.
    fn test_app(startup: Option<super::StartupRom>) -> super::App {
        super::App::new_native(startup, crate::config::Config::default(), None, None)
    }

    /// The repository's nestest image, for the tests that load a real ROM
    /// through the menu path.
    fn nestest_path() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/roms/nestest/nestest.nes")
    }

    /// A script that takes the place of one is another to the editor, which keeps for each
    /// only what happened since it was loaded (`TasEditor::listen`).
    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
    #[test]
    fn a_script_in_place_of_another_is_another() {
        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join("a.lua");
        std::fs::write(&path, "local a = 1").expect("written");
        let mut app = test_app(None);
        let mut load = || {
            app.load_script_from_path(&path);
            assert!(app.script.is_some());
            app.script_no
        };
        assert_ne!(load(), load());
    }

    /// The first pass of a script, the first one and one in place of another: it is told of
    /// what its own commands did, those it gave while it was loaded among them, and of
    /// nothing from before.
    #[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
    #[test]
    fn a_new_script_hears_of_its_own_first_commands() {
        use crate::tastudio::TasEditor;
        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join("a.lua");
        let script = "tastudio:onbranchload(function(i) print('loaded ' .. i) end) \
                      tastudio:loadbranch(2) \
                      local n = 0 \
                      emu.onFrame(function() \
                          n = n + 1 if n == 1 then tastudio:loadbranch(1) end \
                      end)";
        std::fs::write(&path, script).expect("written");
        let rom = std::fs::read(nestest_path()).expect("nestest.nes is committed");
        let mut nes = Nes::from_rom(&rom).expect("loads");
        let mut editor = TasEditor::new_from_power_on(&mut nes, 1 << 24, 16);
        for f in 0..20 {
            editor.set_input(f, rustynes_core::FrameInput::default());
        }
        for at in [5, 10, 15] {
            editor.seek(&mut nes, at);
            editor.create_branch(&mut nes);
        }
        let mut app = test_app(None);
        app.emu.lock().set_nes(nes);
        app.editor_in_test = Some(editor);
        let mut wait = std::time::Duration::ZERO;
        for which in ["the first", "in place of another"] {
            // The third branch, by hand, before the script is there.
            {
                let mut core = app.emu.lock();
                let editor = app.editor_in_test.as_mut().expect("there");
                assert!(editor.load_branch(2, core.nes.as_mut().expect("there")));
            }
            app.load_script_from_path(&path);
            // The rest of the redraw in which it was loaded.
            app.pump_scripts(&mut wait);
            let said = app.script.as_mut().expect("runs").drain_log();
            assert_eq!(said, ["loaded 2", "loaded 1"], "{which}");
        }
    }

    /// A reset or a power cycle ends the frame a breakpoint split.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_split_frame_ends_with_a_reset() {
        let mut rom = b"NES\x1A\x01\x01\0\0\0\0\0\0\0\0\0\0".to_vec();
        let mut prg = vec![0xEAu8; 0x4000];
        prg[..4].copy_from_slice(&[0xEA, 0x4C, 0x00, 0xC0]);
        prg[0x3FFC..0x3FFE].copy_from_slice(&[0x00, 0xC0]);
        rom.extend_from_slice(&prg);
        rom.resize(rom.len() + 0x2000, 0);
        for again in [super::App::do_reset, super::App::do_power_cycle] {
            let mut app = test_app(None);
            let inputs = app.frame_inputs();
            {
                let mut core = app.emu.lock();
                core.set_nes(Nes::from_rom(&rom).unwrap());
                core.nes.as_mut().unwrap().run_frame();
                core.nes.as_mut().unwrap().add_breakpoint(0xC000);
                let mut sinks = crate::emu::FrameSinks {
                    audio: None,
                    #[cfg(feature = "retroachievements")]
                    ra: None,
                };
                core.produce_one_frame(&inputs, &mut sinks);
                assert!(core.stopped_in_a_frame());
            }
            again(&mut app);
            assert!(!app.emu.lock().stopped_in_a_frame());
        }
    }

    /// A disk save that does not load is replaced at the game's next disk write.
    /// What the player had is kept beside it.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_disk_save_that_does_not_load_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let mut bios = vec![0u8; 8 * 1024];
        bios[..3].copy_from_slice(&[0x4C, 0x00, 0xE0]); // $E000: JMP $E000
        bios[0x1FFA..].copy_from_slice(&[0x00, 0xE0, 0x00, 0xE0, 0x00, 0xE0]);
        let bios_path = dir.path().join("bios.bin");
        std::fs::write(&bios_path, bios).unwrap();
        let mut disk = vec![0u8; 16 + 65_500];
        disk[..4].copy_from_slice(b"FDS\x1A");
        disk[4] = 1;
        disk[16] = 0x01;
        disk[17..31].copy_from_slice(b"*NINTENDO-HVC*");
        let mut config = crate::config::Config::default();
        config.fds.bios_path = Some(bios_path);
        let data = Some(dir.path().to_path_buf());
        let mut app = super::App::new_native(None, config, None, data);
        let sha = app.build_fds_nes(&disk, 44_100).expect("boots").pristine;
        let save = app.fds_save_path(&sha).expect("a data folder");
        std::fs::create_dir_all(save.parent().unwrap()).unwrap();
        std::fs::write(&save, b"half a disk").unwrap();
        let boot = app.build_fds_nes(&disk, 44_100).expect("boots");
        assert!(!boot.keep_save && boot.notice.is_some());
        let mut aside = save.into_os_string();
        aside.push(".corrupt.bak");
        assert_eq!(std::fs::read(&aside).unwrap(), b"half a disk");

        // v3.8.4: two sides cut by one byte parse as one. It is not that disk's save.
        let mut disk = [&disk[..], &disk[16..]].concat();
        disk[4] = 2;
        disk[16 + 100] = 1;
        let boot = app.build_fds_nes(&disk, 44_100).expect("boots");
        let save = app.fds_save_path(&boot.pristine).expect("a data folder");
        let whole = boot.nes.disk_image_bytes();
        std::fs::write(&save, &whole[..whole.len() - 1]).unwrap();
        let boot = app.build_fds_nes(&disk, 44_100).expect("boots");
        assert!(!boot.keep_save && boot.notice.is_some());
        assert_eq!(boot.nes.disk_side_count(), 2);
        let mut aside = save.clone().into_os_string();
        aside.push(".corrupt.bak");
        assert_eq!(std::fs::read(&aside).unwrap(), whole[..whole.len() - 1]);
        // The whole one is taken.
        std::fs::write(&save, &whole).unwrap();
        let boot = app.build_fds_nes(&disk, 44_100).expect("boots");
        assert!(boot.notice.is_none());
    }

    /// Where no copy of a damaged disk save can be made, it may be the player's only
    /// one: nothing writes that file while the game runs, and the player is told.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_damaged_disk_save_without_a_copy_is_never_written() {
        use crate::emu::tests::{disk_writing_fds_bios, run_until_disk_dirty, synthetic_fds_disk};
        let dir = tempfile::tempdir().unwrap();
        let bios = dir.path().join("bios.bin");
        std::fs::write(&bios, disk_writing_fds_bios()).unwrap();
        let game = dir.path().join("game.fds");
        std::fs::write(&game, synthetic_fds_disk()).unwrap();
        let mut config = crate::config::Config::default();
        config.fds.bios_path = Some(bios);
        let data = Some(dir.path().to_path_buf());
        let mut app = super::App::new_native(None, config, None, data);
        let mut play = |save: Option<&std::path::Path>| {
            app.load_rom_at(&game, 0);
            let mut core = app.emu.lock();
            run_until_disk_dirty(core.nes.as_mut().expect("the game"));
            assert!(core.flush_battery_now());
            let sha = core.fds_disk_sha256.expect("a disk");
            drop(core);
            let path = app.fds_save_path(&sha).expect("a data folder");
            assert!(save.is_none_or(|p| p == path));
            let said = app.ui.status_message.as_ref();
            (path, said.map_or_default(|s| s.text.clone()))
        };
        let (save, _) = play(None);
        assert!(save.exists(), "fixture: the game saves");

        std::fs::write(&save, b"half a disk").unwrap();
        // A folder in the copy's place: the save itself could be written.
        let mut aside = save.clone().into_os_string();
        aside.push(".corrupt.bak");
        // (In the place of every copy there may be.)
        let copies: Vec<_> = crate::atomic_write::set_aside_names(&save).collect();
        for copy in &copies {
            std::fs::create_dir_all(copy.join("x")).unwrap();
        }
        let (_, said) = play(Some(&save));
        assert_eq!(std::fs::read(&save).unwrap(), b"half a disk");
        assert!(said.contains("this session will not save"), "{said}");

        // With a copy the game saves again.
        for copy in &copies {
            std::fs::remove_dir_all(copy).unwrap();
        }
        let (_, said) = play(Some(&save));
        assert!(said.ends_with("(a copy is kept beside it)"), "{said}");
        assert_eq!(std::fs::read(&aside).unwrap(), b"half a disk");
        assert!(std::fs::read(&save).unwrap().len() > 65_000);
    }

    /// A disk save that cannot be read is still the player's: the session says so and
    /// never writes it, also when the file can be read again a moment later.
    #[cfg(unix)]
    #[test]
    fn a_disk_save_that_cannot_be_read_is_never_written() {
        use crate::emu::tests::{disk_writing_fds_bios, run_until_disk_dirty, synthetic_fds_disk};
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let bios = dir.path().join("bios.bin");
        std::fs::write(&bios, disk_writing_fds_bios()).unwrap();
        let mut config = crate::config::Config::default();
        config.fds.bios_path = Some(bios);
        let data = Some(dir.path().to_path_buf());
        let mut app = super::App::new_native(None, config, None, data);
        let disk = synthetic_fds_disk();
        let boot = app.build_fds_nes(&disk, 44_100).expect("boots");
        assert!(!boot.keep_save && boot.notice.is_none(), "no save yet");
        let save = app.fds_save_path(&boot.pristine).unwrap();
        std::fs::create_dir_all(save.parent().unwrap()).unwrap();
        std::fs::write(&save, b"the player's disk").unwrap();
        let mode = |m| {
            std::fs::set_permissions(&save, std::fs::Permissions::from_mode(m)).unwrap();
        };
        mode(0o000);
        // Root may read anything, and then this has nothing to show.
        if std::fs::read(&save).is_err() {
            let boot = app.build_fds_nes(&disk, 44_100).expect("boots");
            mode(0o600);
            assert!(boot.notice.is_some_and(|n| n.contains("will not save")));
            let mut core = app.emu.lock();
            core.set_nes(boot.nes);
            let folder = (!boot.keep_save).then_some(dir.path());
            core.bind_fds_save(Some(boot.pristine), folder);
            run_until_disk_dirty(core.nes.as_mut().unwrap());
            assert!(core.flush_battery_now());
            drop(core);
            assert_eq!(std::fs::read(&save).unwrap(), b"the player's disk");
        }
        mode(0o600);
        // Something that is no file in its place is not written either.
        std::fs::remove_file(&save).unwrap();
        std::fs::create_dir(&save).unwrap();
        assert!(app.build_fds_nes(&disk, 44_100).expect("boots").keep_save);
    }

    /// Entries of the config file that could not be read are reported to the player.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn unread_config_entries_are_reported() {
        let mut config = crate::config::Config::default();
        config
            .unread
            .push((&["input"], "x".into(), toml::Value::Integer(1)));
        let mut app = super::App::new_native(None, config, None, None);
        let said = &app.ui.status_message.as_ref().expect("said").text;
        assert!(said.ends_with("left as they are: 1"), "{said}");
        app.config.kept_file = Some("config.toml".into());
        let notice = app.unread_config_notice().expect("said");
        assert!(notice.text.ends_with("settings will not be saved"));
        // Without a ROM the window's first message must not replace it; that needs a
        // window, so it is read from the source.
        let ready = include_str!("app.rs")
            .split("\n    fn on_gfx_ready(")
            .nth(1)
            .and_then(|s| s.split("\n    }\n").next())
            .expect("there");
        assert!(ready.contains(".set_status(self.unread_config_notice().unwrap_or(hint));"));
        // A music file has a blank picture, so its player opens, whichever way it came.
        for way in ["\n    fn load_rom_at(", "\n    fn finish_start_nes("] {
            let body = include_str!("app.rs")
                .split(way)
                .nth(1)
                .and_then(|s| s.split("\n    }\n").next())
                .expect("there");
            assert!(body.contains("self.show_music_player();"), "{way}");
        }
        // Nor what a game given on the command line says as it starts.
        for start in ["\n    fn start_nes(", "\n    fn finish_start_nes("] {
            let body = include_str!("app.rs")
                .split(start)
                .nth(1)
                .and_then(|s| s.split("\n    }\n").next())
                .expect("there");
            assert!(body.contains(".add_status(") && !body.contains(".set_status("));
        }
    }

    /// v3.8.2 (S4.1) — the window thread's half of a breakpoint: the emulation
    /// thread's stop pauses the game before it lets the thread go, and the
    /// synchronous fast-forward burst ends at the hit.
    #[cfg(all(not(target_arch = "wasm32"), feature = "emu-thread"))]
    #[test]
    fn a_breakpoint_pauses_the_game_on_both_drives() {
        let mut app = test_app(None);
        app.load_rom_at(&nestest_path(), 0);
        app.set_paused(false);
        let control = crate::emu_thread::EmuControl::new();
        app.deliver_break_stop(&control);
        assert!(!app.ui.paused, "nothing stopped");
        control.stop_for_test(0xC000, app.emu.lock().installs());
        app.deliver_break_stop(&control);
        assert!(app.ui.paused, "paused");
        assert!(control.break_stop().is_none(), "and let go");

        // A pause that is refused is not reported as one: the game goes on.
        app.set_paused(false);
        let identity = {
            let core = app.emu.lock();
            rustynes_netplay::SessionIdentity::of(core.nes.as_ref().expect("loaded"))
        };
        app.netplay.start_host(0, 2, identity);
        assert!(app.netplay_is_active());
        control.stop_for_test(0xC000, app.emu.lock().installs());
        app.deliver_break_stop(&control);
        assert!(!app.ui.paused);
        let said = &app.ui.status_message.as_ref().expect("said").text;
        assert_eq!(said, "Cannot pause during netplay");
        app.netplay.leave();

        // A stop in a game that was closed or replaced before the window thread
        // got to it: the thread is let go, and nothing pauses.
        for close in [true, false] {
            app.load_rom_at(&nestest_path(), 0);
            app.set_paused(false);
            control.stop_for_test(0xC000, app.emu.lock().installs());
            if close {
                app.close_rom();
            } else {
                app.load_rom_at(&nestest_path(), 0);
            }
            app.deliver_break_stop(&control);
            assert!(!app.ui.paused, "closed: {close}");
            assert!(control.break_stop().is_none(), "closed: {close}");
        }
        app.load_rom_at(&nestest_path(), 0);

        app.set_paused(false);
        let (pc, cycle) = {
            let mut core = app.emu.lock();
            let nes = core.nes.as_mut().expect("loaded");
            // Past the power-on call, then armed where the machine stands.
            nes.run_frame();
            nes.run_frame();
            let pc = nes.cpu().pc;
            nes.add_breakpoint(pc);
            (pc, nes.cycle())
        };
        app.produce_fast_forward_frames();
        assert!(app.ui.paused, "the burst pauses too");
        let core = app.emu.lock();
        let nes = core.nes.as_ref().expect("loaded");
        assert_eq!((nes.cpu().pc, nes.cycle()), (pc, cycle), "and ends there");
    }

    /// Write an 8-pixel-wide RGBA image.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    fn write_sheet(path: &std::path::Path, rgba: &[u8]) {
        let rows = u32::try_from(rgba.len() / 32).expect("small");
        let file = std::fs::File::create(path).expect("created");
        let mut png = png::Encoder::new(file, 8, rows);
        png.set_color(png::ColorType::Rgba);
        png.write_header()
            .and_then(|mut w| w.write_image_data(rgba))
            .expect("written");
    }

    /// An app running nestest with an HD pack and its music on.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    fn app_with_hd_pack(dir: &std::path::Path) -> super::App {
        use crate::hd_audio::{HdAudioMixer, HdAudioTrack, TrackKind};
        std::fs::write(
            dir.join("hires.txt"),
            "<ver>106\n<scale>1\n<img>tiles.png\n<tile>0,20,00000000,0,0,1,Y\n",
        )
        .expect("hires.txt");
        write_sheet(&dir.join("tiles.png"), &[255; 8 * 8 * 4]);
        let mut app = test_app(None);
        app.load_rom_at(&nestest_path(), 0);
        assert!(app.load_hd_pack_from_path(dir), "the pack loads");
        let track = HdAudioTrack {
            kind: TrackKind::Bgm,
            album: 0,
            track: 0,
            pcm: vec![0.5; 64].into(),
        };
        let mut core = app.emu.lock();
        core.hd_audio = HdAudioMixer::new(vec![track], 44_100);
        assert!(core.hd_audio.is_some());
        assert!(core.nes.as_ref().is_some_and(Nes::hd_tile_telemetry));
        core.hd_seen.chr = vec![1; 0x2000];
        drop(core);
        app
    }

    /// v3.8.2 (S4.3) — an HD pack belongs to its game: closing the game, opening
    /// another and a pack that fails to load each drop the picture half and the
    /// music half together, and the redraw after a close composites nothing.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    #[test]
    fn an_hd_pack_goes_with_its_game() {
        let gone = |app: &super::App, when: &str| {
            assert!(app.hd_compositor.is_none(), "{when}: picture");
            let core = app.emu.lock();
            assert!(core.hd_audio.is_none(), "{when}: music");
            let armed = core.nes.as_ref().is_some_and(Nes::hd_tile_telemetry);
            assert!(!armed, "{when}: the console's telemetry");
            assert!(core.hd_seen.chr.is_empty(), "{when}: tiles");
        };
        let composite = |app: &mut super::App| {
            super::App::composite_hd_frame(
                app.hd_compositor.as_mut(),
                (&app.present_staging, &app.present_hd_tiles),
                &app.present_chr_snapshot,
                &app.present_watched_mem,
                app.present_bg_scroll,
                &mut app.hd_shown,
            )
        };
        let dir = tempfile::tempdir().expect("tempdir");

        let mut app = app_with_hd_pack(dir.path());
        app.close_rom();
        // What the redraw does next: the picture is there, the tile sources not.
        assert_eq!(app.present_staging.len(), 256 * 240 * 4);
        assert_eq!(app.present_hd_tiles.len(), 0);
        assert_eq!(composite(&mut app), None, "nothing to draw over");
        gone(&app, "closed");

        // Tile sources that are not a whole picture are never composited.
        let mut app = app_with_hd_pack(dir.path());
        app.stage_no_rom_present();
        app.present_hd_tiles.clear();
        assert_eq!(composite(&mut app), None);

        // The next game has no pack.
        app.load_rom_at(&nestest_path(), 0);
        gone(&app, "switched");

        let mut app = app_with_hd_pack(dir.path());
        assert!(!app.load_hd_pack_from_path(&dir.path().join("absent")));
        gone(&app, "failed");
    }

    /// v3.8.2 (S4.8) — a ROM given on the command line gets the shader and the HD
    /// pack chosen for it, as one opened from the menu does. `finish_start_nes`
    /// needs an event loop, so that it asks for them is read from the source.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_startup_rom_gets_its_per_game_look() {
        let mut app = test_app(None);
        let before = app.config.graphics.shader_stack.clone();
        let mut cfg = crate::per_game::PerGameConfig::default();
        app.apply_per_game_shader(Some(&cfg));
        cfg.shader_preset = Some("no such preset".into());
        app.apply_per_game_shader(Some(&cfg));
        assert_eq!(
            app.config.graphics.shader_stack, before,
            "nothing asked for"
        );
        cfg.shader_preset = Some("CRT-Royale".into());
        let wanted = app.config.graphics.shader_presets.resolve("CRT-Royale");
        assert!(wanted.is_some() && wanted.as_ref() != Some(&before));
        app.apply_per_game_shader(Some(&cfg));
        assert_eq!(Some(&app.config.graphics.shader_stack), wanted.as_ref());
        // It is the game's: a save keeps the player's own, and so does the next game.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        app.config.save_to(&path).unwrap();
        let saved = crate::config::Config::load_from(&path).unwrap();
        assert_eq!(saved.graphics.shader_stack, before);
        app.apply_per_game_shader(None);
        assert_eq!(app.config.graphics.shader_stack, before);
        // A load that fails leaves the running game its look; closing it does not.
        app.apply_per_game_shader(Some(&cfg));
        std::fs::write(dir.path().join("bad.nes"), b"no game").unwrap();
        app.load_rom_at(&dir.path().join("bad.nes"), 0);
        assert_eq!(Some(&app.config.graphics.shader_stack), wanted.as_ref());
        app.close_rom();
        assert_eq!(app.config.graphics.shader_stack, before);
        // One the player changes while the game runs is the player's from then on.
        app.apply_per_game_shader(Some(&cfg));
        app.config.graphics.shader_stack.passes[0].enabled = false;
        let changed = app.config.graphics.shader_stack.clone();
        app.config.save_to(&path).unwrap();
        let saved = crate::config::Config::load_from(&path).unwrap();
        assert_eq!(saved.graphics.shader_stack, changed);
        app.apply_per_game_shader(None);
        assert_eq!(app.config.graphics.shader_stack, changed);

        // An empty stack leaves the picture to the player's CRT or NTSC filter, which a
        // stack turns off. That needs a window, so it is read from the source: every
        // stack is applied by the one function that puts the filter back.
        let code = include_str!("app.rs")
            .split("\n#[cfg(test)]\nmod tests {")
            .next()
            .expect("there");
        assert_eq!(code.matches(".apply_shader_stack(").count(), 1);
        assert_eq!(code.matches("Self::apply_post_process(").count(), 3);

        let start = include_str!("app.rs")
            .split("\n    fn finish_start_nes(")
            .nth(1)
            .and_then(|s| s.split("\n    }\n").next())
            .expect("there");
        for call in ["apply_per_game_shader(", "maybe_load_hd_pack_for_rom("] {
            assert_eq!(start.matches(call).count(), 1, "{call}");
        }
        // v3.8.4: the Vs. notice comes after everything that sets the status line anew.
        let notice = start.find("also_say(vs_notice)").expect("said");
        for call in [
            "add_status(",
            "maybe_load_hd_pack_for_rom(",
            "load_ra_game(",
        ] {
            assert!(start.rfind(call).expect(call) < notice, "{call}");
        }
    }

    /// v3.8.2 (S4.14) — a recording carries its attestation with the settings a
    /// new player has, run-ahead 1 among them: while a movie records, no frame
    /// runs ahead (`EmuCore::effective_run_ahead`). A Reset, a Power Cycle and a
    /// loaded state are not in a movie, so a recording that spans one says so by
    /// having none, instead of failing its own replay.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_recording_is_attested_with_run_ahead_on_and_not_across_a_reset() {
        use rustynes_core::VerifyOutcome;
        let bytes = one_tile_rom(true);
        let dir = tempfile::tempdir().expect("tempdir");
        let rom = dir.path().join("one.nes");
        std::fs::write(&rom, &bytes).expect("written");
        for branch in [false, true] {
            for spanned in ["nothing", "reset", "power cycle", "state"] {
                let name = format!("branch {branch}, across {spanned}");
                let mut app = test_app(None);
                app.load_rom_at(&rom, 0);
                assert_eq!(app.config.input.run_ahead, 1, "the shipped default");
                for _ in 0..4 {
                    app.produce_one_frame();
                }
                let state = app.emu.lock().save_state_blob().expect("a game").1;
                if branch {
                    app.handle_movie_branch();
                } else {
                    app.handle_movie_record_toggle();
                }
                for _ in 0..6 {
                    app.produce_one_frame();
                }
                match spanned {
                    "reset" => app.do_reset(),
                    "power cycle" => app.do_power_cycle(),
                    "state" => {
                        let mut emu = app.emu.lock();
                        emu.restore_state_blob(&state).expect("its own state");
                    }
                    _ => {}
                }
                for _ in 0..6 {
                    app.produce_one_frame();
                }
                let movie = app.emu.lock().finish_recording().expect("recorded");
                assert_eq!(movie.len(), 12, "{name}");
                assert_eq!(movie.attestation.is_some(), spanned == "nothing", "{name}");
                assert_eq!(
                    super::movie_saved_status(&movie).text,
                    if spanned == "nothing" {
                        crate::tf!(MovieSaved, 12)
                    } else {
                        crate::tf!(MovieSavedUnattested, 12)
                    },
                    "{name}"
                );
                if spanned == "nothing" {
                    let mut nes = Nes::from_rom(&bytes).expect("rom");
                    let outcome = movie.verify(&mut nes);
                    assert!(
                        matches!(outcome, Ok(VerifyOutcome::Match { frames: 12, .. })),
                        "{name}: {outcome:?}"
                    );
                }
            }
        }
    }

    /// A game that shows one tile (the bytes 16 down to 1) at column 5, row 5,
    /// scrolled three pixels, from CHR-ROM or from CHR-RAM it fills itself.
    #[cfg(not(target_arch = "wasm32"))]
    fn one_tile_rom(chr_rom: bool) -> Vec<u8> {
        #[rustfmt::skip]
        let code = [
            0x2C, 0x02, 0x20, 0x10, 0xFB, 0x2C, 0x02, 0x20, 0x10, 0xFB, // two vblanks
            0xA9, 0x3F, 0x8D, 0x06, 0x20, 0xA9, 0x01, 0x8D, 0x06, 0x20, // $3F01:
            0xA9, 0x16, 0x8D, 0x07, 0x20, 0xA9, 0x2A, 0x8D, 0x07, 0x20, // three colours
            0xA9, 0x12, 0x8D, 0x07, 0x20,
            0xA9, 0x00, 0x8D, 0x06, 0x20, 0xA9, 0x10, 0x8D, 0x06, 0x20, // $0010:
            0xA2, 0x10, 0x8A, 0x8D, 0x07, 0x20, 0xCA, 0xD0, 0xF9,       // X, 16 down to 1
            0xA9, 0x20, 0x8D, 0x06, 0x20, 0xA9, 0xA5, 0x8D, 0x06, 0x20, // $20A5:
            0xA9, 0x01, 0x8D, 0x07, 0x20,                               // tile 1
            0xA9, 0x00, 0x8D, 0x06, 0x20, 0x8D, 0x06, 0x20,             // address back
            0xA9, 0x03, 0x8D, 0x05, 0x20, 0xA9, 0x00, 0x8D, 0x05, 0x20, // scroll 3, 0
            0xA9, 0x0A, 0x8D, 0x01, 0x20,                               // background on
        ];
        let mut prg = vec![0xEA; 0x4000];
        prg[..code.len()].copy_from_slice(&code);
        let end = 0xC000 + u16::try_from(code.len()).expect("small");
        prg[code.len()] = 0x4C;
        prg[code.len() + 1..code.len() + 3].copy_from_slice(&end.to_le_bytes());
        prg[0x3FFC..0x3FFE].copy_from_slice(&[0x00, 0xC0]);
        let mut rom = b"NES\x1A\x01\x00\0\0\0\0\0\0\0\0\0\0".to_vec();
        rom[5] = u8::from(chr_rom);
        rom.extend_from_slice(&prg);
        if chr_rom {
            let mut chr = vec![0; 0x2000];
            for (i, b) in (0..16).zip(&mut chr[0x10..0x20]) {
                *b = 16 - i;
            }
            rom.extend_from_slice(&chr);
        }
        rom
    }

    /// One redraw's worth of HD work, as both render branches do it.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    fn hd_redraw(app: &mut super::App) -> Option<(u32, u32)> {
        {
            let mut core = app.emu.lock();
            app.present_staging.clone_from(&core.present_fb);
            super::App::snapshot_hd_inputs(
                &mut core,
                (
                    app.hd_compositor.as_ref(),
                    app.hd_pack_builder
                        .as_ref()
                        .is_some_and(crate::hdpack_builder::HdPackBuilder::active),
                ),
                &mut app.present_hd_tiles,
                &mut app.present_chr_snapshot,
                &mut app.present_watched_mem,
                &mut app.present_bg_scroll,
                &mut app.hd_shown,
            );
        }
        if let Some(builder) = app.hd_pack_builder.as_mut() {
            let fetched = app.present_chr_snapshot.fetched();
            builder.observe(&app.present_staging, &app.present_hd_tiles, fetched);
        }
        super::App::composite_hd_frame(
            app.hd_compositor.as_mut(),
            (&app.present_staging, &app.present_hd_tiles),
            &app.present_chr_snapshot,
            &app.present_watched_mem,
            app.present_bg_scroll,
            &mut app.hd_shown,
        )
    }

    /// v3.8.2 — a loaded state, a Reset, a Power Cycle and a seek leave the last picture on
    /// the screen until a frame runs, and so the HD pack's: its tiles, conditions and frame
    /// number are kept with it. The next frame shown brings its own.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    #[test]
    fn a_paused_hd_picture_outlasts_a_loaded_state() {
        type Change = fn(&mut super::App, &[u8]);
        let changes: [(&str, Change); 4] = [
            ("state", |app, state| {
                app.emu.lock().restore_state_blob(state).expect("loads");
            }),
            ("reset", |app, _| {
                app.emu.lock().nes.as_mut().expect("a game").reset();
            }),
            ("power cycle", |app, _| app.do_power_cycle()),
            // What a TAStudio or movie seek does: frames run that are not shown.
            ("seek", |app, state| {
                let mut core = app.emu.lock();
                let nes = core.nes.as_mut().expect("a game");
                nes.restore(state).expect("loads");
                nes.run_frame();
            }),
        ];
        for (name, change) in changes {
            let dir = tempfile::tempdir().expect("tempdir");
            let mut app = app_with_hd_pack(dir.path());
            app.produce_one_frame();
            let (_, state) = app.emu.lock().save_state_blob().expect("a state");
            for _ in 0..20 {
                app.produce_one_frame();
            }
            let seen = |app: &mut super::App| {
                hd_redraw(app);
                let hd = app.hd_compositor.as_ref().expect("loaded").frame().to_vec();
                let core = app.emu.lock();
                (
                    hd,
                    core.present_fb.clone(),
                    app.hd_shown.pictures,
                    app.hd_shown.drawn,
                )
            };
            let before = seen(&mut app);
            change(&mut app, &state);
            assert!(seen(&mut app) == before, "{name}: the same picture");
            app.produce_one_frame();
            let (_, _, pictures, drawn) = seen(&mut app);
            assert_eq!(pictures, before.2 + 1, "{name}");
            assert_eq!(drawn, Some(app.emu.lock().hd_seen.frame), "{name}");
        }
    }

    /// v3.8.2 — the HD-Pack Builder without a pack reads a frame once, too, and not again
    /// at each redraw.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    #[test]
    fn the_hd_pack_builder_reads_a_frame_once() {
        let mut app = test_app(None);
        app.load_rom_at(&nestest_path(), 0);
        app.hd_pack_builder_start();
        for _ in 0..10 {
            app.produce_one_frame();
        }
        assert_eq!(hd_redraw(&mut app), None, "no pack");
        assert_eq!(app.present_hd_tiles.len(), 256 * 240);
        app.present_chr_snapshot.bytes[0] ^= 0xFF;
        let marked = app.present_chr_snapshot.clone();
        hd_redraw(&mut app);
        assert!(app.present_chr_snapshot == marked, "not read again");
        app.produce_one_frame();
        hd_redraw(&mut app);
        assert!(app.present_chr_snapshot != marked, "the next frame is");
    }

    /// v3.8.3 (`T-HDPACK-IDS-AFTER-STEP`) — a redraw goes by the numbers of the tiles as they
    /// were captured. Read from the console again after the debugger had stepped on, they
    /// named tiles that the captured bytes do not have, or other ones.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    #[test]
    fn a_redraw_after_a_step_has_the_captured_tiles() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut app = app_with_hd_pack(dir.path());
        for _ in 0..10 {
            app.produce_one_frame();
        }
        hd_redraw(&mut app);
        let (tiles, shown) = (
            app.present_hd_tiles.clone(),
            app.present_chr_snapshot.clone(),
        );
        assert!(shown.ids.iter().any(|&id| id != shown.ids[0]), "a picture");
        {
            let mut core = app.emu.lock();
            let nes = core.nes.as_mut().expect("a game");
            for tile in 0x2000..0x23C0 {
                nes.debug_poke_ppu(tile, 0x30 | tile.to_le_bytes()[0] & 0x0F);
            }
            let frame = nes.frame();
            while nes.frame() == frame {
                nes.step_instruction();
            }
            assert_ne!(nes.hd_tile_content_ids(), shown.ids, "the console went on");
            core.present_fb[0] ^= 0xFF;
        }
        hd_redraw(&mut app);
        assert!(app.present_chr_snapshot == shown, "the captured ones");
        assert!(app.present_hd_tiles == tiles, "and their records");
    }

    /// What a redraw costs under the emulator lock with a pack loaded:
    /// `RUSTYNES_SNAPSHOT_PROBE` captures (default 100) of a frame that is on screen
    /// already, or with `RUSTYNES_SNAPSHOT_NEW` set of one whose picture changed; with
    /// `RUSTYNES_SNAPSHOT_COPY`, the plain copies v3.8.1 made. Take the difference of two
    /// counts under `perf stat -e instructions:u`.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    #[test]
    #[ignore = "measurement probe; run explicitly"]
    fn hd_snapshot_cost_probe() {
        let set = |name| std::env::var_os(name).is_some();
        let count = std::env::var("RUSTYNES_SNAPSHOT_PROBE").map_or(100, |n| n.parse().unwrap());
        let (new, copy) = (set("RUSTYNES_SNAPSHOT_NEW"), set("RUSTYNES_SNAPSHOT_COPY"));
        let dir = tempfile::tempdir().expect("tempdir");
        let mut app = app_with_hd_pack(dir.path());
        app.produce_one_frame();
        for _ in 0..count {
            let mut core = app.emu.lock();
            core.present_fb[0] ^= u8::from(new);
            if copy {
                let nes = core.nes.as_ref().expect("a game");
                app.present_hd_tiles.clear();
                app.present_hd_tiles.extend_from_slice(nes.hd_tile_source());
                app.present_chr_snapshot.bytes.clone_from(&core.hd_seen.chr);
                app.present_watched_mem.clone_from(&core.hd_seen.watched);
                std::hint::black_box(&app.present_hd_tiles);
                continue;
            }
            super::App::snapshot_hd_inputs(
                &mut core,
                (app.hd_compositor.as_ref(), false),
                &mut app.present_hd_tiles,
                &mut app.present_chr_snapshot,
                &mut app.present_watched_mem,
                &mut app.present_bg_scroll,
                &mut app.hd_shown,
            );
            assert!(core::mem::take(&mut app.hd_shown.new) || !new);
        }
    }

    /// v3.8.2 (S3.9) — a pack's animation goes by the game's frames. It went by the
    /// pictures drawn, so it ran twice as fast on a 120 Hz display and went on while the
    /// game was paused. A redraw with nothing new keeps the picture it has.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    #[test]
    fn an_hd_packs_animation_goes_by_the_games_frames() {
        let dir = tempfile::tempdir().expect("tempdir");
        let rom = dir.path().join("one.nes");
        std::fs::write(&rom, one_tile_rom(true)).expect("written");
        let text = "<ver>106\n<scale>1\n<img>tiles.png\n<condition>odd,frameRange,2,1\n\
                    [odd]<tile>0,1,00000000,0,0,1,Y\n";
        std::fs::write(dir.path().join("hires.txt"), text).expect("written");
        write_sheet(
            &dir.path().join("tiles.png"),
            &[255, 0, 255, 255].repeat(64),
        );
        let mut app = test_app(None);
        app.load_rom_at(&rom, 0);
        assert!(app.load_hd_pack_from_path(dir.path()));
        for _ in 0..8 {
            app.produce_one_frame();
        }
        for ahead in [0, 1, 1, 1] {
            // The frame shown is the one that ran ahead, and the pack goes by that.
            app.config.input.run_ahead = ahead;
            app.produce_one_frame();
            let frame = app.emu.lock().nes.as_ref().expect("a game").frame() + u64::from(ahead);
            for redraw in 0..3 {
                assert_eq!(hd_redraw(&mut app), Some((256, 240)));
                let shown = app.hd_compositor.as_ref().expect("loaded").frame();
                let painted = shown != app.present_staging.as_slice();
                assert_eq!(painted, frame % 2 == 1, "frame {frame}, redraw {redraw}");
                assert_eq!(app.hd_shown.drawn, Some(frame));
            }
        }
        assert_eq!(
            app.hd_shown.pictures, 4,
            "one for each frame shown, of 12 redraws"
        );
        // A picture that changes under one frame number (a loaded state) is drawn.
        app.emu.lock().present_fb[0] ^= 0xFF;
        hd_redraw(&mut app);
        let shown = app.hd_compositor.as_ref().expect("loaded").frame();
        assert_eq!(shown[0], app.present_staging[0]);
        // Without a frame's own capture the tiles are read here: the first redraw may
        // find another picture's, the next ones find the same.
        app.emu.lock().seeked();
        assert!(!app.emu.lock().hd_seen.captured);
        hd_redraw(&mut app);
        {
            let core = app.emu.lock();
            let now = core.nes.as_ref().expect("a game").hd_tile_contents();
            assert_eq!(app.present_chr_snapshot.bytes, now.as_flattened());
        }
        let drawn = app.hd_shown.pictures;
        for _ in 0..3 {
            hd_redraw(&mut app);
        }
        assert_eq!(app.hd_shown.pictures, drawn, "nothing new to draw");
        // Another pack's first picture does not take an old one's number.
        let drawn = app.hd_shown.pictures;
        assert!(app.load_hd_pack_from_path(dir.path()));
        hd_redraw(&mut app);
        assert_eq!(app.hd_shown.pictures, drawn + 1);
    }

    /// v3.8.2 (S4.4) — the HD-Pack Builder from end to end: capture a game's tile,
    /// repaint the sheet, load the pack and see the new picture, for a CHR-ROM and
    /// a CHR-RAM game, scrolled, with run-ahead off and on.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    #[test]
    fn a_built_hd_pack_replaces_what_it_captured() {
        const PAINT: [u8; 4] = [255, 0, 255, 255];
        let armed = |app: &super::App| {
            let core = app.emu.lock();
            core.nes.as_ref().is_some_and(Nes::hd_tile_telemetry)
        };
        for (chr_rom, run_ahead) in [(true, 0), (false, 0), (true, 1), (false, 1)] {
            let name = format!("CHR-ROM {chr_rom}, run-ahead {run_ahead}");
            let dir = tempfile::tempdir().expect("tempdir");
            let rom = dir.path().join("one.nes");
            std::fs::write(&rom, one_tile_rom(chr_rom)).expect("written");
            let mut app = test_app(None);
            app.load_rom_at(&rom, 0);
            app.config.input.run_ahead = run_ahead;
            // Past the frame it switches the picture on in the middle of.
            for _ in 0..8 {
                app.produce_one_frame();
            }
            assert!(!app.hd_in_use());
            app.hd_pack_builder_start();
            assert!(app.hd_in_use(), "{name}: no lock-free picture");
            assert!(armed(&app), "{name}: before the first frame it reads");
            for _ in 0..3 {
                app.produce_one_frame();
                assert_eq!(hd_redraw(&mut app), None, "{name}: no pack yet");
            }
            let builder = app.hd_pack_builder.as_ref().expect("recording");
            assert_eq!(builder.tile_count(), 1, "{name}: the one tile");

            // Nothing is lost by a save that is cancelled or fails.
            app.finish_hd_pack(None, false);
            app.finish_hd_pack(Some(&rom), false);
            assert!(app.hd_pack_builder.is_some(), "{name}: kept");
            assert!(armed(&app), "{name}: and going on");
            let pack = dir.path().join("pack");
            app.finish_hd_pack(Some(&pack), false);
            assert!(app.hd_pack_builder.is_none(), "{name}: written");
            assert!(!armed(&app), "{name}: with nothing to read it");

            // The sheet holds the tile as it is, not as the screen's cells cut it.
            let mut png = png::Decoder::new(std::io::BufReader::new(
                std::fs::File::open(pack.join("tiles.png")).expect("written"),
            ))
            .read_info()
            .expect("a png");
            let mut sheet = vec![0; png.output_buffer_size().expect("small")];
            let info = png.next_frame(&mut sheet).expect("decoded");
            assert_eq!((info.width, info.height), (128, 8), "{name}");
            for (row, (lo, hi)) in (1..=8u8).rev().map(|n| (n + 8, n)).enumerate() {
                for col in 0..8 {
                    let shown = (lo | hi) & (0x80 >> col) != 0;
                    let alpha = sheet[(row * 128 + col) * 4 + 3];
                    assert_eq!(alpha == 255, shown, "{name}: texel {col},{row}");
                }
            }

            write_sheet(&pack.join("tiles.png"), &PAINT.repeat(64));
            assert!(app.load_hd_pack_from_path(&pack), "{name}: loads");
            // Armed, with a whole buffer that no frame has filled: the stock picture.
            assert!(armed(&app), "{name}: the pack");
            assert_eq!(hd_redraw(&mut app), Some((256, 240)), "{name}");
            assert_eq!(app.present_hd_tiles.len(), 256 * 240);
            let frame = app.hd_compositor.as_ref().expect("loaded").frame();
            assert!(frame == app.present_staging, "{name}: not yet");
            app.produce_one_frame();
            assert_eq!(hd_redraw(&mut app), Some((256, 240)), "{name}");
            let frame = app.hd_compositor.as_ref().expect("loaded").frame();
            let mut painted = 0;
            for (px, rec) in app.present_hd_tiles.iter().enumerate() {
                let was = &app.present_staging[px * 4..px * 4 + 4];
                let is = &frame[px * 4..px * 4 + 4];
                if rec.chr_addr == rustynes_core::rustynes_ppu::HD_TILE_NONE {
                    assert_eq!(is, was, "{name}: pixel {px}");
                } else {
                    assert_eq!(is, PAINT, "{name}: pixel {px}");
                    painted += 1;
                }
            }
            assert!(painted > 20, "{name}: {painted}");
        }
        // The redraw needs a window: that it asks, and that both of its branches
        // show the Builder the frame, is read from the source.
        let src = include_str!("app.rs");
        let src = &src[..src.find("\n#[cfg(test)]\nmod tests {").expect("there")];
        for (what, times) in [
            ("let hd_active = self.hd_in_use();", 1),
            ("Self::snapshot_hd_inputs(", 2),
            ("builder.observe(&self.present_staging", 2),
            // v3.8.2 (S4.5) — and the pixel inspector, which went away while a
            // tool panel was open.
            ("hd_pixel_panel::show(", 2),
            ("debugger.set_hd_pixel_state(", 2),
        ] {
            assert_eq!(src.matches(what).count(), times, "{what}");
        }
    }

    /// v3.8.2 — the HD-Pack Builder records the game it was started in: another
    /// game's tiles stay out of the pack, nothing is lost by the change, and back
    /// in the first game it goes on.
    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
    #[test]
    fn the_hd_pack_builder_records_one_game() {
        let dir = tempfile::tempdir().expect("tempdir");
        let rom = dir.path().join("one.nes");
        std::fs::write(&rom, one_tile_rom(true)).expect("written");
        let mut app = test_app(None);
        app.load_rom_at(&rom, 0);
        let play = |app: &mut super::App| {
            for _ in 0..8 {
                app.produce_one_frame();
            }
            hd_redraw(app);
            app.produce_one_frame();
            hd_redraw(app);
            let core = app.emu.lock();
            let armed = core.nes.as_ref().is_some_and(Nes::hd_tile_telemetry);
            drop(core);
            let builder = app.hd_pack_builder.as_ref().expect("kept");
            (builder.tile_count(), armed)
        };
        for _ in 0..8 {
            app.produce_one_frame();
        }
        app.hd_pack_builder_start();
        assert_eq!(play(&mut app), (1, true));
        app.load_rom_at(&nestest_path(), 0);
        assert_eq!(play(&mut app), (1, false), "another game");
        app.finish_hd_pack(None, false);
        let said = &app.ui.status_message.as_ref().expect("said").text;
        assert!(!said.contains("still recording"), "it waits: {said}");
        app.close_rom();
        assert_eq!(play(&mut app), (1, false), "no game");
        app.load_rom_at(&rom, 0);
        assert!(play(&mut app).1, "the first again");
        app.load_rom_at(&nestest_path(), 0);
        app.finish_hd_pack(Some(&dir.path().join("pack")), false);
        assert!(app.hd_pack_builder.is_none(), "saved from the other game");
    }

    /// v3.7.2 — a test-built `App` has no config destination, and the paths
    /// that save settings (the Recent-ROMs update in `load_rom_at`, Close ROM)
    /// persist nothing. `Config::save` panics under `cfg(test)`, so if any of
    /// these reached it this test would fail instead of writing the
    /// developer's real `config.toml`.
    #[test]
    fn a_test_app_never_persists_settings() {
        let mut app = test_app(None);
        assert!(app.config_path.is_none(), "no config destination");
        assert!(app.data_dir.is_none(), "no data directory");
        app.save_config().expect("a no-op without a destination");
        app.load_rom_at(&nestest_path(), 0);
        assert_eq!(
            app.config.recent_roms.paths.len(),
            1,
            "the MRU list is updated in memory"
        );
        app.close_rom();
    }

    /// v3.7.4 audit (#695's final Antigravity round): a failed settings save
    /// at a site with no caller to return it to is reported, not dropped.
    /// The destination sits under a regular FILE, so the save fails on every
    /// platform without touching anything outside the tempdir.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_failed_settings_save_is_reported() {
        let dir = tempfile::tempdir().expect("tempdir");
        let blocker = dir.path().join("not-a-dir");
        std::fs::write(&blocker, b"x").expect("write the blocker");
        let mut app = test_app(None);
        app.config_path = Some(blocker.join("config.toml"));
        assert!(app.save_config().is_err(), "the save itself fails");
        assert!(!app.save_config_or_warn(), "and the wrapper says so");
        assert!(
            app.ui
                .status_message
                .as_ref()
                .is_some_and(|m| m.text.starts_with("Saving the settings failed")),
            "and the status bar shows it"
        );
        app.config_path = Some(dir.path().join("config.toml"));
        assert!(app.save_config_or_warn(), "a writable destination saves");
        assert!(dir.path().join("config.toml").exists());
    }

    /// v3.8.2 — while a panel's write runs, the emulator lock is free: the game does not
    /// wait for the disk, nor for another edit of the same file.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_game_can_run_while_a_panels_write_does() {
        use crate::after_ui::{For, UiPass, write};
        let mut app = test_app(None);
        app.run_after_ui();
        let (say, was_free) = std::sync::mpsc::channel();
        {
            let _lock = app.emu.lock();
            let _pass = UiPass::enter();
            let emu = app.emu.clone();
            let look = move || say.send(emu.try_lock().is_some()).unwrap();
            write(For::Program, look, |(), _| {});
        }
        assert!(was_free.try_recv().is_err(), "not in the pass");
        app.run_after_ui();
        assert_eq!(was_free.try_recv(), Ok(true), "the lock was free");
    }

    /// v3.8.2 — what a panel queued is written before the game changes: it is that
    /// game's, and a load reads some of the same files.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_queued_write_is_done_before_the_game_changes() {
        use crate::after_ui::{For, write};
        let mut app = test_app(None);
        app.run_after_ui();
        for load in [true, false, true] {
            let before = app.emu.lock().installs();
            let (say, seen) = std::sync::mpsc::channel();
            let emu = app.emu.clone();
            let look = move || say.send(emu.lock().installs()).unwrap();
            write(For::Program, look, |(), _| {});
            if load {
                app.load_rom_at(&nestest_path(), 0);
            } else {
                app.close_rom();
            }
            assert_eq!(seen.try_recv(), Ok(before), "load: {load}");
            assert_ne!(app.emu.lock().installs(), before);
        }
    }

    /// v3.8.2 — a chooser asked for in the turn that ends the program is not opened.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn no_chooser_opens_when_the_program_ends() {
        use crate::after_ui::{Chooser, For};
        let mut app = test_app(None);
        app.run_after_ui();
        let button = Chooser::default();
        let (say, opened) = std::sync::mpsc::channel();
        button.ask(For::Program, move || say.send(()).unwrap(), |(), _| {});
        app.should_exit = true;
        app.run_after_ui();
        assert!(!button.is_open());
        // Its thread would have said so, or never been: the sender is gone.
        assert!(opened.recv().is_err());
    }

    /// v3.8.2 — a setting that was being dragged when the program was closed is written.
    /// The save is queued like every other, and no pass comes to run the queue.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn what_is_unsaved_when_the_loop_ends_is_written() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        let mut app = test_app(None);
        app.run_after_ui();
        app.config_path = Some(path.clone());
        app.write_what_is_left();
        assert!(!path.exists(), "nothing was changed");
        app.config.audio.sample_rate = 48_003;
        app.ui.settings_unsaved = true;
        app.write_what_is_left();
        let saved = crate::config::Config::load_from(&path).expect("written");
        assert_eq!(saved.audio.sample_rate, 48_003);
    }

    /// v3.7.2 — a bare launch starts in exactly the state File > Close ROM
    /// leaves: no startup ROM, no bytes, no label, no console, and a BLACK
    /// full-size present frame in both halves (RGBA zeros and, so a persisted
    /// Bisqwit / index-shader config shows black rather than index 0's gray,
    /// the palette-index half at 0x0F).
    #[test]
    fn a_bare_app_starts_in_the_close_rom_state() {
        use crate::gfx::{NES_H, NES_W};
        let app = test_app(None);
        assert!(!app.has_startup_rom());
        assert!(app.startup_rom_path.is_none());
        assert!(app.rom_bytes.is_empty(), "no ROM bytes");
        assert!(app.rom_label.is_empty(), "no label");
        assert!(app.bundle.is_none());
        assert_eq!(super::window_title(&app.rom_label), "RustyNES");
        {
            let emu = app.emu.lock();
            assert!(emu.nes.is_none() && emu.dual.is_none(), "no console");
        }
        let n = (NES_W * NES_H) as usize;
        assert_eq!(app.present_staging.len(), n * 4, "a full RGBA frame");
        assert!(app.present_staging.iter().all(|&b| b == 0), "black");
        assert_eq!(app.present_index_staging.len(), n, "a full index frame");
        // 0x0F is the palette's black, the index `blank_present_staging`
        // fills with (index 0 is the backdrop gray).
        assert!(app.present_index_staging.iter().all(|&i| i == 0x0F));
    }

    /// v3.7.2 — a SUPPLIED ROM is a startup ROM even
    /// when the file is empty. `on_gfx_ready` must start the console for it so
    /// `start_nes` fails with "rom is truncated" as v3.7.1 did, rather than
    /// the session silently opening the no-ROM shell under the title
    /// `RustyNES - empty.nes` (as deciding on `rom_bytes.is_empty()` would).
    #[test]
    fn a_zero_byte_startup_rom_is_still_started() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("empty.nes");
        std::fs::write(&path, b"").unwrap();
        let rom = super::load_startup_rom(&path).unwrap();
        assert!(rom.bytes.is_empty(), "the file really is empty");
        let app = test_app(Some(rom));
        assert!(
            app.has_startup_rom(),
            "a given ROM goes to start_nes, which reports it"
        );
        assert_eq!(app.startup_rom_path.as_deref(), Some(path.as_path()));
        assert_eq!(super::window_title(&app.rom_label), "RustyNES - empty.nes");
        // Not staged as the no-ROM shell either.
        assert!(app.present_staging.is_empty(), "not the no-ROM frame");
    }

    /// v3.7.2 — the first ROM loaded from the menu after
    /// a bare launch resolves the pacing regime. Before, nothing did: the
    /// startup path's `resolve_pacing` lives in `finish_start_nes`, which a
    /// bare launch never reaches, so the game kept the constructor's
    /// `Wallclock` placeholder whatever `pacing_mode` said. "vrr" is the case
    /// that needs no display to decide (it does not consult the refresh).
    #[test]
    fn the_first_menu_loaded_rom_resolves_pacing() {
        let mut app = test_app(None);
        app.config.graphics.pacing_mode = "vrr".to_string();
        assert_eq!(app.active_pacing, super::ActivePacing::Wallclock);
        app.load_rom_at(&nestest_path(), 0);
        assert!(app.emu.lock().nes.is_some(), "nestest installed");
        assert_eq!(app.active_pacing, super::ActivePacing::Vrr);
    }

    /// v3.7.2 — closing a ROM returns the label (hence the window title, which
    /// `close_rom` now re-applies) to plain `RustyNES`.
    #[test]
    fn close_rom_returns_to_the_untitled_shell() {
        let mut app = test_app(None);
        app.load_rom_at(&nestest_path(), 0);
        assert_eq!(
            super::window_title(&app.rom_label),
            "RustyNES - nestest.nes"
        );
        app.close_rom();
        assert!(app.rom_label.is_empty(), "the label is cleared");
        assert_eq!(super::window_title(&app.rom_label), "RustyNES");
        assert!(app.emu.lock().nes.is_none());
    }

    /// A bare launch (empty label) titles the window plain `RustyNES`.
    #[test]
    fn window_title_with_and_without_a_rom() {
        assert_eq!(super::window_title(""), "RustyNES");
        assert_eq!(super::window_title("smb.nes"), "RustyNES - smb.nes");
    }

    /// The no-ROM present must stage a BLACK index frame for the Bisqwit
    /// filter, not leave the last game's index frame (or an empty slice, which
    /// `Gfx` skips, keeping the old texture) in place.
    #[test]
    fn a_blank_present_stages_a_black_index_frame() {
        use crate::gfx::{NES_H, NES_W};
        let n = (NES_W * NES_H) as usize;
        // Stale game frame in both halves, as after a ROM has run.
        let mut rgba = vec![0xAB; n * 4];
        let mut index = vec![0x21_u16; n];
        super::App::blank_present_staging(&mut rgba, &mut index, true);
        assert_eq!(rgba.len(), n * 4);
        assert!(rgba.iter().all(|&b| b == 0), "RGBA half is black");
        assert_eq!(index.len(), n, "a full frame, or Gfx skips the upload");
        assert!(
            index.iter().all(|&i| i == 0x0F),
            "index half is black ($0F)"
        );

        // `close_rom` cleared the index half to EMPTY; that must not survive
        // a blank present either.
        let mut empty: Vec<u16> = Vec::new();
        super::App::blank_present_staging(&mut rgba, &mut empty, true);
        assert_eq!(empty.len(), n);

        // Without an index consumer the index half is left alone (zero cost).
        let mut untouched: Vec<u16> = Vec::new();
        super::App::blank_present_staging(&mut rgba, &mut untouched, false);
        assert_eq!(untouched, [] as [u16; 0]);
    }

    /// The CLI / initial-ROM path must apply the same load-time header
    /// corrections as the File-menu path.
    ///
    /// Regression for a real asymmetry: `finish_start_nes` applied only the
    /// POST-construction corrections and handed `Nes::from_rom` the unrewritten
    /// image, so `rustynes <rom>` skipped every mapper / submapper / region fix
    /// that opening the same ROM from the menu applied. Seicross is the case
    /// that matters -- it needs submapper 4 to clear its protection loop.
    ///
    /// Until v3.0.1 the synthetic image never matched a DB row, so the test
    /// always took an early return that checked only "the helper is a no-op on
    /// an unknown CRC" and never reached the comparison below. The image now
    /// carries the real Seicross key: its last four hashed bytes are forged so
    /// the header-excluded CRC32 equals the vendored row's.
    #[test]
    fn the_startup_path_applies_the_same_header_overrides_as_the_menu_path() {
        /// Seicross (Japan) in the vendored table: mapper 185, submapper 4.
        const SEICROSS_CRC: u32 = 0x0F05_FF0A;
        const POLY: u32 = 0xEDB8_8320;
        /// The reflected CRC-32 register after `data`, without the final XOR.
        fn crc_reg(mut reg: u32, data: &[u8]) -> u32 {
            for &b in data {
                reg ^= u32::from(b);
                for _ in 0..8 {
                    reg = if reg & 1 != 0 {
                        (reg >> 1) ^ POLY
                    } else {
                        reg >> 1
                    };
                }
            }
            reg
        }
        /// Four bytes that, appended to `prefix`, give CRC-32 `target`. CRC is
        /// linear, so 4 bytes `w` take register `s` to `step32(s ^ w)`;
        /// running the 32 bit-steps backwards from the wanted register gives
        /// `s ^ w`. A reverse step is unambiguous because `POLY` has bit 31
        /// set: a set top bit means the low bit shifted out was 1.
        fn forge_tail(prefix: &[u8], target: u32) -> [u8; 4] {
            let mut reg = !target;
            for _ in 0..32 {
                reg = if reg & 0x8000_0000 != 0 {
                    ((reg ^ POLY) << 1) | 1
                } else {
                    reg << 1
                };
            }
            (reg ^ crc_reg(0xFFFF_FFFF, prefix)).to_le_bytes()
        }

        // Seicross: iNES 1.0, mapper 185, no submapper field of its own.
        // 32 KiB PRG + 8 KiB CHR so the header-excluded CRC is well defined.
        let mut rom = vec![0u8; 16 + 0x8000 + 0x2000];
        rom[0..4].copy_from_slice(b"NES\x1A");
        rom[4] = 2; // 32 KiB PRG
        rom[5] = 1; // 8 KiB CHR
        rom[6] = 0x90; // mapper low nibble 9
        rom[7] = 0xB0; // mapper high nibble B -> 185
        let end = rom.len();
        let tail = forge_tail(&rom[16..end - 4], SEICROSS_CRC);
        rom[end - 4..].copy_from_slice(&tail);

        let crc = crate::game_db::rom_crc32(&rom).expect("iNES header parses");
        assert_eq!(
            crc, SEICROSS_CRC,
            "premise: the forged image carries the key"
        );
        let entry = crate::game_db::load_time_entry(crc, &rom).expect("Seicross row is listed");

        let mut via_helper = rom.clone();
        apply_load_time_header_overrides(&mut via_helper, None);
        let mut via_direct = rom.clone();
        crate::game_db::apply_header_overrides(&mut via_direct, &entry);
        assert_ne!(
            via_helper, rom,
            "the startup helper must rewrite the header (submapper 4)"
        );
        assert_eq!(
            via_helper, via_direct,
            "the startup helper must produce the same header as the DB rewrite"
        );
    }

    /// The browser's load path must correct the header the same way the native
    /// one does.
    ///
    /// Regression for the third instance of one defect: a load path that does
    /// not go through the File-menu chokepoint skips the per-game database's
    /// header corrections. The CLI skipped them until v2.3.4; the coverage
    /// harness skipped them until v2.3.4; the **browser** skipped them until
    /// v2.3.7, because `apply_load_time_header_overrides` was `cfg`-gated off
    /// wasm on account of its SECOND stage reading a filesystem — taking the
    /// first stage, a compiled-in table that needs nothing, down with it.
    ///
    /// A browser never has a per-game `<rom>.json` overlay, so the database
    /// stage alone must equal the full native helper with no overlay present.
    #[test]
    fn the_browser_path_applies_the_same_header_corrections_as_the_native_one() {
        let rom = synth_ines_185();

        let mut via_browser = rom.clone();
        let crc_browser = super::apply_game_db_header_overrides(&mut via_browser);

        let mut via_native = rom.clone();
        apply_load_time_header_overrides(&mut via_native, None);

        assert_eq!(
            via_browser, via_native,
            "the browser stage diverged from the native helper on a ROM with no overlay"
        );
        assert_eq!(
            crc_browser,
            crate::game_db::rom_crc32(&rom),
            "the returned CRC must be the header-excluded key the lookup used, so a \
             caller stacking a second correction need not recompute it"
        );
    }

    /// Premise for the test above: the correction is observable at all.
    ///
    /// Without this, `the_browser_path_...` would pass just as happily if both
    /// sides were no-ops — which is precisely the state the browser was in.
    #[test]
    fn a_header_correction_is_observable_so_the_agreement_test_is_not_vacuous() {
        let rom = synth_ines_185();
        let crc = crate::game_db::rom_crc32(&rom).expect("iNES header parses");
        let entry = crate::game_db::GameDbEntry {
            crc,
            region: None,
            mapper: Some(4),
            submapper: Some(4),
            mirroring: None,
            title: String::new(),
        };
        let mut rewritten = rom.clone();
        assert!(
            crate::game_db::apply_header_overrides(&mut rewritten, &entry),
            "the DB rewrite reported no change"
        );
        assert_ne!(rewritten, rom, "the DB rewrite left the header untouched");
    }

    /// The text of one `fn` in this file's production half, up to the next
    /// `fn` at the same indentation. For the load-order shape tests below.
    fn production_fn_body(name: &str) -> String {
        const APP_SRC: &str = include_str!("app.rs");
        let production = APP_SRC
            .split_once("\n#[cfg(test)]\nmod tests {")
            .map_or(APP_SRC, |(before, _)| before);
        let start = production
            .find(&format!("    fn {name}("))
            .unwrap_or_else(|| panic!("`fn {name}` not found"));
        let rest = &production[start + 4..];
        let end = rest.find("\n    fn ").map_or(rest.len(), |i| i + 1);
        rest[..end].split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// `needle` occurs in `fn name`, before `later` (both whitespace-squashed).
    fn assert_before(name: &str, needle: &str, later: &str) {
        let body = production_fn_body(name);
        let squash = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
        let (needle, later) = (squash(needle), squash(later));
        let at = body
            .find(&needle)
            .unwrap_or_else(|| panic!("{name}: `{needle}` is gone"));
        let after = body
            .find(&later)
            .unwrap_or_else(|| panic!("{name}: `{later}` is gone"));
        assert!(at < after, "{name}: `{needle}` must come before `{later}`");
    }

    /// v3.7.0 (`T-HACK-BPS-RECORDER`) — every production site in this file
    /// that starts a movie recording or a `TAStudio` session asks
    /// `EmuCore::recording_refusal` first, so none records over live ROM
    /// edits. The sites are found, not listed: every `fn` whose body calls
    /// `start_recording_power_on` / `start_recording_branch` /
    /// `TasEditor::new_from_power_on` must contain the check before that call,
    /// and the four known ones must be among them (so a renamed entry point
    /// cannot drop out of the sweep). The refusal itself is tested in
    /// `emu::tests`.
    #[test]
    fn every_recording_entry_point_refuses_live_rom_edits() {
        const APP_SRC: &str = include_str!("app.rs");
        let production = APP_SRC
            .split_once("\n#[cfg(test)]\nmod tests {")
            .map_or(APP_SRC, |(before, _)| before);
        let starts = [
            "start_recording_power_on(",
            "start_recording_branch(",
            "TasEditor::new_from_power_on(",
        ];
        let mut sites = Vec::new();
        for chunk in production.split("\n    fn ").skip(1) {
            let name = chunk.split('(').next().unwrap_or_default().to_string();
            let Some(first) = starts.iter().filter_map(|s| chunk.find(s)).min() else {
                continue;
            };
            let check = chunk
                .find("recording_refusal()")
                .unwrap_or_else(|| panic!("{name} starts a recording without recording_refusal"));
            assert!(check < first, "{name}: recording_refusal must come first");
            sites.push(name);
        }
        for known in [
            "handle_movie_record_toggle",
            "handle_movie_branch",
            "ensure_tas_editor",
        ] {
            assert!(
                sites.iter().any(|s| s == known),
                "{known} left the sweep: {sites:?}"
            );
        }
        // The browser handlers (cfg wasm32) are in the same file.
        for known in [
            "handle_movie_record_toggle_wasm",
            "handle_movie_branch_wasm",
        ] {
            assert!(
                sites.iter().any(|s| s == known),
                "{known} left the sweep: {sites:?}"
            );
        }
    }

    /// v3.7.0 (#646 review) — every production site that starts movie
    /// playback or a netplay session asks `EmuCore::session_refusal` first:
    /// both run the console as it stands under the clean ROM's hash, so a
    /// live ROM edit would replay a movie against the wrong bytes or desync a
    /// peer. The rule itself is tested in `emu::tests`.
    #[test]
    fn every_playback_and_netplay_entry_point_refuses_live_rom_edits() {
        const APP_SRC: &str = include_str!("app.rs");
        let production = APP_SRC
            .split_once("\n#[cfg(test)]\nmod tests {")
            .map_or(APP_SRC, |(before, _)| before);
        let starts = [
            "movie.start_playback(",
            "BrowserNetplay::new(",
            "self.start_edge_spectate(",
            "self.netplay.start_host(",
            "self.netplay.start_join(",
            "self.netplay.start_spectate(",
        ];
        let mut sites = Vec::new();
        for chunk in production.split("\n    fn ").skip(1) {
            let name = chunk.split('(').next().unwrap_or_default().to_string();
            // `start_edge_spectate` is reached only through the guarded
            // `handle_netplay_request`; its own body starts the session.
            if name == "start_edge_spectate" {
                continue;
            }
            let Some(first) = starts.iter().filter_map(|s| chunk.find(s)).min() else {
                continue;
            };
            let check = chunk
                .find("session_refusal()")
                .unwrap_or_else(|| panic!("{name} starts a session without session_refusal"));
            assert!(check < first, "{name}: session_refusal must come first");
            sites.push(name);
        }
        for known in [
            "handle_movie_play_toggle",
            "handle_movie_import",
            "start_movie_from_bytes",
            "handle_lobby_request",
            "handle_netplay_request",
        ] {
            assert!(
                sites.iter().any(|s| s == known),
                "{known} left the sweep: {sites:?}"
            );
        }
    }

    /// v3.8.0 — every netplay session begins with `claim_for_netplay`, and no
    /// answer about the save is thrown away. `App` needs a window, so this reads
    /// the source; what the claim does is tested in `emu_thread`.
    #[test]
    fn every_session_asks_about_the_save_and_minds_the_answer() {
        const APP_SRC: &str = include_str!("app.rs");
        let production = APP_SRC
            .split_once("\n#[cfg(test)]\nmod tests {")
            .map_or(APP_SRC, |(before, _)| before);
        for start in [
            "self.netplay.start_host(",
            "self.netplay.start_join(",
            "self.netplay.start_spectate(",
            "self.netplay.start_edge_spectate(",
        ] {
            assert_eq!(production.matches(start).count(), 1, "{start}");
            let before = &production[..production.find(start).expect("there")];
            let claim = before.rfind("self.claim_for_netplay()").expect("claimed");
            let between = &before[claim..];
            assert!(
                !between.contains("NetplayRequest::") && !between.contains("\n    fn "),
                "{start} has a claim of its own"
            );
        }
        // The browser stores a save in its own time, so its tick waits for that
        // (`SaveWait`), or gives up, rather than write it here.
        for (tick, saved, let_go) in [
            (
                "produce_one_frame_netplay",
                "if !emu.flush_battery_now() {",
                "if let Some(before) = self.netplay.take_before_session() {",
            ),
            (
                "produce_one_frame_browser_netplay",
                "SaveGate::GiveUp => {",
                "emu.release_battery_for_session(",
            ),
        ] {
            let body = production.split(&format!("fn {tick}(")).nth(1).expect(tick);
            let body = body.split("\n    fn ").next().expect(tick);
            let at = |what: &str| body.find(what).unwrap_or_else(|| panic!("{tick}: {what}"));
            assert!(at(saved) < at(".tick(nes, local)"), "{tick}");
            let refused = &body[at(saved)..at(".tick(nes, local)")];
            assert!(
                refused.contains("return;"),
                "{tick} goes on without the save"
            );
            assert!(at(".tick(nes, local)") < at(let_go));
        }
        for (file, src) in [("app.rs", production), ("emu.rs", include_str!("emu.rs"))] {
            for line in src
                .lines()
                .filter(|l| l.trim_start().starts_with("let _ ="))
            {
                assert!(
                    !line.contains("start_sandboxed_session")
                        && !line.contains("flush_battery")
                        && !line.contains("web_save_is_stored"),
                    "{file}: {line}"
                );
            }
        }
    }

    /// v3.4.0 (`T-RA-HARDCORE`) — every start site of a feature RA hardcore
    /// forbids asks the one rule (`session_policy::hardcore`) before it does
    /// anything. `App` needs a window and the emulation thread, so this pins
    /// the shape, as the cabinet and per-game tests below do; the behaviour
    /// of the rule and of the frame-level enforcement is tested where it
    /// lives (`session_policy::hardcore`, `emu::tests::hardcore_*`).
    #[test]
    fn every_hardcore_start_site_asks_the_one_rule() {
        let refuse = production_fn_body("refuse_hardcore");
        assert!(
            refuse.contains(
                "crate::session_policy::hardcore::refuses(feature, self.ra_hardcore_blocks())"
            ),
            "refuse_hardcore no longer reads the live hardcore flag: {refuse}"
        );
        for (site, feature, before) in [
            (
                "request_frame_advance",
                "FrameAdvance",
                "self.latch_input();",
            ),
            ("set_speed", "Slowdown", "self.speed = speed;"),
            (
                "handle_movie_play_toggle",
                "MoviePlayback",
                "crate::dialogs::FileDialog::new()",
            ),
            (
                "handle_movie_import",
                "MoviePlayback",
                "crate::dialogs::FileDialog::new()",
            ),
            (
                "load_script_from_path",
                "Scripting",
                "rustynes_script::ScriptEngine::new()",
            ),
        ] {
            assert_before(
                site,
                &format!("self.refuse_hardcore(HardcoreFeature::{feature})"),
                before,
            );
        }
        // A slowdown is refused; a fast-forward factor is not asked about.
        assert_before(
            "set_speed",
            "if speed < 1.0 && self.refuse_hardcore(HardcoreFeature::Slowdown) { return; }",
            "self.speed = speed;",
        );
        // A script already running when hardcore takes effect is stopped
        // before its next callback.
        assert_before(
            "pump_scripts",
            "if self.stop_script_for_hardcore() { return; }",
            "self.refresh_tas_snapshot();",
        );
        // v3.8.2 — and a TAStudio callback sees the editor the event is about.
        assert_before(
            "pump_scripts",
            "self.apply_tas_commands(&tas_cmds);",
            "self.refresh_tas_snapshot(); self.fire_tas_events();",
        );
        // A recording started in hardcore captures no Game Genie code: the
        // codes a Reset or Power Cycle re-applied are removed first.
        for (site, start) in [
            (
                "handle_movie_record_toggle",
                "emu.movie.start_recording_power_on(nes, true);",
            ),
            (
                "handle_movie_branch",
                "emu.movie.start_recording_branch(nes, true);",
            ),
        ] {
            assert_before(site, "nes.clear_genie_codes();", start);
            assert!(
                production_fn_body(site).contains("HardcoreFeature::Cheats"),
                "{site}: the recording's codes are no longer gated on hardcore"
            );
        }
        assert_before(
            "stop_script_for_hardcore",
            "crate::session_policy::hardcore::refuses( HardcoreFeature::Scripting, self.ra_hardcore_blocks(), )",
            "self.handle_script_action(crate::debugger::ScriptAction::Stop);",
        );
    }

    /// v3.4.0 — RA: switching casual -> hardcore mid-session "must result in a
    /// full reset of the game" (an automatic rejection otherwise). The panel's
    /// request goes through `set_ra_hardcore`, which refuses while a movie or
    /// netplay owns the timeline; `start_ra_hardcore_if_due` then switches and
    /// power-cycles a running game (`do_power_cycle` ends in `reset_ra`, i.e.
    /// `rc_client_reset`).
    #[test]
    fn switching_hardcore_on_power_cycles_a_running_game() {
        assert!(
            production_fn_body("handle_cheevos_request")
                .contains("CheevosRequest::SetHardcore(on) => self.set_ra_hardcore(on)"),
            "the panel's hardcore toggle bypasses set_ra_hardcore"
        );
        // The behaviour is in `hardcore_tests`. What needs a window is pinned
        // here: `TAStudio` blocks the reset too, the windows are shown the session
        // after it settled, and both of the player's Power Cycles ask.
        for (name, needle, later) in [
            (
                "start_ra_hardcore_if_due",
                "self.ra_hardcore_must_wait()",
                "self.arm_ra_hardcore()",
            ),
            (
                "start_ra_hardcore_if_due",
                "self.arm_ra_hardcore()",
                "self.do_power_cycle();",
            ),
            ("poll_ra", "self.settle_ra();", "self.show_ra_status();"),
            (
                "apply_produce_fx",
                "self.settle_ra();",
                "self.show_ra_status();",
            ),
        ] {
            assert_before(name, needle, later);
        }
        for (name, needle) in [
            ("do_power_cycle", "self.reset_ra();"),
            (
                "ra_hardcore_must_wait",
                "is_some_and(crate::debugger::DebuggerOverlay::tas_active)",
            ),
            (
                "settle_ra",
                "self.genie_codes_due = true; } self.give_back_genie_codes();",
            ),
            (
                "genie_codes_must_wait",
                "is_some_and(crate::debugger::DebuggerOverlay::tas_active)",
            ),
            (
                "give_back_genie_codes",
                "is_some_and(crate::debugger::DebuggerOverlay::genie_codes_wait)",
            ),
            ("pace_frames", "{ self.give_back_genie_codes();"),
            (
                "give_back_genie_codes",
                "debugger.reapply_genie_codes(nes);",
            ),
            (
                "pace_frames",
                "if no_rom { #[cfg(all(not(target_arch = \"wasm32\"), feature = \"retroachievements\"))] self.poll_ra_login();",
            ),
            (
                "pace_frames",
                "if self.ui.paused && !self.netplay.is_active() { #[cfg(feature = \"retroachievements\")] self.poll_ra_login();",
            ),
        ] {
            assert!(
                production_fn_body(name).contains(needle),
                "{name}: `{needle}` is gone"
            );
        }
        let app_src: &str = include_str!("app.rs");
        let production = app_src
            .split_once("\n#[cfg(test)]\nmod tests {")
            .map_or(app_src, |(before, _)| before);
        assert_eq!(
            production.matches("start_hardcore").count(),
            2,
            "hardcore is started outside sign_in and arm_ra_hardcore"
        );
        let flat = production.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            flat.contains(
                "debugger.set_timeline_owned(netplay_active || movie_recording || movie_playing);"
            ),
            "the Cheats window is not told who has the console"
        );
        // The two Power Cycles of the player, menu and key.
        assert_eq!(
            production.matches("self.power_cycle_by_player()").count(),
            2,
            "a Power Cycle does not start a hardcore that waited"
        );
    }

    /// v2.9.8 — every ROM load path installs a Vs. `DualSystem` image as the
    /// two-console cabinet, through the one cabinet decision.
    ///
    /// Until v2.9.8 only `load_rom_from_path` (the menu, drag-and-drop and
    /// Recent ROMs, which all call it) and the browser's `install_nes_wasm`
    /// built the cabinet; a ROM given on the command line (`App::new` ->
    /// `start_nes` -> `finish_start_nes`) was installed as a single console,
    /// which runs the main CPU alone and never gets past the boot handshake.
    ///
    /// A source-shape test, like the one below and for the same reason: these
    /// functions need an event loop, a window and the emulation thread, and
    /// the cabinet decision itself (`build_dual_cabinet`) needs `&App`, which
    /// no unit test can construct. What can be pinned is that every load path
    /// asks the one decision and installs a cabinet when it gets one, and that
    /// nothing else asks `build_dual_cabinet` directly (so no path skips the
    /// FDS / NSF exclusion `cabinet_for_image` applies).
    #[test]
    fn every_load_path_installs_a_dual_system_cabinet() {
        // v3.5.0: the menu load's body is `load_rom_at` (`load_rom_from_path`
        // now forwards to it with bundle slot 0).
        for name in ["load_rom_at", "finish_start_nes", "install_nes_wasm"] {
            let body = production_fn_body(name);
            let decided = body
                .find("self.cabinet_for_image(")
                .unwrap_or_else(|| panic!("{name}: does not ask `cabinet_for_image`"));
            let installed = body
                .find(".set_dual(")
                .unwrap_or_else(|| panic!("{name}: never installs a cabinet"));
            assert!(decided < installed, "{name}: decide, then install");
        }
        // Every other caller of the CLI / menu / drag-and-drop / Recent paths
        // goes through one of the three above.
        for (caller, via) in [
            ("open_rom_dialog", "self.load_rom_from_path(&path)"),
            ("start_nes", "self.finish_start_nes("),
        ] {
            assert!(
                production_fn_body(caller).contains(via),
                "{caller}: no longer routes through `{via}`"
            );
        }
        let app_src: &str = include_str!("app.rs");
        let production = app_src
            .split_once("\n#[cfg(test)]\nmod tests {")
            .map_or(app_src, |(before, _)| before);
        assert_eq!(
            production.matches("self.build_dual_cabinet(").count(),
            1,
            "`build_dual_cabinet` is called from `cabinet_for_image` only"
        );
        assert!(
            production_fn_body("cabinet_for_image").contains("self.build_dual_cabinet("),
            "`cabinet_for_image` builds the cabinet"
        );
    }

    /// v2.9.8 — the desktop's Power Cycle cycles a Vs. `DualSystem` cabinet
    /// too, through the same configuration path as a single console.
    ///
    /// Until v2.9.8 `do_power_cycle` touched only `emu.nes`, which is `None`
    /// while a cabinet is installed (`EmuCore::set_dual` clears it), so F3 and
    /// Emulation > Power Cycle did nothing to a cabinet. The cabinet must be
    /// cycled as a whole (`VsDualSystem::power_cycle`, which re-wires the pair;
    /// the core test `a_cabinet_power_cycle_is_a_fresh_cabinet` pins that),
    /// then each console configured like a single one, a running movie's
    /// options last. A source-shape test for the same reason as the load-path
    /// tests: `do_power_cycle` needs `&mut App`.
    #[test]
    fn the_power_cycle_cycles_and_configures_a_dual_system_cabinet() {
        let body = production_fn_body("do_power_cycle");
        let cycled = body
            .find("dual.power_cycle();")
            .expect("do_power_cycle: a cabinet is not power-cycled");
        let rest = &body[cycled..];
        let configured = rest
            .find("configure_console_with_palette(&self.config, palette, console)")
            .expect("do_power_cycle: the cabinet's consoles are not configured");
        let movie = rest
            .find("emu.movie.held_options()")
            .expect("do_power_cycle: a movie's options are not re-applied to the cabinet");
        assert!(configured < movie, "the movie's options must come last");
        assert!(
            !body.contains(".main_mut().power_cycle()")
                && !body.contains(".sub_mut().power_cycle()"),
            "cycling the consoles one by one drops the cabinet wiring"
        );
    }

    /// v2.9.8 (task B) — every power-on setting reaches the console BEFORE the
    /// console is installed in the shared `EmuCore`, on both load paths.
    ///
    /// The race this pins: the emulation thread produces a frame whenever it
    /// can take the emu lock while `has_rom` is set. On a ROM-to-ROM menu load
    /// `has_rom` is still set from the previous game, so the thread may run
    /// the NEW console the moment the install lock is released -- and the
    /// power-on settings used to be pushed after that, one lock at a time,
    /// with an HD-pack load between the install and most of them. A frame
    /// produced in that window ran without them, and the late
    /// `set_power_on_ram` then rewrote work RAM under a running game.
    ///
    /// A source-shape test: the race needs a live window and the emulation
    /// thread, which a unit test cannot drive deterministically. What makes the
    /// window harmless is an ORDER -- configure, then install -- and the order
    /// is what this asserts, along with the absence of the old post-install
    /// pushes (which would reintroduce mid-game rewrites if restored).
    #[test]
    fn every_load_path_configures_the_console_before_installing_it() {
        for (name, install) in [
            // v3.5.0: `load_rom_from_path` forwards to `load_rom_at`.
            ("load_rom_at", "emu.set_nes(nes)"),
            ("finish_start_nes", "guard.set_nes(nes)"),
        ] {
            let body = production_fn_body(name);
            let configure = body
                .find("configure_console(&self.config, &mut nes)")
                .unwrap_or_else(|| panic!("{name}: no `configure_console` call"));
            let installed = body
                .find(install)
                .unwrap_or_else(|| panic!("{name}: no `{install}`"));
            assert!(
                configure < installed,
                "{name}: the console must be configured before it is installed"
            );
            for late in [
                "self.apply_ppu_hardware_config()",
                "self.apply_console_model()",
                "self.apply_oam_decay()",
                "self.apply_apu_filter_model()",
                "self.apply_epsm_louder()",
                "self.apply_apu_channel_mask()",
                "self.apply_apu_channel_gain()",
                "self.apply_active_palette()",
                "self.apply_overclock()",
                "self.sync_expansion_device()",
            ] {
                assert!(
                    !body.contains(late),
                    "{name}: `{late}` pushes a setting after the install again"
                );
            }
        }
        // And the Power Cycle re-applies the whole configuration under its own
        // lock, straight after the cycle.
        let cycle = production_fn_body("do_power_cycle");
        let cycled = cycle
            .find("power_cycle_console(netplay);")
            .expect("the cycle");
        let configured = cycle
            .find("configure_console_with_palette(&self.config, palette, nes)")
            .expect("do_power_cycle: no `configure_console` call");
        assert!(cycled < configured, "configure after the cycle, not before");
        // The palette (which may read a `.pal` file) is resolved before the
        // emu lock is taken, never under it.
        let resolved = cycle
            .find("palette_for_config(&self.config)")
            .expect("do_power_cycle: the palette is not resolved up front");
        let locked = cycle.find("self.emu.lock()").expect("the lock");
        assert!(
            resolved < locked,
            "the `.pal` read must happen before the lock"
        );
        assert_eq!(
            cycle.matches("palette_for_config").count(),
            1,
            "do_power_cycle reads the palette more than once"
        );
        // A running movie's options are applied after the player's, so the
        // movie still wins across a power cycle.
        let movie = cycle
            .find("emu.movie.held_options()")
            .expect("do_power_cycle: a running movie's options are not re-applied");
        assert!(configured < movie, "the movie's options must come last");
    }

    /// v2.9.8 (task B) — across a Power Cycle a running movie's options win
    /// over the player's configuration, power-on fills included: the order
    /// `do_power_cycle` uses (player config, then `HardwareOptions::apply`)
    /// leaves the console on the movie's fill and console model, and work
    /// RAM holds the movie's pattern, not the player's.
    #[test]
    fn a_movies_options_win_over_the_player_config_across_a_power_cycle() {
        use rustynes_core::{ConsoleModel, HardwareOptions, PowerOnRam};
        let rom = include_bytes!("../../../tests/roms/nestest/nestest.nes");
        let player = crate::config::Config::default();
        // `HardwareOptions` is `#[non_exhaustive]` (v3.0.0): start from the
        // stock NES and set the fields that differ.
        let mut movie = HardwareOptions::default();
        movie.console_model = ConsoleModel::Famicom;
        movie.power_on_ram = PowerOnRam::Seeded(0x5EED);
        let mut nes = Nes::from_rom(rom).expect("nestest loads");
        movie.apply(&mut nes).expect("applies");
        nes.power_cycle();
        super::configure_console(&player, &mut nes);
        assert_eq!(
            nes.power_on_ram(),
            PowerOnRam::Zeroed,
            "premise: the player's config alone overrides the movie's fill"
        );
        movie.apply(&mut nes).expect("applies");
        assert_eq!(nes.power_on_ram(), PowerOnRam::Seeded(0x5EED));
        assert_eq!(nes.console_model(), ConsoleModel::Famicom);
        let mut fresh = Nes::from_rom(rom).expect("nestest loads");
        fresh.set_power_on_ram(PowerOnRam::Seeded(0x5EED));
        assert_eq!(
            (0..0x800u16)
                .map(|a| nes.cpu_bus_peek(a))
                .collect::<Vec<_>>(),
            (0..0x800u16)
                .map(|a| fresh.cpu_bus_peek(a))
                .collect::<Vec<_>>(),
            "work RAM holds the movie's power-on pattern"
        );
    }

    /// v2.9.8 (task B) — what a Power Cycle drops, `configure_console` puts
    /// back. Since v2.9.8 the core keeps the PPU and APU settings across the
    /// rebuild itself (`Nes::power_cycle`), so the only thing the cycle still
    /// drops here is the expansion device, which it unplugs (and which the
    /// per-frame input latch also re-attaches). Before v2.9.8 the OAM-decay
    /// model, the fast dot path selector, the filter model and the palette were
    /// lost too, and the desktop re-pushed only the channel mask and gain.
    #[test]
    fn configure_console_restores_what_a_power_cycle_drops() {
        let rom = include_bytes!("../../../tests/roms/nestest/nestest.nes");
        let mut config = crate::config::Config::default();
        config.emulation.oam_decay = true;
        config.emulation.fast_dotloop = !config.emulation.fast_dotloop;
        config.audio.channel_mask = 0x15;
        config.input.expansion_device = crate::config::ExpansionDevice::Zapper;

        let mut nes = Nes::from_rom(rom).expect("nestest loads");
        super::configure_console(&config, &mut nes);
        let configured = |nes: &Nes| {
            (
                nes.oam_decay_enabled(),
                nes.fast_dotloop(),
                nes.apu_channel_mask(),
                nes.expansion_device(1).is_some(),
            )
        };
        let wanted = (true, config.emulation.fast_dotloop, 0x15, true);
        assert_eq!(configured(&nes), wanted, "a load configures the console");

        nes.power_cycle();
        assert_eq!(
            configured(&nes),
            (true, config.emulation.fast_dotloop, 0x15, false),
            "the core keeps the chip settings; only the device is unplugged"
        );
        super::configure_console(&config, &mut nes);
        assert_eq!(configured(&nes), wanted, "re-applied after the cycle");
    }

    /// v2.9.8 (task B) — at the default configuration `configure_console`
    /// changes nothing a game can see: a configured and an unconfigured
    /// console are byte-identical after a few frames. (Straight after
    /// construction they differ only in the open-bus latch, which
    /// `set_power_on_ram` resets and the first opcode fetch overwrites.)
    #[test]
    fn configure_console_at_defaults_is_byte_identical() {
        let rom = include_bytes!("../../../tests/roms/nestest/nestest.nes");
        let mut plain = Nes::from_rom(rom).expect("nestest loads");
        let mut configured = Nes::from_rom(rom).expect("nestest loads");
        super::configure_console(&crate::config::Config::default(), &mut configured);
        for _ in 0..3 {
            plain.run_frame();
            configured.run_frame();
        }
        assert_eq!(plain.framebuffer(), configured.framebuffer());
        assert_eq!(plain.snapshot(), configured.snapshot());
    }

    /// Every wasm ROM entry point must call the correction.
    ///
    /// A source-text assertion on purpose, in the style of
    /// `snapshot_schema_audit.rs`: the two call sites live in `cfg`-gated wasm
    /// code that a native test binary cannot execute or even link, so behaviour
    /// cannot reach them. What CAN be checked is that the call is present — and
    /// the bug being pinned was exactly an absent call, not a wrong one.
    ///
    /// If a third wasm ROM entry point is added, add it here.
    #[test]
    fn every_wasm_rom_entry_point_corrects_the_header() {
        const APP_SRC: &str = include_str!("app.rs");
        const CANVAS_SRC: &str = include_str!("wasm.rs");

        // Whitespace-collapsed before matching, so a rustfmt line-wrap cannot
        // turn a still-present call into a phantom regression. Matching the
        // ARGUMENT too, not just the function name, is deliberate: the name
        // appears in doc comments on both files, so a name-only assertion would
        // stay green with every call site deleted.
        let squash = |src: &str| src.split_whitespace().collect::<Vec<_>>().join(" ");

        // CUT THE TEST MODULE OFF FIRST. This test lives in `app.rs`, so
        // `include_str!("app.rs")` includes the text of this function -- and
        // this function contains the very string literal it searches for. The
        // `APP_SRC` assertion was therefore VACUOUS: permanently true, whether
        // or not the real call site existed. It survived a mutation check
        // because the check deleted the `wasm.rs` call, exercising only the
        // other half. Caught in review.
        //
        // A file that reads itself has to exclude the part doing the reading.
        let app_production = APP_SRC
            .split_once("\n#[cfg(test)]")
            .map_or(APP_SRC, |(before, _)| before);
        assert!(
            !squash(app_production).contains("fn every_wasm_rom_entry_point_corrects_the_header"),
            "the test-module split failed, so this assertion is searching its own source again"
        );
        assert!(
            squash(app_production).contains("apply_game_db_header_overrides(&mut self.rom_bytes)"),
            "the `wasm-winit` demo's AppEvent::RomLoaded arm no longer corrects the header"
        );
        assert!(
            squash(CANVAS_SRC).contains("apply_game_db_header_overrides(&mut bytes)"),
            "the `wasm-canvas` embed's ROM loader no longer corrects the header"
        );
        // v2.9.8 — and stage two: the embed builds its console itself (not
        // through `finish_start_nes`), so it must apply the mirroring
        // correction itself. It did not until v2.9.8.
        assert!(
            squash(CANVAS_SRC).contains("crate::game_db::correct_console(&mut nes, crc)"),
            "the `wasm-canvas` embed's ROM loader no longer corrects the console"
        );
    }

    /// v3.8.0 — a browser session never stores its save RAM over the player's:
    /// netplay, a movie recording and a movie playback each clear or replace
    /// that RAM, so each writes the save first and lets the record go, and a
    /// netplay session ends before another console is installed. The sites are
    /// `cfg(target_arch = "wasm32")`, so this reads the source, like the test
    /// below; what the two steps do to the record is tested natively in
    /// `emu::tests::a_browser_session_leaves_the_players_record_alone`.
    #[test]
    fn every_browser_session_lets_go_of_the_save_record() {
        let app = include_str!("app.rs");
        let app = app
            .split_once("\n#[cfg(test)]\nmod tests {")
            .map_or(app, |(before, _)| before);
        let body = |name: &str| {
            let after = app.split(&format!("fn {name}(")).nth(1).expect(name);
            after.split("\n    fn ").next().expect(name)
        };
        let ordered = |name: &str, steps: &[&str]| {
            let body = body(name);
            let mut from = 0;
            for step in steps {
                let at = body[from..]
                    .find(step)
                    .unwrap_or_else(|| panic!("{name}: `{step}` is missing or out of order"));
                from += at + step.len();
            }
        };
        ordered(
            "produce_one_frame_browser_netplay",
            &[
                "let stored = emu.web_save_is_stored()",
                "netplay_save_wait.tick(stored, ",
                "driver.tick(nes, local)",
                "if driver.has_cleared_ram() && !had_cleared_ram {",
                "emu.release_battery_for_session(",
                "self.netplay_holds_save |= ",
            ],
        );
        ordered(
            "handle_movie_record_toggle_wasm",
            &["emu.start_sandboxed_session(", "start_recording_power_on("],
        );
        ordered(
            "start_movie_from_bytes",
            &["emu.start_sandboxed_session(", "start_playback("],
        );
        ordered(
            "install_nes_wasm",
            &[
                "self.leave_browser_netplay()",
                "take(&mut self.netplay_holds_save)",
                "emu.set_nes(nes)",
                "your own save is back",
                "spawn_web_battery_restore(",
            ],
        );
        ordered(
            "do_power_cycle",
            &[
                "emu.web_power_cycle_console(netplay)",
                "spawn_web_battery_restore(",
            ],
        );
        // Said when the record is bound, and not before.
        ordered(
            "spawn_web_battery_restore",
            &[
                "let load = emu.lock().web_battery.load()",
                "battery_place(Home::Game(sha))",
                "spawn_local(",
                "web_battery.load() != load {",
                "return;",
                "restore_web_battery(sha, records)",
                "if accepted",
                "begin_session(home, session)",
                "web_battery.is_armed_for(Home::Game(sha))",
                "push_state_notice(",
            ],
        );
        ordered(
            "handle_lobby_request",
            &[
                "self.leave_browser_netplay()",
                "if self.netplay_holds_save {",
                "AppEvent::RomLoaded(",
                "emu.movie.is_playing() || emu.movie.is_recording()",
                "self.leave_browser_netplay()",
                "self.browser_netplay = Some(driver)",
            ],
        );
        // Set by a session, cleared where a console comes or goes, and nowhere else.
        assert_eq!(app.matches("self.netplay_holds_save = false").count(), 1);
        assert!(body("close_rom").contains("self.netplay_holds_save = false"));
        assert_eq!(app.matches("&mut self.netplay_holds_save").count(), 1);
    }

    /// The browser Netplay lobby is reached from the MENU, and a ROM load
    /// never opens it.
    ///
    /// A source-shape gate, for the same reason as the test above: both
    /// properties live behind `#[cfg(target_arch = "wasm32")]`, so a native
    /// `cargo test` cannot execute either one, and the wasm target has no test
    /// harness here. The shape is what is available to assert, so it is
    /// asserted precisely rather than approximately.
    ///
    /// The defect being pinned: loading a ROM force-opened the lobby on every
    /// browser session, so the pane appeared unbidden the moment a game
    /// started. It was also the ONLY route to the lobby, because the Netplay
    /// menu item was `cfg(not(wasm32))` -- which is why removing the auto-open
    /// alone would have made the feature unreachable instead of unobtrusive.
    /// Both halves therefore have to hold together, and this test fails if
    /// either one is undone.
    #[test]
    fn the_browser_netplay_lobby_is_menu_reachable_and_never_auto_opens() {
        const APP_SRC: &str = include_str!("app.rs");
        const SHELL_SRC: &str = include_str!("ui_shell.rs");

        // Whitespace-collapsed before matching, so a rustfmt line-wrap cannot
        // turn a still-present construct into a phantom regression.
        let squash = |src: &str| src.split_whitespace().collect::<Vec<_>>().join(" ");
        // A file that reads itself has to exclude the part doing the reading:
        // every literal this test searches for also appears in this function.
        // Without the cut, the assertions would be permanently true. (The
        // test above records the review in which exactly that was found.)
        let production = |src: &str| {
            src.split_once("\n#[cfg(test)]")
                .map_or(src, |(before, _)| before)
                .to_owned()
        };
        let app = squash(&production(APP_SRC));
        let shell = squash(&production(SHELL_SRC));
        assert!(
            !app.contains("fn the_browser_netplay_lobby_is_menu_reachable_and_never_auto_opens"),
            "the test-module split failed, so these assertions are searching their own source"
        );

        // (1) EXACTLY ONE site opens the lobby. Two means something reopened
        // the auto-open path; zero means the lobby became unreachable again.
        // The count is what makes this fail in BOTH directions -- a mere
        // `contains` would stay green if the ROM-load force-open came back
        // alongside the menu route, which is the pre-fix state plus a menu.
        assert_eq!(
            app.matches("self.wasm_lobby.open = true").count(),
            1,
            "expected exactly one site opening the browser lobby (the menu route)"
        );

        // (2) ...and that site is the menu route, not a ROM-load side effect.
        assert!(
            app.contains(
                "if panel == crate::debugger::ToolPanel::Netplay { self.wasm_lobby.open = true;"
            ),
            "the wasm `OpenPanel(Netplay)` route no longer opens the browser lobby"
        );

        // (3) The menu offers the entry at all, and gates it on a loaded ROM.
        // Matched as a WINDOW around the label rather than as one long literal:
        // the enable predicate, the label and the emitted action sit on
        // separate lines that rustfmt is free to re-wrap, and pinning the exact
        // joined spelling would fail on a reflow that changed nothing.
        // v2.9.7: the label is the i18n key, not a literal; its English text
        // is pinned here so the search below still names the same menu entry.
        assert_eq!(
            crate::i18n::tr_in(
                crate::i18n::Locale::English,
                crate::i18n::Key::ShellNetplayBrowserItem
            ),
            "Netplay (browser)..."
        );
        let label = "crate::t!(ShellNetplayBrowserItem)";
        let at = shell
            .find(label)
            .expect("the wasm Netplay menu entry is gone -- the browser lobby is unreachable");
        let before: String = shell[..at].chars().rev().take(200).collect::<String>();
        let after: String = shell[at..].chars().take(200).collect();
        assert!(
            before.contains(&"rom_interactive".chars().rev().collect::<String>()),
            "the wasm Netplay entry is no longer gated on a loaded ROM"
        );
        assert!(
            after.contains("MenuAction::OpenPanel(ToolPanel::Netplay)"),
            "the wasm Netplay entry no longer emits the panel-open action"
        );
    }

    /// v2.9.7 — every site where netplay advances the core puts it back on
    /// stock timing first, so a locally configured overclock can never make one
    /// peer's frame longer than another's. `App` cannot be built in a unit test,
    /// so this pins the source instead: every `tick(nes, ...)` call in
    /// production code (native `self.netplay.tick`, wasm `driver.tick`) is
    /// immediately preceded by `force_stock_timing(nes)`, and a new drive site
    /// without it fails the count.
    #[test]
    fn every_netplay_tick_is_preceded_by_stock_timing() {
        const APP_SRC: &str = include_str!("app.rs");
        let squash = |src: &str| src.split_whitespace().collect::<Vec<_>>().join(" ");
        let production = |src: &str| {
            src.split_once("\n#[cfg(test)]")
                .map_or(src, |(before, _)| before)
                .to_owned()
        };
        let app = squash(&production(APP_SRC));
        assert!(
            !app.contains("fn every_netplay_tick_is_preceded_by_stock_timing"),
            "the test-module split failed, so this test is searching its own source"
        );
        let ticks = app.matches("tick(nes, ").count();
        let guarded = app
            .matches("crate::emu::force_stock_timing(nes); let tick = self.netplay.tick(nes, ")
            .count()
            + app
                .matches("crate::emu::force_stock_timing(nes); let ran = driver.tick(nes, ")
                .count();
        assert_eq!(
            ticks, 2,
            "expected the native and the wasm netplay drive sites"
        );
        assert_eq!(
            guarded, ticks,
            "a netplay drive site runs without stock timing"
        );
    }

    /// Seicross (Japan): iNES 1.0, mapper 185, no submapper field of its own.
    /// 32 KiB PRG + 8 KiB CHR so the header-excluded CRC is well defined.
    fn synth_ines_185() -> Vec<u8> {
        let mut rom = vec![0u8; 16 + 0x8000 + 0x2000];
        rom[0..4].copy_from_slice(b"NES\x1A");
        rom[4] = 2; // 32 KiB PRG
        rom[5] = 1; // 8 KiB CHR
        rom[6] = 0x90; // mapper low nibble 9
        rom[7] = 0xB0; // mapper high nibble B -> 185
        rom
    }
    use super::{
        extract_rom_from_zip, is_fds_image, is_nsf_image, load_and_preprocess_rom,
        nsf_header_strings, resolve_vs_dip,
    };
    use crate::config::VsConfig;
    use rustynes_core::VsDbEntry;
    use rustynes_core::rustynes_mappers::VsPpuType;

    /// Build a minimal classic `NESM` file with known title/artist/copyright
    /// fields for the header-string display test.
    fn synth_nesm(title: &[u8], artist: &[u8], copyright: &[u8]) -> Vec<u8> {
        let mut f = vec![0u8; 0x80];
        f[0..5].copy_from_slice(b"NESM\x1A");
        f[0x05] = 0x01; // version
        f[0x06] = 1; // total songs
        f[0x07] = 1; // starting song
        f[0x08..0x0A].copy_from_slice(&0x8000u16.to_le_bytes()); // load
        f[0x0A..0x0C].copy_from_slice(&0x8000u16.to_le_bytes()); // init
        f[0x0C..0x0E].copy_from_slice(&0x8003u16.to_le_bytes()); // play
        f[0x0E..0x0E + title.len()].copy_from_slice(title);
        f[0x2E..0x2E + artist.len()].copy_from_slice(artist);
        f[0x4E..0x4E + copyright.len()].copy_from_slice(copyright);
        f.extend_from_slice(&[0x60, 0xEA, 0xEA, 0x60]); // trivial program image
        f
    }

    /// v3.8.3 (review on #859): a session can start with a music file, from the command
    /// line or out of an archive. Only the menu's loader knew one.
    #[test]
    fn a_session_starts_with_a_music_file() {
        for file in [
            synth_nesm(b"Tune", b"Someone", b"2026"),
            synth_nsfe("Tune", "Someone", "2026"),
        ] {
            assert!(super::console_to_start(&file, 44_100).is_ok());
        }
        let rom = crate::web_battery::tests::rom(false);
        assert!(super::console_to_start(&rom, 44_100).is_ok());
        assert!(super::console_to_start(b"no console's", 44_100).is_err());
    }

    /// Build a minimal extended `NSFE` file whose title/artist/copyright live in
    /// the `auth` chunk — deliberately NOT at the classic `$0E`/`$2E`/`$4E`
    /// offsets, so a fixed-offset reader would surface chunk garbage.
    fn synth_nsfe(title: &str, artist: &str, copyright: &str) -> Vec<u8> {
        let mut f = Vec::new();
        f.extend_from_slice(b"NSFE");
        let mut chunk = |tag: &[u8; 4], body: &[u8]| {
            f.extend_from_slice(&u32::try_from(body.len()).unwrap().to_le_bytes());
            f.extend_from_slice(tag);
            f.extend_from_slice(body);
        };
        chunk(
            b"INFO",
            &[0x00, 0x80, 0x00, 0x80, 0x03, 0x80, 0, 0x00, 1, 1],
        );
        chunk(b"DATA", &[0x60, 0xEA, 0xEA, 0x60]);
        let auth = format!("{title}\0{artist}\0{copyright}\0Ripper");
        chunk(b"auth", auth.as_bytes());
        chunk(b"NEND", &[]);
        f
    }

    #[test]
    fn nsf_header_strings_reads_classic_nesm_fields() {
        let f = synth_nesm(b"Song A", b"Composer B", b"(c) 2026 C");
        assert!(is_nsf_image(&f));
        let (title, artist, copyright) = nsf_header_strings(&f);
        assert_eq!(title, "Song A");
        assert_eq!(artist, "Composer B");
        assert_eq!(copyright, "(c) 2026 C");
    }

    #[test]
    fn nsf_header_strings_reads_nsfe_auth_chunk_not_fixed_offset() {
        // Regression for PR #254: is_nsf_image now routes NSFE through the NSF
        // UI, so the header-string reader must decode the NSFE `auth` chunk
        // rather than reading classic-header offsets (which would yield garbage).
        let f = synth_nsfe("NSFE Title", "NSFE Artist", "NSFE (c)");
        assert!(is_nsf_image(&f));
        let (title, artist, copyright) = nsf_header_strings(&f);
        assert_eq!(title, "NSFE Title");
        assert_eq!(artist, "NSFE Artist");
        assert_eq!(copyright, "NSFE (c)");
    }

    #[test]
    fn nsf_header_strings_empty_on_garbage() {
        // A non-NSF / truncated buffer must not panic and yields empty fields.
        let (t, a, c) = nsf_header_strings(b"not an nsf file at all");
        assert!(t.is_empty() && a.is_empty() && c.is_empty());
    }

    #[test]
    fn zip_extracts_first_rom_entry() {
        use std::io::Write;
        // Build an in-memory zip: a junk text entry then a (stored) .nes entry.
        let mut buf = Vec::new();
        {
            let mut w = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            w.start_file("readme.txt", opts).unwrap();
            w.write_all(b"not a rom").unwrap();
            w.start_file("Game (U).nes", opts).unwrap();
            w.write_all(b"NES\x1A\x01\x01rompayload").unwrap();
            w.finish().unwrap();
        }
        let (name, rom) = extract_rom_from_zip(&buf).expect("extracts the .nes entry");
        assert_eq!(name, "Game (U).nes");
        assert!(rom.starts_with(b"NES\x1A"));
    }

    #[test]
    fn zip_without_rom_returns_none() {
        use std::io::Write;
        let mut buf = Vec::new();
        {
            let mut w = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
            w.start_file(
                "notes.txt",
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Stored),
            )
            .unwrap();
            w.write_all(b"nothing here").unwrap();
            w.finish().unwrap();
        }
        assert!(extract_rom_from_zip(&buf).is_none());
    }

    // Regression (the CLI / `App::new` initial-ROM path): a `.zip` passed on argv
    // must be extracted to its bare NES image before the core parses it. Before
    // the fix, `App::new` stored the raw archive bytes and the load failed with
    // "rom magic bytes do not match NES\x1A".
    #[test]
    fn cli_path_extracts_zip_to_nes_image() {
        use std::io::Write;
        let zip_path =
            std::env::temp_dir().join(format!("rustynes_clizip_{}.zip", std::process::id()));
        {
            let f = std::fs::File::create(&zip_path).unwrap();
            let mut w = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            w.start_file("Cool Game (U).nes", opts).unwrap();
            w.write_all(b"NES\x1A\x02\x01payload").unwrap();
            w.finish().unwrap();
        }
        let result = load_and_preprocess_rom(&zip_path);
        let _ = std::fs::remove_file(&zip_path);
        let (bytes, label) = result.expect("the .zip extracts to a ROM");
        assert!(
            bytes.starts_with(b"NES\x1A"),
            "must return the extracted NES image, not the raw zip bytes"
        );
        assert_eq!(label, "Cool Game (U).nes");
    }

    // Returns the `Some(..)` form because `resolve_vs_dip` takes the DB lookup
    // result directly (which is an `Option`).
    #[allow(clippy::unnecessary_wraps)]
    fn db(dip: u8) -> Option<VsDbEntry> {
        Some(VsDbEntry {
            vs_dip: dip,
            vs_ppu_type: VsPpuType::Rp2C04_0002,
            dual_system: false,
        })
    }

    #[test]
    fn vs_dip_precedence_explicit_config_wins() {
        // dip_set = true => the config dip always wins over the DB preset.
        let cfg = VsConfig {
            dip: 0x07,
            dip_set: true,
        };
        assert_eq!(resolve_vs_dip(cfg, db(0x10)), 0x07);
        assert_eq!(resolve_vs_dip(cfg, None), 0x07);
    }

    #[test]
    fn vs_dip_precedence_db_when_not_explicit() {
        // dip_set = false (default) => the DB preset is used for in-DB games.
        let cfg = VsConfig {
            dip: 0x00,
            dip_set: false,
        };
        assert_eq!(resolve_vs_dip(cfg, db(0x10)), 0x10);
    }

    #[test]
    fn vs_dip_precedence_falls_back_to_config_when_not_in_db() {
        // Not in the DB and not explicit => fall back to the config value
        // (which defaults to 0). Back-compat with existing `[vs] dip` configs.
        let cfg = VsConfig {
            dip: 0x05,
            dip_set: false,
        };
        assert_eq!(resolve_vs_dip(cfg, None), 0x05);
        // Default config (dip = 0) with no DB entry => 0.
        assert_eq!(resolve_vs_dip(VsConfig::default(), None), 0x00);
    }

    #[test]
    fn detects_fwnes_fds_header() {
        // The fwNES 16-byte header form opens with "FDS\x1A".
        let mut bytes = b"FDS\x1A".to_vec();
        bytes.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert!(is_fds_image(&bytes));
    }

    #[test]
    fn detects_headerless_fds_disk() {
        // The headerless raw form's first side opens with the disk-info
        // signature `\x01*NINTENDO-HVC*`.
        let bytes = b"\x01*NINTENDO-HVC*".to_vec();
        assert!(is_fds_image(&bytes));
    }

    #[test]
    fn rejects_ines_cartridge() {
        // A standard iNES / NES 2.0 cartridge opens with "NES\x1A" and must
        // NOT be mistaken for an FDS image (the `.nes` path is unchanged).
        let bytes = b"NES\x1A\x02\x01\x00\x00".to_vec();
        assert!(!is_fds_image(&bytes));
    }

    #[test]
    fn rejects_empty_and_short_inputs() {
        assert!(!is_fds_image(&[]));
        assert!(!is_fds_image(b"FD"));
        assert!(!is_fds_image(b"\x01*NIN"));
    }

    /// No mid-game Settings change may re-run the power-on work-RAM fill.
    ///
    /// The defect pinned (found v2.9.8): the "Fast PPU dot path" live-apply
    /// called `apply_ppu_hardware_config`, whose `set_power_on_ram` refills the
    /// 2 KiB work RAM, so toggling a frame-identical performance switch wiped
    /// the running game's RAM. `App` needs a window and an emulator thread,
    /// so this is a source-shape gate, as the wasm entry-point tests above
    /// are: every `if settings.<knob> {` branch of the live-apply block must
    /// not reach that function, and the selector's own helper must not touch
    /// RAM.
    #[test]
    fn live_settings_never_rerun_the_power_on_ram_fill() {
        const APP_SRC: &str = include_str!("app.rs");
        // Cut the test module off first: this function's own text contains
        // every string it searches for.
        let production = APP_SRC
            .split_once("\n#[cfg(test)]")
            .map_or(APP_SRC, |(before, _)| before);
        let squash = |src: &str| src.split_whitespace().collect::<Vec<_>>().join(" ");
        let prod = squash(production);
        assert!(
            !prod.contains("fn live_settings_never_rerun_the_power_on_ram_fill"),
            "the test-module split failed, so this test is searching its own source"
        );

        // The live branch for the selector calls the narrow helper.
        assert!(
            prod.contains("if settings.fast_dotloop { self.apply_fast_dotloop(); }"),
            "the fast-dot-path live-apply no longer calls apply_fast_dotloop"
        );
        // No live `if settings.<knob> { ... }` branch calls the power-on path.
        for (i, _) in prod.match_indices("if settings.") {
            let branch = &prod[i..];
            let end = branch.find('}').unwrap_or(branch.len());
            assert!(
                !branch[..end].contains("apply_ppu_hardware_config"),
                "a live Settings branch re-runs the power-on RAM fill: {}",
                &branch[..end]
            );
        }
        // The helper itself must not refill RAM.
        let helper = prod
            .split_once("fn apply_fast_dotloop(&self) {")
            .map(|(_, rest)| rest.split_once("fn ").map_or(rest, |(body, _)| body))
            .expect("apply_fast_dotloop exists");
        assert!(
            !helper.contains("set_power_on_ram"),
            "apply_fast_dotloop refills work RAM"
        );
    }

    /// v2.9.9 (NF-11) — every route to a timeline-changing action asks the
    /// one policy in `session_policy`, not only the menu.
    ///
    /// The re-audit found the menu greying Reset, Power Cycle, the disk items
    /// and Load State during a movie (and the hardware items during netplay),
    /// while the bound hotkeys, the Save-States manager and a script reached
    /// the same handlers unguarded: F3 during a recording produced a movie that
    /// no longer replays, with no warning. `App` needs a window, so this is a
    /// source-shape gate like the ones above: each dispatch arm must open with
    /// the shared guard for its action, and the F8 branch must refuse netplay
    /// as record, play and import already do.
    #[test]
    fn every_timeline_action_route_asks_the_session_policy() {
        const APP_SRC: &str = include_str!("app.rs");
        let production = APP_SRC
            .split_once("\n#[cfg(test)]")
            .map_or(APP_SRC, |(before, _)| before);
        let squash = |src: &str| src.split_whitespace().collect::<Vec<_>>().join(" ");
        let prod = squash(production);
        assert!(
            !prod.contains("fn every_timeline_action_route_asks_the_session_policy"),
            "the test-module split failed, so this test is searching its own source"
        );
        // (arm header, the guard it must call within its first 500 chars --
        // room for the arm's comment, short of the next arm's guard).
        let arms: &[(&str, &str)] = &[
            ("SysAction::Reset =>", "TimelineAction::Reset"),
            ("SysAction::PowerCycle =>", "TimelineAction::PowerCycle"),
            ("SysAction::DiskSwap =>", "TimelineAction::DiskSwap"),
            ("SysAction::LoadState =>", "TimelineAction::LoadState"),
            ("MenuAction::Reset =>", "TimelineAction::Reset"),
            ("MenuAction::PowerCycle =>", "TimelineAction::PowerCycle"),
            ("MenuAction::CycleDiskSide =>", "TimelineAction::DiskSwap"),
            ("MenuAction::InsertCoin =>", "TimelineAction::InsertCoin"),
            ("SysAction::InsertCoin =>", "TimelineAction::InsertCoin"),
            (
                "MenuAction::SetDiskSide(side) =>",
                "TimelineAction::DiskSwap",
            ),
            (
                "MenuAction::ScanBarcode(code) =>",
                "TimelineAction::BarcodeScan",
            ),
            (
                "MenuAction::TapeAttach(on) =>",
                "TimelineAction::TapeTransport",
            ),
            (
                "MenuAction::TapeMode(mode) =>",
                "TimelineAction::TapeTransport",
            ),
            ("MenuAction::TapeRewind =>", "TimelineAction::TapeTransport"),
            ("MenuAction::TapeLoadWav =>", "TimelineAction::TapeLoad"),
            ("MenuAction::LoadState =>", "TimelineAction::LoadState"),
            (
                "MenuAction::LoadStateSlot(slot) =>",
                "TimelineAction::LoadState",
            ),
            (
                "SaveStateRequest::Load(slot) =>",
                "TimelineAction::LoadState",
            ),
            ("SlotRequest::Load(slot) =>", "TimelineAction::LoadState"),
        ];
        for (header, action) in arms {
            let at = prod
                .find(header)
                .unwrap_or_else(|| panic!("dispatch arm `{header}` is gone"));
            // Cut at the next arm (`=>`) so a neighbour's guard for the same
            // action (CycleDiskSide / SetDiskSide) cannot satisfy this one.
            let body = &prod[at + header.len()..];
            let body = body.split_once(" => ").map_or(body, |(b, _)| b);
            let window: String = body.chars().take(500).collect();
            let guard = format!("self.refuse_timeline_action({action})");
            assert!(
                window.contains(&guard),
                "`{header}` runs without `{guard}`: {window}"
            );
        }
        // A script's LoadState honours the determinism gate it is handed
        // (netplay, movie and hardcore are all folded into `writes_locked`).
        let at = prod
            .find("ControlCmd::LoadState(slot) =>")
            .expect("the script LoadState arm is gone");
        let window: String = prod[at..].chars().take(200).collect();
        assert!(
            window.contains("writes_locked"),
            "a script LoadState ignores writes_locked: {window}"
        );
        // The F8 branch refuses netplay, as record / play / import do.
        let body = prod
            .split_once("fn handle_movie_branch(&mut self) {")
            .map(|(_, rest)| rest.split_once(" fn ").map_or(rest, |(b, _)| b))
            .expect("handle_movie_branch exists");
        assert!(
            body.trim_start()
                .starts_with("if self.refuse_movie_action(true) {"),
            "the F8 movie branch starts a recording during netplay"
        );
        let refuses = prod
            .split_once("fn refuse_movie_action(&mut self, over_recording: bool) -> bool {")
            .and_then(|(_, rest)| rest.split_once(" fn "))
            .expect("refuse_movie_action exists");
        assert!(refuses.0.contains("self.netplay.is_active()"));
    }

    /// v2.9.9 (NF-23) — the per-game overlay's post-construction settings go
    /// through one function on every load path, guard included.
    ///
    /// The command-line load applied the `<rom>.json` mirroring override
    /// unconditionally, where the menu load declines it on a board that
    /// controls its own mirroring (MMC1, MMC3: the Wizards & Warriors class a
    /// static override corrupts), and it resolved the overlay with no ROM path,
    /// so a `<rom>.json` beside the ROM corrected the header but not the
    /// mirroring or DIP. `App` needs a window, so this pins the shape: exactly
    /// one production call that sets a mirroring, the checked one, inside the
    /// shared function, and no path-less resolve.
    #[test]
    fn the_per_game_overlay_is_applied_through_one_guarded_function() {
        const APP_SRC: &str = include_str!("app.rs");
        let production = APP_SRC
            .split_once("\n#[cfg(test)]")
            .map_or(APP_SRC, |(before, _)| before);
        let squash = |src: &str| src.split_whitespace().collect::<Vec<_>>().join(" ");
        let prod = squash(production);
        assert!(
            !prod.contains("fn the_per_game_overlay_is_applied_through_one_guarded_function"),
            "the test-module split failed, so this test is searching its own source"
        );
        assert_eq!(
            prod.matches(".set_mirroring_override(").count(),
            0,
            "a load path sets the per-game mirroring unchecked"
        );
        assert_eq!(
            prod.matches("set_player_mirroring(").count(),
            1,
            "a load path sets the per-game mirroring outside the shared function"
        );
        let body = prod
            .split_once("fn apply_per_game_overlay(")
            .map(|(_, rest)| rest.split_once(" fn ").map_or(rest, |(b, _)| b))
            .expect("the shared per-game function exists");
        assert!(body.contains("set_player_mirroring("));
        assert_eq!(
            prod.matches("key_tools_on_rom(self.debugger.as_mut()")
                .count(),
            2,
            "both load paths tell the ROM Database editor which game is loaded"
        );
        assert_eq!(
            prod.matches("apply_per_game_overlay(&mut nes").count(),
            2,
            "both the menu and the command-line load use it"
        );
        assert!(
            !prod.contains("per_game::resolve(crc, None)"),
            "a load path resolves the overlay without the ROM's path"
        );
    }

    /// v2.9.9 (NF-23) — the shared function honours a mirroring override on
    /// a hardwired board and declines it on a mapper-controlled one (MMC3),
    /// and always applies the DIP byte.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_per_game_mirroring_override_is_declined_on_a_mapper_controlled_board() {
        let rom = |mapper: u8| {
            let mut v = vec![0u8; 16 + 2 * 16 * 1024 + 8 * 1024];
            v[..4].copy_from_slice(b"NES\x1A");
            v[4] = 2;
            v[5] = 1;
            v[6] = (mapper & 0x0F) << 4;
            v[7] = mapper & 0xF0;
            v
        };
        let mut cfg = crate::per_game::PerGameConfig::default();
        cfg.overrides.mirroring = Some("Horizontal".into());
        cfg.dip_switches = Some(0x5A);

        let mut nrom = Nes::from_rom(&rom(0)).unwrap();
        apply_per_game_overlay(&mut nrom, Some(&cfg));
        assert_eq!(
            nrom.mirroring_override(),
            Some(rustynes_core::rustynes_mappers::Mirroring::Horizontal)
        );

        let mut mmc3 = Nes::from_rom(&rom(4)).unwrap();
        assert!(!mmc3.mapper_has_hardwired_mirroring(), "fixture: MMC3");
        apply_per_game_overlay(&mut mmc3, Some(&cfg));
        assert_eq!(mmc3.mirroring_override(), None, "MMC3 declines it");

        // Four screens are the exception (v3.8.0): the board's own register has
        // nothing to switch on a cartridge with that RAM.
        cfg.overrides.mirroring = Some("FourScreen".into());
        apply_per_game_overlay(&mut mmc3, Some(&cfg));
        assert_eq!(
            mmc3.mirroring_override(),
            Some(rustynes_core::rustynes_mappers::Mirroring::FourScreen)
        );
        let mut mmc5 = Nes::from_rom(&rom(5)).unwrap();
        apply_per_game_overlay(&mut mmc5, Some(&cfg));
        assert_eq!(mmc5.mirroring_override(), None, "MMC5 has its own");

        let mut untouched = Nes::from_rom(&rom(0)).unwrap();
        apply_per_game_overlay(&mut untouched, None);
        assert_eq!(untouched.mirroring_override(), None);
    }

    /// v2.9.9 (NF-20) — exporting a recording keeps it, and every movie and
    /// clip outcome reaches the status line.
    ///
    /// `handle_movie_export` took `finish_recording()` BEFORE its save dialog,
    /// so cancelling the dialog discarded the recording, with only an
    /// `eprintln!` ("cancelled") to say so; `movie_save_dialog` and the
    /// history-clip export reported success, failure and cancel on stderr
    /// only. `App` needs a window, so this pins the shape: the export takes a
    /// snapshot of the recording, the save dialog returns its outcome, and the
    /// two export handlers put theirs on the status line.
    #[test]
    fn movie_export_keeps_the_recording_and_reports_on_the_status_line() {
        const APP_SRC: &str = include_str!("app.rs");
        let production = APP_SRC
            .split_once("\n#[cfg(test)]")
            .map_or(APP_SRC, |(before, _)| before);
        let squash = |src: &str| src.split_whitespace().collect::<Vec<_>>().join(" ");
        let prod = squash(production);
        assert!(
            !prod.contains("fn movie_export_keeps_the_recording_and_reports_on_the_status_line"),
            "the test-module split failed, so this test is searching its own source"
        );
        let body = |name: &str| -> String {
            let (_, rest) = prod
                .split_once(name)
                .unwrap_or_else(|| panic!("`{name}` is gone"));
            rest.split_once(" fn ").map_or(rest, |(b, _)| b).to_owned()
        };
        let export = body("fn handle_movie_export(&mut self) {");
        assert!(
            !export.contains("finish_recording"),
            "the export ends the recording before the dialog"
        );
        assert!(export.contains("recording_snapshot()"));
        assert!(export.contains("self.ui.set_status("));
        // (The outcome of a recording that ends: `app/leave_ops.rs`.)
        let clip = body("fn handle_history_export_clip(&mut self, seconds: f64) {");
        assert!(clip.contains("self.ui.set_status("));
    }

    /// v2.9.9 (NF-13) — a Reset clears the history viewer's timeline, as a
    /// Power Cycle and a ROM load do (see the `emu` test for state loads and
    /// rewind). `App::do_reset` needs a window, so this pins its body.
    #[test]
    fn a_reset_clears_the_history_timeline() {
        const APP_SRC: &str = include_str!("app.rs");
        let production = APP_SRC
            .split_once("\n#[cfg(test)]")
            .map_or(APP_SRC, |(before, _)| before);
        let squash = |src: &str| src.split_whitespace().collect::<Vec<_>>().join(" ");
        let prod = squash(production);
        assert!(
            !prod.contains("fn a_reset_clears_the_history_timeline"),
            "the test-module split failed, so this test is searching its own source"
        );
        let (_, rest) = prod
            .split_once("fn do_reset(&mut self) {")
            .expect("do_reset exists");
        let body = rest.split_once(" fn ").map_or(rest, |(b, _)| b);
        assert!(
            body.contains("guard.history.clear()"),
            "a Reset leaves the history timeline running across it"
        );
    }

    /// v2.9.9 (NF-22) — every live Settings apply reaches a Vs. `DualSystem`
    /// cabinet's two consoles, not only a single console.
    ///
    /// Each one wrote `guard.nes`, which is `None` while a cabinet is
    /// installed in `emu.dual`, so a palette, filter, channel-mask, OAM-decay,
    /// fast-dot-path or console-model change did nothing to a cabinet until
    /// the next Power Cycle. `App` needs a window, so this pins the shape:
    /// each live apply goes through `EmuCore::for_each_console`.
    #[test]
    fn every_live_settings_apply_reaches_a_cabinet() {
        const APP_SRC: &str = include_str!("app.rs");
        let production = APP_SRC
            .split_once("\n#[cfg(test)]")
            .map_or(APP_SRC, |(before, _)| before);
        let squash = |src: &str| src.split_whitespace().collect::<Vec<_>>().join(" ");
        let prod = squash(production);
        assert!(
            !prod.contains("fn every_live_settings_apply_reaches_a_cabinet"),
            "the test-module split failed, so this test is searching its own source"
        );
        for name in [
            "apply_apu_channel_mask",
            "apply_apu_channel_gain",
            "apply_apu_filter_model",
            "apply_epsm_louder",
            "apply_oam_decay",
            "apply_fast_dotloop",
            "apply_console_model",
            "apply_open_bus_decay",
            "apply_chip_revisions",
            "apply_active_palette",
        ] {
            let (_, rest) = prod
                .split_once(&format!("fn {name}(&self) {{"))
                .unwrap_or_else(|| panic!("`{name}` is gone"));
            let body = rest.split_once(" fn ").map_or(rest, |(b, _)| b);
            assert!(
                body.contains(".for_each_console(") && !body.contains("guard.nes.as_mut()"),
                "`{name}` writes the single console only: {body}"
            );
        }
    }

    /// The browser says once that a game's save was refused, so nothing shown in the
    /// same tick may take its place.
    #[test]
    fn a_refused_browser_save_is_the_last_word_of_its_tick() {
        let source = include_str!("app.rs");
        let from = source.find("fn web_battery_tick(").expect("there");
        let body = &source[from..];
        let body = &body[..body.find("\n    }\n").expect("ends")];
        let saves = body.find("take_state_notices()").expect("state saves");
        let shown = body.find("for notice in notices").expect("battery saves");
        assert!(saves < shown);
    }

    /// v2.9.9 (NF-19) — the browser reports a state save or load's REAL
    /// outcome, not a success it has not had.
    ///
    /// Every browser site set "State saved" / "State loaded" right after
    /// spawning the asynchronous `IndexedDB` task, so an empty slot, a refused
    /// state, a ROM change during the read or a quota failure all showed
    /// success; the real outcome reached the browser console only. The wasm
    /// target has no test harness here, so this pins the shape: no call site
    /// claims success, both handlers queue their outcome
    /// (`wasm_idb::push_state_notice`), and the per-tick drain shows it.
    #[test]
    fn the_browser_reports_the_real_state_save_and_load_outcome() {
        const APP_SRC: &str = include_str!("app.rs");
        let production = APP_SRC
            .split_once("\n#[cfg(test)]")
            .map_or(APP_SRC, |(before, _)| before);
        let squash = |src: &str| src.split_whitespace().collect::<Vec<_>>().join(" ");
        let prod = squash(production);
        assert!(
            !prod.contains("fn the_browser_reports_the_real_state_save_and_load_outcome"),
            "the test-module split failed, so this test is searching its own source"
        );
        let mut sites = 0;
        for call in [
            "self.handle_save_state_wasm(",
            "self.handle_load_state_wasm(",
        ] {
            for (at, _) in prod.match_indices(call) {
                sites += 1;
                let after: String = prod[at..].chars().take(220).collect();
                assert!(
                    !after.contains("StatusMessage::success"),
                    "a browser call site claims success before the task ran: {after}"
                );
            }
        }
        assert_eq!(sites, 10, "expected the ten browser save / load call sites");
        for handler in [
            "fn handle_save_state_wasm(&self, slot: u8) {",
            "fn restore_read_states(&mut self) {",
        ] {
            let (_, rest) = prod
                .split_once(handler)
                .unwrap_or_else(|| panic!("`{handler}` is gone"));
            let body = rest.split_once(" fn ").map_or(rest, |(b, _)| b);
            assert!(
                body.contains("push_state_notice("),
                "`{handler}` does not report its outcome"
            );
        }
        assert!(
            prod.contains("crate::wasm_idb::take_state_notices()"),
            "nothing shows the queued outcomes"
        );
        // v3.8.4 — a script names a slot that there is, or none.
        let (_, script) = prod
            .split_once("fn apply_script_control_wasm(")
            .expect("there");
        let refused = script.find("if *slot >= crate::save_state::NUM_SLOTS");
        let saved = script.find("self.handle_save_state_wasm(");
        assert!(refused.is_some() && refused < saved);
        // v3.8.3 — a state that was read is loaded where nothing has taken the
        // timeline in the meantime, and nowhere else.
        let body = |of: &str| {
            let (_, rest) = prod.split_once(of).unwrap_or_else(|| panic!("`{of}`"));
            rest.split_once(" fn ").map_or(rest, |(b, _)| b).to_owned()
        };
        let landing = body("fn restore_read_states(&mut self) {");
        let asked = landing.find("self.refuse_timeline_action(TimelineAction::LoadState)");
        let restored = landing.find("restore_state_blob(");
        assert!(asked.expect("asked") < restored.expect("restored"));
        assert!(!body("fn handle_load_state_wasm(").contains("restore_state_blob("));
        assert!(body("fn web_battery_tick(").contains("self.restore_read_states()"));
        // Nor only while frames run: a paused game has outcomes to show too.
        let pump = prod
            .split("fn pace_and_produce_wasm(")
            .nth(1)
            .expect("there");
        let pump = pump.split("\n    fn ").next().expect("there");
        assert!(pump.contains("self.web_battery_tick(produced)"));
        assert!(pump.contains("self.web_battery_tick(false)"));
    }
}
