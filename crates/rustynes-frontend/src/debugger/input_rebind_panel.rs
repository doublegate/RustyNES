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
//! Input rebinding modal (T-52-007; gamepad rows added v1.6.0 Sprint 2).
//!
//! Flow:
//!
//! 1. The user clicks a binding row's "rebind" button.
//! 2. The panel switches into "capturing" mode and shows a modal that
//!    listens for the next input. Keyboard slots capture the next key
//!    press (winit window event); gamepad slots capture the next
//!    `gilrs::Button` press (native only).
//! 3. The captured value writes back into the in-memory [`Config`] and
//!    flags the bindings dirty so the live input maps are rebuilt (the
//!    rebind takes effect immediately, not just after restart).
//! 4. "Save" persists the config to disk via [`Config::save`]. "Reset to
//!    defaults" reverts to [`Config::default`].
//!
//! The TOML-on-disk format is unchanged for keyboard bindings; the
//! `[input.gamepad*]` sections are new but `#[serde(default)]`, so older
//! files keep working.

use std::borrow::Cow;

use winit::event::{ElementState, WindowEvent};
use winit::keyboard::{KeyCode, PhysicalKey};

use crate::config::Config;

/// Which binding the user is currently rebinding (if any). Keyboard and
/// gamepad slots are distinguished so the capture path knows which kind
/// of event to listen for.
#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum Slot {
    // Player 1 keyboard.
    P1Up,
    P1Down,
    P1Left,
    P1Right,
    P1A,
    P1B,
    P1Select,
    P1Start,
    // Player 2 keyboard.
    P2Up,
    P2Down,
    P2Left,
    P2Right,
    P2A,
    P2B,
    P2Select,
    P2Start,
    // Player 3 keyboard (v1.7.0, Four Score).
    P3Up,
    P3Down,
    P3Left,
    P3Right,
    P3A,
    P3B,
    P3Select,
    P3Start,
    // Player 4 keyboard (v1.7.0, Four Score).
    P4Up,
    P4Down,
    P4Left,
    P4Right,
    P4A,
    P4B,
    P4Select,
    P4Start,
    // System keyboard.
    Quit,
    SaveState,
    LoadState,
    Rewind,
    Reset,
    PowerCycle,
    DebugOverlay,
    // System keyboard (v1.2.0 Workstream H2 — the remaining hotkeys, made
    // rebindable so the inline menu accelerator labels track the registry).
    OpenRom,
    MovieRecord,
    MoviePlay,
    MovieBranch,
    DiskSwap,
    InsertCoin,
    #[cfg(not(target_arch = "wasm32"))]
    RaceRestart,
    #[cfg(not(target_arch = "wasm32"))]
    RaceGhostOff,
    Fullscreen,
    ToggleMenuBar,
    FastForward,
    FrameAdvance,
    Pause,
    SpeedUp,
    SpeedDown,
    SpeedReset,
    // Player 1 gamepad.
    G1Up,
    G1Down,
    G1Left,
    G1Right,
    G1A,
    G1B,
    G1Select,
    G1Start,
    // Player 2 gamepad.
    G2Up,
    G2Down,
    G2Left,
    G2Right,
    G2A,
    G2B,
    G2Select,
    G2Start,
    // Player 3 gamepad (v1.7.0, Four Score).
    G3Up,
    G3Down,
    G3Left,
    G3Right,
    G3A,
    G3B,
    G3Select,
    G3Start,
    // Player 4 gamepad (v1.7.0, Four Score).
    G4Up,
    G4Down,
    G4Left,
    G4Right,
    G4A,
    G4B,
    G4Select,
    G4Start,
    // v3.5.0 (`FE-07`) — expansion-device keys (keyboard slots).
    /// The Famicom microphone's hold-to-talk key.
    Microphone,
    /// Power Pad / Family Trainer mat button `n + 1` (`0..12`).
    PowerPad(u8),
    /// Family BASIC keyboard matrix position `n` (`0..72`).
    FamilyKey(u8),
}

impl Slot {
    /// `true` if this slot binds a gamepad button (captured from gilrs);
    /// `false` for keyboard slots (captured from winit key events).
    const fn is_gamepad(self) -> bool {
        matches!(
            self,
            Self::G1Up
                | Self::G1Down
                | Self::G1Left
                | Self::G1Right
                | Self::G1A
                | Self::G1B
                | Self::G1Select
                | Self::G1Start
                | Self::G2Up
                | Self::G2Down
                | Self::G2Left
                | Self::G2Right
                | Self::G2A
                | Self::G2B
                | Self::G2Select
                | Self::G2Start
                | Self::G3Up
                | Self::G3Down
                | Self::G3Left
                | Self::G3Right
                | Self::G3A
                | Self::G3B
                | Self::G3Select
                | Self::G3Start
                | Self::G4Up
                | Self::G4Down
                | Self::G4Left
                | Self::G4Right
                | Self::G4A
                | Self::G4B
                | Self::G4Select
                | Self::G4Start
        )
    }
}

/// Keyboard rows: player 1, player 2, and the system actions.
const KB_ROWS: &[(Slot, &str)] = &[
    (Slot::P1Up, "Player1 Up"),
    (Slot::P1Down, "Player1 Down"),
    (Slot::P1Left, "Player1 Left"),
    (Slot::P1Right, "Player1 Right"),
    (Slot::P1A, "Player1 A"),
    (Slot::P1B, "Player1 B"),
    (Slot::P1Select, "Player1 Select"),
    (Slot::P1Start, "Player1 Start"),
    (Slot::P2Up, "Player2 Up"),
    (Slot::P2Down, "Player2 Down"),
    (Slot::P2Left, "Player2 Left"),
    (Slot::P2Right, "Player2 Right"),
    (Slot::P2A, "Player2 A"),
    (Slot::P2B, "Player2 B"),
    (Slot::P2Select, "Player2 Select"),
    (Slot::P2Start, "Player2 Start"),
    (Slot::P3Up, "Player3 Up"),
    (Slot::P3Down, "Player3 Down"),
    (Slot::P3Left, "Player3 Left"),
    (Slot::P3Right, "Player3 Right"),
    (Slot::P3A, "Player3 A"),
    (Slot::P3B, "Player3 B"),
    (Slot::P3Select, "Player3 Select"),
    (Slot::P3Start, "Player3 Start"),
    (Slot::P4Up, "Player4 Up"),
    (Slot::P4Down, "Player4 Down"),
    (Slot::P4Left, "Player4 Left"),
    (Slot::P4Right, "Player4 Right"),
    (Slot::P4A, "Player4 A"),
    (Slot::P4B, "Player4 B"),
    (Slot::P4Select, "Player4 Select"),
    (Slot::P4Start, "Player4 Start"),
    (Slot::Quit, "Quit"),
    (Slot::SaveState, "Save state"),
    (Slot::LoadState, "Load state"),
    (Slot::Rewind, "Rewind (hold)"),
    (Slot::Reset, "Reset"),
    (Slot::PowerCycle, "Power cycle"),
    (Slot::DebugOverlay, "Debug overlay"),
    (Slot::OpenRom, "Open ROM"),
    (Slot::Pause, "Pause / resume"),
    (Slot::FrameAdvance, "Frame advance"),
    (Slot::FastForward, "Fast forward (hold)"),
    (Slot::Fullscreen, "Fullscreen"),
    (Slot::ToggleMenuBar, "Toggle menu bar"),
    (Slot::SpeedUp, "Speed up"),
    (Slot::SpeedDown, "Speed down"),
    (Slot::SpeedReset, "Speed reset"),
    (Slot::MovieRecord, "Movie record"),
    (Slot::MoviePlay, "Movie play"),
    (Slot::MovieBranch, "Movie branch"),
    (Slot::DiskSwap, "Swap disk side (FDS)"),
    (Slot::InsertCoin, "Insert coin (Vs.)"),
    #[cfg(not(target_arch = "wasm32"))]
    (Slot::RaceRestart, "Restart ghost race"),
    #[cfg(not(target_arch = "wasm32"))]
    (Slot::RaceGhostOff, "Turn ghost off"),
];

