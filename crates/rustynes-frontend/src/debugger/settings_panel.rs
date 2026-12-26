// SPDX-License-Identifier: GPL-3.0-only
//
// Provenance: attributed on uncertainty to GeraNES (GPL-3.0-only): the shader-stack editor and its preset bank (`ShaderWindowUI.inl`); until v2.3.0 (`be4fbef0`) the comments below named its source files and identifiers, and that wording is restored beside the present one. This is why the file is GPL-3.0-only (maintainer's decision, 2026-12-19, ADR 0055). See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the derivation record.

#![allow(
    clippy::cast_lossless,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::missing_const_for_fn,
    clippy::suboptimal_flops,
    clippy::items_after_statements,
    clippy::too_many_arguments,
    clippy::too_many_lines,
    clippy::needless_pass_by_ref_mut
)]
//! Graphics / audio / rewind settings panel (v1.7.0 Sprint 3).
//!
//! Edits the `[graphics]`, `[audio]`, and `[rewind]` sections of the live
//! [`Config`] in place and (native only) persists the whole config to
//! `config.toml` via [`Config::save`], mirroring the input rebind modal's
//! "Save to disk" flow.
//!
//! Some settings apply live; some need a relaunch:
//!
//! - **NTSC filter** (`[graphics] ntsc_filter`): applied live. The gfx
//!   post-pass is binary (on/off) — the `"composite"` / `"rgb"` distinction
//!   is persisted but the simplified wgsl pass treats any non-`"off"` value
//!   the same, so toggling between them looks identical at runtime.
//! - **Rewind enabled** (`[rewind] enabled`): applied live — the running
//!   `Nes` arms / frees the rewind ring immediately.
//! - **Present mode** (`[graphics] present_mode`) and **sample rate**
//!   (`[audio] sample_rate`): persisted only, labelled "(restart to apply)"
//!   — both need a surface / audio-stream rebuild that the produce path
//!   doesn't do live.
//! - **Rewind memory limit / keyframe period** (`[rewind] memory_mib`,
//!   `keyframe_period`): persisted only, labelled "(restart to apply)" —
//!   they size the ring at the point it is armed, so a live edit while
//!   rewind is already enabled does not resize the existing buffer.
//!
//! The on-disk schema and defaults are unchanged (the fields already
//! exist in [`Config`]); this panel only reads / edits / saves them.

#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

#[cfg(not(target_arch = "wasm32"))]
use crate::after_ui::{Chooser, For};
use crate::config::Config;

/// Persist the config to disk (native) or no-op (wasm: no filesystem). Written
/// when the interface pass is over, because the pass can hold the emulator lock
/// (v3.8.2); `config` is the one `App` then writes.
#[cfg(not(target_arch = "wasm32"))]
fn save_config(_config: &Config) {
    crate::after_ui::save_config();
}

#[cfg(not(target_arch = "wasm32"))]
type RhythmRead = Result<Vec<u8>, crate::rhythm_firmware::ReadError>;

/// The buttons here that open a chooser (v3.8.2, `crate::after_ui`).
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Default)]
struct Choosers {
    fds_bios: Chooser,
    pal: Chooser,
    preset: Chooser,
    rhythm: Chooser,
}

/// wasm: config lives in memory only (no filesystem on the web).
#[cfg(target_arch = "wasm32")]
#[allow(clippy::missing_const_for_fn)]
fn save_config(_config: &Config) {}

/// Live-apply request drained by the app's produce path each frame.
///
/// Produced by edits in the settings panel and polled like the input rebind
/// panel's `take_bindings_dirty` flag. Each field flags one live-applicable
/// change since the last poll; persisted-only settings (present mode, sample
/// rate, rewind capacity) are not represented here because the app cannot
/// apply them without a surface / stream / ring rebuild.
#[derive(Debug, Default, Clone, Copy)]
pub struct SettingsApply {
    /// The NTSC filter toggle changed — the app should enable / disable the
    /// gfx post-pass to match `[graphics] ntsc_filter`.
    pub ntsc_filter: bool,
    /// The rewind `enabled` toggle changed — the app should arm / free the
    /// running `Nes` rewind ring to match `[rewind] enabled`.
    pub rewind_enabled: bool,
    /// v2.8.0 Phase 2 — the pacing mode changed; the app re-resolves the
    /// pacing regime (and the surface present mode) live.
    pub pacing_mode: bool,
    /// v1.0.0 — the master volume / mute changed; the app applies the new
    /// `[audio] volume`/`muted` to the output gain (the cpal consume point).
    pub audio_gain: bool,
    /// v1.0.0 — the overscan-crop toggle changed; the app pushes the new
    /// `[graphics] hide_overscan` into the gfx letterbox UV rect.
    pub overscan: bool,
    /// v1.1.0 beta.1 — the CRT-filter on/off toggle changed; the app enables /
    /// disables the gfx CRT post-pass to match `[graphics] crt_filter`.
    pub crt_filter: bool,
    /// v1.1.0 beta.1 — the CRT scanline-intensity slider changed; the app pushes
    /// the new `[graphics] crt_scanline` into the live CRT filter.
    pub crt_scanline: bool,
    /// v1.2.0 C1 — a Bisqwit-NTSC picture knob (contrast / saturation /
    /// brightness / hue) slider changed; the app pushes the new
    /// `[graphics] ntsc_*` values into the live Bisqwit filter. The defaults
    /// (all 0) are byte-identical to the pre-C1 decode.
    pub ntsc_knobs: bool,
    /// v1.1.0 beta.1 — the user clicked "Load .pal…"; the app opens a file dialog,
    /// parses the palette, applies it to the core, and persists the path.
    pub palette_pick: bool,
    /// v1.1.0 beta.1 — the user reset the palette to built-in; the app clears the
    /// custom palette + `[graphics] palette_file`.
    pub palette_clear: bool,
    /// v1.0.0 — a per-APU-channel mute checkbox changed; the app pushes the new
    /// `[audio] channel_mask` into the core under the emu lock. The default
    /// mask (all on) is byte-identical to today's mixer output.
    pub apu_channels: bool,
    /// v1.1.0 beta.2 — the graphic-EQ enable toggle or a band slider changed;
    /// the app pushes the new `[audio] eq_enabled`/`eq_bands` into the audio
    /// queue. Off (default) is byte-identical to today's output.
    pub audio_eq: bool,
    /// v1.7.0 "Forge" H3 — a stereo-DSP control changed (per-channel pan, reverb
    /// mix/room, or headphone crossfeed); the app pushes the new params into the
    /// audio queue. Center pan / 0 reverb / 0 crossfeed (the default) is a true
    /// bypass → byte-identical output.
    pub audio_stereo: bool,
    /// v1.4.0 Workstream C — a per-APU-channel volume slider changed (or the
    /// "Reset gains" button); the app pushes the new `[audio] channel_gain` into
    /// the core under the emu lock. The default (all 1.0) is byte-identical to
    /// today's mixer output.
    pub apu_channel_gain: bool,
    /// v2.1.3 — the APU analog output-filter model changed; the app pushes the
    /// new `[audio] filter_model` into the core under the emu lock. Default
    /// (`"nes"`) is byte-identical to earlier builds.
    pub apu_filter_model: bool,
    /// v3.7.5 — the "Louder EPSM" switch changed; the app pushes
    /// `[audio] epsm_louder` into the core under the emu lock.
    pub epsm_louder: bool,
    /// v3.7.5 — the EPSM rhythm ROM path changed; the app reads it and installs
    /// it in the running consoles.
    pub epsm_rhythm_rom: bool,
    /// v1.2.0 C2 — the composable shader stack changed (a pass added / removed /
    /// reordered / toggled / re-parameterized, or a preset loaded); the app
    /// rebuilds the live `gfx` shader stack from `[graphics] shader_stack`. An
    /// empty stack falls back to the byte-identical direct-blit path.
    pub shader_stack: bool,
    /// v1.5.0 "Lens" Workstream D1 — the active named palette changed (a custom
    /// palette was selected / edited / cleared / saved); the app re-applies the
    /// resolved base palette to the core (or clears it back to the built-in).
    pub palette_select: bool,
    /// v2.1.4 F2.3 — the optional OAM-decay accuracy toggle changed; the app pushes
    /// the new `[emulation] oam_decay` into the core under the emu lock. Off (the
    /// default) is byte-identical to a decay-free core.
    pub oam_decay: bool,
    /// v2.2.3 — the PPU fast-dot-path toggle changed; the app re-pushes the
    /// `[emulation]` PPU knobs into the core under the emu lock. Both settings
    /// emit the identical frame, so this only honours the user's escape hatch.
    pub fast_dotloop: bool,
    /// v2.9.7 — the overclock (extra scanlines) value changed; the app pushes it
    /// into the emulator, which applies it from the next frame (and holds stock
    /// timing while a movie records or plays, or under netplay).
    pub overclock: bool,
    /// v2.9.8 — the console model (`[emulation] famicom_console`) changed; the
    /// app pushes it into the core through its own path (not the whole PPU
    /// knob set, which would re-run the power-on RAM fill mid-game).
    pub console_model: bool,
    /// v3.7.4 (MD-3) — `[emulation] ppu_open_bus_decay_cycles` changed; the app
    /// pushes it into the core (deferred while netplay or a movie runs).
    pub open_bus_decay: bool,
    /// v3.8.0 — a chip-revision option (`[emulation] dmc_unexpected_reload` or
    /// `mmc5a`) changed; the app pushes them (deferred while netplay or a movie runs).
    pub chip_revisions: bool,
}

impl SettingsApply {
    /// `true` if any live-applicable change is pending.
    #[must_use]
    pub const fn any(self) -> bool {
        self.ntsc_filter
            || self.rewind_enabled
            || self.pacing_mode
            || self.audio_gain
            || self.overscan
            || self.crt_filter
            || self.crt_scanline
            || self.ntsc_knobs
            || self.palette_pick
            || self.palette_clear
            || self.apu_channels
            || self.audio_eq
            || self.audio_stereo
            || self.apu_channel_gain
            || self.apu_filter_model
            || self.epsm_louder
            || self.epsm_rhythm_rom
            || self.shader_stack
            || self.palette_select
            || self.oam_decay
            || self.fast_dotloop
            || self.overclock
            || self.console_model
            || self.open_bus_decay
            || self.chip_revisions
    }
}

/// Persistent state of the settings panel.
#[derive(Debug, Default)]
pub struct SettingsPanelState {
    /// Pending live-apply request, accumulated across edits and drained by
    /// the app via [`Self::take_apply`].
    apply: SettingsApply,
    /// Status text after a save / failure. Native-only — the wasm32 panel
    /// has no `config.toml` save path, so there is nothing to report.
    #[cfg(not(target_arch = "wasm32"))]
    status: String,
    /// v1.8.9 — the last FDS BIOS (`disksys.rom`) recognition result shown in the
    /// Settings -> FDS section, set when the user browses for one. Native-only
    /// (the rfd file picker is native; wasm uploads the BIOS via a file input).
    #[cfg(not(target_arch = "wasm32"))]
    fds_bios_status: Option<String>,
    /// v3.7.5 — what the last rhythm-ROM pick found.
    #[cfg(not(target_arch = "wasm32"))]
    rhythm_rom_status: Option<String>,
    #[cfg(not(target_arch = "wasm32"))]
    choosers: Choosers,
    /// Warning pushed by the app when the configured present mode was not
    /// supported by the surface and the swapchain fell back to `Fifo`
    /// (v2.8.0 Phase 0 — the fallback used to be silent, leaving the
    /// resulting pacer-vs-vsync beat judder unattributable).
    present_mode_warning: Option<String>,
    /// v1.0.0 — "Reset to Defaults" two-click confirm armed-state, per
    /// section (the first click arms + relabels "Confirm?"; the second
    /// click within the same open window performs the reset).
    reset_video_armed: bool,
    reset_audio_armed: bool,
    reset_advanced_armed: bool,
    /// v1.4.0 Workstream C — the loaded mapper's expansion-audio chip name
    /// (`Some("VRC6")`, …) or `None` when the board has no expansion audio.
    /// Pushed by the app on each ROM load (like [`Self::set_present_mode_warning`]);
    /// the Audio section shows the expansion-channel volume slider only when set.
    expansion_audio_chip: Option<&'static str>,
    /// v1.7.0 "Forge" H3 — the enumerated output device names for the Audio
    /// section's device picker. Populated once by the app at startup (the cpal
    /// host enumeration is native-only); empty on wasm / when no devices.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    audio_output_devices: Vec<String>,
    /// v1.2.0 C2 — index into [`crate::shader_pass::BuiltinPass::all`] for the
    /// "Add pass" picker.
    stack_add_index: usize,
    /// v1.2.0 C2 — the preset-name text input for "Save preset".
    preset_name_input: String,
    /// v1.2.0 C2 — the currently-selected preset name (for Load / Delete).
    selected_preset: String,
    /// v1.6.0 "Studio" I3 — status text after a `RetroArch` `.slangp`/`.cgp`
    /// preset import (e.g. "imported 2 passes, 1 unsupported"). Empty until an
    /// import is attempted. Native-only — the wasm32 panel has no file-dialog
    /// import path.
    #[cfg(not(target_arch = "wasm32"))]
    preset_import_status: String,
    /// Why the last palette import failed (v3.8.2: a file that could not be used
    /// looked like a cancelled dialog).
    #[cfg(not(target_arch = "wasm32"))]
    palette_import_status: String,
    /// v1.5.0 "Lens" Workstream D1 — the palette editor's working state.
    palette_editor: PaletteEditorState,
}

