// The debugger panels are UI scaffolding with lots of layout math; the
// pedantic / cast / floats complaints here aren't really actionable.
#![allow(
    clippy::cast_lossless,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::missing_const_for_fn,
    clippy::suboptimal_flops,
    clippy::items_after_statements,
    clippy::struct_excessive_bools,
    clippy::too_many_arguments,
    clippy::too_many_lines
)]

//! egui-wgpu debugger overlay.
//!
//! Sprint 5-3 (T-53-001 ... T-53-007 + T-52-007). The overlay is rendered
//! into the same surface frame as the main NES blit, on top of everything.
//! Panels open directly from the Debug and Tools menus; there is no overlay to
//! switch on first (the vestigial Debug -> Show Debugger toggle went in v1.7.1).
//! The `~` key bound at `[input.system].debug_overlay` toggles the status-bar
//! `RetroAchievements` read-out — the binding kept its historical name.
//!
//! The overlay is read-only: it never advances emulator-visible state.
//! Panels poll the inspection API exposed by `rustynes_core::Nes` once per
//! visible frame at 60 Hz.
//!
//! Sub-modules:
//!
//! (The panel sub-modules are private implementation detail; named
//! here as code spans rather than intra-doc links since they're not
//! part of the crate's public API.)
//!
//! Core chip-inspector panels:
//!
//! - `cpu_panel` — registers + flags + scrollable disassembly.
//! - `ppu_panel` — nametable / pattern table / palette / scroll cursor.
//! - `oam_panel` — sprite list + visual grid (+ OAM editing).
//! - `apu_panel` — per-channel waveform scope.
//! - `memory_panel` — CPU / PPU / OAM hex editor with go-to-address.
//! - `mapper_panel` — mapper identity + bank registers + IRQ + audio state.
//!
//! Devtools depth (mostly gated behind `debug-hooks`):
//!
//! - `expr` / `watch_panel` — expression evaluator + conditional
//!   breakpoints / watchpoints / watch window / conditional trace.
//! - `callstack` — live 6502 call stack + step verbs.
//! - `recordings` — stops a window's recording in the core when it closes (v3.8.2).
//! - `access_counter` — per-address read/write/exec counts + uninit-read.
//! - `source_map` — ca65/cc65 `.dbg` source-line annotations.
//! - `trace_panel` — cycle trace logger ring.
//! - `event_panel` — graphical PPU read/write event heatmap.
//! - `memory_compare_panel` — RAM search + RAM watch.
//! - `assembler` — inline 6502 assembler for the CPU panel.
//!
//! Tool windows + creator/casual surfaces:
//!
//! - `input_rebind_panel` — modal key/gamepad rebinding flow.
//! - `input_miniatures_panel` — the live "Input Display" controller HUD.
//! - `cheat_panel` — Game Genie + raw-RAM cheat list with per-ROM persistence.
//! - `settings_panel` — graphics / audio / rewind config editor.
//! - `netplay_panel` / `cheevos_panel` — netplay + `RetroAchievements`
//!   command/view surfaces (the sessions live in `App`).
//! - `replay_panel` / `tastudio_panel` — `.rnm` replay window + `TAStudio`
//!   piano-roll editor.
//! - `script_panel` — Lua script console.
//! - `nsf_panel` — NSF music-player controls.
//! - `header_editor` — iNES / NES 2.0 header editor (native, on-disk).
//! - `game_db_panel` — per-game ROM-database editor.
//! - `doc_panel` — in-app Documentation browser (native).
//! - `hd_pixel_panel` — HD-pack per-pixel inspector (`hd-pack`).
//! - `perf_panel` — frame-pacing / audio-health instrumentation.
//! - `basic_bot_panel` — `BasicBot` input-search control panel.
//! - `badge_cache` — `RetroAchievements` badge-image cache (feature-gated).

use std::sync::Arc;

use rustynes_core::Nes;
use winit::event::WindowEvent;
use winit::window::Window;

use crate::config::Config;
use crate::movie_ui::{MovieStatus, ReplayInfo};
use crate::ui_shell::{ShellFrame, ShellOutput, UiShell};
pub use replay_panel::ReplayRequest;
pub use tastudio_panel::TasRequest;

mod access_counter;
mod apu_panel;
mod recordings;
// v2.1.6 "Expansion Audio" B7 — shared oscilloscope/VU primitives + the Audio
// Mixer tool panel (per-source mix-balance sliders + per-channel scopes).
mod audio_mixer;
mod audio_scope;
// v1.7.0 "Forge" Workstream A3 — inline 6502 assembler used by the CPU panel.
mod assembler;
// v1.7.0 "Forge" Workstream A2 — iNES/NES 2.0 header editor + Cartridge Info
// pane. Native-only (edits a ROM file on disk via std::fs + rfd).
#[cfg(not(target_arch = "wasm32"))]
mod header_editor;
// v2.7.1 — RetroAchievements badge-image cache (native-only, feature-gated).
// The badge worker + texture cache; the default / wasm builds never see it.
#[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
mod badge_cache;
// v1.7.0 "Forge" Workstream C (C1) — live call-stack tracker + step verbs over
// the observational `debug-hooks` exec / interrupt logs.
mod callstack;
mod cheat_panel;
mod cheevos_panel;
mod cpu_panel;
// v1.5.0 "Lens" Workstream I10 — in-app Documentation browser. Native-only (it
// reuses the native-only `cli::HELP_TOPICS` registry; a browser tab has no
// terminal help to share with).
#[cfg(not(target_arch = "wasm32"))]
mod doc_panel;
mod event_panel;
// v1.8.9 "Backlog" — BasicBot input-search control panel.
mod basic_bot_panel;
// v1.6.0 "Studio" Workstream C (C1) — the debugger expression evaluator (CPU /
// PPU / memory / access-context tokens + the C-style operator set). Shared by
// the watch panel's conditional breakpoints / watchpoints / watch window /
// conditional trace. Pure + frontend-only; the unit tests live in the module.
mod expr;
mod game_db_panel;
// v2.2.0 "Capstone" — read-only ROM Info browser (per-game DB + No-Intro CRC +
// decoded cartridge header for the loaded ROM).
mod atlas_panel;
#[cfg(feature = "debug-hooks")]
mod divergence_panel;
mod latency_panel;
mod rom_info_panel;
// v1.5.0 "Lens" Workstream A4 — HD-pack per-pixel inspector (native + hd-pack).
// `pub(crate)` so `app.rs` can drive its `show` (the panel needs the compositor
// + per-frame snapshots the app owns, so its render lives there, not here).
#[cfg(all(not(target_arch = "wasm32"), feature = "hd-pack"))]
pub(crate) mod hd_pixel_panel;
// v1.7.0 "Forge" beta.5 (#51) — the live "Input Display" panel: a single
// consolidated controller HUD covering the standard pads + every expansion
// peripheral (the former standalone `input_display_panel` was folded in, its
// superset capability retained). The module keeps its historical filename; the
// user-facing window + menu entry read "Input Display".
mod input_miniatures_panel;
mod input_rebind_panel;
mod mapper_panel;
mod memory_compare_panel;
mod memory_panel;
// v3.7.0 — the live-patch recorder state the app pushes to the ROM views.
pub use memory_panel::RomPatchInfo;
pub use recordings::LogNeeds;
use recordings::LogSwitches;
mod netplay_panel;
mod nsf_panel;
mod oam_panel;
// v3.8.0 (`T-GHOST-RACE`) — the Ghost Race window; native only, as the race is.
#[cfg(not(target_arch = "wasm32"))]
pub mod race_panel;
// v3.8.2 (ADR 0058) — the part of it that finds the player's character.
#[cfg(not(target_arch = "wasm32"))]
pub mod find_view;
mod replay_panel;
// v2.8.0 Phase 0 — frame-pacing / audio-health instrumentation panel.
mod audio_provenance_panel;
mod perf_panel;
mod ppu_panel;
mod provenance_panel;
mod script_panel;
mod settings_panel;
// v1.7.0 "Forge" Workstream C (C3) — ca65/cc65 `.dbg` source-line mapping
// (frontend parser; annotates the disassembly with original source lines).
mod source_map;
mod tastudio_panel;
mod trace_panel;
// v1.6.0 "Studio" Workstream C (C1 keystone + C4 free riders) — the
// Mesen2-class Watch / conditional-breakpoint / watchpoint panel built on the
// `expr` evaluator + the core's observational `debug-hooks` per-frame logs.
mod watch_panel;

pub use cheevos_panel::{CheevosRequest, CheevosStatusView};
// v1.5.0 "Lens" Workstream A1 — the input-miniatures snapshot the app pushes.
pub use input_miniatures_panel::{ExpansionMini, MiniaturesSnapshot};
pub use netplay_panel::{
    CrcCompareView, NetplayDiagnosticsView, NetplayPhaseView, NetplayRequest, NetplayStatusView,
};
pub use script_panel::ScriptAction;
pub use settings_panel::SettingsApply;

/// A non-chip tool panel surfaced directly from the menu bar (v1.0.0).
///
/// These render as floating windows regardless of whether the deep debugger
/// overlay is toggled on (see [`DebuggerOverlay::open_panel`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolPanel {
    /// Game Genie / raw cheats panel.
    Cheats,
    /// Graphics / audio / rewind settings panel.
    Settings,
    /// Netplay host/join panel (native).
    Netplay,
    /// `RetroAchievements` login/list panel.
    Cheevos,
    /// Performance instrumentation panel.
    Perf,
    /// Input rebinding panel.
    Input,
    /// Per-game ROM-database editor (v1.2.0 Workstream B, B4).
    GameDb,
    /// Read-only ROM Info browser (v2.2.0 "Capstone"): the loaded ROM's
    /// identity CRCs / SHA-256, its per-game DB entry, and its decoded
    /// cartridge header. A read-only companion to [`Self::GameDb`].
    RomInfo,
    /// v2.3.6 — the Latency Oracle: measures the game's own input lag and
    /// recommends (never applies) a run-ahead depth.
    LatencyOracle,
    /// v2.3.6 — the RAM Atlas: what each byte of work RAM is for.
    RamAtlas,
    /// v2.3.8 — the Divergence Lens: what a single work-RAM byte actually
    /// changes, down to a pixel set or a CPU cycle.
    #[cfg(feature = "debug-hooks")]
    DivergenceLens,
    /// Live "Input Display" panel — the consolidated controller + expansion-
    /// device HUD (v1.7.0 "Forge" beta.5, #51; the v1.5.0 "Lens" Workstream A1
    /// Input Miniatures overlay absorbed the former standalone Input Display).
    InputDisplay,
    /// Replay / TAS window (v1.5.0 "Lens" Workstream C2).
    Replay,
    /// The Ghost Race window (v3.8.0, `T-GHOST-RACE`).
    #[cfg(not(target_arch = "wasm32"))]
    GhostRace,
    /// `TAStudio` piano-roll editor (v1.6.0 "Studio" Workstream A2).
    TasStudio,
    /// HD-pack per-pixel inspector (v1.5.0 "Lens" Workstream A4; native +
    /// `hd-pack`). The enum variant is unconditional so the menu IA + dispatch
    /// match stay exhaustive; the actual panel + open path is feature-gated.
    HdPixelInspector,
    /// v1.8.9 — the `BasicBot` input-search control panel.
    BasicBot,
    /// v2.1.6 "Expansion Audio" — the Audio Mixer (per-source balance sliders +
    /// per-channel scopes / VU meters, incl. the on-cart expansion channel).
    AudioMixer,
    /// v2.3.2 "Lucid" — the pixel provenance inspector: the causal chain from a
    /// screen pixel back to the tile, palette entry, and writing instruction.
    /// The variant is unconditional so the menu IA + dispatch match stay
    /// exhaustive; the panel and its open path are `debug-hooks`-gated.
    PixelProvenance,
    /// v2.3.7 "Overtone" — the audio provenance inspector: the causal chain from
    /// a moment in the mix back to the channels and the writing instruction.
    /// Unconditional variant for the same reason as [`Self::PixelProvenance`].
    AudioProvenance,
}

/// A chip-inspection panel surfaced from the Debug menu (v1.0.0).
///
/// These only render while the deep overlay is visible (they need `&mut Nes`);
/// opening one forces the overlay visible (see
/// [`DebuggerOverlay::open_chip_panel`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChipPanel {
    /// CPU registers + disassembly.
    Cpu,
    /// PPU nametable / pattern / palette viewer.
    Ppu,
    /// OAM sprite list + grid.
    Oam,
    /// APU per-channel scope.
    Apu,
    /// CPU/PPU bus hex viewer.
    Memory,
    /// Memory-search / cheat-hunt panel (v1.3.0 Workstream C, C3).
    MemoryCompare,
    /// Mapper bank registers + IRQ state.
    Mapper,
    /// Cycle trace logger (T-110-C2).
    Trace,
    /// Watch / conditional-breakpoint / watchpoint panel (v1.6.0 "Studio"
    /// Workstream C, C1 keystone + C4 free riders).
    Watch,
    /// Event viewer (T-110-C3): scanline×dot write-event timeline.
    Events,
    /// NSF music player (T-110-D1): track selector + metadata.
    Nsf,
    /// Lua script console (T-110-E5): load/reload/stop + log.
    Script,
    /// v1.7.0 "Forge" Workstream A2 — Cartridge Info / iNES-NES2.0 header editor
    /// (native-only; edits a ROM file on disk).
    #[cfg(not(target_arch = "wasm32"))]
    HeaderEditor,
}

/// First-open geometry for a docked tool [`egui::Window`]. egui persists a
/// window's actual position/size by id after the first open, so these only seed
/// the *first* appearance — but that seeding is what lays the debugger panels out
/// in their designed workspace positions instead of egui's default overlap
/// cascade. Each field is `Option`: `None` leaves egui's default (so a panel that
/// only ever wanted the defaults passes `WindowCfg::default()`); `resizable: None`
/// keeps egui's default (resizable), `Some(false)` pins a fixed-size panel.
#[derive(Clone, Copy, Default)]
pub(crate) struct WindowCfg {
    pub default_pos: Option<[f32; 2]>,
    pub default_size: Option<[f32; 2]>,
    pub default_width: Option<f32>,
    pub min_width: Option<f32>,
    pub resizable: Option<bool>,
    /// Scroll the docked window when its contents are taller than the screen
    /// (egui's default is not to). A detached window always scrolls.
    pub vscroll: bool,
}

// v2.3.0 "Datum II" — thread-local "render target" for the multi-viewport detach.
//
// When a detached OS window renders, it re-runs the SAME panel dispatch
// (`chip_panels` / `tool_panels`) that the main window uses, but with this cell set
// to the panel id it hosts. `detachable_window` then renders content ONLY for the
// matching id (filling the OS window) and non-matching panels early-return, so one
// dispatch pass paints exactly one panel per window. `None` (the default) is the
// main-window pass, where every panel renders normally and detached ones render
// nothing docked. See the `crate::detached` module.
#[cfg(not(target_arch = "wasm32"))]
thread_local! {
    static DETACH_TARGET: std::cell::Cell<Option<&'static str>> =
        const { std::cell::Cell::new(None) };
}

/// The current detached render target (`None` on the main-window pass).
#[cfg(not(target_arch = "wasm32"))]
fn current_detach_target() -> Option<&'static str> {
    DETACH_TARGET.with(std::cell::Cell::get)
}

// v2.3.0 — set by `detachable_window` when it actually paints the detached
// target. `render_detached_body` reads it after the dispatch to detect an
// ORPHANED window: a panel whose `show_*` flag was cleared while it was detached
// is never dispatched at all (every call site is `if self.show_x { ... }`), so
// nothing removes it from `detached_panels` and the OS window would linger,
// titled but empty, with no Reattach button. That is reachable without touching
// the window — `clear_tas_editor` fires on every ROM load / close / power cycle,
// and hardcore mode suppresses the Memory panels the same way.
#[cfg(not(target_arch = "wasm32"))]
thread_local! {
    static DETACH_PAINTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// wasm has no detached windows, so the target is always `None`; this stub keeps
/// the gated panel call-sites free of `cfg` noise.
#[cfg(target_arch = "wasm32")]
fn current_detach_target() -> Option<&'static str> {
    None
}

/// RAII guard that sets [`DETACH_TARGET`] for the duration of one detached render
/// and restores `None` on drop (even if the panel body panics).
#[cfg(not(target_arch = "wasm32"))]
struct DetachTargetGuard;

#[cfg(not(target_arch = "wasm32"))]
impl DetachTargetGuard {
    fn new(target: &'static str) -> Self {
        DETACH_TARGET.with(|c| c.set(Some(target)));
        DETACH_PAINTED.with(|c| c.set(false));
        Self
    }

