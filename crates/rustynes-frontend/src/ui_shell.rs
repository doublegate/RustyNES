// SPDX-License-Identifier: GPL-3.0-only
//
// Provenance: attributed on uncertainty to GeraNES (GPL-3.0-only): the menu-gating rules (`MenuUI.inl`, `netplayRomChangeRestricted`, `replayInteractionLocked`, `replayRecordingActive`, `isNetplaySpeedRestricted`); until v2.3.0 (`be4fbef0`) the comments below named its source files and identifiers, and that wording is restored beside the present one. This is why the file is GPL-3.0-only (maintainer's decision, 2026-12-19, ADR 0055). See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the derivation record.

//! Always-on desktop UX shell (v1.0.0).
//!
//! This module owns the persistent egui chrome that frames the NES image
//! independently of the (separately toggled) debugger overlay:
//!
//! - a top **menu bar** (File / Emulation / Tools / View / Debug / Help),
//! - a bottom **status bar** (ROM name, running/paused, status toasts, FPS),
//! - a tabbed **settings window** (Video / Audio / Input / Advanced),
//! - the first-run **welcome** modal plus **about** and **keyboard-shortcuts**
//!   windows.
//!
//! The shell never touches the emulator core: every menu action that needs
//! `&mut App` is returned as a [`MenuAction`] and dispatched *after* the egui
//! pass (the same "return a request, act later" idiom the debugger panels use
//! for their settings/netplay requests). This keeps the build closure free of
//! the emu lock and avoids the borrow conflict between `&mut self.config` (held
//! by the closure) and the `&mut self` the actions need.
//!
//! The shell runs on both native and the browser (`wasm-winit`) builds; only
//! the filesystem-backed actions (open-ROM dialog, recent-ROM paths, on-disk
//! config save) are native-gated at the dispatch site.

use std::path::PathBuf;
use std::time::Duration;

use web_time::Instant;

use crate::config::{AppTheme, Config, UiConfig};

/// A status message shown in the status bar with a colour and an auto-fade.
///
/// Ported from the parent UX reference, retargeted to `web_time::Instant` so it
/// compiles unchanged on the browser build (where `std::time::Instant` panics).
#[derive(Debug, Clone)]
pub struct StatusMessage {
    /// Message text.
    pub text: String,
    /// Message colour.
    pub color: egui::Color32,
    /// When the message was created.
    pub created_at: Instant,
    /// How long the message stays visible before it fully fades.
    pub duration: Duration,
}

impl StatusMessage {
    /// Create a new status message with an explicit colour and duration.
    #[must_use]
    pub fn new(text: impl Into<String>, color: egui::Color32, duration: Duration) -> Self {
        Self {
            text: text.into(),
            color,
            created_at: Instant::now(),
            duration,
        }
    }

    /// This message with all its time before it, whenever it was made.
    #[must_use]
    pub fn from_now(self) -> Self {
        Self::new(self.text, self.color, self.duration)
    }

    /// Create an info message (white text, 3 seconds).
    #[must_use]
    pub fn info(text: impl Into<String>) -> Self {
        Self::new(text, egui::Color32::WHITE, Duration::from_secs(3))
    }

    /// Create a success message (green text, 3 seconds).
    #[must_use]
    pub fn success(text: impl Into<String>) -> Self {
        Self::new(text, Self::SUCCESS, Duration::from_secs(3))
    }

    /// The colour of a success.
    const SUCCESS: egui::Color32 = egui::Color32::from_rgb(100, 200, 100);

    /// Create an error message (red text, 5 seconds). v1.4.0 D1.
    #[must_use]
    pub fn error(text: impl Into<String>) -> Self {
        Self::new(text, Self::ERROR, Duration::from_secs(5))
    }

    /// The colour of an error.
    const ERROR: egui::Color32 = egui::Color32::from_rgb(0xE0, 0x60, 0x60);

    /// Whether this is an error message.
    pub(crate) fn is_error(&self) -> bool {
        self.color == Self::ERROR
    }

    /// Returns `true` once the message has outlived its [`Self::duration`].
    #[must_use]
    pub fn is_expired(&self) -> bool {
        self.created_at.elapsed() >= self.duration
    }

    /// The alpha multiplier for the fade-out effect (1.0 down to 0.0 over the
    /// final second of the message's lifetime).
    #[must_use]
    pub fn alpha(&self) -> f32 {
        let elapsed = self.created_at.elapsed().as_secs_f32();
        let total = self.duration.as_secs_f32();
        if elapsed < total - 1.0 {
            1.0
        } else {
            1.0 - ((elapsed - (total - 1.0)) / 1.0).min(1.0)
        }
    }
}

/// Which tab the settings window currently shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    /// Video / display settings (theme, aspect, NTSC/CRT filter, palette).
    #[default]
    Video,
    /// v1.3.0 — the composable post-process shader stack + preset bank
    /// (split out of the Video tab into its own pane).
    Shaders,
    /// Audio settings.
    Audio,
    /// Input rebinding.
    Input,
    /// v1.3.0 — emulation behaviour: run-ahead latency + rewind
    /// (formerly the "Advanced" tab).
    Emulation,
}

/// An action the user triggered in the shell that needs `&mut App`. Returned
/// from [`ShellOutput`] and dispatched after the egui pass so the build closure
/// never borrows the whole `App`.
#[derive(Debug, Clone)]
pub enum MenuAction {
    /// Open the native file dialog to pick a ROM (native only).
    OpenRom,
    /// Load a specific ROM by path (a Recent-ROMs click; native only).
    LoadRom(PathBuf),
    /// Clear the Recent-ROMs list.
    ClearRecent,
    /// v1.3.0 — close the currently-loaded ROM and return to the no-ROM state.
    CloseRom,
    /// Save state to the most-recent slot.
    SaveState,
    /// Load state from the most-recent slot.
    LoadState,
    /// Quit the application.
    Quit,
    /// Toggle pause/resume.
    TogglePause,
    /// Reset (warm boot).
    Reset,
    /// Power-cycle (cold boot).
    PowerCycle,
    /// Toggle borderless fullscreen.
    ToggleFullscreen,
    /// v1.0.0 — toggle the menu bar (from the View menu).
    ToggleMenuBar,
    /// v1.0.0 — resize the window to an integer multiple of the NES resolution
    /// (1x..4x), from the View > Window Size menu.
    SetWindowScale(u32),
    /// v1.0.0 — cycle the inserted FDS disk side.
    CycleDiskSide,
    /// v1.8.9 — insert a specific FDS disk side (`Some(i)`) or eject (`None`).
    SetDiskSide(Option<usize>),
    /// v3.5.0 (`FE-04`) — load slot `i` of the open cartridge bundle
    /// (Emulation → Multicart).
    SelectBundleSlot(usize),
    /// v3.5.0 (`FE-04`) — File → New Multi-Disk Bundle… (native only; the
    /// variant stays un-gated so the dispatch match is exhaustive).
    NewBundle,
    /// v3.2.0 — swipe this barcode (the digits as typed) through the Datach
    /// reader (mapper 157). Validated again at the core boundary.
    ScanBarcode(String),
    /// v3.7.4 (IN-3) — attach (`true`) or detach the Famicom Data Recorder.
    TapeAttach(bool),
    /// v3.7.4 (IN-3) — set the Data Recorder's transport (Play / Record /
    /// Stop).
    TapeMode(rustynes_core::data_recorder::TapeMode),
    /// v3.7.4 (IN-3) — stop and rewind the tape.
    TapeRewind,
    /// v3.7.4 (IN-3) — load a WAV onto the tape (native file dialog).
    TapeLoadWav,
    /// v3.7.4 (IN-3) — save the tape as a WAV (native file dialog).
    TapeSaveWav,
    /// v1.0.0 — capture a screenshot of the current framebuffer (native).
    Screenshot,
    /// v1.0.0 — copy the current framebuffer to the system clipboard (native;
    /// the dispatch body is `#[cfg(not(wasm32))]`, the variant stays un-gated
    /// so the match remains exhaustive on every target).
    ScreenshotToClipboard,
    /// v1.0.0 — set the active save-state slot (0-7).
    SetSaveSlot(u8),
    /// v1.0.0 — save state to a specific slot.
    SaveStateSlot(u8),
    /// v1.0.0 — load state from a specific slot.
    LoadStateSlot(u8),
    /// v1.0.0 — open the Save-States manager window (thumbnail grid; native).
    OpenSaveStates,
    /// v1.8.9 — toggle the desktop on-screen virtual pad (a clickable egui
    /// controller for player 1; native-only).
    ToggleVirtualPad,
    /// v1.0.0 — toggle TAS movie recording.
    MovieRecordToggle,
    /// v1.0.0 — toggle TAS movie playback.
    MoviePlayToggle,
    /// v1.0.0 — branch the current movie playback into a new recording.
    MovieBranch,
    /// v1.6.0 B1 — import an external TAS movie (`.fm2` FCEUX / `.bk2`
    /// `BizHawk`) and begin playback against the running ROM.
    MovieImport,
    /// v1.6.0 B1 — export the current recording / loaded movie to an external
    /// TAS movie file (`.fm2` FCEUX / `.bk2` `BizHawk`) via the save dialog.
    MovieExport,
    /// v1.7.0 "Forge" Workstream H9 — export the current `TAStudio` movie's
    /// markers as a `SubRip` (`.srt`) subtitle track (frame-exact, at the
    /// region's frame rate), for muxing into an `A/V` dump. Native-only.
    MovieExportSubtitles,
    /// v3.8.0 (`T-GHOST-RACE`) — a ghost-race command.
    #[cfg(not(target_arch = "wasm32"))]
    Race(crate::debugger::race_panel::RaceRequest),
    /// v1.7.0 "Forge" Workstream D1 — export the trailing `seconds` of the live
    /// session timeline (the `HistoryViewer` over the rewind ring) as a replayable
    /// `.rnm` clip via the save dialog. The clip begins at the nearest start
    /// anchor at-or-before the window and replays bit-identically.
    HistoryExportClip {
        /// How many trailing seconds of the session to export.
        seconds: f64,
    },
    /// v1.6.0 "Studio" Workstream G — toggle A/V (video + synchronized audio)
    /// recording. Start opens a native save dialog (`.mp4` / `.mkv`) and arms an
    /// `ffmpeg`-piped recorder; a second invocation stops + finalizes. Native +
    /// `av-record`-feature-gated (the dispatch body is
    /// `#[cfg(all(feature = "av-record", not(wasm32)))]`); the variant stays
    /// un-gated so the match remains exhaustive on every target.
    AvRecordToggle,
    /// v1.0.0 — insert a Vs. System coin (acceptor #1).
    InsertCoin,
    /// Step the emulator exactly one frame (meaningful while paused).
    FrameAdvance,
    /// v1.0.0 — set the emulation-speed factor (25%..300% presets).
    SetSpeed(f32),
    /// v1.0.0 — set the overscan-crop toggle (`[graphics] hide_overscan`).
    SetOverscan(bool),
    /// v1.0.0 — open a tool panel (Cheats / Settings / Netplay / ...).
    OpenPanel(crate::debugger::ToolPanel),
    /// v1.0.0 — open a chip-inspection panel + force the deep overlay visible.
    OpenChipPanel(crate::debugger::ChipPanel),
    /// v1.2.0 beta.2 (Workstream C3) — open a dialog to pick an HD-pack folder
    /// or `.zip` for the loaded ROM and enable substitution (native; the
    /// dispatch body is `#[cfg(all(feature = "hd-pack", not(wasm32)))]`, the
    /// variant stays un-gated so the match remains exhaustive on every target).
    LoadHdPack,
    /// v1.2.0 beta.2 (Workstream C3) — disable + unload the active HD-pack for
    /// the loaded ROM.
    UnloadHdPack,
    /// v1.7.0 "Forge" G5 — start recording an HD-pack STARTER pack from live
    /// play (the HD-Pack Builder). Output-only; the variant stays un-gated so the
    /// match is exhaustive on every target (the dispatch body is gated on
    /// `hd-pack` + native).
    HdPackBuilderStart,
    /// v1.7.0 "Forge" G5 — stop the HD-Pack Builder and write the captured
    /// `hires.txt` + `tiles.png` starter pack to a chosen folder.
    HdPackBuilderStop,
    /// v1.4.0 Workstream D (D1) — open a dialog to pick a symbol/label file
    /// (`.sym` / Mesen `.mlb` / FCEUX `.nl`) and merge its labels into the
    /// debugger's annotation map (native; the dispatch body is
    /// `#[cfg(not(wasm32))]`, the variant stays un-gated so the match remains
    /// exhaustive on every target).
    LoadSymbols,
    /// v1.4.0 Workstream D (D1) — clear all loaded debugger symbols.
    ClearSymbols,
    /// v1.5.0 "Lens" Workstream I10 — open the in-app Documentation browser
    /// (native; the dispatch body is `#[cfg(not(wasm32))]`, the variant stays
    /// un-gated so the match remains exhaustive on every target).
    OpenDocumentation,
    /// v3.8.3 — an answer to [`UiShell::leave`].
    #[cfg(not(target_arch = "wasm32"))]
    Leave(LeaveAnswer),
}

/// v3.8.3 — something that ends with the game or the program and is in no file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeaveRow {
    /// The game's save cannot be written, for this reason.
    Save(String),
    /// A movie recording.
    Movie {
        /// How long it is.
        frames: usize,
        /// Its number among those that could not be written; `None` is the one under way.
        kept: Option<usize>,
    },
    /// The `TAStudio` project.
    Project,
    /// The HD-Pack Builder's capture, of this many tiles.
    Pack(usize),
    /// An A/V recording that is being encoded. It saves itself.
    Encoding,
}

#[cfg(not(target_arch = "wasm32"))]
impl LeaveRow {
    fn text(&self) -> String {
        match self {
            Self::Save(why) => crate::tf!(LeaveSave, why),
            Self::Movie { frames, .. } => crate::tf!(LeaveMovie, frames),
            Self::Project => crate::t!(LeaveProject).to_owned(),
            Self::Pack(tiles) => crate::tf!(LeavePack, tiles),
            Self::Encoding => crate::t!(LeaveEncoding).to_owned(),
        }
    }

    /// The label of the button that saves it, where the player can do that.
    fn button(&self) -> Option<&'static str> {
        match self {
            Self::Save(_) => Some(crate::t!(LeaveTryAgain)),
            Self::Movie { .. } | Self::Project | Self::Pack(_) => Some(crate::t!(LeaveSaveAs)),
            Self::Encoding => None,
        }
    }
}

/// v3.8.3 — what stands in the way of closing the game or the program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeaveView {
    /// Each thing that is not saved.
    pub rows: Vec<LeaveRow>,
    /// It is the program that ends.
    pub quitting: bool,
}

/// v3.8.3 — the player's answer to a [`LeaveView`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LeaveAnswer {
    /// Save this one, and ask again if anything is left.
    Save(LeaveRow),
    /// Go, and lose what is on the list.
    GoOn,
    /// Do not go.
    Stay,
}

/// Per-frame outputs from [`UiShell::build`].
///
/// Carries the chosen menu action (if any) for the `App` to dispatch AFTER the
/// egui pass — the pixel-aspect / theme changes are read directly off `config`
/// by the app, so the only deferred output here is [`MenuAction`].
#[derive(Debug, Default)]
pub struct ShellOutput {
    /// The menu action the user triggered this frame, if any.
    pub action: Option<MenuAction>,
}

/// Always-on shell state (window/modal visibility, the active settings tab, the
/// transient status toast, and the mirrored pause/fullscreen flags).
#[derive(Debug)]
#[allow(clippy::struct_excessive_bools)]
pub struct UiShell {
    /// Whether the top menu bar is shown. Default `true`.
    pub menu_visible: bool,
    /// Whether the tabbed settings window is open.
    pub show_settings_window: bool,
    /// v3.8.2 — a change made in it is not in the file yet.
    pub(crate) settings_unsaved: bool,
    /// Whether the About window is open.
    pub show_about: bool,
    /// Whether the keyboard-shortcuts window is open.
    pub show_shortcuts: bool,
    /// Whether the first-run welcome modal is shown. Initialised from
    /// `!config.welcome_shown`.
    pub show_welcome: bool,
    /// The currently selected settings tab.
    pub settings_tab: SettingsTab,
    /// The current transient status message, if any.
    pub status_message: Option<StatusMessage>,
    /// Whether emulation is paused (mirror of the produce gate).
    pub paused: bool,
    /// Whether the window is in borderless fullscreen (mirror of the gfx flag).
    pub fullscreen: bool,
    /// v1.0.0 — the active save-state slot (0-7), mirrored from the app so the
    /// File -> Save Slot radio shows the current selection.
    pub active_slot: u8,
    /// v1.5.0 "Lens" Workstream I9 — the device whose bindings the Keyboard
    /// Shortcuts window currently shows (Player 1..4 / Power Pad / Family BASIC),
    /// below the emulator-hotkey section.
    pub shortcuts_device: ShortcutsDevice,
    /// v1.7.0 "Forge" beta.5 (#55) — whether the status-bar `RetroAchievements`
    /// read-out shows its LONG-FORM variant (name + score + rich-presence +
    /// leaderboard trackers) instead of the compact `RA u/t (p pts)` line.
    /// Toggled by the freed backtick (`` ` ``) key, which formerly toggled the
    /// (now-removed) debugger toolbar HUD.
    pub ra_detail: bool,
    /// v3.2.0 — whether the Datach barcode window is open.
    pub show_barcode: bool,
    /// v3.2.0 — the digits typed into the Datach barcode window. Kept between
    /// openings so the same card can be swiped again.
    pub barcode_input: String,
    /// v3.8.3 — the question what to do with unsaved work, while it stands.
    pub leave: Option<LeaveView>,
}

/// v1.5.0 "Lens" Workstream I9 — selects which device the Keyboard Shortcuts
/// window shows in its controller section.
///
/// The emulator hotkeys are always listed above a separator; this picks the
/// per-device key map shown below them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ShortcutsDevice {
    /// Standard controller, player 1 (the default view).
    #[default]
    Player1,
    /// Standard controller, player 2.
    Player2,
    /// Standard controller, player 3 (Four Score).
    Player3,
    /// Standard controller, player 4 (Four Score).
    Player4,
    /// NES Power Pad / Family Trainer mat (fixed default mat keys).
    PowerPad,
    /// Family BASIC / Subor keyboard (host-key matrix, fixed mapping).
    FamilyKeyboard,
}