/// Gamepad rows: player 1 and player 2. Rendered (and captured) only on
/// native builds — wasm32 has no gilrs runtime.
const PAD_ROWS: &[(Slot, &str)] = &[
    (Slot::G1Up, "Pad1 Up"),
    (Slot::G1Down, "Pad1 Down"),
    (Slot::G1Left, "Pad1 Left"),
    (Slot::G1Right, "Pad1 Right"),
    (Slot::G1A, "Pad1 A"),
    (Slot::G1B, "Pad1 B"),
    (Slot::G1Select, "Pad1 Select"),
    (Slot::G1Start, "Pad1 Start"),
    (Slot::G2Up, "Pad2 Up"),
    (Slot::G2Down, "Pad2 Down"),
    (Slot::G2Left, "Pad2 Left"),
    (Slot::G2Right, "Pad2 Right"),
    (Slot::G2A, "Pad2 A"),
    (Slot::G2B, "Pad2 B"),
    (Slot::G2Select, "Pad2 Select"),
    (Slot::G2Start, "Pad2 Start"),
    (Slot::G3Up, "Pad3 Up"),
    (Slot::G3Down, "Pad3 Down"),
    (Slot::G3Left, "Pad3 Left"),
    (Slot::G3Right, "Pad3 Right"),
    (Slot::G3A, "Pad3 A"),
    (Slot::G3B, "Pad3 B"),
    (Slot::G3Select, "Pad3 Select"),
    (Slot::G3Start, "Pad3 Start"),
    (Slot::G4Up, "Pad4 Up"),
    (Slot::G4Down, "Pad4 Down"),
    (Slot::G4Left, "Pad4 Left"),
    (Slot::G4Right, "Pad4 Right"),
    (Slot::G4A, "Pad4 A"),
    (Slot::G4B, "Pad4 B"),
    (Slot::G4Select, "Pad4 Select"),
    (Slot::G4Start, "Pad4 Start"),
];

/// Persistent state of the rebinding panel.
#[derive(Debug, Default)]
pub struct InputPanelState {
    /// `Some(slot)` while listening for the next input.
    pending: Option<Slot>,
    /// `Some((slot, name))` if the next UI tick should apply a captured
    /// rebind (keycode name for keyboard slots, `gilrs::Button` name for
    /// gamepad slots).
    captured: Option<(Slot, String)>,
    /// Status text after save / failure.
    status: String,
    /// Set when a rebind (or reset) changed the config; the app polls
    /// [`Self::take_bindings_dirty`] to rebuild the live input maps.
    bindings_dirty: bool,
    /// The chooser for an export of the config (v3.8.2).
    #[cfg(not(target_arch = "wasm32"))]
    export: crate::after_ui::Chooser,
}

impl InputPanelState {
    /// `true` if currently waiting for an input capture (keyboard or
    /// gamepad). Used by the tests; the app gates keyboard input on the
    /// narrower [`Self::is_capturing_keyboard`].
    #[allow(dead_code)]
    pub const fn is_capturing(&self) -> bool {
        self.pending.is_some()
    }

    /// `true` if currently waiting for a *keyboard* capture (the app
    /// gates emulator keyboard input on this so the captured key doesn't
    /// also drive the game). A pending *gamepad* capture does not gate
    /// keyboard input.
    pub fn is_capturing_keyboard(&self) -> bool {
        self.pending.is_some_and(|s| !s.is_gamepad())
    }

    /// Return (and clear) whether a rebind changed the config since the
    /// last poll.
    pub fn take_bindings_dirty(&mut self) -> bool {
        core::mem::take(&mut self.bindings_dirty)
    }

    /// Maybe consume a window event as a *keyboard* rebinding capture.
    pub fn maybe_capture(&mut self, event: &WindowEvent) {
        let Some(slot) = self.pending else {
            return;
        };
        if slot.is_gamepad() {
            return;
        }
        let WindowEvent::KeyboardInput { event, .. } = event else {
            return;
        };
        if event.state != ElementState::Pressed {
            return;
        }
        let PhysicalKey::Code(code) = event.physical_key else {
            return;
        };
        if matches!(code, KeyCode::Escape) {
            self.pending = None;
            self.status = crate::t!(RebindCancelled).into();
            return;
        }
        let name = format!("{code:?}");
        self.captured = Some((slot, name));
        self.pending = None;
    }

    /// Maybe consume a `gilrs` event as a *gamepad* rebinding capture.
    /// Binds on the next `ButtonPressed`; ignores axis / release events
    /// and `Button::Unknown`. Native only.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn maybe_capture_gamepad(&mut self, event: &gilrs::EventType) {
        if let gilrs::EventType::ButtonPressed(btn, _) = *event {
            self.capture_button(btn);
        }
    }

    /// Pure capture step: bind `btn` to the pending gamepad slot, if any.
    /// Ignores `Button::Unknown` and non-gamepad pending slots. Factored
    /// out of [`Self::maybe_capture_gamepad`] so it's unit-testable
    /// without constructing an opaque `gilrs::Code`.
    #[cfg(not(target_arch = "wasm32"))]
    fn capture_button(&mut self, btn: gilrs::Button) {
        let Some(slot) = self.pending else {
            return;
        };
        if !slot.is_gamepad() || btn == gilrs::Button::Unknown {
            return;
        }
        self.captured = Some((slot, format!("{btn:?}")));
        self.pending = None;
    }
}

pub fn show(
    ctx: &egui::Context,
    detached: &mut std::collections::HashSet<&'static str>,
    open: &mut bool,
    state: &mut InputPanelState,
    config: &mut Config,
) {
    super::detachable_window(
        ctx,
        detached,
        "input",
        crate::t!(RebindTitle),
        super::WindowCfg {
            default_pos: Some([560.0, 64.0]),
            default_size: Some([460.0, 520.0]),
            resizable: Some(true),
            ..Default::default()
        },
        open,
        |ui| {
            body(ui, state, config);
        },
    );
}

/// The input-rebind window body, reusable from the always-on UX shell's
/// Settings -> Input tab. Applies any captured rebind from the previous input
/// event, then renders the Four Score / port-2 device controls and the
/// keyboard + gamepad binding grids. `state` is the SAME [`InputPanelState`]
/// the debugger owns, so the rebind-capture flow + `bindings_dirty` polling are
/// shared between the two surfaces.
/// v1.5.0 "Lens" Workstream D4 — render the device-specific config controls for
/// the selected port-2 expansion device. Marks `state.bindings_dirty` on any
/// change so the app reloads the input maps + device state. All defaults are
/// neutral / byte-identical.
fn device_config_ui(ui: &mut egui::Ui, state: &mut InputPanelState, config: &mut Config) {
    use crate::config::{ExpansionDevice, PowerPadLayout};

    match config.input.expansion_device {
        // SNES mouse: hardware sensitivity (the 2-bit serial report field) +
        // a frontend DPI multiplier on the host-mouse motion.
        ExpansionDevice::SnesMouse => {
            ui.group(|ui| {
                ui.label(egui::RichText::new(crate::t!(RebindSnesMouse)).strong());
                ui.horizontal(|ui| {
                    ui.label(crate::t!(RebindReportedSensitivity));
                    let mut sens = config.input.mouse_sensitivity.min(2);
                    egui::ComboBox::from_id_salt("dev-mouse-sens")
                        .selected_text(match sens {
                            0 => crate::t!(RebindLow),
                            1 => crate::t!(RebindMedium),
                            _ => crate::t!(RebindHigh),
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut sens, 0u8, crate::t!(RebindLow));
                            ui.selectable_value(&mut sens, 1u8, crate::t!(RebindMedium));
                            ui.selectable_value(&mut sens, 2u8, crate::t!(RebindHigh));
                        });
                    if sens != config.input.mouse_sensitivity {
                        config.input.mouse_sensitivity = sens;
                        state.bindings_dirty = true;
                    }
                });
                pointer_scale_slider(ui, state, config);
            });
        }
        // Arkanoid Vaus paddle: the frontend pointer-scale multiplier tunes how
        // far the paddle travels per host-mouse movement.
        ExpansionDevice::Vaus => {
            ui.group(|ui| {
                ui.label(egui::RichText::new(crate::t!(RebindVausPaddle)).strong());
                pointer_scale_slider(ui, state, config);
            });
        }
        // Power Pad / Family Trainer: the mat layout side (A / mirrored B).
        ExpansionDevice::PowerPad | ExpansionDevice::FamilyTrainer => {
            ui.group(|ui| {
                ui.label(egui::RichText::new("Power Pad / Family Trainer").strong());
                ui.horizontal(|ui| {
                    ui.label(crate::t!(RebindMatLayout));
                    let mut layout = config.input.power_pad_layout;
                    egui::ComboBox::from_id_salt("dev-powerpad-layout")
                        .selected_text(layout.label())
                        .show_ui(ui, |ui| {
                            for variant in [PowerPadLayout::SideA, PowerPadLayout::SideB] {
                                ui.selectable_value(&mut layout, variant, variant.label());
                            }
                        });
                    if layout != config.input.power_pad_layout {
                        config.input.power_pad_layout = layout;
                        state.bindings_dirty = true;
                    }
                });
            });
        }
        _ => {}
    }
}