    /// Whether the target panel actually painted during this pass.
    fn painted() -> bool {
        DETACH_PAINTED.with(std::cell::Cell::get)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for DetachTargetGuard {
    fn drop(&mut self) {
        DETACH_TARGET.with(|c| c.set(None));
    }
}

// v2.3.0 — captured docked size (egui points) of a panel at the moment it was
// detached, so its new OS window opens at the SAME footprint the docked window had
// rather than a static guess. `detachable_window` writes here on a Detach click;
// `App` drains it in `reconcile_detached` when it creates the window. A thread-local
// (both the write and the drain run on the winit thread) avoids threading a size map
// through all 18 panel `show()` signatures.
#[cfg(not(target_arch = "wasm32"))]
thread_local! {
    static DETACH_SIZES: std::cell::RefCell<std::collections::HashMap<&'static str, [f32; 2]>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// Take (and clear) a just-detached panel's captured docked size.
///
/// Rounded to whole pixels. `None` if the size was not captured (e.g. the panel was
/// detached programmatically), in which case the caller uses its default from
/// [`detached_window_meta`].
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn take_detached_size(id: &'static str) -> Option<(u32, u32)> {
    DETACH_SIZES.with(|m| {
        m.borrow_mut()
            .remove(id)
            // Guard against a degenerate first-frame rect; clamp to a sane minimum.
            .map(|[w, h]| (w.max(160.0).round() as u32, h.max(120.0).round() as u32))
    })
}

/// v2.3.0 "Datum II": render a tool window that the user can **detach** into its
/// own real floating OS window — the fix for the "every new window is stuck inside
/// the main window" report (Windows 10).
///
/// `detached` holds the set of currently-floating panel ids; `id` is this panel's
/// stable key. This function runs in one of two passes, selected by the
/// [`current_detach_target`] thread-local:
///
/// - **Main-window pass** (`target == None`): if `id` is docked, render the normal
///   [`egui::Window`] seeded with `cfg` (first-open position / size / resizability)
///   plus a small Detach button (the Font Awesome `icons::glyph::EXPAND` glyph)
///   that adds `id` to `detached`. If `id` is
///   detached, render NOTHING here — it now lives in its own OS window, which the
///   [`crate::detached::DetachedManager`] created when `App` reconciled the
///   `detached` set.
/// - **Detached pass** (`target == Some(t)`): render content ONLY when `id == t`,
///   as an [`egui::Area`] + central-panel [`egui::Frame`] filling that OS window,
///   with a "Reattach to main window" button (the `icons::glyph::COMPRESS`
///   glyph; the OS window's close button reattaches too, handled in `App`).
///   Non-matching panels early-return so one dispatch paints exactly one panel.
///
/// **Native-only** detach — on wasm (`target` always `None`, no `detached` inserts)
/// it always renders docked.
///
/// `add_contents` is the panel body; it captures whatever it needs (`&Nes`, panel
/// state, …) and is called at most once per invocation, in whichever branch runs.
// On wasm the detached-viewport branch and the "Detach" button are `#[cfg]`'d
// out (egui multi-viewport is unavailable there), so `detached` is never mutated
// — `&mut` reads as needless. Keep the native signature and allow it on wasm.
#[cfg_attr(target_arch = "wasm32", allow(clippy::needless_pass_by_ref_mut))]
pub(crate) fn detachable_window(
    ctx: &egui::Context,
    detached: &mut std::collections::HashSet<&'static str>,
    id: &'static str,
    title: &str,
    cfg: WindowCfg,
    open: &mut bool,
    mut add_contents: impl FnMut(&mut egui::Ui),
) {
    // `detached` and `id` drive the detached-viewport branch and the "Detach"
    // button, both native-only. On wasm every use is `#[cfg]`'d out, so mark them
    // used to keep `-D warnings` (unused_variables) green there without desyncing
    // the native signature.
    #[cfg(target_arch = "wasm32")]
    let _ = (&detached, id);
    #[cfg(not(target_arch = "wasm32"))]
    match current_detach_target() {
        // Detached render pass: this OS window hosts exactly one panel. Paint the
        // matching one to FILL the window with the same themed background the docked
        // panel has; every other panel's call early-returns so a single dispatch
        // produces a single window's content. A context-level `Area` + a
        // central-panel `Frame` is used (not `CentralPanel`, whose egui-0.35 `show`
        // needs a `&mut Ui` this function does not receive); `set_min_size(screen)`
        // makes it span the whole window and a `ScrollArea` keeps oversized panels
        // scrollable. The theme + zoom are applied to this window's context in
        // `render_detached_body`, so the frame fill / widget colours match the main
        // window rather than egui's bare defaults.
        Some(target) => {
            if id != target {
                return;
            }
            // Record that the hosted panel produced content this pass; an
            // unpainted target means its `show_*` flag was cleared and the window
            // must be reattached rather than left as an empty orphan.
            DETACH_PAINTED.with(|c| c.set(true));
            let mut reattach = false;
            let screen = ctx.content_rect();
            egui::Area::new(egui::Id::unique(("detached", id)))
                .fixed_pos(screen.min)
                .show(ctx, |ui| {
                    ui.set_min_size(screen.size());
                    egui::Frame::central_panel(ui.style()).show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        if ui
                            .button(format!(
                                "{} Reattach to main window",
                                crate::icons::glyph::COMPRESS
                            ))
                            .clicked()
                        {
                            reattach = true;
                        }
                        ui.separator();
                        egui::ScrollArea::both()
                            .auto_shrink([false, false])
                            .show(ui, add_contents);
                    });
                });
            if reattach {
                // `App` reconciles the `detached` set next iteration and closes the
                // now-orphaned OS window (the panel reappears docked).
                detached.remove(id);
            }
            return;
        }
        // Main-window pass: a detached panel lives in its own OS window, so render
        // nothing docked for it here.
        None => {
            if detached.contains(id) {
                return;
            }
        }
    }
    let mut win_open = *open;
    let mut win = egui::Window::new(title).open(&mut win_open);
    if let Some(p) = cfg.default_pos {
        win = win.default_pos(p);
    }
    if let Some(s) = cfg.default_size {
        win = win.default_size(s);
    }
    if let Some(w) = cfg.default_width {
        win = win.default_width(w);
    }
    if let Some(m) = cfg.min_width {
        win = win.min_width(m);
    }
    if let Some(r) = cfg.resizable {
        win = win.resizable(r);
    }
    if cfg.vscroll {
        win = win.vscroll(true);
    }
    // Only the native build has a Detach affordance, so the click flag (and the
    // response we read the docked size from) are native-only.
    #[cfg(not(target_arch = "wasm32"))]
    let mut detach_clicked = false;
    let resp = win.show(ctx, |ui| {
        // v2.3.0 — a "pop out into its own OS window" affordance. egui does not let
        // us add a button to the native window's title bar, so it sits as a small
        // top-row control (the `EXPAND` FA glyph, rendered via the installed Font
        // Awesome fallback font — a reliable glyph, unlike the earlier `⧉`).
        #[cfg(not(target_arch = "wasm32"))]
        if ui
            .small_button(format!("{} Detach", crate::icons::glyph::EXPAND))
            .on_hover_text("Pop this panel out into its own window")
            .clicked()
        {
            detach_clicked = true;
        }
        add_contents(ui);
    });
    #[cfg(not(target_arch = "wasm32"))]
    if detach_clicked {
        // Capture the docked window's current size so the OS window opens matching it.
        if let Some(r) = &resp {
            let sz = r.response.rect.size();
            DETACH_SIZES.with(|m| m.borrow_mut().insert(id, [sz.x, sz.y]));
        }
        detached.insert(id);
    }
    #[cfg(target_arch = "wasm32")]
    let _ = &resp;
    *open = win_open;
}

/// v2.3.0 "Datum II" — the OS-window title and default inner size for a detachable
/// tool panel, keyed by its stable `detachable_window` id.
///
/// `App` calls this when it reconciles the debugger's detached-panel set and needs
/// to spawn a real window (see [`crate::detached::DetachedManager::create`]). The
/// user can freely resize the window afterward; these are only the first-open
/// dimensions. Unknown ids fall back to the id text and a neutral size. Keyed by
/// the `detachable_window` panel id.
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn detached_window_meta(id: &'static str) -> (&'static str, (u32, u32)) {
    // Sizes track each panel's docked `WindowCfg::default_size` (see the panel
    // modules) plus a small allowance for the OS title bar + the reattach row, so a
    // detached window opens at roughly the panel's docked footprint rather than one
    // uniform oversized default.
    match id {
        "cpu" => ("CPU", (340, 400)),
        "ppu" => ("PPU Viewer", (500, 480)),
        "oam" => ("OAM / Sprites", (540, 520)),
        "apu" => ("APU", (440, 420)),
        "memory" => ("Memory", (540, 580)),
        "memory_compare" => ("Memory Compare", (400, 600)),
        "trace" => ("Trace Logger", (480, 420)),
        "watch" => ("Watch / Breakpoints", (480, 580)),
        "event" => ("Event Viewer", (720, 700)),
        "nsf" => ("NSF Player", (380, 500)),
        "mapper" => ("Mapper", (460, 520)),
        "audio_mixer" => ("Audio Mixer", (400, 520)),
        "input_display" => ("Input Display", (560, 320)),
        "replay" => ("Replay", (380, 360)),
        "ghost_race" => ("Ghost Race", (440, 600)),
        "cheat" => ("Cheats", (460, 440)),
        "game_db" => ("Game Database", (560, 480)),
        "rom_info" => ("ROM Info", (520, 520)),
        "latency_oracle" => ("Latency Oracle", (380, 420)),
        "ram_atlas" => ("RAM Atlas", (560, 620)),
        "divergence_lens" => ("Divergence Lens", (420, 520)),
        "provenance" => ("Pixel Provenance", (520, 620)),
        "perf" => ("Performance", (560, 440)),
        "documentation" => ("Documentation", (780, 560)),
        "header_editor" => ("Cartridge Info / Header", (440, 500)),
        "script" => ("Lua Script", (440, 380)),
        "basic_bot" => ("BasicBot", (360, 420)),
        "input" => ("Input bindings", (480, 560)),
        "tas" => ("TAStudio", (480, 560)),
        "settings" => ("Settings", (440, 480)),
        "netplay" => ("Netplay", (420, 380)),
        "cheevos" => ("RetroAchievements", (440, 500)),
        _ => (id, (520, 440)),
    }
}

/// v2.3.0 "Datum II" — how often a detached tool window needs to repaint.
///
/// Repainting a detached window costs a brief emulator-lock hold (its panel body
/// reads `&Nes`) plus a GPU frame, so a static panel repainting every frame is pure
/// waste; classifying panels lets us spend that cost only where the display actually
/// changes per frame.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DetachedRefresh {
    /// Continuously-updating live state (registers, RAM, scopes, timing) — repaint
    /// every produced emulator frame (~60 Hz).
    Live,
    /// Slowly-changing status (mapper registers, netplay link health, a playback
    /// cursor) — repaint at a throttled ~10 Hz.
    Throttled,
    /// Static content (a cheat list, ROM metadata, settings) — repaint ONLY when the
    /// user interacts with the window (driven by egui's repaint flag), never on the
    /// emulator's frame clock.
    OnInteraction,
}

/// Classify a detachable panel's [`DetachedRefresh`] tier by its stable id.
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn detached_refresh(id: &'static str) -> DetachedRefresh {
    use DetachedRefresh::{Live, OnInteraction, Throttled};
    match id {
        // Live per-frame state.
        "cpu" | "ppu" | "oam" | "apu" | "memory" | "memory_compare" | "event" | "trace"
        | "watch" | "perf" | "audio_mixer" | "input_display" | "provenance" => Live,
        // Slowly-changing status / playback progress.
        "mapper" | "nsf" | "replay" | "ghost_race" | "netplay" | "cheevos" | "tas" => Throttled,
        // Static / edit-driven panels (cheat, rom_info, game_db, header_editor,
        // settings, documentation, script, basic_bot) and anything unknown.
        _ => OnInteraction,
    }
}

/// egui 0.36 — apply every texture update in `delta`, leaving its `set` empty.
///
/// Two changes in egui 0.36 make this a function rather than a one-line loop.
/// `TexturesDelta::set` is now `HashMap<TextureId, SmallVec<[ImageDelta; 1]>>`:
/// one id can carry several ORDERED deltas in one frame (a whole upload, then
/// partial patches), and every one must be applied in order -- taking only the
/// first would drop partial updates and leave stale texels on screen. And
/// `TexturesDelta` now implements `Drop`, which forbids moving its fields out and
/// `debug_assert!`s that the delta is empty when dropped, so the map is taken
/// with `mem::take`, which also leaves it in the empty state it must end in.
pub(crate) fn upload_texture_sets(
    renderer: &mut egui_wgpu::Renderer,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    delta: &mut egui::TexturesDelta,
) {
    for (id, images) in std::mem::take(&mut delta.set) {
        for image in &images {
            renderer.update_texture(device, queue, id, image);
        }
    }
}

/// egui 0.36 — take the textures `delta` retires, leaving its `free` empty.
///
/// `TexturesDelta::free` became a `HashSet`; the renderer frees them one at a
/// time, so the order is immaterial. Returned as a `Vec` for callers that defer
/// the frees past a render. See [`upload_texture_sets`] for why this takes.
pub(crate) fn take_texture_frees(delta: &mut egui::TexturesDelta) -> Vec<egui::TextureId> {
    std::mem::take(&mut delta.free).into_iter().collect()
}

/// v2.3.0 "Datum II" — the tessellated output of one shell egui pass.
///
/// Carried from [`DebuggerOverlay::run_shell_ui`] (which needs `&mut Nes`, so the
/// caller holds the emulator lock) to [`DebuggerOverlay::paint_shell`] (pure GPU
/// work, lock released).
///
/// Splitting the frame at this boundary is what keeps the emulation thread off the
/// emulator mutex while the winit thread blocks in `Surface::get_current_texture`
/// and presents: those can each cost most of a display refresh, and holding the
/// lock across them stalled frame production every rendered frame whenever the
/// overlay or a `nes`-reading tool panel was open.
pub struct PreparedShell {
    /// Tessellated draw commands for this frame.
    clipped: Vec<egui::ClippedPrimitive>,
    /// Textures egui wants uploaded/freed this frame.
    textures_delta: egui::TexturesDelta,
    /// egui's points-to-pixels scale for this frame.
    pixels_per_point: f32,
}

/// v2.4.0 item B — remembers the last `Nes::timeline_generation` seen, and
/// reports when it changes.
///
/// A separate type rather than an `Option<u64>` field on the overlay, for one
/// reason: `DebuggerOverlay::new` needs a window and a wgpu device, so anything
/// living only inside it cannot be unit-tested. The decision this makes — adopt,
/// ignore, or report a jump — is exactly the part worth testing, and it needs no
/// GPU to exercise. (The same argument produced the injectable predicate in
/// `crate::atomic_write`.)
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct TimelineWatch {
    seen: Option<u64>,
}

impl TimelineWatch {
    /// Record `generation`; returns `true` if this is a jump the caller should
    /// react to.
    ///
    /// The FIRST observation adopts rather than reporting. A fresh `Nes` starts
    /// its counter at zero, so "never observed" and "observed a zero" have to be
    /// distinguishable — otherwise loading a ROM and immediately loading a save
    /// state compares 0 against 0 and misses the jump.
    pub fn observe(&mut self, generation: u64) -> bool {
        self.seen
            .replace(generation)
            .is_some_and(|prev| prev != generation)
    }

    /// Drop the remembered value, so the next `observe` adopts.
    ///
    /// Called on a ROM change: a generation from the previous cartridge is not
    /// comparable with the new `Nes`'s, which restarts at zero.
    pub const fn forget(&mut self) {
        self.seen = None;
    }
}

/// State of the debugger overlay.
pub struct DebuggerOverlay {
    /// v2.4.0 item B — tracks `Nes::timeline_generation` across frames.
    timeline: TimelineWatch,
    /// egui frontend state (window-event integration).
    state: egui_winit::State,
    /// egui rendering pipeline (wgpu-backed).
    renderer: egui_wgpu::Renderer,
    /// Toggle visibility (default off). Bound to `~`.
    visible: bool,
    /// Per-panel "open" flags.
    show_cpu: bool,
    /// The core's per-frame logs as [`Self::switch_logs`] last set them (v3.8.2;
    /// before, only whether any was on).
    ///
    /// Load-bearing for [`Self::wants_emu_pump`]. The pump does not only read
    /// the emulator, it also *disarms* logs nothing wants any more — so "no
    /// consumer wants anything" is not by itself sufficient to skip it: the
    /// core could be left logging forever. While this differs from what is
    /// wanted, a pass is owed.
    logs: LogSwitches,
    /// v3.8.2 — which windows with a recording were open when it was last settled.
    recordings: recordings::Recordings,
    show_ppu: bool,
    show_oam: bool,
    show_apu: bool,
    show_memory: bool,
    show_memory_compare: bool,
    show_mapper: bool,
    show_trace: bool,
    /// v1.7.0 "Forge" Workstream A2 — Cartridge Info / header-editor window open
    /// flag (native-only; edits a ROM file on disk).
    #[cfg(not(target_arch = "wasm32"))]
    show_header_editor: bool,
    /// Watch / conditional-breakpoint / watchpoint panel open flag (v1.6.0
    /// "Studio" Workstream C).
    show_watch: bool,
    show_events: bool,
    /// v1.8.9 — `BasicBot` control panel visible.
    show_basic_bot: bool,
    /// v2.1.6 — whether the Audio Mixer tool panel is open.
    show_audio_mixer: bool,
    show_nsf: bool,
    show_replay: bool,
    #[cfg(not(target_arch = "wasm32"))]
    show_race: bool,
    /// `TAStudio` piano-roll editor open flag (v1.6.0 "Studio" Workstream A2).
    show_tas: bool,
    show_script: bool,
    show_input: bool,
    show_cheat: bool,
    show_settings: bool,
    show_netplay: bool,
    show_cheevos: bool,
    show_perf: bool,
    show_game_db: bool,
    /// Read-only ROM Info browser open flag (v2.2.0 "Capstone").
    show_rom_info: bool,
    /// v2.3.6 — Latency Oracle panel visible.
    show_latency: bool,
    /// v2.3.6 — RAM Atlas window visible.
    show_atlas: bool,
    /// v2.3.6 — locked-session write gate, republished by `App` each frame.
    writes_locked: bool,
    /// v2.3.2 "Lucid" — pixel provenance inspector.
    show_provenance: bool,
    show_audio_provenance: bool,
    audio_provenance_ui: audio_provenance_panel::AudioProvenancePanelState,
    /// "Input Display" panel open flag (v1.7.0 "Forge" beta.5, #51; née the
    /// v1.5.0 A1 Input Miniatures overlay).
    show_input_display: bool,
    /// v1.5.0 A4 — HD-pack pixel inspector open flag (native + `hd-pack`).
    #[cfg(all(not(target_arch = "wasm32"), feature = "hd-pack"))]
    show_hd_pixel: bool,
    /// CPU panel state (auto-follow PC, address jump, ...).
    cpu_ui: cpu_panel::CpuPanelState,
    /// PPU panel state.
    ppu_ui: ppu_panel::PpuPanelState,
    /// OAM panel state.
    oam_ui: oam_panel::OamPanelState,
    /// v1.7.0 "Forge" Workstream A2 — Cartridge Info / header-editor state
    /// (native-only).
    #[cfg(not(target_arch = "wasm32"))]
    header_editor_ui: header_editor::HeaderEditorState,
    /// APU panel state (rolling sample buffers).
    apu_ui: apu_panel::ApuPanelState,
    /// Memory hex viewer state.
    memory_ui: memory_panel::MemoryPanelState,
    /// Memory-compare (cheat-hunt) panel state.
    memory_compare_ui: memory_compare_panel::MemoryComparePanelState,
    /// Mapper panel state (currently stateless).
    mapper_ui: mapper_panel::MapperPanelState,
    /// Cycle trace logger panel state (T-110-C2).
    trace_ui: trace_panel::TracePanelState,
    /// Watch / conditional-breakpoint / watchpoint panel state — also owns the
    /// per-frame observational replay that evaluates the expressions (v1.6.0
    /// "Studio" Workstream C, C1 + C4).
    watch_ui: watch_panel::WatchPanelState,
    /// Event viewer panel state (T-110-C3).
    event_ui: event_panel::EventPanelState,
    /// v1.8.9 — `BasicBot` panel state.
    basic_bot_ui: basic_bot_panel::BasicBotPanel,
    /// v2.1.6 — Audio Mixer panel display/sampling state (scope rings).
    audio_mixer_ui: audio_mixer::AudioMixerState,
    /// NSF player panel state (T-110-D1).
    nsf_ui: nsf_panel::NsfPanelState,
    /// Replay / TAS window state (v1.5.0 "Lens" Workstream C2).
    replay_ui: replay_panel::ReplayPanelState,
    /// v3.8.0 — the Ghost Race window's state, driven by `app/race_ops.rs`.
    #[cfg(not(target_arch = "wasm32"))]
    pub race_ui: race_panel::RacePanelState,
    /// `TAStudio` piano-roll UI state — pending requests + view toggles
    /// (v1.6.0 "Studio" Workstream A2).
    tas_ui: tastudio_panel::TasStudioPanelState,
    /// The `TAStudio` editor model, present while a `TAStudio` session is active.
    /// Lives here (not in the app) so the panel renders in the always-on tool
    /// loop; the app drives its `Nes`-touching ops after the egui pass.
    tas_editor: Option<crate::tastudio::TasEditor>,
    /// Lua script console state (T-110-E5).
    script_ui: script_panel::ScriptPanelState,
    /// Input rebind modal state.
    input_ui: input_rebind_panel::InputPanelState,
    /// "Input Display" panel state (v1.7.0 "Forge" beta.5, #51).
    input_display_ui: input_miniatures_panel::InputMiniaturesPanelState,
    /// The live input snapshot the app pushes each frame (standard pads + the
    /// active expansion device), drawn by the "Input Display" panel.
    input_display: MiniaturesSnapshot,
    /// v1.5.0 A4 — HD-pack pixel inspector state (native + `hd-pack`).
    #[cfg(all(not(target_arch = "wasm32"), feature = "hd-pack"))]
    hd_pixel_ui: hd_pixel_panel::HdPixelPanelState,
    /// v1.5.0 I10 — Documentation browser state (native-only).
    #[cfg(not(target_arch = "wasm32"))]
    doc_ui: doc_panel::DocPanelState,
    /// v1.5.0 I10 — whether the Documentation window is open (native-only).
    #[cfg(not(target_arch = "wasm32"))]
    show_documentation: bool,
    /// v2.2.9 "Studio II": the set of tool panels the user has "detached" to their
    /// own floating OS window (keyed by the panel's stable id). Empty by default;
    /// on wasm it stays empty (multi-viewport is native-only). See
    /// [`detachable_window`].
    detached_panels: std::collections::HashSet<&'static str>,
    /// v2.3.0 — last theme applied to each detached window's own egui context.
    ///
    /// Each detached window has a private `egui::Context`, so the main window's
    /// `last_theme` cache cannot speak for it; without per-window tracking the
    /// only correct-looking option is to call `apply_theme` every frame, which
    /// rebuilds a full `Visuals` and calls `set_visuals` per window per frame.
    /// This mirrors `last_theme`, keyed by panel id.
    #[cfg(not(target_arch = "wasm32"))]
    detached_themes: std::collections::HashMap<&'static str, crate::config::AppTheme>,
    /// Game Genie cheat panel state (v1.6.0).
    cheat_ui: cheat_panel::CheatPanelState,
    /// ROM-database editor panel state (v1.2.0 Workstream B, B4).
    game_db_ui: game_db_panel::GameDbPanelState,
    /// Read-only ROM Info panel state (v2.2.0 "Capstone").
    rom_info_ui: rom_info_panel::RomInfoPanelState,
    latency_ui: latency_panel::LatencyPanel,
    /// v2.3.6 — RAM Atlas panel state.
    atlas_ui: atlas_panel::AtlasPanel,
    #[cfg(feature = "debug-hooks")]
    divergence_ui: divergence_panel::DivergencePanel,
    /// Whether the Divergence Lens window is open.
    #[cfg(feature = "debug-hooks")]
    show_divergence: bool,
    /// Pixel provenance inspector state (v2.3.2 "Lucid").
    provenance_ui: provenance_panel::ProvenancePanelState,
    /// CRC32 of the currently-loaded ROM (PRG+CHR, header-excluded), pushed by
    /// [`DebuggerOverlay::set_rom_crc`] at load. `None` for FDS / NSF / no ROM.
    /// The ROM-database editor keys its overlay edits on this.
    rom_crc: Option<u32>,
    /// v2.1.3 — the currently-loaded ROM's **full-file** CRC32 (whole `.nes`
    /// including the header — the No-Intro key), pushed by
    /// [`DebuggerOverlay::set_rom_crc_full`]. Used alongside [`Self::rom_crc`] so
    /// the Game Genie picklist matches on either key (any dump variant).
    rom_crc_full: Option<u32>,
    /// Graphics / audio / rewind settings panel state (v1.7.0).
    settings_ui: settings_panel::SettingsPanelState,
    /// Netplay host/join panel + status HUD state (v2.3.0).
    netplay_ui: netplay_panel::NetplayPanelState,
    /// Performance instrumentation panel state (v2.8.0 Phase 0).
    perf_ui: perf_panel::PerfPanelState,
    /// `RetroAchievements` login/list panel + status HUD state (v2.7.0).
    cheevos_ui: cheevos_panel::CheevosPanelState,
    /// v2.7.0 — `true` when an RA session is active AND hardcore mode is on.
    /// Pushed by [`Self::set_cheevos_status`]; gates the Memory panel (it would
    /// otherwise be a RAM-watch cheat surface) to a "disabled in hardcore"
    /// placeholder.
    hardcore_active: bool,
    /// v3.8.2 — see [`Self::set_timeline_owned`].
    timeline_owned: bool,
    /// Native-only per-ROM cheat persistence context (data dir + ROM hash),
    /// set by the app via [`DebuggerOverlay::set_cheat_persist`] each time a
    /// ROM is loaded. `None` until then; absent on wasm32 (no filesystem).
    #[cfg(not(target_arch = "wasm32"))]
    cheat_persist: Option<cheat_panel::CheatPersist>,
    /// Most recent measured frames-per-second (wall-clock moving average).
    /// Updated by [`DebuggerOverlay::set_fps`] from the frontend's pacing loop.
    /// v1.7.0 "Forge" beta.5 (#55) — the toolbar HUD that displayed this was
    /// removed; the status bar shows FPS from its own `ShellFrame`. The setter
    /// + field are retained for the stable public API (and future panels).
    fps: f32,
    /// v1.4.0 Sprint 4.2 — current TAS movie record/playback status, pushed by
    /// [`DebuggerOverlay::set_movie_status`] from the pacing loop. v1.7.0
    /// "Forge" beta.5 (#55) — retained for the public API after the toolbar HUD
    /// that displayed it was removed (movie state is now in the menu + status
    /// bar).
    movie: MovieStatus,
    /// v2.7.1 — `RetroAchievements` badge-image cache (achievement icons in the
    /// panel rows + unlock toasts). Lazily created the first time a badge URL is
    /// rendered so the worker thread is only spawned when RA is actually in use.
    /// Native-only + feature-gated; absent on the default / wasm builds.
    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
    badge_cache: Option<badge_cache::BadgeCache>,
    /// v1.0.0 (audit m6) — the last theme applied to the egui context, so
    /// [`crate::ui_shell::apply_theme`] only calls `ctx.set_visuals` on a change
    /// instead of rebuilding the whole `Visuals` every frame.
    last_theme: Option<crate::config::AppTheme>,
    /// v1.4.0 Workstream D (D1) — loaded debugger symbols (`address -> label`),
    /// merged from `.sym` / Mesen `.mlb` / FCEUX `.nl` files. Consulted by the
    /// CPU disassembler + breakpoint list + trace view to annotate raw
    /// addresses. Empty until the user loads a file (display-only; never touches
    /// the deterministic core).
    symbols: crate::symbols::SymbolMap,
    /// v1.4.0 Workstream D (D1) — the last symbol-load status line (file +
    /// label count, or an error), shown in the CPU panel.
    symbols_status: Option<String>,
    /// v1.7.0 "Forge" Workstream C (C1) — live 6502 call stack + step verbs,
    /// rebuilt each frame from the observational `debug-hooks` exec / interrupt
    /// logs. Output-only (never touches the deterministic core).
    callstack: callstack::CallstackTracker,
    /// v1.7.0 "Forge" Workstream C (C2) — per-address read/write/exec counters
    /// plus uninitialized-read detection, folded from the per-frame access and
    /// exec logs. Output-only side-array.
    access_counter: access_counter::MemoryAccessCounter,
    /// v1.7.0 "Forge" Workstream C (C3) — `address -> (source file, line)` map
    /// parsed from a ca65/cc65 `.dbg` file. Annotates the disassembly with the
    /// original source line. Empty until a `.dbg` is loaded (display-only).
    source_map: source_map::SourceMap,
    /// v1.7.0 "Forge" Workstream C (C3) — the last `.dbg`-load status line.
    source_map_status: Option<String>,
}