impl ShortcutsDevice {
    /// Display label for the selector + section header.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Player1 => "Player 1",
            Self::Player2 => "Player 2",
            Self::Player3 => "Player 3 (Four Score)",
            Self::Player4 => "Player 4 (Four Score)",
            Self::PowerPad => "Power Pad / Family Trainer",
            Self::FamilyKeyboard => "Family BASIC keyboard",
        }
    }

    /// v2.9.7 — [`Self::label`] in the current UI locale. `label` stays the
    /// stable English name (a `const fn`, usable where a translation lookup is
    /// not); this is what the selector and the section header display.
    #[must_use]
    pub fn display_label(self) -> &'static str {
        match self {
            Self::Player1 => crate::t!(ShellPlayer1),
            Self::Player2 => crate::t!(ShellPlayer2),
            Self::Player3 => crate::t!(ShellPlayer3),
            Self::Player4 => crate::t!(ShellPlayer4),
            // A product name, shown as printed on the accessory.
            Self::PowerPad => self.label(),
            Self::FamilyKeyboard => crate::t!(RebindFamilyKeyboard),
        }
    }
}

impl UiShell {
    /// Build the initial shell state from the loaded config (the welcome modal
    /// shows on a brand-new install where `welcome_shown` is still `false`).
    #[must_use]
    pub fn new(config: &Config) -> Self {
        Self {
            menu_visible: true,
            show_settings_window: false,
            settings_unsaved: false,
            show_about: false,
            show_shortcuts: false,
            show_welcome: !config.welcome_shown,
            settings_tab: SettingsTab::default(),
            status_message: None,
            paused: false,
            fullscreen: false,
            active_slot: 0,
            shortcuts_device: ShortcutsDevice::default(),
            ra_detail: false,
            show_barcode: false,
            barcode_input: String::new(),
            leave: None,
        }
    }

    /// Set a transient status message (replaces any prior one).
    pub fn set_status(&mut self, message: StatusMessage) {
        self.status_message = Some(message);
    }

    /// v3.8.2 — show `message` with the error already on the line, if there is one,
    /// instead of in its place. For what a starting game has to say: the program may
    /// just have said that its settings file is damaged.
    pub fn add_status(&mut self, message: StatusMessage) {
        self.status_message = Some(match self.status_message.take() {
            Some(old) if old.is_error() && !old.is_expired() => StatusMessage::new(
                if old.text.ends_with(['.', '!', '?']) {
                    format!("{} {}", old.text, message.text)
                } else {
                    format!("{}. {}", old.text, message.text)
                },
                old.color,
                old.duration + message.duration,
            ),
            _ => message,
        });
    }

    /// v3.8.4 — add `text`, if there is any, to whatever the line says, which stays
    /// longer. An error or a warning keeps its colour; the green of a success would not suit a
    /// sentence that may be a warning.
    pub fn also_say(&mut self, text: Option<String>) {
        let Some(text) = text.filter(|text| !text.is_empty()) else {
            return;
        };
        let old = self
            .status_message
            .take()
            .filter(|m| !m.is_expired() && !m.text.is_empty());
        self.status_message = Some(match old {
            Some(old) => {
                let stop = if old.text.ends_with(['.', '!', '?']) {
                    ""
                } else {
                    "."
                };
                let more = StatusMessage::info(text);
                StatusMessage::new(
                    format!("{}{stop} {}", old.text, more.text),
                    if old.color == StatusMessage::SUCCESS {
                        more.color
                    } else {
                        old.color
                    },
                    old.duration + more.duration,
                )
            }
            None => StatusMessage::info(text),
        });
    }

    /// Drop the current status message if it has fully faded.
    pub fn clear_expired_status(&mut self) {
        if self
            .status_message
            .as_ref()
            .is_some_and(StatusMessage::is_expired)
        {
            self.status_message = None;
        }
    }
}

/// Context the app threads into [`UiShell::build`] each frame so the shell can
/// render the status bar + welcome shortcuts without locking the emu inside the
/// egui closure.
// These are independent per-frame status flags captured from the core, not a
// state machine — a bitfield would be less clear than named bools.
#[allow(clippy::struct_excessive_bools)]
pub struct ShellFrame<'a> {
    /// The current ROM label (or a placeholder when none is loaded).
    pub rom_label: &'a str,
    /// Whether a ROM is currently loaded (captured under a brief lock BEFORE the
    /// egui pass — never read inside the closure).
    pub rom_loaded: bool,
    /// v3.8.3 — it is a Vs. `DualSystem` cabinet, two consoles in one: movies, `TAStudio`,
    /// A/V recording, races, HD packs and the inspectors are for one (ADR 0032).
    pub cabinet: bool,
    /// The latest measured frames-per-second.
    pub fps: f32,
    /// v1.0.0 (BUG-4) — whether a netplay session is active. The Pause menu item
    /// is disabled while this is set (pausing would stall the rollback session).
    pub netplay_active: bool,
    /// v1.0.0 — number of FDS disk sides (0 = not an FDS game). Enables the
    /// File-menu disk items.
    pub disk_sides: usize,
    /// v1.8.9 — the currently inserted FDS disk side, or `None` when ejected, for
    /// the Multi-Disk submenu's radio state.
    pub inserted_disk_side: Option<usize>,
    /// v3.5.0 (`FE-04`) — one name per disk side when the disk set came from a
    /// Multi-Disk bundle (`"Disk 1 side A"`, ...); empty otherwise, and the
    /// menu falls back to "Side N".
    pub disk_side_names: &'a [String],
    /// v3.5.0 (`FE-04`) — the open cartridge bundle's slot names (Emulation →
    /// Multicart); empty when no cartridge bundle is open.
    pub bundle_slots: &'a [String],
    /// v3.5.0 — the loaded cartridge-bundle slot, for the radio state.
    pub bundle_slot: Option<usize>,
    /// v1.0.0 — whether the loaded game is a Vs. System title (enables the
    /// "Insert Coin" item).
    pub vs_system: bool,
    /// v3.2.0 — whether the cartridge has a barcode reader (the Datach,
    /// mapper 157). Shows the Emulation menu's "Scan Barcode..." item.
    pub barcode_reader: bool,
    /// v3.7.4 (IN-3) — the Data Recorder's transport, `None` with no recorder
    /// attached. Drives the Emulation menu's "Data Recorder" submenu.
    pub tape: Option<rustynes_core::data_recorder::TapeMode>,
    /// v1.0.0 — the human-readable mapper name (empty when unavailable).
    pub mapper_label: &'a str,
    /// v1.0.0 — the region label (`"NTSC"` / `"PAL"` / `"Dendy"`).
    pub region_label: &'a str,
    /// v1.0.0 — the configured run-ahead depth (frames).
    pub run_ahead: u32,
    /// v1.0.0 — the emulation-speed factor (1.0 = 100%); drives the Speed
    /// submenu checkmark + the status-bar speed readout (shown when != 1.0).
    pub speed: f32,
    /// v1.0.0 — whether emulation is paused (mirror; drives the paused overlay).
    pub paused: bool,
    /// v1.0.0 — whether a TAS movie is currently recording (drives the Tools
    /// menu Record/Stop label).
    pub movie_recording: bool,
    /// v1.0.0 — whether a TAS movie is currently playing back (drives the Tools
    /// menu Play/Stop label).
    pub movie_playing: bool,
    /// v3.8.0 — nothing the game saves is kept until it is loaded again
    /// (`EmuCore::saving_is_off`); a lasting notice in the status bar.
    pub saving_is_off: bool,
    /// v1.6.0 "Studio" Workstream G — whether an A/V recording is currently
    /// armed (drives the Tools menu "Record A/V" / "Stop A/V Recording" label).
    /// Always present so the struct literal is target-agnostic; only read by
    /// the `av-record`-gated menu item.
    pub av_recording: bool,
    /// v1.5.0 "Lens" Workstream I2 — whether Fast Forward is currently engaged
    /// (the bound key is held). Drives the Emulation-menu Fast Forward item so
    /// it shows a live "ON" state instead of a permanently greyed hint.
    pub fast_forwarding: bool,
    /// v1.7.0 "Forge" G5 — whether the HD-Pack Builder is currently recording a
    /// starter pack (drives the HD Pack submenu Start/Stop label). Always present
    /// so the struct literal is target-agnostic; only read by the `hd-pack`-gated
    /// menu item.
    pub hd_pack_building: bool,
    /// v1.5.0 "Lens" Workstream I7 — a compact `RetroAchievements` status string
    /// for the status bar (e.g. `"RA 12/40 (240 pts) HARDCORE"`), relocated
    /// from the retired-overlay HUD readout. `None` when the feature is off, no
    /// user is logged in, or no game is loaded. Shown between the emulator-state
    /// label and the FPS counter.
    pub ra_status: Option<String>,
    /// v1.7.0 "Forge" beta.5 (#55) — a compact netplay status line (peer role +
    /// ping + frame + rollback/stall), relocated from the retired `` ` `` toolbar
    /// HUD into the status bar. `None` while no session is active/connecting.
    pub netplay_detail: Option<String>,
    /// v1.7.0 "Forge" Workstream H4 — the running lag-frame count since the ROM
    /// loaded (forward frames in which the program polled no controller).
    /// Shown next to FPS when `[ui] show_lag_frames` is on; `None` (the toggle
    /// off, or no ROM) hides the readout. Pure observation.
    pub lag_frames: Option<u32>,
}

impl UiShell {
    /// Build the always-on shell UI for this frame. Returns a [`ShellOutput`]
    /// carrying the menu action (if any) for the app to dispatch afterwards.
    ///
    /// `config` is edited in place (theme combo, 8:7 toggle, recent list);
    /// `settings_body` renders the Settings window's Video / Audio / Advanced
    /// tab body for the [`SettingsTab`] passed to it (so each tab shows only its
    /// own section), and `input_body` renders the Input tab — both reusing the
    /// existing debugger settings + input-rebind widgets so their live-apply
    /// plumbing is untouched.
    #[allow(clippy::too_many_lines)]
    pub fn build(
        &mut self,
        root_ui: &mut egui::Ui,
        config: &mut Config,
        frame: &ShellFrame<'_>,
        mut settings_body: impl FnMut(&mut egui::Ui, &mut Config, SettingsTab),
        mut input_body: impl FnMut(&mut egui::Ui, &mut Config),
    ) -> ShellOutput {
        self.clear_expired_status();
        let mut out = ShellOutput::default();

        // egui 0.35 — the top/bottom panels are shown inside the root `Ui`
        // (`Panel::show(ui, ..)`, renamed from `show_inside` in 0.35); the
        // floating windows + modals still take the `&Context`, reachable via
        // `ui.ctx()`.
        let ctx = root_ui.ctx().clone();
        // First of all: a window that is open behind the question took the key.
        #[cfg(not(target_arch = "wasm32"))]
        let stay =
            (self.leave.is_some() && esc_closes(&ctx, &mut true)).then_some(LeaveAnswer::Stay);
        if self.menu_visible {
            self.menu_bar(root_ui, config, frame, &mut out);
        }
        self.status_bar(root_ui, frame, config);
        self.settings_window(&ctx, config, &mut settings_body, &mut input_body);
        self.welcome_modal(&ctx, config);
        about_window(&ctx, &mut self.show_about);
        self.shortcuts_window(&ctx, config);
        self.barcode_window(&ctx, frame, &mut out);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(answer) =
            stay.or_else(|| self.leave.as_ref().and_then(|v| leave_window(&ctx, v)))
        {
            out.action = Some(MenuAction::Leave(answer));
        }
        #[cfg(not(target_arch = "wasm32"))]
        crate::about_fx::render(&ctx);

        out
    }