/// v1.5.0 D4 — shared pointer DPI-scale slider (SNES mouse + Vaus).
fn pointer_scale_slider(ui: &mut egui::Ui, state: &mut InputPanelState, config: &mut Config) {
    let mut scale = config.input.pointer_scale.clamp(0.1, 8.0);
    if ui
        .add(egui::Slider::new(&mut scale, 0.1..=8.0).text(crate::t!(RebindPointerSpeed)))
        .changed()
    {
        config.input.pointer_scale = scale;
        state.bindings_dirty = true;
    }
}

pub fn body(ui: &mut egui::Ui, state: &mut InputPanelState, config: &mut Config) {
    // Apply any captured rebind from the previous input event.
    if let Some((slot, name)) = state.captured.take() {
        // v3.5.0 — a device slot resolves its name through `parse_keycode`
        // when the bindings are rebuilt, and an unknown name leaves the slot
        // unbound; refuse such a key here rather than report a rebind that
        // never takes effect (CodeRabbit on #624). Player slots are left as
        // they were.
        if refuses_capture(slot, &name) {
            state.status = crate::tf!(RebindKeyNotBindable, slot_display(slot), name);
        } else {
            apply_slot(config, slot, &name);
            state.status = crate::tf!(RebindRebound, slot_display(slot), name);
            state.bindings_dirty = true;
        }
    }

    {
        if state.pending.is_some() {
            let prompt = if state.pending.is_some_and(Slot::is_gamepad) {
                crate::t!(RebindPressPad)
            } else {
                crate::t!(RebindPressKey)
            };
            egui::Frame::default()
                .fill(egui::Color32::from_black_alpha(220))
                .show(ui, |ui| {
                    ui.label(egui::RichText::new(prompt).strong());
                });
        } else if !state.status.is_empty() {
            ui.label(state.status.clone());
        }

        ui.horizontal(|ui| {
            // v1.5.0 "Lens" Workstream I3 — the old "Save to disk" button is gone:
            // every Input control now auto-saves to the live config file (the
            // Settings window already snapshot-saved; the standalone window now
            // persists on the bindings-dirty edge in `app.rs`). This button keeps
            // a real, DISTINCT function — EXPORT the current config to a chosen
            // `.toml` file (a backup / share copy), via the native save dialog.
            #[cfg(not(target_arch = "wasm32"))]
            if ui
                .button(crate::t!(RebindExportConfig))
                .on_hover_text(crate::t!(RebindExportHover))
                .clicked()
            {
                let config = config.clone();
                let export = move || {
                    let path = crate::after_ui::choose_where_to_save(
                        Some(crate::t!(RebindExportDialogTitle)),
                        "TOML",
                        &["toml"],
                        "rustynes-config.toml",
                    )?;
                    Some(match config.save_to(&path) {
                        Ok(()) => crate::tf!(RebindExportedTo, path.display()),
                        Err(e) => crate::tf!(RebindExportError, e),
                    })
                };
                state
                    .export
                    .ask(crate::after_ui::For::Program, export, |said, panels| {
                        if let Some(said) = said {
                            panels.input.status = said;
                        }
                    });
            }
            if ui.button(crate::t!(RebindResetDefaults)).clicked() {
                config.reset();
                // Auto-save fires on the dirty edge, so this reset persists too.
                state.status = crate::t!(RebindDefaultsRestored).into();
                state.bindings_dirty = true;
            }
        });

        // Four Score (v1.7.0): a checkbox toggling the 4-player adapter.
        // Flagging the bindings dirty routes the new value to
        // `nes.set_four_score` via the app's reload path.
        if ui
            .checkbox(&mut config.input.four_score, crate::t!(RebindFourScore))
            .changed()
        {
            state.bindings_dirty = true;
        }

        // v1.0.0 — analog-stick D-pad deadzone (0.05..=0.95). Drives every
        // gamepad's `axis_deadzone` (it is read per player at map rebuild and
        // clamped by `input.rs`); flagging `bindings_dirty` rebuilds the live
        // `InputState` so the change applies without a relaunch. Edits all four
        // pad sections so a single slider covers the common single-pad case.
        ui.horizontal(|ui| {
            ui.label(crate::t!(RebindStickDeadzone));
            let mut dz = config.input.gamepad1.axis_deadzone.clamp(0.05, 0.95);
            if ui
                .add(egui::Slider::new(&mut dz, 0.05..=0.95).fixed_decimals(2))
                .changed()
            {
                for pad in [
                    &mut config.input.gamepad1,
                    &mut config.input.gamepad2,
                    &mut config.input.gamepad3,
                    &mut config.input.gamepad4,
                ] {
                    pad.axis_deadzone = dz;
                }
                state.bindings_dirty = true;
            }
        });

        // v1.1.0 beta.1 (T-110-B2) — turbo / autofire. Takes effect immediately
        // (frame_inputs reads the live config each frame); off by default. The
        // strobe is applied where input meets the NES keyed on the emulated
        // frame, so it is deterministic + rollback / TAS / netplay-safe.
        ui.separator();
        ui.label(egui::RichText::new(crate::t!(RebindTurboHeading)).strong());
        ui.horizontal(|ui| {
            for (on, label) in [
                (&mut config.input.turbo_a, "Turbo A"),
                (&mut config.input.turbo_b, "Turbo B"),
            ] {
                // v3.8.3 — kept: outside the Settings window nothing asked for a save.
                if ui.checkbox(on, label).changed() {
                    keep_turbo();
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label(crate::t!(RebindTurboSpeed));
            // Period in frames per on/off half-cycle: 1 = ~30 Hz, 4 = ~7.5 Hz.
            // Normalize the persisted value into range up front, so a config
            // loaded with an out-of-range `turbo_period` (e.g. 0 or 999) is
            // corrected even if the user never touches the slider.
            config.input.turbo_period = config.input.turbo_period.clamp(1, 8);
            let period = &mut config.input.turbo_period;
            let slider = ui.add(egui::Slider::new(period, 1..=8).text(crate::t!(RebindFrames)));
            if slider.drag_stopped() || (slider.changed() && !slider.dragged()) {
                keep_turbo();
            }
        });

        // v2.9.2 (audit AUD-08) — SOCD policy for live input. Off (the
        // default) cancels Up + Down and Left + Right to neutral, as a real
        // NES pad's rocking cross does; on passes both through. Flagging
        // `bindings_dirty` routes the value into the live `InputState` via the
        // app's reload path. Movies, TAStudio, Lua and netplay peers' input
        // are never cleaned, whatever this says.
        ui.separator();
        if ui
            .checkbox(
                &mut config.input.allow_opposing_directions,
                crate::t!(RebindAllowOpposing),
            )
            .on_hover_text(crate::t!(RebindAllowOpposingHover))
            .changed()
        {
            state.bindings_dirty = true;
        }

        // v2.1.0 — non-standard device on the player-2 port ($4017).
        // Selecting one routes through the app's reload path
        // (`sync_expansion_device`). Mouse drives aim/position; left
        // mouse button = Zapper trigger / Vaus fire.
        {
            use crate::config::ExpansionDevice;
            let mut dev = config.input.expansion_device;
            egui::ComboBox::from_label(crate::t!(RebindPort2Device))
                .selected_text(match dev {
                    ExpansionDevice::None => crate::t!(RebindStandardController),
                    ExpansionDevice::Zapper => crate::t!(RebindZapper),
                    ExpansionDevice::Vaus => crate::t!(RebindVaus),
                    ExpansionDevice::PowerPad => crate::t!(RebindPowerPad),
                    ExpansionDevice::SnesMouse => crate::t!(RebindSnesMouse),
                    ExpansionDevice::FamilyKeyboard => crate::t!(RebindFamilyKeyboard),
                    ExpansionDevice::FamilyTrainer => crate::t!(RebindFamilyTrainer),
                    ExpansionDevice::SuborKeyboard => crate::t!(RebindSuborKeyboard),
                    ExpansionDevice::KonamiHyperShot => "Konami Hyper Shot",
                    ExpansionDevice::BandaiHyperShot => "Bandai Hyper Shot",
                    ExpansionDevice::HoriTrack => "Hori Track",
                    ExpansionDevice::NetworkController => "Network Controller (port 1)",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut dev,
                        ExpansionDevice::None,
                        crate::t!(RebindStandardController),
                    );
                    ui.selectable_value(&mut dev, ExpansionDevice::Zapper, crate::t!(RebindZapper));
                    ui.selectable_value(&mut dev, ExpansionDevice::Vaus, crate::t!(RebindVaus));
                    ui.selectable_value(
                        &mut dev,
                        ExpansionDevice::PowerPad,
                        crate::t!(RebindPowerPad),
                    );
                    ui.selectable_value(
                        &mut dev,
                        ExpansionDevice::SnesMouse,
                        crate::t!(RebindSnesMouse),
                    );
                    ui.selectable_value(
                        &mut dev,
                        ExpansionDevice::FamilyKeyboard,
                        crate::t!(RebindFamilyKeyboard),
                    );
                    ui.selectable_value(
                        &mut dev,
                        ExpansionDevice::FamilyTrainer,
                        crate::t!(RebindFamilyTrainer),
                    );
                    ui.selectable_value(
                        &mut dev,
                        ExpansionDevice::SuborKeyboard,
                        crate::t!(RebindSuborKeyboard),
                    );
                    ui.selectable_value(
                        &mut dev,
                        ExpansionDevice::KonamiHyperShot,
                        "Konami Hyper Shot",
                    );
                    ui.selectable_value(
                        &mut dev,
                        ExpansionDevice::BandaiHyperShot,
                        "Bandai Hyper Shot",
                    );
                    ui.selectable_value(&mut dev, ExpansionDevice::HoriTrack, "Hori Track");
                    ui.selectable_value(
                        &mut dev,
                        ExpansionDevice::NetworkController,
                        "Network Controller (port 1)",
                    );
                });
            if dev != config.input.expansion_device {
                config.input.expansion_device = dev;
                state.bindings_dirty = true;
            }
        }

        // v1.5.0 "Lens" Workstream D4 — device-config controls, shown
        // contextually for the selected port-2 device (Arkanoid Vaus + SNES
        // mouse sensitivity, Power Pad / Family Trainer layout variants). All
        // off-by-default / neutral so a pre-D4 config is byte-identical.
        device_config_ui(ui, state, config);

        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.separator();
            ui.label(egui::RichText::new(crate::t!(RebindKeyboard)).strong());
            binding_grid(
                ui,
                "kb-grid",
                crate::t!(RebindColKey),
                KB_ROWS,
                state,
                config,
            );

            // v3.5.0 (`FE-07`) — the expansion-device keys.
            ui.separator();
            device_keys_ui(ui, state, config);

            // Gamepad rows: native only (no gilrs on wasm32).
            #[cfg(not(target_arch = "wasm32"))]
            {
                ui.separator();
                ui.label(egui::RichText::new(crate::t!(RebindGamepad)).strong());
                binding_grid(
                    ui,
                    "pad-grid",
                    crate::t!(RebindColButton),
                    PAD_ROWS,
                    state,
                    config,
                );
            }
            #[cfg(target_arch = "wasm32")]
            let _ = PAD_ROWS;
        });
    }
}