/// v1.7.1 — the pure visibility predicate behind
/// [`DebuggerOverlay::any_chip_panel_open`]: `true` when ANY chip-inspection
/// panel is open. Kept as a free function (one bool per chip `show_*` flag) so
/// the visibility lifecycle is unit-testable without constructing the
/// GPU-backed overlay. `header_editor` is the native-only header-editor flag
/// (pass `false` on wasm, where that panel doesn't exist).
#[must_use]
#[allow(clippy::fn_params_excessive_bools, clippy::too_many_arguments)]
const fn chip_panels_open(
    cpu: bool,
    ppu: bool,
    oam: bool,
    apu: bool,
    memory: bool,
    memory_compare: bool,
    mapper: bool,
    trace: bool,
    watch: bool,
    events: bool,
    nsf: bool,
    script: bool,
    header_editor: bool,
) -> bool {
    cpu || ppu
        || oam
        || apu
        || memory
        || memory_compare
        || mapper
        || trace
        || watch
        || events
        || nsf
        || script
        || header_editor
}

/// What the outcome of file work may change (v3.8.2, `crate::after_ui`).
///
/// The panels that ask for some, the settings, and the console if a game runs. Built
/// where the outcomes are settled, whichever windows are open.
#[cfg(not(target_arch = "wasm32"))]
pub struct Panels<'a> {
    /// Cheats.
    cheats: &'a mut cheat_panel::CheatPanelState,
    /// The ROM Database, DIP switches included.
    game_db: &'a mut game_db_panel::GameDbPanelState,
    /// The Latency Oracle.
    latency: &'a mut latency_panel::LatencyPanel,
    /// The Settings window and the old panel, which share it.
    settings: &'a mut settings_panel::SettingsPanelState,
    /// The Input tab.
    input: &'a mut input_rebind_panel::InputPanelState,
    /// Cartridge Info.
    header: &'a mut header_editor::HeaderEditorState,
    /// RAM Search and Watch.
    memory_compare: &'a mut memory_compare_panel::MemoryComparePanelState,
    /// The Trace Logger.
    trace: &'a mut trace_panel::TracePanelState,
    config: &'a mut Config,
    nes: Option<&'a mut Nes>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Panels<'_> {
    /// The game that runs.
    #[must_use]
    pub fn game(&self) -> Option<crate::after_ui::For> {
        self.nes.as_deref().map(crate::after_ui::For::game)
    }
}

/// The state behind [`Panels`], for tests: a [`DebuggerOverlay`] needs a window.
#[cfg(all(test, not(target_arch = "wasm32")))]
#[derive(Default)]
pub struct PanelStates {
    cheats: cheat_panel::CheatPanelState,
    game_db: game_db_panel::GameDbPanelState,
    latency: latency_panel::LatencyPanel,
    settings: settings_panel::SettingsPanelState,
    input: input_rebind_panel::InputPanelState,
    header: header_editor::HeaderEditorState,
    memory_compare: memory_compare_panel::MemoryComparePanelState,
    trace: trace_panel::TracePanelState,
    config: Config,
}

#[cfg(all(test, not(target_arch = "wasm32")))]
impl PanelStates {
    /// As [`DebuggerOverlay::panels`].
    pub fn panels<'a>(&'a mut self, nes: Option<&'a mut Nes>) -> Panels<'a> {
        Panels {
            cheats: &mut self.cheats,
            game_db: &mut self.game_db,
            latency: &mut self.latency,
            settings: &mut self.settings,
            input: &mut self.input,
            header: &mut self.header,
            memory_compare: &mut self.memory_compare,
            trace: &mut self.trace,
            config: &mut self.config,
            nes,
        }
    }

    /// A game to go with it, another for each `byte`.
    fn game(byte: u8) -> Nes {
        let mut rom = vec![byte; 16 + 0x4000 + 0x2000];
        rom[..16].copy_from_slice(b"NES\x1A\x01\x01\0\0\0\0\0\0\0\0\0\0");
        crate::hdpack_off::console(Nes::from_rom(&rom)).expect("loads")
    }

    /// What `App` does with what was asked for: the work, then what follows from it.
    fn after_the_pass(&mut self, nes: Option<&mut Nes>) {
        use crate::after_ui::{Choosers, run, settle};
        run(Choosers::Drop, || Ok(()), || {});
        settle(&mut self.panels(nes));
    }
}

impl DebuggerOverlay {
    /// Construct the overlay, allocating egui-wgpu textures + binding the
    /// winit integration.
    #[must_use]
    pub fn new(
        device: &wgpu::Device,
        window: &Window,
        surface_format: wgpu::TextureFormat,
    ) -> Self {
        let ctx = egui::Context::default();
        // v1.2.0 (H3) — register the Font Awesome Solid icon font so the menu
        // bar can prefix labels with glyphs. Purely cosmetic + a trailing
        // fallback, so ordinary UI text is unaffected and missing glyphs
        // degrade to a box rather than crashing.
        crate::icons::install(&ctx);
        let viewport_id = ctx.viewport_id();
        let state = egui_winit::State::new(ctx, viewport_id, window, None, None, None);
        let renderer = egui_wgpu::Renderer::new(
            device,
            surface_format,
            egui_wgpu::RendererOptions {
                msaa_samples: 1,
                depth_stencil_format: None,
                dithering: false,
                predictable_texture_filtering: false,
            },
        );
        Self {
            state,
            renderer,
            // v2.4.0 item B — no observation yet; the first frame adopts.
            timeline: TimelineWatch::default(),
            visible: false,
            // Default the CPU/PPU sub-windows CLOSED so opening the debugger
            // (`~`) just shows the toolbar; the user opens the panels they want
            // via the CPU/PPU/OAM/APU/Memory checkboxes.
            show_cpu: false,
            logs: LogSwitches::default(),
            recordings: recordings::Recordings::default(),
            show_ppu: false,
            show_oam: false,
            show_apu: false,
            show_memory: false,
            show_memory_compare: false,
            show_mapper: false,
            show_trace: false,
            #[cfg(not(target_arch = "wasm32"))]
            show_header_editor: false,
            show_watch: false,
            show_events: false,
            show_basic_bot: false,
            show_audio_mixer: false,
            show_nsf: false,
            show_replay: false,
            #[cfg(not(target_arch = "wasm32"))]
            show_race: false,
            show_tas: false,
            show_script: false,
            show_input: false,
            show_cheat: false,
            show_settings: false,
            show_netplay: false,
            show_cheevos: false,
            show_perf: false,
            show_game_db: false,
            show_rom_info: false,
            show_latency: false,
            show_atlas: false,
            writes_locked: false,
            show_provenance: false,
            show_audio_provenance: false,
            audio_provenance_ui: audio_provenance_panel::AudioProvenancePanelState::default(),
            show_input_display: false,
            #[cfg(all(not(target_arch = "wasm32"), feature = "hd-pack"))]
            show_hd_pixel: false,
            cpu_ui: cpu_panel::CpuPanelState::default(),
            ppu_ui: ppu_panel::PpuPanelState::default(),
            oam_ui: oam_panel::OamPanelState::default(),
            #[cfg(not(target_arch = "wasm32"))]
            header_editor_ui: header_editor::HeaderEditorState::default(),
            apu_ui: apu_panel::ApuPanelState::default(),
            memory_ui: memory_panel::MemoryPanelState::default(),
            memory_compare_ui: memory_compare_panel::MemoryComparePanelState::default(),
            mapper_ui: mapper_panel::MapperPanelState::default(),
            trace_ui: trace_panel::TracePanelState::default(),
            watch_ui: watch_panel::WatchPanelState::default(),
            event_ui: event_panel::EventPanelState::default(),
            basic_bot_ui: basic_bot_panel::BasicBotPanel::default(),
            audio_mixer_ui: audio_mixer::AudioMixerState::default(),
            nsf_ui: nsf_panel::NsfPanelState::default(),
            replay_ui: replay_panel::ReplayPanelState::default(),
            #[cfg(not(target_arch = "wasm32"))]
            race_ui: race_panel::RacePanelState::default(),
            tas_ui: tastudio_panel::TasStudioPanelState::default(),
            tas_editor: None,
            script_ui: script_panel::ScriptPanelState::default(),
            input_ui: input_rebind_panel::InputPanelState::default(),
            input_display_ui: input_miniatures_panel::InputMiniaturesPanelState,
            input_display: MiniaturesSnapshot::default(),
            #[cfg(all(not(target_arch = "wasm32"), feature = "hd-pack"))]
            hd_pixel_ui: hd_pixel_panel::HdPixelPanelState::default(),
            #[cfg(not(target_arch = "wasm32"))]
            doc_ui: doc_panel::DocPanelState::default(),
            #[cfg(not(target_arch = "wasm32"))]
            show_documentation: false,
            detached_panels: std::collections::HashSet::new(),
            #[cfg(not(target_arch = "wasm32"))]
            detached_themes: std::collections::HashMap::new(),
            cheat_ui: cheat_panel::CheatPanelState::default(),
            game_db_ui: game_db_panel::GameDbPanelState::default(),
            rom_info_ui: rom_info_panel::RomInfoPanelState,
            latency_ui: latency_panel::LatencyPanel::default(),
            atlas_ui: atlas_panel::AtlasPanel::default(),
            #[cfg(feature = "debug-hooks")]
            divergence_ui: divergence_panel::DivergencePanel::default(),
            #[cfg(feature = "debug-hooks")]
            show_divergence: false,
            provenance_ui: provenance_panel::ProvenancePanelState::default(),
            rom_crc: None,
            rom_crc_full: None,
            settings_ui: settings_panel::SettingsPanelState::default(),
            netplay_ui: netplay_panel::NetplayPanelState::default(),
            perf_ui: perf_panel::PerfPanelState::default(),
            cheevos_ui: cheevos_panel::CheevosPanelState::default(),
            hardcore_active: false,
            timeline_owned: false,
            #[cfg(not(target_arch = "wasm32"))]
            cheat_persist: None,
            fps: 0.0,
            movie: MovieStatus::default(),
            #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
            badge_cache: None,
            last_theme: None,
            symbols: crate::symbols::SymbolMap::default(),
            symbols_status: None,
            callstack: callstack::CallstackTracker::default(),
            access_counter: access_counter::MemoryAccessCounter::default(),
            source_map: source_map::SourceMap::default(),
            source_map_status: None,
        }
    }

    /// v1.4.0 Workstream D (D1) — merge a parsed symbol file's `text` (in
    /// `format`) into the debugger's label map and record a status line. The
    /// `name` is just for the status message (the picked file's display name).
    /// Display-only; the map annotates the disassembler / breakpoint / trace
    /// views and never touches the core.
    pub fn load_symbols(&mut self, name: &str, text: &str, format: crate::symbols::SymbolFormat) {
        let added = self.symbols.merge_str(text, format);
        self.symbols_status = Some(format!(
            "{name}: +{added} labels ({} total)",
            self.symbols.len()
        ));
    }

    /// v1.4.0 Workstream D (D1) — drop every loaded symbol.
    pub fn clear_symbols(&mut self) {
        self.symbols.clear();
        self.symbols_status = Some("symbols cleared".to_owned());
    }

    /// v1.5.0 Workstream B (B4) — the loaded symbols as `(address, label)` pairs,
    /// for pushing into the Lua scripting engine's `sym:` query tables.
    #[must_use]
    pub fn symbol_pairs(&self) -> Vec<(u16, String)> {
        self.symbols.pairs()
    }

    /// Update the measured wall-clock FPS shown in the top toolbar. Called
    /// from the frontend's wall-clock pacer on each completed frame.
    pub const fn set_fps(&mut self, fps: f32) {
        self.fps = fps;
    }

    /// Update the TAS movie record/playback status shown in the top
    /// toolbar. Called from the frontend's pacer alongside [`Self::set_fps`].
    pub const fn set_movie_status(&mut self, status: MovieStatus) {
        self.movie = status;
    }

    /// v1.5.0 "Lens" Workstream C2 — push the movie status + port-topology /
    /// timebase snapshot for the Replay / TAS window. Called from the pacer
    /// alongside [`Self::set_movie_status`]. Display-only.
    pub fn set_replay_info(&mut self, status: MovieStatus, info: ReplayInfo) {
        self.replay_ui.set(status, info);
    }