/// v1.5.0 "Lens" Workstream D1 — the palette editor's working state.
///
/// The editor edits a 64-colour working copy (`working`) which the user can
/// save under a name into the [`crate::config::PaletteBank`] or apply directly.
/// `open` toggles the editor's collapsing body; `name_input` backs Save-As.
#[derive(Debug)]
struct PaletteEditorState {
    /// The 64 base RGB colours being edited (the working copy). A NES base
    /// palette is always exactly 64 colours, so this is a fixed array.
    working: [[u8; 3]; 64],
    /// Save-As name input.
    name_input: String,
    /// `true` once `working` has been seeded from the active palette / built-in
    /// (so re-opening the editor does not clobber an in-progress edit).
    seeded: bool,
}

impl Default for PaletteEditorState {
    fn default() -> Self {
        // `working` starts all-black; it is seeded from the active / built-in
        // palette on first show (when `seeded` is still false). A `[[u8; 3]; 64]`
        // does not get a blanket `Default` (arrays only derive it up to N = 32),
        // so the impl is spelled out here.
        Self {
            working: [[0u8; 3]; 64],
            name_input: String::new(),
            seeded: false,
        }
    }
}

/// v1.0.0 — a two-click "Reset to Defaults" button: the first click arms it
/// (relabelling to a red "Confirm reset?"); the second click returns `true`
/// (and disarms). `armed` persists in the panel state across frames.
fn reset_to_defaults_button(ui: &mut egui::Ui, armed: &mut bool, section: &str) -> bool {
    if *armed {
        let confirm = ui
            .button(
                egui::RichText::new(crate::tf!(SetConfirmReset, section))
                    .color(egui::Color32::from_rgb(240, 120, 120)),
            )
            .clicked();
        // Offer an inline Cancel so the user can back out of an arm.
        if ui.button(crate::t!(ButtonCancel)).clicked() {
            *armed = false;
        }
        if confirm {
            *armed = false;
            return true;
        }
    } else if ui.button(crate::t!(SetResetToDefaults)).clicked() {
        *armed = true;
    }
    false
}

impl SettingsPanelState {
    /// Return (and clear) the pending live-apply request.
    pub fn take_apply(&mut self) -> SettingsApply {
        core::mem::take(&mut self.apply)
    }

    /// Set (or clear) the present-mode fallback warning shown beside the
    /// present-mode selector. Pushed by the app after gfx init.
    pub fn set_present_mode_warning(&mut self, warning: Option<String>) {
        self.present_mode_warning = warning;
    }

    /// v1.4.0 Workstream C — set (or clear) the loaded mapper's expansion-audio
    /// chip name. Pushed by the app on each ROM load; the Audio section shows the
    /// expansion-channel volume slider (labelled with this name) only when `Some`.
    pub fn set_expansion_audio_chip(&mut self, chip: Option<&'static str>) {
        self.expansion_audio_chip = chip;
    }

    /// v1.7.0 "Forge" H3 — populate the Audio section's output-device picker list.
    /// Pushed once by the app at startup (cpal host enumeration is native-only).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_audio_output_devices(&mut self, names: Vec<String>) {
        self.audio_output_devices = names;
    }
}

/// Render the settings panel. Edits `config` in place; native builds persist
/// the whole config to `config.toml` on the "Save to config.toml" button.
#[cfg(not(target_arch = "wasm32"))]
pub fn show(
    ctx: &egui::Context,
    detached: &mut std::collections::HashSet<&'static str>,
    open: &mut bool,
    state: &mut SettingsPanelState,
    config: &mut Config,
) {
    super::detachable_window(
        ctx,
        detached,
        "settings",
        crate::t!(SettingsTitle),
        super::WindowCfg {
            default_pos: Some([560.0, 64.0]),
            default_size: Some([420.0, 420.0]),
            resizable: Some(true),
            ..Default::default()
        },
        open,
        |ui| {
            body(ui, state, config);
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button(crate::t!(SetSaveToConfig)).clicked() {
                    // Native-only like this whole `show`; wasm32 has its own.
                    crate::after_ui::save_config_and_tell(For::Program, |saved, panels| {
                        panels.settings.status = match saved {
                            Ok(()) => crate::t!(SetSaved).into(),
                            Err(e) => crate::tf!(SetSaveError, e),
                        };
                    });
                }
            });
            if !state.status.is_empty() {
                ui.label(state.status.clone());
            }
        },
    );
}

/// wasm32 variant: identical UI but no filesystem persistence (the panel
/// still edits the in-memory config, and the live-apply flags still fire).
#[cfg(target_arch = "wasm32")]
pub fn show(
    ctx: &egui::Context,
    detached: &mut std::collections::HashSet<&'static str>,
    open: &mut bool,
    state: &mut SettingsPanelState,
    config: &mut Config,
) {
    super::detachable_window(
        ctx,
        detached,
        "settings",
        crate::t!(SettingsTitle),
        super::WindowCfg {
            default_pos: Some([560.0, 64.0]),
            default_size: Some([420.0, 420.0]),
            resizable: Some(true),
            ..Default::default()
        },
        open,
        |ui| {
            body(ui, state, config);
            ui.separator();
            ui.label(crate::t!(SetWebNoSave));
        },
    );
}

/// The full settings body: graphics / audio / rewind sections, rendered one
/// after another. Used by the debugger's standalone Settings window (`show`),
/// which is a single scrolling panel.
///
/// The always-on UX shell instead calls the three `*_section` functions
/// directly, one per Settings-window tab, so each tab shows only its own
/// controls (v1.0.0 settings split — the prior `body`-for-every-tab wiring
/// duplicated every control on every tab).
pub fn body(ui: &mut egui::Ui, state: &mut SettingsPanelState, config: &mut Config) {
    video_section(ui, state, config);
    ui.add_space(8.0);
    // v1.3.0 — the shader stack is a dedicated Settings tab; the combined
    // tool-panel view still stacks it after the Graphics section.
    shader_stack_section(ui, state, config);
    ui.add_space(8.0);
    audio_section(ui, state, config);
    ui.add_space(8.0);
    recording_section(ui, config);
    ui.add_space(8.0);
    #[cfg(not(target_arch = "wasm32"))]
    {
        fds_section(ui, state, config);
        ui.add_space(8.0);
    }
    advanced_section(ui, state, config);
}

/// v1.8.9 — the Famicom Disk System firmware manager: point at a `disksys.rom`,
/// validate it (8 KiB + SHA-256 recognition), and persist the path to config so
/// `.fds` images can boot. Native-only (rfd file picker; wasm uploads the BIOS via
/// a file input).
#[cfg(not(target_arch = "wasm32"))]
fn fds_section(ui: &mut egui::Ui, state: &SettingsPanelState, config: &Config) {
    egui::CollapsingHeader::new("Famicom Disk System (FDS BIOS)").show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label("disksys.rom:");
            let cur = config.fds.bios_path.as_ref().map_or_else(
                || crate::t!(SetNotSet).to_owned(),
                |p| p.display().to_string(),
            );
            ui.monospace(cur);
        });
        if ui.button(crate::t!(SetBrowseBios)).clicked() {
            let read = || {
                let path = crate::after_ui::choose_file("FDS BIOS", &["rom", "bin"])?;
                // Read at most one byte past the 8 KiB BIOS size: an accidentally-huge
                // file then can't OOM / freeze the UI thread, and `classify` rejects any
                // length != 8192 (an oversize file yields 8193 bytes here -> WrongSize).
                // A FIFO would block `open` on the window thread, so the path is
                // refused unless it is a regular file (Antigravity on #630).
                use std::io::Read as _;
                let read = crate::bounded_read::regular_file_metadata(&path)
                    .and_then(|_| std::fs::File::open(&path))
                    .and_then(|f| {
                        let mut buf = Vec::new();
                        f.take(crate::fds_firmware::BIOS_SIZE as u64 + 1)
                            .read_to_end(&mut buf)?;
                        Ok(buf)
                    });
                Some((path, read))
            };
            let asked = &state.choosers.fds_bios;
            asked.ask(For::Program, read, |chosen, panels| {
                if let Some((path, read)) = chosen {
                    bios_chosen(panels.settings, panels.config, path, read);
                }
            });
        }
        if let Some(s) = &state.fds_bios_status {
            ui.label(s);
        }
        ui.weak(crate::t!(SetFdsNote));
    });
}

/// Take a file for the FDS BIOS if it can be one, and say what it is. Like the other
/// three `*_chosen` it runs whichever section is open by then, so it saves the settings
/// itself.
#[cfg(not(target_arch = "wasm32"))]
fn bios_chosen(
    state: &mut SettingsPanelState,
    config: &mut Config,
    path: PathBuf,
    read: std::io::Result<Vec<u8>>,
) {
    use crate::fds_firmware::{BiosStatus, classify};
    let found = read.map(|bytes| classify(&bytes));
    if let Ok(BiosStatus::Recognized(_) | BiosStatus::Unverified(_)) = &found {
        config.fds.bios_path = Some(path);
        save_config(config);
    }
    state.fds_bios_status = Some(match found {
        Ok(BiosStatus::WrongSize(n)) => crate::tf!(SetFdsWrongSize, n),
        Ok(BiosStatus::Recognized(label)) => crate::tf!(SetFdsRecognized, label),
        Ok(BiosStatus::Unverified(hex)) => crate::tf!(SetFdsUnverified, &hex[..16]),
        Err(e) => crate::tf!(SetReadError, e),
    });
}

/// v1.8.9 — the A/V recording codec-depth picker (encoder / CRF / preset / audio
/// bitrate).
///
/// Writes plain `config.recording` strings + numbers (persisted to `config.toml`);
/// the recorder's arm path (gated by `av-record`) parses them via
/// `AvRecordOptions::from_parts`. Deliberately un-gated so the picker shows even in
/// a build without the feature — the values just have no effect there.
fn recording_section(ui: &mut egui::Ui, config: &mut Config) {
    egui::CollapsingHeader::new(crate::t!(SetRecordingHeader)).show(ui, |ui| {
        let rec = &mut config.recording;
        const CODECS: [(&str, &str); 3] = [
            ("H.264 (universal)", "h264"),
            ("H.265 / HEVC (smaller)", "h265"),
            ("VP9 (royalty-free)", "vp9"),
        ];
        const PRESETS: [(&str, &str); 6] = [
            ("Ultrafast", "ultrafast"),
            ("Superfast", "superfast"),
            ("Veryfast", "veryfast"),
            ("Faster", "faster"),
            ("Medium", "medium"),
            ("Slow", "slow"),
        ];
        ui.horizontal(|ui| {
            ui.label(crate::t!(SetVideoCodec));
            let cur = CODECS
                .iter()
                .find(|(_, id)| *id == rec.video_codec)
                .map_or("H.264 (universal)", |(label, _)| *label);
            egui::ComboBox::from_id_salt("rec-codec")
                .selected_text(cur)
                .show_ui(ui, |ui| {
                    for (label, id) in CODECS {
                        if ui.selectable_label(rec.video_codec == id, label).clicked() {
                            id.clone_into(&mut rec.video_codec);
                        }
                    }
                });
        });
        // VP9's CRF ceiling is 63; x264/x265 cap at 51.
        let max_crf = if rec.video_codec == "vp9" { 63 } else { 51 };
        ui.add(egui::Slider::new(&mut rec.crf, 0..=max_crf).text(crate::t!(SetCrf)));
        ui.horizontal(|ui| {
            ui.label(crate::t!(SetPreset));
            let cur = PRESETS
                .iter()
                .find(|(_, id)| *id == rec.preset)
                .map_or("Veryfast", |(label, _)| *label);
            egui::ComboBox::from_id_salt("rec-preset")
                .selected_text(cur)
                .show_ui(ui, |ui| {
                    for (label, id) in PRESETS {
                        if ui.selectable_label(rec.preset == id, label).clicked() {
                            id.clone_into(&mut rec.preset);
                        }
                    }
                });
            ui.weak(crate::t!(SetX264Only));
        });
        ui.add(egui::Slider::new(&mut rec.audio_bitrate_k, 32..=512).text("Audio kbit/s"));
        // v3.5.0 (`FE-03`) — A/V sync offset, applied at mux time: + delays the
        // audio, - advances it. The same ±1000 ms bound the recorder clamps to.
        // Normalised first so an out-of-range hand-edited value shows clamped.
        rec.audio_offset_ms = rec.audio_offset_ms.clamp(-1000, 1000);
        ui.add(
            egui::Slider::new(&mut rec.audio_offset_ms, -1000..=1000)
                .suffix(" ms")
                .text(crate::t!(SetAudioOffset)),
        )
        .on_hover_text(crate::t!(SetAudioOffsetHover));
    });
}