/// Render one labelled grid of binding rows, wiring each "rebind" button
/// to set the pending slot.
fn binding_grid(
    ui: &mut egui::Ui,
    id: &str,
    value_col: &str,
    rows: &[(Slot, &'static str)],
    state: &mut InputPanelState,
    config: &Config,
) {
    egui::Grid::new(id)
        .num_columns(3)
        .striped(true)
        .show(ui, |ui| {
            ui.label(crate::t!(RebindColAction));
            ui.label(value_col);
            ui.label("");
            ui.end_row();
            for &(slot, label) in rows {
                ui.label(row_label(label));
                match slot {
                    // A default that somebody's own key has pushed aside does nothing.
                    #[cfg(not(target_arch = "wasm32"))]
                    Slot::RaceRestart | Slot::RaceGhostOff => {
                        let [restart, off] = crate::input::race_keys(&config.input);
                        let key = if slot == Slot::RaceRestart {
                            restart
                        } else {
                            off
                        };
                        // One cell, as in the other rows: the button is under theirs.
                        ui.vertical(|ui| {
                            ui.monospace(key.unwrap_or_else(|| crate::t!(RebindUnbound)));
                            if key.is_none()
                                && let Some(holder) = holder(config, slot)
                            {
                                // The file keeps only the key's name: one chosen again on
                                // purpose looks like the default, and gives way like it.
                                let key = read_slot(config, slot);
                                ui.weak(crate::tf!(RebindTaken, key, holder));
                            }
                        });
                    }
                    _ => _ = ui.monospace(read_slot(config, slot)),
                }
                if ui.button(crate::t!(RebindButton)).clicked() {
                    state.pending = Some(slot);
                    state.status.clear();
                }
                ui.end_row();
            }
        });
}

/// The label of what has the key of `slot`, when a race key has given way to it
/// (`input::race_keys`).
#[cfg(not(target_arch = "wasm32"))]
fn holder(config: &Config, slot: Slot) -> Option<Cow<'static, str>> {
    let of = |slot| crate::input::parse_keycode(&read_slot(config, slot));
    let key = of(slot)?;
    let has_it = |other: Slot| of(other).is_some_and(|k| k == key);
    let is_it = |other: Slot| other != slot && has_it(other);
    // Of two system actions on the key it does the later one. The pads and the devices read
    // it beside them.
    let runs = (crate::input::system_keys(&config.input).into_iter().rev())
        .find(|(name, _)| crate::input::parse_keycode(name) == Some(key))
        .map(|(_, action)| system_slot(action));
    let is_shown = |other: Slot| is_it(other) && (!is_system(config, other) || runs == Some(other));
    let row = KB_ROWS.iter().find(|(other, _)| is_shown(*other));
    row.map(|(_, label)| row_label(label)).or_else(|| {
        let mut devices = std::iter::once(Slot::Microphone).chain((0..12).map(Slot::PowerPad));
        devices
            .any(is_it)
            .then(|| Cow::Borrowed(crate::t!(RebindTakenDevice)))
    })
}

/// Whether `slot` is one of the system's actions, the race's own two apart.
#[cfg(not(target_arch = "wasm32"))]
fn is_system(config: &Config, slot: Slot) -> bool {
    let mut all = crate::input::system_keys(&config.input).into_iter();
    all.any(|(_, action)| system_slot(action) == slot)
}

/// The row of a system action.
#[cfg(not(target_arch = "wasm32"))]
const fn system_slot(action: crate::input::SysAction) -> Slot {
    use crate::input::SysAction as A;
    match action {
        A::Quit => Slot::Quit,
        A::SaveState => Slot::SaveState,
        A::LoadState => Slot::LoadState,
        A::Rewind => Slot::Rewind,
        A::Reset => Slot::Reset,
        A::PowerCycle => Slot::PowerCycle,
        A::ToggleDebug => Slot::DebugOverlay,
        A::OpenRom => Slot::OpenRom,
        A::MovieRecordToggle => Slot::MovieRecord,
        A::MoviePlayToggle => Slot::MoviePlay,
        A::MovieBranch => Slot::MovieBranch,
        A::DiskSwap => Slot::DiskSwap,
        A::InsertCoin => Slot::InsertCoin,
        A::ToggleFullscreen => Slot::Fullscreen,
        A::ToggleMenuBar => Slot::ToggleMenuBar,
        A::FastForward => Slot::FastForward,
        A::FrameAdvance => Slot::FrameAdvance,
        A::TogglePause => Slot::Pause,
        A::SpeedUp => Slot::SpeedUp,
        A::SpeedDown => Slot::SpeedDown,
        A::SpeedReset => Slot::SpeedReset,
        A::RaceRestart => Slot::RaceRestart,
        A::RaceGhostOff => Slot::RaceGhostOff,
    }
}

/// A turbo setting was changed. (The browser saves its settings in a way of its own.)
#[cfg_attr(target_arch = "wasm32", allow(clippy::missing_const_for_fn))]
fn keep_turbo() {
    #[cfg(not(target_arch = "wasm32"))]
    crate::after_ui::save_config();
}

fn slot_label(slot: Slot) -> &'static str {
    KB_ROWS
        .iter()
        .chain(PAD_ROWS)
        .find(|(s, _)| *s == slot)
        .map_or("?", |(_, l)| *l)
}