    /// v3.8.0 (`T-GHOST-RACE`) — whether the Ghost Race window is open.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub const fn race_open(&self) -> bool {
        self.show_race
    }

    /// v1.5.0 "Lens" Workstream C2 — return (and clear) the pending Replay-window
    /// request (record/play/branch/stop/seek). The app dispatches it under the
    /// emu lock.
    pub fn take_replay_request(&mut self) -> Option<ReplayRequest> {
        self.replay_ui.take_request()
    }

    /// v1.6.0 "Studio" A2 — `true` while a `TAStudio` editing session is active.
    #[must_use]
    pub const fn tas_active(&self) -> bool {
        self.tas_editor.is_some()
    }

    /// v1.6.0 "Studio" A2 — `true` while the `TAStudio` window is open.
    #[must_use]
    pub const fn tas_visible(&self) -> bool {
        self.show_tas
    }

    /// v1.6.0 "Studio" A2 — install the editor model for a new `TAStudio` session
    /// (the app builds it from the current `Nes`, which the editor needs).
    pub fn set_tas_editor(&mut self, editor: crate::tastudio::TasEditor) {
        self.tas_editor = Some(editor);
    }

    /// v1.6.0 "Studio" A2 — mutable access to the editor so the app can apply
    /// `Nes`-touching requests (seek / branch / record) after the egui pass.
    pub const fn tas_editor_mut(&mut self) -> Option<&mut crate::tastudio::TasEditor> {
        self.tas_editor.as_mut()
    }

    /// v1.7.0 "Forge" Workstream B (B1) — read-only access to the editor so the
    /// app can build the `tastudio.*` Lua snapshot pushed into the script engine.
    #[must_use]
    pub const fn tas_editor(&self) -> Option<&crate::tastudio::TasEditor> {
        self.tas_editor.as_ref()
    }

    /// v1.6.0 "Studio" A2 — drain the pending `TAStudio` requests for the app to
    /// dispatch under the emu lock.
    pub fn take_tas_requests(&mut self) -> Vec<TasRequest> {
        self.tas_ui.take_requests()
    }

    /// v1.6.0 "Studio" A2 — end the `TAStudio` session and close its window.
    /// The app calls this whenever the loaded ROM changes (load / close /
    /// power-cycle): a session anchors on one `Nes`, so a stale editor would
    /// otherwise replay its inputs/branches against a different game.
    pub fn clear_tas_editor(&mut self) {
        self.tas_editor = None;
        self.show_tas = false;
    }

    /// v2.3.6 — republish the locked-session write gate from `App`.
    ///
    /// `true` under netplay, a TAS record/replay, or `RetroAchievements` hardcore —
    /// the same condition `emu.write` and the debugger writeback path use. The
    /// RAM Atlas reads it to disable both of its actions, since each advances the
    /// live `Nes` and Verify additionally pokes work RAM. Republished per frame
    /// rather than queried, mirroring `EmuCore::writes_locked`, so there is one
    /// source of truth for the condition.
    pub const fn set_writes_locked(&mut self, locked: bool) {
        self.writes_locked = locked;
    }

    /// What [`crate::after_ui::settle`] needs, windows open or not.
    #[cfg(not(target_arch = "wasm32"))]
    pub const fn panels<'a>(
        &'a mut self,
        config: &'a mut Config,
        nes: Option<&'a mut Nes>,
    ) -> Panels<'a> {
        Panels {
            cheats: &mut self.cheat_ui,
            game_db: &mut self.game_db_ui,
            latency: &mut self.latency_ui,
            settings: &mut self.settings_ui,
            input: &mut self.input_ui,
            header: &mut self.header_editor_ui,
            memory_compare: &mut self.memory_compare_ui,
            trace: &mut self.trace_ui,
            config,
            nes,
        }
    }

    /// v2.3.6 — discard a Latency Oracle measurement bound to the previous ROM.
    ///
    /// Called at every ROM transition, beside [`Self::clear_tas_editor`], which
    /// is invalidated by the same event for the same reason. Without it a report
    /// measured on one game stays on screen for the next, with its **Apply**
    /// button still live. (PR #385 review.)
    pub fn clear_latency_report(&mut self) {
        self.latency_ui.clear();
    }

    /// v2.3.6 — discard every analysis result bound to the previous ROM.
    ///
    /// One hook rather than one call per panel, deliberately. The Latency Oracle
    /// shipped without a clear and needed a review to catch it (PR #385), and the
    /// Pixel Provenance panel had the same defect in a different form. A single
    /// entry point means the next ROM-bound analysis panel is one line away from
    /// being correct instead of one omission away from being wrong.
    pub fn clear_rom_bound_analysis(&mut self) {
        // v2.4.0 item B — forget the generation as well. A fresh `Nes` restarts
        // the counter at zero, so a value remembered from the previous cartridge
        // is not comparable with the new one's; forgetting makes the next frame
        // adopt rather than compare.
        self.timeline.forget();
        self.clear_latency_report();
        self.atlas_ui.clear();
        // v2.3.7 — Audio Provenance. Registered here rather than given its own
        // per-panel clear, which is the whole point of this hook existing.
        self.audio_provenance_ui.clear();
        // v2.3.8 — the Divergence Lens, for the same reason: a located pixel set
        // or CPU cycle describes one game's frame.
        #[cfg(feature = "debug-hooks")]
        self.divergence_ui.clear();
        // v2.3.9 — the call stack and the access counters, which predate this
        // hook by six releases and were never registered with it.
        //
        // Both are reconstructed from the previous cartridge and neither rebuilds
        // itself. The call stack is a SHADOW of the 6502 stack, replayed from
        // `exec_log` JSR/RTS pairs, so frames pushed under game A's PRG map sit
        // under game B's until enough RTSs pop them -- which the new game has no
        // reason to do, since it never made those calls.
        //
        // The access counters are worse than merely stale, because one of their
        // outputs is a CLAIM rather than a tally: `uninit_read` means "read before
        // ever written", and carried across a ROM change it reports
        // uninitialized-RAM findings about a cartridge that is no longer loaded.
        // A bug-finder answering about the wrong game is the exact shape this hook
        // exists to prevent.
        self.reset_debug_telemetry();
        // v2.3.9 — the two memory panels' ROM-bound state. The RAM Search
        // baseline and candidate set are derived from the previous cartridge;
        // every freeze in either panel is an ACTIVE write, re-applied after each
        // frame through `enabled_raw_cheats`, so a freeze set on one game keeps
        // writing into the next one at an address that means something else
        // there. Neither panel's user-authored list is discarded -- only the
        // freezes and the derived search state. See each `clear_rom_bound`.
        self.memory_compare_ui.clear_rom_bound();
        self.memory_ui.clear_rom_bound();
        // The Watch panel's accumulated hit + trace log, for the same reason as
        // the access counters above: every row names a PC in the previous
        // cartridge's code, and nothing marks where one game's rows end. Its
        // breakpoints and watchpoints stay, and stay ARMED -- they are
        // user-authored and, unlike a frozen byte, they do not write.
        self.watch_ui.clear_rom_bound();
        // v2.7.3 (frontend audit DESK-08) — the previous game's achievement
        // badges. They are GPU textures and nothing else ever released them.
        #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
        if let Some(cache) = self.badge_cache.as_mut() {
            cache.clear();
        }
    }

    /// Returns `true` when the overlay is currently visible. The render
    /// path uses this to pick its emu-lock policy (v2.8.0 Phase 5): the
    /// egui pass needs `&mut Nes`, so a visible overlay holds the lock
    /// across the render; hidden renders from the staging copy instead.
    ///
    /// v1.7.1 — derived directly from the live chip-panel state rather than the
    /// cached `visible` field, so `app.rs`'s pre-egui-pass `dbg_visible` /
    /// `needs_nes` read engages the heavier lock-holding render branch ONLY
    /// while a chip panel is actually open (the field is also kept in sync by
    /// `recompute_visible` for the in-closure `render_shell` branch).
    #[must_use]
    pub const fn is_visible(&self) -> bool {
        self.any_chip_panel_open()
    }

    /// v1.6.0 — point the cheat panel at a freshly-loaded ROM: store the
    /// per-ROM persistence context (data dir + ROM hash) and seed the panel
    /// with that ROM's persisted cheats. Native-only — wasm32 has no
    /// filesystem (the in-memory panel still works there via the cheat panel).
    ///
    /// The caller (the app's ROM-load path) is responsible for actually
    /// applying the enabled codes to the `Nes`; this only updates the UI
    /// state so the panel shows the right list.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_cheat_persist(
        &mut self,
        data_dir: std::path::PathBuf,
        rom_sha256: [u8; 32],
        cheats: Vec<crate::cheats::CheatEntry>,
        raw: Vec<crate::cheats::RawCheat>,
    ) {
        self.cheat_ui.set_cheats(cheats, raw);
        self.cheat_persist = Some(cheat_panel::CheatPersist {
            data_dir,
            rom_sha256,
        });
    }

    /// v1.7.0 — the currently-ENABLED raw RAM cheats from the cheat panel,
    /// cloned for the app's produce path. Pulled once per pacer iteration so
    /// the per-frame poke loop sees the live edited list without threading the
    /// panel through the produce call stack. Empty when nothing is enabled.
    ///
    /// v1.6.0 "Studio" Workstream C (C2/C3) — the Memory hex editor's frozen
    /// bytes and the Memory Compare RAM-Watch frozen entries are merged in here,
    /// so a freeze in either tool routes through the SAME post-frame raw-cheat
    /// overlay (the determinism contract holds; the no-freeze path is empty).
    #[must_use]
    pub fn enabled_raw_cheats(&self) -> Vec<crate::cheats::RawCheat> {
        let mut cheats = self.cheat_ui.enabled_raw_cheats();
        cheats.extend(self.memory_ui.freeze_cheats());
        cheats.extend(self.memory_compare_ui.freeze_cheats());
        cheats
    }

    /// v1.7.0 "Forge" Workstream A1 — drain the one-shot editing-tool writeback
    /// edits queued by the PPU panel (tile/CHR, palette, nametable) and the OAM
    /// panel. The app forwards these into the gated post-frame poke path
    /// (`EmuCore::debug_pokes`), where they are applied after the next frame
    /// under the SAME `emu.write` gate as the cheat pokes — a no-op under
    /// netplay / TAS replay/record / RA-hardcore. Empty when no edit is pending,
    /// so the no-edit path is byte-identical.
    #[must_use]
    pub fn take_debug_pokes(&mut self) -> Vec<crate::emu::DebugPoke> {
        let mut pokes = self.ppu_ui.take_pokes();
        pokes.extend(self.oam_ui.take_pokes());
        pokes.extend(self.cpu_ui.take_pokes());
        // v3.7.0 — the memory panel's PRG-ROM / CHR-ROM edits.
        pokes.extend(self.memory_ui.take_pokes());
        pokes
    }

    /// v3.7.0 (`T-HACK-BPS-RECORDER`) — whether the memory panel's "Save
    /// patch..." was clicked since the last call. The app answers it after the
    /// egui pass: it clones the session's recorder under a brief emu lock,
    /// drops the lock, and writes the files.
    pub const fn take_save_patch_request(&mut self) -> bool {
        self.memory_ui.take_save_patch_request()
    }

    /// v3.7.0 — the session recorder's state, for the ROM views.
    pub fn set_rom_patch_info(&mut self, info: RomPatchInfo) {
        self.memory_ui.set_rom_patch_info(info);
    }

    /// v1.0.0 (UX3 BUG-3) — re-apply the cheat panel's enabled Game Genie codes
    /// to `nes`. The app calls this after a Reset / Power-Cycle so the live core
    /// reflects the configured codes even when the Cheats panel is closed (the
    /// panel's own every-frame resync only runs while it is open). An empty
    /// enabled set clears the (already-empty) map — the no-cheat path stays
    /// byte-identical.
    pub fn reapply_genie_codes(&mut self, nes: &mut Nes) {
        self.cheat_ui.reapply_to_nes(nes);
    }

    /// v3.8.2 — whether the Cheats window was edited while its codes had to wait,
    /// and the app has still to [apply](Self::reapply_genie_codes) them.
    #[must_use]
    pub const fn genie_codes_wait(&self) -> bool {
        self.cheat_ui.codes_wait()
    }

    /// v3.8.2 — whether a movie or a netplay session has the console, whose program
    /// the Cheats window must then leave alone (`TAStudio` is known here).
    pub const fn set_timeline_owned(&mut self, owned: bool) {
        self.timeline_owned = owned;
    }

    /// v2.1.3 — set the loaded ROM's full-file (No-Intro) CRC32 for the Game
    /// Genie picklist's second match key (the `rom_crc_full` field).
    pub fn set_rom_crc_full(&mut self, crc: Option<u32>) {
        self.rom_crc_full = crc;
    }

    /// Set the loaded ROM's header-excluded CRC32 (the ROM-database editor + the
    /// Game Genie picklist key on this; the `rom_crc` field).
    pub fn set_rom_crc(&mut self, crc: Option<u32>) {
        self.rom_crc = crc;
        // v2.1.6 — a fresh ROM has fresh audio; clear the Audio Mixer scope
        // traces so a stale waveform from the previous game doesn't bleed in.
        self.audio_mixer_ui.reset_traces();
    }

    /// Returns `true` if the overlay currently wants the keyboard (i.e.
    /// the user is typing into a text input). The main app uses this to
    /// gate emulator input.
    #[must_use]
    pub fn wants_keyboard(&self) -> bool {
        self.visible && self.input_ui.is_capturing_keyboard()
    }

    /// v1.0.0 — whether egui currently wants keyboard or pointer input (a menu
    /// is open, a settings text field is focused, ...). The app uses this to
    /// gate emulator key input so clicking a menu / typing in a settings field
    /// does NOT also drive the NES controller. Unlike [`Self::wants_keyboard`]
    /// this is NOT gated on overlay visibility (the always-on shell is
    /// interactive even with the debugger closed).
    #[must_use]
    pub fn wants_egui_input(&self) -> bool {
        let ctx = self.state.egui_ctx();
        ctx.egui_wants_keyboard_input() || ctx.egui_wants_pointer_input()
    }

    /// v1.0.0 (BUG-1) — whether egui has requested a repaint (an animation, a
    /// hover, a click that mutated widget state, ...). The native window-event
    /// pump uses this to issue a `request_redraw` while the emulator is idle or
    /// paused, so the always-on shell keeps repainting on input even when the
    /// self-sustaining produce -> `EmuFrame` -> redraw heartbeat has stopped
    /// (the emu thread parks while paused and never sends `EmuFrame`). Without
    /// this, a "Resume" click in the menu would never be received.
    #[must_use]
    pub fn egui_wants_repaint(&self) -> bool {
        self.state.egui_ctx().has_requested_repaint()
    }

    /// v1.0.0 (BUG-5/6) — whether the shell is currently capturing interaction
    /// (an open menu / popup, or any modal window). The app folds this into its
    /// NES-key gate so dropping a menu and pressing arrows / Z / X / Enter does
    /// not also drive the controller (an open menu has no focused text widget,
    /// so [`Self::wants_egui_input`] alone misses it).
    #[must_use]
    pub fn shell_is_capturing(&self) -> bool {
        egui::Popup::is_any_open(self.state.egui_ctx())
    }

    /// Forward a winit window event into egui. Returns `true` if egui
    /// consumed the event (the main app should still pass keyboard input
    /// to the emulator for keys egui didn't claim).
    pub fn on_window_event(&mut self, window: &Window, event: &WindowEvent) -> bool {
        // v1.0.0 — ALWAYS feed the event into egui so the always-on shell (menu
        // bar / status bar / settings) stays interactive when the debugger
        // overlay is closed. The rebind-capture intercept stays gated on
        // visibility (the rebind modal only lives in the debugger panels).
        let response = self.state.on_window_event(window, event);
        if self.visible {
            // Intercept the next key press for the rebind modal if it's
            // listening — this captures keys that egui would have routed to
            // its own text widgets first.
            self.input_ui.maybe_capture(event);
        }
        response.consumed
    }

    /// Feed a `gilrs` event into the input rebind modal if it's listening
    /// for a gamepad-button capture. Called from the app's gamepad pump
    /// (native only — wasm32 has no gilrs runtime). No-op unless the modal
    /// is waiting on a pad slot.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn maybe_capture_gamepad(&mut self, event: &gilrs::EventType) {
        self.input_ui.maybe_capture_gamepad(event);
    }

    /// Return (and clear) whether the input rebind modal changed the
    /// config since the last poll. The app uses this to rebuild the live
    /// [`crate::input::InputState`] maps so a rebind takes effect
    /// immediately.
    pub fn take_input_bindings_dirty(&mut self) -> bool {
        self.input_ui.take_bindings_dirty()
    }

    /// v1.7.0 — return (and clear) the pending live-apply request from the
    /// settings panel. The app uses this to enable / disable the gfx NTSC
    /// post-pass and arm / free the running `Nes` rewind ring so those
    /// settings take effect immediately instead of after a restart. Other
    /// settings (present mode, sample rate, rewind capacity) are persisted
    /// only and are not represented here.
    pub fn take_settings_apply(&mut self) -> SettingsApply {
        self.settings_ui.take_apply()
    }

    /// v2.8.0 — push (or clear) the present-mode fallback warning shown
    /// beside the settings panel's present-mode selector. Called by the app
    /// once after gfx init when the configured mode was unsupported and the
    /// swapchain silently runs `Fifo` instead.
    pub fn set_present_mode_warning(&mut self, warning: Option<String>) {
        self.settings_ui.set_present_mode_warning(warning);
    }

    /// v1.4.0 Workstream C — push the loaded mapper's expansion-audio chip name
    /// (or `None`) so the Settings Audio tab shows the expansion-channel volume
    /// slider only for boards that actually have on-cart audio.
    pub fn set_expansion_audio_chip(&mut self, chip: Option<&'static str>) {
        self.settings_ui.set_expansion_audio_chip(chip);
    }

    /// v1.7.0 "Forge" H3 — populate the Settings Audio tab's output-device
    /// picker with the enumerated device names. Pushed once by the app at
    /// startup (cpal host enumeration is native-only).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_audio_output_devices(&mut self, names: Vec<String>) {
        self.settings_ui.set_audio_output_devices(names);
    }

    /// v2.8.0 Phase 0 — push the latest performance snapshot (produced /
    /// presented / produce-cost interval stats + audio health) for the
    /// Performance panel. Called from the app's pacer alongside
    /// [`Self::set_fps`].
    pub fn set_perf_view(&mut self, view: crate::perf::PerfView) {
        self.perf_ui.set_view(view);
    }

    /// v3.4.0 — whether a panel will read the view [`Self::set_perf_view`]
    /// stores: the Performance panel shows it, and the Latency Oracle reads
    /// its render-work and present-latency series. With both closed the app
    /// skips building the view, which sorts every stats window; the panel
    /// keeps the last view it was given and is refreshed on the first produced
    /// frame after it opens.
    #[must_use]
    pub const fn perf_view_wanted(&self) -> bool {
        self.show_perf || self.show_latency
    }

    /// v2.8.0 — whether the Perf panel's "Logging" checkbox is set. The app
    /// polls this each housekeeping pass to start/stop its `PerfLogger`.
    /// Native-only (file logging needs a filesystem).
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub const fn perf_logging_enabled(&self) -> bool {
        self.perf_ui.logging
    }

    /// v2.8.0 — push the perf-logging status line (destination path or
    /// error) shown under the Perf panel's "Logging" checkbox.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_perf_log_note(&mut self, note: Option<String>) {
        self.perf_ui.set_log_note(note);
    }

    /// v1.5.0 "Lens" Workstream H7 — force perf logging on (the
    /// `RUSTYNES_PERF_LOG` env hook for the scripted perf-capture gate).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn force_perf_logging(&mut self) {
        self.perf_ui.force_logging();
    }

    /// v2.3.0 — push the latest netplay status snapshot for the panel + the
    /// top-toolbar HUD to render. Called from the app's pacer alongside
    /// [`Self::set_fps`] / [`Self::set_movie_status`].
    pub fn set_netplay_status(&mut self, status: NetplayStatusView) {
        self.netplay_ui.set_status(status);
    }

    /// v2.3.0 — return (and clear) the pending netplay host/join/leave request
    /// the user clicked in the netplay panel. The app acts on it by driving
    /// its `NetplayUi` (`start_host` / `start_join` / leave).
    pub fn take_netplay_request(&mut self) -> Option<NetplayRequest> {
        self.netplay_ui.take_request()
    }

    /// v2.7.0 — push the latest `RetroAchievements` status snapshot for the
    /// panel + the top-toolbar HUD (points / rich-presence / trackers / unlock
    /// toasts) to render. Called from the app's pacer alongside
    /// [`Self::set_fps`]. Also latches the hardcore-active flag that gates the
    /// Memory panel.
    pub fn set_cheevos_status(&mut self, status: CheevosStatusView) {
        self.hardcore_active = status.enabled && status.hardcore;
        self.cheevos_ui.set_status(status);
    }

    /// v3.4.0 — latch hardcore directly (the app calls this the moment the
    /// player switches hardcore on, before the next status push).
    pub const fn set_hardcore_active(&mut self, active: bool) {
        self.hardcore_active = active;
    }

    /// v3.4.0 (`T-RA-HARDCORE`) — the `show_*` flag of every window RA's
    /// hardcore rules forbid. RA: "Memory editors, debuggers, and/or
    /// scripting/TAS/recorded input playback are strictly prohibited", and
    /// "Cheats are disabled" (compliance requirements, section B). That is:
    ///
    /// - the chip inspectors (CPU/disassembly, PPU, OAM, APU, mapper, trace
    ///   logger, watch/breakpoints, event viewer) and the Lua console;
    /// - the memory viewer/editor and Memory Compare (RAM search);
    /// - the pixel / audio provenance and HD-pixel inspectors (they name the
    ///   tile, sprite or channel behind what is on screen);
    /// - the Cheats panel, `TAStudio`, `BasicBot`, the latency oracle, the RAM
    ///   atlas and the divergence tool (they edit input, drive the emulator
    ///   with generated input, or snapshot and restore it).
    ///
    /// The HD-pixel inspector (`hd-pack`) and the divergence tool
    /// (`debug-hooks`) exist only in some builds, so they are closed beside
    /// this list, in [`Self::close_hardcore_forbidden_panels`].
    ///
    /// Left open: the NSF player and the header editor (no game state), and
    /// every settings, input, netplay, performance, ROM-information,
    /// documentation and achievement window.
    fn hardcore_forbidden_panels(&mut self) -> [&mut bool; 18] {
        [
            &mut self.show_cpu,
            &mut self.show_ppu,
            &mut self.show_oam,
            &mut self.show_apu,
            &mut self.show_memory,
            &mut self.show_memory_compare,
            &mut self.show_mapper,
            &mut self.show_trace,
            &mut self.show_watch,
            &mut self.show_events,
            &mut self.show_script,
            &mut self.show_provenance,
            &mut self.show_audio_provenance,
            &mut self.show_cheat,
            &mut self.show_tas,
            &mut self.show_basic_bot,
            &mut self.show_latency,
            &mut self.show_atlas,
        ]
    }

    /// v3.4.0 — close every window [`Self::hardcore_forbidden_panels`] names
    /// while hardcore is active. Called at the top of both panel dispatches,
    /// so a forbidden window never renders a frame in hardcore however it was
    /// opened (menu, hotkey, a script load, a detached OS window, or a window
    /// left open when hardcore was switched on). A detached one is then
    /// orphaned and reattached by the existing `render_detached_body` check.
    fn close_hardcore_forbidden_panels(&mut self) {
        if !self.hardcore_active {
            return;
        }
        for open in self.hardcore_forbidden_panels() {
            *open = false;
        }
        #[cfg(all(not(target_arch = "wasm32"), feature = "hd-pack"))]
        {
            self.show_hd_pixel = false;
        }
        #[cfg(feature = "debug-hooks")]
        {
            self.show_divergence = false;
        }
    }

    /// v1.5.0 "Lens" Workstream I7 — a compact `RetroAchievements` status line
    /// for the always-on status bar (relocated from the retired `` ` `` overlay
    /// HUD). `None` unless the feature is enabled AND a user is logged in (so the
    /// status bar stays clean for everyone not using RA). Format:
    /// `"RA <unlocked>/<total> (<points> pts)[ HARDCORE]"`. The trailing
    /// `HARDCORE` token is what the status bar keys its gold tint on.
    #[must_use]
    pub fn ra_status_line(&self) -> Option<String> {
        let s = self.cheevos_ui.status();
        if !s.enabled || !s.logged_in {
            return None;
        }
        let mut line = format!("RA {}/{} ({} pts)", s.unlocked, s.total, s.points_unlocked);
        if s.hardcore {
            line.push_str(" HARDCORE");
        }
        Some(line)
    }

    /// v1.7.0 "Forge" beta.5 (#55) — the LONG-FORM `RetroAchievements` status
    /// line for the status bar, carrying the rich read-out the retired `` ` ``
    /// toolbar HUD used to show: the display name + session score, the
    /// unlocked/total count, the hardcore flag, an optional rich-presence
    /// string, and any active leaderboard trackers. The backtick key toggles
    /// the status bar between this and the compact [`Self::ra_status_line`].
    /// `None` under the same conditions (feature off / not logged in). The
    /// trailing `HARDCORE` token is preserved so the status bar keeps keying its
    /// gold tint on it.
    #[must_use]
    pub fn ra_status_long(&self) -> Option<String> {
        use std::fmt::Write as _;
        let s = self.cheevos_ui.status();
        if !s.enabled || !s.logged_in {
            return None;
        }
        let mut line = format!(
            "RA {} - {} pts - {}/{}",
            s.display_name, s.score, s.unlocked, s.total
        );
        if !s.rich_presence.is_empty() {
            let _ = write!(line, " - {}", s.rich_presence);
        }
        for tr in &s.trackers {
            let _ = write!(line, " - LB {tr}");
        }
        if s.hardcore {
            line.push_str(" HARDCORE");
        }
        Some(line)
    }

    /// v1.7.0 "Forge" beta.5 (#55) — a compact netplay status line for the
    /// status bar (relocated from the retired `` ` `` toolbar HUD): the peer
    /// role + smoothed ping + current frame, with rollback / stall annotations.
    /// `None` while no session is active or connecting (so the status bar stays
    /// clean for single-player). Mirrors the format the old HUD used.
    #[must_use]
    pub fn netplay_status_line(&self) -> Option<String> {
        use std::fmt::Write as _;
        let net = self.netplay_ui.status();
        match net.phase {
            NetplayPhaseView::Idle => None,
            NetplayPhaseView::Connecting => Some("NET connecting".to_string()),
            NetplayPhaseView::Error => Some("NET error".to_string()),
            NetplayPhaseView::InGame => {
                let ping = net
                    .ping_ms
                    .map_or_else(|| "-".to_string(), |ms| format!("{ms}ms"));
                let mut s = format!(
                    "NET {} {ping} f{}",
                    if net.is_host { "P1" } else { "P2" },
                    net.current_frame
                );
                if net.rolled_back {
                    let _ = write!(s, " rb{}", net.resimulated_frames);
                }
                if net.stalled {
                    s.push_str(" stall");
                }
                Some(s)
            }
            NetplayPhaseView::Spectating => {
                let mut s = format!("NET spectate f{}", net.current_frame);
                if net.spectator_pending > 0 {
                    let _ = write!(s, " +{}", net.spectator_pending);
                }
                Some(s)
            }
        }
    }

    /// v2.7.0 — return (and clear) the pending RA login/logout/hardcore request
    /// the user triggered in the cheevos panel. The app acts on it by driving
    /// its `RaSession` (the feature-gated `RetroAchievements` session).
    pub fn take_cheevos_request(&mut self) -> Option<CheevosRequest> {
        self.cheevos_ui.take_request()
    }

    /// v1.0.0 — open a tool panel (Cheats / Settings / Netplay / Cheevos /
    /// Perf / Input) by setting its `show_*` flag. The tool panels render as
    /// floating windows whether or not the deep debugger overlay is toggled on
    /// (the menu bar surfaces them directly).
    pub fn open_panel(&mut self, panel: ToolPanel) {
        match panel {
            ToolPanel::Cheats => self.show_cheat = true,
            ToolPanel::Settings => self.show_settings = true,
            ToolPanel::Netplay => self.show_netplay = true,
            ToolPanel::Cheevos => self.show_cheevos = true,
            ToolPanel::Perf => self.show_perf = true,
            ToolPanel::Input => self.show_input = true,
            ToolPanel::GameDb => self.show_game_db = true,
            ToolPanel::RomInfo => self.show_rom_info = true,
            ToolPanel::LatencyOracle => self.show_latency = true,
            ToolPanel::RamAtlas => self.show_atlas = true,
            #[cfg(feature = "debug-hooks")]
            ToolPanel::DivergenceLens => self.show_divergence = true,
            ToolPanel::PixelProvenance => self.show_provenance = true,
            ToolPanel::AudioProvenance => self.show_audio_provenance = true,
            ToolPanel::InputDisplay => self.show_input_display = true,
            ToolPanel::Replay => self.show_replay = true,
            #[cfg(not(target_arch = "wasm32"))]
            ToolPanel::GhostRace => self.show_race = true,
            ToolPanel::BasicBot => self.show_basic_bot = true,
            ToolPanel::AudioMixer => self.show_audio_mixer = true,
            ToolPanel::TasStudio => self.show_tas = true,
            ToolPanel::HdPixelInspector => {
                #[cfg(all(not(target_arch = "wasm32"), feature = "hd-pack"))]
                {
                    self.show_hd_pixel = true;
                }
            }
        }
    }

    /// Push the live "Input Display" snapshot (built by the app each frame from
    /// its host-side input state: the standard pads + the active expansion
    /// device). Frontend-only; no core touch (v1.7.0 "Forge" beta.5, #51; née
    /// `set_input_miniatures`).
    pub fn set_input_display(&mut self, snap: MiniaturesSnapshot) {
        self.input_display = snap;
    }

    /// v1.5.0 "Lens" Workstream I10 — open the in-app Documentation browser
    /// (Help -> Documentation). Native-only.
    #[cfg(not(target_arch = "wasm32"))]
    pub const fn open_documentation(&mut self) {
        self.show_documentation = true;
    }

    /// v1.5.0 I10 — whether the Documentation window is open. The app folds this
    /// into its NES-key gate so typing into the doc search box doesn't drive the
    /// controller. Native-only.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub const fn documentation_open(&self) -> bool {
        self.show_documentation
    }

    /// v1.5.0 A4 — whether the HD-pack pixel inspector window is open. Native +
    /// `hd-pack` only.
    #[cfg(all(not(target_arch = "wasm32"), feature = "hd-pack"))]
    #[must_use]
    pub const fn hd_pixel_open(&self) -> bool {
        self.show_hd_pixel
    }

    /// v1.5.0 A4 — clone the HD-pack pixel-inspector state out so the app can
    /// render the panel in its egui `extra` closure (the panel needs the
    /// compositor + per-frame snapshots the app owns, so its render lives in
    /// `app.rs`, borrow-disjoint from the debugger's own `render_shell` pass).
    #[cfg(all(not(target_arch = "wasm32"), feature = "hd-pack"))]
    #[must_use]
    pub fn hd_pixel_state(&self) -> hd_pixel_panel::HdPixelPanelState {
        self.hd_pixel_ui.clone()
    }

    /// v1.5.0 A4 — write the HD-pack pixel-inspector state + open flag back after
    /// the app rendered the panel against a clone.
    #[cfg(all(not(target_arch = "wasm32"), feature = "hd-pack"))]
    pub fn set_hd_pixel_state(&mut self, state: hd_pixel_panel::HdPixelPanelState, open: bool) {
        self.hd_pixel_ui = state;
        self.show_hd_pixel = open;
    }

    /// v1.0.0 — open a chip-inspection panel (CPU / PPU / OAM / APU / Memory /
    /// Mapper) AND make the deep overlay visible (the chip panels only render
    /// when the overlay is visible, since they need `&mut Nes`).
    pub fn open_chip_panel(&mut self, panel: ChipPanel) {
        self.visible = true;
        match panel {
            ChipPanel::Cpu => self.show_cpu = true,
            ChipPanel::Ppu => self.show_ppu = true,
            ChipPanel::Oam => self.show_oam = true,
            ChipPanel::Apu => self.show_apu = true,
            ChipPanel::Memory => self.show_memory = true,
            ChipPanel::MemoryCompare => self.show_memory_compare = true,
            ChipPanel::Mapper => self.show_mapper = true,
            ChipPanel::Trace => self.show_trace = true,
            ChipPanel::Watch => self.show_watch = true,
            ChipPanel::Events => self.show_events = true,
            ChipPanel::Nsf => self.show_nsf = true,
            ChipPanel::Script => self.show_script = true,
            #[cfg(not(target_arch = "wasm32"))]
            ChipPanel::HeaderEditor => self.show_header_editor = true,
        }
    }

    /// Populate the NSF player panel's metadata (called when an NSF is loaded).
    pub fn set_nsf_metadata(&mut self, title: String, artist: String, copyright: String) {
        self.nsf_ui.set_metadata(title, artist, copyright);
    }

    /// Mutable access to the Lua console state (the `App` feeds it log/status
    /// and polls its action each pump).
    pub fn script_panel(&mut self) -> &mut script_panel::ScriptPanelState {
        &mut self.script_ui
    }

    /// v2.3.3 — cheap, emulator-free test for "does the per-frame pump actually
    /// need `&mut Nes` this frame?"
    ///
    /// [`Self::pump_watchpoints`] used to be called on EVERY redraw with the
    /// emulator mutex taken unconditionally, before establishing whether
    /// anything needed it. At 120 Hz against a producer that holds the mutex
    /// for a whole produce (~9.7 ms at the shipped `run_ahead = 2`), that was
    /// measured as the dominant source of winit-thread lock contention:
    /// `rlock` p95 8.7 ms against an 8.334 ms refresh period, which is enough
    /// to miss the refresh — see `docs/performance.md` v2.3.3 F12.
    ///
    /// Every term below is a debugger-side flag; none touches the emulator.
    /// Deliberately CONSERVATIVE: it answers "possibly needs the emulator", so
    /// a false positive costs one lock and a false negative is what must not
    /// happen. `logs` and `recordings` are what make the disarming pass safe to
    /// skip. `script` is what a running Lua script needs of the same logs.
    #[must_use]
    pub fn wants_emu_pump(&self, script: LogNeeds) -> bool {
        let own = self.log_needs();
        self.recordings.owed(self.open_recordings())
            || own != LogNeeds::default()
            || self.logs.owed(own.or(script))
            || self.callstack.step_pending()
            || self.profiling()
    }

    /// v3.8.2 — the per-frame logs the debugger's open windows and a pending step
    /// need.
    #[must_use]
    pub fn log_needs(&self) -> LogNeeds {
        LogNeeds {
            exec: self.watch_ui.needs_exec_log()
                || self.callstack.wants_exec_log(self.show_cpu)
                || self.access_counter.wants_exec_log(),
            access: self.watch_ui.needs_access_log()
                || self.memory_ui.wants_access_log()
                || self.access_counter.wants_access_log(),
            interrupt: self.callstack.wants_interrupt_log(self.show_cpu),
        }
    }

    /// v3.8.2 (S3.5) — the windows that own a recording, open or not.
    ///
    /// EVERY window whose `show` switches something on in the core that goes on
    /// after the window is closed must be here, and `Recordings::settle` must
    /// switch it off.
    const fn open_recordings(&self) -> recordings::Open {
        recordings::Open {
            cpu: self.show_cpu,
            events: self.show_events || self.show_ppu,
            trace: self.show_trace,
            memory: self.show_memory,
            watch: self.show_watch,
            provenance: self.show_provenance,
            audio_provenance: self.show_audio_provenance,
        }
    }

    /// v3.8.2 (S3.5) — stop the recordings of windows closed since the last call.
    /// Called wherever the core is at hand and a window may just have closed: at
    /// the end of both panel passes, and by the pump after the next frame.
    fn settle_recordings(&mut self, nes: &mut Nes) {
        let open = self.open_recordings();
        self.memory_ui.set_window_open(open.memory);
        self.access_counter.set_window_open(open.memory);
        self.watch_ui.set_window_open(open.watch);
        self.recordings.settle(open, nes, &mut self.callstack);
    }

    /// v3.7.4 DB-3: a running profile (or a pressed profiler button) keeps
    /// the per-frame pump alive.
    #[cfg(feature = "guest-profiler")]
    fn profiling(&self) -> bool {
        self.callstack.profiling() || self.callstack.profiler_button_pending()
    }

    #[cfg(not(feature = "guest-profiler"))]
    #[allow(clippy::unused_self)]
    const fn profiling(&self) -> bool {
        false
    }

    /// v1.6.0 "Studio" Workstream C — drive the per-frame observational debug
    /// pumps: the Watch panel's breakpoint / watchpoint / trace replay (C1/C4)
    /// and the Memory hex editor's access-type heatmap (C2). Called by `App`
    /// after a frame is produced, under the emu lock, exactly like the Lua
    /// engine's `on_frame`. Purely observational (it only reads `nes`), so
    /// determinism is unaffected.
    ///
    /// `script` is what a running Lua script needs of the per-frame logs, which
    /// this switches for both (v3.8.2).
    pub fn pump_watchpoints(&mut self, nes: &mut Nes, script: LogNeeds) {
        self.settle_recordings(nes);
        // v2.4.0 item B — did the emulator jump somewhere else on its timeline
        // since the last frame? Checked here rather than at each call site that
        // could cause one, because two of the four cannot be reached from a call
        // site at all: the wasm load-state path restores inside a `spawn_local`
        // task holding only a cloned handle, and rewind happens entirely inside
        // the core. v2.3.9 patched the two that WERE reachable and recorded that
        // it had covered one case of four.
        self.sync_timeline(nes.timeline_generation());
        // Refresh the hex-editor heatmap from THIS frame's access log first
        // (before `watch_ui.pump` re-arms the flag for the next frame).
        self.memory_ui.refresh_heatmap(nes);
        // v1.7.0 "Forge" Workstream C — fold this frame's exec / access /
        // interrupt logs into the call-stack tracker (C1) and the per-address
        // access counter (C2) BEFORE `watch_ui.pump` re-arms the logs for the
        // next frame. Purely observational (they only read `nes`).
        self.callstack.replay_frame(nes);
        // v3.7.4 DB-3: the guest profiler rides the same per-frame pump.
        #[cfg(feature = "guest-profiler")]
        self.callstack.profile_frame(nes);
        self.access_counter.replay_frame(nes);
        // A satisfied step request pauses emulation (handled by `App`); the
        // pause edge is taken there via `take_step_satisfied`.
        self.watch_ui.pump(nes);
        // Switch the logs for the NEXT frame, once, to what their readers need and
        // no more. Each consumer used to switch on its own, and none could switch
        // the execution or interrupt log off, because another might want it: a CPU
        // window opened once left both on, and with them this pump, for the rest
        // of the session (v3.8.2).
        self.switch_logs(nes, script);
    }

    /// Switch the core's per-frame logs to what the debugger's windows and a running
    /// script need, and remember it: a later [`Self::wants_emu_pump`] compares. For
    /// this overlay's pump and for `App::pump_scripts`, which used to switch them
    /// past it; a script that was then unloaded could leave a log on for good.
    pub fn switch_logs(&mut self, nes: &mut Nes, script: LogNeeds) {
        self.logs.set(self.log_needs().or(script), nes);
    }

    /// v1.7.0 "Forge" Workstream C (C1) — whether a debugger step request
    /// (step-over / step-out / run-to-NMI/IRQ) is in flight. While `true` the
    /// app keeps the emulator running frame-by-frame until it is satisfied.
    #[must_use]
    pub const fn step_pending(&self) -> bool {
        self.callstack.step_pending()
    }

    /// v1.7.0 "Forge" Workstream C (C1) — take the "step request satisfied this
    /// frame" edge (resets it). The app pauses emulation when this is `true`.
    pub fn take_step_satisfied(&mut self) -> bool {
        self.callstack.take_satisfied()
    }

    /// v1.7.0 "Forge" Workstream C (C1) — queue a "step scanline" / "step frame"
    /// verb that the app drives by advancing exactly one scanline / frame.
    /// (Step-over / step-out / run-to-NMI/IRQ are queued from the CPU panel's
    /// Call Stack section.)
    pub fn request_step(&mut self, req: callstack::StepRequest) {
        self.callstack.request_step(req);
    }

    /// v1.7.0 "Forge" Workstream C (C1/C2) — drop the call stack + zero the
    /// access counters, where the reconstructed state would be stale.
    ///
    /// Called on **reset**, **power-cycle**, and (v2.3.9) every **ROM
    /// transition**, via [`Self::clear_rom_bound_analysis`].
    ///
    /// # Not called on a save-state load, and that is a known gap
    ///
    /// This doc comment used to list "save-state load" among the callers. It was
    /// never one: neither `nes.restore` site in `app.rs` calls this, so a loaded
    /// state keeps a shadow call stack built for the abandoned timeline and an
    /// `uninit_read` flag set from writes the restored RAM may already contain.
    ///
    /// The claim is corrected here rather than the call added, deliberately.
    /// Patching the two sites that happen to be reachable would repeat the v2.3.6
    /// provenance mistake of fixing the call site a report named instead of the
    /// mechanism: the wasm load path restores inside a `spawn_local` task holding
    /// only a cloned `EmuHandle`, with no `&mut self` to reach the overlay
    /// through, and rewind and netplay rollback jump the timeline without passing
    /// through either site at all. The mechanism-level fix is for the consumers to
    /// notice the discontinuity themselves; it is scoped in the v2.3.9 plan and
    /// not built here. Until then this comment states what is true.
    pub fn reset_debug_telemetry(&mut self) {
        self.callstack.clear();
        self.access_counter.reset();
    }

    /// v2.4.0 item B — clear timeline-bound telemetry when the core has jumped.
    ///
    /// Takes the generation rather than the `Nes` so it can be tested without
    /// constructing an emulator, and so the one comparison lives in one place.
    ///
    /// The first observation ADOPTS the current value instead of treating it as a
    /// change. Otherwise every ROM load would clear telemetry twice — once via
    /// `clear_rom_bound_analysis` and once here — which is harmless but makes the
    /// two mechanisms indistinguishable when debugging which of them fired.
    ///
    /// Only the telemetry that is *reconstructed from a run* is cleared. Watch
    /// lists, breakpoints and the source map are user-authored and survive, under
    /// the same rule v2.3.9 settled for ROM transitions: derived output is
    /// discarded, user-authored input is kept. A timeline jump is a weaker event
    /// than a cartridge change, so it can only ever clear a subset of what that
    /// hook does — never more.
    pub fn sync_timeline(&mut self, generation: u64) {
        if self.timeline.observe(generation) {
            self.reset_debug_telemetry();
        }
    }

    /// v1.7.0 "Forge" Workstream C (C3) — load a ca65/cc65 `.dbg` file's `text`
    /// into the source-line map, recording a status line. The `name` is for the
    /// status message only. Display-only; never touches the core.
    pub fn load_source_map(&mut self, name: &str, text: &str) {
        let mapped = self.source_map.load_dbg(text);
        self.source_map_status = Some(format!("{name}: {mapped} addresses mapped"));
    }

    /// v1.7.0 "Forge" Workstream C (C3) — drop the loaded `.dbg` source map.
    pub fn clear_source_map(&mut self) {
        self.source_map.clear();
        self.source_map_status = Some("source map cleared".to_owned());
    }

    /// v1.0.0 — force the deep overlay visible (used when opening a chip panel
    /// from the menu so its window actually renders).
    pub const fn force_visible(&mut self) {
        self.visible = true;
    }

    /// v1.7.1 — `true` while ANY chip-inspection panel (the windows that need a
    /// live `&mut Nes` and only render when the overlay is visible) is open.
    ///
    /// This is the predicate the overlay's visibility tracks: the deep overlay
    /// is "visible" exactly when at least one of these panels is open. With the
    /// `~`/backtick toggle and the standalone debugger toolbar both removed
    /// (v1.7.0 "Forge" beta.5, #55), opening a chip panel is the only thing that
    /// shows the overlay, so closing the last one must hide it again — otherwise
    /// `self.visible` would latch on forever and permanently engage the heavier
    /// lock-holding render branch (see `recompute_visible`).
    ///
    /// EVERY chip `show_*` flag drawn by `chip_panels` must be listed
    /// here; add a new one's flag when you add a new chip panel.
    #[must_use]
    pub const fn any_chip_panel_open(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        let header_editor = self.show_header_editor;
        #[cfg(target_arch = "wasm32")]
        let header_editor = false;
        chip_panels_open(
            self.show_cpu,
            self.show_ppu,
            self.show_oam,
            self.show_apu,
            self.show_memory,
            self.show_memory_compare,
            self.show_mapper,
            self.show_trace,
            self.show_watch,
            self.show_events,
            self.show_nsf,
            self.show_script,
            header_editor,
        )
    }

    /// v1.7.1 — re-derive overlay visibility from the live chip-panel state so it
    /// accurately reflects "is any chip panel currently open." Called once per
    /// frame at the top of [`Self::render`] / [`Self::render_shell`], BEFORE the
    /// egui pass that may toggle the `show_*` flags. A panel closed via its
    /// window X (which clears its `show_*` flag during the egui pass) therefore
    /// drops `visible` back to `false` on the next frame, releasing the
    /// lock-holding render branch in `app.rs` (`dbg_visible` / `needs_nes`).
    const fn recompute_visible(&mut self) {
        self.visible = self.any_chip_panel_open();
    }

    /// v1.0.0 — whether any tool panel that needs `&mut Nes` is currently open.
    /// The render path uses this to take the locked branch (which passes a real
    /// `nes` to the egui pass) even when the deep overlay is off.
    ///
    /// **v1.5.0 "Lens" Workstream I6** — this is the single predicate that
    /// gates the locked branch, so EVERY `nes`-reading tool panel in
    /// `tool_panels` must be listed here or it silently fails to open
    /// standalone (it would only render while another `nes`-reading panel
    /// happened to be open, then vanish when that one closed). Today the
    /// `nes`-reading tool panels are **Cheats** (`show_cheat`), the
    /// **ROM Database** editor (`show_game_db`), and the read-only **ROM Info**
    /// browser (`show_rom_info`), the **Pixel Provenance** inspector
    /// (`show_provenance`), and the **Latency Oracle** (`show_latency`). If you
    /// add another panel that
    /// takes `&Nes` / `&mut Nes` in `tool_panels`, add its `show_*` flag here too.
    #[must_use]
    pub const fn any_nes_tool_open(&self) -> bool {
        self.show_cheat
            || self.show_game_db
            || self.show_rom_info
            || self.show_provenance
            || self.show_audio_provenance
            || self.show_latency
            || self.show_atlas
    }

    /// Whether the **Pixel Provenance** inspector is open.
    ///
    /// The winit mouse handler asks so it can turn a click on the game view into
    /// a pinned pixel — and only while the panel is open, so a click costs
    /// nothing (and pins nothing) for every other user.
    #[must_use]
    pub const fn provenance_open(&self) -> bool {
        self.show_provenance
    }

    /// Pin the NES pixel the user clicked on the game view (v2.3.6 workstream 0,
    /// defect 2).
    ///
    /// Routed through the overlay rather than threaded into `tool_panels`'
    /// signature because the click arrives from winit, outside any egui pass.
    pub const fn set_provenance_pick(&mut self, x: u16, y: u16) {
        self.provenance_ui.set_pick(x, y);
    }

    /// Build the egui UI for this frame (the deep-overlay path: chip panels +
    /// tool panels, all with a live `nes`). Used by [`Self::render`] and by
    /// [`Self::render_shell`] when the overlay is visible.
    fn ui(&mut self, ui: &egui::Ui, nes: &mut Nes, config: &mut Config) {
        self.chip_panels(ui, nes);
        self.tool_panels(ui.ctx(), Some(nes), config);
    }

    /// v2.3.0 "Datum II" — render ONE detached tool panel into its own OS window.
    ///
    /// Called by [`crate::detached::DetachedManager::render_ui`] with that
    /// window's own egui `Ui`. It sets the thread-local render target to `target`
    /// for the duration (via `DetachTargetGuard`, restored on drop), then re-runs
    /// the SAME panel dispatch the main window uses: `detachable_window` paints
    /// only the matching panel, while every non-detachable panel and the
    /// `RetroAchievements` HUD is suppressed by the `main_pass` gate in
    /// `chip_panels` / `tool_panels`. Because the dispatch is re-run
    /// fresh in this window's own frame, the panel's `&mut Nes` borrow is valid here
    /// with no stashed closure and no `unsafe`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn render_detached_body(
        &mut self,
        ui: &mut egui::Ui,
        target: &'static str,
        mut nes: Option<&mut Nes>,
        config: &mut Config,
    ) {
        // v3.8.2 — file work is queued, not done, from here on (`after_ui`).
        #[cfg(not(target_arch = "wasm32"))]
        let _pass = crate::after_ui::UiPass::enter();
        let _guard = DetachTargetGuard::new(target);
        // v2.3.0 — this window has its OWN egui context, created bare. Apply the
        // same theme, UI zoom, and locale the main window applies each frame (see
        // `render_shell`) so the detached panel's background fill, widget colours,
        // scaling, and text match the docked panel instead of egui's raw defaults —
        // the fix for "shading / colouring / layout not maintained once detached".
        //
        // `apply_theme` rebuilds a whole `Visuals` and calls `set_visuals`, so it
        // is gated on an actual change exactly as `render_shell` gates it: the
        // theme is per-window state here, tracked in `detached_themes`, because
        // each detached context needs its own first-apply even when the main
        // window's cached theme is already current.
        let ctx = ui.ctx().clone();
        if self.detached_themes.get(target) != Some(&config.ui.theme) {
            crate::ui_shell::apply_theme(&ctx, config.ui.theme);
            self.detached_themes.insert(target, config.ui.theme);
        }
        // Both of these are no-ops when the value is unchanged, so they are cheap
        // to call unconditionally (matching `render_shell`).
        ctx.set_zoom_factor(config.ui.clamped_zoom_factor());
        crate::i18n::set_locale(config.ui.locale);
        if let Some(n) = nes.as_deref_mut() {
            self.chip_panels(&*ui, n);
        }
        self.tool_panels(ui.ctx(), nes, config);

        // Orphan check: if the hosted panel never painted, its `show_*` flag was
        // cleared while detached (ROM load clears `show_tas`; hardcore mode
        // suppresses the Memory panels), so nothing else would ever drop it from
        // the detached set. Reattach it — `App::reconcile_detached` closes the now
        // unwanted OS window on the next iteration.
        if !DetachTargetGuard::painted() {
            self.detached_panels.remove(target);
            self.detached_themes.remove(target);
        }
    }

    /// The set of tool-panel ids the user has detached to their own OS window
    /// (v2.3.0). `App` reconciles this against the live
    /// [`crate::detached::DetachedManager`] each iteration.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn detached_panels(&self) -> &std::collections::HashSet<&'static str> {
        &self.detached_panels
    }

    /// Mutable access to the detached-panel set so `App` can reattach a panel when
    /// its OS window is closed (v2.3.0).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn detached_panels_mut(&mut self) -> &mut std::collections::HashSet<&'static str> {
        &mut self.detached_panels
    }

    /// v1.0.0 — the chip-inspection UI: the CPU / PPU / OAM / APU / Memory /
    /// Mapper windows. These all read `&mut Nes` and only render when the deep
    /// overlay is visible. v1.7.0 "Forge" beta.5 (#55) removed the toolbar HUD
    /// that this used to draw first.
    fn chip_panels(&mut self, root_ui: &egui::Ui, nes: &mut Nes) {
        // v3.4.0 — RA hardcore: close every forbidden window before any of
        // them can render (see `close_hardcore_forbidden_panels`).
        self.close_hardcore_forbidden_panels();
        // v3.8.2 — a window opened since the last pass is settled before it draws,
        // so that the Memory window never shows access counts from before it was
        // closed; the ones closed in this pass are settled at its end.
        self.settle_recordings(nes);
        // v1.7.0 "Forge" beta.5 (#55) — `root_ui` is now read-only here: with the
        // `debugger_top` toolbar panel removed, the chip windows all render via
        // `ctx` (floating windows), so only the context handle is needed.
        let ctx = root_ui.ctx().clone();
        let ctx = &ctx;
        // v2.3.0 "Datum II" — in a detached render pass only the target panel may
        // draw (routed through `detachable_window`, which self-filters by id); the
        // non-detachable chip panels below render only in the main-window pass so
        // they never leak into another panel's OS window.
        let main_pass = current_detach_target().is_none();
        // v1.7.0 "Forge" beta.5 (#55) — the `debugger_top` toolbar HUD was
        // removed: every panel now opens from the always-on menu bar, and the
        // live read-outs it carried (frame/cycle, fps, movie/disk/netplay
        // status, and the RetroAchievements line) are all surfaced in the
        // bottom status bar instead. The freed backtick (`` ` ``) key now
        // toggles the status-bar RA display between its compact and long-form
        // variants (see `App`'s `SysAction::ToggleDebug` + `UiShell::ra_detail`).
        //
        // What follows is the chip-inspector window dispatch (each renders only
        // while its `show_*` flag is set + the overlay is visible).
        // v1.3.0 Workstream C — the per-panel toggle checkboxes had already been
        // removed; opening every panel from the menu bar (Debug menu for chip
        // inspectors, Tools menu for Cheats / Netplay / Perf / ROM Database /
        // ...) is now the only path; the read-outs moved to the status bar.

        if self.show_cpu {
            // v1.7.0 "Forge" Workstream C — the CPU panel also renders the Call
            // Stack section (C1) + source-line annotations (C3); a clicked step
            // verb is queued on the tracker. v2.3.0 — detachable, so no `main_pass`
            // gate: `detachable_window` self-filters by the render target.
            let step = cpu_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_cpu,
                &mut self.cpu_ui,
                nes,
                &self.symbols,
                self.symbols_status.as_deref(),
                &self.callstack,
                &self.source_map,
                self.source_map_status.as_deref(),
            );
            if let Some(req) = step {
                self.callstack.request_step(req);
            }
            // v3.7.4 DB-3: a profiler button takes effect now, paused or not.
            #[cfg(feature = "guest-profiler")]
            self.callstack.apply_profiler_request(nes);
        }
        if self.show_ppu {
            ppu_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_ppu,
                &mut self.ppu_ui,
                nes,
            );
        }
        if self.show_oam {
            oam_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_oam,
                &mut self.oam_ui,
                nes,
            );
        }
        // v1.7.0 "Forge" Workstream A2 — Cartridge Info / header editor. Edits a
        // ROM file on disk (not `nes`), so it needs no emulator borrow.
        #[cfg(not(target_arch = "wasm32"))]
        if self.show_header_editor {
            header_editor::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_header_editor,
                &mut self.header_editor_ui,
            );
        }
        if self.show_apu {
            apu_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_apu,
                &mut self.apu_ui,
                nes,
            );
        }
        // v2.3.0 — allow the Memory panel in a detached pass ONLY when NOT in
        // hardcore mode: in hardcore the detached window renders nothing (the RAM
        // viewer stays disabled), while the main pass still shows the placeholder.
        if self.show_memory && (main_pass || !self.hardcore_active) {
            // v2.7.0 — the Memory panel is a RAM hex viewer (a potential
            // RAM-watch cheat surface), so it is disabled in hardcore mode.
            if self.hardcore_active {
                egui::Window::new("Memory")
                    .open(&mut self.show_memory)
                    .resizable(false)
                    .show(ctx, |ui| {
                        ui.colored_label(
                            egui::Color32::from_rgb(0xF0, 0xC0, 0x40),
                            "Disabled in hardcore mode.",
                        );
                        ui.label(
                            egui::RichText::new(
                                "The memory viewer is unavailable while \
                                 RetroAchievements hardcore mode is active.",
                            )
                            .weak(),
                        );
                    });
            } else {
                // v1.7.0 "Forge" Workstream C (C2) — the Memory panel also
                // renders the per-address access-counter heatmap section,
                // driven by the overlay-owned counter.
                memory_panel::show(
                    ctx,
                    &mut self.detached_panels,
                    &mut self.show_memory,
                    &mut self.memory_ui,
                    nes,
                    &mut self.access_counter,
                );
            }
        }
        if self.show_memory_compare && (main_pass || !self.hardcore_active) {
            // A cheat-hunting (RAM-search) tool — disabled in hardcore mode for
            // the same reason as the Memory viewer + cheat panel.
            if self.hardcore_active {
                egui::Window::new("Memory Compare")
                    .open(&mut self.show_memory_compare)
                    .resizable(false)
                    .show(ctx, |ui| {
                        ui.colored_label(
                            egui::Color32::from_rgb(0xF0, 0xC0, 0x40),
                            "Disabled in hardcore mode.",
                        );
                        ui.label(
                            egui::RichText::new(
                                "Memory search is unavailable while RetroAchievements \
                                 hardcore mode is active.",
                            )
                            .weak(),
                        );
                    });
            } else {
                memory_compare_panel::show(
                    ctx,
                    &mut self.detached_panels,
                    &mut self.show_memory_compare,
                    &mut self.memory_compare_ui,
                    nes,
                );
            }
        }
        if self.show_trace {
            trace_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_trace,
                &mut self.trace_ui,
                nes,
                &self.symbols,
            );
        }
        if self.show_watch {
            watch_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_watch,
                &mut self.watch_ui,
                nes,
                &self.symbols,
            );
        }
        if self.show_events {
            event_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_events,
                &mut self.event_ui,
                nes,
            );
        }
        if self.show_nsf {
            nsf_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_nsf,
                &mut self.nsf_ui,
                nes,
            );
        }
        if self.show_script {
            script_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_script,
                &mut self.script_ui,
                nes,
            );
        }
        if self.show_mapper {
            mapper_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_mapper,
                &mut self.mapper_ui,
                nes,
            );
        }
        self.settle_recordings(nes);
    }

    /// v1.0.0 — the tool panels (Cheats / Settings / Netplay / Cheevos / Perf /
    /// Input) plus the RA unlock-toast stack. These render as floating windows
    /// whenever their `show_*` flag is set, REGARDLESS of whether the deep
    /// overlay is visible, so the menu bar can surface them directly. Panels
    /// that read `nes` (Cheats) no-op when `nes` is `None`.
    /// v2.3.9 — the per-game config key for a loaded ROM.
    ///
    /// One definition so "per-game" means the same thing here as it does for
    /// `graphics.hd_packs`, which uses this same helper and hash.
    fn rom_key_of(nes: &Nes) -> String {
        crate::save_state::hex_sha256(nes.rom_sha256())
    }

    fn tool_panels(&mut self, ctx: &egui::Context, mut nes: Option<&mut Nes>, config: &mut Config) {
        // v3.4.0 — RA hardcore: as in `chip_panels`.
        self.close_hardcore_forbidden_panels();
        // The locked-session gate, republished by `App` each frame from the exact
        // same condition `emu.write` uses. Read once here so every panel that
        // mutates or advances the live `Nes` shares one predicate rather than
        // re-deriving it. (PR #392 review.)
        let atlas_writes_locked = self.writes_locked;
        // v2.3.0 "Datum II" — a detached render pass paints only its one target
        // panel (via `detachable_window`, which self-filters); the non-detachable
        // tool panels + the RetroAchievements HUD below render only in the
        // main-window pass so they never leak into a tool's OS window.
        let main_pass = current_detach_target().is_none();
        // v1.8.9 — BasicBot input-search control panel. Renders with the optional
        // `nes` (reborrowed so the rest of the panels still get it); the search is
        // disabled when no ROM is loaded.
        if self.show_basic_bot {
            basic_bot_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_basic_bot,
                &mut self.basic_bot_ui,
                nes.as_deref_mut(),
            );
        }
        // v2.3.6 — the Latency Oracle. Takes the optional `nes` because the
        // measurement DRIVES the emulator (snapshotting and restoring it, so the
        // live timeline is untouched), the same shape as BasicBot above.
        //
        // It only ever RECOMMENDS a run-ahead depth. `take_pending_apply` is
        // non-empty solely when the user pressed Apply, which is why the config
        // write lives here rather than inside the panel: "measured" and
        // "applied" stay two separate, auditable steps.
        if self.show_latency {
            let current = crate::runahead::depth_here(config.input.run_ahead);
            // v2.3.9 — the per-game key, computed from the LIVE `nes` under the
            // lock the caller already holds. Same helper and same convention as
            // `graphics.hd_packs`, so "per-game" means one thing in this config.
            //
            // Computed at the two sites that need it rather than once up front:
            // `hex_sha256` allocates a fresh `String`, and computing it eagerly
            // allocated once per frame for as long as the panel stayed open.
            // Both sites are rare — a restore happens once per ROM, a write once
            // per distinct measurement. (Review on #410.)
            //
            // A free helper rather than a closure over `nes`, because a closure
            // holds the borrow for its whole lifetime and the panel below needs
            // `nes` mutably.
            // v2.3.9 item C — the render-WORK series, read from the perf panel's
            // snapshot rather than plumbed separately, so there is one copy of
            // this data in the overlay. Only `work` is offered; see
            // `PerfPanelState::render_work` for why it is the only series that
            // can legitimately be added to the measured lag.
            let render_work = self.perf_ui.render_work();
            // v2.3.9 — repopulate from the remembered measurement for THIS ROM,
            // but only when nothing is on screen. Driven off "is there a report"
            // rather than a ROM-load hook so it self-corrects: the shared
            // `clear_rom_bound_analysis` empties it at every ROM transition and
            // the next frame fills it from the new ROM's entry, without a fourth
            // per-panel clear and a matching restore to keep in sync.
            if !self.latency_ui.has_report()
                && let Some(key) = nes.as_deref().map(Self::rom_key_of)
                && let Some(remembered) = config.input.latency_reports.get(&key).copied()
            {
                self.latency_ui.restore_remembered(remembered);
            }
            // v2.3.9 item C — the produce-to-visible series, from the same
            // snapshot. Passed separately rather than folded into `render_work`
            // because the two answer different questions and have different
            // sample populations; the panel gates each on its own count.
            let present_lat = self.perf_ui.present_lat();
            latency_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_latency,
                &mut self.latency_ui,
                nes.as_deref_mut(),
                current,
                render_work,
                present_lat,
            );
            if let Some(depth) = self.latency_ui.take_pending_apply() {
                config.input.run_ahead = depth;
            }
            // v2.3.9 — remember the measurement for this ROM.
            //
            // Written here rather than inside the panel for the same reason the
            // Apply above is: the panel measures, the overlay owns the config.
            // Keyed on the ROM SHA-256 exactly as `graphics.hd_packs` is, so
            // there is one convention for "per-game" rather than two — INCLUDING
            // the `save()`, which that call site performs immediately after its
            // insert and which the first version of this one omitted.
            //
            // Without it the entry lived in memory and died at quit: there is no
            // save-on-exit handler, so nothing else would ever have written it.
            // A persistence feature that does not persist. (Review on #410.)
            //
            // `take_unpersisted` yields at most once per distinct result, so a
            // measurement left on screen does not rewrite the config file every
            // frame.
            //
            // Remembering is NOT applying — nothing here touches `run_ahead`.
            if let Some(remembered) = self.latency_ui.take_unpersisted()
                && let Some(nes) = nes.as_deref()
            {
                let key = Self::rom_key_of(nes);
                config.input.latency_reports.insert(key, remembered);
                // Reported, not swallowed. An ignored `save()` result was the
                // first form here and review flagged it: the style guide names
                // ignored return values as a blocking issue, and this one hides
                // the exact failure the whole feature exists to prevent — the
                // measurement silently not being persisted. A quieter version of
                // the bug this block was written to fix. (Review on #410.)
                //
                // Two channels because they reach different people: stderr for a
                // terminal launch, matching the FDS BIOS path's convention, and
                // the panel's own status line for the user who is looking at the
                // panel and nowhere else.
                // v3.8.2: written when the pass is over.
                #[cfg(not(target_arch = "wasm32"))]
                latency_panel::save_measurement(crate::after_ui::For::game(nes));
            }
        }
        // v2.3.6 workstream C — the RAM Atlas. Needs `&mut Nes`: it observes a
        // window of frames and perturbs candidate addresses, restoring the live
        // timeline after each action. Reads no config and writes none.
        //
        // Gated on the SAME locked-session predicate `emu.write` and the debugger
        // writeback path use (`writes_locked || hardcore_blocked`). Both of its
        // actions advance the live `Nes`, and Verify additionally pokes work RAM —
        // under netplay or a TAS record/replay that diverges the timeline every
        // peer is lockstepped to, and under RetroAchievements hardcore it is a
        // memory write the mode exists to forbid. `restore_quiet` puts the state
        // back, but a netplay peer has already consumed the frames. Checking only
        // `nes.is_some()` bypassed a gate that exists precisely for this.
        // (PR #392 review.)
        if self.show_atlas {
            atlas_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_atlas,
                &mut self.atlas_ui,
                nes.as_deref_mut(),
                atlas_writes_locked,
            );
            // The atlas -> RAM Watch export (v2.3.9 item C). Dispatched here
            // rather than inside the panel because the destination is another
            // panel's private state, and the overlay is the only place that holds
            // both.
            //
            // The destination window is opened as part of the export. Landing an
            // entry in a list the user cannot see is the shape of defect this
            // release keeps finding: it succeeds, reports nothing, and is
            // indistinguishable from having done nothing at all. Memory Compare
            // is drawn EARLIER in this pass, so the seeded row itself appears on
            // the next frame — which is why the outcome is also reported on the
            // atlas's own status line, where the user is already looking.
            if let Some((addr, label)) = self.atlas_ui.take_watch_request() {
                let outcome = self.memory_compare_ui.seed_watch(addr, label);
                self.show_memory_compare = true;
                self.atlas_ui.note_export(match outcome {
                    memory_compare_panel::SeedOutcome::Added => {
                        format!("${addr:04X} added to RAM Watch (Memory Compare).")
                    }
                    memory_compare_panel::SeedOutcome::AlreadyWatched => {
                        format!("${addr:04X} was already in the RAM Watch list.")
                    }
                });
            }
        }
        // v2.3.8 "Parallax" — the Divergence Lens. Gated on the SAME predicate as
        // the RAM Atlas above, and for identical reasons rather than by analogy:
        // it advances the live `Nes` for four trials and pokes a work-RAM byte to
        // define the perturbed configuration. Under netplay or a TAS the replayed
        // frames reach peers before the anchor is restored, and under
        // RetroAchievements hardcore the poke is the write the mode forbids.
        #[cfg(feature = "debug-hooks")]
        if self.show_divergence {
            divergence_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_divergence,
                &mut self.divergence_ui,
                nes.as_deref_mut(),
                atlas_writes_locked,
            );
        }
        // v2.1.6 "Expansion Audio" B7 — the Audio Mixer. It reads `config` (the
        // persisted mix) and the optional `nes` (read-only DAC taps for the
        // scopes + the sink for pushing changed gain/mask to the core overlay);
        // it renders and remains usable with no ROM loaded (flat scopes).
        if self.show_audio_mixer {
            audio_mixer::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_audio_mixer,
                &mut self.audio_mixer_ui,
                config,
                nes.as_deref_mut(),
            );
        }
        // v2.7.0 — transient RetroAchievements unlock / event toasts, drawn as
        // a floating top-right stack so they're visible without the toolbar
        // open. The app expires them after a few seconds. v2.7.1 — an
        // achievement-unlock toast also shows its badge image (left of the text)
        // once the badge cache has fetched + decoded it.
        if main_pass {
            let toasts = self.cheevos_ui.status().toasts.clone();
            if !toasts.is_empty() {
                // v2.7.1 — lazily create + poll the badge cache so unlock-toast
                // badges resolve even when the achievements panel is closed.
                #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
                let badges = {
                    let b = self
                        .badge_cache
                        .get_or_insert_with(badge_cache::BadgeCache::new);
                    b.poll(ctx);
                    for (.., url) in &toasts {
                        b.request(url);
                    }
                    &*b
                };
                egui::Area::new(egui::Id::unique("cheevos_toasts"))
                    .anchor(egui::Align2::RIGHT_TOP, [-12.0, 40.0])
                    .show(ctx, |ui| {
                        for (title, detail, is_error, badge_url) in &toasts {
                            // `badge_url` is only consumed by the feature-on
                            // badge draw below; discard it on the default build.
                            #[cfg(not(all(
                                not(target_arch = "wasm32"),
                                feature = "retroachievements"
                            )))]
                            let _ = badge_url;
                            let bg = if *is_error {
                                egui::Color32::from_rgb(0x60, 0x20, 0x20)
                            } else {
                                egui::Color32::from_rgb(0x20, 0x40, 0x20)
                            };
                            egui::Frame::new()
                                .fill(bg)
                                .inner_margin(egui::Margin::same(6))
                                .corner_radius(4)
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        #[cfg(all(
                                            not(target_arch = "wasm32"),
                                            feature = "retroachievements"
                                        ))]
                                        if let Some(tex) = badges.texture(badge_url) {
                                            let s = badge_cache::BADGE_SIZE;
                                            ui.add(
                                                egui::Image::new((tex.id(), egui::vec2(s, s)))
                                                    .maintain_aspect_ratio(true),
                                            );
                                        }
                                        ui.vertical(|ui| {
                                            ui.label(egui::RichText::new(title).strong());
                                            if !detail.is_empty() {
                                                ui.label(detail);
                                            }
                                        });
                                    });
                                });
                            ui.add_space(4.0);
                        }
                    });
            }
        }

        // v1.7.0 "Forge" H2 — RetroAchievements HUD completion. These surface
        // the leaderboard-scoreboard / challenge / progress data the session
        // already decodes. They read the inert pushed status snapshot (no `nes`
        // and no feature gate), so they render in every build configuration;
        // when the `retroachievements` feature is off the vectors are empty.
        if main_pass {
            let status = self.cheevos_ui.status();

            // Active challenge indicators + the transient progress indicator,
            // drawn as a compact bottom-right stack (above the status bar).
            let challenges = status.challenges.clone();
            let progress = status.progress.clone();
            if !challenges.is_empty() || progress.is_some() {
                egui::Area::new(egui::Id::unique("cheevos_indicators"))
                    .anchor(egui::Align2::RIGHT_BOTTOM, [-12.0, -48.0])
                    .show(ctx, |ui| {
                        egui::Frame::new()
                            .fill(egui::Color32::from_rgba_unmultiplied(
                                0x20, 0x20, 0x30, 0xC0,
                            ))
                            .inner_margin(egui::Margin::same(6))
                            .corner_radius(4)
                            .show(ui, |ui| {
                                if let Some(measured) = &progress {
                                    ui.label(
                                        egui::RichText::new(format!("Progress: {measured}"))
                                            .strong(),
                                    );
                                }
                                if !challenges.is_empty() {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "Challenge x{}",
                                            challenges.len()
                                        ))
                                        .color(egui::Color32::from_rgb(0xF0, 0xC8, 0x60)),
                                    );
                                }
                            });
                    });
            }

            // Leaderboard-scoreboard popups (shown for a few seconds after a
            // submission): the player's new rank "#N of M" + the top entries.
            let scoreboards = status.scoreboards.clone();
            if !scoreboards.is_empty() {
                egui::Area::new(egui::Id::unique("cheevos_scoreboards"))
                    .anchor(egui::Align2::CENTER_TOP, [0.0, 56.0])
                    .show(ctx, |ui| {
                        for sb in &scoreboards {
                            egui::Frame::new()
                                .fill(egui::Color32::from_rgba_unmultiplied(
                                    0x18, 0x18, 0x28, 0xE0,
                                ))
                                .inner_margin(egui::Margin::same(8))
                                .corner_radius(4)
                                .show(ui, |ui| {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "Leaderboard: #{} of {}",
                                            sb.new_rank, sb.num_entries
                                        ))
                                        .strong()
                                        .color(egui::Color32::from_rgb(0xB4, 0xA0, 0xDC)),
                                    );
                                    if !sb.submitted_score.is_empty() {
                                        ui.label(format!(
                                            "Your score: {}   (best: {})",
                                            sb.submitted_score, sb.best_score
                                        ));
                                    }
                                    for (rank, user, score) in &sb.top_entries {
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "  {rank}. {user} - {score}"
                                            ))
                                            .weak(),
                                        );
                                    }
                                });
                            ui.add_space(4.0);
                        }
                    });
            }

            // v1.8.9 H2 — active leaderboard trackers (the live value of each
            // in-progress leaderboard, e.g. a speedrun timer), drawn bottom-left so
            // they don't collide with the challenge/progress stack (bottom-right) or
            // the scoreboard popups (top). Captured already (and mirrored into the
            // status bar); this surfaces them on-screen the way RA's HUD does.
            if !status.trackers.is_empty() {
                egui::Area::new(egui::Id::unique("cheevos_trackers"))
                    .anchor(egui::Align2::LEFT_BOTTOM, [12.0, -48.0])
                    .show(ctx, |ui| {
                        egui::Frame::new()
                            .fill(egui::Color32::from_rgba_unmultiplied(
                                0x20, 0x20, 0x30, 0xC0,
                            ))
                            .inner_margin(egui::Margin::same(6))
                            .corner_radius(4)
                            .show(ui, |ui| {
                                for tr in &status.trackers {
                                    ui.label(
                                        egui::RichText::new(format!("\u{1F3C1} {tr}"))
                                            .color(egui::Color32::from_rgb(0x9C, 0xD0, 0xF0)),
                                    );
                                }
                            });
                    });
            }
        }

        if self.show_input {
            input_rebind_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_input,
                &mut self.input_ui,
                config,
            );
        }
        if self.show_input_display {
            // v1.7.0 "Forge" beta.5 (#51) — the consolidated "Input Display"
            // panel (standard pads + every expansion peripheral).
            input_miniatures_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_input_display,
                &mut self.input_display_ui,
                &self.input_display,
            );
        }
        if self.show_replay {
            // v1.5.0 "Lens" C2 — control + read-out surface; reads the pushed
            // status snapshot, not `nes`, so it renders in the always-on path.
            replay_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_replay,
                &mut self.replay_ui,
            );
        }
        #[cfg(not(target_arch = "wasm32"))]
        if self.show_race {
            race_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_race,
                &mut self.race_ui,
            );
        }
        if self.show_tas {
            // v1.6.0 "Studio" A2 — renders the editor model read-only and queues
            // edits/seeks as `TasRequest`s the app applies under the emu lock.
            tastudio_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_tas,
                &mut self.tas_ui,
                self.tas_editor.as_ref(),
            );
        } else {
            self.tas_ui
                .not_drawn(&self.detached_panels, self.tas_editor.as_ref());
        }
        if self.show_cheat {
            // The Cheats panel reads `nes`; with no ROM loaded there is nothing
            // to edit, so no-op (the window simply doesn't open).
            if let Some(nes) = nes.as_deref_mut() {
                // v2.1.3 — the ROM's identifying CRC32s for the Game Genie
                // picklist: the header-excluded key + the full-file No-Intro key,
                // so a loaded ROM matches whatever dump variant the user has.
                // Built into a stack buffer (at most two keys) — this runs every
                // frame the Cheats panel is open, so it must not heap-allocate.
                let mut crc_buf = [0u32; 2];
                let mut crc_len = 0;
                for crc in [self.rom_crc, self.rom_crc_full].into_iter().flatten() {
                    crc_buf[crc_len] = crc;
                    crc_len += 1;
                }
                let rom_crcs = &crc_buf[..crc_len];
                let held = self.timeline_owned || self.tas_editor.is_some();
                #[cfg(not(target_arch = "wasm32"))]
                cheat_panel::show(
                    ctx,
                    &mut self.detached_panels,
                    &mut self.show_cheat,
                    &mut self.cheat_ui,
                    nes,
                    self.cheat_persist.as_ref(),
                    rom_crcs,
                    held,
                );
                #[cfg(target_arch = "wasm32")]
                cheat_panel::show(
                    ctx,
                    &mut self.detached_panels,
                    &mut self.show_cheat,
                    &mut self.cheat_ui,
                    nes,
                    rom_crcs,
                    held,
                );
            }
        }
        if self.show_game_db
            && let Some(nes) = nes.as_deref_mut()
        {
            game_db_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_game_db,
                &mut self.game_db_ui,
                nes,
                self.rom_crc,
            );
        }
        if self.show_provenance
            && let Some(nes) = nes.as_deref_mut()
        {
            // v2.3.2 "Lucid" — the causal chain from a screen pixel back to the
            // tile, the palette entry, and the instruction that wrote them.
            // Takes `&mut Nes` only to arm / disarm the two output-only stores
            // from its checkboxes; the report itself is read-only.
            provenance_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_provenance,
                &mut self.provenance_ui,
                nes,
                &self.source_map,
            );
        }
        if self.show_audio_provenance
            && let Some(nes) = nes.as_deref_mut()
        {
            // v2.3.7 "Overtone" — why does this moment sound like that. Takes
            // `&mut Nes` only to arm / disarm the output-only stores; the report
            // itself is read-only.
            audio_provenance_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_audio_provenance,
                &mut self.audio_provenance_ui,
                nes,
                &self.source_map,
            );
        }
        if let Some(nes) = nes.as_deref_mut() {
            self.settle_recordings(nes);
        }
        if self.show_rom_info
            && let Some(nes) = nes.as_deref()
        {
            // Read-only: takes `&Nes`. Surfaces the loaded ROM's identity CRCs +
            // SHA-256, its per-game DB entry, and its decoded cartridge header.
            // (v2.2.0 "Capstone".)
            rom_info_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_rom_info,
                &mut self.rom_info_ui,
                nes,
                self.rom_crc,
                self.rom_crc_full,
            );
        }
        if self.show_settings {
            settings_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_settings,
                &mut self.settings_ui,
                config,
            );
        }
        if self.show_netplay {
            netplay_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_netplay,
                &mut self.netplay_ui,
                config,
            );
        }
        if self.show_perf {
            perf_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_perf,
                &mut self.perf_ui,
            );
        }
        // v1.5.0 "Lens" Workstream I10 — the in-app Documentation browser
        // (native-only; reuses the `cli::HELP_TOPICS` registry). It reads no
        // `nes`, so it renders in the always-on path like the other doc windows.
        #[cfg(not(target_arch = "wasm32"))]
        if self.show_documentation {
            doc_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_documentation,
                &mut self.doc_ui,
            );
        }
        if self.show_cheevos {
            #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
            {
                // v2.7.1 — lazily create + poll the badge-image cache, then let
                // the panel request/draw the achievement badge icons.
                let badges = self
                    .badge_cache
                    .get_or_insert_with(badge_cache::BadgeCache::new);
                badges.poll(ctx);
                cheevos_panel::show(
                    ctx,
                    &mut self.detached_panels,
                    &mut self.show_cheevos,
                    &mut self.cheevos_ui,
                    config,
                    badges,
                );
            }
            #[cfg(not(all(not(target_arch = "wasm32"), feature = "retroachievements")))]
            cheevos_panel::show(
                ctx,
                &mut self.detached_panels,
                &mut self.show_cheevos,
                &mut self.cheevos_ui,
                config,
            );
        }
    }

    /// Render the overlay into `view` on top of whatever was already
    /// drawn. Skips work entirely if not visible.
    ///
    /// `extra_ui` is an additional UI callback run inside the SAME egui frame
    /// (used on wasm to draw the browser-netplay lobby, which the `App` owns);
    /// native passes a no-op.
    #[allow(clippy::too_many_arguments)]
    pub fn render<F: FnOnce(&egui::Context, &mut Config)>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        window: &Arc<Window>,
        view: &wgpu::TextureView,
        surface_size: (u32, u32),
        nes: &mut Nes,
        config: &mut Config,
        extra_ui: F,
    ) {
        // v3.8.2 — file work is queued, not done, from here on (`after_ui`).
        #[cfg(not(target_arch = "wasm32"))]
        let _pass = crate::after_ui::UiPass::enter();
        // v1.7.1 — re-derive visibility from the live chip-panel state so a
        // closed-last-panel drops the overlay (see `recompute_visible`).
        self.recompute_visible();
        if !self.visible {
            return;
        }
        let raw_input = self.state.take_egui_input(window);
        let ctx = self.state.egui_ctx().clone();
        // egui 0.34 deprecated the `|ctx|` form of `Context::run` (and
        // context-level `Panel::show`) in favour of `run_ui`, which hands the
        // body a root `&mut Ui` to host the panels via `Panel::show(ui, ..)`
        // (renamed from `show_inside` in egui 0.35). The floating windows
        // reached through `ui.ctx()` are unchanged, so the single-pass
        // behaviour is identical.
        // `run_ui` takes an `FnMut`; `extra_ui` is `FnOnce`. The closure runs
        // exactly once, so move it through an `Option::take`.
        let mut extra_ui = Some(extra_ui);
        let output = ctx.run_ui(raw_input, |ui| {
            self.ui(ui, nes, config);
            if let Some(extra_ui) = extra_ui.take() {
                extra_ui(ui.ctx(), config);
            }
        });
        self.state
            .handle_platform_output(window, output.platform_output);

        let pixels_per_point = ctx.pixels_per_point();
        let clipped = ctx.tessellate(output.shapes, pixels_per_point);
        let screen_desc = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [surface_size.0.max(1), surface_size.1.max(1)],
            pixels_per_point,
        };
        let mut textures_delta = output.textures_delta;
        upload_texture_sets(&mut self.renderer, device, queue, &mut textures_delta);
        self.renderer
            .update_buffers(device, queue, encoder, &clipped, &screen_desc);
        {
            let mut rp = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("egui-pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
                .forget_lifetime();
            self.renderer.render(&mut rp, &clipped, &screen_desc);
        }
        for id in take_texture_frees(&mut textures_delta) {
            self.renderer.free_texture(&id);
        }
    }

    /// v1.0.0 — render the ALWAYS-ON desktop UX shell (menu bar, status bar,
    /// settings window, welcome/about/shortcuts modals) every frame, and — only
    /// when the debugger overlay is visible AND a ROM is loaded — the existing
    /// debugger panels on top.
    ///
    /// This runs a single `ctx.run` closure that (1) applies the configured
    /// theme, (2) builds the shell UI (which never touches `nes`), (3) draws the
    /// optional wasm-netplay lobby (`extra_ui`), and (4) conditionally builds
    /// the debugger panels. The shell's chosen [`MenuAction`](crate::ui_shell::MenuAction)
    /// (if any) is returned via [`ShellOutput`] for
    /// the `App` to dispatch AFTER the egui
    /// pass — none of the menu callbacks need `&mut App` inside the closure.
    ///
    /// `nes` is `Option` so the shell renders even before a ROM is loaded; the
    /// debugger panels are skipped while it is `None`.
    /// v2.3.0 "Datum II" — **phase 1** of the shell frame: run the egui UI.
    ///
    /// This is the ONLY phase that needs `&mut Nes`, so the caller holds the
    /// emulator lock across just this call and drops it before
    /// [`Self::paint_shell`]. Previously the whole shell frame (egui build **plus**
    /// the blocking swapchain acquire, GPU encode, and present) ran inside one
    /// emulator-lock hold, so every rendered frame with the overlay or a
    /// `nes`-reading tool panel open parked the emulation thread on `emu.lock()`
    /// for up to a full display refresh — the root cause of the stutter / high
    /// produced-interval p99. See [`PreparedShell`].
    #[allow(clippy::too_many_arguments)]
    pub fn run_shell_ui<F: FnOnce(&egui::Context, &mut Config)>(
        &mut self,
        window: &Arc<Window>,
        nes: Option<&mut Nes>,
        config: &mut Config,
        shell: &mut UiShell,
        shell_frame: &ShellFrame<'_>,
        extra_ui: F,
    ) -> (ShellOutput, PreparedShell) {
        // v3.8.2 — file work is queued, not done, from here on (`after_ui`).
        #[cfg(not(target_arch = "wasm32"))]
        let _pass = crate::after_ui::UiPass::enter();
        // v1.7.1 — re-derive visibility from the live chip-panel state BEFORE
        // the egui pass so closing the last chip panel hides the overlay again
        // (see `recompute_visible`); otherwise `visible` would latch on forever
        // and permanently engage the heavier lock-holding render branch.
        self.recompute_visible();
        let raw_input = self.state.take_egui_input(window);
        let ctx = self.state.egui_ctx().clone();
        let visible = self.visible;
        let mut nes = nes;
        let mut extra_ui = Some(extra_ui);
        let mut shell_out = ShellOutput::default();
        // (audit m6) Decide whether the theme changed BEFORE the closure (which
        // mutably borrows `self` via the panels), then write the cache back
        // after. `apply_theme` runs inside the closure only when needed.
        let theme_changed = self.last_theme != Some(config.ui.theme);
        let theme_now = config.ui.theme;
        // egui 0.34 deprecated the `|ctx|` form of `Context::run` (and
        // context-level `Panel::show`) in favour of `run_ui`, which hands the
        // body a root `&mut Ui` to host the top/bottom panels via
        // `Panel::show(ui, ..)` (renamed from `show_inside` in egui 0.35).
        // The shell's floating windows + the debugger panels reached through
        // `ui.ctx()` are unchanged, so the single-pass behaviour is identical.
        let output = ctx.run_ui(raw_input, |ui| {
            // The owned `&Context` for the context-level windows/areas. Cloning
            // the handle is cheap and avoids borrowing `ui` for the whole body.
            let ctx_owned = ui.ctx().clone();
            let ctx = &ctx_owned;
            // (1) Theme first so the whole frame (shell + debugger) is themed.
            // Only rebuild + apply `Visuals` when the theme actually changed (or
            // on the first frame), not every frame.
            if theme_changed {
                crate::ui_shell::apply_theme(ctx, theme_now);
            }
            // (1b) v1.5.0 accessibility — UI zoom. `set_zoom_factor` is a no-op
            // when the value is unchanged, so calling it every frame is cheap
            // and keeps the egui shell scaled to `config.ui.zoom_factor`. The
            // emulated NES image is a raw framebuffer blit, not egui content,
            // so it is unaffected (gameplay/determinism untouched).
            ctx.set_zoom_factor(config.ui.clamped_zoom_factor());
            // (1c) v1.7.0 "Forge" Workstream H5 — i18n. Publish the configured
            // UI locale to the process-global so every `tr(..)` call this frame
            // resolves against it. A relaxed atomic store; egui re-renders each
            // frame, so a language change in Settings takes effect next frame
            // with no explicit invalidation. English (the default) reproduces
            // the verbatim pre-i18n labels.
            crate::i18n::set_locale(config.ui.locale);
            // (2) The always-on shell. Its settings/input tab bodies reuse the
            // existing debugger widgets so their live-apply plumbing is intact.
            let settings_ui = &mut self.settings_ui;
            let input_ui = &mut self.input_ui;
            shell_out = shell.build(
                ui,
                config,
                shell_frame,
                |ui, cfg, tab| {
                    // v1.0.0 settings split — route each Settings tab to its own
                    // section so a tab shows only its controls (the live-apply
                    // plumbing on `settings_ui` is shared across all three).
                    use crate::ui_shell::SettingsTab;
                    match tab {
                        SettingsTab::Video => settings_panel::video_section(ui, settings_ui, cfg),
                        // v1.3.0 — the shader stack is its own tab now.
                        SettingsTab::Shaders => {
                            settings_panel::shader_stack_section(ui, settings_ui, cfg);
                        }
                        SettingsTab::Audio => settings_panel::audio_section(ui, settings_ui, cfg),
                        // The Input tab is handled by `input_body`; treat any
                        // other tab as Emulation for exhaustiveness.
                        SettingsTab::Emulation | SettingsTab::Input => {
                            settings_panel::advanced_section(ui, settings_ui, cfg);
                        }
                    }
                },
                |ui, cfg| input_rebind_panel::body(ui, input_ui, cfg),
            );
            // (3) The wasm-netplay lobby (native passes a no-op closure).
            if let Some(extra_ui) = extra_ui.take() {
                extra_ui(ctx, config);
            }
            // (4) v1.0.0 — the tool panels (Cheats / Settings / Netplay /
            // Cheevos / Perf / Input) + RA toasts ALWAYS render when their
            // `show_*` flag is set, so the menu bar can surface them with the
            // deep overlay off. The chip panels (CPU / PPU / ...) + the debugger
            // toolbar HUD render only when the overlay is visible (they need a
            // live `&mut Nes`).
            self.tool_panels(ctx, nes.as_deref_mut(), config);
            if visible && let Some(nes) = nes.as_deref_mut() {
                self.chip_panels(ui, nes);
            }
            // (5) v1.0.0 polish — a pause-screen dimming overlay: a
            // semi-transparent dark rect (~40% black) over the emulated
            // viewport plus a large centred "PAUSED" label, whenever emulation
            // is paused AND a ROM is loaded. `available_rect` excludes the
            // already-added menu + status bars, so the dim never covers them;
            // it is painted at `Background` order so modal windows (Settings /
            // About / a tool panel) stay on top and fully readable.
            if shell_frame.paused && shell_frame.rom_loaded {
                let viewport = ctx.content_rect();
                egui::Area::new(egui::Id::unique("paused_dim"))
                    .order(egui::Order::Background)
                    .interactable(false)
                    .fixed_pos(viewport.min)
                    .show(ctx, |ui| {
                        ui.painter().rect_filled(
                            viewport,
                            0.0,
                            egui::Color32::from_black_alpha(102), // ~40% black.
                        );
                    });
                egui::Area::new(egui::Id::unique("paused_overlay"))
                    .fixed_pos(viewport.center() - egui::vec2(72.0, 28.0))
                    .order(egui::Order::Foreground)
                    .interactable(false)
                    .show(ctx, |ui| {
                        egui::Frame::new()
                            .fill(egui::Color32::from_black_alpha(160))
                            .inner_margin(egui::Margin::symmetric(24, 14))
                            .corner_radius(6)
                            .show(ui, |ui| {
                                ui.label(
                                    egui::RichText::new("PAUSED")
                                        .size(40.0)
                                        .strong()
                                        .color(egui::Color32::WHITE),
                                );
                            });
                    });
            }
        });
        // (audit m6) record the theme we applied so the next frame skips the
        // `set_visuals` rebuild unless it changes again.
        if theme_changed {
            self.last_theme = Some(theme_now);
        }
        self.state
            .handle_platform_output(window, output.platform_output);

        let pixels_per_point = ctx.pixels_per_point();
        let clipped = ctx.tessellate(output.shapes, pixels_per_point);
        (
            shell_out,
            PreparedShell {
                clipped,
                textures_delta: output.textures_delta,
                pixels_per_point,
            },
        )
    }

    /// v2.7.3 (frontend audit DESK-01) — upload `prepared`'s texture updates
    /// now, and hand back the ids it wants freed.
    ///
    /// Call BEFORE the swapchain acquire, then pass the result to
    /// [`Self::free_shell_textures`] after the render, whether or not the
    /// frame was presented. egui's texture delta is one-shot, so uploading only
    /// from [`Self::paint_shell`] (which runs after a successful acquire) lost
    /// it on every skipped frame. Leaves `prepared` with an empty delta, which
    /// `paint_shell` then treats as nothing to do.
    pub fn upload_shell_textures(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        prepared: &mut PreparedShell,
    ) -> Vec<egui::TextureId> {
        upload_texture_sets(
            &mut self.renderer,
            device,
            queue,
            &mut prepared.textures_delta,
        );
        take_texture_frees(&mut prepared.textures_delta)
    }

    /// v2.7.3 (DESK-01) — apply the frees [`Self::upload_shell_textures`]
    /// returned. After the render, so no texture the frame drew is released
    /// under it.
    pub fn free_shell_textures(&mut self, free: Vec<egui::TextureId>) {
        for id in free {
            self.renderer.free_texture(&id);
        }
    }

    /// v2.3.0 "Datum II" — **phase 2** of the shell frame: paint the prepared egui
    /// output into `view`.
    ///
    /// Pure GPU work — it never touches the emulator, so the caller MUST have
    /// dropped the emulator lock before calling this (it runs after the blocking
    /// swapchain acquire inside [`crate::gfx::Gfx`]'s render path).
    ///
    /// Any texture updates still in `prepared` are applied here. The main
    /// window's overlay-visible path moves them out first with
    /// [`Self::upload_shell_textures`] (DESK-01).
    pub fn paint_shell(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        surface_size: (u32, u32),
        prepared: PreparedShell,
    ) {
        let screen_desc = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [surface_size.0.max(1), surface_size.1.max(1)],
            pixels_per_point: prepared.pixels_per_point,
        };
        let mut prepared = prepared;
        upload_texture_sets(
            &mut self.renderer,
            device,
            queue,
            &mut prepared.textures_delta,
        );
        self.renderer
            .update_buffers(device, queue, encoder, &prepared.clipped, &screen_desc);
        {
            let mut rp = encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("egui-shell-pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                })
                .forget_lifetime();
            self.renderer
                .render(&mut rp, &prepared.clipped, &screen_desc);
        }
        for id in take_texture_frees(&mut prepared.textures_delta) {
            self.renderer.free_texture(&id);
        }
    }

    /// Convenience wrapper running both shell phases back-to-back.
    ///
    /// Used by the common (debugger-hidden) present path, which already copies the
    /// framebuffer under a brief lock and renders with the emulator lock RELEASED —
    /// so there is nothing to gain from splitting the phases there. The
    /// overlay-visible path calls [`Self::run_shell_ui`] / [`Self::paint_shell`]
    /// separately so the lock never spans the GPU work.
    #[allow(clippy::too_many_arguments)]
    pub fn render_shell<F: FnOnce(&egui::Context, &mut Config)>(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        window: &Arc<Window>,
        view: &wgpu::TextureView,
        surface_size: (u32, u32),
        nes: Option<&mut Nes>,
        config: &mut Config,
        shell: &mut UiShell,
        shell_frame: &ShellFrame<'_>,
        extra_ui: F,
    ) -> ShellOutput {
        let (shell_out, prepared) =
            self.run_shell_ui(window, nes, config, shell, shell_frame, extra_ui);
        self.paint_shell(device, queue, encoder, view, surface_size, prepared);
        shell_out
    }
}