/// The Graphics section: present mode, pacing, swapchain depth, NTSC filter.
/// Mutates `config` directly and accumulates live-apply flags on `state.apply`.
pub fn video_section(ui: &mut egui::Ui, state: &mut SettingsPanelState, config: &mut Config) {
    ui.heading(crate::t!(SetGraphics));

    // Present mode: persisted only — a live change needs a surface rebuild.
    ui.horizontal(|ui| {
        ui.label(crate::t!(SetPresentMode));
        egui::ComboBox::from_id_salt("settings-present-mode")
            .selected_text(config.graphics.present_mode.clone())
            .show_ui(ui, |ui| {
                for mode in ["Mailbox", "Fifo"] {
                    ui.selectable_value(&mut config.graphics.present_mode, mode.to_string(), mode);
                }
            });
        ui.weak(crate::t!(SetRestartToApply));
    });
    if let Some(w) = &state.present_mode_warning {
        ui.colored_label(egui::Color32::from_rgb(255, 160, 0), w.clone());
    }

    // v2.8.0 Phase 2 — pacing regime. Applied live (the app re-resolves
    // against the monitor refresh and reconfigures the surface).
    ui.horizontal(|ui| {
        ui.label(crate::t!(SetPacing));
        let before = config.graphics.pacing_mode.clone();
        egui::ComboBox::from_id_salt("settings-pacing-mode")
            .selected_text(config.graphics.pacing_mode.clone())
            .show_ui(ui, |ui| {
                for (mode, label) in [
                    ("auto", crate::t!(SetPacingAuto)),
                    ("display", crate::t!(SetPacingDisplay)),
                    ("vrr", "vrr (G-Sync/FreeSync)"),
                    ("wallclock", crate::t!(SetPacingWallclock)),
                ] {
                    ui.selectable_value(&mut config.graphics.pacing_mode, mode.to_string(), label);
                }
            });
        if before != config.graphics.pacing_mode {
            state.apply.pacing_mode = true;
        }
    });

    // v2.8.0 Phase 2 — swapchain depth. Persisted only (surface created
    // once at startup).
    ui.horizontal(|ui| {
        ui.label(crate::t!(SetMaxFrameLatency));
        ui.add(
            egui::DragValue::new(&mut config.graphics.max_frame_latency)
                .speed(0.05)
                .range(1..=2),
        );
        ui.weak(crate::t!(SetMaxFrameLatencyNote));
    });

    // NTSC filter: applied live (binary on/off in the gfx post-pass).
    ui.horizontal(|ui| {
        ui.label(crate::t!(SetNtscFilter));
        let before = config.graphics.ntsc_filter.clone();
        egui::ComboBox::from_id_salt("settings-ntsc-filter")
            .selected_text(config.graphics.ntsc_filter.clone())
            .show_ui(ui, |ui| {
                // "composite-rt" = true composite NES_NTSC (Bisqwit, T-110-A1);
                // "composite"/"rgb" = the simplified blur.
                for mode in ["off", "composite", "rgb", "composite-rt"] {
                    ui.selectable_value(&mut config.graphics.ntsc_filter, mode.to_string(), mode);
                }
            });
        // Flag a live apply on any change — switching between the simplified and
        // true-composite filters (or on/off) all re-select the gfx post-pass.
        if before != config.graphics.ntsc_filter {
            state.apply.ntsc_filter = true;
        }
    });

    // v1.2.0 C1 — live picture knobs for the true-composite ("composite-rt",
    // Bisqwit) filter. Only shown when that filter is selected; the defaults
    // (all 0) are byte-identical to the pre-C1 decode.
    if config.graphics.ntsc_filter == "composite-rt" {
        let mut knob_changed = false;
        ui.indent("ntsc-knobs", |ui| {
            knob_changed |= ui
                .add(
                    egui::Slider::new(&mut config.graphics.ntsc_contrast, -1.0..=1.0)
                        .text(crate::t!(SetContrast)),
                )
                .changed();
            knob_changed |= ui
                .add(
                    egui::Slider::new(&mut config.graphics.ntsc_saturation, -1.0..=1.0)
                        .text(crate::t!(SetSaturation)),
                )
                .changed();
            knob_changed |= ui
                .add(
                    egui::Slider::new(&mut config.graphics.ntsc_brightness, -100.0..=100.0)
                        .text(crate::t!(SetBrightness)),
                )
                .changed();
            knob_changed |= ui
                .add(
                    egui::Slider::new(&mut config.graphics.ntsc_hue, -180.0..=180.0)
                        .text(crate::t!(SetHue)),
                )
                .changed();
        });
        if knob_changed {
            state.apply.ntsc_knobs = true;
            save_config(config);
        }
    }

    // v1.0.0 / v1.5.0 D2 — overscan crop. Applied live (the gfx letterbox
    // samples the inner source rect); default off / all-zero = the full
    // 256x240 framebuffer (today's presentation, byte-identical).
    overscan_section(ui, state, config);

    // v1.1.0 beta.1 — CRT / scanline post-pass. Applied live; mutually exclusive
    // with the NTSC filter (CRT wins). Default off = byte-identical presentation.
    if ui
        .checkbox(&mut config.graphics.crt_filter, crate::t!(SetCrtScanlines))
        .changed()
    {
        state.apply.crt_filter = true;
        save_config(config);
    }
    if config.graphics.crt_filter
        && ui
            .add(
                egui::Slider::new(&mut config.graphics.crt_scanline, 0.0..=1.0)
                    .text(crate::t!(SetScanlineIntensity)),
            )
            .changed()
    {
        state.apply.crt_scanline = true;
        save_config(config);
    }

    // v1.1.0 beta.1 / v1.5.0 D1 — custom palette. The legacy `.pal` file path
    // loads on the next ROM load; the v1.5.0 named-palette bank + editor below
    // supersede it. The actual file dialog runs in the app after the egui pass
    // (it must not block the render / hold the emu lock here). Presentation-only.
    palette_section(ui, state, config);

    ui.add_space(4.0);
    // v1.0.0 — reset the Graphics section to its defaults (guarded by a
    // two-click confirm so it isn't a foot-gun), then re-apply live.
    if reset_to_defaults_button(
        ui,
        &mut state.reset_video_armed,
        crate::t!(SetSectionGraphics),
    ) {
        let def = crate::config::GraphicsConfig::default();
        // Cross any off<->on filter / overscan boundary so the app re-applies.
        let ntsc_changed = (config.graphics.ntsc_filter == "off") != (def.ntsc_filter == "off");
        // v1.5.0 D2 — re-apply if EITHER the legacy toggle or the per-side crop
        // moves off default.
        let overscan_changed = config.graphics.hide_overscan != def.hide_overscan
            || config.graphics.overscan != def.overscan;
        let pacing_changed = config.graphics.pacing_mode != def.pacing_mode;
        let crt_changed = config.graphics.crt_filter != def.crt_filter;
        let palette_changed = config.graphics.palette_file != def.palette_file;
        // v1.5.0 D1 — re-apply the base palette if a named custom palette was
        // active (reset clears it back to the built-in).
        let active_palette_changed = config.graphics.active_palette != def.active_palette
            || config.graphics.palette_preset != def.palette_preset;
        // v1.2.0 C1 — re-push the Bisqwit NTSC knobs if any moved off default.
        // Exact equality is intentional: the goal is "differs from the default at
        // all", and the defaults are exact literals.
        #[allow(clippy::float_cmp)]
        let knobs_changed = config.graphics.ntsc_contrast != def.ntsc_contrast
            || config.graphics.ntsc_saturation != def.ntsc_saturation
            || config.graphics.ntsc_brightness != def.ntsc_brightness
            || config.graphics.ntsc_hue != def.ntsc_hue;
        // v1.2.0 C2 — resetting the Graphics section clears the active shader
        // stack (back to the byte-identical direct blit), but PRESERVES the
        // saved preset bank (a reset of live settings should not throw away the
        // user's named presets).
        let stack_changed = !config.graphics.shader_stack.passes.is_empty();
        let saved_presets = std::mem::take(&mut config.graphics.shader_presets);
        // v1.5.0 D1 — preserve the user's named palette bank across a reset
        // (like the shader presets); only the *active* selection clears.
        let saved_palettes = std::mem::take(&mut config.graphics.palettes);
        config.graphics = def;
        config.graphics.shader_presets = saved_presets;
        config.graphics.palettes = saved_palettes;
        state.apply.ntsc_filter |= ntsc_changed;
        state.apply.overscan |= overscan_changed;
        state.apply.pacing_mode |= pacing_changed;
        state.apply.crt_filter |= crt_changed;
        state.apply.ntsc_knobs |= knobs_changed;
        state.apply.palette_clear |= palette_changed;
        state.apply.palette_select |= active_palette_changed;
        state.apply.shader_stack |= stack_changed;
        if active_palette_changed {
            // The active selection cleared back to the built-in; re-seed the
            // palette editor's swatches from it next frame.
            state.palette_editor.seeded = false;
        }
        save_config(config);
    }
}

/// v1.5.0 "Lens" Workstream D2 — per-side overscan WYSIWYG editor.
///
/// Replaces the binary "hide overscan" toggle's discoverability gap: the
/// legacy toggle is kept (8 px top + bottom, the common preset) and four
/// per-side sliders (Top / Right / Bottom / Left, in NES pixels) live-preview
/// the crop. Every change flags `state.apply.overscan` so the app pushes the
/// new crop into the gfx letterbox. All zero + toggle off = byte-identical.
fn overscan_section(ui: &mut egui::Ui, state: &mut SettingsPanelState, config: &mut Config) {
    // The legacy preset toggle (8 px top + bottom). Kept for one-click parity.
    if ui
        .checkbox(
            &mut config.graphics.hide_overscan,
            crate::t!(SetHideOverscan),
        )
        .changed()
    {
        state.apply.overscan = true;
        save_config(config);
    }

    egui::CollapsingHeader::new(crate::t!(SetOverscanHeader))
        .id_salt("settings-overscan")
        .default_open(false)
        .show(ui, |ui| {
            ui.weak(crate::t!(SetOverscanNote));
            let mut os = config.graphics.overscan;
            let mut changed = false;
            // Top/Bottom range to 112 px (keeps >= 16 visible rows), Left/Right
            // to 120 px (keeps >= 16 visible columns).
            changed |= ui
                .add(egui::Slider::new(&mut os.top, 0..=112).text(crate::t!(SetEdgeTop)))
                .changed();
            changed |= ui
                .add(egui::Slider::new(&mut os.bottom, 0..=112).text(crate::t!(SetEdgeBottom)))
                .changed();
            changed |= ui
                .add(egui::Slider::new(&mut os.left, 0..=120).text(crate::t!(SetEdgeLeft)))
                .changed();
            changed |= ui
                .add(egui::Slider::new(&mut os.right, 0..=120).text(crate::t!(SetEdgeRight)))
                .changed();
            if changed {
                config.graphics.overscan = os.clamped();
                state.apply.overscan = true;
                save_config(config);
            }
            if ui.button(crate::t!(SetResetOverscan)).clicked()
                && !config.graphics.overscan.is_zero()
            {
                config.graphics.overscan = crate::config::Overscan::default();
                state.apply.overscan = true;
                save_config(config);
            }
        });
}