/// v2.9.7 — the displayed (localised) form of a binding-row label.
///
/// The `KB_ROWS` / `PAD_ROWS` tables stay English: their labels double as the
/// stable names `slot_label` returns and the tests pin. Translation happens
/// here, at display time. The 64 per-player rows are composed rather than
/// keyed one by one: `Player<N> <button>` / `Pad<N> <button>` become the
/// `RebindRowPlayer` / `RebindRowPad` templates with the direction words
/// translated, while `A`, `B`, `Select` and `Start` are the NES buttons' own
/// names and stay as printed on the pad. The system actions map to one key
/// each. In English every branch rebuilds the table string exactly, and a
/// label this function does not recognise is shown verbatim, so a new row
/// can never render blank.
fn row_label_in(locale: crate::i18n::Locale, label: &'static str) -> Cow<'static, str> {
    use crate::i18n::{Key, tr_fmt_in, tr_in};

    for (prefix, key) in [("Player", Key::RebindRowPlayer), ("Pad", Key::RebindRowPad)] {
        if let Some(rest) = label.strip_prefix(prefix)
            && let Some((n, button)) = rest.split_once(' ')
            && !n.is_empty()
            && n.bytes().all(|b| b.is_ascii_digit())
        {
            let button = match button {
                "Up" => tr_in(locale, Key::RebindDirUp),
                "Down" => tr_in(locale, Key::RebindDirDown),
                "Left" => tr_in(locale, Key::RebindDirLeft),
                "Right" => tr_in(locale, Key::RebindDirRight),
                other => other,
            };
            return Cow::Owned(tr_fmt_in(locale, key, &[&n, &button]));
        }
    }
    let key = match label {
        "Quit" => Key::RebindActQuit,
        "Save state" => Key::RebindActSaveState,
        "Load state" => Key::RebindActLoadState,
        "Rewind (hold)" => Key::RebindActRewind,
        "Reset" => Key::RebindActReset,
        "Power cycle" => Key::RebindActPowerCycle,
        "Debug overlay" => Key::RebindActDebugOverlay,
        "Open ROM" => Key::RebindActOpenRom,
        "Pause / resume" => Key::RebindActPause,
        "Frame advance" => Key::RebindActFrameAdvance,
        "Fast forward (hold)" => Key::RebindActFastForward,
        "Fullscreen" => Key::RebindActFullscreen,
        "Toggle menu bar" => Key::RebindActToggleMenuBar,
        "Speed up" => Key::RebindActSpeedUp,
        "Speed down" => Key::RebindActSpeedDown,
        "Speed reset" => Key::RebindActSpeedReset,
        "Movie record" => Key::RebindActMovieRecord,
        "Movie play" => Key::RebindActMoviePlay,
        "Movie branch" => Key::RebindActMovieBranch,
        "Swap disk side (FDS)" => Key::RebindActDiskSwap,
        "Insert coin (Vs.)" => Key::RebindActInsertCoin,
        "Restart ghost race" => Key::RebindActRaceRestart,
        "Turn ghost off" => Key::RebindActRaceGhostOff,
        _ => return Cow::Borrowed(label),
    };
    Cow::Borrowed(tr_in(locale, key))
}

/// [`row_label_in`] in the current UI locale.
fn row_label(label: &'static str) -> Cow<'static, str> {
    row_label_in(crate::i18n::current_locale(), label)
}

/// The displayed name of any slot: a table row's localised label, or a
/// device slot's composed one (v3.5.0).
fn slot_display(slot: Slot) -> Cow<'static, str> {
    match slot {
        Slot::Microphone => Cow::Borrowed(crate::t!(RebindMicrophoneKey)),
        Slot::PowerPad(n) => Cow::Owned(crate::tf!(RebindMatButton, u32::from(n) + 1)),
        Slot::FamilyKey(n) => Cow::Owned(crate::tf!(RebindFamilyPosition, n, n / 8, n % 8)),
        other => row_label(slot_label(other)),
    }
}

/// v3.5.0 (`FE-07`) — Settings -> Input -> Device keys: the microphone, the 12
/// Power Pad / Family Trainer mat buttons and the 72 Family BASIC keyboard
/// positions, each with the same capture-the-next-key "rebind" as the pad rows
/// plus a "clear" that unbinds it, and one reset for the whole set. Every
/// change flags `bindings_dirty`, which rebuilds the live layout and
/// auto-saves, exactly as a pad rebind does.
fn device_keys_ui(ui: &mut egui::Ui, state: &mut InputPanelState, config: &mut Config) {
    // Normalise once so every slot below can be indexed (a hand-edited list of
    // the wrong length is padded with unbound slots or truncated).
    let normalized = config.input.device_keys.normalized();
    if normalized != config.input.device_keys {
        config.input.device_keys = normalized;
    }
    egui::CollapsingHeader::new(crate::t!(RebindDeviceKeys)).show(ui, |ui| {
        if ui.button(crate::t!(RebindDeviceKeysReset)).clicked() {
            config.input.device_keys = crate::config::DeviceKeyBindings::default();
            state.status = crate::t!(RebindDefaultsRestored).into();
            state.bindings_dirty = true;
        }
        device_grid(ui, "dev-mic-grid", &[Slot::Microphone], state, config);
        egui::CollapsingHeader::new(crate::t!(RebindPowerPad)).show(ui, |ui| {
            let slots: Vec<Slot> = (0..12).map(Slot::PowerPad).collect();
            device_grid(ui, "dev-pad-grid", &slots, state, config);
        });
        egui::CollapsingHeader::new(crate::t!(RebindFamilyKeyboard)).show(ui, |ui| {
            let slots: Vec<Slot> = (0..72).map(Slot::FamilyKey).collect();
            device_grid(ui, "dev-kbd-grid", &slots, state, config);
        });
    });
}

/// One grid of device-key rows (label, key, rebind, clear).
fn device_grid(
    ui: &mut egui::Ui,
    id: &str,
    slots: &[Slot],
    state: &mut InputPanelState,
    config: &mut Config,
) {
    egui::Grid::new(id)
        .num_columns(4)
        .striped(true)
        .show(ui, |ui| {
            for &slot in slots {
                ui.label(slot_display(slot));
                let key = read_slot(config, slot);
                ui.monospace(if key.is_empty() {
                    crate::t!(RebindUnbound)
                } else {
                    key.as_str()
                });
                if ui.button(crate::t!(RebindButton)).clicked() {
                    state.pending = Some(slot);
                    state.status.clear();
                }
                if ui
                    .add_enabled(!key.is_empty(), egui::Button::new(crate::t!(RebindClear)))
                    .clicked()
                {
                    apply_slot(config, slot, "");
                    state.bindings_dirty = true;
                }
                ui.end_row();
            }
        });
}

fn read_slot(cfg: &Config, slot: Slot) -> String {
    let i = &cfg.input;
    match slot {
        Slot::Microphone => i.device_keys.microphone.clone(),
        Slot::PowerPad(n) => i
            .device_keys
            .power_pad
            .get(usize::from(n))
            .cloned()
            .unwrap_or_default(),
        Slot::FamilyKey(n) => i
            .device_keys
            .family_keyboard
            .get(usize::from(n))
            .cloned()
            .unwrap_or_default(),
        Slot::P1Up => i.player1.up.clone(),
        Slot::P1Down => i.player1.down.clone(),
        Slot::P1Left => i.player1.left.clone(),
        Slot::P1Right => i.player1.right.clone(),
        Slot::P1A => i.player1.a.clone(),
        Slot::P1B => i.player1.b.clone(),
        Slot::P1Select => i.player1.select.clone(),
        Slot::P1Start => i.player1.start.clone(),
        Slot::P2Up => i.player2.up.clone(),
        Slot::P2Down => i.player2.down.clone(),
        Slot::P2Left => i.player2.left.clone(),
        Slot::P2Right => i.player2.right.clone(),
        Slot::P2A => i.player2.a.clone(),
        Slot::P2B => i.player2.b.clone(),
        Slot::P2Select => i.player2.select.clone(),
        Slot::P2Start => i.player2.start.clone(),
        Slot::P3Up => i.player3.up.clone(),
        Slot::P3Down => i.player3.down.clone(),
        Slot::P3Left => i.player3.left.clone(),
        Slot::P3Right => i.player3.right.clone(),
        Slot::P3A => i.player3.a.clone(),
        Slot::P3B => i.player3.b.clone(),
        Slot::P3Select => i.player3.select.clone(),
        Slot::P3Start => i.player3.start.clone(),
        Slot::P4Up => i.player4.up.clone(),
        Slot::P4Down => i.player4.down.clone(),
        Slot::P4Left => i.player4.left.clone(),
        Slot::P4Right => i.player4.right.clone(),
        Slot::P4A => i.player4.a.clone(),
        Slot::P4B => i.player4.b.clone(),
        Slot::P4Select => i.player4.select.clone(),
        Slot::P4Start => i.player4.start.clone(),
        Slot::Quit => i.system.quit.clone(),
        Slot::SaveState => i.system.save_state.clone(),
        Slot::LoadState => i.system.load_state.clone(),
        Slot::Rewind => i.system.rewind.clone(),
        Slot::Reset => i.system.reset.clone(),
        Slot::PowerCycle => i.system.power_cycle.clone(),
        Slot::DebugOverlay => i.system.debug_overlay.clone(),
        Slot::OpenRom => i.system.open_rom.clone(),
        Slot::MovieRecord => i.system.movie_record.clone(),
        Slot::MoviePlay => i.system.movie_play.clone(),
        Slot::MovieBranch => i.system.movie_branch.clone(),
        Slot::DiskSwap => i.system.disk_swap.clone(),
        Slot::InsertCoin => i.system.insert_coin.clone(),
        #[cfg(not(target_arch = "wasm32"))]
        Slot::RaceRestart => i.system.race_restart.clone(),
        #[cfg(not(target_arch = "wasm32"))]
        Slot::RaceGhostOff => i.system.race_ghost_off.clone(),
        Slot::Fullscreen => i.system.fullscreen.clone(),
        Slot::ToggleMenuBar => i.system.toggle_menu_bar.clone(),
        Slot::FastForward => i.system.fast_forward.clone(),
        Slot::FrameAdvance => i.system.frame_advance.clone(),
        Slot::Pause => i.system.pause.clone(),
        Slot::SpeedUp => i.system.speed_up.clone(),
        Slot::SpeedDown => i.system.speed_down.clone(),
        Slot::SpeedReset => i.system.speed_reset.clone(),
        Slot::G1Up => i.gamepad1.up.clone(),
        Slot::G1Down => i.gamepad1.down.clone(),
        Slot::G1Left => i.gamepad1.left.clone(),
        Slot::G1Right => i.gamepad1.right.clone(),
        Slot::G1A => i.gamepad1.a.clone(),
        Slot::G1B => i.gamepad1.b.clone(),
        Slot::G1Select => i.gamepad1.select.clone(),
        Slot::G1Start => i.gamepad1.start.clone(),
        Slot::G2Up => i.gamepad2.up.clone(),
        Slot::G2Down => i.gamepad2.down.clone(),
        Slot::G2Left => i.gamepad2.left.clone(),
        Slot::G2Right => i.gamepad2.right.clone(),
        Slot::G2A => i.gamepad2.a.clone(),
        Slot::G2B => i.gamepad2.b.clone(),
        Slot::G2Select => i.gamepad2.select.clone(),
        Slot::G2Start => i.gamepad2.start.clone(),
        Slot::G3Up => i.gamepad3.up.clone(),
        Slot::G3Down => i.gamepad3.down.clone(),
        Slot::G3Left => i.gamepad3.left.clone(),
        Slot::G3Right => i.gamepad3.right.clone(),
        Slot::G3A => i.gamepad3.a.clone(),
        Slot::G3B => i.gamepad3.b.clone(),
        Slot::G3Select => i.gamepad3.select.clone(),
        Slot::G3Start => i.gamepad3.start.clone(),
        Slot::G4Up => i.gamepad4.up.clone(),
        Slot::G4Down => i.gamepad4.down.clone(),
        Slot::G4Left => i.gamepad4.left.clone(),
        Slot::G4Right => i.gamepad4.right.clone(),
        Slot::G4A => i.gamepad4.a.clone(),
        Slot::G4B => i.gamepad4.b.clone(),
        Slot::G4Select => i.gamepad4.select.clone(),
        Slot::G4Start => i.gamepad4.start.clone(),
    }
}

/// The microphone, Power Pad and Family BASIC keyboard slots (v3.5.0
/// `FE-07`), whose names must resolve through `parse_keycode`.
const fn is_device_slot(slot: Slot) -> bool {
    matches!(
        slot,
        Slot::Microphone | Slot::PowerPad(_) | Slot::FamilyKey(_)
    )
}

/// Whether a captured key name is refused for `slot`: a device slot whose
/// name the bindings cannot resolve.
fn refuses_capture(slot: Slot, name: &str) -> bool {
    is_device_slot(slot) && crate::input::parse_keycode(name).is_none()
}

fn apply_slot(cfg: &mut Config, slot: Slot, name: &str) {
    let i = &mut cfg.input;
    // v3.5.0 (`FE-07`): device slots index lists, padded first so a short
    // hand-edited list can still be written.
    if matches!(slot, Slot::PowerPad(_) | Slot::FamilyKey(_)) {
        i.device_keys = i.device_keys.normalized();
    }
    let target: &mut String = match slot {
        Slot::Microphone => &mut i.device_keys.microphone,
        Slot::PowerPad(n) => &mut i.device_keys.power_pad[usize::from(n).min(11)],
        Slot::FamilyKey(n) => &mut i.device_keys.family_keyboard[usize::from(n).min(71)],
        Slot::P1Up => &mut i.player1.up,
        Slot::P1Down => &mut i.player1.down,
        Slot::P1Left => &mut i.player1.left,
        Slot::P1Right => &mut i.player1.right,
        Slot::P1A => &mut i.player1.a,
        Slot::P1B => &mut i.player1.b,
        Slot::P1Select => &mut i.player1.select,
        Slot::P1Start => &mut i.player1.start,
        Slot::P2Up => &mut i.player2.up,
        Slot::P2Down => &mut i.player2.down,
        Slot::P2Left => &mut i.player2.left,
        Slot::P2Right => &mut i.player2.right,
        Slot::P2A => &mut i.player2.a,
        Slot::P2B => &mut i.player2.b,
        Slot::P2Select => &mut i.player2.select,
        Slot::P2Start => &mut i.player2.start,
        Slot::P3Up => &mut i.player3.up,
        Slot::P3Down => &mut i.player3.down,
        Slot::P3Left => &mut i.player3.left,
        Slot::P3Right => &mut i.player3.right,
        Slot::P3A => &mut i.player3.a,
        Slot::P3B => &mut i.player3.b,
        Slot::P3Select => &mut i.player3.select,
        Slot::P3Start => &mut i.player3.start,
        Slot::P4Up => &mut i.player4.up,
        Slot::P4Down => &mut i.player4.down,
        Slot::P4Left => &mut i.player4.left,
        Slot::P4Right => &mut i.player4.right,
        Slot::P4A => &mut i.player4.a,
        Slot::P4B => &mut i.player4.b,
        Slot::P4Select => &mut i.player4.select,
        Slot::P4Start => &mut i.player4.start,
        Slot::Quit => &mut i.system.quit,
        Slot::SaveState => &mut i.system.save_state,
        Slot::LoadState => &mut i.system.load_state,
        Slot::Rewind => &mut i.system.rewind,
        Slot::Reset => &mut i.system.reset,
        Slot::PowerCycle => &mut i.system.power_cycle,
        Slot::DebugOverlay => &mut i.system.debug_overlay,
        Slot::OpenRom => &mut i.system.open_rom,
        Slot::MovieRecord => &mut i.system.movie_record,
        Slot::MoviePlay => &mut i.system.movie_play,
        Slot::MovieBranch => &mut i.system.movie_branch,
        Slot::DiskSwap => &mut i.system.disk_swap,
        Slot::InsertCoin => &mut i.system.insert_coin,
        #[cfg(not(target_arch = "wasm32"))]
        Slot::RaceRestart => &mut i.system.race_restart,
        #[cfg(not(target_arch = "wasm32"))]
        Slot::RaceGhostOff => &mut i.system.race_ghost_off,
        Slot::Fullscreen => &mut i.system.fullscreen,
        Slot::ToggleMenuBar => &mut i.system.toggle_menu_bar,
        Slot::FastForward => &mut i.system.fast_forward,
        Slot::FrameAdvance => &mut i.system.frame_advance,
        Slot::Pause => &mut i.system.pause,
        Slot::SpeedUp => &mut i.system.speed_up,
        Slot::SpeedDown => &mut i.system.speed_down,
        Slot::SpeedReset => &mut i.system.speed_reset,
        Slot::G1Up => &mut i.gamepad1.up,
        Slot::G1Down => &mut i.gamepad1.down,
        Slot::G1Left => &mut i.gamepad1.left,
        Slot::G1Right => &mut i.gamepad1.right,
        Slot::G1A => &mut i.gamepad1.a,
        Slot::G1B => &mut i.gamepad1.b,
        Slot::G1Select => &mut i.gamepad1.select,
        Slot::G1Start => &mut i.gamepad1.start,
        Slot::G2Up => &mut i.gamepad2.up,
        Slot::G2Down => &mut i.gamepad2.down,
        Slot::G2Left => &mut i.gamepad2.left,
        Slot::G2Right => &mut i.gamepad2.right,
        Slot::G2A => &mut i.gamepad2.a,
        Slot::G2B => &mut i.gamepad2.b,
        Slot::G2Select => &mut i.gamepad2.select,
        Slot::G2Start => &mut i.gamepad2.start,
        Slot::G3Up => &mut i.gamepad3.up,
        Slot::G3Down => &mut i.gamepad3.down,
        Slot::G3Left => &mut i.gamepad3.left,
        Slot::G3Right => &mut i.gamepad3.right,
        Slot::G3A => &mut i.gamepad3.a,
        Slot::G3B => &mut i.gamepad3.b,
        Slot::G3Select => &mut i.gamepad3.select,
        Slot::G3Start => &mut i.gamepad3.start,
        Slot::G4Up => &mut i.gamepad4.up,
        Slot::G4Down => &mut i.gamepad4.down,
        Slot::G4Left => &mut i.gamepad4.left,
        Slot::G4Right => &mut i.gamepad4.right,
        Slot::G4A => &mut i.gamepad4.a,
        Slot::G4B => &mut i.gamepad4.b,
        Slot::G4Select => &mut i.gamepad4.select,
        Slot::G4Start => &mut i.gamepad4.start,
    };
    target.clear();
    target.push_str(name);
}

#[cfg(test)]
mod tests {
    /// A device slot refuses a key the bindings cannot resolve, and keeps
    /// one they can; player slots are not affected by the check.
    #[test]
    fn a_device_slot_refuses_an_unresolvable_key() {
        assert!(crate::input::parse_keycode("Delete").is_none());
        assert!(refuses_capture(Slot::Microphone, "Delete"));
        assert!(refuses_capture(Slot::PowerPad(0), "Delete"));
        assert!(refuses_capture(Slot::FamilyKey(3), "Delete"));
        assert!(!refuses_capture(Slot::Microphone, "KeyN"));
        assert!(!refuses_capture(Slot::P1A, "Delete"));
    }

    use super::*;

    #[test]
    fn row_labels_are_verbatim_in_english_and_translated_in_spanish() {
        use crate::i18n::Locale;
        for &(_, label) in KB_ROWS.iter().chain(PAD_ROWS) {
            // English rebuilds the table string exactly (the default UI is
            // unchanged) ...
            assert_eq!(row_label_in(Locale::English, label), label);
            // ... and every row has a Spanish form: an unrecognised label
            // would fall through verbatim, which this catches.
            assert_ne!(row_label_in(Locale::Spanish, label), label, "{label}");
        }
        assert_eq!(
            row_label_in(Locale::Spanish, "Player3 Up"),
            "Jugador3 Arriba"
        );
        assert_eq!(row_label_in(Locale::Spanish, "Pad2 Start"), "Mando2 Start");
        // An unknown label is shown as-is rather than blank.
        assert_eq!(row_label_in(Locale::Spanish, "Mystery"), "Mystery");
    }

    #[test]
    fn keyboard_slots_are_not_gamepad() {
        assert!(!Slot::P1Up.is_gamepad());
        assert!(!Slot::P2Start.is_gamepad());
        assert!(!Slot::Quit.is_gamepad());
    }

    #[test]
    fn gamepad_slots_report_gamepad() {
        assert!(Slot::G1A.is_gamepad());
        assert!(Slot::G2Start.is_gamepad());
    }

    #[test]
    fn apply_gamepad_slot_writes_config_and_label_resolves() {
        let mut cfg = Config::default();
        apply_slot(&mut cfg, Slot::G1A, "North");
        assert_eq!(cfg.input.gamepad1.a, "North");
        assert_eq!(read_slot(&cfg, Slot::G1A), "North");
        assert_eq!(slot_label(Slot::G1A), "Pad1 A");
    }

    #[test]
    fn apply_p2_keyboard_slot_writes_config() {
        let mut cfg = Config::default();
        apply_slot(&mut cfg, Slot::P2A, "KeyJ");
        assert_eq!(cfg.input.player2.a, "KeyJ");
        assert_eq!(read_slot(&cfg, Slot::P2A), "KeyJ");
    }

    #[test]
    fn p3_p4_slots_roundtrip_keyboard_and_gamepad() {
        // v1.7.0 Four Score rows: P3/P4 keyboard + G3/G4 gamepad slots
        // read/write the right config fields and resolve labels.
        let mut cfg = Config::default();
        apply_slot(&mut cfg, Slot::P3A, "KeyU");
        assert_eq!(cfg.input.player3.a, "KeyU");
        assert_eq!(read_slot(&cfg, Slot::P3A), "KeyU");
        assert_eq!(slot_label(Slot::P3A), "Player3 A");
        apply_slot(&mut cfg, Slot::P4Start, "Numpad3");
        assert_eq!(cfg.input.player4.start, "Numpad3");
        apply_slot(&mut cfg, Slot::G3B, "North");
        assert_eq!(cfg.input.gamepad3.b, "North");
        assert!(Slot::G4Up.is_gamepad());
        assert!(!Slot::P3Up.is_gamepad());
        assert_eq!(slot_label(Slot::G4Start), "Pad4 Start");
    }

    #[test]
    fn is_capturing_keyboard_distinguishes_slot_kind() {
        let mut s = InputPanelState {
            pending: Some(Slot::P1Up),
            ..Default::default()
        };
        assert!(s.is_capturing());
        assert!(s.is_capturing_keyboard());
        s.pending = Some(Slot::G1A);
        assert!(s.is_capturing());
        assert!(!s.is_capturing_keyboard());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn gamepad_capture_binds_next_button_press() {
        let mut s = InputPanelState {
            pending: Some(Slot::G1A),
            ..Default::default()
        };
        s.capture_button(gilrs::Button::North);
        assert_eq!(s.captured, Some((Slot::G1A, "North".to_string())));
        assert!(s.pending.is_none());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn gamepad_capture_ignores_unknown_and_keyboard_slots() {
        // Unknown button: no capture.
        let mut s = InputPanelState {
            pending: Some(Slot::G1A),
            ..Default::default()
        };
        s.capture_button(gilrs::Button::Unknown);
        assert!(s.captured.is_none());
        assert!(s.pending.is_some());
        // Pending on a keyboard slot: a pad press must not capture it.
        let mut s = InputPanelState {
            pending: Some(Slot::P1A),
            ..Default::default()
        };
        s.capture_button(gilrs::Button::North);
        assert!(s.captured.is_none());
        assert!(s.pending.is_some());
    }

    /// v3.5.0 (`FE-07`) — device slots write the device-key lists, and a short
    /// hand-edited list is padded rather than written out of range.
    #[test]
    fn device_slots_write_and_clear_the_device_keys() {
        let mut cfg = Config::default();
        apply_slot(&mut cfg, Slot::PowerPad(3), "KeyZ");
        assert_eq!(cfg.input.device_keys.power_pad[3], "KeyZ");
        assert_eq!(read_slot(&cfg, Slot::PowerPad(3)), "KeyZ");
        apply_slot(&mut cfg, Slot::Microphone, "KeyV");
        assert_eq!(read_slot(&cfg, Slot::Microphone), "KeyV");
        apply_slot(&mut cfg, Slot::FamilyKey(71), "Numpad9");
        assert_eq!(cfg.input.device_keys.family_keyboard[71], "Numpad9");
        apply_slot(&mut cfg, Slot::FamilyKey(0), "");
        assert_eq!(read_slot(&cfg, Slot::FamilyKey(0)), "");

        cfg.input.device_keys.family_keyboard.truncate(2);
        apply_slot(&mut cfg, Slot::FamilyKey(40), "KeyQ");
        assert_eq!(cfg.input.device_keys.family_keyboard.len(), 72);
        assert_eq!(read_slot(&cfg, Slot::FamilyKey(40)), "KeyQ");
        assert_eq!(
            read_slot(&cfg, Slot::FamilyKey(5)),
            "",
            "padded slots are unbound"
        );
    }

    #[test]
    fn a_device_key_capture_is_a_keyboard_capture() {
        let s = InputPanelState {
            pending: Some(Slot::FamilyKey(9)),
            ..Default::default()
        };
        assert!(s.is_capturing_keyboard());
        assert_eq!(slot_display(Slot::PowerPad(0)), "Mat button 1");
    }

    /// A race key that has given way says to what, also when the player has just chosen it
    /// again: the settings file cannot tell that from the default.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_race_key_that_gave_way_names_what_has_the_key() {
        let mut cfg = Config::default();
        assert_eq!(holder(&cfg, Slot::RaceRestart), None);
        apply_slot(&mut cfg, Slot::SaveState, "BracketLeft");
        apply_slot(&mut cfg, Slot::RaceRestart, "BracketLeft");
        assert_eq!(crate::input::race_keys(&cfg.input)[0], None);
        let named = row_label(slot_label(Slot::SaveState));
        assert_eq!(holder(&cfg, Slot::RaceRestart), Some(named.clone()));
        apply_slot(&mut cfg, Slot::PowerPad(3), "BracketRight");
        let device = Some(Cow::Borrowed(crate::t!(RebindTakenDevice)));
        assert_eq!(holder(&cfg, Slot::RaceGhostOff), device);
        // In the window.
        let ctx = egui::Context::default();
        let mut state = InputPanelState::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let rows = [(Slot::RaceRestart, "Restart ghost race")];
            binding_grid(ui, "t", "Key", &rows, &mut state, &cfg);
        });
        out.textures_delta.clear();
        let mut stack: Vec<egui::Shape> = out.shapes.into_iter().map(|s| s.shape).collect();
        let mut text = String::new();
        while let Some(shape) = stack.pop() {
            match shape {
                egui::Shape::Text(t) => text.push_str(t.galley.text()),
                egui::Shape::Vec(v) => stack.extend(v),
                _ => {}
            }
        }
        assert!(text.contains(&format!("BracketLeft is {named}")), "{text}");
    }

    /// Two system actions on one key: what is named is the one that the key does.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_holder_named_is_the_one_that_runs() {
        let named = |slot| Some(row_label(slot_label(slot)));
        for (first, second, runs) in [
            (Slot::SaveState, Slot::LoadState, Slot::LoadState),
            (Slot::SpeedReset, Slot::Quit, Slot::SpeedReset),
            // Bound in another order than the rows are in.
            (Slot::Fullscreen, Slot::MovieRecord, Slot::Fullscreen),
        ] {
            let mut cfg = Config::default();
            for slot in [first, second] {
                apply_slot(&mut cfg, slot, "BracketLeft");
            }
            assert_eq!(holder(&cfg, Slot::RaceRestart), named(runs));
        }
        // The pad's buttons are read beside the system's keys.
        let mut cfg = Config::default();
        apply_slot(&mut cfg, Slot::P2A, "BracketLeft");
        assert_eq!(holder(&cfg, Slot::RaceRestart), named(Slot::P2A));
    }

    /// A row with the reason has as many cells as the others: its button is under theirs.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_reason_moves_no_button() {
        let mut cfg = Config::default();
        apply_slot(&mut cfg, Slot::SaveState, "BracketLeft");
        apply_slot(&mut cfg, Slot::RaceRestart, "BracketLeft");
        let ctx = egui::Context::default();
        let mut state = InputPanelState::default();
        let mut buttons = Vec::new();
        for _ in 0..2 {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let rows = [
                    (Slot::SaveState, "Save state"),
                    (Slot::RaceRestart, "Restart ghost race"),
                ];
                binding_grid(ui, "t", "Key", &rows, &mut state, &cfg);
            });
            out.textures_delta.clear();
            let mut stack: Vec<egui::Shape> = out.shapes.into_iter().map(|s| s.shape).collect();
            buttons.clear();
            while let Some(shape) = stack.pop() {
                match shape {
                    egui::Shape::Text(t) if t.galley.text() == crate::t!(RebindButton) => {
                        buttons.push(t.pos.x);
                    }
                    egui::Shape::Vec(v) => stack.extend(v),
                    _ => {}
                }
            }
        }
        assert_eq!(buttons.len(), 2);
        assert!((buttons[0] - buttons[1]).abs() < 0.5, "{buttons:?}");
    }
}
