//! Keyboard -> NES controller mapping.
//!
//! Bindings are loaded from the user's config file (`config.toml`) at
//! startup; missing keys fall back to the defaults documented below.
//!
//! Default bindings (player 1):
//!
//! | Key          | NES button |
//! |--------------|------------|
//! | Arrow Up     | D-pad Up |
//! | Arrow Down   | D-pad Down |
//! | Arrow Left   | D-pad Left |
//! | Arrow Right  | D-pad Right |
//! | Z            | A |
//! | X            | B |
//! | Enter        | Start |
//! | `RShift`     | Select |
//!
//! Default bindings (player 2):
//!
//! | Key   | NES button |
//! |-------|------------|
//! | W / S / A / D | D-pad Up / Down / Left / Right |
//! | Q     | A |
//! | E     | B |
//! | P     | Start |
//! | R     | Select (`L` before v2.7.3, which P3's cluster also used) |
//!
//! The Famicom microphone is held on `N` (`M` before v2.7.3, which was also
//! the menu-bar toggle).
//!
//! v3.5.0 (`FE-07`): the microphone key, the 12 Power Pad / Family Trainer mat
//! keys and the 72 Family BASIC keyboard positions are rebindable too, persisted
//! as `[input.device_keys]` (written only once something differs from the
//! defaults below) and edited in Settings -> Input -> Device keys.
//!
//! System defaults: `Esc` quit, `F1` save state, `F4` load state, `F5`
//! rewind (held), `F2` reset, `F3` power-cycle, `F6` TAS movie record
//! toggle, `F7` TAS movie play toggle, `F8` TAS movie branch, `F9` cycle
//! FDS disk side, `F12` open ROM, `` ` `` switch the status-bar
//! `RetroAchievements` read-out between its short and long form. Until v1.7.0
//! the backtick toggled a debugger overlay; that overlay was retired, the chip
//! inspectors open from the Debug menu, and the key kept its
//! `SysAction::ToggleDebug` / `system.debug_overlay` names so existing
//! `config.toml` files still load. Rebinding is in Settings -> Input (each
//! row's "rebind" button captures the next key; Esc cancels).
//!
//! Gamepad bindings (v1.6.0) are config-driven too — `[input.gamepad1]` /
//! `[input.gamepad2]` map a `gilrs::Button` name per NES button. Default
//! (player 1) Xbox-style layout: South=A, West=B, Start=Start,
//! Select=Back/Select, D-pad → D-pad. The left analog stick doubles as a
//! D-pad past `axis_deadzone`. The first physical pad seen drives player
//! 1; a second distinct pad drives player 2.

use std::collections::HashMap;

use rustynes_core::Buttons;
use winit::event::ElementState;
use winit::keyboard::{KeyCode, PhysicalKey};

#[cfg(not(target_arch = "wasm32"))]
use crate::config::SystemBindings;
use crate::config::{GamepadBindings, InputConfig, PadBindings};

/// System-level user actions.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum SysAction {
    /// Quit the application.
    Quit,
    /// Save state to the most-recent slot.
    SaveState,
    /// Load state from the most-recent slot.
    LoadState,
    /// Hold to rewind.
    Rewind,
    /// Reset (warm boot).
    Reset,
    /// Power cycle (cold boot).
    PowerCycle,
    /// Switch the status-bar `RetroAchievements` read-out between its short and
    /// long form (default `~`, i.e. `Backquote`). The name is historical: the
    /// key toggled the debugger overlay until v1.7.0 retired it.
    ToggleDebug,
    /// Open the `rfd` file dialog to load a different ROM (default `F12`).
    OpenRom,
    /// Toggle TAS movie recording (default `F6`). Start records from a
    /// fresh power-on; stop finishes the movie and saves a `.rnm` file.
    MovieRecordToggle,
    /// Toggle TAS movie playback (default `F7`). Start opens a `.rnm`
    /// file and replays it (overriding live input); stop returns control
    /// to live input.
    MoviePlayToggle,
    /// Branch the current playback into a new recording at the current
    /// frame (default `F8`): snapshots `nes` and begins a new movie from
    /// that save-state start point.
    MovieBranch,
    /// Cycle the inserted Famicom Disk System disk side (default `F9`):
    /// eject -> side 1 -> side 2 -> ... -> wrap. A no-op for non-FDS games.
    DiskSwap,
    /// Insert a Vs. System coin into acceptor #1 (default `F10`). The latch is
    /// cleared automatically after a few frames (the real ~40-70 ms window). A
    /// no-op for non-Vs. games.
    InsertCoin,
    /// v3.8.2 — restart the ghost race (default `BracketLeft`). Only during a race and
    /// right after one (`race::RaceHost::restart_loses_nothing`). Desktop only.
    RaceRestart,
    /// v3.8.2 — turn the ghost of the race off (default `BracketRight`). Desktop only.
    RaceGhostOff,
    /// v1.0.0 (BUG-2) — toggle borderless fullscreen (default `F11`).
    ToggleFullscreen,
    /// v1.0.0 — toggle the always-on menu bar (default `Ctrl+M` — but bound by
    /// keycode here, so the default is `KeyM`). Provides a keyboard path back
    /// to the menu bar after hiding it from the View menu.
    ToggleMenuBar,
    /// Hold to fast-forward (run unthrottled, audio muted) (default `Tab`).
    /// Like [`Rewind`](Self::Rewind), this emits on BOTH press and release so
    /// the run loop can transition between normal play and fast-forward; the
    /// caller reads the live state via [`InputState::fast_forward_held`].
    FastForward,
    /// Step exactly one frame while paused (default `Backslash`). Emitted on
    /// press only.
    FrameAdvance,
    /// v1.0.0 (UX3 BUG-1) — toggle pause/resume (default `Space`). The
    /// keyboard path to pause/resume that also guarantees an escape from a
    /// paused state if the menu-bar redraw edge is ever missed. Emitted on
    /// press only.
    TogglePause,
    /// v1.0.0 — step the emulation speed up one preset (default `Equal`, the
    /// `+`/`=` key). Emitted on press only.
    SpeedUp,
    /// v1.0.0 — step the emulation speed down one preset (default `Minus`).
    /// Emitted on press only.
    SpeedDown,
    /// v1.0.0 — reset the emulation speed to 100% (default `Digit0`). Emitted
    /// on press only.
    SpeedReset,
}

/// Keyboard layout resolved from the loaded [`InputConfig`].
#[derive(Debug, Clone)]
pub struct KeyBindings {
    /// `KeyCode -> button` for player 1.
    pub player1: HashMap<KeyCode, Buttons>,
    /// `KeyCode -> button` for player 2.
    pub player2: HashMap<KeyCode, Buttons>,
    /// `KeyCode -> button` for player 3 (v1.7.0, Four Score).
    pub player3: HashMap<KeyCode, Buttons>,
    /// `KeyCode -> button` for player 4 (v1.7.0, Four Score).
    pub player4: HashMap<KeyCode, Buttons>,
    /// `KeyCode -> action` for system bindings.
    pub system: HashMap<KeyCode, SysAction>,
    /// v3.5.0 (`FE-07`) — the expansion-device keys (microphone, Power Pad
    /// mat, Family BASIC keyboard), resolved from `[input.device_keys]`.
    pub devices: DeviceKeyMap,
}

/// v3.5.0 (`FE-07`) — the resolved expansion-device key layout.
///
/// Each slot holds the one host key bound to it, or `None` when it is
/// unbound (an empty string in the config) or its name is not a known key (a
/// warning is printed, as for the pad bindings). A host key may serve several
/// slots, and each slot is consulted on every key event, so two mat buttons
/// bound to one key press together; nothing is assumed to be one-to-one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceKeyMap {
    /// Power Pad / Family Trainer mat button `i + 1` (the `power_pad` mask's
    /// bit `i`, before the side-B remap).
    pub power_pad: [Option<KeyCode>; 12],
    /// The Famicom microphone's hold-to-talk key.
    pub microphone: Option<KeyCode>,
    /// Family BASIC keyboard matrix position `i` (`row * 8 + bit`, the index
    /// [`family_keyboard_index`] returns for the default layout).
    pub family_keyboard: [Option<KeyCode>; FAMILY_KEYBOARD_POSITIONS],
}

impl DeviceKeyMap {
    /// Resolve the configured names. A list shorter than its slot count leaves
    /// the missing slots unbound; extra entries are ignored.
    #[must_use]
    pub fn from_config(cfg: &crate::config::DeviceKeyBindings) -> Self {
        let resolve = |name: &str| -> Option<KeyCode> {
            if name.is_empty() {
                return None;
            }
            let code = parse_keycode(name);
            if code.is_none() {
                eprintln!("rustynes: unknown device keycode {name:?} in input config");
            }
            code
        };
        let mut power_pad = [None; 12];
        for (slot, name) in power_pad.iter_mut().zip(&cfg.power_pad) {
            *slot = resolve(name);
        }
        let mut family_keyboard = [None; FAMILY_KEYBOARD_POSITIONS];
        for (slot, name) in family_keyboard.iter_mut().zip(&cfg.family_keyboard) {
            *slot = resolve(name);
        }
        Self {
            power_pad,
            microphone: resolve(&cfg.microphone),
            family_keyboard,
        }
    }
}

impl Default for KeyBindings {
    fn default() -> Self {
        Self::from_config(&InputConfig::default())
    }
}

/// Whether `name` is the key of a button or of a system action other than the race's two,
/// which came later and yield. Those of the Family BASIC keyboard, which has most keys,
/// do not count.
#[cfg(not(target_arch = "wasm32"))]
fn in_use(cfg: &InputConfig, name: &str) -> bool {
    let Some(key) = parse_keycode(name) else {
        return false;
    };
    // Every field by its name: a new one has to be decided on.
    let SystemBindings {
        quit,
        save_state,
        load_state,
        rewind,
        reset,
        power_cycle,
        debug_overlay,
        open_rom,
        movie_record,
        movie_play,
        movie_branch,
        disk_swap,
        insert_coin,
        race_restart: _,
        race_ghost_off: _,
        fullscreen,
        toggle_menu_bar,
        fast_forward,
        frame_advance,
        pause,
        speed_up,
        speed_down,
        speed_reset,
    } = &cfg.system;
    let system = [
        quit,
        save_state,
        load_state,
        rewind,
        reset,
        power_cycle,
        debug_overlay,
        open_rom,
        movie_record,
        movie_play,
        movie_branch,
        disk_swap,
        insert_coin,
        fullscreen,
        toggle_menu_bar,
        fast_forward,
        frame_advance,
        pause,
        speed_up,
        speed_down,
        speed_reset,
    ];
    let pads = [&cfg.player1, &cfg.player2, &cfg.player3, &cfg.player4];
    let pads = pads.into_iter().flat_map(|p| {
        [
            &p.up, &p.down, &p.left, &p.right, &p.a, &p.b, &p.select, &p.start,
        ]
    });
    let devices = &cfg.device_keys;
    pads.chain(system)
        .chain(&devices.power_pad)
        .chain([&devices.microphone])
        .any(|other| parse_keycode(other) == Some(key))
}

/// The keys that restart a race and turn its ghost off, for the game and for the windows
/// that list them: `None` for one that has yielded.
///
/// These came after people had chosen their keys (v3.8.2). So where one of the two is left
/// at its default and that key is in use for something, it stays that, and the race has the
/// window's buttons or the key it is given in the settings. The other of the two counts as
/// well if it was given that key. A key the player chose never yields: two such are bound
/// as any two system keys are, and the later one gets it.
#[cfg(not(target_arch = "wasm32"))]
#[must_use]
pub fn race_keys(cfg: &InputConfig) -> [Option<&str>; 2] {
    let ours = SystemBindings::default();
    let defaults = [&ours.race_restart, &ours.race_ghost_off];
    let keys = [&cfg.system.race_restart, &cfg.system.race_ghost_off];
    std::array::from_fn(|i| {
        let (key, other) = (keys[i], keys[1 - i]);
        let taken = || {
            in_use(cfg, key) || parse_keycode(key).is_some_and(|k| parse_keycode(other) == Some(k))
        };
        (key != defaults[i] || !taken()).then_some(key.as_str())
    })
}