    /// Render the top menu bar (v1.0.0 IA — surfaces Netplay / RA / Cheats /
    /// Movies / Perf / save-slots / disk / screenshot directly instead of
    /// burying them in the debugger overlay). Every ROM-dependent item is
    /// disabled when no ROM is loaded; platform-only items (Open ROM, Netplay,
    /// Screenshot, RA) are `#[cfg]`-gated out on wasm.
    ///
    /// v1.7.0 "Forge" beta.5 (#52) — the bar covers the full v1.7.0 feature set:
    /// the consolidated Input Display (#51), `TAStudio`, Replay/TAS, movie
    /// import /
    /// export (`.fm2` / `.bk2`), Export-Last-30s clip (`HistoryViewer`), A/V
    /// recording, the HD-Pack loader + Pixel Inspector + Builder, the Cartridge
    /// Info / header editor, symbol loading, and the chip / Watch / call-stack
    /// inspectors. The Lua-script IPC / automation surface (`comm.*` / `client.*`)
    /// is driven from the Lua Script panel, not its own menu item. Every entry
    /// carries a Font-Awesome glyph (audited in #52).
    #[allow(clippy::too_many_lines)]
    fn menu_bar(
        &mut self,
        root_ui: &mut egui::Ui,
        config: &mut Config,
        frame: &ShellFrame<'_>,
        out: &mut ShellOutput,
    ) {
        use crate::debugger::{ChipPanel, ToolPanel};
        use crate::icons::{glyph, label as ic};
        // Clone the system bindings up front so the accelerator hints can read
        // them without holding a `&config` borrow across the `&mut config` edits
        // (theme / aspect / fps / run-ahead) the closure also makes. The clone
        // is a handful of small `String`s, built once per frame — negligible.
        let keys = config.input.system.clone();

        // v1.2.0 Workstream H1 — per-item contextual enable predicates derived
        // from the live frame state, mirroring the `GeraNES` reference
        // emulator's menu-gating behavior:
        //
        // (Restored 2026-12-19 (v3.8.0): until v2.3.0, `be4fbef0`, this comment read "mirroring GeraNES
        // `MenuUI.inl`", "Open ROM / Open Recent (GeraNES `netplayRomChangeRestricted`)" and
        // "(GeraNES `replayInteractionLocked` / `replayRecordingActive`)".)
        //
        // - `rom_change_restricted`: while a netplay session is active the
        //   loaded ROM must not change under the rollback session — disables
        //   Open ROM / Open Recent (the `GeraNES` reference emulator restricts
        //   ROM changes during netplay the same way).
        // - `replay_locked`: while a TAS movie is recording OR playing back, the
        //   session owns the input/state timeline — disables load-state and the
        //   reset/power-cycle/disk actions that would desync the replay
        //   (matching the `GeraNES` reference emulator's replay-interaction
        //   lockout). The
        //   per-item Record/Play gating below additionally distinguishes the
        //   recording-vs-playing case (you can't Record over a Playback, etc.).
        //
        // These only gate which items are *clickable*; the dispatched
        // `MenuAction` set is unchanged.
        let rom = frame.rom_loaded;
        let rom_change_restricted = frame.netplay_active;
        let replay_locked = frame.movie_recording || frame.movie_playing;
        // A loaded ROM whose state/timeline the user may freely manipulate
        // (not netplay-locked, not replay-locked). Used to gate the
        // state-mutating items uniformly.
        let rom_interactive = rom && !replay_locked;
        // v2.9.9 (NF-11) — a state load or a disk change during netplay
        // happens on one peer only and desyncs the session, exactly as a
        // Reset does, so these items are greyed under netplay too. The
        // dispatch sites refuse the same cases (`session_policy`); this only
        // makes the menu say so before the click.
        let load_interactive = rom_interactive && !rom_change_restricted;
        // v3.5.0 — a recording records the disk, a scan and a coin
        // (`rustynes_core::ExtraInput`), so only playback and netplay grey
        // them; `session_policy` refuses the same cases.
        let disk_interactive = !frame.movie_playing && !rom_change_restricted;
        // egui-0.34 menu close model (BUG-3 investigation). The new `MenuBar`
        // builds each top item as a `MenuButton` that inherits the bar's
        // `MenuConfig::close_behavior`, which defaults to
        // `PopupCloseBehavior::CloseOnClick` — a click ANYWHERE (inside or
        // outside the popup) closes the open top menu, *gated* by egui's
        // `is_deepest_open_sub_menu` / `MenuState` tracking: while egui believes
        // a submenu is still open, the top-level close is deferred to that
        // submenu. We deliberately keep every item a DIRECT child of its menu
        // (never wrapped in `add_enabled_ui`, whose nested UI scope perturbs that
        // tracking — the long-standing BUG-1 caveat) and rely on egui's built-in
        // CloseOnClick + Escape handling rather than a bespoke close path, so we
        // don't regress item selection. The "menu lingers until several clicks"
        // report (BUG-3) needs an on-device repro (which menu, click-vs-hover,
        // what finally dismisses it) to pin the exact `MenuState` trigger; we do
        // NOT hack the interaction blind here.
        egui::Panel::top("shell_menu_bar").show(root_ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                // ----- File -----
                ui.menu_button(ic(glyph::FILE, crate::t!(MenuFile)), |ui| {
                    // (H1) Open ROM / Open Recent change the loaded ROM — locked
                    // out while a netplay session is active (a ROM swap would
                    // desync the rollback peers).
                    #[cfg(not(target_arch = "wasm32"))]
                    if accel_enabled(
                        ui,
                        !rom_change_restricted,
                        &ic(glyph::FOLDER_OPEN, crate::t!(MenuOpenRom)),
                        &keys.open_rom,
                    )
                    .clicked()
                    {
                        out.action = Some(MenuAction::OpenRom);
                        ui.close();
                    }
                    // v3.5.0 (`FE-04`) — write a `.rnbundle` from picked images
                    // and open it.
                    #[cfg(not(target_arch = "wasm32"))]
                    if ui
                        .add_enabled(
                            !rom_change_restricted,
                            egui::Button::new(ic(glyph::FOLDER_OPEN, crate::t!(MenuNewBundle))),
                        )
                        .clicked()
                    {
                        out.action = Some(MenuAction::NewBundle);
                        ui.close();
                    }

                    #[cfg(not(target_arch = "wasm32"))]
                    if rom_change_restricted {
                        // Disabled placeholder (a submenu can't carry an
                        // `enabled` flag the way a button does, and an
                        // `add_enabled_ui` wrapper breaks egui's sibling-hover
                        // auto-close — BUG-1), so surface it as a greyed item.
                        ui.add_enabled(
                            false,
                            egui::Button::new(ic(
                                glyph::CLOCK_ROTATE_LEFT,
                                crate::t!(MenuOpenRecent),
                            )),
                        );
                    } else {
                        ui.menu_button(
                            ic(glyph::CLOCK_ROTATE_LEFT, crate::t!(MenuOpenRecent)),
                            |ui| {
                                if config.recent_roms.paths.is_empty() {
                                    ui.label(crate::t!(MenuNoRecentRoms));
                                } else {
                                    for path in config.recent_roms.paths.clone() {
                                        let name = path
                                            .file_name()
                                            .and_then(|n| n.to_str())
                                            .unwrap_or_else(|| crate::t!(ShellUnknown))
                                            .to_string();
                                        // (audit m3) gray out entries whose file is gone.
                                        let exists = path.exists();
                                        if ui
                                            .add_enabled(
                                                exists,
                                                egui::Button::new(ic(glyph::FOLDER_OPEN, &name)),
                                            )
                                            .clicked()
                                        {
                                            out.action = Some(MenuAction::LoadRom(path));
                                            ui.close();
                                        }
                                    }
                                    ui.separator();
                                    if ui
                                        .button(ic(glyph::XMARK, crate::t!(ShellClearRecent)))
                                        .clicked()
                                    {
                                        out.action = Some(MenuAction::ClearRecent);
                                        ui.close();
                                    }
                                }
                            },
                        );
                    }

                    // v1.3.0 — close the current ROM (back to the no-ROM state).
                    // A ROM change, so locked during netplay like Open ROM/Recent.
                    if ui
                        .add_enabled(
                            rom && !rom_change_restricted,
                            egui::Button::new(ic(glyph::XMARK, crate::t!(ShellCloseRom))),
                        )
                        .clicked()
                    {
                        out.action = Some(MenuAction::CloseRom);
                        ui.close();
                    }

                    ui.separator();

                    // v1.3.0 menu reorg — all save-state actions grouped under a
                    // single "Save States" submenu (Save/Load to the active slot,
                    // the per-slot pickers, and the thumbnail-grid manager). The
                    // FDS "Swap Disk Side" item moved to the Emulation menu.
                    ui.menu_button(ic(glyph::FLOPPY_DISK, crate::t!(MenuSaveStates)), |ui| {
                        // (H1) Save-state SAVE is allowed during playback (it just
                        // snapshots) but not while RECORDING (the GeraNES rule:
                        // saving mid-record is fine; loading is the dangerous one).
                        // We keep SAVE enabled whenever a ROM is loaded.
                        if accel_enabled(
                            ui,
                            rom,
                            &ic(glyph::FLOPPY_DISK, crate::t!(ShellSaveState)),
                            &keys.save_state,
                        )
                        .clicked()
                        {
                            out.action = Some(MenuAction::SaveState);
                            ui.close();
                        }
                        // (H1) Load-state restores the timeline — forbidden while a
                        // movie is recording (rewrites the recording) OR playing
                        // back (desyncs playback). Mirrors the `GeraNES`
                        // reference emulator's replay recording/interaction lockout.
                        // (Restored 2026-12-19 (v3.8.0): until v2.3.0 "Mirrors GeraNES
                        // `replayRecordingActive` / `replayInteractionLocked`.")
                        if accel_enabled(
                            ui,
                            load_interactive,
                            &ic(glyph::DOWNLOAD, crate::t!(ShellLoadState)),
                            &keys.load_state,
                        )
                        .clicked()
                        {
                            out.action = Some(MenuAction::LoadState);
                            ui.close();
                        }
                        ui.separator();
                        ui.menu_button(ic(glyph::FLOPPY_DISK, crate::t!(ShellActiveSlot)), |ui| {
                            for slot in 0u8..8 {
                                if ui
                                    .radio(
                                        self.active_slot == slot,
                                        crate::tf!(ShellSlotN, slot + 1),
                                    )
                                    .clicked()
                                {
                                    self.active_slot = slot;
                                    out.action = Some(MenuAction::SetSaveSlot(slot));
                                    ui.close();
                                }
                            }
                        });
                        // BUG-1: build the submenus as DIRECT children (not inside
                        // `add_enabled_ui`, whose nested UI scope breaks egui's
                        // sibling-hover auto-close), with disabled placeholders
                        // when no ROM is loaded.
                        // (H1) Save-to-slot needs only a ROM; Load-from-slot is
                        // additionally replay-locked (same rule as Load State).
                        if rom {
                            ui.menu_button(
                                ic(glyph::FLOPPY_DISK, crate::t!(ShellSaveToSlot)),
                                |ui| {
                                    for slot in 0u8..8 {
                                        if ui.button(crate::tf!(ShellSlotN, slot + 1)).clicked() {
                                            out.action = Some(MenuAction::SaveStateSlot(slot));
                                            ui.close();
                                        }
                                    }
                                },
                            );
                        } else {
                            ui.add_enabled(
                                false,
                                egui::Button::new(ic(
                                    glyph::FLOPPY_DISK,
                                    crate::t!(ShellSaveToSlot),
                                )),
                            );
                        }
                        if load_interactive {
                            ui.menu_button(
                                ic(glyph::DOWNLOAD, crate::t!(ShellLoadFromSlot)),
                                |ui| {
                                    for slot in 0u8..8 {
                                        if ui.button(crate::tf!(ShellSlotN, slot + 1)).clicked() {
                                            out.action = Some(MenuAction::LoadStateSlot(slot));
                                            ui.close();
                                        }
                                    }
                                },
                            );
                        } else {
                            ui.add_enabled(
                                false,
                                egui::Button::new(ic(
                                    glyph::DOWNLOAD,
                                    crate::t!(ShellLoadFromSlot),
                                )),
                            );
                        }

                        // v1.0.0 — the Save-States manager window (thumbnail grid).
                        // Native slots live on the filesystem; v1.4.0 E2 added the
                        // browser equivalent backed by IndexedDB (`wasm_save_states`),
                        // so the manager is now available on both. (H1) The grid is
                        // keyed on the loaded ROM's hash — needs a ROM.
                        ui.separator();
                        if ui
                            .add_enabled(
                                rom,
                                egui::Button::new(ic(glyph::IMAGE, crate::t!(ShellManageStates))),
                            )
                            .clicked()
                        {
                            out.action = Some(MenuAction::OpenSaveStates);
                            ui.close();
                        }
                    });

                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        ui.separator();
                        if ui
                            .add_enabled(
                                frame.rom_loaded,
                                egui::Button::new(ic(glyph::IMAGE, crate::t!(ShellTakeScreenshot))),
                            )
                            .clicked()
                        {
                            out.action = Some(MenuAction::Screenshot);
                            ui.close();
                        }
                        // v1.0.0 — copy the current frame to the system clipboard
                        // (in addition to the save-to-PNG above). Native-only.
                        if ui
                            .add_enabled(
                                frame.rom_loaded,
                                egui::Button::new(ic(
                                    glyph::CLIPBOARD,
                                    crate::t!(ShellCopyScreenshot),
                                )),
                            )
                            .clicked()
                        {
                            out.action = Some(MenuAction::ScreenshotToClipboard);
                            ui.close();
                        }
                    }

                    ui.separator();

                    if accel_item(
                        ui,
                        &ic(glyph::RIGHT_FROM_BRACKET, crate::t!(MenuQuit)),
                        &keys.quit,
                    )
                    .clicked()
                    {
                        out.action = Some(MenuAction::Quit);
                        ui.close();
                    }
                });

                // ----- Emulation -----
                ui.menu_button(ic(glyph::CALCULATOR, crate::t!(MenuEmulation)), |ui| {
                    let pause_label = if self.paused {
                        ic(glyph::PLAY, crate::t!(ShellResume))
                    } else {
                        ic(glyph::PAUSE, crate::t!(ShellPause))
                    };
                    // (BUG-4) disabled during netplay. (UX3 BUG-1) show the
                    // pause/resume accelerator key alongside the label.
                    if ui
                        .add_enabled(
                            frame.rom_loaded && !frame.netplay_active,
                            egui::Button::new(pause_label).shortcut_text(accel_hint(&keys.pause)),
                        )
                        .clicked()
                    {
                        out.action = Some(MenuAction::TogglePause);
                        ui.close();
                    }
                    // (H1) Reset / Power-cycle restart the session — locked
                    // during netplay (desyncs peers) and during a replay
                    // (diverges the timeline). Mirrors GeraNES Reset gating
                    // (`!netplayClientRestricted && !isReplayResetRestricted`).
                    let hw_interactive = rom && !rom_change_restricted && !replay_locked;
                    if accel_enabled(
                        ui,
                        hw_interactive,
                        &ic(glyph::ROTATE_RIGHT, crate::t!(RebindActReset)),
                        &keys.reset,
                    )
                    .clicked()
                    {
                        out.action = Some(MenuAction::Reset);
                        ui.close();
                    }
                    if accel_enabled(
                        ui,
                        hw_interactive,
                        &ic(glyph::ROTATE_RIGHT, crate::t!(ShellPowerCycle)),
                        &keys.power_cycle,
                    )
                    .clicked()
                    {
                        out.action = Some(MenuAction::PowerCycle);
                        ui.close();
                    }
                    ui.separator();
                    // v1.5.0 I2 — Frame Advance steps exactly one frame and is
                    // only meaningful WHILE PAUSED (a press while running is a
                    // no-op in `request_frame_advance`). The menu item now mirrors
                    // that: enabled only when a ROM is loaded AND paused AND not
                    // replay/netplay-locked — so it never looks clickable when it
                    // would silently do nothing. (H1) Locked during netplay (the
                    // peers drive frame stepping).
                    if accel_enabled(
                        ui,
                        rom && self.paused && !rom_change_restricted,
                        &ic(glyph::FORWARD_STEP, crate::t!(ShellFrameAdvance)),
                        &keys.frame_advance,
                    )
                    .clicked()
                    {
                        out.action = Some(MenuAction::FrameAdvance);
                        ui.close();
                    }
                    // v1.5.0 I2 — Fast Forward is a held key (no toggle action),
                    // but the item is no longer a permanently-greyed dead hint: it
                    // reads as a live status row showing whether FF is currently
                    // engaged plus the bound key to hold. Enabled-looking while a
                    // ROM is loaded so the "(hold X)" affordance is legible.
                    let ff_label = if frame.fast_forwarding {
                        crate::tf!(ShellFastForwardOn, keys.fast_forward)
                    } else {
                        crate::tf!(ShellFastForwardHold, keys.fast_forward)
                    };
                    ui.add_enabled(
                        rom && !rom_change_restricted,
                        egui::Button::new(ic(glyph::FORWARD_FAST, &ff_label)),
                    )
                    .on_hover_text(crate::t!(ShellFastForwardHover));
                    ui.separator();
                    run_ahead_menu(ui, config, crate::runahead::AVAILABLE);
                    // v1.0.0 — emulation-speed presets (transient; not
                    // persisted, so the menu always opens at 100% on launch).
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    let speed_pct = (frame.speed * 100.0).round() as u32;
                    // (H1) The Speed submenu opens only with a ROM; during a
                    // netplay session only the 100% preset is selectable (the
                    // peers run lockstep at the console rate). Mirrors GeraNES
                    // `isNetplaySpeedRestricted` (only `Normal` enabled).
                    ui.add_enabled_ui(rom, |ui| {
                        ui.menu_button(
                            ic(glyph::SLIDERS, &crate::tf!(ShellSpeedPct, speed_pct)),
                            |ui| {
                                for &preset in &[0.25_f32, 0.5, 0.75, 1.0, 1.5, 2.0, 3.0] {
                                    #[allow(
                                        clippy::cast_possible_truncation,
                                        clippy::cast_sign_loss
                                    )]
                                    let pct = (preset * 100.0).round() as u32;
                                    // Float-equality is fine: the menu sets these
                                    // exact preset values, and the keys step the same.
                                    #[allow(clippy::float_cmp)]
                                    let selected = frame.speed == preset;
                                    #[allow(clippy::float_cmp)]
                                    let preset_enabled = !rom_change_restricted || preset == 1.0;
                                    if ui
                                        .add_enabled(
                                            preset_enabled,
                                            egui::RadioButton::new(selected, format!("{pct}%")),
                                        )
                                        .clicked()
                                    {
                                        out.action = Some(MenuAction::SetSpeed(preset));
                                        ui.close();
                                    }
                                }
                            },
                        );
                    });
                    // Region is read-only (no core setter): display only.
                    ui.add_enabled(
                        false,
                        egui::Button::new(ic(
                            glyph::GLOBE,
                            &crate::tf!(ShellRegion, frame.region_label),
                        )),
                    );
                    // (H1) Inserting a Vs. coin is a hardware action — locked
                    // during netplay (the host drives arcade hardware), and
                    // (v3.5.0) during movie playback; a recording records it.
                    if frame.vs_system
                        && accel_enabled(
                            ui,
                            rom && disk_interactive,
                            &ic(glyph::COINS, crate::t!(ShellVsInsertCoin)),
                            &keys.insert_coin,
                        )
                        .clicked()
                    {
                        out.action = Some(MenuAction::InsertCoin);
                        ui.close();
                    }
                    // v1.3.0 menu reorg — FDS disk controls (only meaningful for
                    // FDS games; moved here from the File menu). (H1) Disk-swap
                    // mutates the running session — locked during playback
                    // and netplay; since v3.5.0 a recording records it.
                    if frame.disk_sides > 0 {
                        ui.separator();
                        // v2.3.6 menu reorg — the swap accelerator and the
                        // per-side selector were two sibling entries describing
                        // one piece of hardware; they are now one submenu. The
                        // accelerator (F9 by default) is global and unaffected by
                        // the extra hop, so nothing gets slower to reach in
                        // practice — only tidier to read.
                        ui.menu_button(ic(glyph::FLOPPY_DISK, "Famicom Disk System"), |ui| {
                            if accel_enabled(
                                ui,
                                disk_interactive,
                                &ic(glyph::FLOPPY_DISK, crate::t!(ShellSwapDiskSide)),
                                &keys.disk_swap,
                            )
                            .clicked()
                            {
                                out.action = Some(MenuAction::CycleDiskSide);
                                ui.close();
                            }
                            ui.separator();
                            // v1.8.9 — Multi-Disk: insert a specific side directly (a
                            // multi-disk FDS game prompts "insert side N"), or eject.
                            // Disabled during playback and netplay, like the cycle
                            // item above (v3.5.0: a recording records the swap).
                            ui.add_enabled_ui(disk_interactive, |ui| {
                                for i in 0..frame.disk_sides {
                                    // v3.5.0 — a bundle's side names, else
                                    // the numbered default.
                                    let label = frame.disk_side_names.get(i).map_or_else(
                                        || crate::tf!(ShellSideN, i + 1),
                                        Clone::clone,
                                    );
                                    if ui
                                        .radio(frame.inserted_disk_side == Some(i), label)
                                        .clicked()
                                    {
                                        out.action = Some(MenuAction::SetDiskSide(Some(i)));
                                        ui.close();
                                    }
                                }
                                ui.separator();
                                if ui
                                    .radio(
                                        frame.inserted_disk_side.is_none(),
                                        crate::t!(ShellEject),
                                    )
                                    .clicked()
                                {
                                    out.action = Some(MenuAction::SetDiskSide(None));
                                    ui.close();
                                }
                            });
                        });
                    }
                    // v3.5.0 (`FE-04`) — the open cartridge bundle's slots. Each
                    // is its own game, so picking one is a ROM load (locked
                    // out with Open ROM while netplay forbids a ROM change).
                    if !frame.bundle_slots.is_empty() {
                        ui.separator();
                        ui.menu_button(ic(glyph::FOLDER_OPEN, crate::t!(ShellMulticart)), |ui| {
                            ui.add_enabled_ui(!rom_change_restricted, |ui| {
                                for (i, name) in frame.bundle_slots.iter().enumerate() {
                                    if ui.radio(frame.bundle_slot == Some(i), name).clicked() {
                                        out.action = Some(MenuAction::SelectBundleSlot(i));
                                        ui.close();
                                    }
                                }
                            });
                        });
                    }
                    // v3.2.0 — the Datach barcode reader (mapper 157 only).
                    // Locked like the disk controls: during playback (the
                    // movie scans what it recorded) and netplay (which does
                    // not carry a scan). The window says why.
                    if frame.barcode_reader {
                        ui.separator();
                        if ui
                            .add_enabled(
                                disk_interactive,
                                egui::Button::new(ic(glyph::BARCODE, crate::t!(ShellScanBarcode))),
                            )
                            .on_disabled_hover_text(crate::t!(ShellBarcodeLocked))
                            .clicked()
                        {
                            self.show_barcode = true;
                            ui.close();
                        }
                    }
                    // v3.7.4 (IN-3) — the Famicom Data Recorder. The
                    // transport is in a movie's input stream and allowed
                    // while one records; loading a tape is not (the app's
                    // `session_policy` check says why).
                    if rom && !frame.cabinet {
                        ui.separator();
                        ui.menu_button(ic(glyph::FLOPPY_DISK, "Data Recorder"), |ui| {
                            use rustynes_core::data_recorder::TapeMode;
                            let attached = frame.tape.is_some();
                            ui.add_enabled_ui(disk_interactive, |ui| {
                                let mut checked = attached;
                                if ui.checkbox(&mut checked, "Attached").changed() {
                                    out.action = Some(MenuAction::TapeAttach(!attached));
                                    ui.close();
                                }
                                for (mode, text) in [
                                    (TapeMode::Playing, "Play"),
                                    (TapeMode::Recording, "Record"),
                                    (TapeMode::Stopped, "Stop"),
                                ] {
                                    if ui.radio(frame.tape == Some(mode), text).clicked() {
                                        out.action = Some(MenuAction::TapeMode(mode));
                                        ui.close();
                                    }
                                }
                                if ui
                                    .add_enabled(attached, egui::Button::new("Rewind"))
                                    .clicked()
                                {
                                    out.action = Some(MenuAction::TapeRewind);
                                    ui.close();
                                }
                            });
                            // The WAV items need a native file dialog.
                            #[cfg(not(target_arch = "wasm32"))]
                            {
                                ui.separator();
                                if ui
                                    .add_enabled(
                                        disk_interactive,
                                        egui::Button::new("Load Tape (WAV)..."),
                                    )
                                    .clicked()
                                {
                                    out.action = Some(MenuAction::TapeLoadWav);
                                    ui.close();
                                }
                                if ui
                                    .add_enabled(attached, egui::Button::new("Save Tape (WAV)..."))
                                    .clicked()
                                {
                                    out.action = Some(MenuAction::TapeSaveWav);
                                    ui.close();
                                }
                            }
                        });
                    }
                });

                // ----- View -----
                ui.menu_button(ic(glyph::EYE, crate::t!(MenuView)), |ui| {
                    if ui
                        .button(ic(glyph::GEAR, crate::t!(ShellSettingsItem)))
                        .clicked()
                    {
                        self.show_settings_window = true;
                        ui.close();
                    }
                    ui.menu_button(ic(glyph::PALETTE, crate::t!(MenuTheme)), |ui| {
                        for theme in AppTheme::all() {
                            if ui
                                .radio_value(&mut config.ui.theme, theme, theme.display_name())
                                .clicked()
                            {
                                save_config(config);
                                ui.close();
                            }
                        }
                    });
                    if ui
                        .checkbox(
                            &mut config.ui.pixel_aspect_correction,
                            ic(glyph::TV, crate::t!(ShellPixelAspect)),
                        )
                        .changed()
                    {
                        save_config(config);
                    }
                    // v1.0.0 — overscan crop (top/bottom 8 scanlines). Applied
                    // live via the menu action so the gfx letterbox updates.
                    if ui
                        .checkbox(
                            &mut config.graphics.hide_overscan,
                            ic(glyph::TV, crate::t!(ShellHideOverscan)),
                        )
                        .changed()
                    {
                        save_config(config);
                        out.action = Some(MenuAction::SetOverscan(config.graphics.hide_overscan));
                    }
                    // (audit m4) Fullscreen is a native-only window mode.
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        // (BUG-2) read-only mirror — never flip here.
                        let mut fs = self.fullscreen;
                        if accel_changed(
                            ui,
                            &mut fs,
                            &ic(glyph::EXPAND, crate::t!(RebindActFullscreen)),
                            &keys.fullscreen,
                        ) {
                            out.action = Some(MenuAction::ToggleFullscreen);
                            ui.close();
                        }
                    }
                    #[cfg(not(target_arch = "wasm32"))]
                    ui.menu_button(ic(glyph::TV, crate::t!(MenuWindowSize)), |ui| {
                        for (label, scale) in [
                            ("1x (100%)", 1u32),
                            ("2x (200%)", 2),
                            ("3x (300%)", 3),
                            ("4x (400%)", 4),
                        ] {
                            if ui.button(ic(glyph::TV, label)).clicked() {
                                out.action = Some(MenuAction::SetWindowScale(scale));
                                ui.close();
                            }
                        }
                    });
                    if ui
                        .checkbox(
                            &mut config.ui.show_fps,
                            ic(glyph::GAUGE, crate::t!(ShellShowFps)),
                        )
                        .changed()
                    {
                        save_config(config);
                    }
                    // v1.7.0 "Forge" Workstream H4 — lag-frame counter toggle.
                    if ui
                        .checkbox(
                            &mut config.ui.show_lag_frames,
                            ic(glyph::GAUGE, crate::t!(ShellShowLagFrames)),
                        )
                        .on_hover_text(crate::t!(ShellShowLagFramesHover))
                        .changed()
                    {
                        save_config(config);
                    }
                    if ui
                        .checkbox(
                            &mut config.ui.pause_on_focus_loss,
                            ic(glyph::PAUSE, crate::t!(ShellPauseUnfocused)),
                        )
                        .changed()
                    {
                        save_config(config);
                    }
                    let mut menu_bar = self.menu_visible;
                    if accel_changed(
                        ui,
                        &mut menu_bar,
                        &ic(glyph::BARS, crate::t!(ShellShowMenuBar)),
                        &keys.toggle_menu_bar,
                    ) {
                        out.action = Some(MenuAction::ToggleMenuBar);
                        ui.close();
                    }
                });

                // ----- Tools -----
                ui.menu_button(ic(glyph::WRENCH, crate::t!(MenuTools)), |ui| {
                    // What is below takes one console.
                    let rom = rom && !frame.cabinet;
                    // v2.3.6 menu reorg — Tools had grown to twenty flat entries
                    // spanning cheats, TAS authoring, media capture, multiplayer,
                    // ROM inspection and provenance analysis, which is more than a
                    // menu can be scanned at. The entries below are grouped by the
                    // TASK the user is doing, one submenu per task, with the two
                    // that are neither task-scoped nor frequently used (Netplay,
                    // RetroAchievements — they configure a *session*, not a tool)
                    // kept at the bottom behind a separator. Cheats stays at the
                    // top level because it is by a wide margin the most-opened
                    // panel and burying the common case is how menus get worse.
                    if ui
                        .button(ic(glyph::WAND_MAGIC_SPARKLES, crate::t!(ShellCheatsItem)))
                        .clicked()
                    {
                        out.action = Some(MenuAction::OpenPanel(ToolPanel::Cheats));
                        ui.close();
                    }
                    ui.separator();
                    // ---- Movies & Recording --------------------------------
                    // Everything that captures or replays a session: the TAS
                    // movie transport, the external-format interop, the two
                    // authoring panels, and the A/V + clip exporters.
                    //
                    // BUG-1: direct child (not inside add_enabled_ui — see File).
                    ui.menu_button(ic(glyph::VIDEO, crate::t!(ShellMovies)), |ui| {
                        // (H1) The movie transport is unavailable during a netplay
                        // session (a rollback session cannot also be a TAS movie).
                        // Pre-reorg this gated the whole submenu open/closed; it is
                        // now applied per item, so the entries stay visible-but-
                        // disabled and the user can see WHY nothing is available.
                        let movie_ok = rom && !rom_change_restricted;
                        // Record toggles record on/off; it must be locked
                        // while a movie is PLAYING (can't record over a
                        // playback). The toggle-off case (already recording)
                        // stays enabled so the user can stop.
                        let rec_label = if frame.movie_recording {
                            ic(glyph::STOP, crate::t!(ShellStopRecording))
                        } else {
                            ic(glyph::VIDEO, crate::t!(ShellRecord))
                        };
                        let rec_enabled =
                            movie_ok && (frame.movie_recording || !frame.movie_playing);
                        if accel_enabled(ui, rec_enabled, &rec_label, &keys.movie_record).clicked()
                        {
                            out.action = Some(MenuAction::MovieRecordToggle);
                            ui.close();
                        }
                        // Play toggles playback; locked while RECORDING. The
                        // toggle-off (already playing) stays enabled to stop.
                        let play_label = if frame.movie_playing {
                            ic(glyph::STOP, crate::t!(ShellStopPlayback))
                        } else {
                            ic(glyph::PLAY, crate::t!(ShellPlay))
                        };
                        let play_enabled =
                            movie_ok && (frame.movie_playing || !frame.movie_recording);
                        if accel_enabled(ui, play_enabled, &play_label, &keys.movie_play).clicked()
                        {
                            out.action = Some(MenuAction::MoviePlayToggle);
                            ui.close();
                        }
                        // Branch forks the CURRENT playback into a new
                        // recording — only meaningful while playing back.
                        if accel_enabled(
                            ui,
                            movie_ok && frame.movie_playing,
                            &ic(glyph::VIDEO, crate::t!(ShellBranch)),
                            &keys.movie_branch,
                        )
                        .clicked()
                        {
                            out.action = Some(MenuAction::MovieBranch);
                            ui.close();
                        }
                        // Gated with the block it introduces: the interop items
                        // below compile out on wasm, and an ungated separator
                        // here would then sit directly against the one after
                        // them — two rules with nothing between. Same treatment
                        // as the session-services separator lower down.
                        // (PR #385 review.)
                        #[cfg(not(target_arch = "wasm32"))]
                        ui.separator();
                        // v1.6.0 B1 — external TAS movie interop (FCEUX
                        // `.fm2` / BizHawk `.bk2`). Import begins playback
                        // (locked while recording, like Play); Export writes
                        // the current recording / loaded movie (enabled when
                        // a movie exists to export).
                        #[cfg(not(target_arch = "wasm32"))]
                        {
                            let import_enabled = movie_ok && !frame.movie_recording;
                            if ui
                                .add_enabled(
                                    import_enabled,
                                    egui::Button::new(ic(
                                        glyph::FOLDER_OPEN,
                                        crate::t!(ShellImportMovie),
                                    )),
                                )
                                .clicked()
                            {
                                out.action = Some(MenuAction::MovieImport);
                                ui.close();
                            }
                            let export_enabled =
                                movie_ok && (frame.movie_recording || frame.movie_playing);
                            if ui
                                .add_enabled(
                                    export_enabled,
                                    egui::Button::new(ic(
                                        glyph::FLOPPY_DISK,
                                        crate::t!(ShellExportMovie),
                                    )),
                                )
                                .clicked()
                            {
                                out.action = Some(MenuAction::MovieExport);
                                ui.close();
                            }
                            // v1.7.0 H9 — export TAStudio markers as a
                            // SubRip (.srt) subtitle track.
                            if ui
                                .add_enabled(
                                    movie_ok,
                                    egui::Button::new(ic(
                                        glyph::FLOPPY_DISK,
                                        crate::t!(ShellExportSubtitles),
                                    )),
                                )
                                .clicked()
                            {
                                out.action = Some(MenuAction::MovieExportSubtitles);
                                ui.close();
                            }
                        }
                        ui.separator();
                        // v1.6.0 "Studio" Workstream A2 — TAStudio piano-roll TAS
                        // editor. Needs a loaded ROM (the editor anchors on the
                        // current emulator state as the project's frame 0).
                        if ui
                            .add_enabled(rom, egui::Button::new(ic(glyph::VIDEO, "TAStudio")))
                            .clicked()
                        {
                            out.action = Some(MenuAction::OpenPanel(ToolPanel::TasStudio));
                            ui.close();
                        }
                        // v1.5.0 "Lens" Workstream C2 — Replay / TAS window (device
                        // topology + timebase + branch/seek UX over the .rnm machinery).
                        if ui
                            .button(ic(glyph::VIDEO, crate::t!(ShellReplayTas)))
                            .clicked()
                        {
                            out.action = Some(MenuAction::OpenPanel(ToolPanel::Replay));
                            ui.close();
                        }
                        ui.separator();
                        // v1.6.0 "Studio" Workstream G — A/V recording (native +
                        // `av-record`-gated). Start opens a save dialog + arms an
                        // ffmpeg-piped recorder; a second click stops + finalizes.
                        // Needs a loaded ROM to record anything; the stop case stays
                        // enabled while armed so the user can finish.
                        #[cfg(all(not(target_arch = "wasm32"), feature = "av-record"))]
                        {
                            let av_label = if frame.av_recording {
                                ic(glyph::STOP, crate::t!(ShellStopAv))
                            } else {
                                ic(glyph::VIDEO, crate::t!(ShellRecordAv))
                            };
                            let av_enabled = frame.av_recording || rom;
                            if ui
                                .add_enabled(av_enabled, egui::Button::new(av_label))
                                .clicked()
                            {
                                out.action = Some(MenuAction::AvRecordToggle);
                                ui.close();
                            }
                        }
                        // v1.7.0 "Forge" Workstream D1 — export the last 30 s of the
                        // live session timeline (the HistoryViewer over the rewind
                        // ring) as a replayable `.rnm` clip. Needs a loaded ROM.
                        if ui
                            .add_enabled(
                                rom,
                                egui::Button::new(ic(
                                    glyph::FLOPPY_DISK,
                                    crate::t!(ShellExportLast30),
                                )),
                            )
                            .clicked()
                        {
                            out.action = Some(MenuAction::HistoryExportClip { seconds: 30.0 });
                            ui.close();
                        }
                    });
                    // v3.8.0 (`T-GHOST-RACE`) — ghost racing.
                    #[cfg(not(target_arch = "wasm32"))]
                    ui.add_enabled_ui(rom, |ui| {
                        use crate::debugger::find_view::{
                            FindRequest as Find, MarkRequest as Mark,
                        };
                        use crate::debugger::race_panel::RaceRequest as Race;
                        ui.menu_button(ic(glyph::VIDEO, "Ghost Race"), |ui| {
                            for (label, request) in [
                                ("Record a Run", Race::Record),
                                ("Race Personal Best", Race::RaceBest),
                                ("Race a Movie File...", Race::RaceFile),
                                ("Restart Race", Race::Restart),
                                ("Turn Ghost Off", Race::GhostOff),
                                ("Find my character", Race::Find(Find::Start)),
                                (crate::t!(MarkStart), Race::Find(Find::Mark(Mark::Start))),
                                ("That's not me", Race::Find(Find::NotMe)),
                                ("End Run", Race::End),
                                ("Ghost Race Window", Race::Open),
                            ] {
                                if ui.button(label).clicked() {
                                    out.action = Some(MenuAction::Race(request));
                                    ui.close();
                                }
                            }
                        });
                    });
                    // ---- Audio ---------------------------------------------
                    ui.menu_button(ic(glyph::HEADPHONES, crate::t!(SettingsTabAudio)), |ui| {
                        // v1.3.0 menu reorg — NSF/NSFe music player (moved here from
                        // the Debug menu; it is a playback tool, not a chip inspector).
                        if ui
                            .button(ic(glyph::HEADPHONES, crate::t!(ShellNsfPlayer)))
                            .clicked()
                        {
                            out.action = Some(MenuAction::OpenChipPanel(ChipPanel::Nsf));
                            ui.close();
                        }
                        // v2.1.6 "Expansion Audio" B7 — the Audio Mixer: per-source
                        // balance sliders + per-channel scopes / VU (base 2A03 + the
                        // on-cart expansion channel). A frontend mix overlay; the
                        // deterministic core output is unchanged.
                        if ui
                            .button(ic(glyph::SLIDERS, crate::t!(ShellAudioMixer)))
                            .clicked()
                        {
                            out.action = Some(MenuAction::OpenPanel(ToolPanel::AudioMixer));
                            ui.close();
                        }
                    });
                    // ---- Input ---------------------------------------------
                    ui.menu_button(ic(glyph::GAMEPAD, crate::t!(SettingsTabInput)), |ui| {
                        // v1.7.0 "Forge" beta.5 (#51) — one consolidated "Input
                        // Display" panel: standard pads + every expansion peripheral
                        // (Zapper / Vaus / SNES mouse / Power Pad / keyboard / Hyper
                        // Shot / Four Score), real-time button/axis state.
                        if ui
                            .button(ic(glyph::GAMEPAD, crate::t!(ShellInputDisplay)))
                            .clicked()
                        {
                            out.action = Some(MenuAction::OpenPanel(ToolPanel::InputDisplay));
                            ui.close();
                        }
                        // v1.8.9 "Backlog" — the desktop on-screen virtual pad: a
                        // clickable egui controller that feeds player 1. Native-only
                        // (the browser build has the touch overlay).
                        #[cfg(not(target_arch = "wasm32"))]
                        if ui
                            .button(ic(glyph::GAMEPAD, crate::t!(ShellVirtualPad)))
                            .clicked()
                        {
                            out.action = Some(MenuAction::ToggleVirtualPad);
                            ui.close();
                        }
                    });
                    // ---- Game Data -----------------------------------------
                    // What this cartridge IS, as opposed to what it is doing:
                    // both entries describe the loaded ROM and both need one.
                    ui.menu_button(ic(glyph::DATABASE, crate::t!(ShellGameData)), |ui| {
                        // (H1) v2.2.0 "Capstone" — the read-only ROM Info browser
                        // needs a loaded ROM to describe.
                        if ui
                            .add_enabled(
                                rom,
                                egui::Button::new(ic(glyph::CIRCLE_INFO, crate::t!(RomInfoTitle))),
                            )
                            .clicked()
                        {
                            out.action = Some(MenuAction::OpenPanel(ToolPanel::RomInfo));
                            ui.close();
                        }
                        // (H1) The ROM Database editor needs a loaded ROM to edit.
                        if ui
                            .add_enabled(
                                rom,
                                egui::Button::new(ic(glyph::DATABASE, crate::t!(ShellRomDatabase))),
                            )
                            .clicked()
                        {
                            out.action = Some(MenuAction::OpenPanel(ToolPanel::GameDb));
                            ui.close();
                        }
                    });
                    // ---- Analysis ------------------------------------------
                    // The three tools that answer a question ABOUT the running
                    // game rather than changing it: what its input lag is, why a
                    // pixel looks the way it does, and what input sequence reaches
                    // a goal. All three are output-only.
                    ui.menu_button(
                        ic(glyph::MAGNIFYING_GLASS_PLUS, crate::t!(ShellAnalysis)),
                        |ui| {
                            // v2.3.6 — the Latency Oracle. Grouped with the other
                            // measurement tools rather than under Settings because it is
                            // a measurement you RUN, not a preference you set; it
                            // recommends a run-ahead depth and never applies one itself.
                            if ui
                                .add_enabled(
                                    rom,
                                    egui::Button::new(ic(
                                        glyph::GAUGE,
                                        crate::t!(ShellLatencyOracle),
                                    )),
                                )
                                .clicked()
                            {
                                out.action = Some(MenuAction::OpenPanel(ToolPanel::LatencyOracle));
                                ui.close();
                            }
                            // (H1) v2.3.2 "Lucid" — the pixel provenance inspector: the
                            // causal chain from a screen pixel back to the tile, the
                            // palette entry, and the instruction that wrote them. Needs a
                            // loaded ROM to have any pixels to explain. NOT gated on the
                            // frontend's `debug-hooks` alias: the frontend always pulls
                            // `rustynes-core` with `debug-hooks` on (see its Cargo.toml),
                            // so gating on the alias — which is off by default — would
                            // ship the panel permanently unreachable.
                            if ui
                                .add_enabled(
                                    rom,
                                    egui::Button::new(ic(
                                        glyph::MAGNIFYING_GLASS_PLUS,
                                        crate::t!(ShellPixelProvenance),
                                    )),
                                )
                                .clicked()
                            {
                                out.action =
                                    Some(MenuAction::OpenPanel(ToolPanel::PixelProvenance));
                                ui.close();
                            }
                            // v2.3.7 "Overtone" — the audio counterpart: why does
                            // this moment sound like that. Sits beside Pixel
                            // Provenance because they answer the same question about
                            // the two halves of the output.
                            if ui
                                .add_enabled(
                                    rom,
                                    egui::Button::new(ic(
                                        glyph::VOLUME_HIGH,
                                        crate::t!(ShellAudioProvenance),
                                    )),
                                )
                                .clicked()
                            {
                                out.action =
                                    Some(MenuAction::OpenPanel(ToolPanel::AudioProvenance));
                                ui.close();
                            }
                            // v2.3.6 workstream C — the RAM Atlas: classify every
                            // byte of work RAM by behaviour, then verify a candidate
                            // by perturbing it. Sits with the other output-only
                            // analysis tools; needs a loaded ROM to have any memory
                            // to describe.
                            if ui
                                .add_enabled(
                                    rom,
                                    egui::Button::new(ic(glyph::MEMORY, crate::t!(ShellRamAtlas))),
                                )
                                .clicked()
                            {
                                out.action = Some(MenuAction::OpenPanel(ToolPanel::RamAtlas));
                                ui.close();
                            }
                            // v2.3.8 "Parallax" — the Divergence Lens: replay this
                            // moment twice, with and without one work-RAM byte set,
                            // and localise the difference to pixels or a CPU cycle.
                            // Sits next to the RAM Atlas because it answers the
                            // follow-up question the Atlas raises: the Atlas says an
                            // address is live, this says what it changes.
                            #[cfg(feature = "debug-hooks")]
                            if ui
                                .add_enabled(
                                    rom,
                                    egui::Button::new(ic(
                                        glyph::MEMORY,
                                        crate::t!(ShellDivergenceLens),
                                    )),
                                )
                                .clicked()
                            {
                                out.action = Some(MenuAction::OpenPanel(ToolPanel::DivergenceLens));
                                ui.close();
                            }
                            // v1.8.9 "Backlog" — BasicBot input-search control panel.
                            if ui
                                .button(ic(glyph::WAND_MAGIC_SPARKLES, "BasicBot"))
                                .clicked()
                            {
                                out.action = Some(MenuAction::OpenPanel(ToolPanel::BasicBot));
                                ui.close();
                            }
                        },
                    );
                    // v1.3.0 menu reorg — HD-pack loader (v1.2.0 C3), folded in
                    // from the former standalone "Mod" menu as a Tools submenu;
                    // native + `hd-pack`-feature-gated. (H1) Load/unload needs a
                    // loaded ROM (the pack is keyed on the ROM hash) and is locked
                    // while a netplay/replay session owns presentation.
                    //
                    // Deliberately NOT wrapped in a further "Enhancements" level:
                    // it is the only member that category would have, so the extra
                    // hop would buy indirection and no grouping.
                    #[cfg(all(feature = "hd-pack", not(target_arch = "wasm32")))]
                    ui.menu_button(ic(glyph::PUZZLE_PIECE, "HD Pack"), |ui| {
                        let mod_enabled = rom && !rom_change_restricted && !replay_locked;
                        if ui
                            .add_enabled(
                                mod_enabled,
                                egui::Button::new(ic(
                                    glyph::FOLDER_OPEN,
                                    crate::t!(ShellLoadHdPack),
                                )),
                            )
                            .clicked()
                        {
                            out.action = Some(MenuAction::LoadHdPack);
                            ui.close();
                        }
                        if ui
                            .add_enabled(
                                mod_enabled,
                                egui::Button::new(ic(glyph::XMARK, crate::t!(ShellUnloadHdPack))),
                            )
                            .clicked()
                        {
                            out.action = Some(MenuAction::UnloadHdPack);
                            ui.close();
                        }
                        ui.separator();
                        // v1.5.0 "Lens" Workstream A4 — per-pixel composition trace.
                        if ui
                            .button(ic(
                                glyph::MAGNIFYING_GLASS_PLUS,
                                crate::t!(ShellPixelInspector),
                            ))
                            .clicked()
                        {
                            out.action = Some(MenuAction::OpenPanel(ToolPanel::HdPixelInspector));
                            ui.close();
                        }
                        ui.separator();
                        // v1.7.0 "Forge" G5 — the HD-Pack BUILDER (author a pack
                        // from live play). Output-only; recording needs a loaded
                        // ROM and an unrestricted (non-replay/netplay) session.
                        if frame.hd_pack_building {
                            if ui
                                .button(ic(glyph::FLOPPY_DISK, crate::t!(ShellStopSaveHdPack)))
                                .clicked()
                            {
                                out.action = Some(MenuAction::HdPackBuilderStop);
                                ui.close();
                            }
                        } else if ui
                            .add_enabled(
                                rom && !rom_change_restricted && !replay_locked,
                                egui::Button::new(ic(glyph::IMAGE, crate::t!(ShellBuildHdPack))),
                            )
                            .clicked()
                        {
                            out.action = Some(MenuAction::HdPackBuilderStart);
                            ui.close();
                        }
                    });
                    // ---- Session services ----------------------------------
                    // Netplay and RetroAchievements are not tools you point at
                    // the game; they change what the SESSION is (a lockstep
                    // rollback match, an authenticated hardcore run). They stay
                    // at the top level, below a separator, so they read as
                    // session-scoped rather than as two more inspectors.
                    //
                    // Gated with the items it introduces: both are native-only, so
                    // on wasm this would otherwise render as a trailing separator
                    // with nothing beneath it.
                    #[cfg(not(target_arch = "wasm32"))]
                    ui.separator();
                    // (H1) Opening the Netplay panel is locked while a replay
                    // (TAS movie) owns the session. Mirrors the `GeraNES`
                    // reference emulator's Netplay gating (no replay-interaction
                    // lockout active). (Restored 2026-12-19 (v3.8.0): until v2.3.0 "Mirrors GeraNES
                    // Netplay gating (`!replayInteractionLocked`).")
                    #[cfg(not(target_arch = "wasm32"))]
                    if ui
                        .add_enabled(
                            !replay_locked,
                            egui::Button::new(ic(glyph::WIFI, crate::t!(ShellNetplayItem))),
                        )
                        .clicked()
                    {
                        out.action = Some(MenuAction::OpenPanel(ToolPanel::Netplay));
                        ui.close();
                    }
                    // wasm32 had NO Netplay entry at all, which is why the
                    // browser lobby used to force itself open on every ROM load
                    // -- the menu could not reach it. Same group and same
                    // `WIFI` glyph as the native item; the label names the
                    // window it opens ("Netplay (browser)"), because a browser
                    // cannot open a UDP socket and the two are different
                    // transports rather than one feature built twice.
                    //
                    // Enabled only once a ROM is loaded: the WebRTC handshake
                    // keys on the ROM hash, so the lobby has nothing to offer
                    // before then. That is the honest form of the reason the
                    // old force-open cited for opening it at ROM load.
                    #[cfg(target_arch = "wasm32")]
                    if ui
                        .add_enabled(
                            rom_interactive,
                            egui::Button::new(ic(glyph::WIFI, crate::t!(ShellNetplayBrowserItem))),
                        )
                        .clicked()
                    {
                        out.action = Some(MenuAction::OpenPanel(ToolPanel::Netplay));
                        ui.close();
                    }
                    #[cfg(all(not(target_arch = "wasm32"), feature = "retroachievements"))]
                    if ui
                        .button(ic(glyph::TROPHY, "RetroAchievements..."))
                        .clicked()
                    {
                        out.action = Some(MenuAction::OpenPanel(ToolPanel::Cheevos));
                        ui.close();
                    }
                });

                // ----- Debug -----
                ui.menu_button(ic(glyph::BUG, crate::t!(MenuDebug)), |ui| {
                    // v1.7.1 — the vestigial "Show Debugger" checkbox was removed:
                    // after v1.7.0 "Forge" beta.5 (#55) retired the debugger
                    // toolbar/overlay, every panel below opens its own window
                    // directly (each `OpenChipPanel` / `OpenPanel` action forces
                    // the overlay visible), so toggling the bare visibility flag
                    // with no panel open did nothing. The backtick (`` ` ``) key
                    // now toggles the status-bar RA read-out, not the debugger.
                    //
                    // v1.3.0 menu reorg — the Performance Monitor is a debug
                    // tool, grouped here (moved from Tools).
                    if ui.button(ic(glyph::GAUGE, "Performance Monitor")).clicked() {
                        out.action = Some(MenuAction::OpenPanel(ToolPanel::Perf));
                        ui.close();
                    }
                    ui.separator();
                    // v2.3.6 menu reorg — the eleven inspectors below used to be
                    // one flat run, which put "CPU" and "Lua Script" at the same
                    // level and made the list scan as an undifferentiated column.
                    // They split cleanly along what you are inspecting: the chips'
                    // register state, the address space, or the flow of execution.
                    // The loop shape is kept per group so adding an inspector
                    // stays a one-line table edit.
                    //
                    // (NSF Player moved to the Tools menu in v1.3.0 — it is a
                    // playback tool, not a chip inspector.)
                    let mut chip_group =
                        |ui: &mut egui::Ui,
                         icon: char,
                         label: &'static str,
                         items: &[(char, &'static str, ChipPanel)]| {
                            ui.menu_button(ic(icon, label), |ui| {
                                for &(icon, label, panel) in items {
                                    if ui.button(ic(icon, label)).clicked() {
                                        out.action = Some(MenuAction::OpenChipPanel(panel));
                                        ui.close();
                                    }
                                }
                            });
                        };
                    // Per-chip register / internal state.
                    chip_group(
                        ui,
                        glyph::MICROCHIP,
                        "Chip State",
                        &[
                            (glyph::MICROCHIP, "CPU", ChipPanel::Cpu),
                            (glyph::MICROCHIP, "PPU", ChipPanel::Ppu),
                            (glyph::VOLUME_HIGH, "APU", ChipPanel::Apu),
                            (glyph::MEMORY, "OAM", ChipPanel::Oam),
                            (glyph::PUZZLE_PIECE, "Mapper", ChipPanel::Mapper),
                        ],
                    );
                    // The address space itself — one live view, one differ.
                    chip_group(
                        ui,
                        glyph::MEMORY,
                        "Memory",
                        &[
                            (glyph::MEMORY, "Memory", ChipPanel::Memory),
                            (glyph::MEMORY, "Memory Compare", ChipPanel::MemoryCompare),
                        ],
                    );
                    // Everything that observes or interrupts the flow of execution.
                    chip_group(
                        ui,
                        glyph::CLIPBOARD,
                        "Execution",
                        &[
                            (glyph::CLIPBOARD, "Trace Logger", ChipPanel::Trace),
                            (glyph::CLIPBOARD, "Watch / Breakpoints", ChipPanel::Watch),
                            (glyph::CLIPBOARD, "Event Viewer", ChipPanel::Events),
                            (glyph::CODE, "Lua Script", ChipPanel::Script),
                        ],
                    );
                    // v1.7.0 "Forge" Workstream A2 — Cartridge Info / header
                    // editor. Native-only (it inspects + edits a ROM file on
                    // disk). Left at the top level: it edits a file on disk rather
                    // than inspecting running state, so it belongs to neither group.
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        ui.separator();
                        if ui
                            .button(ic(glyph::FILE, crate::t!(ShellHeaderEditorItem)))
                            .clicked()
                        {
                            out.action = Some(MenuAction::OpenChipPanel(ChipPanel::HeaderEditor));
                            ui.close();
                        }
                        // v1.4.0 Workstream D (D1) — symbol/label files annotate the
                        // disassembler + breakpoint + trace views. Native-only (it
                        // reads a picked file). Grouped because the pair is one
                        // load/clear lifecycle, not two independent commands.
                        ui.menu_button(ic(glyph::FILE, "Symbols"), |ui| {
                            if ui
                                .button(ic(glyph::FILE, "Load Symbols (.sym/.mlb/.nl)..."))
                                .clicked()
                            {
                                out.action = Some(MenuAction::LoadSymbols);
                                ui.close();
                            }
                            if ui.button(ic(glyph::XMARK, "Clear Symbols")).clicked() {
                                out.action = Some(MenuAction::ClearSymbols);
                                ui.close();
                            }
                        });
                    }
                });

                // ----- Help -----
                ui.menu_button(ic(glyph::CIRCLE_QUESTION, crate::t!(MenuHelp)), |ui| {
                    // v1.5.0 "Lens" Workstream I10 — the in-app Documentation
                    // browser (reuses the `rustynes help` topic registry so the
                    // CLI + GUI share one source). Native-only content; the menu
                    // item is gated out on wasm (no topic registry there).
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        if ui
                            .button(ic(glyph::BOOK_OPEN, crate::t!(ShellDocumentation)))
                            .on_hover_text(crate::t!(ShellDocumentationHover))
                            .clicked()
                        {
                            out.action = Some(MenuAction::OpenDocumentation);
                            ui.close();
                        }
                        ui.separator();
                    }
                    if ui
                        .button(ic(glyph::KEYBOARD, crate::t!(ShellKeyboardShortcuts)))
                        .clicked()
                    {
                        self.show_shortcuts = true;
                        ui.close();
                    }
                    ui.separator();
                    if ui
                        .button(ic(glyph::CIRCLE_INFO, crate::t!(ShellAbout)))
                        .clicked()
                    {
                        self.show_about = true;
                        ui.close();
                    }
                });
            });
        });
    }

    /// Render the bottom status bar.
    #[allow(clippy::too_many_lines)] // sequential per-segment status-bar layout
    fn status_bar(&self, root_ui: &mut egui::Ui, frame: &ShellFrame<'_>, config: &Config) {
        let style = root_ui.ctx().global_style();
        egui::Panel::bottom("shell_status_bar")
            .frame(egui::Frame::side_top_panel(&style).inner_margin(egui::Margin::symmetric(8, 4)))
            .show(root_ui, |ui| {
                ui.horizontal(|ui| {
                    if frame.rom_loaded {
                        ui.label(format!("ROM: {}", frame.rom_label));
                        // First, because the bar cuts off what does not fit, and
                        // lasting: progress is lost for as long as it is true. Not
                        // during netplay, which loading the game again would end.
                        if frame.saving_is_off && !frame.netplay_active {
                            ui.separator();
                            ui.colored_label(
                                egui::Color32::from_rgb(240, 200, 100),
                                crate::t!(ShellSavingOff),
                            );
                        }
                        // v1.0.0 polish — richer status: region, mapper, run-ahead.
                        if !frame.region_label.is_empty() {
                            ui.separator();
                            ui.label(frame.region_label);
                        }
                        if !frame.mapper_label.is_empty() {
                            ui.separator();
                            ui.label(frame.mapper_label);
                        }
                        if frame.run_ahead > 0 {
                            ui.separator();
                            ui.label(format!("Run-Ahead {}", frame.run_ahead));
                        }
                        // v1.0.0 — show the emulation speed only when off 100%.
                        #[allow(clippy::float_cmp)] // 1.0 is the exact preset.
                        if frame.speed != 1.0 {
                            ui.separator();
                            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                            let pct = (frame.speed * 100.0).round() as u32;
                            ui.colored_label(
                                egui::Color32::from_rgb(240, 200, 100),
                                format!("{pct}%"),
                            );
                        }
                        ui.separator();
                        if self.paused {
                            ui.colored_label(egui::Color32::YELLOW, crate::t!(StatusPaused));
                        } else if frame.netplay_active {
                            ui.colored_label(
                                egui::Color32::from_rgb(80, 180, 240),
                                crate::t!(StatusNetplay),
                            );
                        } else {
                            ui.colored_label(
                                egui::Color32::from_rgb(100, 200, 100),
                                crate::t!(StatusRunning),
                            );
                        }
                        // v1.7.0 "Forge" beta.5 (#55) — the rich netplay read-out
                        // (ping / frame / rollback / stall) relocated from the
                        // retired `` ` `` toolbar HUD, shown only while a session
                        // is active or connecting.
                        if let Some(net) = frame.netplay_detail.as_deref() {
                            ui.separator();
                            ui.colored_label(egui::Color32::from_rgb(80, 180, 240), net)
                                .on_hover_text(crate::t!(ShellNetplayStatusHover));
                        }
                        // v1.7.0 "Forge" beta.5 (#52) — surface the new recording
                        // states in the status bar: a TAS movie record/playback
                        // marker, an A/V capture marker, and the HD-Pack Builder
                        // marker. All red/amber so an active capture is obvious.
                        if frame.movie_recording {
                            ui.separator();
                            ui.colored_label(
                                egui::Color32::from_rgb(224, 64, 64),
                                crate::t!(ShellRecMovie),
                            );
                        } else if frame.movie_playing {
                            ui.separator();
                            ui.colored_label(
                                egui::Color32::from_rgb(64, 192, 64),
                                crate::t!(ShellPlayMovie),
                            );
                        }
                        if frame.av_recording {
                            ui.separator();
                            ui.colored_label(
                                egui::Color32::from_rgb(224, 64, 64),
                                crate::t!(ShellRecAv),
                            );
                        }
                        if frame.hd_pack_building {
                            ui.separator();
                            ui.colored_label(
                                egui::Color32::from_rgb(240, 200, 100),
                                crate::t!(ShellHdPackRec),
                            );
                        }
                        // v1.5.0 "Lens" Workstream I7 — the RetroAchievements
                        // readout relocated from the retired `` ` `` overlay HUD,
                        // placed between the emulator-state label and the FPS
                        // counter. A gold tint when hardcore is engaged (it ends
                        // with "HARDCORE"); the trophy colour otherwise.
                        if let Some(ra) = frame.ra_status.as_deref() {
                            ui.separator();
                            let color = if ra.ends_with("HARDCORE") {
                                egui::Color32::from_rgb(240, 200, 100)
                            } else {
                                egui::Color32::from_rgb(180, 160, 220)
                            };
                            ui.colored_label(color, ra)
                                .on_hover_text(crate::t!(ShellRaHover));
                        }
                    } else {
                        ui.label(crate::t!(StatusNoRom));
                        ui.separator();
                        ui.colored_label(egui::Color32::GRAY, crate::t!(StatusIdle));
                    }

                    if let Some(msg) = &self.status_message {
                        ui.separator();
                        let alpha = msg.alpha();
                        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                        let color = egui::Color32::from_rgba_unmultiplied(
                            msg.color.r(),
                            msg.color.g(),
                            msg.color.b(),
                            (alpha * 255.0) as u8,
                        );
                        ui.colored_label(color, &msg.text);
                    }

                    if config.ui.show_fps {
                        // v1.0.0 (BUG-8) — `current_fps()` returns the last
                        // rolling mean (e.g. 60.0) even while paused; show 0.0
                        // so the readout reflects that emulation has stopped.
                        let fps = if self.paused { 0.0 } else { frame.fps };
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(format!("FPS: {fps:.1}"));
                        });
                    }
                    // v1.7.0 "Forge" Workstream H4 — the lag-frame counter, shown
                    // next to FPS when enabled + a ROM is loaded. A TAS/debug
                    // diagnostic; pure observation of the core's input-poll
                    // telemetry, so it never affects emulation.
                    if config.ui.show_lag_frames
                        && let Some(lag) = frame.lag_frames
                    {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(crate::tf!(ShellLagCount, lag))
                                .on_hover_text(crate::t!(ShellLagHover));
                        });
                    }
                });
            });
    }

    /// Write a setting whose change is not saved yet: a drag that has not ended.
    pub fn save_unsaved_settings(&mut self, config: &Config) {
        if std::mem::take(&mut self.settings_unsaved) {
            save_config(config);
        }
    }

    /// Render the tabbed settings window.
    #[allow(clippy::too_many_lines)] // the Video tab inlines the display + accessibility chrome.
    fn settings_window(
        &mut self,
        ctx: &egui::Context,
        config: &mut Config,
        settings_body: &mut impl FnMut(&mut egui::Ui, &mut Config, SettingsTab),
        input_body: &mut impl FnMut(&mut egui::Ui, &mut Config),
    ) {
        if !self.show_settings_window {
            // Closed in the middle of a drag.
            self.save_unsaved_settings(config);
            return;
        }
        let mut open = self.show_settings_window;
        let tab = &mut self.settings_tab;
        // v1.3.0 — auto-save every Settings change: snapshot the config before
        // the window renders and persist if ANY control mutated it this frame.
        // This guarantees persistence for every setting in every tab even where
        // an individual control only flags a live-apply (`state.apply.*`) without
        // its own `save_config` call. (`Config: Clone + PartialEq`.)
        let config_before = config.clone();
        egui::Window::new(crate::t!(SettingsTitle))
            .open(&mut open)
            .resizable(true)
            .default_width(460.0)
            .min_width(400.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(tab, SettingsTab::Video, crate::t!(SettingsTabVideo));
                    ui.selectable_value(tab, SettingsTab::Shaders, crate::t!(SettingsTabShaders));
                    ui.selectable_value(tab, SettingsTab::Audio, crate::t!(SettingsTabAudio));
                    ui.selectable_value(tab, SettingsTab::Input, crate::t!(SettingsTabInput));
                    ui.selectable_value(
                        tab,
                        SettingsTab::Emulation,
                        crate::t!(SettingsTabEmulation),
                    );
                });
                ui.separator();
                // Above the tab's content and not below it: the scroll area takes all the
                // height there is, so a line after it ends up past the edge of the page.
                #[cfg(target_arch = "wasm32")]
                {
                    ui.weak(crate::t!(SetWebNoSave));
                    ui.separator();
                }
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| match *tab {
                        SettingsTab::Video => {
                            // Display chrome (theme / aspect / fps) is shell-only,
                            // so it lives here; the rest of the Video tab is the
                            // settings panel's `video_section`.
                            ui.heading(crate::t!(SettingsHeadingDisplay));
                            ui.horizontal(|ui| {
                                ui.label(crate::t!(SettingsTheme));
                                let before = config.ui.theme;
                                egui::ComboBox::from_id_salt("shell-theme")
                                    .selected_text(config.ui.theme.display_name())
                                    .show_ui(ui, |ui| {
                                        for theme in AppTheme::all() {
                                            ui.selectable_value(
                                                &mut config.ui.theme,
                                                theme,
                                                theme.display_name(),
                                            );
                                        }
                                    })
                                    .response
                                    .on_hover_text(crate::t!(ShellThemeHover));
                                if before != config.ui.theme {
                                    save_config(config);
                                }
                            });
                            // v1.7.0 "Forge" Workstream H5 — language picker.
                            // Persisted to `[ui] locale`; the render loop pushes
                            // it to the i18n global each frame, so the change
                            // re-renders the whole shell on the next frame.
                            ui.horizontal(|ui| {
                                ui.label(crate::t!(SettingsLanguage));
                                let before = config.ui.locale;
                                egui::ComboBox::from_id_salt("shell-language")
                                    .selected_text(config.ui.locale.display_name())
                                    .show_ui(ui, |ui| {
                                        for locale in crate::i18n::Locale::all() {
                                            ui.selectable_value(
                                                &mut config.ui.locale,
                                                locale,
                                                locale.display_name(),
                                            );
                                        }
                                    })
                                    .response
                                    .on_hover_text(crate::t!(ShellLanguageHover));
                                if before != config.ui.locale {
                                    crate::i18n::set_locale(config.ui.locale);
                                    save_config(config);
                                }
                            });
                            if ui
                                .checkbox(
                                    &mut config.ui.pixel_aspect_correction,
                                    crate::t!(ShellPixelAspectRatio),
                                )
                                .changed()
                            {
                                save_config(config);
                            }
                            if ui
                                .checkbox(&mut config.ui.show_fps, crate::t!(ShellShowFpsStatus))
                                .changed()
                            {
                                save_config(config);
                            }
                            // v1.7.0 "Forge" Workstream H4 — lag-frame counter.
                            if ui
                                .checkbox(
                                    &mut config.ui.show_lag_frames,
                                    crate::t!(ShellShowLagStatus),
                                )
                                .changed()
                            {
                                save_config(config);
                            }
                            ui.separator();

                            // v1.5.0 accessibility — UI zoom. Scales the whole
                            // egui shell (fonts/menus/panels) via the context
                            // zoom factor; the emulated NES image is a raw blit
                            // and is unaffected. Applied live each frame by the
                            // render loop reading `config.ui.zoom_factor`.
                            ui.heading(crate::t!(SettingsHeadingAccessibility));
                            ui.horizontal(|ui| {
                                ui.label(crate::t!(ShellUiScale));
                                let mut pct = (config.ui.clamped_zoom_factor() * 100.0).round();
                                let resp = ui.add(
                                    egui::Slider::new(
                                        &mut pct,
                                        (UiConfig::ZOOM_MIN * 100.0)..=(UiConfig::ZOOM_MAX * 100.0),
                                    )
                                    .suffix("%")
                                    .step_by(5.0),
                                );
                                if resp.changed() {
                                    config.ui.zoom_factor =
                                        (pct / 100.0).clamp(UiConfig::ZOOM_MIN, UiConfig::ZOOM_MAX);
                                }
                                // Update the zoom live each frame, but only persist
                                // when the drag stops so a slider drag doesn't thrash
                                // the disk (mirrors the EQ/replay-panel idiom).
                                if resp.drag_stopped() || (resp.changed() && !resp.dragged()) {
                                    save_config(config);
                                }
                                if ui
                                    .button(crate::t!(ButtonReset))
                                    .on_hover_text(crate::t!(ShellResetUiScaleHover))
                                    .clicked()
                                {
                                    config.ui.zoom_factor = 1.0;
                                    save_config(config);
                                }
                            });
                            ui.label(
                                egui::RichText::new(crate::t!(ShellUiScaleNote))
                                    .small()
                                    .weak(),
                            );
                            ui.separator();
                            settings_body(ui, config, SettingsTab::Video);
                        }
                        // v1.0.0 settings split — each tab renders ONLY its own
                        // section (the prior catch-all rendered the whole body on
                        // every tab, duplicating every control).
                        SettingsTab::Shaders => settings_body(ui, config, SettingsTab::Shaders),
                        SettingsTab::Audio => settings_body(ui, config, SettingsTab::Audio),
                        SettingsTab::Emulation => settings_body(ui, config, SettingsTab::Emulation),
                        SettingsTab::Input => input_body(ui, config),
                    });
            });
        // v1.3.0 auto-save — persist once if any tab mutated the config. The
        // per-control `save_config` calls in the panel sections remain (harmless
        // double-save) but this is the backstop that makes EVERY setting sticky.
        // Skip while a pointer button is held so an in-progress slider drag
        // doesn't write the config to disk every frame. The change is remembered
        // until the button is up (v3.8.2: `config_before` holds it from the next
        // frame on, so a control without a save of its own was never written).
        self.settings_unsaved |= config.differs(&config_before);
        if !ctx.input(|i| i.pointer.any_down()) {
            self.save_unsaved_settings(config);
        }
        // v1.5.0 accessibility — Esc dismisses the modal for keyboard-only users.
        esc_closes(ctx, &mut open);
        self.show_settings_window = open;
    }

    /// Render the first-run welcome modal.
    ///
    /// (audit m2) — the modal is dismissible (the window's close `X`, the "Get
    /// Started" button, or clicking away), AND `welcome_shown` is persisted the
    /// FIRST time it is shown (not only on "Get Started") so it never re-nags
    /// even if the user closes it some other way.
    fn welcome_modal(&mut self, ctx: &egui::Context, config: &mut Config) {
        if !self.show_welcome {
            return;
        }
        // Persist on first display so a quit-without-clicking doesn't re-show it.
        if !config.welcome_shown {
            config.welcome_shown = true;
            save_config(config);
        }
        let mut open = true;
        egui::Window::new(crate::t!(ShellWelcomeTitle))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.set_width(420.0);
                ui.add_space(8.0);
                ui.label(crate::t!(ShellWelcomeBlurb));
                ui.add_space(16.0);
                ui.label(egui::RichText::new(crate::t!(ShellQuickStart)).strong());
                ui.add_space(4.0);
                shortcuts_grid(ui, "welcome_shortcuts");
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    if ui.button(crate::t!(ShellGetStarted)).clicked() {
                        self.show_welcome = false;
                    }
                    if ui.button(crate::t!(ShellKeyboardShortcuts)).clicked() {
                        self.show_shortcuts = true;
                    }
                });
            });
        if !open {
            self.show_welcome = false;
        }
    }
}