/// v1.5.0 "Lens" Workstream D1 — the full palette editor: select / load / edit
/// / save *named* custom palettes with a per-index colour picker.
///
/// Extends the v1.1.0 `.pal` loader + palette viewer: the named-palette bank
/// (`config.graphics.palettes`) holds saved 64-colour base palettes; the active
/// selection (`config.graphics.active_palette`) drives the live presentation.
/// Every change flags `state.apply.palette_select` so the app re-applies the
/// resolved base palette to the core. Presentation-only (no core/accuracy
/// impact); built-in / unselected is byte-identical.
fn palette_section(ui: &mut egui::Ui, state: &mut SettingsPanelState, config: &mut Config) {
    use crate::config::CustomPalette;

    // --- Active-palette selector ----------------------------------------
    // v3.7.4 VC-2: the decoder-matrix presets sit between the built-in and the
    // user's named palettes; choosing one clears the named selection and the
    // reverse.
    ui.horizontal(|ui| {
        use rustynes_core::rustynes_ppu::DecoderPreset;
        ui.label(crate::t!(SetPalette));
        let current = PaletteChoice::of(config);
        let selected_text = match &current {
            PaletteChoice::BuiltIn => crate::t!(SetBuiltIn).to_string(),
            PaletteChoice::Preset(p) => p.label().to_string(),
            PaletteChoice::Named(n) => n.clone(),
        };
        let names: Vec<String> = config.graphics.palettes.palettes.keys().cloned().collect();
        let mut choice = current.clone();
        egui::ComboBox::from_id_salt("palette-active")
            .selected_text(selected_text)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut choice, PaletteChoice::BuiltIn, crate::t!(SetBuiltIn));
                for preset in DecoderPreset::ALL {
                    ui.selectable_value(&mut choice, PaletteChoice::Preset(preset), preset.label());
                }
                for name in &names {
                    ui.selectable_value(&mut choice, PaletteChoice::Named(name.clone()), name);
                }
            });
        if choice != current {
            choice.store(config);
            state.apply.palette_select = true;
            // Re-seed the editor from the newly selected palette next frame so
            // its swatches do not show the previously selected palette's colours.
            state.palette_editor.seeded = false;
            save_config(config);
        }
    });

    // Legacy `.pal` file loader (imports straight into the live palette).
    // Native-only (rfd / filesystem). The named bank below is the v1.5.0 path.
    ui.horizontal(|ui| {
        ui.weak(crate::t!(SetLegacyPal));
        let current = config.graphics.palette_file.as_ref().map_or_else(
            || crate::t!(SetNone).to_string(),
            |p| {
                p.file_name().map_or_else(
                    || p.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                )
            },
        );
        ui.weak(current);
        #[cfg(not(target_arch = "wasm32"))]
        {
            if ui.button(crate::t!(SetLoadPal)).clicked() {
                state.apply.palette_pick = true;
            }
            if config.graphics.palette_file.is_some() && ui.button(crate::t!(SetClearPal)).clicked()
            {
                state.apply.palette_clear = true;
            }
        }
        #[cfg(target_arch = "wasm32")]
        ui.weak(crate::t!(SetNativeOnly));
    });

    // --- Generated NTSC palette (F1.4, collapsing) ----------------------
    // Synthesizes the 64-colour base from the composite-video model instead of
    // the hand-authored built-in. Off by default (byte-identical presentation);
    // when on it takes precedence over the named bank + legacy `.pal`.
    egui::CollapsingHeader::new(crate::t!(SetGeneratedPalette))
        .id_salt("palette-generated-ntsc")
        .default_open(false)
        .show(ui, |ui| {
            let g = &mut config.graphics;
            let mut changed = ui
                .checkbox(&mut g.ntsc_palette_enabled, crate::t!(SetUseGenerated))
                .changed();
            ui.add_enabled_ui(g.ntsc_palette_enabled, |ui| {
                let p = &mut g.ntsc_palette;
                changed |= ui
                    .add(
                        egui::Slider::new(&mut p.saturation, 0.0..=2.0)
                            .text(crate::t!(SetSaturation)),
                    )
                    .changed();
                changed |= ui
                    .add(egui::Slider::new(&mut p.hue, -3.0..=3.0).text(crate::t!(SetHuePhase)))
                    .changed();
                changed |= ui
                    .add(egui::Slider::new(&mut p.contrast, 0.5..=2.0).text(crate::t!(SetContrast)))
                    .changed();
                changed |= ui
                    .add(
                        egui::Slider::new(&mut p.brightness, 0.5..=1.5)
                            .text(crate::t!(SetBrightness)),
                    )
                    .changed();
                changed |= ui
                    .add(egui::Slider::new(&mut p.gamma, 1.0..=2.6).text("Gamma"))
                    .changed();
                if ui.button(crate::t!(RebindResetDefaults)).clicked() {
                    *p = crate::config::NtscPaletteConfig::default();
                    changed = true;
                }
            });
            // v2.1.9 — live preview of the GENERATED 64-colour base as the params
            // change, even while the generated palette is not the active one, so
            // the look can be dialled in before committing. Pure display: it
            // regenerates from the current params via the same deterministic
            // `generate_base_palette` the renderer uses, and paints nothing into
            // the emulation path.
            ui.separator();
            ui.weak(crate::t!(SetPreview));
            let base =
                rustynes_core::rustynes_ppu::generate_base_palette(&g.ntsc_palette.to_params());
            paint_palette_preview(ui, &base);
            if changed {
                // Re-apply the resolved palette (the generated-precedence branch
                // in `App::apply_active_palette` handles the enabled case) and
                // re-seed the editor so its swatches reflect the new base.
                state.apply.palette_select = true;
                state.palette_editor.seeded = false;
                save_config(config);
            }
        });

    // --- Editor (collapsing) --------------------------------------------
    egui::CollapsingHeader::new(crate::t!(SetPaletteEditor))
        .id_salt("palette-editor")
        .default_open(false)
        .show(ui, |ui| {
            // An import replaces the working copy: no change to it until the file is
            // chosen.
            #[cfg(not(target_arch = "wasm32"))]
            if state.choosers.pal.is_open() {
                ui.disable();
            }
            // Seed the working copy once from the active palette (or built-in).
            if !state.palette_editor.seeded {
                state.palette_editor.working = resolve_active_base_palette(config);
                state.palette_editor.seeded = true;
            }
            ui.weak(crate::t!(SetPaletteEditorNote));

            // 8x8 colour-picker grid.
            let mut edited = false;
            // Only persist (synchronous file I/O) once the drag finishes, so
            // dragging a colour picker does not write `config.toml` every frame.
            let mut committed = false;
            egui::Grid::new("palette-editor-grid")
                .spacing([4.0, 4.0])
                .show(ui, |ui| {
                    for row in 0..8 {
                        for col in 0..8 {
                            let idx = row * 8 + col;
                            let c = &mut state.palette_editor.working[idx];
                            let mut rgb = [
                                f32::from(c[0]) / 255.0,
                                f32::from(c[1]) / 255.0,
                                f32::from(c[2]) / 255.0,
                            ];
                            let resp = ui.color_edit_button_rgb(&mut rgb);
                            if resp.changed() {
                                c[0] = (rgb[0] * 255.0).round().clamp(0.0, 255.0) as u8;
                                c[1] = (rgb[1] * 255.0).round().clamp(0.0, 255.0) as u8;
                                c[2] = (rgb[2] * 255.0).round().clamp(0.0, 255.0) as u8;
                                edited = true;
                            }
                            if resp.drag_stopped() || (resp.changed() && !resp.dragged()) {
                                committed = true;
                            }
                        }
                        ui.end_row();
                    }
                });

            // Live-apply the working edits to the active palette (so the editor
            // is WYSIWYG when a named palette is selected). The live core-apply
            // runs on every change during a drag; `save_config` is deferred to
            // when the drag stops (`committed`) to avoid per-frame disk I/O.
            if edited && let Some(name) = config.graphics.active_palette.clone() {
                config
                    .graphics
                    .palettes
                    .palettes
                    .insert(name, CustomPalette::from_base(state.palette_editor.working));
                state.apply.palette_select = true;
                if committed {
                    save_config(config);
                }
            }

            ui.separator();
            // Save-As: store the working copy under a name + select it.
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut state.palette_editor.name_input)
                        .hint_text(crate::t!(SetPaletteName))
                        .desired_width(160.0),
                );
                if ui.button(crate::t!(SetSaveAs)).clicked() {
                    let name = state.palette_editor.name_input.trim().to_string();
                    if !name.is_empty() {
                        config.save_palette(
                            name.clone(),
                            CustomPalette::from_base(state.palette_editor.working),
                        );
                        // Saving selects the new entry (and clears a VC-2 preset).
                        PaletteChoice::Named(name).store(config);
                        state.apply.palette_select = true;
                        save_config(config);
                    }
                }
                // Reseed the editor from the built-in palette (start fresh).
                if ui.button(crate::t!(SetResetToBuiltIn)).clicked() {
                    state.palette_editor.working = rustynes_core::rustynes_ppu::NES_PALETTE;
                }
            });

            // Import a `.pal` straight into a named bank entry (native only).
            #[cfg(not(target_arch = "wasm32"))]
            if ui.button(crate::t!(SetImportPal)).clicked() {
                let read = || {
                    let path =
                        crate::after_ui::choose_file(crate::t!(SetNesPaletteFilter), &["pal"])?;
                    let name = path.file_stem().map_or_else(
                        || "imported".to_string(),
                        |s| s.to_string_lossy().into_owned(),
                    );
                    Some((name, crate::config::load_pal_file(&path)))
                };
                let asked = &state.choosers.pal;
                asked.ask(For::Program, read, |chosen, panels| {
                    if let Some((name, read)) = chosen {
                        palette_chosen(panels.settings, panels.config, name, read);
                    }
                });
            }
            #[cfg(not(target_arch = "wasm32"))]
            if !state.palette_import_status.is_empty() {
                ui.weak(&state.palette_import_status);
            }

            // Delete the active named palette.
            if let Some(name) = config.graphics.active_palette.clone()
                && ui.button(crate::tf!(SetDeletePalette, name)).clicked()
            {
                config.graphics.palettes.palettes.remove(&name);
                config.graphics.active_palette = None;
                state.palette_editor.seeded = false;
                state.apply.palette_select = true;
                save_config(config);
            }
        });
}

/// Put an imported palette in the player's bank and in use, or say why it is none.
#[cfg(not(target_arch = "wasm32"))]
fn palette_chosen(
    state: &mut SettingsPanelState,
    config: &mut Config,
    name: String,
    read: Result<[[u8; 3]; 64], String>,
) {
    let base = match read {
        Ok(base) => base,
        Err(e) => {
            state.palette_import_status = crate::tf!(SetImportFailed, e);
            return;
        }
    };
    state.palette_import_status.clear();
    config.save_palette(name.clone(), crate::config::CustomPalette::from_base(base));
    PaletteChoice::Named(name).store(config);
    state.palette_editor.working = base;
    state.apply.palette_select = true;
    save_config(config);
}

/// v3.7.4 VC-2 — the palette selector's three kinds of entry.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PaletteChoice {
    BuiltIn,
    Preset(rustynes_core::rustynes_ppu::DecoderPreset),
    Named(String),
}

impl PaletteChoice {
    /// The current selection. A preset id wins over a named palette, the same
    /// order `palette_for_config` resolves them in (`store` never sets both).
    fn of(config: &Config) -> Self {
        if let Some(preset) = config
            .graphics
            .palette_preset
            .as_deref()
            .and_then(rustynes_core::rustynes_ppu::DecoderPreset::from_id)
        {
            return Self::Preset(preset);
        }
        config
            .graphics
            .active_palette
            .clone()
            .map_or(Self::BuiltIn, Self::Named)
    }

    /// Write the selection back: the preset and the named palette exclude
    /// each other.
    fn store(&self, config: &mut Config) {
        let g = &mut config.graphics;
        match self {
            Self::BuiltIn => {
                g.palette_preset = None;
                g.active_palette = None;
            }
            Self::Preset(p) => {
                g.palette_preset = Some(p.id().to_string());
                g.active_palette = None;
            }
            Self::Named(n) => {
                g.palette_preset = None;
                g.active_palette = Some(n.clone());
            }
        }
    }
}

/// v1.5.0 "Lens" Workstream D1 — resolve the active base palette: the selected
/// decoder preset (v3.7.4 VC-2), else the named palette, else the built-in NES
/// palette. (The legacy `.pal` file is
/// applied separately by the app on ROM load; the named bank takes precedence
/// when an entry is selected.)
fn resolve_active_base_palette(config: &Config) -> [[u8; 3]; 64] {
    if let PaletteChoice::Preset(p) = PaletteChoice::of(config) {
        return rustynes_core::rustynes_ppu::generate_decoder_palette(p);
    }
    config
        .graphics
        .active_palette
        .as_ref()
        .and_then(|name| config.graphics.palettes.palettes.get(name))
        .map_or_else(
            || rustynes_core::rustynes_ppu::NES_PALETTE,
            crate::config::CustomPalette::to_base,
        )
}