impl KeyBindings {
    /// Build from a parsed [`InputConfig`]. Bindings whose string doesn't
    /// match a known [`KeyCode`] are silently dropped (a `eprintln!` warns
    /// about each one so the user can spot typos).
    #[must_use]
    pub fn from_config(cfg: &InputConfig) -> Self {
        let player1 = pad_to_map(&cfg.player1);
        let player2 = pad_to_map(&cfg.player2);
        let player3 = pad_to_map(&cfg.player3);
        let player4 = pad_to_map(&cfg.player4);
        let mut system = HashMap::new();
        try_bind(&mut system, &cfg.system.quit, SysAction::Quit);
        try_bind(&mut system, &cfg.system.save_state, SysAction::SaveState);
        try_bind(&mut system, &cfg.system.load_state, SysAction::LoadState);
        try_bind(&mut system, &cfg.system.rewind, SysAction::Rewind);
        try_bind(&mut system, &cfg.system.reset, SysAction::Reset);
        try_bind(&mut system, &cfg.system.power_cycle, SysAction::PowerCycle);
        try_bind(
            &mut system,
            &cfg.system.debug_overlay,
            SysAction::ToggleDebug,
        );
        try_bind(&mut system, &cfg.system.open_rom, SysAction::OpenRom);
        try_bind(
            &mut system,
            &cfg.system.movie_record,
            SysAction::MovieRecordToggle,
        );
        try_bind(
            &mut system,
            &cfg.system.movie_play,
            SysAction::MoviePlayToggle,
        );
        try_bind(
            &mut system,
            &cfg.system.movie_branch,
            SysAction::MovieBranch,
        );
        try_bind(&mut system, &cfg.system.disk_swap, SysAction::DiskSwap);
        try_bind(&mut system, &cfg.system.insert_coin, SysAction::InsertCoin);
        try_bind(
            &mut system,
            &cfg.system.fullscreen,
            SysAction::ToggleFullscreen,
        );
        try_bind(
            &mut system,
            &cfg.system.toggle_menu_bar,
            SysAction::ToggleMenuBar,
        );
        try_bind(
            &mut system,
            &cfg.system.fast_forward,
            SysAction::FastForward,
        );
        try_bind(
            &mut system,
            &cfg.system.frame_advance,
            SysAction::FrameAdvance,
        );
        try_bind(&mut system, &cfg.system.pause, SysAction::TogglePause);
        try_bind(&mut system, &cfg.system.speed_up, SysAction::SpeedUp);
        try_bind(&mut system, &cfg.system.speed_down, SysAction::SpeedDown);
        try_bind(&mut system, &cfg.system.speed_reset, SysAction::SpeedReset);
        let devices = DeviceKeyMap::from_config(&cfg.device_keys);
        // The browser has no races, and nothing there would answer.
        #[cfg(not(target_arch = "wasm32"))]
        {
            let race = [SysAction::RaceRestart, SysAction::RaceGhostOff];
            for (key, action) in race_keys(cfg).into_iter().zip(race) {
                if let Some(key) = key {
                    try_bind(&mut system, key, action);
                }
            }
        }
        Self {
            player1,
            player2,
            player3,
            player4,
            system,
            devices,
        }
    }
}

/// Gamepad layout resolved from a [`GamepadBindings`] config section.
///
/// Holds a `gilrs::Button -> Buttons` lookup plus the analog-stick
/// deadzone. Built per player; the live [`InputState`] consults the map
/// for the pad currently assigned to that player.
#[derive(Debug, Clone)]
pub struct GamepadMap {
    /// `gilrs::Button -> NES button`. Unbound / `Button::Unknown`
    /// entries are simply absent.
    buttons: HashMap<gilrs::Button, Buttons>,
    /// Left-stick deflection past which an axis counts as a D-pad press.
    deadzone: f32,
}

impl Default for GamepadMap {
    fn default() -> Self {
        Self::from_config(&GamepadBindings::default_xbox())
    }
}

impl GamepadMap {
    /// Build from a parsed [`GamepadBindings`]. Bindings whose string
    /// doesn't match a known `gilrs::Button` are dropped (a warning is
    /// printed so the user can spot typos), mirroring [`KeyBindings`].
    #[must_use]
    pub fn from_config(cfg: &GamepadBindings) -> Self {
        let mut buttons = HashMap::new();
        bind_pad(&mut buttons, &cfg.up, Buttons::UP);
        bind_pad(&mut buttons, &cfg.down, Buttons::DOWN);
        bind_pad(&mut buttons, &cfg.left, Buttons::LEFT);
        bind_pad(&mut buttons, &cfg.right, Buttons::RIGHT);
        bind_pad(&mut buttons, &cfg.a, Buttons::A);
        bind_pad(&mut buttons, &cfg.b, Buttons::B);
        bind_pad(&mut buttons, &cfg.select, Buttons::SELECT);
        bind_pad(&mut buttons, &cfg.start, Buttons::START);
        Self {
            buttons,
            deadzone: cfg.axis_deadzone.clamp(0.05, 0.95),
        }
    }

    /// Look up the NES button bound to a `gilrs::Button`. Returns `None`
    /// for unbound buttons (and always for `Button::Unknown`, which is
    /// never inserted).
    #[must_use]
    pub fn lookup(&self, btn: gilrs::Button) -> Option<Buttons> {
        self.buttons.get(&btn).copied()
    }

    /// The configured analog-stick deadzone.
    #[must_use]
    pub const fn deadzone(&self) -> f32 {
        self.deadzone
    }
}

fn bind_pad(m: &mut HashMap<gilrs::Button, Buttons>, name: &str, btn: Buttons) {
    match parse_gamepad_button(name) {
        Some(code) if code != gilrs::Button::Unknown => {
            m.insert(code, btn);
        }
        _ => eprintln!("rustynes: unknown gamepad button {name:?} in input config"),
    }
}

/// Resolve all four per-player [`GamepadMap`]s from an [`InputConfig`]
/// (v1.7.0). Players 3/4 only matter when Four Score is enabled, but the
/// maps are always built so a live toggle needs no reload.
fn gamepad_maps_from_config(cfg: &InputConfig) -> [GamepadMap; MAX_PADS] {
    [
        GamepadMap::from_config(&cfg.gamepad1),
        GamepadMap::from_config(&cfg.gamepad2),
        GamepadMap::from_config(&cfg.gamepad3),
        GamepadMap::from_config(&cfg.gamepad4),
    ]
}

fn pad_to_map(b: &PadBindings) -> HashMap<KeyCode, Buttons> {
    let mut m = HashMap::new();
    bind_button(&mut m, &b.up, Buttons::UP);
    bind_button(&mut m, &b.down, Buttons::DOWN);
    bind_button(&mut m, &b.left, Buttons::LEFT);
    bind_button(&mut m, &b.right, Buttons::RIGHT);
    bind_button(&mut m, &b.a, Buttons::A);
    bind_button(&mut m, &b.b, Buttons::B);
    bind_button(&mut m, &b.select, Buttons::SELECT);
    bind_button(&mut m, &b.start, Buttons::START);
    m
}

fn bind_button(m: &mut HashMap<KeyCode, Buttons>, name: &str, btn: Buttons) {
    if let Some(code) = parse_keycode(name) {
        m.insert(code, btn);
    } else {
        eprintln!("rustynes: unknown keycode {name:?} in input config");
    }
}

fn try_bind(m: &mut HashMap<KeyCode, SysAction>, name: &str, action: SysAction) {
    if let Some(code) = parse_keycode(name) {
        m.insert(code, action);
    } else {
        eprintln!("rustynes: unknown system keycode {name:?} in input config");
    }
}

/// Translate a legacy winit-0.29 `VirtualKeyCode` Debug name into the
/// equivalent winit-0.30 `KeyCode` Debug name. Returns `None` when the
/// input is not a recognized legacy name (the caller then tries it as a
/// current `KeyCode` name directly).
///
/// Background (v1.3.1 regression fix): `Config::migrate_legacy` renamed
/// the legacy `[input.keyboard_pN]` sections to `[input.playerN]` but
/// carried the keycode *string values* over verbatim. Those values are
/// old winit-0.29 `VirtualKeyCode` Debug names (`Up`, `Z`, `Return`,
/// `RShift`, single letters, ...), which the winit-0.30 `KeyCode` schema
/// does not recognize — so every migrated binding hit the "unknown
/// keycode" path and input went dead. Accepting the legacy names as
/// aliases here repairs an already-migrated on-disk config with no manual
/// user action. Current `KeyCode` names are checked first in
/// [`parse_keycode`], so this never shadows a valid current name.
///
/// Covers the winit 0.29 → 0.30 keyboard-API rename
/// (`VirtualKeyCode` → `KeyCode`): the common keys the frontend's
/// defaults and the legacy schema used.
#[must_use]
#[allow(clippy::too_many_lines)]
fn legacy_keycode_alias(name: &str) -> Option<&'static str> {
    Some(match name {
        // Arrows: bare direction -> Arrow*.
        "Up" => "ArrowUp",
        "Down" => "ArrowDown",
        "Left" => "ArrowLeft",
        "Right" => "ArrowRight",
        // Letters: bare single letter -> Key*.
        "A" => "KeyA",
        "B" => "KeyB",
        "C" => "KeyC",
        "D" => "KeyD",
        "E" => "KeyE",
        "F" => "KeyF",
        "G" => "KeyG",
        "H" => "KeyH",
        "I" => "KeyI",
        "J" => "KeyJ",
        "K" => "KeyK",
        "L" => "KeyL",
        "M" => "KeyM",
        "N" => "KeyN",
        "O" => "KeyO",
        "P" => "KeyP",
        "Q" => "KeyQ",
        "R" => "KeyR",
        "S" => "KeyS",
        "T" => "KeyT",
        "U" => "KeyU",
        "V" => "KeyV",
        "W" => "KeyW",
        "X" => "KeyX",
        "Y" => "KeyY",
        "Z" => "KeyZ",
        // Digits: bare digit or winit-0.29 `Key0`..`Key9` -> Digit*.
        // (winit 0.29 named the number row `Key1`..`Key0`; winit 0.30
        // uses `Digit1`..`Digit0`. Both spellings are aliased.)
        "0" | "Key0" => "Digit0",
        "1" | "Key1" => "Digit1",
        "2" | "Key2" => "Digit2",
        "3" | "Key3" => "Digit3",
        "4" | "Key4" => "Digit4",
        "5" | "Key5" => "Digit5",
        "6" | "Key6" => "Digit6",
        "7" | "Key7" => "Digit7",
        "8" | "Key8" => "Digit8",
        "9" | "Key9" => "Digit9",
        // Modifiers / named keys renamed in winit 0.30.
        "Return" => "Enter",
        "LShift" => "ShiftLeft",
        "RShift" => "ShiftRight",
        "LControl" => "ControlLeft",
        "RControl" => "ControlRight",
        "LAlt" => "AltLeft",
        "RAlt" => "AltRight",
        "LWin" => "SuperLeft",
        "RWin" => "SuperRight",
        "Back" => "Backspace",
        "Capital" => "CapsLock",
        "Grave" => "Backquote",
        "Apostrophe" => "Quote",
        // winit 0.29 numpad names were `Numpad0`..`Numpad9` (unchanged in
        // 0.30) — no alias needed, they fall through to `parse_keycode`.
        _ => return None,
    })
}

/// Parse a `KeyCode` name (the `Debug` representation, e.g. `"ArrowUp"`,
/// `"KeyZ"`, `"F5"`). Returns `None` for unknown names.
///
/// Current winit-0.30 `KeyCode` Debug names are matched first; if the
/// name is not a current name, it is retried through the legacy
/// winit-0.29 `VirtualKeyCode` alias table (`legacy_keycode_alias`) so a
/// pre-v1.3.1 config (migrated structurally but carrying legacy value
/// strings) still resolves. Current names always take precedence.
///
/// Only the keycodes the frontend cares about are handled — adding new
/// ones is a one-line match-arm extension.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn parse_keycode(name: &str) -> Option<KeyCode> {
    Some(match name {
        // Letters
        "KeyA" => KeyCode::KeyA,
        "KeyB" => KeyCode::KeyB,
        "KeyC" => KeyCode::KeyC,
        "KeyD" => KeyCode::KeyD,
        "KeyE" => KeyCode::KeyE,
        "KeyF" => KeyCode::KeyF,
        "KeyG" => KeyCode::KeyG,
        "KeyH" => KeyCode::KeyH,
        "KeyI" => KeyCode::KeyI,
        "KeyJ" => KeyCode::KeyJ,
        "KeyK" => KeyCode::KeyK,
        "KeyL" => KeyCode::KeyL,
        "KeyM" => KeyCode::KeyM,
        "KeyN" => KeyCode::KeyN,
        "KeyO" => KeyCode::KeyO,
        "KeyP" => KeyCode::KeyP,
        "KeyQ" => KeyCode::KeyQ,
        "KeyR" => KeyCode::KeyR,
        "KeyS" => KeyCode::KeyS,
        "KeyT" => KeyCode::KeyT,
        "KeyU" => KeyCode::KeyU,
        "KeyV" => KeyCode::KeyV,
        "KeyW" => KeyCode::KeyW,
        "KeyX" => KeyCode::KeyX,
        "KeyY" => KeyCode::KeyY,
        "KeyZ" => KeyCode::KeyZ,
        // Digits (top row)
        "Digit0" => KeyCode::Digit0,
        "Digit1" => KeyCode::Digit1,
        "Digit2" => KeyCode::Digit2,
        "Digit3" => KeyCode::Digit3,
        "Digit4" => KeyCode::Digit4,
        "Digit5" => KeyCode::Digit5,
        "Digit6" => KeyCode::Digit6,
        "Digit7" => KeyCode::Digit7,
        "Digit8" => KeyCode::Digit8,
        "Digit9" => KeyCode::Digit9,
        // Function keys
        "F1" => KeyCode::F1,
        "F2" => KeyCode::F2,
        "F3" => KeyCode::F3,
        "F4" => KeyCode::F4,
        "F5" => KeyCode::F5,
        "F6" => KeyCode::F6,
        "F7" => KeyCode::F7,
        "F8" => KeyCode::F8,
        "F9" => KeyCode::F9,
        "F10" => KeyCode::F10,
        "F11" => KeyCode::F11,
        "F12" => KeyCode::F12,
        // Arrows
        "ArrowUp" => KeyCode::ArrowUp,
        "ArrowDown" => KeyCode::ArrowDown,
        "ArrowLeft" => KeyCode::ArrowLeft,
        "ArrowRight" => KeyCode::ArrowRight,
        // Modifiers
        "ShiftLeft" => KeyCode::ShiftLeft,
        "ShiftRight" => KeyCode::ShiftRight,
        "ControlLeft" => KeyCode::ControlLeft,
        "ControlRight" => KeyCode::ControlRight,
        "AltLeft" => KeyCode::AltLeft,
        "AltRight" => KeyCode::AltRight,
        "SuperLeft" => KeyCode::SuperLeft,
        "SuperRight" => KeyCode::SuperRight,
        // Punctuation / whitespace
        "Space" => KeyCode::Space,
        "Enter" => KeyCode::Enter,
        "Tab" => KeyCode::Tab,
        "Backspace" => KeyCode::Backspace,
        "Escape" => KeyCode::Escape,
        "CapsLock" => KeyCode::CapsLock,
        "Comma" => KeyCode::Comma,
        "Period" => KeyCode::Period,
        "Slash" => KeyCode::Slash,
        "Backslash" => KeyCode::Backslash,
        "Semicolon" => KeyCode::Semicolon,
        "Quote" => KeyCode::Quote,
        "Backquote" => KeyCode::Backquote,
        "Minus" => KeyCode::Minus,
        "Equal" => KeyCode::Equal,
        "BracketLeft" => KeyCode::BracketLeft,
        "BracketRight" => KeyCode::BracketRight,
        // Numpad (a few common ones)
        "Numpad0" => KeyCode::Numpad0,
        "Numpad1" => KeyCode::Numpad1,
        "Numpad2" => KeyCode::Numpad2,
        "Numpad3" => KeyCode::Numpad3,
        "Numpad4" => KeyCode::Numpad4,
        "Numpad5" => KeyCode::Numpad5,
        "Numpad6" => KeyCode::Numpad6,
        "Numpad7" => KeyCode::Numpad7,
        "Numpad8" => KeyCode::Numpad8,
        "Numpad9" => KeyCode::Numpad9,
        // Not a current `KeyCode` name — retry it as a legacy winit-0.29
        // `VirtualKeyCode` name (repairs pre-v1.3.1 migrated configs).
        // Recurse exactly once: `legacy_keycode_alias` only ever yields a
        // current name, so the second `parse_keycode` cannot re-alias.
        other => return legacy_keycode_alias(other).and_then(parse_keycode),
    })
}