/// v1.0.0 — render a friendly accelerator hint for a keycode-name binding
/// (`config.input.system.*`), e.g. `"Backquote"` -> `` "`" ``, `"ShiftRight"`
/// -> `"R-Shift"`. Best-effort; unknown names pass through unchanged so a rebind
/// still shows something sensible.
fn accel_hint(key: &str) -> String {
    match key {
        "Backquote" => "`".to_string(),
        "Escape" => "Esc".to_string(),
        "Enter" => "Enter".to_string(),
        "ShiftRight" => "R-Shift".to_string(),
        "ShiftLeft" => "L-Shift".to_string(),
        k if k.starts_with("Key") => k.trim_start_matches("Key").to_string(),
        k if k.starts_with("Digit") => k.trim_start_matches("Digit").to_string(),
        k if k.starts_with("Arrow") => k.trim_start_matches("Arrow").to_string(),
        k => k.to_string(),
    }
}

/// v1.0.0 — a menu button with the accelerator hint right-aligned (tracks the
/// live rebind via `config.input.system.*`). Returns the click response.
fn accel_item(ui: &mut egui::Ui, label: &str, key: &str) -> egui::Response {
    ui.add(egui::Button::new(label).shortcut_text(accel_hint(key)))
}

/// v1.0.0 — [`accel_item`] gated by an `enabled` flag (ROM-dependent items).
fn accel_enabled(ui: &mut egui::Ui, enabled: bool, label: &str, key: &str) -> egui::Response {
    ui.add_enabled(
        enabled,
        egui::Button::new(label).shortcut_text(accel_hint(key)),
    )
}