/// v2.1.9 — paint a compact non-interactive 16x4 swatch strip of a 64-colour
/// base palette (the standard NES palette grid layout). Used for the live
/// preview of the generated palette; purely visual (no picker, no persistence).
fn paint_palette_preview(ui: &mut egui::Ui, base: &[[u8; 3]; 64]) {
    const COLS: usize = 16;
    const ROWS: usize = 4;
    let cell = 12.0_f32;
    let (rect, _resp) = ui.allocate_exact_size(
        egui::vec2(cell * COLS as f32, cell * ROWS as f32),
        egui::Sense::hover(),
    );
    let painter = ui.painter_at(rect);
    for (idx, rgb) in base.iter().enumerate() {
        let col = (idx % COLS) as f32;
        let row = (idx / COLS) as f32;
        let min = rect.min + egui::vec2(col * cell, row * cell);
        let swatch = egui::Rect::from_min_size(min, egui::vec2(cell, cell));
        painter.rect_filled(swatch, 0.0, egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
    }
}

/// v1.2.0 C2 — the composable shader-stack editor + preset bank UI (a
/// shader-parameter UI in the style of the `GeraNES` reference emulator's,
/// independently built on egui).
///
/// Restored 2026-12-19 (v3.8.0): until v2.3.0 (`be4fbef0`) this read "the composable shader-stack editor + preset
/// bank UI (mirrors `GeraNES`' `ShaderWindowUI.inl`)". "Independently built" came with v2.3.0
/// and is not established.
///
/// Lives inside a collapsing header so it does not clutter the Graphics tab.
/// Every mutation flags `state.apply.shader_stack` so the app rebuilds the live
/// `gfx` stack; an empty stack rebuilds to the byte-identical direct-blit path.
///
/// v1.3.0 — `pub` so it can back its own dedicated "Shaders" Settings tab.
pub fn shader_stack_section(
    ui: &mut egui::Ui,
    state: &mut SettingsPanelState,
    config: &mut Config,
) {
    use crate::shader_pass::{BuiltinPass, ShaderPassDesc};

    egui::CollapsingHeader::new(crate::t!(SetShaderStack))
        .id_salt("settings-shader-stack")
        // v1.5.0 "Lens" Workstream I3 — default-OPEN: the composable stack is the
        // primary control on the Shaders tab, so it should not require a manual
        // click to reveal.
        .default_open(true)
        .show(ui, |ui| {
            // An import replaces the stack: no change to it until the file is chosen.
            #[cfg(not(target_arch = "wasm32"))]
            if state.choosers.preset.is_open() {
                ui.disable();
            }
            ui.weak(crate::t!(SetShaderStackNote));

            let all = BuiltinPass::all();
            state.stack_add_index = state.stack_add_index.min(all.len() - 1);

            // --- Add-pass picker -------------------------------------------------
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("shader-stack-add")
                    .selected_text(all[state.stack_add_index].label())
                    .show_ui(ui, |ui| {
                        for (i, p) in all.iter().enumerate() {
                            ui.selectable_value(&mut state.stack_add_index, i, p.label());
                        }
                    });
                if ui.button(crate::t!(SetAddPass)).clicked() {
                    config
                        .graphics
                        .shader_stack
                        .passes
                        .push(ShaderPassDesc::new(all[state.stack_add_index].id()));
                    state.apply.shader_stack = true;
                    save_config(config);
                }
                if ui.button(crate::t!(SetClearStack)).clicked()
                    && !config.graphics.shader_stack.passes.is_empty()
                {
                    config.graphics.shader_stack.passes.clear();
                    state.apply.shader_stack = true;
                    save_config(config);
                }
            });

            // --- Pass list (toggle / reorder / remove / parameters) --------------
            let mut mutated = false;
            let mut move_up: Option<usize> = None;
            let mut move_down: Option<usize> = None;
            let mut remove: Option<usize> = None;
            let count = config.graphics.shader_stack.passes.len();
            if count == 0 {
                ui.weak(crate::t!(SetNoPasses));
            }
            for (i, pass) in config.graphics.shader_stack.passes.iter_mut().enumerate() {
                let label = BuiltinPass::from_id(&pass.id).map_or_else(
                    || crate::tf!(SetUnknownPass, pass.id),
                    |b| b.label().to_string(),
                );
                ui.group(|ui| {
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut pass.enabled, "").changed() {
                            mutated = true;
                        }
                        ui.label(format!("{}. {label}", i + 1));
                        if ui.small_button("^").clicked() && i > 0 {
                            move_up = Some(i);
                        }
                        if ui.small_button("v").clicked() && i + 1 < count {
                            move_down = Some(i);
                        }
                        if ui.small_button("x").clicked() {
                            remove = Some(i);
                        }
                    });
                    // Per-pass parameter sliders, parsed from the shader's
                    // `#pragma parameter` headers.
                    if let Some(builtin) = BuiltinPass::from_id(&pass.id) {
                        for p in builtin.params() {
                            let mut val = pass.param_value(&p);
                            if ui
                                .add(
                                    egui::Slider::new(&mut val, p.min..=p.max)
                                        .text(&p.label)
                                        .step_by(f64::from(p.step.max(0.0))),
                                )
                                .changed()
                            {
                                pass.params.insert(p.name.clone(), val);
                                mutated = true;
                            }
                        }
                    }
                });
            }
            // Apply the deferred structural edits (after the borrow ends).
            let passes = &mut config.graphics.shader_stack.passes;
            if let Some(i) = move_up {
                passes.swap(i, i - 1);
                mutated = true;
            }
            if let Some(i) = move_down {
                passes.swap(i, i + 1);
                mutated = true;
            }
            if let Some(i) = remove {
                passes.remove(i);
                mutated = true;
            }
            if mutated {
                state.apply.shader_stack = true;
                save_config(config);
            }

            // --- Preset bank -----------------------------------------------------
            ui.separator();
            ui.label(crate::t!(SetPresets));
            // Seed the built-in CRT presets (only adds the ones the user doesn't
            // already have a name collision with — never clobbers a user preset).
            if config.graphics.shader_presets.presets.is_empty()
                && ui.button(crate::t!(SetAddCrtPresets)).clicked()
            {
                config.add_builtin_presets();
                save_config(config);
            }
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut state.preset_name_input)
                        .hint_text(crate::t!(SetPresetName))
                        .desired_width(160.0),
                );
                if ui.button(crate::t!(SetSavePreset)).clicked() {
                    let name = state.preset_name_input.trim().to_string();
                    if !name.is_empty() {
                        config.save_preset(name.clone());
                        state.selected_preset = name;
                        save_config(config);
                    }
                }
            });
            ui.horizontal(|ui| {
                let preview = if state.selected_preset.is_empty() {
                    crate::t!(SetLoadPreset).to_string()
                } else {
                    state.selected_preset.clone()
                };
                // Snapshot the names so the combo closure does not borrow
                // `config` while we also mutate `state.selected_preset`.
                let names: Vec<String> = config
                    .graphics
                    .shader_presets
                    .presets
                    .keys()
                    .cloned()
                    .collect();
                egui::ComboBox::from_id_salt("shader-stack-preset-list")
                    .selected_text(preview)
                    .show_ui(ui, |ui| {
                        for name in names {
                            ui.selectable_value(&mut state.selected_preset, name.clone(), name);
                        }
                    });
                let has_sel = config
                    .graphics
                    .shader_presets
                    .presets
                    .contains_key(&state.selected_preset);
                if ui
                    .add_enabled(has_sel, egui::Button::new(crate::t!(ButtonLoad)))
                    .clicked()
                    && let Some(stack) = config
                        .graphics
                        .shader_presets
                        .presets
                        .get(&state.selected_preset)
                        .cloned()
                {
                    config.graphics.shader_stack = stack;
                    state.preset_name_input.clone_from(&state.selected_preset);
                    state.apply.shader_stack = true;
                    save_config(config);
                }
                if ui
                    .add_enabled(has_sel, egui::Button::new(crate::t!(SetDelete)))
                    .clicked()
                {
                    config
                        .graphics
                        .shader_presets
                        .presets
                        .remove(&state.selected_preset);
                    state.selected_preset.clear();
                    save_config(config);
                }
            });

            // --- RetroArch `.slangp` / `.cgp` import (v1.6.0 "Studio" I3) --------
            // A CONSTRAINED translator: it recognizes common community-preset
            // shader filenames and re-expresses them with RustyNES's built-in
            // passes; it does NOT translate GLSL/Slang source (out of scope per
            // ADR 0013). Unsupported passes are reported, not silently dropped.
            #[cfg(not(target_arch = "wasm32"))]
            {
                ui.separator();
                ui.label(crate::t!(SetImportRaPreset));
                ui.weak(crate::t!(SetRaImportNote));
                if ui.button(crate::t!(SetImportSlangp)).clicked() {
                    let read = || {
                        crate::after_ui::choose_file(
                            crate::t!(SetRaPresetFilter),
                            &["slangp", "cgp"],
                        )
                        .map(|path| crate::bounded_read::read_to_string(&path))
                    };
                    let asked = &state.choosers.preset;
                    asked.ask(For::Program, read, |chosen, panels| {
                        if let Some(read) = chosen {
                            preset_chosen(panels.settings, panels.config, read);
                        }
                    });
                }
                if !state.preset_import_status.is_empty() {
                    ui.weak(state.preset_import_status.clone());
                }
            }
        });
}

/// Put the passes of a `RetroArch` preset we have in use, and say how many there are.
#[cfg(not(target_arch = "wasm32"))]
fn preset_chosen(
    state: &mut SettingsPanelState,
    config: &mut Config,
    read: std::io::Result<String>,
) {
    state.preset_import_status = match read.map(|text| crate::slang_preset::import_preset(&text)) {
        Ok(Ok(result)) => {
            let mapped = result.stack.passes.len();
            let unsupported = result.unsupported_count();
            if result.any_mapped() {
                config.graphics.shader_stack = result.stack;
                state.apply.shader_stack = true;
                save_config(config);
            }
            crate::tf!(SetImportedPasses, mapped, unsupported)
        }
        Ok(Err(e)) => crate::tf!(SetImportFailed, e),
        Err(e) => crate::tf!(SetCouldNotRead, e),
    };
}

/// Take a file for the EPSM's rhythm ROM if it can be one, and say what it is.
#[cfg(not(target_arch = "wasm32"))]
fn rhythm_chosen(
    state: &mut SettingsPanelState,
    config: &mut Config,
    path: PathBuf,
    read: RhythmRead,
) {
    use crate::rhythm_firmware::{ReadError, RhythmStatus, classify};
    state.rhythm_rom_status = Some(match read {
        Err(ReadError::Size(n)) => crate::tf!(SetRhythmWrongSize, n),
        Err(ReadError::Io(e)) => crate::tf!(SetReadError, e),
        Ok(bytes) => match classify(&bytes) {
            RhythmStatus::WrongSize(n) => crate::tf!(SetRhythmWrongSize, n),
            found => {
                config.audio.epsm_rhythm_rom = Some(path);
                state.apply.epsm_rhythm_rom = true;
                save_config(config);
                match found {
                    RhythmStatus::Unverified(hex) => crate::tf!(SetRhythmUnverified, &hex[..16]),
                    _ => crate::t!(SetRhythmRecognized).to_owned(),
                }
            }
        },
    });
}

/// v3.7.5 — where the user's EPSM rhythm ROM is. Read at most one byte past
/// its size, and only from a regular file, as the FDS BIOS picker does, so a
/// huge file or a FIFO cannot stall the window thread.
#[cfg(not(target_arch = "wasm32"))]
fn rhythm_rom_picker(ui: &mut egui::Ui, state: &mut SettingsPanelState, config: &mut Config) {
    ui.horizontal(|ui| {
        ui.label(crate::t!(SetRhythmRom));
        let current = config.audio.epsm_rhythm_rom.as_ref().map_or_else(
            || crate::t!(SetNotSet).to_owned(),
            |p| p.display().to_string(),
        );
        ui.monospace(current);
    });
    ui.horizontal(|ui| {
        if ui.button(crate::t!(SetBrowseRhythmRom)).clicked() {
            let read = || {
                let path = crate::after_ui::choose_file("Rhythm ROM", &["bin", "rom"])?;
                let read = crate::rhythm_firmware::read(&path);
                Some((path, read))
            };
            let asked = &state.choosers.rhythm;
            asked.ask(For::Program, read, |chosen, panels| {
                if let Some((path, read)) = chosen {
                    rhythm_chosen(panels.settings, panels.config, path, read);
                }
            });
        }
        if config.audio.epsm_rhythm_rom.is_some()
            && ui.button(crate::t!(SetClearRhythmRom)).clicked()
        {
            config.audio.epsm_rhythm_rom = None;
            state.apply.epsm_rhythm_rom = true;
            state.rhythm_rom_status = None;
            save_config(config);
        }
    });
    if let Some(s) = &state.rhythm_rom_status {
        ui.label(s);
    }
    ui.weak(crate::t!(SetRhythmNote));
}

/// v3.7.5 — the EPSM's level against the console. The board's own level is not
/// documented, so the louder balance is a choice, not a correction. Returns
/// whether it changed, for the caller to save.
fn epsm_louder_switch(
    ui: &mut egui::Ui,
    state: &mut SettingsPanelState,
    config: &mut Config,
) -> bool {
    let changed = ui
        .checkbox(&mut config.audio.epsm_louder, crate::t!(SetEpsmLouder))
        .on_hover_text(crate::t!(SetEpsmLouderHover))
        .changed();
    state.apply.epsm_louder |= changed;
    changed
}