/// Canonicalize a keycode name string to its current winit-0.30
/// `KeyCode` Debug spelling.
///
/// If `name` is already a current name (or an unrecognized name), it is
/// returned unchanged; if it is a legacy winit-0.29 `VirtualKeyCode`
/// name, the current equivalent is returned. Used by
/// `Config::migrate_legacy` so freshly-migrated config files are written
/// with clean canonical names (`ArrowUp`, `KeyZ`, ...) rather than the
/// legacy spellings — `parse_keycode` accepts both, so this is cosmetic,
/// but it keeps on-disk files current.
#[must_use]
pub fn canonical_keycode_name(name: &str) -> String {
    // A current name is left as-is; a legacy name maps to its current
    // spelling. An unrecognized name passes through unchanged (the
    // migration shouldn't silently drop unknown values).
    if parse_keycode(name).is_some() {
        legacy_keycode_alias(name).map_or_else(|| name.to_owned(), ToOwned::to_owned)
    } else {
        name.to_owned()
    }
}

/// Parse a `gilrs::Button` name into the matching button.
///
/// The name is the button's `Debug` representation, e.g. `"South"`,
/// `"DPadUp"`, `"Start"`. Returns `None` for unknown names; `"Unknown"`
/// parses to `Button::Unknown` (a caller should treat that as unbound —
/// `GamepadMap::from_config` drops it).
///
/// Mirrors [`parse_keycode`]: only the buttons the frontend can bind are
/// enumerated, so an unrecognized string is rejected rather than
/// silently mapping to `Unknown`.
#[must_use]
pub fn parse_gamepad_button(name: &str) -> Option<gilrs::Button> {
    use gilrs::Button;
    Some(match name {
        "South" => Button::South,
        "East" => Button::East,
        "North" => Button::North,
        "West" => Button::West,
        "C" => Button::C,
        "Z" => Button::Z,
        "LeftTrigger" => Button::LeftTrigger,
        "LeftTrigger2" => Button::LeftTrigger2,
        "RightTrigger" => Button::RightTrigger,
        "RightTrigger2" => Button::RightTrigger2,
        "Select" => Button::Select,
        "Start" => Button::Start,
        "Mode" => Button::Mode,
        "LeftThumb" => Button::LeftThumb,
        "RightThumb" => Button::RightThumb,
        "DPadUp" => Button::DPadUp,
        "DPadDown" => Button::DPadDown,
        "DPadLeft" => Button::DPadLeft,
        "DPadRight" => Button::DPadRight,
        "Unknown" => Button::Unknown,
        _ => return None,
    })
}

/// Canonicalize a `gilrs::Button` name to its `Debug` spelling.
///
/// A recognized name is returned as the canonical static string; an
/// unrecognized name passes through unchanged (so a rebind UI write
/// never silently drops a value). Used when persisting a rebound pad
/// button to keep on-disk names canonical.
#[must_use]
pub fn canonical_gamepad_button_name(name: &str) -> String {
    parse_gamepad_button(name).map_or_else(|| name.to_owned(), |b| format!("{b:?}"))
}

/// Number of distinct physical gamepads (and players) the frontend can
/// drive. Two by default; up to four with the Four Score adapter.
const MAX_PADS: usize = 4;

/// Which player a freshly-seen physical gamepad is assigned to. The
/// first distinct `gilrs::GamepadId` seen drives player 1; the second
/// distinct id drives player 2; the third / fourth drive players 3 / 4
/// (Four Score, v1.7.0); further pads are ignored. Per-device assignment
/// keeps four players on four pads without a device-picker UI.
///
/// Keyed by the pad's `usize` identity (`usize::from(gilrs::GamepadId)`)
/// rather than the opaque `GamepadId` itself: gilrs offers no constructor
/// for an id, so keying by its integer form is what lets the unit tests
/// drive connect / disconnect cycles without hardware.
#[derive(Debug, Clone, Default)]
struct PadAssignment {
    /// Pad identities assigned to players 0..=3, in first-seen order. A
    /// `None` slot is still free.
    ids: [Option<usize>; MAX_PADS],
}

impl PadAssignment {
    /// Resolve a pad identity to a player index (0..=3), assigning the
    /// next free port on first sight. Returns `None` once all four ports
    /// are taken by other devices.
    fn player_for(&mut self, id: usize) -> Option<usize> {
        if let Some(i) = self.ids.iter().position(|&slot| slot == Some(id)) {
            return Some(i);
        }
        let free = self.ids.iter().position(Option::is_none)?;
        self.ids[free] = Some(id);
        Some(free)
    }

    /// Free the port held by pad `id` (on disconnect), returning the player
    /// index it drove, or `None` if it held no port. The freed port goes to
    /// the next pad seen, so a pad that reconnects before another one appears
    /// gets its old port back.
    fn release(&mut self, id: usize) -> Option<usize> {
        let player = self.ids.iter().position(|&slot| slot == Some(id))?;
        self.ids[player] = None;
        Some(player)
    }
}

/// Live input state — keyboard held buttons + gamepad held buttons +
/// system-key triggers.
///
/// The gamepad's held buttons live in separate per-player fields;
/// `player1()`..`player4()` return the **union** of keyboard and pad so
/// any binding (keyboard or pad) wakes the corresponding NES bit. P3/P4
/// (v1.7.0, Four Score) are inert unless the adapter is enabled in the
/// app, which decides whether to push them to `nes.set_buttons(2/3, ..)`.
// Independent held-key flags (rewind, fast-forward, microphone) plus one
// mirrored setting (opposing directions), not the states of one machine.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone)]
pub struct InputState {
    /// Currently-held keyboard buttons, indexed by player (0..=3).
    keyboard_buttons: [Buttons; MAX_PADS],
    /// Currently-held gamepad buttons, indexed by player (0..=3).
    gamepad_buttons: [Buttons; MAX_PADS],
    /// Currently-held analog-stick D-pad bits, indexed by player. Kept
    /// separate from the digital pad bits so a stick recentering past
    /// the deadzone clears only the stick contribution.
    gamepad_axis: [Buttons; MAX_PADS],
    /// Resolved keyboard bindings.
    bindings: KeyBindings,
    /// Resolved per-player gamepad maps (0..=3).
    gamepad_maps: [GamepadMap; MAX_PADS],
    /// Which physical pad drives which player.
    pad_assignment: PadAssignment,
    /// `true` while the rewind key is held.
    rewind_held: bool,
    /// `true` while the fast-forward key is held.
    fast_forward_held: bool,
    /// v1.1.0 beta.1 (T-110-B1) — Power Pad mat button mask (bit `i` = mat
    /// button `i+1`, 0..=11), driven by [`POWER_PAD_KEYS`]. Only consumed when a
    /// Power Pad is the configured player-2 expansion device.
    power_pad: u16,
    /// v1.3.0 Workstream F1 — Konami Hyper Shot button mask (bit 0 = P1 Run,
    /// 1 = P1 Jump, 2 = P2 Run, 3 = P2 Jump), driven by
    /// [`KONAMI_HYPER_SHOT_KEYS`]. Only consumed when a Konami Hyper Shot is the
    /// configured expansion device.
    konami_hyper_shot: u8,
    /// v1.3.0 Workstream F1 — Bandai Hyper Shot sensor mask (bits 0..=3 = the
    /// A=0 group, bits 4..=7 = the A=1 group), driven by
    /// [`BANDAI_HYPER_SHOT_KEYS`]. Only consumed when a Bandai Hyper Shot is the
    /// configured expansion device.
    bandai_hyper_shot: u8,
    /// v3.7.4 (IN-4) — the Network Controller's extra keys held (bit `i` =
    /// report bit `8 + i`), driven by [`NETWORK_CONTROLLER_KEYS`]. Only
    /// consumed when the Network Controller is the configured device.
    network_keys: u16,
    /// v2.2.0 "Capstone" — Famicom built-in microphone (read on `$4016` bit 2),
    /// held while [`MICROPHONE_KEY`] is down. Tracked unconditionally; the core
    /// only surfaces it when driven, so `false` (default) keeps `$4016`
    /// byte-identical.
    microphone: bool,
    /// v2.9.2 (audit AUD-08) — mirror of
    /// [`InputConfig::allow_opposing_directions`]: when `false` (the default)
    /// [`Self::player`] and [`Self::clean_directions`] apply neutral SOCD
    /// cleaning. Refreshed by [`Self::reload_bindings`].
    allow_opposing_directions: bool,
}

/// Neutral SOCD (simultaneous opposing cardinal directions) cleaning.
///
/// Up + Down together become neither, and Left + Right together become
/// neither. Every other bit, including a lone direction, passes through
/// untouched.
///
/// A real NES pad's D-pad is one rocking cross, so it cannot report both
/// halves of an axis at once; a keyboard, hitbox or worn third-party pad can,
/// and games that never expected the combination misbehave on it (walking
/// through walls, corrupted movement state). "Neutral" is the conservative
/// resolution: it never invents a direction the player is not holding, and it
/// treats the two axes independently, so Up + Left + Right reads as Up.
///
/// Applied only to live physical input (see
/// [`InputConfig::allow_opposing_directions`]); recorded, scripted and
/// remote input never pass through here.
#[must_use]
pub const fn socd_neutral(b: Buttons) -> Buttons {
    let mut out = b.bits();
    let vertical = Buttons::UP.bits() | Buttons::DOWN.bits();
    let horizontal = Buttons::LEFT.bits() | Buttons::RIGHT.bits();
    if out & vertical == vertical {
        out &= !vertical;
    }
    if out & horizontal == horizontal {
        out &= !horizontal;
    }
    Buttons::from_bits_truncate(out)
}

/// v1.1.0 beta.1 (T-110-B1) — default keyboard mapping for the 12 Power Pad mat
/// buttons (mat button `i+1` ⇒ index `i`): a left-hand 3×4 grid `1 2 3 4` /
/// `Q W E R` / `A S D F`.
///
/// The DEFAULT mat keys; rebindable since v3.5.0 (`[input.device_keys]`,
/// [`DeviceKeyMap`]). Deliberately avoids the
/// `P1` keys (arrows / `Z` `X` / Enter / `RShift`) and the system bindings — in
/// particular `0` `-` `=`, which are the default speed controls. The overlap
/// with the `P2` controller keys (`WASD` / `Q` `E`) is harmless: a Power Pad
/// replaces the `P2` controller, so those `P2` bits are ignored while it is the
/// active port-2 device.
pub const POWER_PAD_KEYS: [KeyCode; 12] = [
    KeyCode::Digit1,
    KeyCode::Digit2,
    KeyCode::Digit3,
    KeyCode::Digit4,
    KeyCode::KeyQ,
    KeyCode::KeyW,
    KeyCode::KeyE,
    KeyCode::KeyR,
    KeyCode::KeyA,
    KeyCode::KeyS,
    KeyCode::KeyD,
    KeyCode::KeyF,
];