/// v1.0.0 — a checkbox-style menu item with an accelerator hint. Returns `true`
/// when toggled this frame. The `value` mirror is shown but the caller drives
/// the real toggle through a dispatched action (read-only-mirror pattern).
fn accel_changed(ui: &mut egui::Ui, value: &mut bool, label: &str, key: &str) -> bool {
    let hint = accel_hint(key);
    let resp = ui.add(
        egui::Button::new(label)
            .shortcut_text(hint)
            .selected(*value),
    );
    if resp.clicked() {
        *value = !*value;
        true
    } else {
        false
    }
}

/// v1.5.0 accessibility — keyboard-only modal dismissal.
///
/// egui's `Window::open(&mut bool)` gives a mouse-clickable close `X` but does
/// not close on the `Esc` key, so a keyboard-only user could open Settings /
/// About / Shortcuts and have no key to dismiss them (the app's `Esc`/Quit
/// binding is suppressed while a shell window is open, so it can't quit out
/// either). This consumes a pressed `Esc` and clears `open`, giving every modal
/// a consistent keyboard escape hatch. Returns `true` when it closed the window.
fn esc_closes(ctx: &egui::Context, open: &mut bool) -> bool {
    if *open && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        *open = false;
        true
    } else {
        false
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn leave_window_id() -> egui::Id {
    egui::Id::unique("leave-question")
}

/// v3.8.3 — the question what to do with unsaved work. Escape is "keep playing", which
/// `UiShell::build` takes before any other window can.
#[cfg(not(target_arch = "wasm32"))]
fn leave_window(ctx: &egui::Context, view: &LeaveView) -> Option<LeaveAnswer> {
    let mut answer = None;
    let title = if view.quitting {
        crate::t!(LeaveQuitTitle)
    } else {
        crate::t!(LeaveTitle)
    };
    egui::Window::new(title)
        .id(leave_window_id())
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.set_width(420.0);
            // The answers below stay on the screen, however low the window is.
            let room = (ctx.content_rect().height() - 110.0).max(40.0);
            egui::ScrollArea::vertical()
                .max_height(room)
                .show(ui, |ui| {
                    for row in &view.rows {
                        ui.add_space(6.0);
                        ui.label(row.text());
                        if let Some(label) = row.button()
                            && ui.button(label).clicked()
                        {
                            answer = Some(LeaveAnswer::Save(row.clone()));
                        }
                    }
                });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button(crate::t!(LeaveStay)).clicked() {
                    answer = Some(LeaveAnswer::Stay);
                }
                let go_on = if view.quitting {
                    crate::t!(LeaveQuitAnyway)
                } else {
                    crate::t!(LeaveGoOn)
                };
                // Nothing is lost by an encode, which ends by itself.
                if view.rows.iter().any(|r| *r != LeaveRow::Encoding) && ui.button(go_on).clicked()
                {
                    answer = Some(LeaveAnswer::GoOn);
                }
            });
        });
    answer
}