/// The Audio section: master volume, sample rate, DRC latency target,
/// dynamic rate control.
pub fn audio_section(ui: &mut egui::Ui, state: &mut SettingsPanelState, config: &mut Config) {
    ui.heading(crate::t!(SettingsTabAudio));

    // v1.0.0 — master volume + mute. Applied LIVE at the cpal consume point
    // (the gain is lock-free); flag `audio_gain` so the app pushes the new
    // value into the queue this frame. Default 1.0 / un-muted = today's sound.
    ui.horizontal(|ui| {
        ui.label(crate::t!(SetVolume));
        let mut pct = (config.audio.volume.clamp(0.0, 1.0) * 100.0).round();
        if ui
            .add(egui::Slider::new(&mut pct, 0.0..=100.0).suffix("%"))
            .changed()
        {
            config.audio.volume = (pct / 100.0).clamp(0.0, 1.0);
            state.apply.audio_gain = true;
        }
        if ui
            .checkbox(&mut config.audio.muted, crate::t!(SetMute))
            .changed()
        {
            state.apply.audio_gain = true;
        }
    });
    // v2.1.3 — APU analog output-filter model. Default "nes" (the NES
    // front-loader's 90 Hz high-pass + 14 kHz low-pass); "famicom"/"clean"
    // high-pass lower, for a fuller low end. Pushed to the core on change via `apu_filter_model`.
    ui.horizontal(|ui| {
        ui.label(crate::t!(SetFilterModel))
            .on_hover_text(crate::t!(SetFilterModelHover));
        let label = match config.audio.filter_model.as_str() {
            "famicom" => crate::t!(SetFilterFamicom),
            "clean" => crate::t!(SetFilterClean),
            _ => crate::t!(SetFilterNes),
        };
        // Canonicalize (case-insensitively) to a known token first, so a corrupt
        // / hand-edited `filter_model` still selects a valid option (and, since it
        // then differs from the raw config, is written back — healing the config).
        let mut sel = crate::config::filter_model_token(crate::config::parse_filter_model(
            &config.audio.filter_model,
        ))
        .to_string();
        egui::ComboBox::from_id_salt("audio-filter-model")
            .selected_text(label)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut sel, "nes".to_string(), crate::t!(SetFilterNes));
                ui.selectable_value(&mut sel, "famicom".to_string(), crate::t!(SetFilterFamicom));
                ui.selectable_value(&mut sel, "clean".to_string(), crate::t!(SetFilterClean));
            });
        if sel != config.audio.filter_model {
            config.audio.filter_model = sel;
            state.apply.apu_filter_model = true;
            save_config(config);
        }
    });
    if epsm_louder_switch(ui, state, config) {
        save_config(config);
    }
    #[cfg(not(target_arch = "wasm32"))]
    rhythm_rom_picker(ui, state, config);
    // The browser has no file path to keep: the ROM is uploaded each visit.
    #[cfg(target_arch = "wasm32")]
    ui.weak(crate::t!(SetRhythmWebNote));
    // v1.0.0 — per-APU-channel mute toggles (a studio/debug audio overlay).
    // Each checkbox flips one bit of `[audio] channel_mask`; the app pushes the
    // mask into the core under the emu lock on `apu_channels`. The default mask
    // (all six on) is byte-identical to today's mixer output (the determinism
    // contract — the oracle / test ROMs never set a mask).
    ui.add_space(4.0);
    ui.label(crate::t!(SetChannels));
    {
        // Bit layout matches `rustynes_apu::Apu::channel_mask`:
        // 0 = pulse 1, 1 = pulse 2, 2 = triangle, 3 = noise, 4 = DMC,
        // 5 = external/mapper audio.
        let channels: [(u8, &str); 6] = [
            (0, crate::t!(SetPulse1)),
            (1, crate::t!(SetPulse2)),
            (2, crate::t!(SetTriangle)),
            (3, crate::t!(SetNoise)),
            (4, "DMC"),
            (5, crate::t!(SetMapperAudio)),
        ];
        ui.horizontal_wrapped(|ui| {
            for (bit, label) in channels {
                let mut on = config.audio.channel_mask & (1 << bit) != 0;
                if ui.checkbox(&mut on, label).changed() {
                    if on {
                        config.audio.channel_mask |= 1 << bit;
                    } else {
                        config.audio.channel_mask &= !(1 << bit);
                    }
                    state.apply.apu_channels = true;
                    save_config(config);
                }
            }
        });
    }

    // v1.4.0 Workstream C — per-channel volume (gain) sliders. A studio mixing
    // overlay generalizing the mute mask above (a slider at 1.0 = full, at 0.0 =
    // muted). The 5 internal APU channels are always shown; the expansion-audio
    // channel (index 5) is shown ONLY when the loaded mapper has on-cart audio
    // (VRC6 / VRC7 / MMC5 / Namco 163 / Sunsoft 5B / FDS), labelled with the chip
    // name. Live-applied via `apu_channel_gain`; the default (all 1.0) is
    // byte-identical to today's mixer output (the determinism contract).
    ui.add_space(4.0);
    ui.label(crate::t!(SetChannelVolume));
    {
        // (gain index, label) for the five always-present internal channels.
        let apu_gains: [(usize, &str); 5] = [
            (0, crate::t!(SetPulse1)),
            (1, crate::t!(SetPulse2)),
            (2, crate::t!(SetTriangle)),
            (3, crate::t!(SetNoise)),
            (4, "DMC"),
        ];
        let gain_slider = |ui: &mut egui::Ui, value: &mut f32, label: &str| -> bool {
            let mut changed = false;
            ui.horizontal(|ui| {
                ui.add_sized([72.0, 0.0], egui::Label::new(label));
                if ui
                    .add(egui::Slider::new(value, 0.0..=2.0).fixed_decimals(2))
                    .changed()
                {
                    changed = true;
                }
            });
            changed
        };
        for (idx, label) in apu_gains {
            if gain_slider(ui, &mut config.audio.channel_gain[idx], label) {
                config.audio.channel_gain[idx] = config.audio.channel_gain[idx].clamp(0.0, 2.0);
                state.apply.apu_channel_gain = true;
                save_config(config);
            }
        }
        // Expansion-audio channel (index 5): only when the loaded mapper has it.
        if let Some(chip) = state.expansion_audio_chip
            && gain_slider(ui, &mut config.audio.channel_gain[5], chip)
        {
            config.audio.channel_gain[5] = config.audio.channel_gain[5].clamp(0.0, 2.0);
            state.apply.apu_channel_gain = true;
            save_config(config);
        }
        if ui.button(crate::t!(SetResetVolumes)).clicked() {
            config.audio.channel_gain = [1.0; 6];
            state.apply.apu_channel_gain = true;
            save_config(config);
        }
    }

    // v1.1.0 beta.2 (T-110-D2) — optional graphic EQ output stage. Off by
    // default → byte-identical output; this is a frontend stage (post-resampler),
    // never the deterministic core synthesis. Native-only: the EQ runs through
    // the cpal audio handle, which is absent on wasm (the sliders would be inert).
    #[cfg(not(target_arch = "wasm32"))]
    {
        ui.add_space(6.0);
        ui.separator();
        if ui
            .checkbox(&mut config.audio.eq_enabled, crate::t!(SetGraphicEq))
            .changed()
        {
            state.apply.audio_eq = true;
            save_config(config);
        }
        // v1.7.0 H3 — choose the 5-band voicing or the 20-band graphic EQ.
        if ui
            .checkbox(&mut config.audio.eq_20_band, crate::t!(SetEq20))
            .on_hover_text(crate::t!(SetEq20Hover))
            .changed()
        {
            state.apply.audio_eq = true;
            save_config(config);
        }
        ui.add_enabled_ui(config.audio.eq_enabled, |ui| {
            const BANDS_5: [&str; 5] = ["60", "240", "1k", "3.8k", "12k"];
            // Compact labels for the 20 ISO bands (Hz / k).
            const BANDS_20: [&str; 20] = [
                "25", "40", "63", "100", "160", "250", "400", "630", "1k", "1.6k", "2.5k", "4k",
                "6.3k", "8k", "10k", "12.5k", "14k", "16k", "18k", "20k",
            ];
            let band_slider = |ui: &mut egui::Ui, value: &mut f32, label: &str| {
                ui.vertical(|ui| {
                    let resp = ui.add(
                        egui::Slider::new(value, -12.0..=12.0)
                            .vertical()
                            .suffix(" dB"),
                    );
                    ui.label(label);
                    resp
                })
                .inner
            };
            ui.horizontal_wrapped(|ui| {
                if config.audio.eq_20_band {
                    for (i, label) in BANDS_20.iter().enumerate() {
                        let resp = band_slider(ui, &mut config.audio.eq_bands_20[i], label);
                        if resp.changed() {
                            state.apply.audio_eq = true;
                        }
                        if resp.drag_stopped() || (resp.changed() && !resp.dragged()) {
                            save_config(config);
                        }
                    }
                } else {
                    for (i, label) in BANDS_5.iter().enumerate() {
                        let resp = band_slider(ui, &mut config.audio.eq_bands[i], label);
                        if resp.changed() {
                            state.apply.audio_eq = true;
                        }
                        if resp.drag_stopped() || (resp.changed() && !resp.dragged()) {
                            save_config(config);
                        }
                    }
                }
            });
            if ui.button(crate::t!(SetResetEq)).clicked() {
                if config.audio.eq_20_band {
                    config.audio.eq_bands_20 = [0.0; 20];
                } else {
                    config.audio.eq_bands = [0.0; 5];
                }
                state.apply.audio_eq = true;
                save_config(config);
            }
        });

        // v1.7.0 H3 — stereo output DSP: per-channel pan, reverb, headphone
        // crossfeed. Native-only (the cpal output stage); bypass-by-default
        // (center pan / 0 reverb / 0 crossfeed) is byte-identical to the prior
        // mono-duplicated output.
        ui.add_space(6.0);
        ui.separator();
        ui.label(crate::t!(SetStereo));
        {
            let pans: [(usize, &str); 5] = [
                (0, crate::t!(SetPulse1)),
                (1, crate::t!(SetPulse2)),
                (2, crate::t!(SetTriangle)),
                (3, crate::t!(SetNoise)),
                (4, "DMC"),
            ];
            let pan_slider = |ui: &mut egui::Ui, value: &mut f32, label: &str| -> bool {
                let mut changed = false;
                ui.horizontal(|ui| {
                    ui.add_sized([72.0, 0.0], egui::Label::new(label));
                    let resp = ui.add(
                        egui::Slider::new(value, -1.0..=1.0)
                            .fixed_decimals(2)
                            .custom_formatter(|v, _| {
                                if v.abs() < 0.005 {
                                    "C".to_owned()
                                } else if v < 0.0 {
                                    format!("L{:.0}", v.abs() * 100.0)
                                } else {
                                    format!("R{:.0}", v * 100.0)
                                }
                            }),
                    );
                    changed = resp.changed();
                });
                changed
            };
            for (idx, label) in pans {
                if pan_slider(ui, &mut config.audio.pan[idx], label) {
                    config.audio.pan[idx] = config.audio.pan[idx].clamp(-1.0, 1.0);
                    state.apply.audio_stereo = true;
                    save_config(config);
                }
            }
            if let Some(chip) = state.expansion_audio_chip
                && pan_slider(ui, &mut config.audio.pan[5], chip)
            {
                config.audio.pan[5] = config.audio.pan[5].clamp(-1.0, 1.0);
                state.apply.audio_stereo = true;
                save_config(config);
            }
            ui.horizontal(|ui| {
                ui.label(crate::t!(SetReverb));
                if ui
                    .add(
                        egui::Slider::new(&mut config.audio.reverb_mix, 0.0..=1.0)
                            .fixed_decimals(2),
                    )
                    .changed()
                {
                    state.apply.audio_stereo = true;
                    save_config(config);
                }
                if ui
                    .add(
                        egui::Slider::new(&mut config.audio.reverb_room, 0.0..=1.0)
                            .fixed_decimals(2)
                            .text(crate::t!(SetRoom)),
                    )
                    .changed()
                {
                    state.apply.audio_stereo = true;
                    save_config(config);
                }
            });
            ui.horizontal(|ui| {
                ui.label(crate::t!(SetCrossfeed));
                if ui
                    .add(
                        egui::Slider::new(&mut config.audio.crossfeed, 0.0..=1.0).fixed_decimals(2),
                    )
                    .on_hover_text(crate::t!(SetCrossfeedHover))
                    .changed()
                {
                    state.apply.audio_stereo = true;
                    save_config(config);
                }
            });
            if ui.button(crate::t!(SetResetStereo)).clicked() {
                config.audio.pan = [0.0; 6];
                config.audio.reverb_mix = 0.0;
                config.audio.reverb_room = 0.5;
                config.audio.crossfeed = 0.0;
                state.apply.audio_stereo = true;
                save_config(config);
            }
        }

        // v1.7.0 H3 — per-context master volumes (master / game / menu). All
        // default to 1.0 (no-op → byte-identical).
        ui.add_space(6.0);
        ui.label(crate::t!(SetContextVolume));
        {
            let vol_slider = |ui: &mut egui::Ui, value: &mut f32, label: &str| -> bool {
                let mut changed = false;
                ui.horizontal(|ui| {
                    ui.add_sized([56.0, 0.0], egui::Label::new(label));
                    if ui
                        .add(egui::Slider::new(value, 0.0..=1.0).fixed_decimals(2))
                        .changed()
                    {
                        *value = value.clamp(0.0, 1.0);
                        changed = true;
                    }
                });
                changed
            };
            if vol_slider(ui, &mut config.audio.master_volume, crate::t!(SetMaster))
                || vol_slider(ui, &mut config.audio.volume_game, crate::t!(SetGame))
                || vol_slider(ui, &mut config.audio.volume_menu, crate::t!(SetMenu))
            {
                state.apply.audio_gain = true;
                save_config(config);
            }
        }

        // v1.7.0 H3 — output device picker. "System default" = None (today's
        // behaviour); a named device takes effect on the next stream open
        // (restart), and an absent device falls back to the default gracefully.
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(crate::t!(SetOutputDevice));
            let selected = config
                .audio
                .output_device
                .clone()
                .unwrap_or_else(|| crate::t!(SetSystemDefault).to_owned());
            egui::ComboBox::from_id_salt("settings-audio-device")
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(
                            config.audio.output_device.is_none(),
                            crate::t!(SetSystemDefault),
                        )
                        .clicked()
                    {
                        config.audio.output_device = None;
                        save_config(config);
                    }
                    for name in &state.audio_output_devices {
                        let on = config.audio.output_device.as_deref() == Some(name.as_str());
                        if ui.selectable_label(on, name).clicked() {
                            config.audio.output_device = Some(name.clone());
                            save_config(config);
                        }
                    }
                });
            ui.weak(crate::t!(SetRestartToApply));
        });

        // Manual persist for anything still in-flight; the live gain is already
        // applied above.
        if ui.button(crate::t!(SetSaveAudio)).clicked() {
            save_config(config);
        }
    }

    // Sample rate: persisted only — a live change needs an audio-stream
    // (and APU) rebuild. Offer the two common presets plus a numeric edit.
    ui.horizontal(|ui| {
        ui.label(crate::t!(SetSampleRate));
        egui::ComboBox::from_id_salt("settings-sample-rate")
            .selected_text(format!("{}", config.audio.sample_rate))
            .show_ui(ui, |ui| {
                for rate in [44_100_u32, 48_000] {
                    ui.selectable_value(&mut config.audio.sample_rate, rate, format!("{rate}"));
                }
            });
        ui.add(
            egui::DragValue::new(&mut config.audio.sample_rate)
                .speed(100.0)
                .range(8_000..=192_000),
        );
        ui.weak(crate::t!(SetRestartToApply));
    });

    // v2.8.0 Phase 1 — DRC latency target. Persisted only (the queue +
    // start-gate are sized at stream open).
    ui.horizontal(|ui| {
        ui.label(crate::t!(SetAudioLatency));
        ui.add(
            egui::DragValue::new(&mut config.audio.latency_ms)
                .speed(1.0)
                .range(20..=250)
                .suffix(" ms"),
        );
        ui.weak(crate::t!(SetRestartToApply));
    });

    // v2.8.0 Phase 1 — dynamic rate control toggle. Persisted only.
    ui.horizontal(|ui| {
        ui.checkbox(&mut config.audio.drc, crate::t!(SetDrc));
        ui.weak(crate::t!(SetDrcNote));
    });

    ui.add_space(4.0);
    // v1.0.0 — reset the Audio section to defaults; re-apply the live gain.
    if reset_to_defaults_button(ui, &mut state.reset_audio_armed, crate::t!(SetSectionAudio)) {
        config.audio = crate::config::AudioConfig::default();
        state.apply.audio_gain = true;
        state.apply.apu_channels = true;
        state.apply.apu_channel_gain = true;
        // v1.1.0 / v1.7.0 H3 — re-apply the EQ + stereo DSP (reset to flat /
        // bypass) so the live output stage matches the reset config.
        state.apply.audio_eq = true;
        state.apply.audio_stereo = true;
        save_config(config);
    }
}