/// v1.3.0 Workstream F1 — default keyboard mapping for the 4 Konami Hyper Shot
/// buttons (index = bit: 0 = P1 Run, 1 = P1 Jump, 2 = P2 Run, 3 = P2 Jump).
///
/// `G`/`H` drive player 1 (Run/Jump), `J`/`K` drive player 2. Fixed for now
/// (rebindable is a follow-up); chosen to avoid the P1/P2 controller + system
/// keys. Only consumed when the Konami Hyper Shot is the active expansion device,
/// so any overlap with other device keys is harmless.
pub const KONAMI_HYPER_SHOT_KEYS: [KeyCode; 4] =
    [KeyCode::KeyG, KeyCode::KeyH, KeyCode::KeyJ, KeyCode::KeyK];

/// v1.3.0 Workstream F1 — default keyboard mapping for the 8 Bandai Hyper Shot
/// (Exciting Boxing punching-bag) sensors.
///
/// Indices 0..=3 are the A=0 group (Left Hook, Move Right, Move Left, Right
/// Hook); 4..=7 the A=1 group (Left Jab, Body, Right Jab, Straight). A 2×4
/// cluster `1 2 3 4` / `5 6 7 8`.
///
/// Fixed for now; only consumed when the Bandai Hyper Shot is the active
/// expansion device.
pub const BANDAI_HYPER_SHOT_KEYS: [KeyCode; 8] = [
    KeyCode::Digit1,
    KeyCode::Digit2,
    KeyCode::Digit3,
    KeyCode::Digit4,
    KeyCode::Digit5,
    KeyCode::Digit6,
    KeyCode::Digit7,
    KeyCode::Digit8,
];

/// v3.7.4 (IN-4) — default keys for the Famicom Network Controller's keypad.
///
/// The 16 extra report bits, as `(key, bit)` with `bit` counted from the
/// first extra bit (report bit 8): the numeric keypad's `0`-`9`, then `*` (Multiply),
/// `#` (Divide), `.` (Decimal), `C` (Subtract), and End-of-Communication
/// (Enter). Bit 14 is the report's always-0 bit and has no key. Fixed for
/// now; only consumed when the Network Controller is the active device.
pub const NETWORK_CONTROLLER_KEYS: [(KeyCode, u8); 15] = [
    (KeyCode::Numpad0, 0),
    (KeyCode::Numpad1, 1),
    (KeyCode::Numpad2, 2),
    (KeyCode::Numpad3, 3),
    (KeyCode::Numpad4, 4),
    (KeyCode::Numpad5, 5),
    (KeyCode::Numpad6, 6),
    (KeyCode::Numpad7, 7),
    (KeyCode::Numpad8, 8),
    (KeyCode::Numpad9, 9),
    (KeyCode::NumpadMultiply, 10),
    (KeyCode::NumpadDivide, 11),
    (KeyCode::NumpadDecimal, 12),
    (KeyCode::NumpadSubtract, 13),
    (KeyCode::NumpadEnter, 15),
];

/// Default hold-to-talk key for the Famicom built-in microphone (v2.2.0).
///
/// The microphone is read on `$4016` bit 2; games such as *Zelda* (Pols Voice)
/// and *Kid Icarus* poll it. The DEFAULT key; rebindable since v3.5.0
/// (`[input.device_keys] microphone`, [`DeviceKeyMap`]).
///
/// v2.7.3 (frontend audit DESK-02): `N`, not `M`. `M` is also the menu-bar
/// toggle, so holding it to speak flipped the menu on every press.
/// `config::tests::no_two_default_bindings_share_a_key` keeps this key off
/// every default pad and system binding.
pub const MICROPHONE_KEY: KeyCode = KeyCode::KeyN;

/// v1.2.0 Workstream D — the number of Family BASIC keyboard matrix
/// positions: `9` rows x `2` column-halves x `4` switches.
pub const FAMILY_KEYBOARD_POSITIONS: usize = 72;

/// v1.2.0 Workstream D — the DEFAULT host key for each Family BASIC keyboard
/// matrix position, in position order (position `i` = element `i`).
///
/// The Famicom Family BASIC keyboard is a `9 x 8` switch matrix (`9` rows x
/// `2` column-halves x `4` switches = 72 key positions). We expose the matrix
/// as a flat 0..72 linear index (`row * 8 + bit`, `bit` 0..=3 = column-half 0,
/// 4..=7 = column-half 1; see [`rustynes_core::FamilyKeyboardState`]). Rather
/// than reproduce the exact (and partly undocumented) Japanese-layout switch
/// positions, this is a **direct passthrough**: the host PC key is mapped to a
/// matrix position so typing on the host drives the emulated keyboard. The
/// position assignment is arbitrary-but-stable (it only has to be one-to-one):
/// letters A-Z (0..26), digits 0-9 (26..36), then control / punctuation keys.
/// Positions 58..72 have no default key.
///
/// v3.5.0 (`FE-07`): these are the defaults of a rebindable layout
/// (`[input.device_keys] family_keyboard`, [`DeviceKeyMap`]); until v3.5.0 the
/// table lived inside [`family_keyboard_index`]'s `match` and could not be
/// changed. A faithful per-key positional layout is still a follow-up; with the
/// layout rebindable, a player can now build one.
pub const FAMILY_KEYBOARD_DEFAULT_KEYS: [KeyCode; 58] = [
    KeyCode::KeyA,
    KeyCode::KeyB,
    KeyCode::KeyC,
    KeyCode::KeyD,
    KeyCode::KeyE,
    KeyCode::KeyF,
    KeyCode::KeyG,
    KeyCode::KeyH,
    KeyCode::KeyI,
    KeyCode::KeyJ,
    KeyCode::KeyK,
    KeyCode::KeyL,
    KeyCode::KeyM,
    KeyCode::KeyN,
    KeyCode::KeyO,
    KeyCode::KeyP,
    KeyCode::KeyQ,
    KeyCode::KeyR,
    KeyCode::KeyS,
    KeyCode::KeyT,
    KeyCode::KeyU,
    KeyCode::KeyV,
    KeyCode::KeyW,
    KeyCode::KeyX,
    KeyCode::KeyY,
    KeyCode::KeyZ,
    KeyCode::Digit0,
    KeyCode::Digit1,
    KeyCode::Digit2,
    KeyCode::Digit3,
    KeyCode::Digit4,
    KeyCode::Digit5,
    KeyCode::Digit6,
    KeyCode::Digit7,
    KeyCode::Digit8,
    KeyCode::Digit9,
    KeyCode::Space,
    KeyCode::Enter,
    KeyCode::Backspace,
    KeyCode::Minus,
    KeyCode::Equal,
    KeyCode::BracketLeft,
    KeyCode::BracketRight,
    KeyCode::Semicolon,
    KeyCode::Quote,
    KeyCode::Comma,
    KeyCode::Period,
    KeyCode::Slash,
    KeyCode::Backslash,
    KeyCode::ShiftLeft,
    KeyCode::ShiftRight,
    KeyCode::ControlLeft,
    KeyCode::Tab,
    KeyCode::ArrowUp,
    KeyCode::ArrowDown,
    KeyCode::ArrowLeft,
    KeyCode::ArrowRight,
    KeyCode::Escape,
];

/// The DEFAULT Family BASIC keyboard matrix position for a host key.
///
/// Its index in [`FAMILY_KEYBOARD_DEFAULT_KEYS`], or `None` for a key with no
/// default position (it falls through to the controller / system handling). The live
/// layout, which the player may have rebound, is
/// [`InputState::family_keyboard_positions`].
#[must_use]
pub fn family_keyboard_index(code: KeyCode) -> Option<usize> {
    FAMILY_KEYBOARD_DEFAULT_KEYS.iter().position(|&k| k == code)
}

impl InputState {
    /// New state with the supplied keyboard + gamepad bindings.
    #[must_use]
    pub fn new(bindings: KeyBindings, gamepad_maps: [GamepadMap; MAX_PADS]) -> Self {
        Self {
            keyboard_buttons: [Buttons::empty(); MAX_PADS],
            gamepad_buttons: [Buttons::empty(); MAX_PADS],
            gamepad_axis: [Buttons::empty(); MAX_PADS],
            bindings,
            gamepad_maps,
            pad_assignment: PadAssignment::default(),
            rewind_held: false,
            fast_forward_held: false,
            power_pad: 0,
            konami_hyper_shot: 0,
            bandai_hyper_shot: 0,
            network_keys: 0,
            microphone: false,
            allow_opposing_directions: false,
        }
    }

    /// Build from a parsed [`InputConfig`] (keyboard + all four gamepad
    /// maps).
    #[must_use]
    pub fn from_config(cfg: &InputConfig) -> Self {
        let mut s = Self::new(KeyBindings::from_config(cfg), gamepad_maps_from_config(cfg));
        s.allow_opposing_directions = cfg.allow_opposing_directions;
        s
    }

    /// Rebuild the keyboard + gamepad maps from a (possibly edited)
    /// [`InputConfig`], so an in-app rebind takes effect immediately.
    ///
    /// Every button held through a remappable binding is released, since its
    /// release would be looked up in the new map; the pad-to-player
    /// assignment and the left stick's deflection (its mapping is fixed) are
    /// preserved.
    pub fn reload_bindings(&mut self, cfg: &InputConfig) {
        // v3.5.1: release everything held through a map this call replaces.
        // A key held across a rebind would otherwise stay held for good, its
        // release no longer mapping to the position its press set (Antigravity
        // on #624). The same holds for a gamepad button (`gamepad_maps` is
        // rebuilt below) and the Rewind / Fast-forward hold keys
        // (`bindings.system`), which the first fix missed (Antigravity on
        // #630). The next press re-establishes what is really down.
        self.keyboard_buttons = [Buttons::empty(); MAX_PADS];
        self.gamepad_buttons = [Buttons::empty(); MAX_PADS];
        self.rewind_held = false;
        self.fast_forward_held = false;
        self.power_pad = 0;
        self.konami_hyper_shot = 0;
        self.bandai_hyper_shot = 0;
        self.network_keys = 0;
        self.microphone = false;
        self.bindings = KeyBindings::from_config(cfg);
        self.gamepad_maps = gamepad_maps_from_config(cfg);
        self.allow_opposing_directions = cfg.allow_opposing_directions;
    }

    /// Apply the configured SOCD policy to a live-input mask: [`socd_neutral`]
    /// unless [`InputConfig::allow_opposing_directions`] is set. For callers
    /// that fold another live source (the on-screen pad, browser touch or
    /// Gamepad API) onto [`Self::player`]'s output, so the combination is
    /// cleaned too. Idempotent.
    #[must_use]
    pub const fn clean_directions(&self, b: Buttons) -> Buttons {
        if self.allow_opposing_directions {
            b
        } else {
            socd_neutral(b)
        }
    }

    /// [`Self::clean_directions`] over all four ports' masks.
    #[must_use]
    pub fn clean_all_directions(&self, ports: [Buttons; MAX_PADS]) -> [Buttons; MAX_PADS] {
        ports.map(|b| self.clean_directions(b))
    }