/// Apply the configured [`AppTheme`] to the egui context.
///
/// Called as the first statement of the shell egui closure each frame (guarded
/// by a change check) so the chrome (and the debugger panels) all render in the
/// chosen theme.
pub fn apply_theme(ctx: &egui::Context, theme: AppTheme) {
    match theme {
        AppTheme::Light => ctx.set_visuals(egui::Visuals::light()),
        AppTheme::Dark => ctx.set_visuals(egui::Visuals::dark()),
        AppTheme::System => {
            // Use the windowing system's reported preference when available;
            // fall back to dark otherwise.
            match ctx.system_theme() {
                Some(egui::Theme::Light) => ctx.set_visuals(egui::Visuals::light()),
                _ => ctx.set_visuals(egui::Visuals::dark()),
            }
        }
        AppTheme::HighContrast => ctx.set_visuals(high_contrast_visuals()),
        AppTheme::Colorblind => ctx.set_visuals(colorblind_visuals()),
    }
}

/// A high-contrast dark [`egui::Visuals`] for low-vision accessibility.
///
/// Starts from the stock dark theme and pushes every foreground/background pair
/// to the extremes: a near-black window/panel background, pure-white body text
/// and a bright cyan selection accent, with thicker, fully-opaque widget
/// strokes so focus and boundaries read clearly. The text-vs-background ratios
/// clear WCAG 2.1 AA (4.5:1) — most clear AAA (7:1) — for normal-size text.
fn high_contrast_visuals() -> egui::Visuals {
    use egui::Color32;
    let mut v = egui::Visuals::dark();
    let black = Color32::from_rgb(8, 8, 8);
    let white = Color32::from_rgb(250, 250, 250);
    // Selection / hyperlink accent: bright cyan reads strongly on near-black
    // and is distinguishable across all common color-vision deficiencies.
    let accent = Color32::from_rgb(0, 224, 255);

    v.dark_mode = true;
    v.override_text_color = Some(white);
    v.panel_fill = black;
    v.window_fill = black;
    v.extreme_bg_color = Color32::BLACK;
    v.faint_bg_color = Color32::from_rgb(28, 28, 28);
    v.window_stroke = egui::Stroke::new(1.5, white);
    v.hyperlink_color = accent;
    v.selection.bg_fill = accent.gamma_multiply(0.55);
    v.selection.stroke = egui::Stroke::new(1.5, accent);

    // Widget states: opaque fills + bold white strokes for visible boundaries.
    let stroke = |w: f32| egui::Stroke::new(w, white);
    v.widgets.noninteractive.bg_fill = black;
    v.widgets.noninteractive.weak_bg_fill = black;
    v.widgets.noninteractive.fg_stroke = stroke(1.0);
    v.widgets.inactive.bg_fill = Color32::from_rgb(40, 40, 40);
    v.widgets.inactive.weak_bg_fill = Color32::from_rgb(40, 40, 40);
    v.widgets.inactive.fg_stroke = stroke(1.5);
    v.widgets.inactive.bg_stroke = stroke(1.0);
    v.widgets.hovered.bg_fill = Color32::from_rgb(70, 70, 70);
    v.widgets.hovered.weak_bg_fill = Color32::from_rgb(70, 70, 70);
    v.widgets.hovered.fg_stroke = stroke(2.0);
    v.widgets.hovered.bg_stroke = egui::Stroke::new(2.0, accent);
    v.widgets.active.bg_fill = Color32::from_rgb(90, 90, 90);
    v.widgets.active.weak_bg_fill = Color32::from_rgb(90, 90, 90);
    v.widgets.active.fg_stroke = stroke(2.0);
    v.widgets.active.bg_stroke = egui::Stroke::new(2.0, accent);
    v
}