/// v2.8.0 Phase 3 — run-ahead depth. Applied live (the produce path reads the
/// config each frame). v3.8.2: where the build cannot run ahead (`available`,
/// [`crate::runahead::AVAILABLE`]) the reason stands in its place; the browser
/// showed the control and ignored it.
fn run_ahead_setting(ui: &mut egui::Ui, config: &mut Config, available: bool) {
    if !available {
        ui.weak(crate::t!(RunAheadNotInBrowser));
        return;
    }
    ui.horizontal(|ui| {
        ui.label(crate::t!(SetRunAhead));
        ui.add(
            egui::DragValue::new(&mut config.input.run_ahead)
                .speed(0.05)
                .range(0..=3),
        );
        ui.weak(crate::t!(SetRunAheadNote));
    });
}

/// The Advanced section: run-ahead depth + rewind enable / window / keyframe.
pub fn advanced_section(ui: &mut egui::Ui, state: &mut SettingsPanelState, config: &mut Config) {
    ui.heading(crate::t!(SetLatency));

    run_ahead_setting(ui, config, crate::runahead::AVAILABLE);

    ui.add_space(8.0);
    ui.heading(crate::t!(SetRewind));

    // Enabled: applied live — the running Nes arms / frees the ring.
    if ui
        .checkbox(&mut config.rewind.enabled, crate::t!(SetEnabled))
        .changed()
    {
        state.apply.rewind_enabled = true;
    }

    // Window + keyframe period: persisted only — they size the ring when it
    // is armed, so editing them while rewind is already on does not resize
    // the live buffer.
    ui.horizontal(|ui| {
        ui.label(crate::t!(SetRewindMemory));
        rewind_memory(ui, &mut config.rewind);
        ui.weak(crate::t!(SetRestartToApply));
    });
    ui.horizontal(|ui| {
        ui.label(crate::t!(SetKeyframePeriod));
        ui.add(
            egui::DragValue::new(&mut config.rewind.keyframe_period)
                .speed(1.0)
                .range(1..=600),
        );
        ui.weak(crate::t!(SetRestartToApply));
    });

    ui.add_space(8.0);
    ui.heading(crate::t!(SetAccuracy));
    // v2.1.4 F2.3 — optional OAM decay. OFF by default is byte-identical to a
    // decay-free core (the determinism oracle / AccuracyCoin / TAS / netplay are
    // unaffected); ON models the 2C02's dynamic sprite-RAM decay when rendering is
    // disabled (NTSC/Dendy only). Pushed to the core live via `oam_decay`.
    if ui
        .checkbox(&mut config.emulation.oam_decay, crate::t!(SetOamDecay))
        .on_hover_text(crate::t!(SetOamDecayHover))
        .changed()
    {
        state.apply.oam_decay = true;
        save_config(config);
    }

    // v2.9.8 — the Famicom console model. OFF by default (the NES model) is
    // byte-identical. ON models the Famicom's reset wiring: the PPU is past its
    // warm-up when the CPU starts, and Reset does not reach the PPU. It takes
    // full effect from the next power-cycle or ROM load.
    if ui
        .checkbox(
            &mut config.emulation.famicom_console,
            crate::t!(SetFamicomConsole),
        )
        .on_hover_text(crate::t!(SetFamicomConsoleHover))
        .changed()
    {
        state.apply.console_model = true;
        save_config(config);
    }

    // v3.1.0 — the MMC3 IRQ revision for mapper-4 games (`auto` = the header).
    // Like the console model it takes effect at the next ROM load or power
    // cycle, through the same push.
    {
        use crate::config::Mmc3IrqRevision as R;
        let label = |r: R| match r {
            R::Auto => crate::t!(SetMmc3RevAuto).to_string(),
            R::Sharp => crate::t!(SetMmc3RevSharp).to_string(),
            R::Alternate => crate::t!(SetMmc3RevAlternate).to_string(),
        };
        let before = config.emulation.mmc3_irq_revision;
        ui.horizontal(|ui| {
            ui.label(crate::t!(SetMmc3Revision))
                .on_hover_text(crate::t!(SetMmc3RevisionHover));
            egui::ComboBox::from_id_salt("emu-mmc3-revision")
                .selected_text(label(before))
                .show_ui(ui, |ui| {
                    for r in [R::Auto, R::Sharp, R::Alternate] {
                        ui.selectable_value(&mut config.emulation.mmc3_irq_revision, r, label(r));
                    }
                });
        });
        if config.emulation.mmc3_irq_revision != before {
            state.apply.console_model = true;
            save_config(config);
        }
    }

    // v3.7.4 (MD-3) — the PPU open-bus decay. A hardware option (movies record
    // it, netplay peers must match it), applied live through its own
    // `SettingsApply::open_bus_decay` flag. Presets in NTSC CPU cycles, in
    // ascending order; a hand-edited in-range value shows as itself.
    {
        const PRESETS: [(u32, &str); 6] = [
            (7_159, "4 ms"),
            (14_318, "8 ms"),
            (21_477, "12 ms"),
            (rustynes_core::OPEN_BUS_DECAY_DEFAULT_NTSC_CYCLES, "21 ms"),
            (53_693, "30 ms"),
            (rustynes_core::OPEN_BUS_DECAY_LEGACY_NTSC_CYCLES, "559 ms"),
        ];
        let label = |c: u32| {
            PRESETS.iter().find(|(v, _)| *v == c).map_or_else(
                || format!("{c} {}", crate::t!(SetOpenBusDecayCycles)),
                |(v, ms)| {
                    if *v == rustynes_core::OPEN_BUS_DECAY_DEFAULT_NTSC_CYCLES {
                        format!("{ms} ({})", crate::t!(SetOpenBusDecayDefault))
                    } else if *v == rustynes_core::OPEN_BUS_DECAY_LEGACY_NTSC_CYCLES {
                        format!("{ms} ({})", crate::t!(SetOpenBusDecayLegacy))
                    } else {
                        (*ms).to_string()
                    }
                },
            )
        };
        // Shown as the core will run it: a hand-edited value outside the core's
        // range is clamped here too, so the box never names a decay the core
        // is not using (v3.7.4 review).
        config.emulation.ppu_open_bus_decay_cycles =
            rustynes_core::clamp_open_bus_decay_cycles(config.emulation.ppu_open_bus_decay_cycles);
        let before = config.emulation.ppu_open_bus_decay_cycles;
        ui.horizontal(|ui| {
            ui.label(crate::t!(SetOpenBusDecay))
                .on_hover_text(crate::t!(SetOpenBusDecayHover));
            egui::ComboBox::from_id_salt("emu-open-bus-decay")
                .selected_text(label(before))
                .show_ui(ui, |ui| {
                    for (v, _) in PRESETS {
                        ui.selectable_value(
                            &mut config.emulation.ppu_open_bus_decay_cycles,
                            v,
                            label(v),
                        );
                    }
                });
        });
        if config.emulation.ppu_open_bus_decay_cycles != before {
            state.apply.open_bus_decay = true;
            save_config(config);
        }
    }

    // v3.8.0 — the 2A03's unexpected reload DMA (ACC-10) and the MMC5A
    // (AO-12). Hardware options, applied live through
    // `SettingsApply::chip_revisions`.
    let reload = ui
        .checkbox(
            &mut config.emulation.dmc_unexpected_reload,
            crate::t!(SetUnexpectedReloadDma),
        )
        .on_hover_text(crate::t!(SetUnexpectedReloadDmaHover));
    let mmc5a = ui
        .checkbox(&mut config.emulation.mmc5a, crate::t!(SetMmc5a))
        .on_hover_text(crate::t!(SetMmc5aHover));
    if reload.changed() || mmc5a.changed() {
        state.apply.chip_revisions = true;
        save_config(config);
    }

    // v2.2.3 — the specialized PPU fast dot path. NOT an accuracy toggle: both
    // paths emit the identical framebuffer/audio/cycle count (pinned every frame
    // by `fast_dotloop_diff`), so this is a performance selector with an escape
    // hatch, defaulted on. Grouped under Accuracy because it is pushed through
    // the same core-knob path, and labelled to say plainly that it is not one.
    if ui
        .checkbox(
            &mut config.emulation.fast_dotloop,
            crate::t!(SetFastDotPath),
        )
        .on_hover_text(crate::t!(SetFastDotPathHover))
        .changed()
    {
        state.apply.fast_dotloop = true;
        save_config(config);
    }

    ui.add_space(8.0);
    enhancements_section(ui, state, config);

    ui.add_space(4.0);
    // v1.0.0 — reset run-ahead + rewind to defaults; re-arm the rewind ring.
    if reset_to_defaults_button(
        ui,
        &mut state.reset_advanced_armed,
        crate::t!(SetSectionLatencyRewind),
    ) {
        reset_advanced(state, config);
        save_config(config);
    }
}

/// The Latency & Rewind section's "Reset to defaults": every setting it owns
/// back to default, and a live-apply flag for each one the running core holds,
/// so the reset takes effect now rather than at the next launch. Split out of
/// the UI so a test can pin the flags.
fn reset_advanced(state: &mut SettingsPanelState, config: &mut Config) {
    config.input.run_ahead = crate::config::InputConfig::default().run_ahead;
    config.rewind = crate::config::RewindConfig::default();
    config.enhancements = crate::config::EnhancementsConfig::default();
    // v2.9.7: `enhancements` carries the overclock, which reaches the core
    // only through this flag; without it a reset left the old extra
    // scanlines running (CodeRabbit on #577).
    state.apply.overclock = true;
    // v2.1.4 F2.3 — reset OAM decay to its default (off) too, and push it live.
    config.emulation = crate::config::EmulationConfig::default();
    state.apply.rewind_enabled = true;
    state.apply.oam_decay = true;
    // v2.9.8 — the default is the NES model; push it so a reset takes effect
    // on the running core's next Reset rather than at the next launch.
    state.apply.console_model = true;
    // `EmulationConfig::default()` restores `fast_dotloop = true`, so the
    // reset must re-push it too (a user who had turned it off gets the
    // default back live, not on next launch).
    state.apply.fast_dotloop = true;
}

/// v1.5.0 "Lens" Workstream D3 — the grouped "Enhancements" settings (à la
/// `GeraNES`' Improvements window / Mesen2's emulation enhancements). These are
/// non-accuracy *enhancement* modes; each is OFF / neutral by default, clearly
/// labelled, and **never part of the determinism oracle / `AccuracyCoin` / TAS /
/// netplay paths**.
///
/// The rewind memory limit (above, in the Rewind group) is the third
/// enhancement-adjacent knob. The sprite-limit toggle below is staged: the
/// cycle-accurate core has no hook to disable the sprite limit, so it persists
/// the user's intent and changes nothing. The overclock is live since v2.9.7
/// (`SettingsApply::overclock`), held at stock timing under movies and netplay.
fn enhancements_section(ui: &mut egui::Ui, state: &mut SettingsPanelState, config: &mut Config) {
    egui::CollapsingHeader::new(crate::t!(SetEnhancements))
        .id_salt("settings-enhancements")
        .default_open(false)
        .show(ui, |ui| {
            ui.weak(crate::t!(SetEnhancementsNote));

            // v3.1.0: live. The checkbox pushes through the same apply flag as
            // the overclocks (`App::apply_overclock`).
            let mut changed = ui
                .checkbox(
                    &mut config.enhancements.disable_sprite_limit,
                    crate::t!(SetDisableSpriteLimit),
                )
                .changed();
            if changed {
                state.apply.overclock = true;
            }
            ui.indent("enh-sprite-note", |ui| {
                ui.weak(crate::t!(SetEnhSpriteInert));
            });

            // v3.6.2: the per-game picture corrections (Rad Racer), on unless
            // turned off here; same apply flag as the sprite limit.
            if ui
                .checkbox(
                    &mut config.enhancements.disable_game_corrections,
                    crate::t!(SetDisableGameCorrections),
                )
                .changed()
            {
                state.apply.overclock = true;
            }
            ui.indent("enh-corrections-note", |ui| {
                ui.weak(crate::t!(SetEnhGameCorrectionsNote));
            });

            ui.horizontal(|ui| {
                ui.label(crate::t!(SetOverclock));
                let overclock_changed = ui
                    .add(
                        egui::DragValue::new(&mut config.enhancements.overclock_scanlines)
                            .speed(1.0)
                            .range(0..=80),
                    )
                    .changed();
                if overclock_changed {
                    state.apply.overclock = true;
                }
                changed |= overclock_changed;
            });
            ui.indent("enh-overclock-note", |ui| {
                ui.weak(crate::t!(SetEnhOverclockNote));
            });

            // v3.1.0 (`T-CPU-OVERCLOCK`): the CPU-multiplier overclock. 0 and 1
            // both mean stock; the combo writes 0 for stock so an untouched
            // config stays at its default.
            ui.horizontal(|ui| {
                ui.label(crate::t!(SetCpuOverclock));
                // Clamped as the core clamps it, so a hand-edited config
                // shows the multiplier that actually runs.
                let current = config
                    .enhancements
                    .cpu_overclock
                    .clamp(1, rustynes_core::MAX_CPU_OVERCLOCK);
                let label = |k: u8| {
                    if k == 1 {
                        crate::t!(SetCpuOverclockOff).to_string()
                    } else {
                        format!("x{k}")
                    }
                };
                let mut chosen = current;
                egui::ComboBox::from_id_salt("enh-cpu-overclock")
                    .selected_text(label(current))
                    .show_ui(ui, |ui| {
                        for k in 1..=rustynes_core::MAX_CPU_OVERCLOCK {
                            ui.selectable_value(&mut chosen, k, label(k));
                        }
                    });
                if chosen != current {
                    config.enhancements.cpu_overclock = if chosen == 1 { 0 } else { chosen };
                    state.apply.overclock = true;
                    changed = true;
                }
            });
            ui.indent("enh-cpu-overclock-note", |ui| {
                ui.weak(crate::t!(SetEnhCpuOverclockNote));
            });

            // The rewind memory limit cross-links the Rewind group above (the
            // enhancement-adjacent third knob), surfaced here for grouping.
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(crate::t!(SetMaxRewind));
                changed |= rewind_memory(ui, &mut config.rewind);
                ui.weak(crate::t!(SetMaxRewindNote));
            });

            if changed {
                save_config(config);
            }
        });
    // The enhancement toggles do not yet drive a live core apply (no core hook);
    // they are persisted by the auto-save backstop + the explicit save above.
    let _ = state;
}