    /// v3.5.0 (`FE-07`) — the Family BASIC keyboard matrix positions the
    /// live layout binds to `code` (usually zero or one; several when the
    /// player bound one host key to more than one position).
    pub fn family_keyboard_positions(&self, code: KeyCode) -> impl Iterator<Item = usize> + '_ {
        self.bindings
            .devices
            .family_keyboard
            .iter()
            .enumerate()
            .filter(move |(_, k)| **k == Some(code))
            .map(|(i, _)| i)
    }

    /// Default bindings (matches the legacy hardcoded layout).
    //
    // Used by the unit tests; the binary always goes through
    // [`Self::from_config`] with config-loaded bindings.
    #[must_use]
    pub fn with_defaults() -> Self {
        Self::from_config(&InputConfig::default())
    }

    /// Currently-held buttons for `player` (0..=3): keyboard OR gamepad
    /// OR stick, with opposing directions cleaned per
    /// [`Self::clean_directions`] (AUD-08). The union is formed first, so an
    /// opposition split across two sources is caught. Out-of-range indices
    /// return [`Buttons::empty`].
    #[must_use]
    pub fn player(&self, player: usize) -> Buttons {
        if player >= MAX_PADS {
            return Buttons::empty();
        }
        self.clean_directions(
            self.keyboard_buttons[player]
                | self.gamepad_buttons[player]
                | self.gamepad_axis[player],
        )
    }

    /// v1.1.0 beta.1 (T-110-B1) — the current Power Pad mat button mask
    /// (bit `i` = mat button `i+1`). Fed to the device only when a Power Pad is
    /// the configured player-2 expansion device.
    #[must_use]
    pub const fn power_pad(&self) -> u16 {
        self.power_pad
    }

    /// v1.3.0 Workstream F1 — the current Konami Hyper Shot button mask (bit 0 =
    /// P1 Run, 1 = P1 Jump, 2 = P2 Run, 3 = P2 Jump). Fed to the device only
    /// when a Konami Hyper Shot is the configured expansion device.
    #[must_use]
    pub const fn konami_hyper_shot(&self) -> u8 {
        self.konami_hyper_shot
    }

    /// v1.3.0 Workstream F1 — the current Bandai Hyper Shot sensor mask (bits
    /// 0..=3 = A=0 group, 4..=7 = A=1 group). Fed to the device only when a
    /// Bandai Hyper Shot is the configured expansion device.
    #[must_use]
    pub const fn bandai_hyper_shot(&self) -> u8 {
        self.bandai_hyper_shot
    }

    /// v3.7.4 (IN-4) — the Network Controller's extra keys held (bit `i` =
    /// report bit `8 + i`).
    #[must_use]
    pub const fn network_keys(&self) -> u16 {
        self.network_keys
    }

    /// v2.2.0 "Capstone" — whether the Famicom microphone hold-to-talk key
    /// ([`MICROPHONE_KEY`]) is currently held. Fed to the core each frame via
    /// `Nes::set_microphone`; `false` (default) keeps `$4016` byte-identical.
    #[must_use]
    pub const fn microphone(&self) -> bool {
        self.microphone
    }

    /// Currently-held player-1 buttons (keyboard OR gamepad OR stick).
    #[must_use]
    pub fn player1(&self) -> Buttons {
        self.player(0)
    }

    /// Currently-held player-2 buttons (keyboard OR gamepad OR stick).
    #[must_use]
    pub fn player2(&self) -> Buttons {
        self.player(1)
    }

    /// Currently-held player-3 buttons (v1.7.0, Four Score).
    #[must_use]
    pub fn player3(&self) -> Buttons {
        self.player(2)
    }

    /// Currently-held player-4 buttons (v1.7.0, Four Score).
    #[must_use]
    pub fn player4(&self) -> Buttons {
        self.player(3)
    }

    /// Apply a `gilrs` event from a specific connected gamepad. The pad
    /// is routed to the player it's assigned to (first pad → P1, second
    /// → P2) and its config-driven map consulted. Button presses set
    /// digital bits; left-stick deflection past the deadzone drives the
    /// D-pad.
    pub fn handle_gamepad_event(&mut self, id: gilrs::GamepadId, event: &gilrs::EventType) {
        self.handle_pad_event(usize::from(id), event);
    }

    /// [`Self::handle_gamepad_event`] keyed by the pad's integer identity
    /// (`usize::from(GamepadId)`), so the assignment logic is unit-testable
    /// without a physical device.
    fn handle_pad_event(&mut self, id: usize, event: &gilrs::EventType) {
        // AUD-07 (v2.9.2 full audit): a disconnected pad sends no release
        // events, so drop every bit it held and free its port. Handled before
        // `player_for`, which would otherwise hand an unknown pad's disconnect
        // a port of its own.
        if matches!(event, gilrs::EventType::Disconnected) {
            if let Some(player) = self.pad_assignment.release(id) {
                self.gamepad_buttons[player] = Buttons::empty();
                self.gamepad_axis[player] = Buttons::empty();
            }
            return;
        }
        let Some(player) = self.pad_assignment.player_for(id) else {
            return;
        };
        match *event {
            gilrs::EventType::ButtonPressed(btn, _) => self.set_gamepad_button(player, btn, true),
            gilrs::EventType::ButtonReleased(btn, _) => self.set_gamepad_button(player, btn, false),
            gilrs::EventType::AxisChanged(axis, value, _) => {
                self.set_gamepad_axis(player, axis, value);
            }
            _ => {}
        }
    }

    /// Mark a specific gamepad button as pressed or released for a
    /// player. Pure helper exposed for unit tests; the `gilrs` event
    /// glue funnels through here.
    pub fn set_gamepad_button(&mut self, player: usize, btn: gilrs::Button, pressed: bool) {
        let Some(slot) = self.gamepad_buttons.get_mut(player) else {
            return;
        };
        if let Some(nes_btn) = self.gamepad_maps[player].lookup(btn) {
            slot.set(nes_btn, pressed);
        }
    }

    /// Apply a left-analog-stick axis change for a player: any
    /// deflection past the configured deadzone latches the matching
    /// D-pad bit (and clears the opposite one); recentering clears both.
    /// Only `LeftStickX` / `LeftStickY` are mapped — the right stick and
    /// the dedicated D-pad axes are ignored here (the D-pad arrives as
    /// `Button::DPad*` events). `Axis::Unknown` is ignored.
    pub fn set_gamepad_axis(&mut self, player: usize, axis: gilrs::Axis, value: f32) {
        let Some(slot) = self.gamepad_axis.get_mut(player) else {
            return;
        };
        let dz = self.gamepad_maps[player].deadzone();
        match axis {
            gilrs::Axis::LeftStickX => {
                slot.set(Buttons::LEFT, value <= -dz);
                slot.set(Buttons::RIGHT, value >= dz);
            }
            gilrs::Axis::LeftStickY => {
                // gilrs reports +Y up, -Y down.
                slot.set(Buttons::UP, value >= dz);
                slot.set(Buttons::DOWN, value <= -dz);
            }
            _ => {}
        }
    }

    /// `true` while the rewind key is held.
    #[must_use]
    pub const fn rewind_held(&self) -> bool {
        self.rewind_held
    }

    /// `true` while the fast-forward key is held.
    #[must_use]
    pub const fn fast_forward_held(&self) -> bool {
        self.fast_forward_held
    }

    /// v1.5.0 "Lens" Workstream I2 — apply a winit keyboard event to the
    /// **system bindings only** (never the per-player NES controller maps).
    ///
    /// This is the global-hotkey path used when egui *consumed* the key event
    /// (e.g. `Tab`, which egui claims for focus navigation, or any key while a
    /// menu is dropped). Routing those through [`Self::handle_key`] would also
    /// drive an NES button if the key happened to be controller-bound; this
    /// method updates only the held-key state (rewind / fast-forward) and the
    /// system action map, so a global hotkey like Fast Forward (`Tab`) or Frame
    /// Advance (`\`) still fires while the menu bar has Tab focus, without ever
    /// leaking into the emulated controller. The caller must still suppress this
    /// when a text field genuinely has keyboard focus (see `app.rs`).
    ///
    /// Returns the same `Some(action)` contract as [`Self::handle_key`] for
    /// system keys (held keys emit on both edges; others on press).
    pub fn handle_system_key(
        &mut self,
        key: PhysicalKey,
        state: ElementState,
    ) -> Option<SysAction> {
        let PhysicalKey::Code(code) = key else {
            return None;
        };
        let pressed = state == ElementState::Pressed;
        if let Some(&action) = self.bindings.system.get(&code) {
            if action == SysAction::Rewind {
                self.rewind_held = pressed;
                return Some(SysAction::Rewind);
            }
            if action == SysAction::FastForward {
                self.fast_forward_held = pressed;
                return Some(SysAction::FastForward);
            }
            if pressed {
                return Some(action);
            }
        }
        None
    }

    /// Apply a winit keyboard event. Returns `Some(action)` for system
    /// keys (`Quit`, `SaveState`, `LoadState`, `Reset`, `PowerCycle`) on
    /// press, and always returns `Some(SysAction::Rewind)` for the rewind
    /// key on either press or release (the caller distinguishes via
    /// [`Self::rewind_held`]).
    pub fn handle_key(&mut self, key: PhysicalKey, state: ElementState) -> Option<SysAction> {
        let PhysicalKey::Code(code) = key else {
            return None;
        };
        let pressed = state == ElementState::Pressed;

        // Per-player keyboard button bits (P1..P4). A single key can be
        // bound on more than one player; each map is consulted.
        for (player, map) in [
            &self.bindings.player1,
            &self.bindings.player2,
            &self.bindings.player3,
            &self.bindings.player4,
        ]
        .into_iter()
        .enumerate()
        {
            if let Some(btn) = map.get(&code).copied() {
                self.keyboard_buttons[player].set(btn, pressed);
            }
        }

        // v1.1.0 beta.1 (T-110-B1) — Power Pad mat buttons. Tracked
        // unconditionally; only consumed when a Power Pad is attached. v3.5.0
        // (`FE-07`): the keys are the configured ones, and every mat button
        // bound to this key follows it.
        for (i, slot) in self.bindings.devices.power_pad.iter().enumerate() {
            if *slot == Some(code) {
                let bit = 1u16 << i;
                if pressed {
                    self.power_pad |= bit;
                } else {
                    self.power_pad &= !bit;
                }
            }
        }

        // v1.3.0 Workstream F1 — Konami / Bandai Hyper Shot masks (fixed default
        // keys). Tracked unconditionally; only consumed when the matching device
        // is the active expansion device, so the no-device path is byte-identical.
        if let Some(i) = KONAMI_HYPER_SHOT_KEYS.iter().position(|&k| k == code) {
            let bit = 1u8 << i;
            if pressed {
                self.konami_hyper_shot |= bit;
            } else {
                self.konami_hyper_shot &= !bit;
            }
        }
        if let Some(i) = BANDAI_HYPER_SHOT_KEYS.iter().position(|&k| k == code) {
            let bit = 1u8 << i;
            if pressed {
                self.bandai_hyper_shot |= bit;
            } else {
                self.bandai_hyper_shot &= !bit;
            }
        }
        // v3.7.4 (IN-4) — the Network Controller's keypad, tracked the same
        // way.
        if let Some(&(_, b)) = NETWORK_CONTROLLER_KEYS.iter().find(|(k, _)| *k == code) {
            let bit = 1u16 << b;
            if pressed {
                self.network_keys |= bit;
            } else {
                self.network_keys &= !bit;
            }
        }

        // v2.2.0 "Capstone" — Famicom microphone hold-to-talk key. Tracked
        // unconditionally; the core only surfaces it on $4016.D2 when driven, so
        // the no-mic path stays byte-identical.
        // v3.5.0 (`FE-07`): the configured key.
        if self.bindings.devices.microphone == Some(code) {
            self.microphone = pressed;
        }

        // System actions. Rewind is special: emit on both press and
        // release so the run loop can transition between forward play
        // and step-back.
        if let Some(&action) = self.bindings.system.get(&code) {
            if action == SysAction::Rewind {
                self.rewind_held = pressed;
                return Some(SysAction::Rewind);
            }
            // Fast-forward is a held key like rewind: track the live state and
            // emit on both edges so the caller can publish the change at once.
            if action == SysAction::FastForward {
                self.fast_forward_held = pressed;
                return Some(SysAction::FastForward);
            }
            if pressed {
                return Some(action);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn microphone_key_tracks_hold_state() {
        let mut s = InputState::with_defaults();
        assert!(!s.microphone(), "mic released by default");
        let (k, e) = down(MICROPHONE_KEY);
        s.handle_key(k, e);
        assert!(s.microphone(), "mic key down -> held");
        let (k, e) = up(MICROPHONE_KEY);
        s.handle_key(k, e);
        assert!(!s.microphone(), "mic key up -> released");
    }

    fn down(code: KeyCode) -> (PhysicalKey, ElementState) {
        (PhysicalKey::Code(code), ElementState::Pressed)
    }
    fn up(code: KeyCode) -> (PhysicalKey, ElementState) {
        (PhysicalKey::Code(code), ElementState::Released)
    }

    #[test]
    fn dpad_keys_map_to_dpad_bits() {
        let mut s = InputState::with_defaults();
        let (k, e) = down(KeyCode::ArrowUp);
        s.handle_key(k, e);
        assert!(s.player1().contains(Buttons::UP));
        let (k, e) = down(KeyCode::ArrowLeft);
        s.handle_key(k, e);
        assert!(s.player1().contains(Buttons::LEFT));
        let (k, e) = up(KeyCode::ArrowUp);
        s.handle_key(k, e);
        assert!(!s.player1().contains(Buttons::UP));
        assert!(s.player1().contains(Buttons::LEFT));
    }

    /// AUD-08 (v2.9.2 full audit): with the default config, opposing
    /// directions held on the keyboard cancel to neutral, per axis, and the
    /// rest of the pad is untouched.
    #[test]
    fn opposing_keys_cancel_to_neutral_by_default() {
        let mut s = InputState::with_defaults();
        for key in [
            KeyCode::ArrowLeft,
            KeyCode::ArrowRight,
            KeyCode::ArrowUp,
            KeyCode::KeyZ,
        ] {
            let (k, e) = down(key);
            s.handle_key(k, e);
        }
        assert_eq!(
            s.player1(),
            Buttons::UP | Buttons::A,
            "Left + Right cancel; Up and A stay"
        );
        let (k, e) = down(KeyCode::ArrowDown);
        s.handle_key(k, e);
        assert_eq!(s.player1(), Buttons::A, "Up + Down cancel too");
        // Releasing one side restores the other.
        let (k, e) = up(KeyCode::ArrowRight);
        s.handle_key(k, e);
        assert_eq!(s.player1(), Buttons::LEFT | Buttons::A);
    }

    /// AUD-08: the opposition is judged on the combined live mask, so a
    /// direction on the keyboard and its opposite on a pad (or its stick)
    /// cancel as well.
    #[test]
    fn opposing_directions_across_sources_cancel() {
        use gilrs::{Axis, Button};
        let mut s = InputState::with_defaults();
        let (k, e) = down(KeyCode::ArrowLeft);
        s.handle_key(k, e);
        s.set_gamepad_button(0, Button::DPadRight, true);
        assert!(s.player1().is_empty(), "keyboard Left + pad Right");
        s.set_gamepad_button(0, Button::DPadRight, false);
        s.set_gamepad_axis(0, Axis::LeftStickX, 0.9);
        assert!(s.player1().is_empty(), "keyboard Left + stick Right");
        // A mask folded in from another live source is cleaned the same way.
        assert_eq!(
            s.clean_directions(Buttons::UP | Buttons::DOWN | Buttons::B),
            Buttons::B
        );
        // ...on every port (`App::frame_inputs` cleans the folded array).
        let opposed = Buttons::LEFT | Buttons::RIGHT | Buttons::START;
        assert_eq!(s.clean_all_directions([opposed; 4]), [Buttons::START; 4]);
    }

    /// AUD-08: the opt-out passes the raw combination through, and the
    /// setting follows a live config reload.
    #[test]
    fn allow_opposing_directions_passes_both_through() {
        let mut cfg = InputConfig {
            allow_opposing_directions: true,
            ..InputConfig::default()
        };
        let mut s = InputState::from_config(&cfg);
        for key in [KeyCode::ArrowLeft, KeyCode::ArrowRight] {
            let (k, e) = down(key);
            s.handle_key(k, e);
        }
        assert_eq!(s.player1(), Buttons::LEFT | Buttons::RIGHT);
        assert_eq!(
            s.clean_directions(Buttons::UP | Buttons::DOWN),
            Buttons::UP | Buttons::DOWN
        );
        cfg.allow_opposing_directions = false;
        s.reload_bindings(&cfg);
        // The reload releases held keys, so press both again: an empty mask
        // must come from the cleaning, not from nothing being held.
        for key in [KeyCode::ArrowLeft, KeyCode::ArrowRight] {
            let (k, e) = down(key);
            s.handle_key(k, e);
        }
        assert!(s.player1().is_empty(), "reload re-enables cleaning");
        assert_eq!(
            s.clean_directions(Buttons::UP | Buttons::DOWN),
            Buttons::empty()
        );
    }

    /// AUD-08: `socd_neutral` over every 8-bit mask: opposites never survive,
    /// non-direction bits never change, and a mask with no opposition is
    /// returned unchanged (so ordinary play is bit-identical).
    #[test]
    fn socd_neutral_is_exhaustively_correct() {
        let ud = Buttons::UP | Buttons::DOWN;
        let lr = Buttons::LEFT | Buttons::RIGHT;
        for bits in 0..=u8::MAX {
            let b = Buttons::from_bits_truncate(bits);
            let c = socd_neutral(b);
            assert!(!c.contains(ud) && !c.contains(lr), "{b:?} -> {c:?}");
            assert_eq!(
                c - ud - lr,
                b - ud - lr,
                "non-direction bits changed for {b:?}"
            );
            if !b.contains(ud) && !b.contains(lr) {
                assert_eq!(c, b, "an unopposed mask must pass through");
            }
            if b.contains(ud) {
                assert!(!c.intersects(ud), "{b:?}: both vertical bits drop");
            } else {
                assert_eq!(c & ud, b & ud);
            }
            if b.contains(lr) {
                assert!(!c.intersects(lr), "{b:?}: both horizontal bits drop");
            } else {
                assert_eq!(c & lr, b & lr);
            }
        }
    }

    #[test]
    fn ab_start_select_map_correctly() {
        let mut s = InputState::with_defaults();
        for (key, want) in [
            (KeyCode::KeyZ, Buttons::A),
            (KeyCode::KeyX, Buttons::B),
            (KeyCode::Enter, Buttons::START),
            (KeyCode::ShiftRight, Buttons::SELECT),
        ] {
            let (k, e) = down(key);
            s.handle_key(k, e);
            assert!(s.player1().contains(want), "{key:?} -> {want:?}");
        }
        assert_eq!(
            s.player1(),
            Buttons::A | Buttons::B | Buttons::START | Buttons::SELECT
        );
    }

    #[test]
    fn unmapped_key_returns_none() {
        let mut s = InputState::with_defaults();
        let before = s.player1();
        // Pick a key that isn't bound by default. KeyG is currently
        // unmapped in the default layout.
        let (k, e) = down(KeyCode::KeyG);
        assert_eq!(s.handle_key(k, e), None);
        assert_eq!(s.player1(), before);
    }

    #[test]
    fn debug_overlay_key_returns_toggle_action() {
        // `~` maps to `ToggleDebug`, which since v1.7.0 switches the
        // status-bar RetroAchievements read-out (it toggled the debugger
        // overlay in Sprint 5-3, before that overlay was retired).
        let mut s = InputState::with_defaults();
        let (k, e) = down(KeyCode::Backquote);
        assert_eq!(s.handle_key(k, e), Some(SysAction::ToggleDebug));
    }

    #[test]
    fn esc_returns_quit() {
        let mut s = InputState::with_defaults();
        let (k, e) = down(KeyCode::Escape);
        assert_eq!(s.handle_key(k, e), Some(SysAction::Quit));
    }

    #[test]
    fn rewind_press_and_release_track_state() {
        let mut s = InputState::with_defaults();
        assert!(!s.rewind_held());
        let (k, e) = down(KeyCode::F5);
        assert_eq!(s.handle_key(k, e), Some(SysAction::Rewind));
        assert!(s.rewind_held());
        let (k, e) = up(KeyCode::F5);
        assert_eq!(s.handle_key(k, e), Some(SysAction::Rewind));
        assert!(!s.rewind_held());
    }

    // ---- v1.5.0 "Lens" Workstream I2 — global-hotkey path smoke tests ----

    #[test]
    fn system_key_resolves_fast_forward_and_frame_advance() {
        // The two keys the maintainer reported dead: `Tab` (Fast Forward, a held
        // key) and `\` (Frame Advance, a press action). `handle_system_key` is
        // the path used when egui consumed the key (e.g. Tab focus nav), so it
        // must still resolve the system action.
        let mut s = InputState::with_defaults();
        assert!(!s.fast_forward_held());
        // Tab -> FastForward, held-state tracked on both edges.
        assert_eq!(
            s.handle_system_key(PhysicalKey::Code(KeyCode::Tab), ElementState::Pressed),
            Some(SysAction::FastForward)
        );
        assert!(s.fast_forward_held());
        assert_eq!(
            s.handle_system_key(PhysicalKey::Code(KeyCode::Tab), ElementState::Released),
            Some(SysAction::FastForward)
        );
        assert!(!s.fast_forward_held());
        // Backslash -> FrameAdvance (press only).
        assert_eq!(
            s.handle_system_key(PhysicalKey::Code(KeyCode::Backslash), ElementState::Pressed),
            Some(SysAction::FrameAdvance)
        );
        // Release of a non-held system key emits nothing.
        assert_eq!(
            s.handle_system_key(
                PhysicalKey::Code(KeyCode::Backslash),
                ElementState::Released
            ),
            None
        );
    }

    #[test]
    fn system_key_never_drives_nes_controller() {
        // The global-hotkey path must NOT leak into the emulated controller even
        // for a key that is also controller-bound — otherwise a key under a
        // dropped menu / focused widget would still move the player.
        let mut s = InputState::with_defaults();
        // `Z` is P1 A by default. Through the system-only path it must change no
        // controller bits and resolve to no system action.
        assert_eq!(
            s.handle_system_key(PhysicalKey::Code(KeyCode::KeyZ), ElementState::Pressed),
            None
        );
        assert!(
            s.player1().is_empty(),
            "system path must not set NES buttons"
        );
    }

    #[test]
    fn player2_default_bindings_drive_p2_buttons() {
        // Defaults: P2 uses WASD + Q/E + P/R (R since v2.7.3; it was L).
        let mut s = InputState::with_defaults();
        for (key, want) in [
            (KeyCode::KeyW, Buttons::UP),
            (KeyCode::KeyQ, Buttons::A),
            (KeyCode::KeyE, Buttons::B),
            (KeyCode::KeyP, Buttons::START),
            (KeyCode::KeyR, Buttons::SELECT),
        ] {
            let (k, e) = down(key);
            s.handle_key(k, e);
            assert!(s.player2().contains(want), "P2 {key:?} -> {want:?}");
        }
        // P1 button state must NOT pick up P2-only keys.
        assert!(!s.player1().contains(Buttons::A));
    }

    #[test]
    fn save_load_bindings_default_to_function_keys() {
        let mut s = InputState::with_defaults();
        assert_eq!(
            s.handle_key(down(KeyCode::F1).0, down(KeyCode::F1).1),
            Some(SysAction::SaveState)
        );
        assert_eq!(
            s.handle_key(down(KeyCode::F4).0, down(KeyCode::F4).1),
            Some(SysAction::LoadState)
        );
        assert_eq!(
            s.handle_key(down(KeyCode::F2).0, down(KeyCode::F2).1),
            Some(SysAction::Reset)
        );
        assert_eq!(
            s.handle_key(down(KeyCode::F3).0, down(KeyCode::F3).1),
            Some(SysAction::PowerCycle)
        );
    }

    #[test]
    fn movie_bindings_default_to_function_keys() {
        // v1.4.0 Sprint 4.2: F6 record toggle, F7 play toggle, F8 branch.
        let mut s = InputState::with_defaults();
        assert_eq!(
            s.handle_key(down(KeyCode::F6).0, down(KeyCode::F6).1),
            Some(SysAction::MovieRecordToggle)
        );
        assert_eq!(
            s.handle_key(down(KeyCode::F7).0, down(KeyCode::F7).1),
            Some(SysAction::MoviePlayToggle)
        );
        assert_eq!(
            s.handle_key(down(KeyCode::F8).0, down(KeyCode::F8).1),
            Some(SysAction::MovieBranch)
        );
    }

    #[test]
    fn disk_swap_binding_defaults_to_f9() {
        // v2.2.0: F9 cycles the FDS disk side.
        let mut s = InputState::with_defaults();
        assert_eq!(
            s.handle_key(down(KeyCode::F9).0, down(KeyCode::F9).1),
            Some(SysAction::DiskSwap)
        );
    }

    /// The race's keys take none that somebody uses: an older file knows nothing of them,
    /// and what it says goes on. A key chosen for the race is the player's word like any.
    #[test]
    fn the_race_keys_yield_to_what_is_bound_already() {
        let bound = |cfg: &InputConfig, key| {
            let keys = KeyBindings::from_config(cfg);
            keys.system.get(&key).copied()
        };
        let (left, right) = (KeyCode::BracketLeft, KeyCode::BracketRight);
        let cfg = InputConfig::default();
        assert_eq!(bound(&cfg, left), Some(SysAction::RaceRestart));
        assert_eq!(bound(&cfg, right), Some(SysAction::RaceGhostOff));
        let mut cfg = InputConfig::default();
        cfg.system.save_state = "BracketLeft".into();
        cfg.player2.a = "BracketRight".into();
        assert_eq!(bound(&cfg, left), Some(SysAction::SaveState));
        assert_eq!(bound(&cfg, right), None, "a button, and nothing else");
        assert_eq!(race_keys(&cfg), [None, None], "and the windows say so");
        let mut cfg = InputConfig::default();
        cfg.device_keys.microphone = "BracketLeft".into();
        cfg.device_keys.power_pad[3] = "BracketRight".into();
        assert_eq!((bound(&cfg, left), bound(&cfg, right)), (None, None));
        cfg.system.race_restart = "Semicolon".into();
        assert_eq!(
            bound(&cfg, KeyCode::Semicolon),
            Some(SysAction::RaceRestart)
        );
        assert_eq!(race_keys(&cfg), [Some("Semicolon"), None]);
        let cfg = InputConfig::default();
        let ours = [Some("BracketLeft"), Some("BracketRight")];
        assert_eq!(race_keys(&cfg), ours);
    }

    /// One of the two given the other's default: the one that was chosen gets it. Both given
    /// one key: the later gets it, as with any two, and both are shown as they were given.
    #[test]
    fn a_race_key_yields_to_the_other_ones_choice() {
        let with = |restart: &str, off: &str| {
            let mut cfg = InputConfig::default();
            cfg.system.race_restart = restart.into();
            cfg.system.race_ghost_off = off.into();
            let keys = KeyBindings::from_config(&cfg);
            let bound = |key| keys.system.get(&key).copied();
            let bound = [KeyCode::BracketLeft, KeyCode::BracketRight].map(bound);
            (race_keys(&cfg).map(|k| k.map(str::to_owned)), bound)
        };
        let (left, right) = ("BracketLeft", "BracketRight");
        let some = |k: &str| Some(k.to_owned());
        let (restart, off) = (Some(SysAction::RaceRestart), Some(SysAction::RaceGhostOff));
        assert_eq!(with(right, right), ([some(right), None], [None, restart]));
        assert_eq!(with(left, left), ([None, some(left)], [off, None]));
        let swapped = ([some(right), some(left)], [off, restart]);
        assert_eq!(with(right, left), swapped);
        let (shown, _) = with("Semicolon", "Semicolon");
        assert_eq!(shown, [some("Semicolon"), some("Semicolon")]);
        let mut cfg = InputConfig::default();
        cfg.system.race_restart = "Semicolon".into();
        cfg.system.race_ghost_off = "Semicolon".into();
        let keys = KeyBindings::from_config(&cfg);
        assert_eq!(keys.system.get(&KeyCode::Semicolon).copied(), off);
    }

    #[test]
    fn insert_coin_binding_defaults_to_f10() {
        // v2.5.0: F10 inserts a Vs. System coin.
        let mut s = InputState::with_defaults();
        assert_eq!(
            s.handle_key(down(KeyCode::F10).0, down(KeyCode::F10).1),
            Some(SysAction::InsertCoin)
        );
    }

    #[test]
    fn gamepad_button_default_xbox_mapping() {
        use gilrs::Button;
        // The default-config map reproduces the legacy hardcoded layout.
        let map = GamepadMap::default();
        assert_eq!(map.lookup(Button::South), Some(Buttons::A));
        assert_eq!(map.lookup(Button::West), Some(Buttons::B));
        assert_eq!(map.lookup(Button::Start), Some(Buttons::START));
        assert_eq!(map.lookup(Button::Select), Some(Buttons::SELECT));
        assert_eq!(map.lookup(Button::DPadUp), Some(Buttons::UP));
        assert_eq!(map.lookup(Button::DPadDown), Some(Buttons::DOWN));
        assert_eq!(map.lookup(Button::DPadLeft), Some(Buttons::LEFT));
        assert_eq!(map.lookup(Button::DPadRight), Some(Buttons::RIGHT));
        // Unmapped: triggers, sticks, North/East face buttons.
        assert_eq!(map.lookup(Button::North), None);
        assert_eq!(map.lookup(Button::East), None);
        assert_eq!(map.lookup(Button::LeftTrigger), None);
    }

    #[test]
    fn gamepad_press_release_drives_player1_state() {
        use gilrs::Button;
        let mut s = InputState::with_defaults();
        s.set_gamepad_button(0, Button::South, true);
        assert!(s.player1().contains(Buttons::A));
        s.set_gamepad_button(0, Button::South, false);
        assert!(!s.player1().contains(Buttons::A));
    }

    #[test]
    fn gamepad_and_keyboard_are_or_ed_into_player1() {
        use gilrs::Button;
        // Press keyboard Z (=A) and gamepad South (=A); release one;
        // player1 should still report A while the other is held.
        let mut s = InputState::with_defaults();
        let (k, e) = down(KeyCode::KeyZ);
        s.handle_key(k, e);
        s.set_gamepad_button(0, Button::South, true);
        assert!(s.player1().contains(Buttons::A));
        let (k, e) = up(KeyCode::KeyZ);
        s.handle_key(k, e);
        // Keyboard released, gamepad still held -> A bit still asserted.
        assert!(s.player1().contains(Buttons::A));
        s.set_gamepad_button(0, Button::South, false);
        assert!(!s.player1().contains(Buttons::A));
    }

    #[test]
    fn rebound_gamepad_button_takes_effect_after_reload() {
        use gilrs::Button;
        // Default: North is unmapped, East is unmapped, A=South.
        let mut cfg = InputConfig::default();
        let mut s = InputState::from_config(&cfg);
        s.set_gamepad_button(0, Button::North, true);
        assert!(
            !s.player1().contains(Buttons::A),
            "North unbound by default"
        );
        // Rebind A to North and reload — the new binding must apply live.
        cfg.gamepad1.a = "North".into();
        s.reload_bindings(&cfg);
        s.set_gamepad_button(0, Button::North, true);
        assert!(s.player1().contains(Buttons::A));
    }

    #[test]
    fn left_stick_past_deadzone_drives_dpad() {
        use gilrs::Axis;
        let mut s = InputState::with_defaults();
        // Below the 0.5 deadzone: no D-pad.
        s.set_gamepad_axis(0, Axis::LeftStickX, 0.3);
        assert!(!s.player1().contains(Buttons::RIGHT));
        // Past it: RIGHT latches.
        s.set_gamepad_axis(0, Axis::LeftStickX, 0.9);
        assert!(s.player1().contains(Buttons::RIGHT));
        assert!(!s.player1().contains(Buttons::LEFT));
        // Swing the other way: LEFT, not RIGHT.
        s.set_gamepad_axis(0, Axis::LeftStickX, -0.9);
        assert!(s.player1().contains(Buttons::LEFT));
        assert!(!s.player1().contains(Buttons::RIGHT));
        // Recenter clears both.
        s.set_gamepad_axis(0, Axis::LeftStickX, 0.0);
        assert!(!s.player1().contains(Buttons::LEFT));
        assert!(!s.player1().contains(Buttons::RIGHT));
        // +Y is up, -Y is down (gilrs convention).
        s.set_gamepad_axis(0, Axis::LeftStickY, 0.9);
        assert!(s.player1().contains(Buttons::UP));
        s.set_gamepad_axis(0, Axis::LeftStickY, -0.9);
        assert!(s.player1().contains(Buttons::DOWN));
        assert!(!s.player1().contains(Buttons::UP));
    }

    #[test]
    fn two_pads_drive_independent_players() {
        use gilrs::Button;
        // `gilrs::GamepadId` can't be constructed in a unit test (it's
        // crate-private), so this exercises the player-indexed helpers
        // that `handle_gamepad_event` funnels through once it has
        // resolved an id to a player via `PadAssignment`.
        let mut s = InputState::with_defaults();
        s.set_gamepad_button(0, Button::Start, true);
        s.set_gamepad_button(1, Button::Start, true);
        assert!(s.player1().contains(Buttons::START));
        assert!(s.player2().contains(Buttons::START));
        // Releasing P1 leaves P2 held.
        s.set_gamepad_button(0, Button::Start, false);
        assert!(!s.player1().contains(Buttons::START));
        assert!(s.player2().contains(Buttons::START));
    }

    #[test]
    fn pad_assignment_starts_empty() {
        // `PadAssignment` itself is unit-testable with synthetic indices
        // via the public-in-module helper... but `GamepadId` is opaque.
        // Instead verify the assignment logic directly is exercised by
        // the event handler's `player_for` returning 0..=3 then None.
        // (Construction of `GamepadId` is not possible here; the logic is
        // covered structurally by the per-player helper tests below.)
        let a = PadAssignment::default();
        assert!(a.ids.iter().all(Option::is_none));
    }

    /// AUD-07 (v2.9.2 full audit): unplugging a pad mid-press must release
    /// every NES bit it held — digital buttons AND stick directions — instead
    /// of leaving them latched on the console forever.
    #[test]
    fn pad_disconnect_releases_held_buttons() {
        use gilrs::{Axis, Button, EventType};
        let mut s = InputState::with_defaults();
        // Pad 7 appears and is assigned P1; it holds A and the stick left.
        s.handle_pad_event(7, &EventType::Connected);
        s.set_gamepad_button(0, Button::South, true);
        s.set_gamepad_axis(0, Axis::LeftStickX, -0.9);
        assert!(s.player1().contains(Buttons::A | Buttons::LEFT));

        s.handle_pad_event(7, &EventType::Disconnected);
        assert!(
            s.player1().is_empty(),
            "a disconnected pad left {:?} held",
            s.player1()
        );
    }

    /// AUD-07: a disconnected pad must free its port. gilrs gives a
    /// different device (a different UUID) a NEW id, so without a release the
    /// four ports filled with dead ids after four distinct pads had come and
    /// gone, and every later pad was ignored until restart.
    #[test]
    fn pad_disconnect_frees_the_port_for_the_next_pad() {
        use gilrs::EventType;
        let mut s = InputState::with_defaults();
        for id in 0..10 {
            s.handle_pad_event(id, &EventType::Connected);
            assert_eq!(
                s.pad_assignment.ids[0],
                Some(id),
                "pad #{id} should take the free P1 port"
            );
            s.handle_pad_event(id, &EventType::Disconnected);
            assert!(
                s.pad_assignment.ids.iter().all(Option::is_none),
                "pad #{id}'s disconnect should free its port"
            );
        }
    }

    /// AUD-07: a disconnect for a pad that holds no port (never seen, or
    /// already released) must not claim one, and must not disturb the pads
    /// that are still connected.
    #[test]
    fn pad_disconnect_of_unknown_pad_changes_nothing() {
        use gilrs::{Button, EventType};
        let mut s = InputState::with_defaults();
        s.handle_pad_event(3, &EventType::Connected);
        s.handle_pad_event(4, &EventType::Connected);
        s.set_gamepad_button(1, Button::Start, true);
        s.handle_pad_event(99, &EventType::Disconnected);
        assert_eq!(s.pad_assignment.ids, [Some(3), Some(4), None, None]);
        assert!(s.player2().contains(Buttons::START));
        // Unplugging P1 leaves P2 (still connected) untouched.
        s.handle_pad_event(3, &EventType::Disconnected);
        assert_eq!(s.pad_assignment.ids, [None, Some(4), None, None]);
        assert!(s.player2().contains(Buttons::START));
    }

    #[test]
    fn four_players_drive_independent_state() {
        use gilrs::Button;
        // P3/P4 (v1.7.0, Four Score) route through the same player-indexed
        // helpers `handle_gamepad_event` funnels into once `PadAssignment`
        // has resolved the 3rd/4th distinct pad.
        let mut s = InputState::with_defaults();
        s.set_gamepad_button(2, Button::Start, true);
        s.set_gamepad_button(3, Button::South, true);
        assert!(s.player3().contains(Buttons::START));
        assert!(s.player4().contains(Buttons::A));
        // P1/P2 untouched.
        assert!(s.player1().is_empty());
        assert!(s.player2().is_empty());
    }

    #[test]
    fn player3_player4_keyboard_defaults_drive_their_bits() {
        // Defaults: P3 = IJKL cluster (I/K/J/L + U/O/M/Period), P4 =
        // numpad (8/2/4/6 + 7/9/1/3).
        let mut s = InputState::with_defaults();
        for (key, want) in [
            (KeyCode::KeyI, Buttons::UP),
            (KeyCode::KeyU, Buttons::A),
            (KeyCode::KeyO, Buttons::B),
            (KeyCode::Period, Buttons::START),
        ] {
            let (k, e) = down(key);
            s.handle_key(k, e);
            assert!(s.player3().contains(want), "P3 {key:?} -> {want:?}");
        }
        for (key, want) in [
            (KeyCode::Numpad8, Buttons::UP),
            (KeyCode::Numpad7, Buttons::A),
            (KeyCode::Numpad9, Buttons::B),
            (KeyCode::Numpad3, Buttons::START),
        ] {
            let (k, e) = down(key);
            s.handle_key(k, e);
            assert!(s.player4().contains(want), "P4 {key:?} -> {want:?}");
        }
        // P3 keys must not leak into P4 and vice versa.
        assert!(!s.player4().contains(Buttons::UP) || s.player3().contains(Buttons::UP));
        assert_eq!(
            s.player3(),
            Buttons::UP | Buttons::A | Buttons::B | Buttons::START
        );
        assert_eq!(
            s.player4(),
            Buttons::UP | Buttons::A | Buttons::B | Buttons::START
        );
    }

    #[test]
    fn player_index_out_of_range_is_empty() {
        let s = InputState::with_defaults();
        assert!(s.player(4).is_empty());
        assert!(s.player(usize::MAX).is_empty());
    }

    #[test]
    fn power_pad_keys_map_to_bits_and_clear_on_release() {
        let mut s = InputState::with_defaults();
        assert_eq!(s.power_pad(), 0, "no mat buttons at rest");
        // Each default key sets exactly its bit on press, clears it on release.
        for (i, &key) in POWER_PAD_KEYS.iter().enumerate() {
            let (k, e) = down(key);
            s.handle_key(k, e);
            assert_eq!(s.power_pad() & (1 << i), 1 << i, "key {key:?} -> bit {i}");
            let (k, e) = up(key);
            s.handle_key(k, e);
            assert_eq!(
                s.power_pad() & (1 << i),
                0,
                "release {key:?} clears bit {i}"
            );
        }
        // Holding two keys sets both bits simultaneously.
        let (k, e) = down(POWER_PAD_KEYS[0]);
        s.handle_key(k, e);
        let (k, e) = down(POWER_PAD_KEYS[11]);
        s.handle_key(k, e);
        assert_eq!(s.power_pad(), (1 << 0) | (1 << 11));
        // The default keys avoid the speed-control system bindings (0 / - / =).
        for sys in [KeyCode::Digit0, KeyCode::Minus, KeyCode::Equal] {
            assert!(
                !POWER_PAD_KEYS.contains(&sys),
                "{sys:?} must not be a mat key"
            );
        }
    }

    #[test]
    fn family_keyboard_index_is_one_to_one_and_in_range() {
        use std::collections::HashSet;
        let keys = [
            KeyCode::KeyA,
            KeyCode::KeyZ,
            KeyCode::Digit0,
            KeyCode::Digit9,
            KeyCode::Space,
            KeyCode::Enter,
            KeyCode::ShiftLeft,
            KeyCode::ArrowUp,
            KeyCode::Escape,
            KeyCode::Tab,
        ];
        let mut seen = HashSet::new();
        for &k in &keys {
            let idx = family_keyboard_index(k).expect("mapped key has an index");
            assert!(idx < 72, "index {idx} for {k:?} must be < 72");
            assert!(seen.insert(idx), "index {idx} for {k:?} must be unique");
        }
        // Known anchors.
        assert_eq!(family_keyboard_index(KeyCode::KeyA), Some(0));
        assert_eq!(family_keyboard_index(KeyCode::KeyZ), Some(25));
        assert_eq!(family_keyboard_index(KeyCode::Digit0), Some(26));
        // An unmapped key falls through (None).
        assert_eq!(family_keyboard_index(KeyCode::F12), None);
    }

    #[test]
    fn parse_gamepad_button_known_and_unknown() {
        use gilrs::Button;
        assert_eq!(parse_gamepad_button("South"), Some(Button::South));
        assert_eq!(parse_gamepad_button("DPadUp"), Some(Button::DPadUp));
        assert_eq!(parse_gamepad_button("Start"), Some(Button::Start));
        assert_eq!(
            parse_gamepad_button("RightTrigger2"),
            Some(Button::RightTrigger2)
        );
        assert_eq!(parse_gamepad_button("NotAButton"), None);
    }

    #[test]
    fn canonical_gamepad_button_name_round_trips() {
        assert_eq!(canonical_gamepad_button_name("South"), "South");
        assert_eq!(canonical_gamepad_button_name("DPadUp"), "DPadUp");
        // Unrecognized passes through unchanged (never silently dropped).
        assert_eq!(canonical_gamepad_button_name("NotAButton"), "NotAButton");
    }

    #[test]
    fn unknown_gamepad_button_string_is_dropped() {
        use gilrs::Button;
        // A config value of "Unknown" maps to Button::Unknown, which the
        // map builder drops (so it never shadows a real binding).
        let mut cfg = crate::config::GamepadBindings::default_xbox();
        cfg.a = "Unknown".into();
        let map = GamepadMap::from_config(&cfg);
        assert_eq!(map.lookup(Button::Unknown), None);
        // The other buttons still resolve.
        assert_eq!(map.lookup(Button::West), Some(Buttons::B));
    }

    #[test]
    fn parse_keycode_known_and_unknown() {
        assert_eq!(parse_keycode("KeyA"), Some(KeyCode::KeyA));
        assert_eq!(parse_keycode("ArrowUp"), Some(KeyCode::ArrowUp));
        assert_eq!(parse_keycode("F12"), Some(KeyCode::F12));
        assert_eq!(parse_keycode("PrintScreen"), None);
    }

    #[test]
    fn parse_keycode_accepts_legacy_arrow_names() {
        // v1.3.1 regression: legacy winit-0.29 `VirtualKeyCode` arrow
        // names must resolve to the current `KeyCode::Arrow*`.
        assert_eq!(parse_keycode("Up"), Some(KeyCode::ArrowUp));
        assert_eq!(parse_keycode("Down"), Some(KeyCode::ArrowDown));
        assert_eq!(parse_keycode("Left"), Some(KeyCode::ArrowLeft));
        assert_eq!(parse_keycode("Right"), Some(KeyCode::ArrowRight));
    }

    #[test]
    fn parse_keycode_accepts_legacy_letter_names() {
        // Bare single letters -> Key*.
        assert_eq!(parse_keycode("Z"), Some(KeyCode::KeyZ));
        assert_eq!(parse_keycode("X"), Some(KeyCode::KeyX));
        assert_eq!(parse_keycode("A"), Some(KeyCode::KeyA));
        assert_eq!(parse_keycode("W"), Some(KeyCode::KeyW));
        assert_eq!(parse_keycode("S"), Some(KeyCode::KeyS));
        assert_eq!(parse_keycode("D"), Some(KeyCode::KeyD));
        assert_eq!(parse_keycode("Q"), Some(KeyCode::KeyQ));
        assert_eq!(parse_keycode("E"), Some(KeyCode::KeyE));
        assert_eq!(parse_keycode("G"), Some(KeyCode::KeyG));
        assert_eq!(parse_keycode("F"), Some(KeyCode::KeyF));
    }

    #[test]
    fn parse_keycode_accepts_legacy_named_keys() {
        assert_eq!(parse_keycode("Return"), Some(KeyCode::Enter));
        assert_eq!(parse_keycode("RShift"), Some(KeyCode::ShiftRight));
        assert_eq!(parse_keycode("LShift"), Some(KeyCode::ShiftLeft));
        assert_eq!(parse_keycode("LControl"), Some(KeyCode::ControlLeft));
        assert_eq!(parse_keycode("RControl"), Some(KeyCode::ControlRight));
        assert_eq!(parse_keycode("LAlt"), Some(KeyCode::AltLeft));
        assert_eq!(parse_keycode("RAlt"), Some(KeyCode::AltRight));
        assert_eq!(parse_keycode("Back"), Some(KeyCode::Backspace));
        assert_eq!(parse_keycode("Capital"), Some(KeyCode::CapsLock));
        assert_eq!(parse_keycode("Grave"), Some(KeyCode::Backquote));
    }

    #[test]
    fn parse_keycode_accepts_legacy_digit_names() {
        // Bare digits and winit-0.29 `Key0`..`Key9` both -> Digit*.
        assert_eq!(parse_keycode("0"), Some(KeyCode::Digit0));
        assert_eq!(parse_keycode("9"), Some(KeyCode::Digit9));
        assert_eq!(parse_keycode("Key1"), Some(KeyCode::Digit1));
        assert_eq!(parse_keycode("Key0"), Some(KeyCode::Digit0));
    }

    #[test]
    fn parse_keycode_current_names_take_precedence_over_legacy() {
        // The shared spellings (`Space`, `Escape`, `Tab`, `F1`..`F12`)
        // must resolve directly, not via the legacy table.
        assert_eq!(parse_keycode("Space"), Some(KeyCode::Space));
        assert_eq!(parse_keycode("Escape"), Some(KeyCode::Escape));
        assert_eq!(parse_keycode("Tab"), Some(KeyCode::Tab));
        assert_eq!(parse_keycode("F5"), Some(KeyCode::F5));
        // Current `KeyZ`/`ArrowUp` still resolve (not shadowed by aliases).
        assert_eq!(parse_keycode("KeyZ"), Some(KeyCode::KeyZ));
        assert_eq!(parse_keycode("ArrowUp"), Some(KeyCode::ArrowUp));
    }

    #[test]
    fn legacy_default_layout_resolves_end_to_end() {
        // The exact value-strings a pre-v1.3.1 config carried for the
        // default P1 + P2 layout must all resolve (this is the user's
        // already-migrated on-disk config).
        for legacy in [
            "Up", "Down", "Left", "Right", "Z", "X", "Return", "RShift", // P1
            "W", "S", "A", "D", "Q", "E", "P", "L", // P2
        ] {
            assert!(
                parse_keycode(legacy).is_some(),
                "legacy keycode {legacy:?} should resolve"
            );
        }
    }

    #[test]
    fn canonical_keycode_name_rewrites_legacy_to_current() {
        assert_eq!(canonical_keycode_name("Up"), "ArrowUp");
        assert_eq!(canonical_keycode_name("Z"), "KeyZ");
        assert_eq!(canonical_keycode_name("Return"), "Enter");
        assert_eq!(canonical_keycode_name("RShift"), "ShiftRight");
        // Already-current names pass through unchanged.
        assert_eq!(canonical_keycode_name("ArrowUp"), "ArrowUp");
        assert_eq!(canonical_keycode_name("KeyZ"), "KeyZ");
        assert_eq!(canonical_keycode_name("F5"), "F5");
        // Unrecognized names pass through (migration shouldn't drop them).
        assert_eq!(canonical_keycode_name("PrintScreen"), "PrintScreen");
    }

    // ---- v3.5.0 (`FE-07`): rebindable device keys ----

    fn state_with(edit: impl FnOnce(&mut crate::config::DeviceKeyBindings)) -> InputState {
        let mut cfg = InputConfig::default();
        edit(&mut cfg.device_keys);
        InputState::from_config(&cfg)
    }

    fn press(s: &mut InputState, code: KeyCode) {
        let (k, e) = down(code);
        s.handle_key(k, e);
    }

    /// The default configuration resolves to exactly the layout the three
    /// devices had fixed before v3.5.0.
    #[test]
    fn the_default_device_keys_are_the_old_fixed_layout() {
        let d = &KeyBindings::default().devices;
        assert_eq!(d.power_pad, POWER_PAD_KEYS.map(Some));
        assert_eq!(d.microphone, Some(MICROPHONE_KEY));
        for (i, slot) in d.family_keyboard.iter().enumerate() {
            let expected = FAMILY_KEYBOARD_DEFAULT_KEYS.get(i).copied();
            assert_eq!(*slot, expected, "position {i}");
        }
        let s = InputState::with_defaults();
        for (i, &k) in FAMILY_KEYBOARD_DEFAULT_KEYS.iter().enumerate() {
            assert_eq!(s.family_keyboard_positions(k).collect::<Vec<_>>(), [i]);
        }
    }

    #[test]
    fn a_rebound_mat_button_follows_its_new_key_only() {
        let mut s = state_with(|d| d.power_pad[0] = "KeyZ".into());
        press(&mut s, KeyCode::Digit1);
        assert_eq!(s.power_pad & 1, 0, "the old key no longer presses button 1");
        press(&mut s, KeyCode::KeyZ);
        assert_eq!(s.power_pad & 1, 1, "the new key does");
        // Two buttons on one key press together.
        let mut s = state_with(|d| d.power_pad[11] = "KeyZ".into());
        press(&mut s, KeyCode::KeyZ);
        assert_eq!(s.power_pad, 1 << 11, "only button 12 follows Z here");
        let mut s = state_with(|d| {
            d.power_pad[0] = "KeyZ".into();
            d.power_pad[11] = "KeyZ".into();
        });
        press(&mut s, KeyCode::KeyZ);
        assert_eq!(s.power_pad, 1 | (1 << 11));
    }

    #[test]
    fn a_rebound_microphone_key_holds_the_microphone() {
        let mut s = state_with(|d| d.microphone = "KeyV".into());
        press(&mut s, MICROPHONE_KEY);
        assert!(!s.microphone(), "the old key is free");
        press(&mut s, KeyCode::KeyV);
        assert!(s.microphone());
        let (k, e) = up(KeyCode::KeyV);
        s.handle_key(k, e);
        assert!(!s.microphone());
        // Unbound: nothing holds it.
        let mut s = state_with(|d| d.microphone.clear());
        press(&mut s, MICROPHONE_KEY);
        assert!(!s.microphone());
    }

    #[test]
    fn a_rebound_keyboard_position_moves_and_an_unknown_name_unbinds() {
        let s = state_with(|d| {
            d.family_keyboard[0] = "Numpad1".into();
            d.family_keyboard[60] = "KeyA".into();
            d.family_keyboard[1] = "NotAKey".into();
        });
        assert_eq!(
            s.family_keyboard_positions(KeyCode::Numpad1)
                .collect::<Vec<_>>(),
            [0]
        );
        assert_eq!(
            s.family_keyboard_positions(KeyCode::KeyA)
                .collect::<Vec<_>>(),
            [60]
        );
        assert_eq!(s.family_keyboard_positions(KeyCode::KeyB).count(), 0);
        // A short list leaves the rest unbound rather than shifting anything.
        let s = state_with(|d| d.family_keyboard.truncate(3));
        assert_eq!(
            s.family_keyboard_positions(KeyCode::KeyC)
                .collect::<Vec<_>>(),
            [2]
        );
        assert_eq!(s.family_keyboard_positions(KeyCode::KeyD).count(), 0);
    }

    /// A rebind reaches a live `InputState` through `reload_bindings`, the
    /// path the Settings panel's dirty flag takes.
    #[test]
    fn reload_bindings_applies_rebound_device_keys() {
        let mut s = InputState::with_defaults();
        let mut cfg = InputConfig::default();
        cfg.device_keys.power_pad[4] = "KeyY".into();
        s.reload_bindings(&cfg);
        press(&mut s, KeyCode::KeyY);
        assert_eq!(s.power_pad, 1 << 4);
    }

    /// `T-V350-REVIEW-RESIDUE` (v3.5.1, Antigravity on #624). A key held
    /// while it is rebound used to stay held for good: `reload_bindings`
    /// replaced the map and kept the state, and the key's release no longer
    /// maps to the position its press set. A reload now releases every
    /// keyboard-held input, the next key event re-establishing what is held.
    #[test]
    fn a_rebind_releases_what_the_old_binding_held() {
        let mut s = InputState::with_defaults();
        let old_mat = KeyBindings::default().devices.power_pad[4].unwrap();
        press(&mut s, old_mat);
        press(&mut s, MICROPHONE_KEY);
        assert_eq!(s.power_pad, 1 << 4);
        assert!(s.microphone);
        let mut cfg = InputConfig::default();
        cfg.device_keys.power_pad[4] = "KeyY".into();
        cfg.device_keys.microphone = "KeyV".into();
        s.reload_bindings(&cfg);
        let (k, e) = up(old_mat);
        s.handle_key(k, e);
        let (k, e) = up(MICROPHONE_KEY);
        s.handle_key(k, e);
        assert_eq!(s.power_pad, 0, "the mat button is not left held");
        assert!(!s.microphone, "the microphone is not left held");
    }

    /// The same for the two other maps a reload replaces (Antigravity on
    /// #630): a gamepad button and the Rewind / Fast-forward hold keys held
    /// through a rebind are released by it, not left latched.
    #[test]
    fn a_rebind_releases_held_gamepad_buttons_and_hold_keys() {
        use gilrs::Button;
        let mut s = InputState::with_defaults();
        s.set_gamepad_button(0, Button::South, true);
        press(&mut s, KeyCode::F5);
        press(&mut s, KeyCode::Tab);
        assert!(!s.player1().is_empty());
        assert!(s.rewind_held() && s.fast_forward_held());
        s.reload_bindings(&InputConfig::default());
        assert!(s.player1().is_empty(), "the gamepad button is released");
        assert!(!s.rewind_held(), "Rewind is not left held");
        assert!(!s.fast_forward_held(), "Fast-forward is not left held");
    }
}