/// A colorblind-safe dark [`egui::Visuals`] (deuteranopia/protanopia-friendly).
///
/// Built on the stock dark theme but with interactive accents drawn from the
/// Okabe-Ito palette — a set chosen to stay mutually distinguishable for the
/// most common (red-green) forms of color vision deficiency. Selection/active
/// uses Okabe-Ito blue, hover uses Okabe-Ito orange, and hyperlinks use sky
/// blue, so the "where is focus / what is selected" cues never collapse to an
/// ambiguous red-green pair.
fn colorblind_visuals() -> egui::Visuals {
    use egui::Color32;
    let mut v = egui::Visuals::dark();
    // Okabe-Ito palette (https://jfly.uni-koeln.de/color/).
    let blue = Color32::from_rgb(0, 114, 178); // selection / active
    let sky_blue = Color32::from_rgb(86, 180, 233); // hyperlinks / active stroke
    let orange = Color32::from_rgb(230, 159, 0); // hover

    v.hyperlink_color = sky_blue;
    v.selection.bg_fill = blue.gamma_multiply(0.55);
    v.selection.stroke = egui::Stroke::new(1.0, sky_blue);
    v.widgets.hovered.bg_stroke = egui::Stroke::new(1.5, orange);
    v.widgets.active.bg_fill = blue.gamma_multiply(0.7);
    v.widgets.active.bg_stroke = egui::Stroke::new(1.5, sky_blue);
    v
}

/// Persist the config to disk (native) or no-op (wasm: no filesystem), once the
/// interface pass is over (v3.8.2, `crate::after_ui`).
#[cfg(not(target_arch = "wasm32"))]
fn save_config(_config: &Config) {
    crate::after_ui::save_config();
}

/// wasm: config lives in memory only (no filesystem on the web).
#[cfg(target_arch = "wasm32")]
#[allow(clippy::missing_const_for_fn)]
fn save_config(_config: &Config) {}

/// Render the About window.
/// The About-dialog app icon as a cached egui texture (native only).
///
/// Loaded once on first display and kept alive in a `thread_local` so it isn't
/// re-uploaded each frame. `None` on wasm or decode failure.
#[cfg(not(target_arch = "wasm32"))]
fn about_icon_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    thread_local! {
        static ICON: std::cell::RefCell<Option<egui::TextureHandle>> =
            const { std::cell::RefCell::new(None) };
    }
    ICON.with(|cell| {
        let mut held = cell.borrow_mut();
        if held.is_none() {
            let img = crate::icon::about_color_image()?;
            *held =
                Some(ctx.load_texture("rustynes_about_icon", img, egui::TextureOptions::LINEAR));
        }
        held.clone()
    })
}

fn about_window(ctx: &egui::Context, open: &mut bool) {
    if !*open {
        return;
    }
    egui::Window::new(crate::t!(ShellAboutTitle))
        .open(open)
        .resizable(false)
        .collapsible(false)
        .show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(6.0);
                // The app icon (native; the rounded corners stay transparent).
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(tex) = about_icon_texture(ctx) {
                    let resp = ui.add(
                        egui::Image::new((tex.id(), egui::vec2(96.0, 96.0)))
                            .sense(egui::Sense::click()),
                    );
                    // Lower-right region of the emblem is an interaction target.
                    if resp.clicked()
                        && let Some(p) = resp.interact_pointer_pos()
                    {
                        let r = resp.rect;
                        if p.x >= r.center().x && p.y >= r.center().y {
                            crate::about_fx::tap();
                        }
                    }
                    ui.add_space(8.0);
                }
                ui.heading("RustyNES");
                ui.label(egui::RichText::new(format!("v{}", env!("CARGO_PKG_VERSION"))).weak());
                ui.add_space(2.0);
                ui.label(egui::RichText::new("Precise. Pure. Powerful.").italics());
                ui.add_space(10.0);
                ui.label(crate::t!(ShellAboutBlurb));
                ui.add_space(10.0);
                ui.label(crate::t!(ShellCreatedBy));
                ui.hyperlink_to(
                    "github.com/doublegate/RustyNES",
                    "https://github.com/doublegate/RustyNES",
                );
                // v3.4.0: the privacy policy (PRIVACY.md, served on GitHub Pages).
                ui.hyperlink_to(
                    "Privacy policy",
                    "https://doublegate.github.io/RustyNES/privacy/",
                );
                ui.add_space(8.0);
                ui.label(egui::RichText::new("GPL-3.0-only").weak());
                ui.add_space(4.0);
            });
        });
    // v1.5.0 accessibility — Esc dismisses the modal for keyboard-only users.
    esc_closes(ctx, open);
    #[cfg(not(target_arch = "wasm32"))]
    crate::about_fx::pump(ctx);
}

/// The player-facing reason a typed barcode is not a valid JAN / EAN code,
/// in the current locale (v3.2.0).
#[must_use]
pub fn barcode_error_text(err: rustynes_core::BarcodeError) -> String {
    use rustynes_core::BarcodeError as E;
    match err {
        E::Empty => crate::t!(ShellBarcodeNeedDigits).to_string(),
        E::NotADigit { index, found } => crate::tf!(ShellBarcodeNotDigit, index + 1, found),
        E::WrongLength(n) => crate::tf!(ShellBarcodeWrongLength, n),
        E::BadCheckDigit { expected, found } => crate::tf!(ShellBarcodeBadCheck, found, expected),
        // `BarcodeError` is not `#[non_exhaustive]`; this arm is unreachable
        // today and keeps the text honest if a variant is added.
        #[allow(unreachable_patterns)]
        other => other.to_string(),
    }
}

impl UiShell {
    /// v3.2.0 — the Datach barcode window: a digits field, a live validity
    /// line (the same check the core applies at its boundary), and a Scan
    /// button that dispatches [`MenuAction::ScanBarcode`]. Shown only while a
    /// cartridge with a reader is loaded. Under a movie or netplay the field
    /// stays editable but Scan is disabled, with the reason shown: a scan is
    /// recorded by neither, so it would silently desynchronise them.
    fn barcode_window(
        &mut self,
        ctx: &egui::Context,
        frame: &ShellFrame<'_>,
        out: &mut ShellOutput,
    ) {
        // A cartridge without a reader also closes the window: returning early
        // left `show_barcode` set, so it reopened by itself on the next Datach
        // game (`CodeRabbit` on #604).
        if !frame.barcode_reader {
            self.show_barcode = false;
            return;
        }
        if !self.show_barcode {
            return;
        }
        // v3.5.0 — a recording records the scan; playback and netplay refuse it.
        let locked = frame.movie_playing || frame.netplay_active;
        let mut open = self.show_barcode;
        let input = &mut self.barcode_input;
        egui::Window::new(crate::t!(ShellBarcodeTitle))
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.label(crate::t!(ShellBarcodePrompt));
                let field = ui.add(
                    egui::TextEdit::singleline(input)
                        .hint_text("4901234567894")
                        .char_limit(20),
                );
                let parsed = rustynes_core::Barcode::parse(input);
                // Say why Scan is disabled once something has been typed.
                if let Err(e) = parsed
                    && !input.trim().is_empty()
                {
                    ui.colored_label(ui.visuals().warn_fg_color, barcode_error_text(e));
                }
                if locked {
                    ui.colored_label(ui.visuals().warn_fg_color, crate::t!(ShellBarcodeLocked));
                }
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let scan = ui
                    .add_enabled(
                        parsed.is_ok() && !locked,
                        egui::Button::new(crate::t!(ShellBarcodeScan)),
                    )
                    .clicked();
                if (scan || enter) && parsed.is_ok() && !locked {
                    out.action = Some(MenuAction::ScanBarcode(input.trim().to_string()));
                }
            });
        self.show_barcode = open;
    }
}

/// Render the keyboard-shortcuts window.
impl UiShell {
    /// v1.5.0 "Lens" Workstream I9 — render the Keyboard Shortcuts window from
    /// the LIVE `[input]` / `[input.system]` config (not the hardcoded defaults),
    /// with the emulator hotkeys above a separator and a per-device controller
    /// section below selected by [`Self::shortcuts_device`].
    fn shortcuts_window(&mut self, ctx: &egui::Context, config: &Config) {
        if !self.show_shortcuts {
            return;
        }
        let mut open = self.show_shortcuts;
        let device = &mut self.shortcuts_device;
        egui::Window::new(crate::t!(ShellKeyboardShortcuts))
            .open(&mut open)
            .resizable(true)
            .collapsible(true)
            .default_width(420.0)
            .show(ctx, |ui| {
                // --- Emulator / system hotkeys (live bindings) ---
                ui.label(egui::RichText::new(crate::t!(ShellEmulatorHotkeys)).strong());
                system_hotkeys_grid(ui, config);

                // --- Separator between emulator hotkeys and controller mapping ---
                ui.add_space(8.0);
                ui.separator();
                ui.add_space(4.0);

                // --- Controller / device mapping (per-device selector) ---
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(crate::t!(ShellDevice)).strong());
                    egui::ComboBox::from_id_salt("shortcuts-device")
                        .selected_text(device.display_label())
                        .show_ui(ui, |ui| {
                            for d in [
                                ShortcutsDevice::Player1,
                                ShortcutsDevice::Player2,
                                ShortcutsDevice::Player3,
                                ShortcutsDevice::Player4,
                                ShortcutsDevice::PowerPad,
                                ShortcutsDevice::FamilyKeyboard,
                            ] {
                                ui.selectable_value(device, d, d.display_label());
                            }
                        });
                });
                ui.add_space(4.0);
                device_bindings_grid(ui, config, *device);
            });
        // v1.5.0 accessibility — Esc dismisses the modal for keyboard-only users.
        esc_closes(ctx, &mut open);
        self.show_shortcuts = open;
    }
}

/// v1.5.0 I9 — the live emulator/system hotkey grid (from `[input.system]`).
fn system_hotkeys_grid(ui: &mut egui::Ui, config: &Config) {
    let s = &config.input.system;
    #[cfg(not(target_arch = "wasm32"))]
    let [race_restart, race_ghost_off] = crate::input::race_keys(&config.input);
    egui::Grid::new("shortcuts_system")
        .num_columns(2)
        .spacing([32.0, 4.0])
        .striped(true)
        .show(ui, |ui| {
            ui.label(egui::RichText::new(crate::t!(RebindColAction)).strong());
            ui.label(egui::RichText::new(crate::t!(RebindColKey)).strong());
            ui.end_row();
            for (action, key) in [
                (crate::t!(RebindActOpenRom), s.open_rom.as_str()),
                (crate::t!(RebindActSaveState), s.save_state.as_str()),
                (crate::t!(RebindActLoadState), s.load_state.as_str()),
                (crate::t!(RebindActRewind), s.rewind.as_str()),
                (crate::t!(RebindActReset), s.reset.as_str()),
                (crate::t!(RebindActPowerCycle), s.power_cycle.as_str()),
                (crate::t!(RebindActPause), s.pause.as_str()),
                (crate::t!(RebindActFrameAdvance), s.frame_advance.as_str()),
                (crate::t!(RebindActFastForward), s.fast_forward.as_str()),
                (crate::t!(RebindActSpeedUp), s.speed_up.as_str()),
                (crate::t!(RebindActSpeedDown), s.speed_down.as_str()),
                (crate::t!(RebindActSpeedReset), s.speed_reset.as_str()),
                (
                    crate::t!(RebindMicrophoneKey),
                    config.input.device_keys.microphone.as_str(),
                ),
                (crate::t!(RebindActMovieRecord), s.movie_record.as_str()),
                (crate::t!(RebindActMoviePlay), s.movie_play.as_str()),
                (crate::t!(RebindActMovieBranch), s.movie_branch.as_str()),
                (crate::t!(RebindActDiskSwap), s.disk_swap.as_str()),
                (crate::t!(RebindActInsertCoin), s.insert_coin.as_str()),
                #[cfg(not(target_arch = "wasm32"))]
                (
                    crate::t!(RebindActRaceRestart),
                    race_restart.unwrap_or_else(|| crate::t!(RebindUnbound)),
                ),
                #[cfg(not(target_arch = "wasm32"))]
                (
                    crate::t!(RebindActRaceGhostOff),
                    race_ghost_off.unwrap_or_else(|| crate::t!(RebindUnbound)),
                ),
                (crate::t!(RebindActFullscreen), s.fullscreen.as_str()),
                (
                    crate::t!(RebindActToggleMenuBar),
                    s.toggle_menu_bar.as_str(),
                ),
                // v1.7.0 "Forge" beta.5 (#55) — the backtick key now toggles the
                // status-bar RetroAchievements read-out (compact <-> long-form).
                // v1.7.1 — the debugger has no single toggle; each inspector
                // opens directly from the Debug menu.
                (crate::t!(ShellToggleRaDetail), s.debug_overlay.as_str()),
                (crate::t!(ShellDebuggerPanels), crate::t!(ShellDebugMenu)),
                (crate::t!(ShellQuitExitFullscreen), s.quit.as_str()),
            ] {
                ui.label(action);
                ui.label(pretty_key(key));
                ui.end_row();
            }
        });
}

/// v1.5.0 I9 — the live per-device controller binding grid. Standard pads read
/// the `[input]` `PadBindings`, the Power Pad and the Family BASIC keyboard
/// `[input.device_keys]` (v3.8.3; until then the keys of before v3.5.0 were shown,
/// whatever they had been changed to).
fn device_bindings_grid(ui: &mut egui::Ui, config: &Config, device: ShortcutsDevice) {
    ui.label(egui::RichText::new(device.display_label()).strong());
    let pad = match device {
        ShortcutsDevice::Player1 => Some(&config.input.player1),
        ShortcutsDevice::Player2 => Some(&config.input.player2),
        ShortcutsDevice::Player3 => Some(&config.input.player3),
        ShortcutsDevice::Player4 => Some(&config.input.player4),
        ShortcutsDevice::PowerPad | ShortcutsDevice::FamilyKeyboard => None,
    };
    if let Some(p) = pad {
        egui::Grid::new("shortcuts_pad")
            .num_columns(2)
            .spacing([32.0, 4.0])
            .striped(true)
            .show(ui, |ui| {
                ui.label(egui::RichText::new(crate::t!(RebindColButton)).strong());
                ui.label(egui::RichText::new(crate::t!(RebindColKey)).strong());
                ui.end_row();
                for (b, key) in [
                    (crate::t!(RebindDirUp), p.up.as_str()),
                    (crate::t!(RebindDirDown), p.down.as_str()),
                    (crate::t!(RebindDirLeft), p.left.as_str()),
                    (crate::t!(RebindDirRight), p.right.as_str()),
                    ("A", p.a.as_str()),
                    ("B", p.b.as_str()),
                    ("Select", p.select.as_str()),
                    ("Start", p.start.as_str()),
                ] {
                    ui.label(b);
                    ui.label(pretty_key(key));
                    ui.end_row();
                }
            });
        return;
    }
    let rows = device_key_rows(&config.input.device_keys, device);
    egui::Grid::new("shortcuts_fixed")
        .num_columns(2)
        .spacing([32.0, 4.0])
        .striped(true)
        .show(ui, |ui| {
            for (a, k) in rows {
                ui.label(a);
                ui.add(egui::Label::new(k).wrap());
                ui.end_row();
            }
        });
}

/// What the Keyboard Shortcuts window says of the mat and the keyboard: their keys as
/// they are bound now.
fn device_key_rows(
    keys: &crate::config::DeviceKeyBindings,
    device: ShortcutsDevice,
) -> Vec<(&'static str, String)> {
    let named = |keys: &[String]| -> String {
        let shown = |k: &String| match k.as_str() {
            "" => "-".to_string(),
            k => pretty_key(k),
        };
        keys.iter().map(shown).collect::<Vec<_>>().join("  ")
    };
    match device {
        ShortcutsDevice::PowerPad => {
            let mut mat = keys.power_pad.clone();
            mat.resize(12, String::new());
            vec![
                (crate::t!(ShellPowerPadTopRow), named(&mat[..4])),
                (crate::t!(ShellPowerPadMiddleRow), named(&mat[4..8])),
                (crate::t!(ShellPowerPadBottomRow), named(&mat[8..])),
                (crate::t!(ShellNote), crate::t!(ShellPowerPadNote).into()),
            ]
        }
        ShortcutsDevice::FamilyKeyboard => {
            let default = crate::config::DeviceKeyBindings::default_family_keyboard();
            let keys = if keys.family_keyboard == default {
                (
                    crate::t!(ShellLettersDigits),
                    crate::t!(ShellAsLabelled).into(),
                )
            } else {
                let mut bound = keys.family_keyboard.clone();
                bound.retain(|k| !k.is_empty());
                (crate::t!(ShellKeyboardKeys), named(&bound))
            };
            vec![
                (
                    crate::t!(ShellLayout),
                    crate::t!(ShellKeyboardMatrix).into(),
                ),
                keys,
                (
                    crate::t!(ShellNote),
                    crate::t!(ShellKeyboardDeviceNote).into(),
                ),
            ]
        }
        _ => Vec::new(),
    }
}

/// v1.5.0 I9 — humanize a winit `KeyCode` config token for display (e.g.
/// `ArrowUp` -> `Up`, `ShiftRight` -> `Right Shift`, `KeyZ` -> `Z`,
/// `Backslash` -> `\\`). Falls back to the raw token for anything unmapped.
fn pretty_key(code: &str) -> String {
    match code {
        "ArrowUp" => "Up".into(),
        "ArrowDown" => "Down".into(),
        "ArrowLeft" => "Left".into(),
        "ArrowRight" => "Right".into(),
        "ShiftRight" => "Right Shift".into(),
        "ShiftLeft" => "Left Shift".into(),
        "Backslash" => "\\".into(),
        "Backquote" => "`".into(),
        "Equal" => "=".into(),
        "Minus" => "-".into(),
        "Space" => "Space".into(),
        "Enter" => "Enter".into(),
        "Tab" => "Tab".into(),
        "Escape" => "Esc".into(),
        other => other
            .strip_prefix("Key")
            .or_else(|| other.strip_prefix("Digit"))
            .map_or_else(|| other.to_string(), ToString::to_string),
    }
}