/// The rewind memory limit (v3.8.2), as both the Rewind and the Enhancements
/// group offer it. Whether the player changed it: an old file's budget is left as
/// it is until then.
fn rewind_memory(ui: &mut egui::Ui, rewind: &mut crate::config::RewindConfig) -> bool {
    let mut mib = rewind.memory_mib();
    let changed = ui
        .add(
            egui::DragValue::new(&mut mib)
                .speed(1.0)
                .range(crate::config::RewindConfig::MEMORY_MIB)
                .suffix(" MiB"),
        )
        .on_hover_text(crate::t!(SetRewindMemoryHover))
        .changed();
    if changed {
        rewind.set_memory_mib(mib);
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where `text` is drawn in one frame of `add`, if it is.
    fn find_text(
        ctx: &egui::Context,
        input: egui::RawInput,
        text: &str,
        mut add: impl FnMut(&mut egui::Ui),
    ) -> Option<egui::Rect> {
        let mut output = ctx.run_ui(input, |ui| add(ui));
        // Nothing paints here; egui wants unused textures dropped on purpose.
        output.textures_delta.clear();
        output
            .shapes
            .iter()
            .find_map(|clipped| match &clipped.shape {
                egui::Shape::Text(t) if t.galley.text() == text => Some(t.visual_bounding_rect()),
                _ => None,
            })
    }

    /// v3.8.2 (S4.9) — showing the rewind memory limit leaves an old file's odd
    /// budget alone (one "second" was 11.7 MiB); dragging it chooses a new one.
    #[test]
    fn the_rewind_limit_is_only_set_by_the_player() {
        use egui::{Event, PointerButton, pos2, vec2};
        let old = crate::config::RewindConfig {
            memory_mib: None,
            max_seconds: 1,
            ..Default::default()
        };
        let mut rewind = old;
        let ctx = egui::Context::default();
        let mut show = |events| {
            find_text(&ctx, screen(events), "12", |ui| {
                rewind_memory(ui, &mut rewind);
            })
        };
        show(vec![]);
        let at = show(vec![]).expect("shown rounded up").center();
        let button = |pressed, pos| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        show(vec![Event::PointerMoved(at)]);
        show(vec![Event::PointerMoved(pos2(500.0, 500.0))]);
        let shown = rewind;
        let mut show = |events| {
            find_text(&ctx, screen(events), "12", |ui| {
                rewind_memory(ui, &mut rewind);
            })
        };
        show(vec![Event::PointerMoved(at)]);
        show(vec![button(true, at)]);
        let to = at + vec2(60.0, 0.0);
        show(vec![Event::PointerMoved(to)]);
        show(vec![button(false, to)]);
        assert_eq!(shown, old, "not by being looked at");
        assert!(rewind.memory_mib > Some(12), "{rewind:?}");
    }

    fn screen(events: Vec<egui::Event>) -> egui::RawInput {
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(900.0, 4000.0),
            )),
            events,
            ..Default::default()
        }
    }

    /// v3.8.2 (S4.12) — where a build cannot run ahead, the page offers no depth
    /// and says why; where it can, it offers one.
    #[test]
    fn run_ahead_is_offered_only_where_it_works() {
        let mut cfg = Config::default();
        let ctx = egui::Context::default();
        let mut shown = |what: &str, available| {
            find_text(&ctx, screen(vec![]), what, |ui| {
                ui.set_min_width(4000.0);
                run_ahead_setting(ui, &mut cfg, available);
            })
            .is_some()
        };
        let (control, reason) = (crate::t!(SetRunAhead), crate::t!(RunAheadNotInBrowser));
        assert!(shown(control, true) && !shown(reason, true));
        assert!(!shown(control, false) && shown(reason, false));
    }

    /// v3.7.5 — the audio page offers the rhythm ROM, unset by default.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_audio_page_offers_the_rhythm_rom() {
        let (mut state, mut cfg) = (SettingsPanelState::default(), Config::default());
        assert_eq!(cfg.audio.epsm_rhythm_rom, None);
        let ctx = egui::Context::default();
        let found = find_text(&ctx, screen(vec![]), crate::t!(SetBrowseRhythmRom), |ui| {
            audio_section(ui, &mut state, &mut cfg);
        });
        assert!(found.is_some());
    }

    /// v3.7.5 — the audio page shows the "Louder EPSM" switch, off by default.
    /// The label is looked up as the panel looks it up, so a locale changed by
    /// another test cannot make this one fail.
    #[test]
    fn the_audio_page_offers_the_louder_epsm() {
        let (mut state, mut cfg) = (SettingsPanelState::default(), Config::default());
        assert!(!cfg.audio.epsm_louder);
        let ctx = egui::Context::default();
        let found = find_text(&ctx, screen(vec![]), crate::t!(SetEpsmLouder), |ui| {
            audio_section(ui, &mut state, &mut cfg);
        });
        assert!(found.is_some());
        assert!(!state.apply.epsm_louder, "nothing changed yet");
    }

    /// v3.7.5 — clicking the switch turns it on, asks the app to apply it, and
    /// tells the caller to save; a second click turns it off.
    #[test]
    fn clicking_the_louder_epsm_switch_applies_it() {
        let (mut state, mut cfg) = (SettingsPanelState::default(), Config::default());
        let ctx = egui::Context::default();
        let at = find_text(&ctx, screen(vec![]), crate::t!(SetEpsmLouder), |ui| {
            epsm_louder_switch(ui, &mut state, &mut cfg);
        })
        .unwrap()
        .center();
        for want in [true, false] {
            state.apply.epsm_louder = false;
            let mut saves = 0;
            for pressed in [true, false] {
                let events = vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::default(),
                    },
                ];
                let _ = find_text(&ctx, screen(events), crate::t!(SetEpsmLouder), |ui| {
                    saves += u32::from(epsm_louder_switch(ui, &mut state, &mut cfg));
                });
            }
            assert_eq!(cfg.audio.epsm_louder, want);
            assert!(state.apply.epsm_louder);
            assert_eq!(saves, 1);
        }
    }

    /// v3.7.4 VC-2 — the selector's preset and named palette exclude each
    /// other, and the editor seed follows the preset.
    #[test]
    fn palette_choice_presets_and_named_palettes_exclude_each_other() {
        use rustynes_core::rustynes_ppu::{DecoderPreset, NES_PALETTE, generate_decoder_palette};
        let mut cfg = Config::default();
        assert_eq!(PaletteChoice::of(&cfg), PaletteChoice::BuiltIn);
        assert_eq!(resolve_active_base_palette(&cfg), NES_PALETTE);

        cfg.graphics.active_palette = Some("mine".to_string());
        PaletteChoice::Preset(DecoderPreset::Cxa1870sUsa).store(&mut cfg);
        assert_eq!(cfg.graphics.active_palette, None);
        assert_eq!(cfg.graphics.palette_preset.as_deref(), Some("cxa1870s-usa"));
        assert_eq!(
            PaletteChoice::of(&cfg),
            PaletteChoice::Preset(DecoderPreset::Cxa1870sUsa)
        );
        assert_eq!(
            resolve_active_base_palette(&cfg),
            generate_decoder_palette(DecoderPreset::Cxa1870sUsa)
        );

        PaletteChoice::Named("mine".to_string()).store(&mut cfg);
        assert_eq!(cfg.graphics.palette_preset, None);
        assert_eq!(
            PaletteChoice::of(&cfg),
            PaletteChoice::Named("mine".to_string())
        );

        PaletteChoice::BuiltIn.store(&mut cfg);
        assert_eq!(cfg.graphics.palette_preset, None);
        assert_eq!(cfg.graphics.active_palette, None);

        // An unknown id (a future preset, a typo) reads as unset.
        cfg.graphics.palette_preset = Some("blackstripe".to_string());
        assert_eq!(PaletteChoice::of(&cfg), PaletteChoice::BuiltIn);
    }

    #[test]
    fn take_apply_drains_and_resets() {
        let mut state = SettingsPanelState {
            apply: SettingsApply {
                ntsc_filter: true,
                rewind_enabled: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let first = state.take_apply();
        assert!(first.ntsc_filter);
        assert!(first.rewind_enabled);
        assert!(first.any());
        // A second poll comes back empty (the flag is taken, like
        // `take_bindings_dirty`).
        let second = state.take_apply();
        assert!(!second.any());
    }

    /// The reset must push every setting the running core holds, or it takes
    /// effect only at the next launch. The overclock flag was missing in the
    /// first v2.9.7 draft (a review finding on #577).
    #[test]
    fn reset_advanced_pushes_what_it_resets() {
        let mut state = SettingsPanelState::default();
        let mut config = Config::default();
        config.enhancements.overclock_scanlines = 40;
        config.enhancements.cpu_overclock = 3;
        config.emulation.famicom_console = true;
        reset_advanced(&mut state, &mut config);
        assert_eq!(config.enhancements.overclock_scanlines, 0);
        assert_eq!(config.enhancements.cpu_overclock, 0, "back to stock");
        assert!(!config.emulation.famicom_console, "back to the NES model");
        let apply = state.take_apply();
        assert!(apply.overclock, "the reset overclock reaches the core");
        assert!(apply.rewind_enabled && apply.oam_decay && apply.fast_dotloop);
        assert!(
            apply.console_model,
            "the reset console model reaches the core"
        );
    }

    #[test]
    fn default_apply_is_inert() {
        assert!(!SettingsApply::default().any());
    }

    /// v3.8.2 — a file chosen in a section that is closed by the time it is read is used
    /// all the same, and the settings are saved: no window is there to notice.
    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    fn a_chosen_file_is_used_with_its_section_closed() {
        use crate::after_ui::is_queued;
        let (mut state, mut config) = (SettingsPanelState::default(), Config::default());
        let saved = |ok: bool, what: &str| {
            assert_eq!(is_queued(), ok, "{what}");
            crate::debugger::PanelStates::default().after_the_pass(None);
        };
        saved(is_queued(), "what another test left");
        let path = PathBuf::from("bios");
        let size = crate::fds_firmware::BIOS_SIZE;
        bios_chosen(&mut state, &mut config, path.clone(), Ok(vec![0; size + 1]));
        assert_eq!(config.fds.bios_path, None);
        saved(false, "too long for a BIOS");
        bios_chosen(&mut state, &mut config, path.clone(), Ok(vec![0; size]));
        assert_eq!(config.fds.bios_path.as_ref(), Some(&path));
        saved(true, "a BIOS");
        let refused = Err("palette file x: too short".to_owned());
        palette_chosen(&mut state, &mut config, "bad".into(), refused);
        assert!(state.palette_import_status.contains("too short"));
        assert_eq!(PaletteChoice::of(&config), PaletteChoice::BuiltIn);
        saved(false, "no palette");
        palette_chosen(&mut state, &mut config, "mine".into(), Ok([[7; 3]; 64]));
        assert_eq!(state.palette_import_status, "", "the last one worked");
        assert_eq!(
            PaletteChoice::of(&config),
            PaletteChoice::Named("mine".into())
        );
        assert!(state.take_apply().palette_select);
        saved(true, "a palette");
        let read = Err(crate::rhythm_firmware::ReadError::Size(3));
        rhythm_chosen(&mut state, &mut config, path, read);
        assert!(config.audio.epsm_rhythm_rom.is_none() && state.rhythm_rom_status.is_some());
        saved(false, "no rhythm ROM");
        preset_chosen(&mut state, &mut config, Err(std::io::Error::other("gone")));
        assert!(state.preset_import_status.contains("gone"));
        saved(false, "no preset");
    }
}