#[cfg(test)]
mod tests {
    use super::{TimelineWatch, chip_panels_open};

    /// The first observation must ADOPT, not report a jump.
    ///
    /// A fresh `Nes` starts at generation zero. Without this, every ROM load
    /// would clear telemetry twice — once via `clear_rom_bound_analysis`, once
    /// here — which is harmless but makes the two mechanisms indistinguishable
    /// when working out which of them fired.
    #[test]
    fn the_first_observation_adopts() {
        let mut w = TimelineWatch::default();
        assert!(!w.observe(0), "the first observation reported a jump");
        assert!(!w.observe(0), "an unchanged generation reported a jump");
    }

    /// A changed generation is a jump, exactly once.
    #[test]
    fn a_changed_generation_reports_once() {
        let mut w = TimelineWatch::default();
        assert!(!w.observe(7));
        assert!(w.observe(8), "the change was not reported");
        assert!(!w.observe(8), "the same change was reported twice");
    }

    /// `forget` must make the next observation adopt rather than compare.
    ///
    /// This is what makes a ROM change safe: the new `Nes` restarts at zero, and
    /// comparing that against a value remembered from the previous cartridge is
    /// meaningless in both directions — it can report a jump that did not happen,
    /// or (when the old value happened to be zero) miss one that did.
    #[test]
    fn forget_makes_the_next_observation_adopt() {
        let mut w = TimelineWatch::default();
        assert!(!w.observe(5));
        w.forget();
        assert!(
            !w.observe(0),
            "after a ROM change, a fresh core's zero was compared against the old \
             cartridge's generation"
        );
        assert!(w.observe(1), "tracking did not resume after forget");
    }