/// The shared shortcuts grid (the REAL default binds from `input.rs`).
fn shortcuts_grid(ui: &mut egui::Ui, id: &str) {
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([32.0, 4.0])
        .striped(true)
        .show(ui, |ui| {
            ui.label(egui::RichText::new(crate::t!(RebindColAction)).strong());
            ui.label(egui::RichText::new(crate::t!(RebindColKey)).strong());
            ui.end_row();

            for (action, key) in [
                (crate::t!(RebindActOpenRom), crate::t!(ShellOpenRomKeys)),
                (crate::t!(RebindActSaveState), "F1"),
                (crate::t!(RebindActLoadState), "F4"),
                (crate::t!(RebindActRewind), "F5"),
                (crate::t!(RebindActReset), "F2"),
                (crate::t!(RebindActPowerCycle), "F3"),
                (crate::t!(RebindActMovieRecord), "F6"),
                (crate::t!(RebindActMoviePlay), "F7"),
                (crate::t!(RebindActMovieBranch), "F8"),
                (crate::t!(RebindActDiskSwap), "F9"),
                (crate::t!(RebindActInsertCoin), "F10"),
                (crate::t!(RebindActFullscreen), "F11"),
                (crate::t!(RebindActToggleMenuBar), "M"),
                // v1.7.1 — the backtick key toggles the status-bar
                // RetroAchievements read-out (compact <-> long-form), not the
                // debugger overlay; the debugger has no single toggle (each
                // inspector opens from the Debug menu). Kept consistent with
                // `system_hotkeys_grid`.
                (crate::t!(ShellToggleRaDetail), "`"),
                (crate::t!(ShellQuitExitFullscreen), "Esc"),
                ("D-pad", crate::t!(ShellArrowKeys)),
                (crate::t!(ShellAButton), "Z"),
                (crate::t!(ShellBButton), "X"),
                ("Start", "Enter"),
                ("Select", "Right Shift"),
            ] {
                ui.label(action);
                ui.label(key);
                ui.end_row();
            }
        });
}

/// The Emulation menu's Run-Ahead choice, left out where the build cannot run
/// ahead (`available`, [`crate::runahead::AVAILABLE`]; the Settings page says why).
fn run_ahead_menu(ui: &mut egui::Ui, config: &mut Config, available: bool) {
    use crate::icons::{glyph, label as ic};
    if !available {
        return;
    }
    ui.menu_button(
        ic(
            glyph::SLIDERS,
            &format!("Run-Ahead: {}", config.input.run_ahead),
        ),
        |ui| {
            for n in 0u32..=3 {
                if ui
                    .radio(config.input.run_ahead == n, format!("{n}"))
                    .clicked()
                {
                    config.input.run_ahead = n;
                    save_config(config);
                    ui.close();
                }
            }
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe_frame() -> ShellFrame<'static> {
        ShellFrame {
            rom_label: "A homebrew game with a name.nes",
            rom_loaded: true,
            cabinet: false,
            fps: 60.0,
            netplay_active: false,
            disk_sides: 0,
            inserted_disk_side: None,
            disk_side_names: &[],
            bundle_slots: &[],
            bundle_slot: None,
            vs_system: false,
            barcode_reader: false,
            tape: None,
            mapper_label: "NROM (0)",
            region_label: "NTSC",
            run_ahead: 1,
            speed: 1.0,
            paused: false,
            movie_recording: false,
            movie_playing: false,
            saving_is_off: false,
            av_recording: false,
            fast_forwarding: false,
            hd_pack_building: false,
            ra_status: None,
            netplay_detail: None,
            lag_frames: Some(0),
        }
    }

    /// v3.8.3 — a long list in a low window leaves the answers on the screen.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_leave_question_fits_a_low_window() {
        let view = LeaveView {
            rows: vec![LeaveRow::Save("no space left".into()); 8],
            quitting: true,
        };
        let ctx = egui::Context::default();
        let size = egui::vec2(512.0, 240.0);
        for _ in 0..4 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                leave_window(ui.ctx(), &view);
            });
            out.textures_delta.clear();
        }
        let rect = ctx
            .memory(|m| m.area_rect(leave_window_id()))
            .expect("shown");
        assert!(rect.top() >= 0.0 && rect.bottom() <= 240.0, "{rect:?}");
        // And Escape answers it before another window sees the key.
        let source = include_str!("ui_shell.rs");
        let build = source
            .split("let stay = (self.leave.is_some()")
            .nth(1)
            .unwrap();
        assert!(build.contains("self.settings_window(&ctx"));
    }

    /// v3.8.3 — the shortcuts window shows the mat's keys as they are bound.
    #[test]
    fn the_shortcuts_window_shows_the_bound_device_keys() {
        let mut keys = crate::config::DeviceKeyBindings::default();
        let mat = |keys: &_| device_key_rows(keys, ShortcutsDevice::PowerPad);
        assert_eq!(mat(&keys)[0].1, "1  2  3  4");
        keys.power_pad[1] = "KeyP".into();
        keys.power_pad.truncate(4);
        assert_eq!(mat(&keys)[0].1, "1  P  3  4");
        assert_eq!(mat(&keys)[2].1, "-  -  -  -");
        let board = |keys: &_| device_key_rows(keys, ShortcutsDevice::FamilyKeyboard);
        let before = board(&keys);
        keys.family_keyboard = vec!["KeyL".into(), String::new()];
        assert_eq!(board(&keys)[1].1, "L");
        assert_ne!(board(&keys)[1], before[1]);
    }

    /// A value dragged over several frames is in the file once the button is up, and
    /// also when the window or the program closes while it is still down. It is not
    /// written with every frame of the drag.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_dragged_setting_is_saved_when_the_drag_ends() {
        #[derive(Clone, Copy, PartialEq, Debug)]
        enum End {
            Released,
            WindowClosed,
            ProgramClosed,
        }
        for end in [End::Released, End::WindowClosed, End::ProgramClosed] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("config.toml");
            // What `App` does between two passes, and once more when the loop has ended.
            let after_pass = |config: &Config| {
                crate::after_ui::run(
                    crate::after_ui::Choosers::Drop,
                    || config.save_to(&path).map_err(|e| e.to_string()),
                    || {},
                );
            };
            crate::after_ui::run(crate::after_ui::Choosers::Drop, || Ok(()), || {});
            let ctx = egui::Context::default();
            let mut config = Config::default();
            let mut shell = UiShell::new(&config);
            shell.show_settings_window = true;
            shell.settings_tab = SettingsTab::Audio;
            let button = |pressed| egui::Event::PointerButton {
                pos: egui::pos2(300.0, 200.0),
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            for frame in 0..6 {
                let mut raw = egui::RawInput::default();
                match frame {
                    1 => raw.events.push(button(true)),
                    4 if end == End::Released => raw.events.push(button(false)),
                    4 if end == End::WindowClosed => shell.show_settings_window = false,
                    _ => {}
                }
                let mut out = ctx.run_ui(raw, |ui| {
                    // The slider follows the pointer while the button is down.
                    let mut body = |_: &mut egui::Ui, config: &mut Config, _: SettingsTab| {
                        if (1..4).contains(&frame) {
                            config.audio.sample_rate = 48_000 + frame;
                        }
                    };
                    let ctx = ui.ctx().clone();
                    shell.settings_window(&ctx, &mut config, &mut body, &mut |_, _| {});
                });
                out.textures_delta.clear();
                after_pass(&config);
                assert!(frame >= 4 || !path.exists(), "written in the drag: {frame}");
            }
            shell.save_unsaved_settings(&config);
            after_pass(&config);
            let saved = Config::load_from(&path).expect("saved");
            assert_eq!(saved.audio.sample_rate, 48_003, "{end:?}");
        }
    }

    /// The text of a drawn shape.
    fn texts(shape: &egui::Shape, out: &mut String) {
        match shape {
            egui::Shape::Text(t) => out.push_str(t.galley.text()),
            egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, out)),
            _ => {}
        }
    }

    /// v3.8.2 — what a starting game says joins an error that is still shown, and
    /// replaces anything else.
    #[test]
    fn a_starting_game_does_not_hide_an_error() {
        let mut shell = UiShell::new(&Config::default());
        let error = StatusMessage::error("settings will not be saved");
        shell.add_status(error.clone());
        shell.add_status(StatusMessage::info("no drums"));
        let shown = shell.status_message.clone().expect("said");
        assert_eq!(shown.text, "settings will not be saved. no drums");
        assert_eq!(shown.color, error.color);
        assert_eq!(shown.duration, Duration::from_secs(8), "time for both");
        shell.set_status(StatusMessage::error("A sentence."));
        shell.add_status(StatusMessage::info("no drums"));
        let shown = shell.status_message.clone().expect("said");
        assert_eq!(shown.text, "A sentence. no drums");
        shell.set_status(StatusMessage::error("Not found!"));
        shell.add_status(StatusMessage::info("no drums"));
        let shown = shell.status_message.clone().expect("said");
        assert_eq!(shown.text, "Not found! no drums");
        shell.set_status(StatusMessage::info("something else"));
        shell.add_status(StatusMessage::info("no drums"));
        assert_eq!(shell.status_message.expect("said").text, "no drums");
    }

    /// v3.8.4 (seventh review on #871) — what is added to the line leaves a warning its
    /// colour, as it does an error. Only the green of a success goes.
    #[test]
    fn a_sentence_added_to_a_warning_leaves_it_one() {
        let amber = egui::Color32::from_rgb(230, 180, 90);
        let time = Duration::from_secs(3);
        let info = StatusMessage::info("first");
        for (old, color) in [
            (StatusMessage::new("first", amber, time), amber),
            (StatusMessage::error("first"), StatusMessage::ERROR),
            (StatusMessage::success("first"), info.color),
            (info.clone(), info.color),
        ] {
            let mut shell = UiShell::new(&Config::default());
            shell.set_status(old);
            shell.also_say(Some("second".to_owned()));
            let shown = shell.status_message.expect("said");
            assert_eq!((shown.text.as_str(), shown.color), ("first. second", color));
        }
    }

    /// v3.8.2 (S4.12) — no Run-Ahead in the menu of a build that cannot.
    #[test]
    fn the_menu_offers_run_ahead_only_where_it_works() {
        let ctx = egui::Context::default();
        crate::icons::install(&ctx);
        let mut config = Config::default();
        for available in [true, false] {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                run_ahead_menu(ui, &mut config, available);
            });
            out.textures_delta.clear(); // nothing is painted
            let mut text = String::new();
            out.shapes.iter().for_each(|s| texts(&s.shape, &mut text));
            assert_eq!(text.contains("Run-Ahead"), available, "{text:?}");
        }
    }

    /// The notice that nothing is saved is on the bar for as long as it is true,
    /// not for the few seconds of a status message, and on no other game's.
    #[test]
    fn the_status_bar_says_that_saving_is_off_until_it_is_not() {
        let mut config = Config {
            welcome_shown: true,
            ..Default::default()
        };
        let mut shell = UiShell::new(&config);
        let ctx = egui::Context::default();
        crate::icons::install(&ctx);
        let mut shown = |saving_is_off, seconds: u32| {
            let frame = ShellFrame {
                saving_is_off,
                ..probe_frame()
            };
            let raw = egui::RawInput {
                time: Some(f64::from(seconds)),
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(768.0, 720.0),
                )),
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                let _ = shell.build(ui, &mut config, &frame, |_, _, _| {}, |_, _| {});
            });
            out.textures_delta.clear(); // nothing is painted
            let mut text = String::new();
            out.shapes.iter().for_each(|s| texts(&s.shape, &mut text));
            text.contains("Saving is off")
        };
        assert!(!shown(false, 1));
        for seconds in [2, 60, 3600] {
            assert!(shown(true, seconds), "{seconds}");
        }
        assert!(!shown(false, 3601), "the game was loaded again");
    }

    /// The egui shell's per-frame cost, headless: `RUSTYNES_SHELL_PROBE_FRAMES`
    /// (default 600) frames of the always-on shell (menu bar, status bar) built
    /// on a bare `egui::Context` with the app's fonts and theme, then
    /// tessellated. Prints wall time and, per frame, shapes, primitives,
    /// vertices, indices and texture-upload bytes. Ignored: a measurement, not
    /// an assertion. Run it under `perf stat -e instructions:u` to compare
    /// egui versions independently of host load.
    #[test]
    #[ignore = "measurement probe; run explicitly"]
    // A measurement printout: the counts stay far below 2^52, and splitting the
    // one straight-line probe would only scatter its accounting.
    #[allow(clippy::cast_precision_loss, clippy::too_many_lines)]
    fn shell_frame_cost_probe() {
        let frames: usize = std::env::var("RUSTYNES_SHELL_PROBE_FRAMES")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(600);
        let hover = std::env::var("RUSTYNES_SHELL_PROBE_HOVER").is_ok();
        // Pace the frames like the live app (`..._SLEEP_MS`, e.g. 8 for a
        // 120 Hz redraw) and, optionally, sweep a 32 MiB buffer between them
        // (`..._EVICT`) as other work does to the caches. Both off by default:
        // back-to-back frames run with hot caches and a boosted clock.
        let sleep_ms: u64 = std::env::var("RUSTYNES_SHELL_PROBE_SLEEP_MS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let mut evict = std::env::var("RUSTYNES_SHELL_PROBE_EVICT")
            .is_ok()
            .then(|| vec![0u8; 32 << 20]);
        let config0 = Config {
            welcome_shown: true,
            ..Default::default()
        };
        let mut config = config0.clone();
        let mut shell = UiShell::new(&config0);
        let ctx = egui::Context::default();
        crate::icons::install(&ctx);
        apply_theme(&ctx, config.ui.theme);
        let frame = probe_frame();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 960.0));
        let (mut shapes, mut prims, mut verts, mut idx, mut tex) = (0u64, 0u64, 0u64, 0u64, 0u64);
        let (mut warm_tex, mut repaints) = (0u64, 0u64);
        let mut build_ns = 0u128;
        let mut tess_ns = 0u128;
        for i in 0..frames {
            let mut raw = egui::RawInput {
                screen_rect: Some(screen),
                time: Some(i as f64 / 60.0),
                ..Default::default()
            };
            if hover {
                // Sweep the pointer along the menu bar, as a user browsing it.
                let x = (i % 400) as f32;
                raw.events
                    .push(egui::Event::PointerMoved(egui::pos2(x, 10.0)));
            }
            if sleep_ms > 0 {
                std::thread::sleep(std::time::Duration::from_millis(sleep_ms));
            }
            if let Some(buf) = evict.as_mut() {
                for chunk in buf.chunks_mut(64) {
                    chunk[0] = chunk[0].wrapping_add(1);
                }
                std::hint::black_box(&buf);
            }
            let t0 = std::time::Instant::now();
            let out = ctx.run_ui(raw, |ui| {
                let _ = shell.build(ui, &mut config, &frame, |_, _, _| {}, |_, _| {});
            });
            let t1 = std::time::Instant::now();
            let ppp = out.pixels_per_point;
            let n_shapes = out.shapes.len() as u64;
            let delta_bytes: u64 = out
                .textures_delta
                .set
                .values()
                .flat_map(|ds| ds.iter())
                .map(|d| (d.image.width() * d.image.height() * 4) as u64)
                .sum();
            if out
                .viewport_output
                .values()
                .any(|v| v.repaint_delay < std::time::Duration::from_secs(1))
            {
                repaints += 1;
            }
            let clipped = ctx.tessellate(out.shapes, ppp);
            let t2 = std::time::Instant::now();
            if i >= 10 {
                build_ns += (t1 - t0).as_nanos();
                tess_ns += (t2 - t1).as_nanos();
                shapes += n_shapes;
                prims += clipped.len() as u64;
                for c in &clipped {
                    if let egui::epaint::Primitive::Mesh(m) = &c.primitive {
                        verts += m.vertices.len() as u64;
                        idx += m.indices.len() as u64;
                    }
                }
                warm_tex += delta_bytes;
            }
            tex += delta_bytes;
        }
        let n = (frames - 10) as f64;
        println!(
            "SHELL_PROBE frames={frames} hover={hover} sleep_ms={sleep_ms} evict={} build_us={:.1} tess_us={:.1} \
             shapes={:.1} prims={:.1} verts={:.1} idx={:.1} tex_bytes_total={tex} \
             tex_bytes_warm_per_frame={:.1} repaint_requests={repaints}",
            evict.is_some(),
            build_ns as f64 / n / 1000.0,
            tess_ns as f64 / n / 1000.0,
            shapes as f64 / n,
            prims as f64 / n,
            verts as f64 / n,
            idx as f64 / n,
            warm_tex as f64 / n,
        );
    }

    #[test]
    fn welcome_shows_when_not_yet_shown() {
        let config = Config {
            welcome_shown: false,
            ..Default::default()
        };
        let shell = UiShell::new(&config);
        assert!(shell.show_welcome);
        assert!(shell.menu_visible);
    }

    #[test]
    fn welcome_hidden_once_shown() {
        let config = Config {
            welcome_shown: true,
            ..Default::default()
        };
        let shell = UiShell::new(&config);
        assert!(!shell.show_welcome);
    }

    /// v3.2.0 — each way a typed barcode can be wrong has its own visible
    /// reason (English, the default locale), with the 1-based character
    /// position and the check digit the other digits need.
    #[test]
    fn every_barcode_refusal_names_its_reason() {
        let text = |s: &str| barcode_error_text(rustynes_core::Barcode::parse(s).unwrap_err());
        assert_eq!(text(""), "Enter 13 or 8 digits.");
        assert_eq!(text("12a"), "Character 3 ('a') is not a digit.");
        assert_eq!(text("1234567"), "7 digits: a JAN/EAN barcode has 13 or 8.");
        assert_eq!(
            text("4006381333932"),
            "The check digit is 2; these digits need 1."
        );
    }

    /// v3.8.2 — a message made long before it is shown has its whole time then.
    #[test]
    fn a_message_that_waited_is_not_expired() {
        // Not a time before now: a machine that has just started may have none.
        let mut waited = StatusMessage::error("not written");
        waited.duration = Duration::from_millis(5);
        std::thread::sleep(Duration::from_millis(10));
        assert!(waited.is_expired());
        let shown = waited.clone().from_now();
        assert!(shown.created_at >= waited.created_at + Duration::from_millis(10));
        assert_eq!((shown.text, shown.color), (waited.text, waited.color));
    }

    #[test]
    fn status_message_expires() {
        let msg = StatusMessage::new("x", egui::Color32::WHITE, Duration::from_millis(0));
        assert!(msg.is_expired());
        let msg = StatusMessage::info("y");
        assert!(!msg.is_expired());
        assert!((msg.alpha() - 1.0).abs() < 1e-6);
    }
}