    /// The counter is `u64` and the core bumps with `wrapping_add`, so wrap is
    /// reachable in principle. Whatever it wraps to must still register as a
    /// change, because "different" is the only property this type needs.
    #[test]
    fn a_wrapped_generation_still_reads_as_a_change() {
        let mut w = TimelineWatch::default();
        assert!(!w.observe(u64::MAX));
        assert!(w.observe(0), "a wrap to zero was not reported as a change");
    }

    /// A minimal mirror of the overlay's chip `show_*` flags + the cached
    /// `visible` field, driven by the SAME [`chip_panels_open`] predicate the
    /// real `DebuggerOverlay::recompute_visible` uses. Lets us exercise the
    /// open -> visible -> close-all -> hidden lifecycle without standing up the
    /// GPU-backed overlay (`DebuggerOverlay::new` needs a window + wgpu device).
    #[derive(Default)]
    struct VisModel {
        cpu: bool,
        ppu: bool,
        memory: bool,
        visible: bool,
    }

    impl VisModel {
        fn any_chip_panel_open(&self) -> bool {
            chip_panels_open(
                self.cpu,
                self.ppu,
                false,
                false,
                self.memory,
                false,
                false,
                false,
                false,
                false,
                false,
                false,
                false,
            )
        }

        // Mirrors `DebuggerOverlay::recompute_visible` (run once per frame).
        fn recompute_visible(&mut self) {
            self.visible = self.any_chip_panel_open();
        }
    }

    #[test]
    fn visibility_tracks_chip_panel_state() {
        let mut m = VisModel::default();
        // No panels open at construction => overlay hidden.
        m.recompute_visible();
        assert!(!m.visible, "no panels open => overlay must be hidden");
        assert!(!m.any_chip_panel_open());

        // Opening a chip panel (e.g. `open_chip_panel(Cpu)`) shows the overlay.
        m.cpu = true;
        m.recompute_visible();
        assert!(m.visible, "an open chip panel => overlay visible");
        assert!(m.any_chip_panel_open());

        // A second panel keeps it visible.
        m.ppu = true;
        m.recompute_visible();
        assert!(m.visible);

        // Closing ONE of two panels keeps the overlay visible.
        m.cpu = false;
        m.recompute_visible();
        assert!(m.visible, "still one panel open => overlay stays visible");
        assert!(m.any_chip_panel_open());

        // Closing the LAST panel hides the overlay again (the regression fix:
        // `visible` must not latch on once any panel was opened).
        m.ppu = false;
        m.recompute_visible();
        assert!(
            !m.visible,
            "all panels closed => overlay must hide (no sticky-true latch)"
        );
        assert!(!m.any_chip_panel_open());
    }

    /// The text of one `fn` in this file's production half, whitespace
    /// squashed, up to the next `fn` at the same indentation.
    fn production_fn_body(name: &str) -> String {
        const SRC: &str = include_str!("mod.rs");
        let production = SRC
            .split_once("\n#[cfg(test)]\nmod tests {")
            .map_or(SRC, |(before, _)| before);
        let start = production
            .find(&format!("    fn {name}("))
            .or_else(|| production.find(&format!("    pub fn {name}(")))
            .unwrap_or_else(|| panic!("`fn {name}` not found"));
        let rest = &production[start + 4..];
        let end = ["\n    fn ", "\n    pub fn "]
            .iter()
            .filter_map(|next| rest.find(next))
            .min()
            .map_or(rest.len(), |i| i + 1);
        rest[..end].split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// v3.8.2 (S3.5) — a window closed in either panel pass, or anywhere else, is
    /// settled: at the end of each pass, and first thing in the pump, which is
    /// owed while a window's state differs from the settled one. The overlay
    /// cannot be built here (it needs a window and a GPU), so this reads the
    /// source; `recordings::tests` runs the settling itself.
    #[test]
    fn every_place_a_window_can_close_settles_its_recording() {
        for (name, last) in [
            ("chip_panels", true),
            ("tool_panels", false),
            ("pump_watchpoints", false),
        ] {
            let body = production_fn_body(name);
            let at = body
                .rfind("self.settle_recordings(nes)")
                .unwrap_or_else(|| panic!("`{name}` does not settle the recordings"));
            // After the last window that owns one, so a click on its close box is
            // settled in the pass that saw it.
            let shown = body
                .rfind("&mut self.show_audio_provenance")
                .max(last.then(|| body.rfind("&mut self.show_").expect("it shows panels")));
            assert!(shown.is_none_or(|s| s < at), "`{name}` settles too early");
        }
        assert!(production_fn_body("wants_emu_pump").contains("self.recordings.owed("));
        // And before any chip window draws, so a reopened one shows nothing stale.
        let chips = production_fn_body("chip_panels");
        assert!(chips.find("self.settle_recordings(nes)") < chips.find("if self.show_"));
    }

    /// v3.4.0 (`T-RA-HARDCORE`) — RA hardcore forbids "memory editors,
    /// debuggers, and/or scripting/TAS/recorded input playback" and cheats.
    /// The overlay needs a wgpu device, so no test can construct it; what is
    /// pinned here is the shape that enforces the rule: both panel dispatches
    /// close the forbidden windows as their FIRST statement, the close runs
    /// under `hardcore_active`, and the forbidden list is exactly this one.
    #[test]
    fn hardcore_closes_the_debugger_memory_cheat_and_tas_windows_first() {
        for dispatch in ["chip_panels", "tool_panels"] {
            let body = production_fn_body(dispatch);
            let gate = body
                .find("self.close_hardcore_forbidden_panels();")
                .unwrap_or_else(|| panic!("{dispatch}: no hardcore gate"));
            let first_show = body.find("if self.show_").unwrap_or(body.len());
            assert!(
                gate < first_show,
                "{dispatch}: a panel renders before the gate"
            );
        }
        let close = production_fn_body("close_hardcore_forbidden_panels");
        for needle in [
            "if !self.hardcore_active { return; } for open in self.hardcore_forbidden_panels() { *open = false; }",
            "self.show_hd_pixel = false;",
            "self.show_divergence = false;",
        ] {
            assert!(
                close.contains(needle),
                "the close lacks `{needle}`: {close}"
            );
        }
        let list = production_fn_body("hardcore_forbidden_panels");
        let mut got: Vec<&str> = list
            .split("&mut self.")
            .skip(1)
            .map(|t| t.split(',').next().unwrap_or_default().trim())
            .collect();
        got.sort_unstable();
        let mut want = vec![
            "show_cpu",
            "show_ppu",
            "show_oam",
            "show_apu",
            "show_memory",
            "show_memory_compare",
            "show_mapper",
            "show_trace",
            "show_watch",
            "show_events",
            "show_script",
            "show_provenance",
            "show_audio_provenance",
            "show_cheat",
            "show_tas",
            "show_basic_bot",
            "show_latency",
            "show_atlas",
        ];
        want.sort_unstable();
        assert_eq!(got, want, "the hardcore-forbidden window list changed");
    }
}
