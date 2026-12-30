// SPDX-License-Identifier: GPL-3.0-only
//
// Provenance: attributed on uncertainty to GeraNES (GPL-3.0-only): the `[enhancements]` group, which its doc says mirrors the Improvements window; Mesen2 is named for a feature only. This is why the file is GPL-3.0-only (maintainer's decision, 2026-12-19, ADR 0055). See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the derivation record.

//! User-editable runtime configuration.
//!
//! Per `to-dos/phase-5-frontend-tooling/sprint-2-save-rewind.md` T-52-006:
//! a TOML file under [`directories::ProjectDirs::config_dir()`] holds the
//! input bindings, rewind defaults, audio sample rate, etc. Missing keys
//! fall back to the bundled defaults; syntactically-invalid bytes log a
//! warning and the in-process config falls back to defaults too.
//!
//! Pre-v1.3.1 configs used a different schema (`[video] vsync`,
//! `[input.keyboard_p1]`, ...). Rather than silently discarding them,
//! [`Config::load_or_default`] detects the legacy schema, carries the
//! recognizable fields forward, backs up the original to `config.toml.bak`,
//! writes the upgraded file, and logs a loud (non-silent) summary. See
//! the private `Config::migrate_legacy` helper.
//!
//! The config file is read once at app startup. Writing it back is on
//! demand — the tabbed Settings window (`ui_shell.rs`) auto-saves the file
//! whenever the user changes a setting.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

// Unit tests never resolve the platform directories (`default_path` /
// `default_data_dir` return `None` there unless overridden), so the resolver
// and its identifiers are compiled out of the test build.
#[cfg(not(test))]
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Application identifier triple used by `directories` (qualifier, org, app).
#[cfg(not(test))]
const APP_QUALIFIER: &str = "dev";
#[cfg(not(test))]
const APP_ORG: &str = "DoubleGate";
#[cfg(not(test))]
const APP_NAME: &str = "RustyNES";

/// Errors raised by [`Config::load_from`] / [`Config::save`].
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum ConfigError {
    /// I/O error reading or writing the config file.
    #[error("config I/O: {0}")]
    Io(#[from] io::Error),
    /// TOML parse error.
    #[error("config parse: {0}")]
    Parse(#[from] toml::de::Error),
    /// TOML serialization error.
    #[error("config serialize: {0}")]
    Serialize(#[from] toml::ser::Error),
}

/// One remembered Latency Oracle measurement (v2.3.9).
///
/// Deliberately NOT the whole `LatencyReport`. Persisting that type would pin
/// the config format to a probe-crate struct that is free to grow, and most of
/// it — per-button divergence frames, the observable used, trials spent — is
/// diagnostic detail for the run that produced it, not something a later session
/// can act on. What survives is what a returning user needs: the answer, how
/// much to trust it, and the region it was measured under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RememberedLatency {
    /// Measured internal lag in frames.
    ///
    /// Not `Option<u32>`: an inconclusive measurement is not remembered at all,
    /// because a stored "I could not tell" is indistinguishable from a stored
    /// answer once it has lost its context, and this panel's whole discipline is
    /// keeping those two apart.
    pub frames: u32,
    /// Whether every reacting button agreed. A majority result is worth
    /// remembering and worth labelling as approximate when it is shown again.
    pub unanimous: bool,
    /// Frame duration in microseconds at measurement time, so the millisecond
    /// figure is re-derived under the region it was MEASURED in rather than
    /// whatever is loaded now. Storing milliseconds directly would silently
    /// restate a PAL measurement in NTSC units — the defect v2.3.5 fixed in the
    /// libretro wrapper, arriving by a different route.
    pub frame_micros: u32,
}

/// Player-1 / player-2 input bindings, plus the system bindings (quit,
/// save state, load state, rewind, ...).
///
/// The `gamepad1` / `gamepad2` sections are `#[serde(default)]`, so a
/// pre-v1.6.0 config (which has no `[input.gamepad*]` tables) loads
/// unchanged and gets the default Xbox-style pad layout — byte-identical
/// behaviour for users who never open the rebind UI.
///
/// The `player3` / `player4`, `gamepad3` / `gamepad4`, and `four_score`
/// fields (v1.7.0) are likewise `#[serde(default)]`, so a pre-v1.7.0
/// config (no Four Score tables / flag) loads unchanged: `four_score`
/// defaults off and the P3/P4 maps stay dormant until the toggle is
/// enabled.
// Four independent persisted user toggles (Four Score, turbo A, turbo B,
// opposing directions), not the states of one machine; an enum would merge
// unrelated settings.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct InputConfig {
    /// Player 1 keyboard mapping.
    #[serde(
        default = "PadBindings::default_player1",
        deserialize_with = "PadBindings::over_player1"
    )]
    pub player1: PadBindings,
    /// Player 2 keyboard mapping.
    #[serde(
        default = "PadBindings::default_player2",
        deserialize_with = "PadBindings::over_player2"
    )]
    pub player2: PadBindings,
    /// Player 3 keyboard mapping (v1.7.0, Four Score). `#[serde(default)]`
    /// so older configs without an `[input.player3]` section get the
    /// default IJKL-cluster layout.
    #[serde(
        default = "PadBindings::default_player3",
        deserialize_with = "PadBindings::over_player3"
    )]
    pub player3: PadBindings,
    /// Player 4 keyboard mapping (v1.7.0, Four Score). `#[serde(default)]`
    /// so older configs without an `[input.player4]` section get the
    /// default numpad layout.
    #[serde(
        default = "PadBindings::default_player4",
        deserialize_with = "PadBindings::over_player4"
    )]
    pub player4: PadBindings,
    /// Player 1 gamepad mapping (v1.6.0). `#[serde(default)]` so older
    /// configs without an `[input.gamepad1]` section keep the legacy
    /// hardcoded Xbox layout.
    #[serde(default = "GamepadBindings::default_xbox")]
    pub gamepad1: GamepadBindings,
    /// Player 2 gamepad mapping (v1.6.0). Defaults to the same Xbox
    /// layout as player 1 — gilrs routes per physical device, so two
    /// pads with the same logical map work fine; the layout only
    /// matters once the player rebinds a button.
    #[serde(default = "GamepadBindings::default_xbox")]
    pub gamepad2: GamepadBindings,
    /// Player 3 gamepad mapping (v1.7.0, Four Score). Same default Xbox
    /// layout — gilrs routes per physical device, so the third distinct
    /// pad drives player 3.
    #[serde(default = "GamepadBindings::default_xbox")]
    pub gamepad3: GamepadBindings,
    /// Player 4 gamepad mapping (v1.7.0, Four Score). Same default Xbox
    /// layout; the fourth distinct pad drives player 4.
    #[serde(default = "GamepadBindings::default_xbox")]
    pub gamepad4: GamepadBindings,
    /// Whether the Four Score 4-player adapter is enabled (v1.7.0).
    /// `#[serde(default)]` (= `false`), so a pre-v1.7.0 config loads with
    /// the adapter off — `$4016`/`$4017` reads stay byte-identical to two
    /// controllers until the user ticks the toggle in the rebind UI.
    #[serde(default)]
    pub four_score: bool,
    /// Non-standard expansion device on the player-2 port (`$4017`) (v2.1.0).
    /// `#[serde(default)]` (= [`ExpansionDevice::None`]), so a pre-v2.1.0
    /// config loads with no device — `$4017` reads stay byte-identical to a
    /// standard controller until the user selects a device in the menu.
    #[serde(default)]
    pub expansion_device: ExpansionDevice,
    /// v2.8.0 Phase 3 — run-ahead depth (0-3, default 1): each visible
    /// frame, the emulator runs this many extra frames ahead with the
    /// freshly latched input and shows the future frame, removing the
    /// game's own internal input lag (most NES titles buffer input >= 1
    /// frame). The persistent timeline stays byte-identical to a plain
    /// run; auto-disabled during movies/netplay and budget-throttled on
    /// slow hosts. Native-only.
    #[serde(default = "default_run_ahead")]
    pub run_ahead: u32,
    /// v2.3.9 — remembered Latency Oracle results, keyed on the ROM SHA-256
    /// (hex), exactly as `graphics.hd_packs` is keyed.
    ///
    /// Lives in `[input]` because the report's one actionable output is a
    /// run-ahead depth, which is the field directly above; a measurement and the
    /// setting it recommends belong together.
    ///
    /// `#[serde(default)]` = empty, so a pre-v2.3.9 config LOADS unchanged, and
    /// `skip_serializing_if` keeps the key out of the file entirely until there
    /// is something to store — so a user who never opens the panel carries
    /// nothing and their config round-trips byte-identically.
    ///
    /// The two halves are separate guarantees and only one of them is
    /// `default`'s. `#[serde(default)]` alone covers LOADING a file that lacks
    /// the key; on SAVE the TOML serializer still emits an empty
    /// `[input.latency_reports]` table, so the first save after upgrading would
    /// rewrite the file. Review on #414 caught the original claim here, and it
    /// was settled by serializing a default `Config` and grepping the output
    /// rather than by re-reading the derive.
    ///
    /// **Remembering a measurement is not applying it.** Nothing here changes
    /// `run_ahead`; the panel still requires an explicit Apply, which is the
    /// separation v2.3.6 built deliberately ("measured" and "applied" are two
    /// auditable steps). Persisting the recommendation would quietly convert one
    /// into the other across a restart.
    #[serde(
        default,
        deserialize_with = "entries_that_load",
        skip_serializing_if = "std::collections::BTreeMap::is_empty"
    )]
    pub latency_reports: std::collections::BTreeMap<String, RememberedLatency>,
    /// v1.1.0 beta.1 (T-110-B2) — turbo/autofire on the A button: while held, A
    /// rapid-fires. Off by default (`false`) = byte-identical input. Applied
    /// where input meets the NES, keyed on the emulated frame number, so it is
    /// deterministic and rollback / TAS / netplay-safe.
    #[serde(default)]
    pub turbo_a: bool,
    /// v1.1.0 beta.1 (T-110-B2) — turbo/autofire on the B button (see
    /// [`Self::turbo_a`]).
    #[serde(default)]
    pub turbo_b: bool,
    /// v1.1.0 beta.1 (T-110-B2) — frames the turbo button holds each on/off
    /// state (clamped to >= 1; default 2, ≈ 15 Hz at 60 fps). Lower = faster.
    #[serde(default = "default_turbo_period")]
    pub turbo_period: u32,
    /// v2.9.2 (audit AUD-08) — let opposing D-pad directions reach the console
    /// together. `false` (the default) applies neutral SOCD cleaning to live
    /// keyboard / gamepad / on-screen-pad input: Up + Down held together reads
    /// as neither, and so does Left + Right, which is what a real NES pad's
    /// rocking cross can produce. Keyboards and hitboxes can press both, and
    /// many games misbehave when they see it. `true` passes both bits through,
    /// for players who rely on the raw combination.
    ///
    /// Only LIVE physical input is cleaned: movie playback, `TAStudio`,
    /// Lua-injected input and the input a netplay peer sends are left exactly as
    /// recorded, so a movie or a remote player's stream replays bit-for-bit.
    /// `#[serde(default)]`, so a config without the key loads as cleaned.
    #[serde(default)]
    pub allow_opposing_directions: bool,
    /// v1.5.0 "Lens" Workstream D4 — SNES-mouse reported sensitivity (0 = low,
    /// 1 = medium, 2 = high). This is the 2-bit field the mouse sends in its
    /// serial report (some titles read + cycle it). Default `0` (low) matches
    /// the previous hardcoded value, so the deterministic device report is
    /// byte-identical to a pre-D4 config. Clamped to `0..=2` on use.
    #[serde(default)]
    pub mouse_sensitivity: u8,
    /// v1.5.0 "Lens" Workstream D4 — frontend DPI multiplier applied to the
    /// host mouse motion BEFORE it is clamped + handed to the SNES mouse /
    /// Vaus paddle. `1.0` (default) is the previous 1:1 mapping, byte-identical.
    /// A larger value moves the pointer device faster per host-mouse pixel.
    /// Clamped to `0.1..=8.0` on use.
    #[serde(default = "default_pointer_scale")]
    pub pointer_scale: f32,
    /// v1.5.0 "Lens" Workstream D4 — Power Pad / Family Trainer mat layout
    /// variant. The NES Power Pad has two labelled sides (the "A" 12-button
    /// grid and the mirrored "B" side); selecting [`PowerPadLayout::SideB`]
    /// remaps the host-key mat mask to the B-side button numbering. Default
    /// [`PowerPadLayout::SideA`] is the previous fixed mapping (byte-identical).
    #[serde(default)]
    pub power_pad_layout: PowerPadLayout,
    /// v3.5.0 (`FE-07`) — the expansion-device keys: microphone, Power Pad mat,
    /// Family BASIC keyboard. `#[serde(default)]` = the layout these devices
    /// had fixed before v3.5.0, so a config without the table loads unchanged;
    /// `skip_serializing_if` keeps the table out of the file until the player
    /// rebinds one of them, so an untouched config also SAVES byte-identically
    /// (`a_default_config_writes_no_empty_opt_in_tables`).
    #[serde(default, skip_serializing_if = "DeviceKeyBindings::is_default")]
    pub device_keys: DeviceKeyBindings,
    /// System-level bindings.
    pub system: SystemBindings,
}

/// v3.5.0 (`FE-07`) — the persisted expansion-device keys (`[input.device_keys]`).
///
/// Key names are the `KeyCode` debug names the pad bindings use (`"KeyN"`,
/// `"Digit1"`); an empty string leaves a slot unbound. Each list is indexed by
/// slot: `power_pad[i]` is mat button `i + 1`, `family_keyboard[i]` is matrix
/// position `i` (`row * 8 + bit`). A list of the wrong length is accepted
/// (missing slots unbound, extra entries ignored) and [`Self::normalized`]
/// pads or truncates it for the Settings editor. Resolved into the live
/// layout by `input::DeviceKeyMap::from_config`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeviceKeyBindings {
    /// The 12 Power Pad / Family Trainer mat buttons.
    #[serde(default = "DeviceKeyBindings::default_power_pad")]
    pub power_pad: Vec<String>,
    /// The Famicom microphone's hold-to-talk key.
    #[serde(default = "DeviceKeyBindings::default_microphone")]
    pub microphone: String,
    /// The 72 Family BASIC keyboard matrix positions.
    #[serde(default = "DeviceKeyBindings::default_family_keyboard")]
    pub family_keyboard: Vec<String>,
}

impl Default for DeviceKeyBindings {
    fn default() -> Self {
        Self {
            power_pad: Self::default_power_pad(),
            microphone: Self::default_microphone(),
            family_keyboard: Self::default_family_keyboard(),
        }
    }
}

impl DeviceKeyBindings {
    /// The mat keys before v3.5.0 (`input::POWER_PAD_KEYS`).
    #[must_use]
    pub fn default_power_pad() -> Vec<String> {
        crate::input::POWER_PAD_KEYS
            .iter()
            .map(|k| format!("{k:?}"))
            .collect()
    }

    /// The microphone key before v3.5.0 (`input::MICROPHONE_KEY`).
    #[must_use]
    pub fn default_microphone() -> String {
        format!("{:?}", crate::input::MICROPHONE_KEY)
    }

    /// The keyboard layout before v3.5.0
    /// (`input::FAMILY_KEYBOARD_DEFAULT_KEYS`, then unbound positions).
    #[must_use]
    pub fn default_family_keyboard() -> Vec<String> {
        let mut v: Vec<String> = crate::input::FAMILY_KEYBOARD_DEFAULT_KEYS
            .iter()
            .map(|k| format!("{k:?}"))
            .collect();
        v.resize(crate::input::FAMILY_KEYBOARD_POSITIONS, String::new());
        v
    }

    /// Whether this is the default layout (the table is then not written).
    #[must_use]
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// A copy with each list padded (with unbound slots) or truncated to its
    /// slot count, so the Settings editor can index every slot.
    #[must_use]
    pub fn normalized(&self) -> Self {
        let mut out = self.clone();
        out.power_pad.resize(12, String::new());
        out.family_keyboard
            .resize(crate::input::FAMILY_KEYBOARD_POSITIONS, String::new());
        out
    }
}

/// Serde default for [`InputConfig::pointer_scale`].
const fn default_pointer_scale() -> f32 {
    1.0
}

/// v1.5.0 "Lens" Workstream D4 — NES Power Pad / Family Trainer mat layout side.
///
/// The physical mat is labelled with an "A" side and a "B" side whose button
/// numbering is the left-right mirror of side A; some games expect one or the
/// other. The remap is a pure presentation/input mapping of the 12-bit mat
/// mask — no core change, and side A is byte-identical to the prior fixed
/// mapping.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum PowerPadLayout {
    /// Side A — the default 12-button grid (the previous fixed mapping).
    #[default]
    SideA,
    /// Side B — the left-right mirrored button numbering.
    SideB,
}

impl PowerPadLayout {
    /// Human label for the settings combo.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::SideA => "Side A (default)",
            Self::SideB => "Side B (mirrored)",
        }
    }

    /// Remap a side-A 12-bit mat mask (bit `i` = mat button `i+1`) for this
    /// layout. Side A is the identity; side B mirrors each of the three rows
    /// left-to-right (the four columns `0 1 2 3` become `3 2 1 0`). The mat is
    /// a 3-row × 4-column grid, so the per-row mirror is `row*4 + (3 - col)`.
    #[must_use]
    pub const fn remap_mask(self, mask: u16) -> u16 {
        match self {
            Self::SideA => mask,
            Self::SideB => {
                let mut out: u16 = 0;
                let mut i = 0usize;
                while i < 12 {
                    if mask & (1 << i) != 0 {
                        let row = i / 4;
                        let col = i % 4;
                        let dst = row * 4 + (3 - col);
                        out |= 1 << dst;
                    }
                    i += 1;
                }
                out
            }
        }
    }
}

/// Serde default for [`InputConfig::run_ahead`].
const fn default_run_ahead() -> u32 {
    1
}

/// Serde default for [`InputConfig::turbo_period`].
const fn default_turbo_period() -> u32 {
    2
}

/// Famicom Disk System (FDS) configuration (v2.2.0).
///
/// All fields are `#[serde(default)]`, so a pre-v2.2.0 config (with no
/// `[fds]` section) loads unchanged and behaves exactly as before — FDS
/// support never touches the standard cartridge (`.nes`) load path.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct FdsConfig {
    /// Filesystem path to the user-supplied 8 KiB FDS BIOS (`disksys.rom`).
    ///
    /// Nintendo IP — NEVER committed to this repo. When a `.fds` image is
    /// loaded and this is unset (or points at a missing / wrong-size file),
    /// the frontend prompts for it once via an `rfd` file dialog and persists
    /// the chosen path here. Native-only (no filesystem on wasm32).
    #[serde(default)]
    pub bios_path: Option<PathBuf>,
}

/// Ghost racing (v3.8.0, `T-GHOST-RACE`): the online half's two settings, and how
/// a game with no ghost map is shown.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RaceConfig {
    /// Contact the hosted service for the daily challenge, shared races and
    /// results, when the player asks for one. Off by default; nothing is sent
    /// while it is off.
    #[serde(default)]
    pub online: bool,
    /// The name shown beside the player's results. Empty until chosen, and
    /// nothing is filled in from the system.
    #[serde(default)]
    pub display_name: String,
    /// For a game with no ghost map, draw every sprite of the ghost's screen, enemies
    /// too, instead of no ghost (v3.8.2, ADR 0057). Off by default.
    #[serde(default)]
    pub whole_screen: bool,
    /// Show the time of a race, and "Get ready", over the picture (v3.8.2).
    #[serde(default = "yes")]
    pub clock: bool,
    /// How much of the ghost is seen, in percent, 10 to 100 (v3.8.2). Another number is
    /// taken as the nearer of the two.
    #[serde(default = "default_ghost_strength")]
    pub ghost_strength: u8,
    /// A colour the ghost is tinted with (v3.8.2).
    #[serde(default)]
    pub ghost_tint: GhostTint,
}

/// What a ghost is tinted with (`[race] ghost_tint`).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum GhostTint {
    /// Its own colours.
    #[default]
    None,
    /// Red.
    Red,
    /// Green.
    Green,
    /// Blue.
    Blue,
    /// White.
    White,
}

impl GhostTint {
    /// Every choice, in the order they are offered.
    pub const ALL: [Self; 5] = [Self::None, Self::Red, Self::Green, Self::Blue, Self::White];

    /// Its name in the interface.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::None => crate::t!(RaceTintNone),
            Self::Red => crate::t!(RaceTintRed),
            Self::Green => crate::t!(RaceTintGreen),
            Self::Blue => crate::t!(RaceTintBlue),
            Self::White => crate::t!(RaceTintWhite),
        }
    }
}

const fn yes() -> bool {
    true
}

const fn default_ghost_strength() -> u8 {
    50
}

impl Default for RaceConfig {
    fn default() -> Self {
        Self {
            online: false,
            display_name: String::new(),
            whole_screen: false,
            clock: yes(),
            ghost_strength: default_ghost_strength(),
            ghost_tint: GhostTint::default(),
        }
    }
}

/// Netplay (v2.3.0) configuration — only the last-used host port + join
/// address are persisted, as conveniences pre-filled into the netplay panel.
///
/// All fields are `#[serde(default)]`, so a pre-v2.3.0 config (with no
/// `[netplay]` section) loads unchanged. Netplay is native-only (it drives a
/// UDP socket via `std::net`); the section is harmless on wasm32 (where the
/// netplay panel is a "native-only" note), so it stays in the shared `Config`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NetplayConfig {
    /// Local UDP port the host binds (default 7000). Pre-filled into the
    /// netplay panel's "Host" port field.
    #[serde(default = "default_netplay_port")]
    pub host_port: u16,
    /// Last `host:port` typed into the netplay panel's "Join" field. Empty by
    /// default; persisted so a re-launch pre-fills the last peer.
    #[serde(default)]
    pub last_join_address: String,
    /// Number of players a host starts the session with (2..=4; v2.5.0). 3-4
    /// players use the Four Score adapter. Clamped into `2..=4` on use.
    /// Defaults to 2 so a pre-v2.5.0 config loads byte-identically.
    #[serde(default = "default_netplay_players")]
    pub num_players: u8,
    /// v2.7.0 — the **browser** netplay signaling-server URL (a `wss://...`
    /// WebSocket the wasm build connects to for the WebRTC offer/answer/ICE
    /// handshake). Empty by default (the user fills it in the wasm lobby, or sets
    /// it here). Native netplay ignores this (it uses UDP directly). See
    /// `docs/netplay-webrtc.md` + the `deploy/` bundle for hosting one.
    #[serde(default)]
    pub signaling_url: String,
    /// v2.7.0 — the ICE / STUN servers the **browser** WebRTC peer connection
    /// uses for NAT traversal. Defaults to the public list
    /// ([`rustynes_netplay::DEFAULT_STUN_SERVERS`]); a production deployment points
    /// these at its own `coturn` (STUN + TURN). Native netplay ignores this.
    #[serde(default = "default_stun_servers")]
    pub stun_servers: Vec<String>,
    /// v3.4.0 — the base URL of a **hosted services** deployment (the
    /// Cloudflare Worker in `services/hosted/`, e.g.
    /// `https://rustynes-hosted.<account>.workers.dev`). When set (here, or at
    /// build time through `RUSTYNES_HOSTED_BASE`), the browser lobby defaults
    /// its signaling URL to the hosted lobby and fetches short-lived TURN
    /// credentials from it before the WebRTC handshake. Empty by default, which
    /// keeps the pre-v3.4.0 behaviour exactly. Since v3.7.0 native netplay
    /// reads it too, for one thing only: the spectate relay
    /// (`edge_publish` / `edge_match`) lives on the hosted services.
    #[serde(default)]
    pub hosted_base_url: String,
    /// v3.7.0 (`T-NETPLAY-DESYNC-FORENSICS`) — opt into desync forensics for
    /// the next native session: per-frame state digests are exchanged with a
    /// peer that opted in too, and on the first frame they differ the
    /// differing parts of the machine state are exchanged and compared, so
    /// the netplay panel names the frame, the subsystem and the byte. Off by
    /// default, because it sends parts of this machine's state to the peer.
    #[serde(default)]
    pub desync_forensics: bool,
    /// v3.7.0 (`T-NETPLAY-EDGE-SPECTATE`) — the spectate-relay match id: the
    /// one to watch, and the one a host publishes under. Empty by default; a
    /// host that publishes with it empty gets a fresh random one for each
    /// hosted session, never stored (`Self::edge_match_for_session`, native
    /// only). Viewers present no key, so the id is
    /// the whole of a viewer's credential: anyone who has it can watch.
    #[serde(default)]
    pub edge_match: String,
    /// v3.7.1 — whether [`Self::retire_v370_minted_match_id`] has run on this
    /// config. It runs once, at the first load after the upgrade, and this
    /// records that so an id the host types later -- even one that happens
    /// to look minted -- is never cleared. False when absent, which is every
    /// config v3.7.0 wrote.
    #[serde(default)]
    pub edge_match_v370_checked: bool,
    /// v3.7.0 — publish the sessions this peer hosts to the hosted spectate
    /// relay under [`Self::edge_match`]. Off by default.
    #[serde(default)]
    pub edge_publish: bool,
    /// v3.7.0 — the key this peer publishes to the spectate relay with, as
    /// hex. Minted once on the first publish and kept, because the relay
    /// gives a match id to the first key that publishes it and keeps it for
    /// `SPECTATE_IDLE_SECONDS` (an hour by default) after the last frame: a
    /// fresh key per session meant a host that restarted inside that hour
    /// could not re-host its own match id. A local secret: it lets whoever
    /// holds it publish under this peer's match ids, so do not share it.
    #[serde(default)]
    pub edge_publish_key: String,
}

impl NetplayConfig {
    /// v3.7.0 — the spectate-relay publish key, minting and storing one when
    /// none is kept or the kept one is not 32 to 64 hex digits (what the
    /// relay accepts; a minted key is 32). Returns the key and whether it was minted, so the caller
    /// knows to save the config.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn edge_publish_key_or_mint(&mut self) -> (String, bool) {
        let kept = self.edge_publish_key.trim();
        // The relay accepts 32 to 64 hex digits (`PUBLISH_KEY`), so keep any
        // key it would accept: replacing a valid longer one would lose the
        // match ids it claimed.
        if (32..=64).contains(&kept.len()) && kept.bytes().all(|b| b.is_ascii_hexdigit()) {
            return (kept.to_ascii_lowercase(), false);
        }
        let key = random_hex16();
        self.edge_publish_key.clone_from(&key);
        (key, true)
    }

    /// The match id the next hosted session publishes under: the typed one,
    /// as is, else 128 fresh random bits as 32 hex digits (the relay's
    /// longest id, `services/hosted/src/spectate.ts` `MATCH_ID`). Returns the
    /// id and whether it was minted.
    ///
    /// The relay asks viewers for no key, so the id is what keeps a match
    /// private. v3.7.0 stored the minted id and re-hosted it every session,
    /// so anyone once given it could watch every later match (maintainer,
    /// 2026-11-11: a fresh id per match). A minted id is therefore NOT
    /// stored: each hosted session gets its own, shown in the netplay panel
    /// for the host to pass on. A typed id is the host's choice to reuse.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn edge_match_for_session(&self) -> (String, bool) {
        let typed = self.edge_match.trim();
        if !typed.is_empty() {
            return (typed.to_string(), false);
        }
        (random_hex16(), true)
    }

    /// v3.7.1 — clear a match id that v3.7.0 minted and saved, once.
    ///
    /// v3.7.0 wrote its minted id into [`Self::edge_match`], where every
    /// later version reads it as one the host typed and reuses it (see
    /// `edge_match_for_session`), so a viewer given it once could keep
    /// watching every match after the upgrade. The schema stored no marker,
    /// so a minted id is recognised by its shape: exactly 32 lowercase hex
    /// digits, what v3.7.0's minting wrote. A typed id of that exact shape
    /// is cleared too; that is the price of not knowing, it is unlikely, and
    /// the host is told on stderr. Runs at most once per config
    /// ([`Self::edge_match_v370_checked`]); returns whether it cleared one.
    pub fn retire_v370_minted_match_id(&mut self) -> bool {
        if self.edge_match_v370_checked {
            return false;
        }
        self.edge_match_v370_checked = true;
        let id = self.edge_match.trim();
        let minted = id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if minted {
            self.edge_match.clear();
        }
        minted
    }

    /// v3.7.0 — whether a typed match id is short enough to guess. 22
    /// characters of the relay's 64-symbol alphabet carry 132 bits, the
    /// least that matches the 128 of a minted id; anything shorter is
    /// treated as a name someone could try. An empty id is not guessable
    /// (one is minted on publish).
    #[must_use]
    pub fn edge_match_is_guessable(&self) -> bool {
        let id = self.edge_match.trim();
        !id.is_empty() && id.len() < GUESSABLE_MATCH_ID_LEN
    }

    /// The hosted base in effect: this config's, else the build-time one.
    #[must_use]
    pub fn hosted_base(&self) -> Option<String> {
        rustynes_netplay::hosted::resolve_base(&self.hosted_base_url)
    }

    /// The signaling URL the browser lobby starts with: the configured one,
    /// else the hosted lobby's, else empty (the user types one).
    #[must_use]
    pub fn effective_signaling_url(&self) -> String {
        if !self.signaling_url.trim().is_empty() {
            return self.signaling_url.clone();
        }
        self.hosted_base()
            .map_or_default(|b| rustynes_netplay::hosted::signaling_url(&b))
    }

    /// Remember the signaling URL the browser lobby connected with, as a
    /// choice only when it is one: the hosted lobby's own URL (what the lobby
    /// seeds an empty field with) is stored as empty, so it keeps following
    /// the hosted base. Storing it verbatim would make it a user override
    /// that wins over a later `hosted_base_url` / `RUSTYNES_HOSTED_BASE`
    /// change, leaving the old deployment's lobby paired with the new one's
    /// TURN (which [`Self::hosted_turn_url`] always derives afresh).
    pub fn remember_signaling_url(&mut self, url: &str) {
        let hosted_default = self
            .hosted_base()
            .map(|b| rustynes_netplay::hosted::signaling_url(&b));
        self.signaling_url = if hosted_default.as_deref() == Some(url) {
            String::new()
        } else {
            url.to_string()
        };
    }

    /// Where to fetch TURN credentials, when a hosted base is in effect.
    #[must_use]
    pub fn hosted_turn_url(&self) -> Option<String> {
        self.hosted_base()
            .map(|b| rustynes_netplay::hosted::turn_credentials_url(&b))
    }
}

const fn default_netplay_port() -> u16 {
    7000
}

const fn default_netplay_players() -> u8 {
    2
}

fn default_stun_servers() -> Vec<String> {
    rustynes_netplay::DEFAULT_STUN_SERVERS
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

impl Default for NetplayConfig {
    fn default() -> Self {
        Self {
            host_port: default_netplay_port(),
            last_join_address: String::new(),
            num_players: default_netplay_players(),
            signaling_url: String::new(),
            stun_servers: default_stun_servers(),
            hosted_base_url: String::new(),
            desync_forensics: false,
            edge_match: String::new(),
            // A config this build creates never held a v3.7.0-minted id; only
            // a file without the field (serde's `false`) is checked.
            edge_match_v370_checked: true,
            edge_publish: false,
            edge_publish_key: String::new(),
        }
    }
}

/// The non-standard input device attached to the player-2 port (`$4017`).
///
/// Mutually exclusive with the standard controller on that port (and with
/// the Four Score, which the real hardware also does not support alongside
/// these devices).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum ExpansionDevice {
    /// Standard controller (no overlay device). The default.
    #[default]
    None,
    /// NES Zapper light gun.
    Zapper,
    /// Arkanoid "Vaus" paddle.
    Vaus,
    /// NES Power Pad / Family Fun Fitness mat (12 buttons; keys per
    /// `input::POWER_PAD_KEYS`).
    PowerPad,
    /// SNES-style serial mouse (v1.2.0 Workstream D). Mouse motion drives the
    /// per-frame movement deltas; left/right mouse buttons map to the device
    /// buttons.
    SnesMouse,
    /// Famicom Family BASIC keyboard (v1.2.0 Workstream D). Host keys map to the
    /// 72-key matrix via `input::family_keyboard_index`.
    FamilyKeyboard,
    /// Bandai Family Trainer mat (v1.3.0 Workstream F1) — layout-equivalent to
    /// the Power Pad; reuses the same 12-button matrix scan (keys per
    /// `input::POWER_PAD_KEYS`).
    FamilyTrainer,
    /// Subor keyboard (v1.3.0 Workstream F1) — a Family BASIC keyboard
    /// work-alike; reuses the same 72-key matrix (keys per
    /// `input::family_keyboard_index`).
    SuborKeyboard,
    /// Konami Hyper Shot (v1.3.0 Workstream F1) — a 4-button (2-player Run/Jump)
    /// expansion controller (keys per `input::KONAMI_HYPER_SHOT_KEYS`).
    KonamiHyperShot,
    /// Bandai Hyper Shot / Exciting Boxing punching bag (v1.3.0 Workstream F1) —
    /// an 8-sensor expansion controller (keys per
    /// `input::BANDAI_HYPER_SHOT_KEYS`).
    BandaiHyperShot,
    /// v3.7.4 (IN-2) — Hori Track trackball on `$4017` D1, beside the P2
    /// pad. Mouse motion drives the two axes, the P1 bindings and the mouse
    /// buttons its embedded pad.
    HoriTrack,
    /// v3.7.4 (IN-4) — Famicom Network Controller on `$4016` D1 (port 1, the
    /// one device here that is not on port 2). The P1 bindings drive its
    /// standard buttons, the numeric keypad its 16 extra keys (keys per
    /// `input::NETWORK_CONTROLLER_KEYS`).
    NetworkController,
}

impl Default for InputConfig {
    fn default() -> Self {
        Self {
            player1: PadBindings::default_player1(),
            player2: PadBindings::default_player2(),
            player3: PadBindings::default_player3(),
            player4: PadBindings::default_player4(),
            gamepad1: GamepadBindings::default_xbox(),
            gamepad2: GamepadBindings::default_xbox(),
            gamepad3: GamepadBindings::default_xbox(),
            gamepad4: GamepadBindings::default_xbox(),
            four_score: false,
            expansion_device: ExpansionDevice::None,
            run_ahead: default_run_ahead(),
            latency_reports: std::collections::BTreeMap::new(),
            turbo_a: false,
            turbo_b: false,
            turbo_period: default_turbo_period(),
            allow_opposing_directions: false,
            mouse_sensitivity: 0,
            pointer_scale: default_pointer_scale(),
            power_pad_layout: PowerPadLayout::default(),
            device_keys: DeviceKeyBindings::default(),
            system: SystemBindings::default(),
        }
    }
}

/// Per-pad keyboard mapping.
///
/// Each value is a winit `KeyCode` name as a string (matches the
/// `Debug` representation of `winit::keyboard::KeyCode`, which is
/// stable). See [`crate::input::parse_keycode`] for the lookup.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PadBindings {
    /// D-pad up.
    pub up: String,
    /// D-pad down.
    pub down: String,
    /// D-pad left.
    pub left: String,
    /// D-pad right.
    pub right: String,
    /// A button.
    pub a: String,
    /// B button.
    pub b: String,
    /// Select.
    pub select: String,
    /// Start.
    pub start: String,
}

/// A map of the player's own entries, without those that do not load. An entry
/// that lacks a key means nothing without it (a palette with no colours, a
/// measurement with no number); it is left out, and the file is still read.
/// [`Config::from_text`] logs it and keeps it for the next save.
pub(crate) fn entries_that_load<'de, D, T>(
    from: D,
) -> Result<std::collections::BTreeMap<String, T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let all = std::collections::BTreeMap::<String, toml::Value>::deserialize(from)?;
    Ok(all
        .into_iter()
        .filter_map(|(name, entry)| Some((name, entry.try_into().ok()?)))
        .collect())
}

/// The keys of one player's table that are there.
#[derive(Default, Deserialize)]
#[serde(default)]
struct SomePadBindings {
    up: Option<String>,
    down: Option<String>,
    left: Option<String>,
    right: Option<String>,
    a: Option<String>,
    b: Option<String>,
    select: Option<String>,
    start: Option<String>,
}

impl PadBindings {
    /// Read a player's table; a button it leaves out has that player's default.
    fn over<'de, D: serde::Deserializer<'de>>(from: D, base: Self) -> Result<Self, D::Error> {
        let some = SomePadBindings::deserialize(from)?;
        Ok(Self {
            up: some.up.unwrap_or(base.up),
            down: some.down.unwrap_or(base.down),
            left: some.left.unwrap_or(base.left),
            right: some.right.unwrap_or(base.right),
            a: some.a.unwrap_or(base.a),
            b: some.b.unwrap_or(base.b),
            select: some.select.unwrap_or(base.select),
            start: some.start.unwrap_or(base.start),
        })
    }

    fn over_player1<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        Self::over(from, Self::default_player1())
    }

    fn over_player2<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        Self::over(from, Self::default_player2())
    }

    fn over_player3<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        Self::over(from, Self::default_player3())
    }

    fn over_player4<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        Self::over(from, Self::default_player4())
    }
}

impl PadBindings {
    /// Reasonable player-1 defaults (arrows + Z/X + `RShift` + Enter).
    #[must_use]
    pub fn default_player1() -> Self {
        Self {
            up: "ArrowUp".into(),
            down: "ArrowDown".into(),
            left: "ArrowLeft".into(),
            right: "ArrowRight".into(),
            a: "KeyZ".into(),
            b: "KeyX".into(),
            select: "ShiftRight".into(),
            start: "Enter".into(),
        }
    }

    /// Player-2 defaults (WASD + Q/E + L/P).
    #[must_use]
    pub fn default_player2() -> Self {
        Self {
            up: "KeyW".into(),
            down: "KeyS".into(),
            left: "KeyA".into(),
            right: "KeyD".into(),
            a: "KeyQ".into(),
            b: "KeyE".into(),
            // v2.7.3 (DESK-02): was `KeyL`, which P3's IJKL cluster also uses
            // for Right. `R` sits beside the Q / E face buttons.
            select: "KeyR".into(),
            start: "KeyP".into(),
        }
    }

    /// Player-3 defaults (v1.7.0, Four Score): the IJKL cluster +
    /// surrounding keys — I/K/J/L = D-pad, U = A, O = B, `Comma` = Select,
    /// `Period` = Start. Chosen to avoid clashing with the P1 (arrows +
    /// Z/X) and P2 (WASD + Q/E + R/P) layouts on a single keyboard;
    /// `no_two_default_bindings_share_a_key` enforces it.
    #[must_use]
    pub fn default_player3() -> Self {
        Self {
            up: "KeyI".into(),
            down: "KeyK".into(),
            left: "KeyJ".into(),
            right: "KeyL".into(),
            a: "KeyU".into(),
            b: "KeyO".into(),
            // v2.7.3 (DESK-02): was `KeyM`, also the menu-bar toggle and the
            // microphone. `Comma` sits beside Start on `Period`.
            select: "Comma".into(),
            start: "Period".into(),
        }
    }

    /// Player-4 defaults (v1.7.0, Four Score): the numpad — 8/2/4/6 =
    /// D-pad, 7 = A, 9 = B, 1 = Select, 3 = Start. Non-conflicting with
    /// the P1/P2/P3 layouts.
    #[must_use]
    pub fn default_player4() -> Self {
        Self {
            up: "Numpad8".into(),
            down: "Numpad2".into(),
            left: "Numpad4".into(),
            right: "Numpad6".into(),
            a: "Numpad7".into(),
            b: "Numpad9".into(),
            select: "Numpad1".into(),
            start: "Numpad3".into(),
        }
    }
}

/// Per-pad gamepad mapping (v1.6.0).
///
/// Each face/d-pad value is a `gilrs::Button` name as a string (matches
/// the `Debug` representation of `gilrs::Button`, e.g. `"South"`,
/// `"DPadUp"`, `"Start"`). See [`crate::input::parse_gamepad_button`]
/// for the lookup. The analog-stick D-pad emulation reads
/// [`Self::axis_deadzone`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GamepadBindings {
    /// D-pad up.
    pub up: String,
    /// D-pad down.
    pub down: String,
    /// D-pad left.
    pub left: String,
    /// D-pad right.
    pub right: String,
    /// A button.
    pub a: String,
    /// B button.
    pub b: String,
    /// Select.
    pub select: String,
    /// Start.
    pub start: String,
    /// Left-analog-stick deflection (absolute value, 0.0..=1.0) past
    /// which the stick is treated as a D-pad press. Defaults to 0.5.
    #[serde(default = "default_axis_deadzone")]
    pub axis_deadzone: f32,
}

const fn default_axis_deadzone() -> f32 {
    0.5
}

impl GamepadBindings {
    /// The legacy hardcoded Xbox-style layout (South=A, West=B,
    /// Start=Start, Select=Back/Select, `DPad`=D-pad). This is the serde
    /// default for both pads, so a config with no `[input.gamepad*]`
    /// section reproduces the pre-v1.6.0 behaviour exactly.
    #[must_use]
    pub fn default_xbox() -> Self {
        Self {
            up: "DPadUp".into(),
            down: "DPadDown".into(),
            left: "DPadLeft".into(),
            right: "DPadRight".into(),
            a: "South".into(),
            b: "West".into(),
            select: "Select".into(),
            start: "Start".into(),
            axis_deadzone: default_axis_deadzone(),
        }
    }
}

impl Default for GamepadBindings {
    fn default() -> Self {
        Self::default_xbox()
    }
}

/// System bindings (non-pad).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct SystemBindings {
    /// Quit (closes window cleanly).
    pub quit: String,
    /// Save state to the most-recent slot (slot 0).
    pub save_state: String,
    /// Load state from the most-recent slot (slot 0).
    pub load_state: String,
    /// Hold to rewind frame-by-frame.
    pub rewind: String,
    /// Hard reset (warm boot).
    pub reset: String,
    /// Power cycle (cold boot).
    pub power_cycle: String,
    /// Toggle the status-bar `RetroAchievements` read-out between its compact and
    /// long-form variants (defaults to `~`, i.e. `Backquote`).
    ///
    /// The field name is historical: this key toggled the debugger overlay until
    /// v1.7.0 retired that overlay, and renaming it would break every existing
    /// `config.toml`. Documented rather than renamed.
    #[serde(default = "default_debug_overlay")]
    pub debug_overlay: String,
    /// Open the rfd file-picker to load a different ROM (default `F12`).
    #[serde(default = "default_open_rom")]
    pub open_rom: String,
    /// Toggle TAS movie recording (default `F6`).
    #[serde(default = "default_movie_record")]
    pub movie_record: String,
    /// Toggle TAS movie playback (default `F7`).
    #[serde(default = "default_movie_play")]
    pub movie_play: String,
    /// Branch the current playback into a new recording (default `F8`).
    #[serde(default = "default_movie_branch")]
    pub movie_branch: String,
    /// Cycle the inserted Famicom Disk System disk side (default `F9`):
    /// eject -> side 1 -> side 2 -> ... -> wrap. Only active when an FDS
    /// game is loaded. `#[serde(default)]` so older configs keep loading.
    #[serde(default = "default_disk_swap")]
    pub disk_swap: String,
    /// Insert a Vs. System coin (default `F10`). Only active when a Vs. System
    /// game is loaded. `#[serde(default)]` so older configs keep loading.
    #[serde(default = "default_insert_coin")]
    pub insert_coin: String,
    /// v3.8.2 — restart the ghost race (default `BracketLeft`), during it and right
    /// after it. `#[serde(default)]` so older configs keep loading.
    #[serde(default = "default_race_restart")]
    pub race_restart: String,
    /// v3.8.2 — turn the ghost off (default `BracketRight`).
    /// `#[serde(default)]` so older configs keep loading.
    #[serde(default = "default_race_ghost_off")]
    pub race_ghost_off: String,
    /// v1.0.0 (BUG-2) — toggle borderless fullscreen (default `F11`).
    /// `#[serde(default)]` so older configs keep loading.
    #[serde(default = "default_fullscreen")]
    pub fullscreen: String,
    /// v1.0.0 — toggle the always-on menu bar (default `KeyM`). The keyboard
    /// path back to the menu bar after hiding it from the View menu.
    /// `#[serde(default)]` so older configs keep loading.
    #[serde(default = "default_toggle_menu_bar")]
    pub toggle_menu_bar: String,
    /// Hold to fast-forward (run unthrottled, audio muted) (default `Tab`).
    /// `#[serde(default)]` so older configs keep loading.
    #[serde(default = "default_fast_forward")]
    pub fast_forward: String,
    /// Step one frame while paused (default `Backslash`).
    /// `#[serde(default)]` so older configs keep loading.
    #[serde(default = "default_frame_advance")]
    pub frame_advance: String,
    /// v1.0.0 (UX3 BUG-1) — toggle pause/resume (default `Space`).
    /// `#[serde(default)]` so older configs keep loading.
    #[serde(default = "default_pause")]
    pub pause: String,
    /// v1.0.0 — step the emulation speed up one preset (default `Equal`).
    /// `#[serde(default)]` so older configs keep loading.
    #[serde(default = "default_speed_up")]
    pub speed_up: String,
    /// v1.0.0 — step the emulation speed down one preset (default `Minus`).
    /// `#[serde(default)]` so older configs keep loading.
    #[serde(default = "default_speed_down")]
    pub speed_down: String,
    /// v1.0.0 — reset the emulation speed to 100% (default `Digit0`).
    /// `#[serde(default)]` so older configs keep loading.
    #[serde(default = "default_speed_reset")]
    pub speed_reset: String,
}

fn default_debug_overlay() -> String {
    "Backquote".into()
}

fn default_open_rom() -> String {
    "F12".into()
}

fn default_movie_record() -> String {
    "F6".into()
}

fn default_movie_play() -> String {
    "F7".into()
}

fn default_movie_branch() -> String {
    "F8".into()
}

fn default_disk_swap() -> String {
    "F9".into()
}

fn default_race_restart() -> String {
    "BracketLeft".into()
}

fn default_race_ghost_off() -> String {
    "BracketRight".into()
}

fn default_insert_coin() -> String {
    "F10".into()
}

fn default_fullscreen() -> String {
    "F11".into()
}

fn default_toggle_menu_bar() -> String {
    "KeyM".into()
}

fn default_fast_forward() -> String {
    "Tab".into()
}

fn default_frame_advance() -> String {
    "Backslash".into()
}

fn default_pause() -> String {
    "Space".into()
}

fn default_speed_up() -> String {
    "Equal".into()
}

fn default_speed_down() -> String {
    "Minus".into()
}

fn default_speed_reset() -> String {
    "Digit0".into()
}

impl Default for SystemBindings {
    fn default() -> Self {
        Self {
            quit: "Escape".into(),
            save_state: "F1".into(),
            load_state: "F4".into(),
            rewind: "F5".into(),
            reset: "F2".into(),
            power_cycle: "F3".into(),
            debug_overlay: default_debug_overlay(),
            open_rom: default_open_rom(),
            movie_record: default_movie_record(),
            movie_play: default_movie_play(),
            movie_branch: default_movie_branch(),
            disk_swap: default_disk_swap(),
            insert_coin: default_insert_coin(),
            race_restart: default_race_restart(),
            race_ghost_off: default_race_ghost_off(),
            fullscreen: default_fullscreen(),
            toggle_menu_bar: default_toggle_menu_bar(),
            fast_forward: default_fast_forward(),
            frame_advance: default_frame_advance(),
            pause: default_pause(),
            speed_up: default_speed_up(),
            speed_down: default_speed_down(),
            speed_reset: default_speed_reset(),
        }
    }
}

/// Rewind capture configuration.
///
/// A key the table leaves out is a default. Until v3.8.2 one missing key had the
/// whole file refused.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct RewindConfig {
    /// Whether the rewind ring is enabled at startup.
    pub enabled: bool,
    /// The memory the history may use, in MiB. `None` in a file from before
    /// v3.8.2, where [`Self::max_seconds`] still decides. Read it through
    /// [`Self::budget_bytes`] / [`Self::memory_mib`]. (Its own `default`: absent
    /// has to stay `None`, not become the new default of 32.)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_mib: Option<u32>,
    /// What `memory_mib` was until v3.8.2: called seconds, but only ever a memory
    /// budget, the same 32 MiB for every value from 3 up. Still written, always: an
    /// older version refuses a `[rewind]` table without it, and with it the whole
    /// file, and would start from defaults.
    pub max_seconds: u32,
    /// Keyframe period in frames.
    pub keyframe_period: u32,
}

impl Default for RewindConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            memory_mib: Some(32),
            max_seconds: 60,
            keyframe_period: 60,
        }
    }
}

impl RewindConfig {
    /// The limits a player can choose, in MiB. The top is eight times what every
    /// version before v3.8.2 used at most: hours of most games.
    pub const MEMORY_MIB: core::ops::RangeInclusive<u32> = 1..=256;

    /// The memory the rewind history may use, in bytes.
    ///
    /// A file without `memory_mib` keeps exactly the budget it had: `max_seconds`
    /// of 60 fps frames at 200 KiB, one second at least and 32 MiB at most. That
    /// is 32 MiB for 3 seconds and more, and less for 1 and 2.
    #[must_use]
    pub fn budget_bytes(&self) -> usize {
        const MIB: u64 = 1024 * 1024;
        let bytes = self.memory_mib.map_or_else(
            || ((u64::from(self.max_seconds) * 60).max(60) * 200 * 1024).min(32 * MIB),
            |mib| u64::from(mib.clamp(*Self::MEMORY_MIB.start(), *Self::MEMORY_MIB.end())) * MIB,
        );
        // At most 256 MiB, which fits every target's `usize`.
        usize::try_from(bytes).unwrap_or(usize::MAX)
    }

    /// The limit to show, in whole MiB (an old budget of 11.7 shows as 12).
    #[must_use]
    pub fn memory_mib(&self) -> u32 {
        u32::try_from(self.budget_bytes().div_ceil(1024 * 1024)).unwrap_or(u32::MAX)
    }

    /// Choose a limit, held to [`Self::MEMORY_MIB`]. The old key gets the budget an older version
    /// would show as this one or the next above it: 12 or 24 (11.7 and 23.4 MiB),
    /// else its largest, 32, for one that reads this file later.
    pub const fn set_memory_mib(&mut self, mib: u32) {
        let mib = if mib > *Self::MEMORY_MIB.end() {
            *Self::MEMORY_MIB.end()
        } else if mib < *Self::MEMORY_MIB.start() {
            *Self::MEMORY_MIB.start()
        } else {
            mib
        };
        self.memory_mib = Some(mib);
        self.max_seconds = match mib {
            0..=12 => 1,
            13..=24 => 2,
            _ => 60,
        };
    }
}

/// Graphics configuration.
// `crt_scanline` is an `f32`, so this config is `PartialEq` only (not `Eq`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GraphicsConfig {
    /// wgpu present mode: `"Mailbox"` (default), `"Fifo"`, or
    /// `"Immediate"`. The native frontend paces frames on a wall clock,
    /// so `"Mailbox"` (no vsync gate) avoids the double-pacing beat that
    /// `"Fifo"` (vsync) produces against the display refresh. Falls back
    /// to `"Fifo"` automatically when the backend lacks the requested
    /// mode.
    pub present_mode: String,
    /// NTSC filter setting: `"off"`, `"composite"`, `"rgb"`, or
    /// `"composite-rt"`. Defaults to `"off"`. `"composite"` / `"rgb"` run the
    /// simplified Blargg-style blur as a wgsl post-pass between the PPU
    /// framebuffer texture and the letterbox blit. `"composite-rt"` (T-110-A1)
    /// runs the true composite `NES_NTSC` filter (Bisqwit algorithm): it
    /// reconstructs the analog signal from the PPU's palette-index framebuffer
    /// and demodulates it back to RGB, for genuine dot-crawl / fringing
    /// artifacts. All are presentation-only (no core / accuracy impact).
    #[serde(default = "default_ntsc_filter")]
    pub ntsc_filter: String,
    /// v2.8.0 Phase 2 — frame-pacing regime (the canonical display-sync
    /// matrix; native only, the wasm rAF loop has its own pacing):
    ///
    /// - `"auto"` (default): when the monitor's refresh rate is within 0.5%
    ///   of the ROM's nominal rate (NTSC 60.0988 / PAL 50.007), sync to the
    ///   display (`"display"` behavior); otherwise fall back to
    ///   `"wallclock"`.
    /// - `"display"`: Fifo (vsync) is the clock — exactly one emulated
    ///   frame per display refresh; the tiny speed bend (≤0.5%) is
    ///   invisible and the audio DRC absorbs the rate difference. Zero
    ///   judder on fixed ~60 Hz panels.
    /// - `"vrr"`: for G-Sync/FreeSync displays — Fifo + the wall-clock
    ///   pacer at the exact console rate; the variable-refresh display
    ///   follows the emulator. Best used fullscreen (compositors generally
    ///   engage VRR only for fullscreen surfaces).
    /// - `"wallclock"`: the pre-v2.8.0 behavior — wall-clock pacer +
    ///   the configured present mode (Mailbox default). Right for
    ///   high-refresh fixed panels (120/144 Hz) without VRR.
    #[serde(default = "default_pacing_mode")]
    pub pacing_mode: String,
    /// v2.8.0 Phase 2 — swapchain `desired_maximum_frame_latency` (1 or 2).
    /// 1 = lowest display latency, 2 (default) = more scheduling slack.
    #[serde(default = "default_max_frame_latency")]
    pub max_frame_latency: u32,
    /// v1.0.0 — crop the top + bottom 8 NES scanlines (the CRT-overscan
    /// region many games leave noisy / scrolling-garbage in). Default
    /// `false` so the default presentation is byte-identical (the full
    /// 256x240 framebuffer is blitted). When on, the letterbox blit samples
    /// only the inner 256x224 source rect — a presentation-layer UV change,
    /// no core / framebuffer change.
    #[serde(default)]
    pub hide_overscan: bool,
    /// v1.1.0 beta.1 — CRT / scanline post-process pass. Default `false` (the
    /// presentation is byte-identical when off). Mutually exclusive with the NTSC
    /// filter at render time (CRT wins when both are set). A presentation-layer
    /// wgsl pass; no core / framebuffer change.
    #[serde(default)]
    pub crt_filter: bool,
    /// v1.1.0 beta.1 — CRT scanline intensity (`0.0` = none .. `1.0` = strong),
    /// applied live. Default `0.5`.
    #[serde(default = "default_crt_scanline")]
    pub crt_scanline: f32,
    /// v1.1.0 beta.1 (T-110-A3) — path to a loaded `.pal` palette file (64-entry,
    /// 192-byte form; longer files use the first 64 colours). `None` (default) =
    /// the built-in palette, byte-identical presentation. A custom palette
    /// re-tints the displayed framebuffer only — no core / accuracy impact.
    #[serde(default)]
    pub palette_file: Option<std::path::PathBuf>,
    /// v1.2.0 C1 — live contrast knob for the true-composite (`"composite-rt"`,
    /// Bisqwit) NTSC filter. Picture contrast factor is `(contrast + 1)^2`.
    /// Default `0.0` ([`crate::ntsc_bisqwit::NtscKnobs::DEFAULT`]) is byte-identical
    /// to the previous hardcoded value. Output-only; no core / accuracy impact.
    #[serde(default = "default_ntsc_contrast")]
    pub ntsc_contrast: f32,
    /// v1.2.0 C1 — live saturation knob for the Bisqwit NTSC filter. Chroma gain
    /// factor is `(saturation + 1)^2`. Default `0.0` = byte-identical.
    #[serde(default = "default_ntsc_saturation")]
    pub ntsc_saturation: f32,
    /// v1.2.0 C1 — live brightness knob for the Bisqwit NTSC filter (additive luma
    /// offset). Default `0.0` = byte-identical.
    #[serde(default = "default_ntsc_brightness")]
    pub ntsc_brightness: f32,
    /// v1.2.0 C1 — live hue knob (degrees) for the Bisqwit NTSC filter, applied as
    /// a rotation of the demodulated (I, Q) vector. Default `0.0` = byte-identical.
    #[serde(default = "default_ntsc_hue")]
    pub ntsc_hue: f32,
    /// v1.2.0 C2 — the composable post-process shader stack. `#[serde(default)]`
    /// = an EMPTY stack, so a pre-C2 config (with no `[graphics.shader_stack]`
    /// key) loads byte-identically and the renderer takes the unchanged
    /// direct-blit / legacy-filter path. A non-empty stack engages the ping-pong
    /// shader executor. Presentation-only; no core / accuracy impact.
    #[serde(default)]
    pub shader_stack: crate::shader_pass::ShaderStackConfig,
    /// v1.2.0 C2 — saved named shader-stack presets (the CRT preset bank +
    /// user-saved stacks). Persisted under `[graphics.shader_presets]`.
    ///
    /// `#[serde(default)]` is a **load** guarantee — it says nothing about what
    /// SAVE writes. v2.3.9 corrected the claim here and deliberately left the
    /// behaviour, because changing what a shipped feature writes is a separate
    /// decision from fixing a false claim. v2.4.0 item D is where that decision
    /// belongs, and `skip_serializing_if` is it: an empty bank now writes
    /// nothing, so a user who has never saved a preset carries a config that
    /// round-trips byte-identically instead of gaining an empty table on their
    /// first save.
    #[serde(
        default,
        skip_serializing_if = "crate::shader_pass::ShaderPresetBank::is_empty"
    )]
    pub shader_presets: crate::shader_pass::ShaderPresetBank,
    /// v1.2.0 beta.2 (Workstream C3) — per-game HD-pack paths, keyed on the
    /// ROM SHA-256 (hex). When the loaded ROM's hash has an entry here AND the
    /// `hd-pack` feature is built in, the frontend loads the referenced pack
    /// (folder or `.zip`) and substitutes hi-res tiles at blit time. Empty by
    /// default and `#[serde(default)]`, so a pre-C3 config LOADS unchanged and
    /// the default presentation is unchanged. Presentation-only.
    ///
    /// `serde(default)` is a **load** guarantee only: it said nothing about what
    /// SAVE wrote, and the TOML serializer emitted an empty `[graphics.hd_packs]`
    /// table on the first save. v2.3.9 corrected that claim and deliberately left
    /// the behaviour alone, because changing what a shipped feature writes is a
    /// separate decision. v2.4.0 item D makes it: `skip_serializing_if` keeps the
    /// key out of the file until there is a mapping to store, matching
    /// `input.latency_reports`, so "loads unchanged" and "round-trips
    /// byte-identically" are now both true rather than only the first.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub hd_packs: std::collections::BTreeMap<String, std::path::PathBuf>,
    /// v1.5.0 "Lens" Workstream D1 — per-side overscan crop, in NES pixels. The
    /// legacy [`Self::hide_overscan`] toggle is the equivalent of an
    /// `8 px top + 8 px bottom` crop; this finer control lets the user trim each
    /// edge independently (WYSIWYG, live). Default `(0,0,0,0)` (the full
    /// 256x240 framebuffer) is byte-identical to today's presentation when
    /// `hide_overscan` is also off. Presentation-only; no core change.
    #[serde(default)]
    pub overscan: Overscan,
    /// v1.5.0 "Lens" Workstream D1 — named custom palette bank. Each entry is a
    /// user-saved 64-colour base palette (edited in the in-app palette editor or
    /// imported from a `.pal`). `#[serde(default)]` = empty, so a pre-D1 config
    /// loads byte-identically. The selected palette (if any) is named by
    /// [`Self::active_palette`]; an unselected / missing name uses the built-in
    /// palette. Presentation-only (re-tints the displayed framebuffer).
    #[serde(default)]
    pub palettes: PaletteBank,
    /// v1.5.0 "Lens" Workstream D1 — the name of the active entry in
    /// [`Self::palettes`], or `None` for the built-in palette (or the legacy
    /// [`Self::palette_file`]). `#[serde(default)]` = `None`, byte-identical.
    #[serde(default)]
    pub active_palette: Option<String>,
    /// v3.7.4 `VC-2` — a decoder-matrix palette preset
    /// (`rustynes_ppu::DecoderPreset::id`, for example `"cxa1870s-japan"`): the
    /// 64-colour base decoded under a TV chip's published demodulation axes.
    /// Chosen in the same selector as [`Self::active_palette`] and mutually
    /// exclusive with it; [`Self::ntsc_palette_enabled`] still takes precedence.
    /// `None` (the default) is never written (TOML has no null, so the
    /// serializer omits a `None` field, as for [`Self::active_palette`]), and a
    /// config without it loads and round-trips byte-identically. An unknown id
    /// falls back as if unset.
    #[serde(default)]
    pub palette_preset: Option<String>,
    /// v2.1.2 "Fathom" F1.4 — when `true`, the PPU base palette is *generated*
    /// from the composite waveform model (`rustynes_ppu::generate_base_palette`,
    /// tuned by [`Self::ntsc_palette`]) instead of the hand-authored built-in.
    /// It takes precedence over the named bank + legacy `.pal`. **Default
    /// `false`**, so the shipped presentation keeps the built-in palette and is
    /// byte-identical (the generated palette changes framebuffer output, hence
    /// it is opt-in). Presentation-only; no core / accuracy impact.
    #[serde(default)]
    pub ntsc_palette_enabled: bool,
    /// v2.1.2 "Fathom" F1.4 — parameters for the generated NTSC palette (used
    /// only when [`Self::ntsc_palette_enabled`]). `#[serde(default)]` = the
    /// neutral calibration, so a pre-F1.4 config loads unchanged.
    #[serde(default)]
    pub ntsc_palette: NtscPaletteConfig,
    /// v2.1.2 "Fathom" F2.1 — Vs. `DualSystem` two-screen layout: `"side-by-side"`
    /// (default, `512x240`) or `"stacked"` (`256x480`). Only used while a
    /// `DualSystem` cabinet is loaded; irrelevant to single-console presentation.
    #[serde(default = "default_dual_screen_layout")]
    pub dual_screen_layout: String,
}

fn default_dual_screen_layout() -> String {
    "side-by-side".to_string()
}

/// v2.1.2 "Fathom" F1.4 — serializable mirror of `rustynes_ppu::NtscPaletteParams`.
///
/// A config can't reference the core type directly and stay `Deserialize`-stable,
/// so this mirrors its fields; [`Self::to_params`] converts to the core type
/// consumed by `generate_base_palette`. `f64` fields, so `PartialEq` only.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct NtscPaletteConfig {
    /// Chroma gain (`1.0` neutral, `0.0` grayscale).
    #[serde(default = "default_ntsc_pal_saturation")]
    pub saturation: f64,
    /// Global hue rotation in subcarrier-phase units (1 unit = 30°); `0.0` std.
    #[serde(default)]
    pub hue: f64,
    /// Luma contrast about mid-gray (`1.0` neutral).
    #[serde(default = "default_ntsc_pal_contrast")]
    pub contrast: f64,
    /// Overall luma gain (`1.0` neutral).
    #[serde(default = "default_ntsc_pal_brightness")]
    pub brightness: f64,
    /// Display gamma for the `f^(2.2/gamma)` correction (`1.8` default).
    #[serde(default = "default_ntsc_pal_gamma")]
    pub gamma: f64,
}

const fn default_ntsc_pal_saturation() -> f64 {
    1.0
}
const fn default_ntsc_pal_contrast() -> f64 {
    1.0
}
const fn default_ntsc_pal_brightness() -> f64 {
    1.0
}
const fn default_ntsc_pal_gamma() -> f64 {
    1.8
}

impl Default for NtscPaletteConfig {
    fn default() -> Self {
        Self {
            saturation: default_ntsc_pal_saturation(),
            hue: 0.0,
            contrast: default_ntsc_pal_contrast(),
            brightness: default_ntsc_pal_brightness(),
            gamma: default_ntsc_pal_gamma(),
        }
    }
}

impl NtscPaletteConfig {
    /// Convert to the core synthesizer's parameter type.
    #[must_use]
    pub const fn to_params(self) -> rustynes_core::rustynes_ppu::NtscPaletteParams {
        rustynes_core::rustynes_ppu::NtscPaletteParams {
            saturation: self.saturation,
            hue: self.hue,
            contrast: self.contrast,
            brightness: self.brightness,
            gamma: self.gamma,
        }
    }
}

/// v1.5.0 "Lens" Workstream D1 — per-side overscan crop in NES pixels.
///
/// The cropped image samples the inner `(256 - left - right) x (240 - top -
/// bottom)` source rect; the renderer letterboxes it to keep the aspect. All
/// zero (the default) is byte-identical to the uncropped presentation. The
/// per-side values are clamped so the visible region never collapses.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct Overscan {
    /// Scanlines cropped from the top edge (0..=112).
    #[serde(default)]
    pub top: u8,
    /// Scanlines cropped from the bottom edge (0..=112).
    #[serde(default)]
    pub bottom: u8,
    /// Columns cropped from the left edge (0..=120).
    #[serde(default)]
    pub left: u8,
    /// Columns cropped from the right edge (0..=120).
    #[serde(default)]
    pub right: u8,
}

impl Overscan {
    /// Clamp each side so at least 16 px of width + height always remain
    /// visible (mirrors the renderer's guard). Returns a copy.
    #[must_use]
    pub fn clamped(self) -> Self {
        // Capping each side independently already guarantees at least 16 px of
        // width + height remain visible (top + bottom <= 224 <= 240 - 16 and
        // left + right <= 240 <= 256 - 16), so no proportional trim is needed.
        Self {
            top: self.top.min(112),
            bottom: self.bottom.min(112),
            left: self.left.min(120),
            right: self.right.min(120),
        }
    }

    /// `true` when no side is cropped (the byte-identical default).
    #[must_use]
    pub const fn is_zero(self) -> bool {
        self.top == 0 && self.bottom == 0 && self.left == 0 && self.right == 0
    }
}

/// v1.5.0 "Lens" Workstream D1 — a named 64-colour base palette (RGB triples).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CustomPalette {
    /// The 64 base colours, `[R, G, B]` each (the same form [`parse_pal`]
    /// produces). Emphasis is applied by the PPU LUT as for the built-in.
    pub colors: Vec<[u8; 3]>,
}

impl CustomPalette {
    /// Build from a fixed 64-entry base palette.
    #[must_use]
    pub fn from_base(base: [[u8; 3]; 64]) -> Self {
        Self {
            colors: base.to_vec(),
        }
    }

    /// Materialize the 64-entry base palette the core expects, padding with
    /// black / truncating if the stored vector is the wrong length (defensive
    /// against hand-edited configs).
    #[must_use]
    pub fn to_base(&self) -> [[u8; 3]; 64] {
        let mut base = [[0u8; 3]; 64];
        for (dst, src) in base.iter_mut().zip(self.colors.iter()) {
            *dst = *src;
        }
        base
    }
}

/// v1.5.0 "Lens" Workstream D1 — the named-palette bank (`name -> palette`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct PaletteBank {
    /// Saved custom palettes, keyed by user-chosen name.
    #[serde(default, deserialize_with = "entries_that_load")]
    pub palettes: std::collections::BTreeMap<String, CustomPalette>,
}

fn default_ntsc_filter() -> String {
    "off".into()
}

/// Serde default for [`GraphicsConfig::ntsc_contrast`] — Bisqwit's neutral value.
const fn default_ntsc_contrast() -> f32 {
    crate::ntsc_bisqwit::NtscKnobs::DEFAULT.contrast
}

/// Serde default for [`GraphicsConfig::ntsc_saturation`].
const fn default_ntsc_saturation() -> f32 {
    crate::ntsc_bisqwit::NtscKnobs::DEFAULT.saturation
}

/// Serde default for [`GraphicsConfig::ntsc_brightness`].
const fn default_ntsc_brightness() -> f32 {
    crate::ntsc_bisqwit::NtscKnobs::DEFAULT.brightness
}

/// Serde default for [`GraphicsConfig::ntsc_hue`].
const fn default_ntsc_hue() -> f32 {
    crate::ntsc_bisqwit::NtscKnobs::DEFAULT.hue
}

const fn default_crt_scanline() -> f32 {
    0.5
}

fn default_pacing_mode() -> String {
    "auto".into()
}

const fn default_max_frame_latency() -> u32 {
    2
}

impl Default for GraphicsConfig {
    fn default() -> Self {
        Self {
            // Default to `Mailbox` so the wall-clock frame pacer
            // (`App::pace_frames`, NTSC 60.098 Hz) is the single timing
            // authority. With `Fifo` (vsync) the surface ALSO gates on the
            // display's refresh; on a 60 Hz panel the two clocks beat and
            // drop/double one frame every ~10 s — the visible stutter.
            // `select_present_mode` transparently falls back to `Fifo`
            // when the backend does not advertise `Mailbox`.
            present_mode: "Mailbox".into(),
            ntsc_filter: default_ntsc_filter(),
            pacing_mode: default_pacing_mode(),
            max_frame_latency: default_max_frame_latency(),
            hide_overscan: false,
            crt_filter: false,
            crt_scanline: default_crt_scanline(),
            palette_file: None,
            ntsc_contrast: default_ntsc_contrast(),
            ntsc_saturation: default_ntsc_saturation(),
            ntsc_brightness: default_ntsc_brightness(),
            ntsc_hue: default_ntsc_hue(),
            shader_stack: crate::shader_pass::ShaderStackConfig::default(),
            shader_presets: crate::shader_pass::ShaderPresetBank::default(),
            hd_packs: std::collections::BTreeMap::new(),
            overscan: Overscan::default(),
            palettes: PaletteBank::default(),
            active_palette: None,
            palette_preset: None,
            ntsc_palette_enabled: false,
            ntsc_palette: NtscPaletteConfig::default(),
            dual_screen_layout: default_dual_screen_layout(),
        }
    }
}

/// Parse a `.pal` palette file into a 64-entry RGB base palette.
///
/// Accepts the common 192-byte (64 colours × 3) form; longer files (e.g. a 512-entry Mesen
/// palette) use the first 64 colours. Returns `None` if the file is too short.
#[must_use]
pub fn parse_pal(bytes: &[u8]) -> Option<[[u8; 3]; 64]> {
    if bytes.len() < 192 {
        return None;
    }
    let mut pal = [[0u8; 3]; 64];
    for (i, chunk) in bytes[..192].as_chunks::<3>().0.iter().enumerate() {
        pal[i] = [chunk[0], chunk[1], chunk[2]];
    }
    Some(pal)
}

/// Read and parse the `.pal` file at `path` for the current session.
///
/// Deliberately takes no config: a failure here must not change what the user
/// configured. A read error can be transient (a network share that dropped, a
/// USB drive not yet mounted), and until v2.9.3 the caller answered any failure
/// by clearing `[graphics] palette_file` and saving the config, so the setting
/// was gone for good (review thread on #39). The caller now falls back to the
/// built-in palette for this session only and keeps the path.
///
/// # Errors
///
/// A human-readable reason naming the path: the I/O error, or that the file is
/// shorter than the 192 bytes a 64-colour palette needs.
///
/// Reads at most 192 bytes, whatever the file's size.
#[cfg(not(target_arch = "wasm32"))]
pub fn load_pal_file(path: &std::path::Path) -> Result<[[u8; 3]; 64], String> {
    use std::io::Read as _;
    // Read at most the 192 bytes `parse_pal` uses. The path is user-supplied,
    // so an unbounded read of a huge file, a FIFO or a device would allocate
    // without limit (agy on #571). A longer `.pal` (e.g. 1,536 bytes with the
    // emphasis variants) still loads its first 64 colours, as before.
    let io_err = |e: std::io::Error| format!("palette file {}: {e}", path.display());
    // A FIFO blocks inside `open` until a writer appears, so the regular-file
    // check comes first (v3.5.1 promised it for palettes; Antigravity on #630
    // found this reader still opened the path directly). It also refuses a
    // device such as `/dev/zero`, which the 192-byte bound alone allowed.
    crate::bounded_read::regular_file_metadata(path).map_err(io_err)?;
    let mut bytes = Vec::with_capacity(192);
    std::fs::File::open(path)
        .and_then(|f| f.take(192).read_to_end(&mut bytes))
        .map_err(io_err)?;
    parse_pal(&bytes).ok_or_else(|| {
        format!(
            "palette file {} is {} bytes; a palette needs at least 192",
            path.display(),
            bytes.len()
        )
    })
}

/// Audio configuration.
//
// Not `Eq`: the v1.0.0 `volume` field is an `f32`, so the section is
// `PartialEq` only (matching `Config`, which already drops `Eq` for the
// gamepad deadzone). Not `Copy` since v1.7.0 H3: the `output_device` name is an
// owned `Option<String>`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
// Several independent on/off audio settings (mute / DRC / EQ enable / 20-band
// mode); they are unrelated config flags, not a state machine.
#[allow(clippy::struct_excessive_bools)]
pub struct AudioConfig {
    /// Preferred host sample rate (Hz). The actual rate may differ if
    /// CPAL refuses; the emulator and APU rebuild themselves at the
    /// negotiated rate.
    pub sample_rate: u32,
    /// v2.8.0 Phase 1 — buffered-audio latency target in milliseconds: the
    /// dynamic-rate-control servo holds the queue at this level and the
    /// start-gate waits for it before playback (clamped to 20..=250 at
    /// use). Lower = less audio latency; higher = more stall tolerance.
    #[serde(default = "default_audio_latency_ms")]
    pub latency_ms: u32,
    /// v2.8.0 Phase 1 — dynamic rate control on/off. On (default) nudges
    /// the output rate ±0.5% from queue occupancy so audio never underruns
    /// (silence gaps) or overruns (dropped-sample pops) from clock drift;
    /// off is a bit-exact passthrough of the core's samples.
    #[serde(default = "default_audio_drc")]
    pub drc: bool,
    /// v1.0.0 — master output volume (0.0..=1.0, default 1.0). Applied at the
    /// single cpal consume point (post-resampler, lock-free); the core's
    /// produced samples are byte-identical regardless. Clamped on load.
    /// Default 1.0 = today's sound exactly.
    #[serde(default = "default_audio_volume")]
    pub volume: f32,
    /// v1.0.0 — master mute. When `true` the output gain is forced to 0
    /// (independent of [`Self::volume`]). Default `false`.
    #[serde(default)]
    pub muted: bool,
    /// v1.0.0 — per-APU-channel enable mask (a UI playback overlay, NOT NES
    /// hardware state). Bit 0 = pulse 1, 1 = pulse 2, 2 = triangle, 3 = noise,
    /// 4 = DMC, 5 = external/mapper audio. A cleared bit mutes that channel.
    /// Default `0x3F` (all six on) is byte-identical to today's mixer output —
    /// the deterministic core audio is unchanged unless a channel is muted.
    #[serde(default = "default_audio_channel_mask")]
    pub channel_mask: u8,
    /// v1.1.0 beta.2 (T-110-D2) — enable the frontend graphic EQ output stage.
    /// `false` (default) bypasses it entirely, so the audio is byte-identical
    /// to a build without the EQ.
    #[serde(default)]
    pub eq_enabled: bool,
    /// v1.1.0 beta.2 — per-band EQ gains in dB (−12..=+12) for the five fixed
    /// bands (60 / 240 / 1k / 3.8k / 12k Hz). All-zero (the default) is a flat,
    /// identity response. Clamped on use. Only consulted when [`Self::eq_enabled`].
    #[serde(default = "default_audio_eq_bands")]
    pub eq_bands: [f32; 5],
    /// v1.4.0 Workstream C — per-APU-channel output gain (a UI mixing overlay,
    /// NOT NES hardware state), generalizing [`Self::channel_mask`]. Index 0 =
    /// pulse 1, 1 = pulse 2, 2 = triangle, 3 = noise, 4 = DMC, 5 = external /
    /// mapper expansion audio (VRC6/VRC7/MMC5/Namco-163/Sunsoft-5B). Each gain is
    /// clamped to `0.0..=2.0` on use.
    ///
    /// Default (all `1.0`, `default_audio_channel_gain`) is byte-identical to
    /// today's mixer output — `#[serde(default = ...)]` so a pre-v1.4.0 config
    /// (with no `[audio] channel_gain` key) loads unchanged and the deterministic
    /// core audio + the oracle stay byte-identical until the user moves a slider.
    #[serde(default = "default_audio_channel_gain")]
    pub channel_gain: [f32; 6],
    /// v2.1.3 — the APU analog output-filter model: `"nes"` (default; the NES
    /// front-loader's 90 Hz high-pass + 14 kHz low-pass; up to v3.7.5 it also had
    /// a 440 Hz high-pass, since withdrawn), `"famicom"` (a 37 Hz high-pass —
    /// fuller bass), or `"clean"` (a ~10 Hz DC-block only — fullest,
    /// closest to Mesen2/FCEUX which omit the high-pass). Tonal only; channel
    /// content is unchanged and the selection is not saved in a state. `#[serde(default)]`
    /// = `"nes"`, so a pre-v2.1.3 config loads unchanged.
    #[serde(default = "default_audio_filter_model")]
    pub filter_model: String,
    /// v3.7.5 — play the EPSM expansion board 1.5 times louder against the
    /// console's own sound, the balance `MesenCE` uses. `false` (default) is the
    /// balance chosen by ear. The board's real level is not documented. Only
    /// games that use the EPSM are affected, and the save state never holds it.
    #[serde(default)]
    pub epsm_louder: bool,
    /// v3.7.5 — the user's own copy of the 8 KiB rhythm ROM the EPSM's six drums
    /// play from (`ym2608_adpcm_rom.bin`). Yamaha's data: never shipped,
    /// downloaded or committed. Unset (the default), EPSM games play without
    /// their drums and say so once when they start.
    #[serde(default)]
    pub epsm_rhythm_rom: Option<PathBuf>,
    /// v1.7.0 "Forge" H3 — select the 20-band graphic EQ (using [`Self::eq_bands_20`])
    /// instead of the classic 5-band voicing ([`Self::eq_bands`]). `false`
    /// (default) keeps the 5-band behaviour, so a pre-v1.7.0 config with no key
    /// loads byte-identical.
    #[serde(default)]
    pub eq_20_band: bool,
    /// v1.7.0 H3 — per-band gains in dB (−12..=+12) for the 20-band graphic EQ at
    /// the ISO third-octave centers. All-zero (the default) is flat (bypass) and
    /// byte-identical to a no-EQ build. Only consulted when [`Self::eq_enabled`]
    /// and [`Self::eq_20_band`].
    #[serde(default = "default_audio_eq_bands_20")]
    pub eq_bands_20: [f32; 20],
    /// v1.7.0 H3 — per-APU-channel stereo pan in `-1.0..=1.0` (−1 = hard left,
    /// 0 = center, +1 = hard right): index 0 = pulse 1 .. 5 = expansion. All
    /// `0.0` (the default) duplicates the mono master to L/R bit-for-bit, so the
    /// default output is byte-identical. (The frontend applies the average pan
    /// to the pre-mixed mono master; true per-channel panning awaits the v2.0
    /// core split.)
    #[serde(default = "default_audio_pan")]
    pub pan: [f32; 6],
    /// v1.7.0 H3 — reverb wet mix `0.0..=1.0`. `0.0` (default) = dry/bypass.
    #[serde(default)]
    pub reverb_mix: f32,
    /// v1.7.0 H3 — reverb room size `0.0..=1.0` (decay-time control).
    #[serde(default = "default_audio_reverb_room")]
    pub reverb_room: f32,
    /// v1.7.0 H3 — headphone crossfeed amount `0.0..=1.0`. `0.0` (default) =
    /// bypass.
    #[serde(default)]
    pub crossfeed: f32,
    /// v1.7.0 H3 — preferred output device name. `None` (default) = the system
    /// default device (today's behaviour). An unmatched / now-absent name also
    /// falls back to the default device.
    #[serde(default)]
    pub output_device: Option<String>,
    /// v1.7.0 H3 — master output volume multiplier `0.0..=1.0` applied across
    /// every context, on top of the per-context gains. `1.0` (default) is a
    /// no-op. (Distinct from [`Self::volume`], the existing single master
    /// slider; this is the per-context mixer's master leg.)
    #[serde(default = "default_audio_volume")]
    pub master_volume: f32,
    /// v1.7.0 H3 — gain applied while a game is running `0.0..=1.0`. `1.0`
    /// (default) is a no-op.
    #[serde(default = "default_audio_volume")]
    pub volume_game: f32,
}

/// Serde default for [`AudioConfig::eq_bands`] — flat (0 dB) across all bands.
const fn default_audio_eq_bands() -> [f32; 5] {
    [0.0; 5]
}

/// Serde default for [`AudioConfig::eq_bands_20`] — flat (0 dB) across 20 bands.
const fn default_audio_eq_bands_20() -> [f32; 20] {
    [0.0; 20]
}

/// Serde default for [`AudioConfig::pan`] — all center (`0.0`).
const fn default_audio_pan() -> [f32; 6] {
    [0.0; 6]
}

/// Serde default for [`AudioConfig::reverb_room`] — a medium room.
const fn default_audio_reverb_room() -> f32 {
    0.5
}

/// Serde default for [`AudioConfig::channel_gain`] — unity (`1.0`) across all
/// six channels (byte-identical to the un-scaled mix).
const fn default_audio_channel_gain() -> [f32; 6] {
    [1.0; 6]
}

/// Serde default for [`AudioConfig::channel_mask`] — all six channels enabled.
const fn default_audio_channel_mask() -> u8 {
    0x3F
}

/// Serde default for [`AudioConfig::filter_model`] — the authentic NES
/// front-loader chain (byte-identical to pre-v2.1.3 output).
fn default_audio_filter_model() -> String {
    "nes".to_string()
}

/// Map the `[audio] filter_model` config string to the core enum
/// (`"famicom"` / `"clean"`, anything else → `NesRf`).
#[must_use]
pub const fn parse_filter_model(s: &str) -> rustynes_core::rustynes_apu::FilterModel {
    use rustynes_core::rustynes_apu::FilterModel;
    // Case-insensitive so a hand-edited `"Clean"` / `"Famicom"` still resolves.
    if s.eq_ignore_ascii_case("famicom") {
        FilterModel::Famicom
    } else if s.eq_ignore_ascii_case("clean") {
        FilterModel::Clean
    } else {
        FilterModel::NesRf
    }
}

/// The canonical lowercase config token for a [`rustynes_core::rustynes_apu::FilterModel`]
/// (`"nes"` / `"famicom"` / `"clean"`). Round-trips with [`parse_filter_model`].
#[must_use]
pub const fn filter_model_token(model: rustynes_core::rustynes_apu::FilterModel) -> &'static str {
    use rustynes_core::rustynes_apu::FilterModel;
    match model {
        FilterModel::NesRf => "nes",
        FilterModel::Famicom => "famicom",
        FilterModel::Clean => "clean",
    }
}

/// Serde default for [`AudioConfig::latency_ms`].
const fn default_audio_latency_ms() -> u32 {
    60
}

/// Serde default for [`AudioConfig::drc`].
const fn default_audio_drc() -> bool {
    true
}

/// Serde default for [`AudioConfig::volume`].
const fn default_audio_volume() -> f32 {
    1.0
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            sample_rate: 44_100,
            latency_ms: default_audio_latency_ms(),
            drc: default_audio_drc(),
            volume: default_audio_volume(),
            muted: false,
            channel_mask: default_audio_channel_mask(),
            eq_enabled: false,
            eq_bands: default_audio_eq_bands(),
            channel_gain: default_audio_channel_gain(),
            filter_model: default_audio_filter_model(),
            epsm_louder: false,
            epsm_rhythm_rom: None,
            eq_20_band: false,
            eq_bands_20: default_audio_eq_bands_20(),
            pan: default_audio_pan(),
            reverb_mix: 0.0,
            reverb_room: default_audio_reverb_room(),
            crossfeed: 0.0,
            output_device: None,
            master_volume: default_audio_volume(),
            volume_game: default_audio_volume(),
        }
    }
}

impl AudioConfig {
    /// v1.0.0 — the master output gain to apply at the cpal consume point:
    /// the clamped [`Self::volume`], or 0.0 when [`Self::muted`]. Default
    /// (volume 1.0, not muted) returns 1.0 = today's sound exactly.
    #[must_use]
    pub const fn effective_gain(&self) -> f32 {
        if self.muted {
            0.0
        } else {
            bounded_gain(self.volume)
        }
    }

    /// v1.7.0 H3 — the master gain folded with the per-context mixer legs:
    /// [`Self::effective_gain`] × `master_volume` × (`volume_game` when
    /// `in_game`; nothing sounds otherwise). All the new legs default to `1.0`, so the
    /// product equals [`Self::effective_gain`] exactly until the user moves a
    /// per-context slider — keeping the default output byte-identical.
    #[must_use]
    pub fn effective_gain_for(&self, in_game: bool) -> f32 {
        let context = if in_game { self.volume_game } else { 1.0 };
        self.effective_gain() * bounded_gain(self.master_volume) * bounded_gain(context)
    }
}

/// `gain` as a factor from 0 to 1. `nan` is a number to TOML, and stays one through
/// `clamp`: here it is silence.
#[must_use]
pub const fn bounded_gain(gain: f32) -> f32 {
    if gain.is_nan() {
        0.0
    } else {
        gain.clamp(0.0, 1.0)
    }
}

/// egui visual theme for the desktop UX shell (menu bar, status bar, windows).
///
/// The v1.5.0 "Lens" accessibility pass extends the original light/dark/system
/// trio with two accessibility-oriented variants:
///
/// - [`AppTheme::HighContrast`] — a near-black background with near-white text
///   and saturated accents, raising every UI foreground/background pair past
///   the WCAG 2.1 AA 4.5:1 (and most past 7:1 AAA) contrast ratio for
///   low-vision users.
/// - [`AppTheme::Colorblind`] — a dark theme whose interactive accents are
///   drawn from a deuteranopia/protanopia-safe palette (Okabe-Ito), so the
///   selection/hover/active cues stay distinguishable for the most common
///   forms of red-green color vision deficiency.
///
/// Both are additive: the variants are appended after the originals, so any
/// existing config that stored `"light"`/`"dark"`/`"system"` deserializes
/// unchanged and the default is still [`AppTheme::Dark`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AppTheme {
    /// Light visuals.
    Light,
    /// Dark visuals (default).
    #[default]
    Dark,
    /// Follow the OS theme when the windowing system reports one (falls back
    /// to [`AppTheme::Dark`] when unknown).
    System,
    /// High-contrast dark theme (WCAG AA/AAA foreground/background pairs) for
    /// low-vision accessibility. (v1.5.0)
    #[serde(rename = "high-contrast")]
    HighContrast,
    /// Colorblind-safe dark theme using the Okabe-Ito palette for interactive
    /// accents (deuteranopia/protanopia-friendly). (v1.5.0)
    Colorblind,
}

impl AppTheme {
    /// Human-readable label for the settings combo box.
    #[must_use]
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Dark => "Dark",
            Self::System => "System",
            Self::HighContrast => "High Contrast",
            Self::Colorblind => "Colorblind-Safe",
        }
    }

    /// All themes in display order — single source of truth for the menu radio
    /// list and the Settings combo box so the two never drift apart.
    #[must_use]
    pub const fn all() -> [Self; 5] {
        [
            Self::Light,
            Self::Dark,
            Self::System,
            Self::HighContrast,
            Self::Colorblind,
        ]
    }
}

/// `[recent_roms]` section — the File -> Recent MRU list (v1.0.0).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RecentRoms {
    /// Most-recently-opened ROM paths, newest first.
    #[serde(default)]
    pub paths: Vec<PathBuf>,
    /// Maximum number of entries retained. Default 10.
    #[serde(default = "default_recent_max")]
    pub max_entries: usize,
}

/// Serde default for [`RecentRoms::max_entries`].
const fn default_recent_max() -> usize {
    10
}

impl Default for RecentRoms {
    fn default() -> Self {
        Self {
            paths: Vec::new(),
            max_entries: default_recent_max(),
        }
    }
}

impl RecentRoms {
    /// Insert `path` as the newest entry: de-duplicate, push to front, and
    /// truncate to `max_entries`.
    pub fn add(&mut self, path: PathBuf) {
        self.paths.retain(|p| p != &path);
        self.paths.insert(0, path);
        self.paths.truncate(self.max_entries.max(1));
    }
}

/// `[ui]` section — the desktop UX shell (theme, pixel aspect, FPS readout)
/// (v1.0.0).
//
// Not `Eq`: the v1.5.0 accessibility `zoom_factor` is an `f32`, so this section
// (and therefore the whole `Config` tree, which was already `PartialEq`-only)
// is `PartialEq` only.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
// v1.7.0 H4 — `show_lag_frames` pushed the visibility toggles past 3 bools; they
// are independent display flags, so a struct is clearer than packed bitflags.
#[allow(clippy::struct_excessive_bools)]
pub struct UiConfig {
    /// egui visual theme. Default [`AppTheme::Dark`].
    #[serde(default)]
    pub theme: AppTheme,
    /// Apply 8:7 pixel-aspect-ratio correction to the NES image. Default
    /// `false`, so the shipped output stays pixel-exact unless opted in.
    #[serde(default)]
    pub pixel_aspect_correction: bool,
    /// Show the FPS readout in the status bar. Default `true`.
    #[serde(default = "default_ui_show_fps")]
    pub show_fps: bool,
    /// v1.7.0 "Forge" Workstream H4 — show the lag-frame counter in the status
    /// bar (forward frames since ROM load in which the program polled no
    /// controller — a TAS/debug diagnostic). Default `false`, so the status bar
    /// is unchanged unless opted in. Pure observation; never affects emulation.
    #[serde(default)]
    pub show_lag_frames: bool,
    /// Auto-pause emulation when the window loses focus, auto-resume when it
    /// regains focus. Default `false` (no behavior change unless enabled). A
    /// manual user pause is never overridden, and this never auto-pauses
    /// during a netplay session.
    #[serde(default)]
    pub pause_on_focus_loss: bool,
    /// egui UI zoom factor (accessibility). The whole egui shell — menu bar,
    /// Settings, debugger panels, fonts — is scaled by this multiplier via
    /// `ctx.set_zoom_factor`. The emulated NES image is unaffected (it is a
    /// raw framebuffer blit, not egui content). Default `1.0` so the shipped
    /// UI is pixel-identical unless the user opts in. Clamped to
    /// [`UiConfig::ZOOM_MIN`]..=[`UiConfig::ZOOM_MAX`] on apply. (v1.5.0)
    #[serde(default = "default_ui_zoom_factor")]
    pub zoom_factor: f32,
    /// v1.7.0 "Forge" Workstream H5 — UI language (i18n). Selects the active
    /// string catalog (see [`crate::i18n`]). Defaults to
    /// [`Locale::English`](crate::i18n::Locale::English), so a config that omits
    /// the field (every pre-H5 config) renders the verbatim English UI, byte-
    /// identical to v1.6.0. Set from the Settings language picker.
    #[serde(default)]
    pub locale: crate::i18n::Locale,
}

/// Serde default for [`UiConfig::show_fps`].
const fn default_ui_show_fps() -> bool {
    true
}

/// Serde default for [`UiConfig::zoom_factor`].
const fn default_ui_zoom_factor() -> f32 {
    1.0
}

impl UiConfig {
    /// Minimum UI zoom factor exposed in the accessibility control.
    pub const ZOOM_MIN: f32 = 0.5;
    /// Maximum UI zoom factor exposed in the accessibility control.
    pub const ZOOM_MAX: f32 = 3.0;

    /// The configured zoom factor clamped to the supported range. Guards
    /// against a hand-edited config asking for a degenerate value, including
    /// a non-finite (`NaN`/`Infinity`) `zoom_factor` that would otherwise
    /// propagate into egui layout and panic; those fall back to the default.
    #[must_use]
    pub const fn clamped_zoom_factor(&self) -> f32 {
        if self.zoom_factor.is_finite() {
            self.zoom_factor.clamp(Self::ZOOM_MIN, Self::ZOOM_MAX)
        } else {
            default_ui_zoom_factor()
        }
    }
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            theme: AppTheme::default(),
            pixel_aspect_correction: false,
            show_fps: default_ui_show_fps(),
            show_lag_frames: false,
            pause_on_focus_loss: false,
            zoom_factor: default_ui_zoom_factor(),
            locale: crate::i18n::Locale::default(),
        }
    }
}

/// A/V recording codec-depth options (v1.8.9), persisted so the Settings picker
/// round-trips through `config.toml`.
///
/// Deliberately plain (un-gated) strings / numbers — the picker UI works even in a
/// build without the `av-record` feature, and the arming path (gated) parses the
/// codec / preset ids via `AvRecordOptions::from_parts`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct RecordingConfig {
    /// Video codec id: `h264` | `h265` | `vp9`.
    pub video_codec: String,
    /// Constant-quality factor (CRF), 0..=51 (lower = higher quality / bigger).
    pub crf: u8,
    /// x264 / x265 preset id: `ultrafast`..`slow` (ignored by VP9).
    pub preset: String,
    /// AAC audio bitrate in kbit/s.
    pub audio_bitrate_k: u32,
    /// v3.5.0 (`FE-03`) — A/V sync offset in milliseconds: positive delays the
    /// recorded audio against the video, negative advances it (clamped to
    /// `±1000` when a recording is armed). `#[serde(default)]` (= 0, no
    /// shift), so a config written before v3.5.0 loads unchanged.
    #[serde(default)]
    pub audio_offset_ms: i32,
}

impl Default for RecordingConfig {
    fn default() -> Self {
        Self {
            video_codec: "h264".into(),
            crf: 18,
            preset: "veryfast".into(),
            audio_bitrate_k: 192,
            audio_offset_ms: 0,
        }
    }
}

/// Top-level config struct.
//
// Not `Eq`: `InputConfig` carries the `f32` gamepad `axis_deadzone`, so
// the whole tree is `PartialEq` only.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Config {
    /// v3.8.2 — entries of the file that did not load, as `(table, name, value)`:
    /// the player's, so every save writes them back as they were.
    #[serde(skip)]
    pub(crate) unread: Vec<(&'static [&'static str], String, toml::Value)>,
    /// v3.8.2 — a file that could not be used and of which no copy could be made:
    /// saves leave it alone.
    #[serde(skip)]
    pub(crate) kept_file: Option<PathBuf>,
    /// v3.8.2 — while a game's own shader preset is in use: the player's stack, and
    /// the game's ([`Self::set_game_stack`]).
    #[serde(skip)]
    pub(crate) game_stack: Option<(
        crate::shader_pass::ShaderStackConfig,
        crate::shader_pass::ShaderStackConfig,
    )>,
    /// Input bindings.
    #[serde(default)]
    pub input: InputConfig,
    /// Rewind defaults.
    #[serde(default)]
    pub rewind: RewindConfig,
    /// Graphics defaults.
    #[serde(default)]
    pub graphics: GraphicsConfig,
    /// Audio defaults.
    #[serde(default)]
    pub audio: AudioConfig,
    /// A/V recording codec depth (v1.8.9): encoder / CRF / preset / audio
    /// bitrate the Settings picker writes; read at arm time (`av-record`).
    #[serde(default)]
    pub recording: RecordingConfig,
    /// Famicom Disk System defaults (BIOS path) (v2.2.0).
    #[serde(default)]
    pub fds: FdsConfig,
    /// Netplay defaults (last host port + join address) (v2.3.0).
    #[serde(default)]
    pub netplay: NetplayConfig,
    /// Ghost racing (v3.8.0, `T-GHOST-RACE`).
    #[serde(default)]
    pub race: RaceConfig,
    /// v1.5.0 "Lens" Workstream D3 — grouped non-accuracy "enhancement" modes
    /// (sprite-limit disable, optional overclock). All off by default and
    /// never part of the determinism oracle / `AccuracyCoin`.
    #[serde(default)]
    pub enhancements: EnhancementsConfig,
    /// v2.1.4 F2.3 — the `[emulation]` section: optional *accuracy* toggles that
    /// change the deterministic core behaviour (distinct from `[enhancements]`,
    /// which never touches the oracle). All off by default = byte-identical.
    #[serde(default)]
    pub emulation: EmulationConfig,
    /// Vs. System arcade defaults (DIP switches) (v2.5.0).
    #[serde(default)]
    pub vs: VsConfig,
    /// `RetroAchievements` defaults (login token + hardcore) (v2.7.0).
    #[serde(default)]
    pub retroachievements: RetroAchievementsConfig,
    /// Desktop UX shell settings — theme, 8:7 pixel aspect, FPS readout (v1.0.0).
    #[serde(default)]
    pub ui: UiConfig,
    /// Recently-opened ROMs for the File -> Recent menu (v1.0.0).
    #[serde(default)]
    pub recent_roms: RecentRoms,
    /// `true` once the first-run Welcome modal has been dismissed. Defaults to
    /// `false` (so a brand-new install — which has no config file and thus gets
    /// `Config::default()` — shows the welcome), and is set to `true` + saved
    /// when the user dismisses it (v1.0.0).
    #[serde(default)]
    pub welcome_shown: bool,
}

/// v1.5.0 "Lens" Workstream D3 — the `[enhancements]` section: non-accuracy
/// "improvement" modes, grouped together.
///
/// Mirrors `GeraNES`' Improvements window / Mesen2's emulation enhancements.
/// Every field is off / neutral by default, so a pre-D3 config is
/// byte-identical, and **none of these are ever applied while the determinism
/// oracle / `AccuracyCoin` / TAS / netplay paths run** — they are explicitly
/// out-of-oracle enhancement modes.
///
/// NOTE: the cycle-accurate core has no hook to disable the
/// 8-sprite-per-scanline limit, so that flag persists the user's *intent* and
/// changes nothing. The overclock is applied since v2.9.7 (see
/// `overclock_scanlines`), and never while a movie or netplay runs.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct EnhancementsConfig {
    /// Disable the hardware 8-sprite-per-scanline limit (removes sprite
    /// flicker). Off by default = accurate hardware behaviour. v3.1.0
    /// (`T-SPRITE-LIMIT`): applied to the core (`Nes::set_sprite_limit_disabled`)
    /// from the next frame. Render-only: evaluation, the overflow flag and the
    /// sprite fetches stay exact, so the game sees no difference. Like
    /// `cpu_overclock` a movie records it and netplay peers must match. Until
    /// v3.1.0 it was persisted and shown but nothing read it.
    #[serde(default)]
    pub disable_sprite_limit: bool,
    /// Turn off the per-game picture corrections (`rustynes_core::
    /// game_corrections`). v3.6.2: *Rad Racer*'s coherent mid-line copy, which
    /// the core turns on for that game's dumps at load and which hides a
    /// glitch the real console draws. Off (corrections active) by default;
    /// ticking it shows the hardware's picture. Applied like
    /// `disable_sprite_limit`: from the next frame, never while a movie runs,
    /// and recorded by movies (netplay peers must match).
    #[serde(default)]
    pub disable_game_corrections: bool,
    /// Optional overclock: extra emulated PPU scanlines inserted in the
    /// vblank, reducing per-scanline slowdown in some games (Mesen2's
    /// "additional scanlines" enhancement). `0` (default) = stock timing.
    /// v2.9.7: applied to the core (`Nes::set_extra_scanlines`) from the next
    /// frame, clamped to `0..=80`, and held at 0 while a movie records or plays
    /// and under netplay (both are shared timelines). Until v2.9.7 it was
    /// persisted and shown but nothing read it.
    #[serde(default)]
    pub overclock_scanlines: u16,
    /// v3.1.0 (`T-CPU-OVERCLOCK`): the CPU-multiplier overclock, `2..=4` for
    /// x2 to x4; `0` (the default) and `1` are stock. The CPU runs that many
    /// times faster against the same picture and sound
    /// (`Nes::set_cpu_overclock`). Unlike `overclock_scanlines` it is not
    /// held at stock under a movie or netplay: a movie records it and replays
    /// with it, and netplay peers must match (both through the core's
    /// `HardwareOptions`).
    #[serde(default)]
    pub cpu_overclock: u8,
}

/// v2.1.4 F2.3 — the `[emulation]` section: optional **accuracy** toggles.
///
/// Unlike [`EnhancementsConfig`] (non-accuracy "improvement" modes that are never
/// applied while the oracle runs), these make emulation *more* faithful to real
/// hardware and DO feed the deterministic core when enabled. Every *accuracy*
/// field is off/neutral by default, so a pre-v2.1.4 config (no `[emulation]`
/// section) loads **byte-identical** to today's behaviour.
///
/// [`Self::fast_dotloop`] is the one field that is NOT an accuracy knob: it
/// selects a PPU code path that produces the identical frame either way, and it
/// defaults **on**. It lives here because it is pushed into the core through the
/// same `apply_ppu_hardware_config` path as the rest, not because it changes
/// emulation.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
// These are independent, orthogonal accuracy toggles (each maps to a distinct
// core knob), not a state machine — a bitfield/enum would only obscure the
// serde config surface. v2.1.7 P5 pushed the count past the 3-bool lint.
#[allow(clippy::struct_excessive_bools)]
pub struct EmulationConfig {
    /// Model OAM decay: the 2C02's dynamic sprite RAM loses un-refreshed rows to a
    /// fixed garbage pattern when rendering is disabled for a while (à la Mesen2's
    /// `EnableOamDecay`). **Off by default** = byte-identical to a decay-free core;
    /// `AccuracyCoin`, the commercial oracle, and the visual regression suites are
    /// unaffected. NTSC/Dendy-only (PAL's refresh cadence masks decay). Deterministic
    /// when on (driven off the PPU's monotonic dot counter). Pushed into the core on
    /// ROM load / power-cycle / a Settings change via `Nes::set_oam_decay`.
    #[serde(default)]
    pub oam_decay: bool,

    /// v2.1.7 P5 — model the earlier `Rp2c02G` 2C02 die: when `true`, an OAMADDR
    /// (`$2003`) write while rendering is active corrupts one OAM row (the *Huge
    /// Insect* glitch). **Off by default** (the `Rp2c02H` revision), which is
    /// byte-identical. Pushed into the core via `Nes::set_ppu_revision`.
    #[serde(default)]
    pub ppu_oamaddr_corruption: bool,

    /// v2.1.7 P5 — load the canonical "blargg" power-up palette-RAM dump instead
    /// of the all-zero default, for software that samples uninitialized palette
    /// RAM. **Off by default** = all-zero power-up palette (byte-identical).
    /// Pushed into the core via `Nes::set_power_up_palette`.
    #[serde(default)]
    pub blargg_power_up_palette: bool,

    /// v2.1.7 P5 — randomize the 2 KiB work RAM at power-on from
    /// [`Self::power_on_ram_seed`] (deterministic `xorshift64`), surfacing
    /// software that reads uninitialized RAM (*Final Fantasy* RNG seed, *River
    /// City Ransom*, *Cybernoid*). **Off by default** = all-zero work RAM
    /// (byte-identical). Pushed into the core via `Nes::set_power_on_ram`.
    #[serde(default)]
    pub randomize_power_on_ram: bool,

    /// v2.1.7 P5 — the deterministic seed used when [`Self::randomize_power_on_ram`]
    /// is set. Same seed ⇒ identical power-on RAM (the determinism contract).
    /// Ignored when randomization is off.
    #[serde(default)]
    pub power_on_ram_seed: u64,

    /// v2.9.8 — model a Famicom's reset wiring instead of a front-loading
    /// NES's. On a Famicom the PPU's `/RESET` is tied to 5 V (`NESdev` "PPU power
    /// up state", §Famicom), so the PPU leaves its ~29,658-cycle warm-up about a
    /// frame before the CPU starts, and the Reset button reaches only the CPU.
    /// Some Famicom-market carts (the *999-in-1* multicart) write the PPU inside
    /// the NES's warm-up and only draw correctly with this on. **Off by
    /// default** (the NES model), which is byte-identical. Pushed into the core
    /// via `Nes::set_console_model` on ROM load, power-cycle and a Settings
    /// change; it takes full effect from the next power-cycle or ROM load.
    #[serde(default)]
    pub famicom_console: bool,

    /// v3.1.0 (`T-MMC3-NEC-OVERRIDE`) — which MMC3 IRQ revision mapper-4
    /// games run on: `auto` (the default; the header decides, Sharp unless a
    /// NES 2.0 header says submapper 4), `sharp`, or `alternate` (the MMC3A
    /// and non-Sharp MMC3B). An iNES 1.0 dump cannot name its chip, so this is
    /// how to run one on the other. Pushed into the core via
    /// `Nes::set_mmc3_revision_override` on ROM load and power cycle.
    #[serde(default)]
    pub mmc3_irq_revision: Mmc3IrqRevision,

    /// v2.1.8 A1 / v2.2.3 — use the specialized visible-scanline fast dot path
    /// (`Nes::set_fast_dotloop`). **On by default**, and unlike every other
    /// field here it is **not an accuracy knob**: the fast path runs the same
    /// helper sequence as the general path with statically-dead branches
    /// pruned, so it emits the identical framebuffer, audio and cycle count —
    /// pinned bit-for-bit every frame by `fast_dotloop_diff`. It is ~11% faster
    /// on rendering-heavy content and neutral when rendering is disabled.
    ///
    /// Exposed as a setting only as an escape hatch: if a future change ever
    /// made the two paths disagree, turning this off selects the
    /// fully-general per-dot path without a rebuild. There is no accuracy
    /// reason to disable it.
    ///
    /// Defaulted through `default_fast_dotloop` rather than `#[serde(default)]`
    /// so an existing config written before this key existed loads as `true`
    /// (the shipped default) instead of silently opting the user out.
    #[serde(default = "default_fast_dotloop")]
    pub fast_dotloop: bool,

    /// v3.7.4 (synthesis AO-4, maintainer decision MD-3) — how long the PPU's
    /// open-bus latch holds a value before it decays to 0, in **NTSC CPU
    /// cycles** (the core rescales it to the same time on PAL and Dendy).
    /// Default 38,400 (21.46 ms), the cold 2C02G `ppudecay` reading; a warm
    /// console reads about 4-12 ms (7,159-21,477), and 1,000,000 (558.7 ms)
    /// is what every release before v3.7.4 used. The core clamps it to
    /// 1,790..=1,000,000. A hardware option: a movie records it and a netplay
    /// peer must match it. Pushed into the core via
    /// `Nes::set_open_bus_decay_cycles` on ROM load, power cycle and a
    /// Settings change. Defaulted through a function so a config written
    /// before this key existed loads the new default, not 0.
    #[serde(default = "default_open_bus_decay_cycles")]
    pub ppu_open_bus_decay_cycles: u32,

    /// v3.8.0 (ACC-10) — model the RP2A03H and late RP2A03G's unexpected
    /// reload DMA (`Nes::set_dmc_unexpected_reload`). Default `false`, the
    /// earlier RP2A03G. A hardware option: a movie records it and a netplay
    /// peer must match it. Applied as `ppu_open_bus_decay_cycles` is.
    #[serde(default)]
    pub dmc_unexpected_reload: bool,

    /// v3.8.0 (AO-12) — run mapper 5 games on the MMC5A instead of the
    /// letterless MMC5 (`Nes::set_mmc5_revision`). Default `false`. A hardware
    /// option, applied as `dmc_unexpected_reload` is.
    #[serde(default)]
    pub mmc5a: bool,
}

/// Serde + [`Default`] value for
/// [`EmulationConfig::ppu_open_bus_decay_cycles`]: the core's default.
const fn default_open_bus_decay_cycles() -> u32 {
    rustynes_core::OPEN_BUS_DECAY_DEFAULT_NTSC_CYCLES
}

/// v3.1.0 — the `[emulation] mmc3_irq_revision` choice.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum Mmc3IrqRevision {
    /// The cartridge header decides (Sharp unless NES 2.0 submapper 4).
    #[default]
    Auto,
    /// The Sharp MMC3B / MMC3C: a latch of 0 fires every scanline.
    Sharp,
    /// The MMC3A and non-Sharp MMC3B: a latch of 0 stops IRQs.
    Alternate,
}

impl Mmc3IrqRevision {
    /// The core override this choice selects.
    #[must_use]
    pub const fn to_core(self) -> Option<rustynes_core::rustynes_mappers::Mmc3Revision> {
        match self {
            Self::Auto => None,
            Self::Sharp => Some(rustynes_core::rustynes_mappers::Mmc3Revision::Sharp),
            Self::Alternate => Some(rustynes_core::rustynes_mappers::Mmc3Revision::Nec),
        }
    }
}

/// Serde + [`Default`] value for [`EmulationConfig::fast_dotloop`] — `true`.
///
/// A named function because `bool`'s `Default` is `false`, which would both
/// deserialize a pre-v2.2.3 config to the wrong value and make
/// `EmulationConfig::default()` disagree with the core's own default.
const fn default_fast_dotloop() -> bool {
    true
}

impl Default for EmulationConfig {
    /// Hand-written rather than derived: every accuracy field is `false`/`0`
    /// (the byte-identical baseline), but [`Self::fast_dotloop`] must default
    /// to `true` to match the core, which `#[derive(Default)]` cannot express.
    fn default() -> Self {
        Self {
            oam_decay: false,
            ppu_oamaddr_corruption: false,
            blargg_power_up_palette: false,
            randomize_power_on_ram: false,
            power_on_ram_seed: 0,
            famicom_console: false,
            mmc3_irq_revision: Mmc3IrqRevision::Auto,
            fast_dotloop: default_fast_dotloop(),
            ppu_open_bus_decay_cycles: default_open_bus_decay_cycles(),
            dmc_unexpected_reload: false,
            mmc5a: false,
        }
    }
}

/// `[retroachievements]` section (v2.7.0).
///
/// `RetroAchievements` is native-only and gated behind the default-OFF
/// `retroachievements` cargo feature; this config section is always present in
/// the shared `Config` (so the serde shape is target-agnostic) but only
/// consulted when the feature is compiled in. All fields are
/// `#[serde(default)]`, so a pre-v2.7.0 config (with no `[retroachievements]`
/// section) loads unchanged.
///
/// Only the login **token** is persisted, never the password: a password login
/// returns a token (see `RaUser::token`) which is written back here so a
/// re-launch logs in without re-entering the password.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RetroAchievementsConfig {
    /// Master enable. When `true` and a saved [`Self::token`] is present, the
    /// app logs in automatically at startup. Default `false`.
    #[serde(default)]
    pub enabled: bool,
    /// The `RetroAchievements` username. Persisted so the token login can be
    /// retried on the next launch.
    #[serde(default)]
    pub username: String,
    /// The login **token** returned by a successful login (NOT the password).
    /// Persisted after a successful password or token login.
    #[serde(default)]
    pub token: String,
    /// Hardcore mode (no save-state load / rewind / cheats / RAM-watch).
    /// Defaults to `true`, matching the `RetroAchievements` convention.
    #[serde(default = "default_ra_hardcore")]
    pub hardcore: bool,
    // v2.7.3 (frontend audit CON-05) — a `host` field used to sit here,
    // defaulting to `https://retroachievements.org`. Nothing ever read it:
    // `rustynes_ra::RaConfig` deliberately carries no host, and the session
    // always uses rcheevos' own. A setting that does nothing is worse than
    // none, because a user editing it believes they changed the server.
    // Removed rather than wired: pointing the login token at a configurable
    // server is a feature with its own security questions, not a fix. Config
    // files that still contain `host = ...` load unchanged (serde ignores the
    // unknown key), and the next save drops it.
}

const fn default_ra_hardcore() -> bool {
    true
}

impl Default for RetroAchievementsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            username: String::new(),
            token: String::new(),
            hardcore: default_ra_hardcore(),
        }
    }
}

/// `[vs]` section — Vs. System arcade hardware settings. Only consulted when a
/// Vs. System game is loaded; a normal NES game ignores it entirely.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct VsConfig {
    /// 8-bit DIP-switch bank (switch 1 = bit 0 .. switch 8 = bit 7). Read
    /// through the upper bits of `$4016`/`$4017`. Game-specific (difficulty,
    /// lives, free-play, etc.); see the game's manual. Default 0.
    #[serde(default)]
    pub dip: u8,
    /// True when the user has explicitly chosen a DIP value (so the per-game
    /// database must NOT override it). Defaults to `false` so existing configs
    /// — and games not in the DB — keep working: the precedence is explicit
    /// config dip > per-game DB default > 0. The settings/rebind UI sets this
    /// when the user edits the DIP field.
    #[serde(default)]
    pub dip_set: bool,
}

/// The settings that a default file does not have, being empty in it.
const NOT_IN_A_DEFAULT_FILE: [&str; 19] = [
    "active_palette",
    "bios_path",
    "colors",
    "device_keys",
    "epsm_rhythm_rom",
    "family_keyboard",
    "frame_micros",
    "frames",
    "hd_packs",
    "latency_reports",
    "microphone",
    "output_device",
    "palette_file",
    "palette_preset",
    "params",
    "power_pad",
    "presets",
    "shader_presets",
    "unanimous",
];

/// The name of every setting and of every table of them.
fn setting_names() -> std::collections::BTreeSet<String> {
    fn add(table: &toml::Table, names: &mut std::collections::BTreeSet<String>) {
        for (name, value) in table {
            names.insert(name.clone());
            if let Some(table) = value.as_table() {
                add(table, names);
            }
        }
    }
    let mut names = NOT_IN_A_DEFAULT_FILE.map(String::from).into();
    if let Ok(whole) = toml::Table::try_from(Config::default()) {
        add(&whole, &mut names);
    }
    names
}

/// Why `text` cannot be read as it is, for the log: the settings in `bad`, or else the place
/// of the error. What the error itself says quotes the line, and the login is kept in this
/// file too. Nor is a name printed that is no setting's: a file can have anything there.
fn why_unread(text: &str, e: &toml::de::Error, bad: &[String]) -> String {
    if !bad.is_empty() {
        let known = setting_names();
        let mut said: Vec<String> = Vec::new();
        for name in bad {
            let mut steps: Vec<&str> = name.split('.').collect();
            let settings = steps.iter().take_while(|&&s| known.contains(s)).count();
            if settings < steps.len() {
                steps.truncate(settings);
                steps.push("(a name that is no setting)");
            }
            let name = steps.join(".");
            if !said.contains(&name) {
                said.push(name);
            }
        }
        return format!("left out: {}", said.join(", "));
    }
    let before = e.span().and_then(|at| text.get(..at.start));
    before.map_or_else(
        || "it is not a settings file".into(),
        |before| {
            let line = before.matches('\n').count() + 1;
            let column = before.chars().rev().take_while(|&c| c != '\n').count() + 1;
            format!("error at line {line}, column {column}")
        },
    )
}

/// What the log says of an entry in one of the player's own lists that does not load. Its
/// name and the error, which quotes the value, stay out of it, as in [`why_unread`].
fn entry_unread(table: &[&str]) -> String {
    format!(
        "an entry of [{}] could not be read and is left as it is",
        table.join(".")
    )
}

impl Config {
    /// Resolve the standard config-file path (e.g. `~/.config/rustynes/config.toml`).
    ///
    /// v3.7.2 — a non-empty [`CONFIG_DIR_ENV`] (`RUSTYNES_CONFIG_DIR`)
    /// replaces the platform config directory: the file is then
    /// `$RUSTYNES_CONFIG_DIR/config.toml`. CI's test steps set it (with
    /// [`DATA_DIR_ENV`]) through `scripts/ci/isolated-home.sh`, which is what
    /// isolates integration tests, doc-tests and Windows, where the
    /// `cfg(test)` refusals below do not apply or `directories` ignores
    /// `HOME`. Also usable for a portable or second profile.
    ///
    /// In this crate's unit tests (`cfg(test)`) this is always `None`, so a
    /// test cannot obtain a real `config.toml` path from it and hand it to
    /// `save_to` or `fs::write`, around the refusals in [`Self::save`] /
    /// [`Self::load_or_default`]. The same rule as [`Self::default_data_dir`].
    /// v3.7.4 audit (#695's final Antigravity round): until then a non-empty
    /// [`CONFIG_DIR_ENV`] still resolved here under `cfg(test)`, and a
    /// developer who points it at a real second profile would have exposed
    /// that profile's config to every unit test. `dir_or_override` is
    /// tested directly.
    #[must_use]
    #[cfg_attr(test, allow(clippy::missing_const_for_fn))]
    pub fn default_path() -> Option<PathBuf> {
        #[cfg(test)]
        {
            None
        }
        #[cfg(not(test))]
        {
            dir_or_override(
                std::env::var_os(CONFIG_DIR_ENV),
                ProjectDirs::from(APP_QUALIFIER, APP_ORG, APP_NAME)
                    .map(|d| d.config_dir().to_path_buf()),
            )
            .map(|d| d.join("config.toml"))
        }
    }

    /// Resolve the standard data dir (used for save-state slots).
    ///
    /// v3.7.2 — `None` in this crate's unit tests (`cfg(test)`), so no test
    /// can reach the developer's real data directory through it: battery
    /// saves, cheats, RA progress, the per-game overlays
    /// (`per_game::edit_overlay`) and the script data folder all hang off it.
    /// A test that needs a data directory passes a tempdir explicitly.
    ///
    /// Outside unit tests, a non-empty [`DATA_DIR_ENV`]
    /// (`RUSTYNES_DATA_DIR`) replaces the platform data directory, as
    /// [`CONFIG_DIR_ENV`] does for [`Self::default_path`].
    #[must_use]
    #[cfg_attr(test, allow(clippy::missing_const_for_fn))]
    pub fn default_data_dir() -> Option<PathBuf> {
        #[cfg(test)]
        {
            None
        }
        #[cfg(not(test))]
        {
            dir_or_override(
                std::env::var_os(DATA_DIR_ENV),
                ProjectDirs::from(APP_QUALIFIER, APP_ORG, APP_NAME)
                    .map(|d| d.data_dir().to_path_buf()),
            )
        }
    }

    /// Load from the default path. Missing file -> defaults; a pre-v1.3.1
    /// (legacy-schema) config is migrated in place (with a backup) and the
    /// migrated value used; an unreadable / syntactically-invalid file logs
    /// a warning and falls back to defaults.
    ///
    /// # Panics
    ///
    /// v3.7.2 — always, in this crate's unit tests: loading may MIGRATE the
    /// user's file in place (writing it and a backup), and a test that read
    /// the developer's real settings would depend on them. Tests use
    /// `Config::default()` or `load_or_default_at` on a tempdir.
    #[must_use]
    pub fn load_or_default() -> Self {
        // The refusal comes first, so it fires even where no default path
        // resolves (HOME unset); a test must never depend on the environment
        // to be safe.
        #[cfg(test)]
        panic!(
            "Config::load_or_default() from a unit test would read (and may migrate) the \
             user's real config ({}); build the Config explicitly instead",
            default_path_for_message()
        );
        #[cfg(not(test))]
        {
            let Some(path) = Self::default_path() else {
                return Self::default();
            };
            Self::load_or_default_at(&path)
        }
    }

    /// [`Self::load_or_default`] against an explicit path, so the fallback
    /// behaviour -- including what happens to an unparseable file -- is
    /// testable without touching the user's real config directory.
    fn load_or_default_at(path: &Path) -> Self {
        // Read BYTES, not a string: `read_to_string` fails on invalid UTF-8,
        // and treating that as "unreadable" handed back defaults without
        // keeping the file -- so one bad byte still cost the user every
        // setting at the next save, which is exactly what CON-04 is about.
        let raw = match fs::read(path) {
            Ok(b) => b,
            Err(ref e) if e.kind() == io::ErrorKind::NotFound => return Self::default(),
            Err(e) => {
                // Genuinely unreadable (permissions, I/O): there is nothing to
                // copy, and the next save meets the same error.
                eprintln!(
                    "rustynes: config {} unreadable, using defaults: {e}",
                    path.display()
                );
                return Self::default();
            }
        };
        let bytes = match String::from_utf8(raw) {
            Ok(s) => s,
            Err(e) => {
                let reason = format!("not valid UTF-8: {}", e.utf8_error());
                return Self::instead_of(path, e.as_bytes(), &reason);
            }
        };

        // Detect + migrate a legacy schema BEFORE the strict parse, so an
        // old config (which would otherwise hard-fail to parse, or silently
        // have its unknown sections ignored) carries its recognizable
        // settings forward instead of being silently discarded.
        if let Some((migrated, notes)) = Self::migrate_legacy(&bytes) {
            migrated.apply_migration(path, &bytes, &notes);
            return migrated;
        }

        match Self::from_text(&bytes) {
            Ok(mut cfg) => {
                // v3.7.1 — a v3.7.0-minted spectate id must not outlive the
                // upgrade (`NetplayConfig::retire_v370_minted_match_id`).
                // Only the load that first runs the check writes the file
                // (so the marker sticks even if this session never saves the
                // settings itself); every later load leaves it untouched.
                let first_check = !cfg.netplay.edge_match_v370_checked;
                if cfg.netplay.retire_v370_minted_match_id() {
                    eprintln!(
                        "rustynes: cleared the spectate match id v3.7.0 generated and saved; \
                         each hosted match now gets a fresh one"
                    );
                }
                if first_check && let Err(e) = cfg.save_to(path) {
                    eprintln!("rustynes: could not record the spectate id check: {e}");
                }
                cfg
            }
            Err(e) => {
                let Some((mut cfg, bad)) = Self::without_what_does_not_fit(&bytes) else {
                    let reason = why_unread(&bytes, &e, &[]);
                    return Self::instead_of(path, bytes.as_bytes(), &reason);
                };
                // As above, but that nothing is written before the player changes something.
                cfg.netplay.retire_v370_minted_match_id();
                // The next save writes the file without them, so a copy is kept; where
                // none can be made, no save replaces the file.
                let reason = why_unread(&bytes, &e, &bad);
                let kept = Self::instead_of(path, bytes.as_bytes(), &reason).kept_file;
                Self {
                    kept_file: kept,
                    ..cfg
                }
            }
        }
    }

    /// The defaults, for a config that cannot be used. It is copied first
    /// ([`crate::atomic_write::set_aside`]; frontend audit CON-04): the next settings
    /// save replaces `config.toml`, so without the copy one corrupt byte costs the
    /// user every setting they had. Where no copy can be made, no save replaces it
    /// ([`Self::kept_file`]). Never fatal, and logged either way.
    fn instead_of(path: &Path, bytes: &[u8], reason: &str) -> Self {
        let mut defaults = Self::default();
        let copy = crate::atomic_write::set_aside(path, bytes);
        tighten_damaged_copies(path);
        match copy {
            Ok(backup) => eprintln!(
                "rustynes: config {} cannot be used as it is (original kept as {}): {reason}",
                path.display(),
                backup.display()
            ),
            Err(be) => {
                eprintln!(
                    "rustynes: config {} cannot be used as it is; could NOT keep a copy ({be}), so it will not be written: {reason}",
                    path.display()
                );
                defaults.kept_file = Some(path.to_path_buf());
            }
        }
        defaults
    }

    /// Best-effort migration of a pre-v1.3.1 config schema.
    ///
    /// Older builds used `[video] vsync`, `[input.keyboard_p1]` /
    /// `[input.keyboard_p2]`, etc. Such files either failed the strict
    /// parse (→ silent fallback to defaults) or had their unknown sections
    /// silently ignored — in both cases the user's settings were lost.
    /// This carries the recognizable legacy fields into the current schema.
    ///
    /// Returns `Some((config, notes))` when the input is recognized as
    /// legacy (and was migrated), or `None` when the input is already
    /// current-schema (or is not valid TOML at all, in which case the
    /// caller's strict parse reports the error). `notes` are human-readable
    /// descriptions of what was carried over, for the migration warning.
    fn migrate_legacy(bytes: &str) -> Option<(Self, Vec<String>)> {
        let value: toml::Value = toml::from_str(bytes).ok()?;
        let table = value.as_table()?;

        // Legacy markers: a `[video]` section (replaced by `[graphics]`) or
        // `[input.keyboard_pN]` sub-tables (renamed to `[input.playerN]`).
        let has_video = table.contains_key("video");
        let legacy_input = table
            .get("input")
            .and_then(toml::Value::as_table)
            .is_some_and(|i| i.contains_key("keyboard_p1") || i.contains_key("keyboard_p2"));
        if !has_video && !legacy_input {
            return None;
        }

        let mut cfg = Self::default();
        let mut notes = Vec::new();

        // [video] vsync (bool) -> [graphics] present_mode.
        if let Some(vsync) = table
            .get("video")
            .and_then(|v| v.get("vsync"))
            .and_then(toml::Value::as_bool)
        {
            cfg.graphics.present_mode = if vsync { "Fifo" } else { "Mailbox" }.into();
            notes.push(format!(
                "[video] vsync = {vsync} -> [graphics] present_mode = \"{}\"",
                cfg.graphics.present_mode
            ));
        }

        // Legacy keyboard bindings: [input.keyboard_pN] -> [input.playerN].
        // The field names (up/down/.../start) are unchanged, so the legacy
        // sub-table deserializes directly into `PadBindings`. The keycode
        // *values*, however, are old winit-0.29 `VirtualKeyCode` Debug
        // names (`Up`, `Z`, `Return`, `RShift`, ...); canonicalize each to
        // its current winit-0.30 `KeyCode` spelling so the written file is
        // clean. (`parse_keycode` accepts the legacy names as aliases too,
        // so this is cosmetic — but it keeps migrated files current.)
        if let Some(input) = table.get("input").and_then(toml::Value::as_table) {
            if let Some(p1) = input
                .get("keyboard_p1")
                .and_then(|v| v.clone().try_into::<PadBindings>().ok())
            {
                cfg.input.player1 = canonicalize_pad(&p1);
                notes.push("[input.keyboard_p1] -> [input.player1]".into());
            }
            if let Some(p2) = input
                .get("keyboard_p2")
                .and_then(|v| v.clone().try_into::<PadBindings>().ok())
            {
                cfg.input.player2 = canonicalize_pad(&p2);
                notes.push("[input.keyboard_p2] -> [input.player2]".into());
            }
        }

        // [audio] sample_rate is unchanged in name; preserve it if valid.
        if let Some(sr) = table
            .get("audio")
            .and_then(|a| a.get("sample_rate"))
            .and_then(toml::Value::as_integer)
            .and_then(|n| u32::try_from(n).ok())
        {
            cfg.audio.sample_rate = sr;
            notes.push(format!("[audio] sample_rate = {sr} preserved"));
        }

        Some((cfg, notes))
    }

    /// Back up the legacy config, write the upgraded one, and log a loud
    /// (non-silent) summary of the migration. All steps are best-effort:
    /// failures are reported but never fatal (the migrated config is still
    /// used in-memory for the session).
    fn apply_migration(&self, path: &Path, original: &str, notes: &[String]) {
        // v3.7.2 — `save_to` itself now keeps the file it replaces as
        // `config.toml.bak` (rotating older copies to `.bak.1` / `.bak.2`), so
        // the migration no longer writes its own `.bak` first: doing both
        // would leave the original in `.bak` AND `.bak.1`. Whether the
        // original really was kept is read back rather than assumed (a save
        // can fail before or after the rotation).
        let write = self.save_to(path);
        let backup = config_backup_paths(path).swap_remove(0);
        let backup_ok = fs::read(&backup).is_ok_and(|b| b == original.as_bytes());
        if !backup_ok {
            eprintln!(
                "rustynes:   could NOT back up the original to {}",
                backup.display()
            );
        }

        eprintln!(
            "rustynes: migrated an outdated config schema at {}",
            path.display()
        );
        for note in notes {
            eprintln!("rustynes:   carried over {note}");
        }
        if backup_ok {
            eprintln!("rustynes:   original backed up to {}", backup.display());
        }
        // The cause is kept in the diagnostic (it was dropped by `.is_ok()`).
        match write {
            Ok(()) => eprintln!(
                "rustynes:   upgraded config written; any settings not listed above were reset to defaults"
            ),
            Err(e) => eprintln!(
                "rustynes:   could not write the upgraded config ({e}); using the migrated settings in-memory for this session only"
            ),
        }
    }

    /// Read the text of a config file. An entry of one of the player's own lists
    /// that does not load is logged and kept ([`Self::to_text`]).
    fn from_text(text: &str) -> Result<Self, toml::de::Error> {
        let cfg: Self = toml::from_str(text)?;
        Ok(cfg.with_unread(&toml::from_str(text)?))
    }

    /// v3.8.3 — a file that is TOML, but where some value is of the wrong kind
    /// (`scale = "big"`): the settings without those values, and their names. One such
    /// value used to put every setting back to its default. `None` if it cannot be read
    /// that way either.
    fn without_what_does_not_fit(text: &str) -> Option<(Self, Vec<String>)> {
        /// Drop from `file` what does not fit where it stands, tried in `whole`, which is
        /// good without it. `at` is the way there.
        fn drop_bad(
            file: &mut toml::Table,
            whole: &toml::Table,
            at: &mut Vec<String>,
            bad: &mut Vec<String>,
        ) {
            let fits = |at: &[String], key: &str, value: &toml::Value| {
                let mut tried = whole.clone();
                let mut table = &mut tried;
                for step in at {
                    let next = table
                        .entry(step.clone())
                        .or_insert_with(|| toml::Table::new().into());
                    let Some(next) = next.as_table_mut() else {
                        return false;
                    };
                    table = next;
                }
                table.insert(key.into(), value.clone());
                tried.try_into::<Config>().is_ok()
            };
            file.retain(|key, value| {
                if fits(at, key, value) {
                    return true;
                }
                if let Some(table) = value.as_table_mut() {
                    at.push(key.into());
                    drop_bad(table, whole, at, bad);
                    at.pop();
                    if fits(at, key, value) {
                        return true;
                    }
                }
                let mut name = at.join(".");
                if !name.is_empty() {
                    name.push('.');
                }
                bad.push(name + key);
                false
            });
        }
        let mut file: toml::Table = toml::from_str(text).ok()?;
        let whole = toml::Table::try_from(Self::default()).ok()?;
        let mut bad = Vec::new();
        drop_bad(&mut file, &whole, &mut Vec::new(), &mut bad);
        // Nothing found is no explanation, and the file did not load.
        if bad.is_empty() {
            return None;
        }
        let cfg: Self = file.clone().try_into().ok()?;
        Some((cfg.with_unread(&file), bad))
    }

    /// With the entries of the open tables in `file` that could not be read set aside.
    fn with_unread(self, file: &toml::Table) -> Self {
        let mut cfg = self;
        cfg.keep_unread::<CustomPalette>(file, &["graphics", "palettes", "palettes"]);
        cfg.keep_unread::<crate::shader_pass::ShaderStackConfig>(
            file,
            &["graphics", "shader_presets", "presets"],
        );
        cfg.keep_unread::<RememberedLatency>(file, &["input", "latency_reports"]);
        cfg
    }

    /// Set aside the entries of `file`'s `table` that are no `T`.
    fn keep_unread<T: serde::de::DeserializeOwned>(
        &mut self,
        file: &toml::Table,
        table: &'static [&'static str],
    ) {
        let Some(entries) = table
            .iter()
            .try_fold(file, |at, key| at.get(*key)?.as_table())
        else {
            return;
        };
        for (name, entry) in entries {
            if entry.clone().try_into::<T>().is_err() {
                eprintln!("rustynes: config: {}", entry_unread(table));
                self.unread.push((table, name.clone(), entry.clone()));
            }
        }
    }

    /// Save `palette` in the player's bank. What could not be read under that name is
    /// replaced, and does not come back when the new one is deleted.
    pub(crate) fn save_palette(&mut self, name: String, palette: CustomPalette) {
        self.replaced("palettes", &name);
        self.graphics.palettes.palettes.insert(name, palette);
    }

    /// Save the shader stack in use as a preset, as [`Self::save_palette`] does.
    pub(crate) fn save_preset(&mut self, name: String) {
        self.replaced("presets", &name);
        let stack = self.graphics.shader_stack.clone();
        self.graphics.shader_presets.presets.insert(name, stack);
    }

    /// Add the built-in shader presets whose names are free. One that could not be
    /// read has its name: nobody asked to replace it.
    pub(crate) fn add_builtin_presets(&mut self) {
        for (name, stack) in crate::shader_pass::ShaderPresetBank::builtins() {
            if !self.is_unread("presets", &name) {
                let presets = &mut self.graphics.shader_presets.presets;
                presets.entry(name).or_insert(stack);
            }
        }
    }

    /// Whether the entry `name` of the list that ends in `list` could not be read.
    fn is_unread(&self, list: &str, name: &str) -> bool {
        self.unread
            .iter()
            .any(|(table, unread, _)| table.last() == Some(&list) && unread == name)
    }

    /// Give up what could not be read as `name` of the list that ends in `list`.
    fn replaced(&mut self, list: &str, name: &str) {
        self.unread
            .retain(|(table, unread, _)| table.last() != Some(&list) || unread != name);
    }

    /// Whether a save would write something else than for `before`. By the text where
    /// the two are unequal: a NaN in the file (it is a TOML number) is unequal to
    /// itself, and asked for a save with every redraw.
    pub(crate) fn differs(&self, before: &Self) -> bool {
        self != before
            && match (self.to_text(), before.to_text()) {
                (Ok(now), Ok(then)) => now != then,
                _ => true,
            }
    }

    /// Put a game's own shader stack in use, or none. It is not the player's: it
    /// goes with the game, and no save writes it. Until v3.8.2 it became the setting
    /// for every game. A stack the player changed meanwhile is theirs, and stays.
    /// Returns whether the stack in use changed.
    pub(crate) fn set_game_stack(
        &mut self,
        stack: Option<crate::shader_pass::ShaderStackConfig>,
    ) -> bool {
        let used = &mut self.graphics.shader_stack;
        let mut before = self.game_stack.take();
        let left = before.take_if(|(_, game)| used == game);
        let changed = left.is_some() || stack.is_some();
        if let Some((own, _)) = left {
            *used = own;
        }
        if let Some(stack) = stack {
            let own = std::mem::replace(used, stack.clone());
            self.game_stack = Some((own, stack));
        }
        changed
    }

    /// Use `stack`, which the player has picked. v3.8.3: from then on it is theirs, also
    /// where it is the very stack the game brought: it was taken for the game's, and
    /// neither saved nor there for the next game.
    pub(crate) fn pick_stack(&mut self, stack: crate::shader_pass::ShaderStackConfig) {
        self.game_stack = None;
        self.graphics.shader_stack = stack;
    }

    /// Every setting back to its default. What could not be read is no setting, and
    /// stays as it is in the file.
    pub(crate) fn reset(&mut self) {
        *self = Self {
            unread: std::mem::take(&mut self.unread),
            kept_file: self.kept_file.take(),
            ..Self::default()
        };
    }

    /// How many entries of the file could not be read.
    #[must_use]
    pub const fn unread_entries(&self) -> usize {
        self.unread.len()
    }

    /// The text to save: the settings, and the entries that could not be read, as
    /// they were. One saved since then under the same name has the place.
    fn to_text(&self) -> Result<String, toml::ser::Error> {
        if self.game_stack.is_some() {
            let mut own = self.clone();
            own.set_game_stack(None);
            return own.to_text();
        }
        if self.unread.is_empty() {
            return toml::to_string_pretty(self);
        }
        let mut file = toml::Table::try_from(self)?;
        for (table, name, entry) in &self.unread {
            let mut at = &mut file;
            for key in *table {
                let inner = at
                    .entry(*key)
                    .or_insert_with(|| toml::Value::Table(toml::Table::new()));
                let toml::Value::Table(inner) = inner else {
                    unreachable!("the settings hold a table here");
                };
                at = inner;
            }
            at.entry(name.clone()).or_insert_with(|| entry.clone());
        }
        toml::to_string_pretty(&file)
    }

    /// Load from an explicit path.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError`] on I/O or parse failure.
    pub fn load_from(path: &Path) -> Result<Self, ConfigError> {
        let bytes = fs::read_to_string(path)?;
        Ok(Self::from_text(&bytes)?)
    }

    /// Save to the default path, creating parent directories if missing.
    //
    // Used by the planned Sprint 5-3 egui modal ("Save Settings" button)
    // and exercised by the unit tests; the bin currently doesn't write
    // configs from code.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError`] on I/O or serialization failure.
    ///
    /// # Panics
    ///
    /// v3.7.2 — always, in this crate's unit tests (`cfg(test)`), instead of
    /// writing: a test that loads a ROM through `App::load_rom_at` must not be
    /// able to overwrite the developer's real `config.toml` with test
    /// defaults. `App` saves through its own `config_path` (`None` in tests);
    /// this guard is the second line, so any test path that still reaches the
    /// default location fails loudly rather than clobbering it. Tests that
    /// exercise saving use [`Self::save_to`] on a tempdir.
    pub fn save(&self) -> Result<(), ConfigError> {
        // The refusal comes first, so it fires even where no default path
        // resolves (HOME unset), not only when there is a file to clobber.
        #[cfg(test)]
        panic!(
            "Config::save() from a unit test would overwrite the user's real config ({}); \
             save to an explicit path (save_to on a tempdir) instead",
            default_path_for_message()
        );
        #[cfg(not(test))]
        {
            let Some(path) = Self::default_path() else {
                return Ok(());
            };
            self.save_to(&path)
        }
    }

    /// Save to an explicit path.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError`] on I/O or serialization failure.
    pub fn save_to(&self, path: &Path) -> Result<(), ConfigError> {
        if self.kept_file.as_deref() == Some(path) {
            return Err(ConfigError::Io(io::Error::other(
                "the file is damaged and no copy of it could be made, so it is left as it is",
            )));
        }
        // Serialize, then hand the bytes to the shared atomic writer.
        //
        // The seven-property write sequence that used to live inline here moved
        // to `crate::atomic_write` in v2.4.0 (item C), unchanged in behaviour on
        // Unix and with one ADDITION this path never had: a bounded retry past a
        // transient Windows sharing violation. On Windows `MoveFileEx` fails if
        // another process has the target open, and an antivirus scanner or search
        // indexer reading `config.toml` is enough -- a save that failed for no
        // visible reason, on a platform this project's CI does not run the suite
        // on. POSIX has no such constraint, which is why it went unnoticed here.
        //
        // The full rationale for each property, and the platform table, is in
        // that module's docs rather than duplicated at each of the four call
        // sites it now serves.
        let s = self.to_text()?;
        // The owner-only writer: `config.toml` holds the `RetroAchievements`
        // token, so a replacement never inherits a mode wider than 0600 from
        // the file it replaces (see `write_atomic_owner_only`).
        save_bytes_keeping_backups(
            path,
            s.as_bytes(),
            crate::atomic_write::write_atomic_owner_only,
        )
    }
}

/// v3.7.2 — the environment variable that, when set and non-empty, replaces
/// the platform config directory ([`Config::default_path`]).
pub const CONFIG_DIR_ENV: &str = "RUSTYNES_CONFIG_DIR";

/// v3.7.2 — the environment variable that, when set and non-empty, replaces
/// the platform data directory ([`Config::default_data_dir`]).
pub const DATA_DIR_ENV: &str = "RUSTYNES_DATA_DIR";

/// The override directory when it is set and non-empty, else the platform
/// directory. Pure, so the precedence is testable without touching the
/// process environment (setting variables in a multi-threaded test binary is
/// itself unsound).
fn dir_or_override(
    override_dir: Option<std::ffi::OsString>,
    platform_dir: Option<PathBuf>,
) -> Option<PathBuf> {
    match override_dir {
        Some(dir) if !dir.is_empty() => Some(PathBuf::from(dir)),
        _ => platform_dir,
    }
}

/// The default config path for a test-guard panic message, or a note that
/// none resolves.
#[cfg(test)]
fn default_path_for_message() -> String {
    Config::default_path().map_or_else(
        || "no default path resolves here".to_string(),
        |p| format!("at {}", p.display()),
    )
}

/// v3.7.2 — the body of [`Config::save_to`] after serialisation, with the
/// final replace injected so a test can make it fail AFTER the backup was
/// taken. Production passes `crate::atomic_write::write_atomic`.
///
/// - **Identical content:** nothing is written and nothing rotates, so an
///   ordinary session saving unchanged settings does not churn the backups.
///   The file and its directory are still fsynced (`resync_unchanged`): an
///   earlier save may have installed exactly these bytes and then failed its
///   directory fsync, reporting an error, and a retry that now returned `Ok`
///   without the barrier would report durability it never established.
/// - **Changed content:** the current file is kept as `.bak`
///   (`rotate_config_backups`) BEFORE the replace; if that fails, the save
///   fails and the live file is untouched.
/// - **No file yet:** a plain replace.
///
/// Every path narrows the existing backup slots to owner-only access
/// ([`tighten_all_backup_slots`]). Before, only the changed-content
/// path did (inside `rotate_config_backups`), so a `.bak` left at 0644 by an
/// older build or a manual restore kept the `RetroAchievements` token readable
/// by other users for as long as the saves did not change the file, and
/// indefinitely beside a deleted `config.toml`. The live file itself is
/// narrowed by an unchanged save ([`tighten_live_config`]) and capped at 0600
/// by `Config::save_to`'s owner-only writer on a changing one.
fn save_bytes_keeping_backups(
    path: &Path,
    bytes: &[u8],
    replace: impl FnOnce(&Path, &[u8]) -> std::io::Result<()>,
) -> Result<(), ConfigError> {
    save_bytes_keeping_backups_with(path, bytes, replace, resync_unchanged)
}

/// [`save_bytes_keeping_backups`] with the unchanged-content barrier injected,
/// so a test can see it run (and fail) on that path.
fn save_bytes_keeping_backups_with(
    path: &Path,
    bytes: &[u8],
    replace: impl FnOnce(&Path, &[u8]) -> std::io::Result<()>,
    resync: impl FnOnce(&Path) -> std::io::Result<()>,
) -> Result<(), ConfigError> {
    tighten_damaged_copies(path);
    match fs::read(path) {
        Ok(old) if old == bytes => {
            // Nothing rotates, so nothing else would reach the slots.
            tighten_live_config(path);
            tighten_all_backup_slots(path);
            return Ok(resync(path)?);
        }
        // The rotation narrows every slot itself, on both of its paths. The
        // live file needs nothing here: `Config::save_to` replaces it through
        // `write_atomic_owner_only`, which caps the replacement at 0600 itself.
        Ok(old) => rotate_config_backups(path, &old)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // A deleted `config.toml` can leave its backups behind; the
            // fresh file is written without a rotation, so narrow them here.
            tighten_all_backup_slots(path);
        }
        Err(e) => return Err(e.into()),
    }
    replace(path, bytes)?;
    Ok(())
}

/// Narrow every backup slot of `path` to owner-only access
/// ([`tighten_backup_slot`] on each of [`config_backup_paths`]), for the save
/// paths that do not rotate: an unchanged save and a save with no live file.
/// Never fails the save (a slot that cannot be narrowed is a warning), and a
/// no-op off Unix.
fn tighten_all_backup_slots(path: &Path) {
    for slot in &config_backup_paths(path) {
        tighten_backup_slot(slot);
    }
}

/// The same for the copies of a damaged `config.toml`, which hold the token too: those
/// made before v3.2.0 can be readable by others.
fn tighten_damaged_copies(path: &Path) {
    for copy in crate::atomic_write::set_aside_names(path) {
        tighten_backup_slot(&copy);
    }
}

/// Narrow the live `config.toml` to owner-only access on a save that finds
/// its bytes already in place, so writes nothing.
///
/// `write_atomic` deliberately keeps a replaced file's mode, which is right
/// for a battery save or a state but not for the file holding the
/// `RetroAchievements` token: a `config.toml` an older build created under a
/// 022 umask, or one restored from a backup with a plain `cp`, stayed 0644
/// through every later save. A save that CHANGES the file is covered by
/// `Config::save_to` writing through `write_atomic_owner_only`, which caps the
/// replacement's mode itself and so does not depend on this narrowing
/// succeeding; this function covers the save that replaces nothing. The
/// file is resolved through a symlink exactly as `write_atomic` resolves it
/// (`resolve_write_target`), so the file narrowed is the file the save
/// writes; a dotfiles-managed `config.toml` is narrowed at its real location
/// and the link itself is left alone.
///
/// The narrowing goes through the backups' race-free path: one `O_NOFOLLOW`
/// open, an `fstat` file-type check, and `fchmod` through that descriptor
/// ([`open_backup_slot`], [`narrow_backup_mode`]), so a stricter mode (0400)
/// is kept and nothing is ever widened.
///
/// A failure (a mount without POSIX modes, a file owned by another
/// user) is a warning naming the path and the error, never the contents, and
/// does not fail the save. A no-op off Unix.
#[cfg(unix)]
fn tighten_live_config(path: &Path) {
    let real = crate::atomic_write::resolve_write_target(path);
    let tightened = open_backup_slot(&real)
        .and_then(|file| file.map_or(Ok(()), |file| narrow_backup_mode(&file)));
    if let Err(e) = tightened {
        eprintln!(
            "rustynes: could not restrict the config file {} to owner-only access: {e}",
            real.display()
        );
    }
}

#[cfg(not(unix))]
const fn tighten_live_config(_path: &Path) {}

/// The durability barrier for a save that found the bytes already in place:
/// fsync the file (resolved through a symlink, as `write_atomic` resolves it)
/// and then its directory, with no rewrite and no rotation. Unix only: on
/// Windows `write_atomic`'s `MoveFileEx` already orders the metadata write and
/// there is no directory handle to sync.
#[cfg(unix)]
fn resync_unchanged(path: &Path) -> std::io::Result<()> {
    let real = crate::atomic_write::resolve_write_target(path);
    fs::File::open(&real)?.sync_all()?;
    crate::atomic_write::sync_parent_dir(&real)
}

#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)] // the Unix signature
const fn resync_unchanged(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

/// v3.7.2 — how many previous versions of `config.toml` a save keeps:
/// `config.toml.bak` (the newest), `.bak.1` and `.bak.2` (the oldest).
pub const CONFIG_BACKUPS: usize = 3;

/// The mode every config backup is created at on Unix: owner read/write, and
/// nothing else, whatever the live file's mode.
///
/// `config.toml` holds the `RetroAchievements` token, so a backup must never
/// be readable by other users, whatever the umask: the staged file is created
/// at this mode and then set to it exactly. It is not copied from the live
/// file either. A read-only `config.toml` (0400) must not yield read-only
/// backups, which the next rotation could not replace cleanly, and a loosened
/// one must not yield readable copies of the token.
pub const CONFIG_BACKUP_MODE: u32 = 0o600;

/// The backup paths for `path`, newest first: `<name>.bak`, `<name>.bak.1`,
/// ..., [`CONFIG_BACKUPS`] of them, beside the file (beside the symlink, when
/// `path` is one).
///
/// The suffix is appended to the file name as an `OsString`, so a name that
/// is not valid UTF-8 keeps its exact bytes. The application's own file is
/// always `config.toml`, but its DIRECTORY comes from `$XDG_CONFIG_HOME` /
/// the home directory and [`Config::save_to`] takes any path, and a lossy
/// conversion would put the backups beside a different, U+FFFD-mangled name.
#[must_use]
pub fn config_backup_paths(path: &Path) -> Vec<PathBuf> {
    let name = path.file_name().map_or_else(
        || std::ffi::OsString::from("config.toml"),
        std::ffi::OsStr::to_os_string,
    );
    (0..CONFIG_BACKUPS)
        .map(|i| {
            let mut backup = name.clone();
            if i == 0 {
                backup.push(".bak");
            } else {
                backup.push(format!(".bak.{i}"));
            }
            path.with_file_name(backup)
        })
        .collect()
}

/// v3.7.2 — keep the previous config before [`Config::save_to`] replaces it.
///
/// Four steps, in this order:
///
/// 1. **Stage** `previous` (the live file's current bytes) into a fresh,
///    exclusively created file in the backups' directory, at
///    [`CONFIG_BACKUP_MODE`], and fsync it.
/// 2. **Rotate**: `.bak.1` to `.bak.2` (dropping the old `.bak.2`), then
///    `.bak` to `.bak.1`.
/// 3. **Install** the staged file as `.bak` with a rename.
/// 4. **Sync** the backups' directory, so the new `.bak` survives a power loss
///    even when it is NOT the directory the caller's final `write_atomic`
///    syncs: with `config.toml` a symlink into another directory, the backups
///    sit beside the link while `write_atomic` replaces (and syncs the
///    directory of) the link's target.
///
/// Staging comes FIRST so that the step most likely to fail, writing bytes
/// (a full disk, a quota, an I/O error), fails before any existing backup has
/// moved: a staging failure leaves every backup exactly as it was. If the
/// rotation had come first, a full disk would let the renames through and fail
/// the write, so one failed save would drop `.bak.2` and leave no `.bak`, and
/// each retry would evict another backup.
///
/// What remains after staging is renames within one directory, which do not
/// allocate data blocks. If one fails anyway, the staged copy is removed and
/// the error returned; the live file is still untouched (the caller does not
/// replace it), so nothing that existed is lost beyond the oldest slot this
/// rotation was going to drop.
///
/// When the newest backup already equals the live file (an earlier save
/// backed it up and then failed to replace it), nothing rotates: rotating
/// again would push a genuinely older version off the end on every retry.
/// That shortcut is taken only for a `.bak` that is a regular file (not a
/// symlink) whose mode is, or can be narrowed to, within
/// [`CONFIG_BACKUP_MODE`] (see `newest_backup_already_holds`), and it still
/// runs step 4, the directory fsync, since the save that installed `.bak` may
/// have failed there.
///
/// On both paths every existing backup slot is then narrowed to owner-only
/// access (`tighten_backup_slot`; v3.7.3), so a backup an older build or a
/// manual restore left at 0644 does not keep the `RetroAchievements` token
/// readable by other users while it ages through the slots, or while
/// unchanged saves leave it in place.
///
/// The live file itself is never renamed or written here.
fn rotate_config_backups(path: &Path, previous: &[u8]) -> Result<(), ConfigError> {
    rotate_config_backups_with(path, previous, stage_backup, sync_backup_dir)
}

/// Step 4 of [`rotate_config_backups`]: fsync the directory holding the
/// backups (an unsupported directory fsync is excused, as for
/// `write_atomic`). A no-op off Unix.
#[cfg(unix)]
fn sync_backup_dir(newest_backup: &Path) -> std::io::Result<()> {
    crate::atomic_write::sync_parent_dir(newest_backup)
}

#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)] // the Unix signature
const fn sync_backup_dir(_newest_backup: &Path) -> std::io::Result<()> {
    Ok(())
}

/// Whether `.bak` already holds exactly `previous` AND may be kept as it is.
///
/// It must be a regular file, opened by [`open_backup_slot`] so a symlink at
/// `.bak` is never followed: a link (whatever its target holds) is not a
/// backup, and returns false so the normal stage, rotate and install path
/// replaces it with a regular file. The bytes are read from the descriptor
/// that was checked, not by reopening the path. On Unix its mode must also
/// end up within [`CONFIG_BACKUP_MODE`]: a matching `.bak` left at 0644 (an
/// older build's migration backup under a 022 umask, or a manual restore)
/// would keep the `RetroAchievements` token readable by other users, so it is
/// narrowed by [`narrow_backup_mode`] (to 0600 there; a stricter 0400 is kept
/// as it is), and if that fails this returns false and the normal path
/// installs a fresh 0600 copy instead.
fn newest_backup_already_holds(newest_backup: &Path, previous: &[u8]) -> bool {
    use std::io::Read as _;
    let Ok(Some(mut file)) = open_backup_slot(newest_backup) else {
        return false;
    };
    // Read at most one byte more than `previous`: enough to tell a longer
    // file from a match, without pulling an arbitrarily large file someone
    // else put in the slot into memory (v3.7.4 audit of #700's final
    // Antigravity round; `open_backup_slot` documents that threat model).
    let limit = u64::try_from(previous.len()).map_or(u64::MAX, |n| n.saturating_add(1));
    let mut bytes = Vec::with_capacity(previous.len().saturating_add(1));
    let holds = file.by_ref().take(limit).read_to_end(&mut bytes).is_ok() && bytes == previous;
    #[cfg(unix)]
    let holds = holds && narrow_backup_mode(&file).is_ok();
    holds
}

/// Open the backup slot `slot` for reading, without following a symlink, and
/// return it only when it is a regular file: `Ok(None)` when the slot is
/// empty, a symlink, or anything else that is not a regular file (a FIFO, a
/// socket, a directory). Those are not backups this code made, so they are
/// neither read nor chmodded.
///
/// Threat model, on Unix: the backups sit in the user's config directory, and
/// a process that can write there (another local user on a misconfigured,
/// group- or world-writable directory, or a hostile program running as the
/// user) could swap a symlink into a slot between a check and a use. A
/// `symlink_metadata` check followed by a path-based `chmod` would follow that
/// symlink and chmod (or read) whatever it points at. So the slot is opened
/// once with `O_NOFOLLOW` (a symlink fails the open with `ELOOP`) and
/// `O_NONBLOCK` (a FIFO swapped in cannot block the save waiting for a
/// writer), the file type is taken from that descriptor (`fstat`), and every
/// later read and chmod goes through the same descriptor (`fchmod`): there is
/// no second path lookup to race. A non-regular file found by the open
/// itself failing (`ENXIO` for a socket, or a platform's own error for
/// `O_NOFOLLOW` on a link) is recognised by `symlink_metadata` after the fact,
/// which only decides whether the failure is worth a warning; it acts on
/// nothing.
///
/// Off Unix there is no `O_NOFOLLOW`; the slot is checked with
/// `symlink_metadata` and opened by path, as before v3.7.3.
fn open_backup_slot(slot: &Path) -> std::io::Result<Option<fs::File>> {
    #[cfg(unix)]
    let opened = {
        use std::os::unix::fs::OpenOptionsExt as _;
        fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(slot)
    };
    #[cfg(not(unix))]
    let opened = match fs::symlink_metadata(slot) {
        Ok(meta) if meta.file_type().is_file() => fs::File::open(slot),
        Ok(_) => return Ok(None),
        Err(e) => Err(e),
    };
    let file = match opened {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        #[cfg(unix)]
        Err(e) if e.raw_os_error() == Some(libc::ELOOP) => return Ok(None),
        Err(e) => {
            // Not a regular file (a link on a platform that reports
            // `O_NOFOLLOW` differently, a socket): skip it. Otherwise the
            // open really failed (`EACCES` on a slot with no owner read).
            return match fs::symlink_metadata(slot) {
                Ok(meta) if !meta.file_type().is_file() => Ok(None),
                _ => Err(e),
            };
        }
    };
    if file.metadata()?.file_type().is_file() {
        Ok(Some(file))
    } else {
        Ok(None)
    }
}

/// Narrow the open backup `file` to at most [`CONFIG_BACKUP_MODE`]: clear
/// group and other access, the execute bits, and setuid, setgid and sticky,
/// and never ADD a bit, so a 0400 backup stays 0400 rather than widening to
/// 0600. The mode is changed (with `fchmod`, through the descriptor) only when
/// narrowing changes it.
#[cfg(unix)]
fn narrow_backup_mode(file: &fs::File) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    let mode = file.metadata()?.permissions().mode() & 0o7777;
    let narrowed = mode & CONFIG_BACKUP_MODE;
    if narrowed != mode {
        file.set_permissions(fs::Permissions::from_mode(narrowed))?;
    }
    Ok(())
}

/// Narrow one backup slot to owner-only access (see [`narrow_backup_mode`]),
/// after a rotation and on the no-churn shortcut alike, for every slot and
/// not only the ones a rotation moved: a `.bak.2` left at 0644 while `.bak.1`
/// is missing is never renamed, and an unchanged save rotates nothing, yet
/// either would keep the `RetroAchievements` token readable by other users.
///
/// An empty slot, a symlink or another non-regular file is skipped silently
/// (see [`open_backup_slot`]: a link in a slot is not ours to chmod). Any
/// other failure (a FAT, exFAT or CIFS mount that does not store POSIX modes,
/// a file owned by another user, a slot with no owner read so the open fails
/// with `EACCES`) is reported as a warning naming the path and the error,
/// never the contents, and does not fail the save: the backup is still a
/// backup, and the live file has not been touched. A no-op off Unix (split
/// like [`sync_backup_dir`], so the no-op is a `const fn` there).
#[cfg(unix)]
fn tighten_backup_slot(slot: &Path) {
    let tightened = open_backup_slot(slot)
        .and_then(|file| file.map_or(Ok(()), |file| narrow_backup_mode(&file)));
    if let Err(e) = tightened {
        // A slot that could not be opened (no owner read) but whose mode is
        // already within `CONFIG_BACKUP_MODE` (0200, 0000) needs nothing, so
        // it is not worth a warning. This `lstat` only decides that; it
        // changes nothing.
        let already_narrow = fs::symlink_metadata(slot).is_ok_and(|meta| {
            use std::os::unix::fs::PermissionsExt as _;
            meta.permissions().mode() & 0o7777 & !CONFIG_BACKUP_MODE == 0
        });
        if already_narrow {
            return;
        }
        eprintln!(
            "rustynes: could not restrict the config backup {} to owner-only access: {e}",
            slot.display()
        );
    }
}

#[cfg(not(unix))]
const fn tighten_backup_slot(_slot: &Path) {}

/// How many staging names to try past ones already taken (an orphan from a
/// crashed run whose pid the OS has since reused), as `atomic_write` does for
/// its scratch names.
const STAGE_ATTEMPTS: u32 = 8;

/// [`rotate_config_backups`] with the staging write and the directory sync
/// injected, so a test can make the BACKUP write fail (ENOSPC, a quota) and
/// check that no existing backup moved, or see which directory is synced.
/// Production passes `stage_backup` and `sync_backup_dir`.
fn rotate_config_backups_with(
    path: &Path,
    previous: &[u8],
    stage: impl Fn(&Path, &[u8]) -> std::io::Result<()>,
    sync_dir: impl FnOnce(&Path) -> std::io::Result<()>,
) -> Result<(), ConfigError> {
    let backups = config_backup_paths(path);
    // Already kept: see the doc comment. The barrier still runs, because the
    // save that installed this `.bak` may have failed at exactly step 4.
    if newest_backup_already_holds(&backups[0], previous) {
        // `.bak` itself was narrowed above (the loop finds it already
        // narrow); the older slots are narrowed here, since an unchanged
        // save never moves them.
        for slot in &backups {
            tighten_backup_slot(slot);
        }
        sync_dir(&backups[0])?;
        return Ok(());
    }
    // 1. Stage. A failure here returns before anything existing changes. A
    // name already taken is skipped, up to `STAGE_ATTEMPTS` names.
    let mut attempt = 0;
    let staged = loop {
        let candidate = staging_path(&backups[0]);
        match stage(&candidate, previous) {
            Ok(()) => break candidate,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                attempt += 1;
                if attempt >= STAGE_ATTEMPTS {
                    return Err(e.into());
                }
            }
            Err(e) => return Err(e.into()),
        }
    };
    // 2. Rotate, oldest slot first: `.bak.1` -> `.bak.2`, `.bak` -> `.bak.1`.
    let rotate = || -> std::io::Result<()> {
        for i in (1..backups.len()).rev() {
            match fs::rename(&backups[i - 1], &backups[i]) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        // 3. Install.
        fs::rename(&staged, &backups[0])
    };
    let rotated = rotate();
    if rotated.is_err() {
        let _ = fs::remove_file(&staged);
    }
    // Narrow every slot to owner-only, moved or not (a `.bak.2` behind a
    // missing `.bak.1` is never renamed), and even after a failed rename,
    // which may already have moved an older backup up a slot.
    for slot in &backups {
        tighten_backup_slot(slot);
    }
    rotated?;
    // 4. Sync the backups' directory.
    sync_dir(&backups[0])?;
    Ok(())
}

/// A fresh staging name beside `.bak`: `<name>.bak.<pid>.<n>.staged`, unique
/// within the process (a counter) and across processes (the pid). It is
/// created exclusively by `stage_backup`, so a file already at that name is
/// skipped rather than truncated or followed (the rule `atomic_write` applies
/// to its scratch names).
fn staging_path(newest_backup: &Path) -> PathBuf {
    static STAGE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = STAGE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut name = newest_backup.file_name().map_or_else(
        || std::ffi::OsString::from("config.toml.bak"),
        std::ffi::OsStr::to_os_string,
    );
    name.push(format!(".{}.{seq}.staged", std::process::id()));
    newest_backup.with_file_name(name)
}

/// Write `bytes` to the new file `staged` (created exclusively; on Unix at
/// [`CONFIG_BACKUP_MODE`] and then set to it exactly, because `open(2)` masks
/// the requested mode with the umask) and fsync it. On any failure after
/// creating it, the partial file is removed. An existing file at `staged`
/// fails with `AlreadyExists` and is left alone.
fn stage_backup(staged: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let written = {
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            opts.mode(CONFIG_BACKUP_MODE);
        }
        let mut file = opts.open(staged)?;
        #[cfg(unix)]
        let exact = {
            use std::os::unix::fs::PermissionsExt as _;
            file.set_permissions(fs::Permissions::from_mode(CONFIG_BACKUP_MODE))
        };
        #[cfg(not(unix))]
        let exact = Ok(());
        exact
            .and_then(|()| file.write_all(bytes))
            .and_then(|()| file.sync_all())
        // `file` is closed here, before any removal (Windows cannot remove an
        // open file).
    };
    if written.is_err() {
        let _ = fs::remove_file(staged);
    }
    written
}

/// Rewrite every keycode value of a [`PadBindings`] to its canonical
/// current winit-0.30 `KeyCode` spelling. Used by [`Config::migrate_legacy`]
/// to clean up legacy winit-0.29 `VirtualKeyCode` value strings carried in
/// from a pre-v1.3.1 config.
fn canonicalize_pad(pad: &PadBindings) -> PadBindings {
    use crate::input::canonical_keycode_name;
    PadBindings {
        up: canonical_keycode_name(&pad.up),
        down: canonical_keycode_name(&pad.down),
        left: canonical_keycode_name(&pad.left),
        right: canonical_keycode_name(&pad.right),
        a: canonical_keycode_name(&pad.a),
        b: canonical_keycode_name(&pad.b),
        select: canonical_keycode_name(&pad.select),
        start: canonical_keycode_name(&pad.start),
    }
}

/// v3.7.0 — a typed spectate match id shorter than this is reported as
/// guessable ([`NetplayConfig::edge_match_is_guessable`]).
pub const GUESSABLE_MATCH_ID_LEN: usize = 22;

/// 16 bytes of the netplay key generator as 32 lowercase hex digits: the
/// spectate publish key and a minted match id. Native only, as the key
/// generator is.
#[cfg(not(target_arch = "wasm32"))]
fn random_hex16() -> String {
    use std::fmt::Write as _;
    rustynes_netplay::fresh_key_share()
        .iter()
        .take(16)
        .fold(String::new(), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// v3.7.4 VC-2 — the decoder-preset field is absent from a default save (so
    /// an untouched config round-trips byte-identically) and survives a round
    /// trip when set.
    #[test]
    fn palette_preset_is_unwritten_by_default_and_round_trips() {
        let def = Config::default();
        assert_eq!(def.graphics.palette_preset, None);
        let text = toml::to_string(&def).expect("serialise");
        assert!(
            !text.contains("palette_preset"),
            "default config writes the key"
        );
        let mut cfg = Config::default();
        cfg.graphics.palette_preset = Some("cxa1870s-japan".to_string());
        let text = toml::to_string(&cfg).expect("serialise");
        let back: Config = toml::from_str(&text).expect("parse");
        assert_eq!(
            back.graphics.palette_preset.as_deref(),
            Some("cxa1870s-japan")
        );
    }

    /// v3.7.0 — the spectate relay keeps a match id for its first key, so the
    /// publish key must survive across sessions: minted once, then reused.
    /// A malformed kept key (wrong length, not hex) is replaced.
    #[test]
    fn the_edge_publish_key_is_minted_once_and_kept() {
        let mut np = NetplayConfig::default();
        let (first, minted) = np.edge_publish_key_or_mint();
        assert!(minted);
        assert_eq!(first.len(), 32);
        assert!(first.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(np.edge_publish_key, first);
        let (again, minted_again) = np.edge_publish_key_or_mint();
        assert_eq!((again.as_str(), minted_again), (first.as_str(), false));
        let long = "AbCd".repeat(16);
        np.edge_publish_key.clone_from(&long);
        assert_eq!(
            np.edge_publish_key_or_mint(),
            (long.to_ascii_lowercase(), false),
            "a 64-digit key the relay accepts is kept"
        );
        np.edge_publish_key = "ab".repeat(33);
        assert!(np.edge_publish_key_or_mint().1, "66 digits is too long");
        np.edge_publish_key = "not-a-key".into();
        let (fresh, minted_fresh) = np.edge_publish_key_or_mint();
        assert!(minted_fresh);
        assert_ne!(fresh, "not-a-key");
        assert_eq!(fresh.len(), 32);
    }

    /// Viewers present no key, so a match id is a viewer's whole credential.
    /// With the field empty every hosted session gets a fresh unguessable id
    /// (in the relay's alphabet and length), and none is stored, so a viewer
    /// given one match's id cannot follow the host to the next (v3.7.1,
    /// maintainer 2026-11-11); a typed id is kept as typed and reported
    /// guessable when short.
    #[test]
    fn each_hosted_session_gets_a_fresh_unstored_match_id_unless_one_is_typed() {
        let mut np = NetplayConfig::default();
        assert!(!np.edge_match_is_guessable());
        let (id, minted) = np.edge_match_for_session();
        assert!(minted);
        assert_eq!(id.len(), 32);
        assert!(id.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(np.edge_match, "", "a minted id is not stored");
        let (next, minted_next) = np.edge_match_for_session();
        assert!(minted_next);
        assert_ne!(next, id, "the next session gets a new id");
        np.edge_match = " game1 ".into();
        assert_eq!(np.edge_match_for_session(), ("game1".to_string(), false));
        assert_eq!(
            np.edge_match_for_session(),
            ("game1".to_string(), false),
            "a typed id is reused"
        );
        assert!(np.edge_match_is_guessable());
        np.edge_match = "a".repeat(GUESSABLE_MATCH_ID_LEN);
        assert!(!np.edge_match_is_guessable());
    }
    use tempfile::TempDir;

    /// v3.4.0: the hosted base is opt-in. A config without the key loads with
    /// it empty, and then (in a build without `RUSTYNES_HOSTED_BASE`) the lobby
    /// URL and the TURN fetch are exactly what they were before.
    #[test]
    fn the_hosted_base_is_opt_in_and_only_fills_blanks() {
        let old: NetplayConfig =
            toml::from_str("signaling_url = \"\"\n").expect("pre-v3.4.0 table");
        assert_eq!(old.hosted_base_url, "");
        if rustynes_netplay::hosted::BUILD_HOSTED_BASE.is_none() {
            assert_eq!(old.hosted_base(), None);
            assert_eq!(old.effective_signaling_url(), "");
            assert_eq!(old.hosted_turn_url(), None);
        }

        let hosted = NetplayConfig {
            hosted_base_url: "https://rustynes-hosted.example.workers.dev/".into(),
            ..NetplayConfig::default()
        };
        assert_eq!(
            hosted.effective_signaling_url(),
            "wss://rustynes-hosted.example.workers.dev/signal"
        );
        assert_eq!(
            hosted.hosted_turn_url().as_deref(),
            Some("https://rustynes-hosted.example.workers.dev/turn-credentials")
        );

        // A signaling URL the user chose is kept.
        let mine = NetplayConfig {
            signaling_url: "wss://mine.example/".into(),
            ..hosted
        };
        assert_eq!(mine.effective_signaling_url(), "wss://mine.example/");
    }

    /// The browser lobby's Connect remembers the URL it used, but the hosted
    /// lobby's own URL (the seeded default) must not be stored as a choice:
    /// it would then win over a later change of the hosted base, pairing the
    /// old deployment's lobby with the new one's TURN.
    #[test]
    fn remembering_the_hosted_default_keeps_the_url_derived() {
        let mut c = NetplayConfig {
            hosted_base_url: "https://old.example.workers.dev".into(),
            ..NetplayConfig::default()
        };
        let seeded = c.effective_signaling_url();
        assert_eq!(seeded, "wss://old.example.workers.dev/signal");
        c.remember_signaling_url(&seeded);
        assert_eq!(c.signaling_url, "", "the hosted default is not a choice");

        // The base moves: the lobby URL follows it, matching the TURN URL.
        c.hosted_base_url = "https://new.example.workers.dev".into();
        assert_eq!(
            c.effective_signaling_url(),
            "wss://new.example.workers.dev/signal"
        );

        // A URL the user typed is remembered, and then wins.
        c.remember_signaling_url("wss://mine.example/signal");
        assert_eq!(c.signaling_url, "wss://mine.example/signal");
        assert_eq!(c.effective_signaling_url(), "wss://mine.example/signal");

        // Going back to the hosted lobby forgets the override again.
        c.remember_signaling_url("wss://new.example.workers.dev/signal");
        assert_eq!(c.signaling_url, "");

        // With no hosted base, every URL is a choice.
        let mut plain = NetplayConfig::default();
        if rustynes_netplay::hosted::BUILD_HOSTED_BASE.is_none() {
            plain.remember_signaling_url("wss://a.example");
            assert_eq!(plain.signaling_url, "wss://a.example");
        }
    }

    /// `#[serde(default)]` covers LOADING a config that lacks the key. It says
    /// nothing about SAVING, and the TOML serializer emits an empty table for an
    /// empty map — so a user who never opened the Latency Oracle would have had
    /// their config rewritten with a bare `[input.latency_reports]` on the first
    /// save after upgrading. Review on #414 caught the claim; this pins the fix.
    ///
    /// Both directions are asserted, because a `skip_serializing_if` that is too
    /// eager would silently discard real measurements.
    #[test]
    fn an_empty_latency_map_is_not_written_but_a_populated_one_is() {
        let empty = toml::to_string_pretty(&Config::default()).expect("serialize default");
        assert!(
            !empty.contains("latency_reports"),
            "an empty map was written to the config, so an untouched file does \
             not round-trip:\n{empty}"
        );

        let mut c = Config::default();
        c.input.latency_reports.insert(
            "deadbeef".to_owned(),
            RememberedLatency {
                frames: 3,
                unanimous: true,
                frame_micros: 16_639,
            },
        );
        let filled = toml::to_string_pretty(&c).expect("serialize populated");
        assert!(
            filled.contains("latency_reports"),
            "a real measurement was dropped on save:\n{filled}"
        );
        assert!(filled.contains("deadbeef"), "the ROM key was not written");

        // Round-trip both, because the string checks alone verify the KEY and
        // say nothing about the VALUE. `skip_serializing_if` on a field whose
        // `Deserialize` had drifted would still produce the right text and load
        // back as something else, and it is the load side the documentation
        // promises. (Review on #414.)
        let empty_back: Config = toml::from_str(&empty).expect("empty config re-parses");
        assert!(
            empty_back.input.latency_reports.is_empty(),
            "the omitted key did not come back as an empty map"
        );
        let filled_back: Config = toml::from_str(&filled).expect("populated config re-parses");
        assert_eq!(
            filled_back.input.latency_reports.get("deadbeef").copied(),
            Some(RememberedLatency {
                frames: 3,
                unanimous: true,
                frame_micros: 16_639,
            }),
            "the measurement did not survive a save/load round trip"
        );
    }

    /// v2.4.0 item D — `graphics.hd_packs` must not write an empty table.
    ///
    /// Same defect as `latency_reports` above, in a field that shipped in v1.5.0
    /// and carried the same false "byte-identical" claim ever since. v2.3.9
    /// corrected the prose and deliberately left the behaviour, because changing
    /// what a shipped feature writes is a separate decision; this is that
    /// decision.
    ///
    /// Both directions, because a `skip_serializing_if` that is too eager would
    /// silently discard a user's HD-pack mappings — a one-directional test passes
    /// just as happily against a field that never persists anything at all.
    #[test]
    fn an_empty_hd_pack_map_is_not_written_but_a_populated_one_is() {
        let empty = toml::to_string_pretty(&Config::default()).expect("serialize default");
        assert!(
            !empty.contains("hd_packs"),
            "an empty hd_packs table was written, so an untouched config does not \
             round-trip byte-identically:\n{empty}"
        );

        let mut c = Config::default();
        c.graphics
            .hd_packs
            .insert("smb3".to_owned(), std::path::PathBuf::from("/packs/smb3"));
        let filled = toml::to_string_pretty(&c).expect("serialize populated");
        assert!(
            filled.contains("hd_packs"),
            "a real HD-pack mapping was dropped on save:\n{filled}"
        );

        let empty_back: Config = toml::from_str(&empty).expect("empty config re-parses");
        assert!(
            empty_back.graphics.hd_packs.is_empty(),
            "the omitted key did not come back as an empty map"
        );
        let filled_back: Config = toml::from_str(&filled).expect("populated config re-parses");
        assert_eq!(
            filled_back.graphics.hd_packs.get("smb3"),
            Some(&std::path::PathBuf::from("/packs/smb3")),
            "the HD-pack mapping did not survive a save/load round trip"
        );
    }

    /// v2.4.0 item D — `graphics.shader_presets` must not write an empty table.
    ///
    /// The v1.2.0 half of the same pair. `ShaderPresetBank` is a struct rather
    /// than a bare map, so this one needed an `is_empty` on the type before
    /// `skip_serializing_if` could name anything — which is why it was easy to
    /// leave behind when `latency_reports` got the treatment.
    #[test]
    fn an_empty_shader_preset_bank_is_not_written_but_a_populated_one_is() {
        let empty = toml::to_string_pretty(&Config::default()).expect("serialize default");
        assert!(
            !empty.contains("shader_presets"),
            "an empty shader_presets table was written:\n{empty}"
        );

        let mut c = Config::default();
        c.graphics.shader_presets.presets.insert(
            "my-crt".to_owned(),
            crate::shader_pass::ShaderStackConfig::default(),
        );
        let filled = toml::to_string_pretty(&c).expect("serialize populated");
        assert!(
            filled.contains("shader_presets"),
            "a saved shader preset was dropped on save:\n{filled}"
        );
        assert!(filled.contains("my-crt"), "the preset name was not written");

        let empty_back: Config = toml::from_str(&empty).expect("empty config re-parses");
        assert!(
            empty_back.graphics.shader_presets.is_empty(),
            "the omitted key did not come back as an empty bank"
        );
        let filled_back: Config = toml::from_str(&filled).expect("populated config re-parses");
        assert!(
            filled_back
                .graphics
                .shader_presets
                .presets
                .contains_key("my-crt"),
            "the preset did not survive a save/load round trip"
        );
    }

    /// The whole point of item D, stated once as a property rather than per field.
    ///
    /// A default config must serialize to something that carries **no empty
    /// tables at all** for the three opt-in collections. Written as its own test
    /// because the per-field ones would each still pass if a FOURTH such field
    /// were added tomorrow without the attribute — this is the one that would
    /// start failing.
    #[test]
    fn a_default_config_writes_no_empty_opt_in_tables() {
        let text = toml::to_string_pretty(&Config::default()).expect("serialize default");
        for key in [
            "latency_reports",
            "hd_packs",
            "shader_presets",
            "device_keys",
        ] {
            assert!(
                !text.contains(key),
                "`{key}` was written for a default config, so an untouched file \
                 does not round-trip byte-identically:\n{text}"
            );
        }
    }

    /// A CHAIN of symlinks resolves all the way to the real file.
    ///
    /// Added because a mutation exposed that the intact-link test did not need
    /// `canonicalize` at all: `read_link` alone satisfies it, since one hop is
    /// enough for a single link. It is not enough for a chain -- `read_link`
    /// resolves exactly one level, so `a -> b -> c` would write to `b` and destroy
    /// the second link. `canonicalize` is what makes the multi-hop case correct,
    /// and this is what makes that load-bearing rather than incidental.
    #[cfg(unix)]
    #[test]
    fn saving_through_a_chain_of_symlinks_reaches_the_real_file() {
        let tmpdir = TempDir::new().expect("temp dir");
        let real = tmpdir.path().join("real.toml");
        let mid = tmpdir.path().join("mid.toml");
        let link = tmpdir.path().join("config.toml");
        std::fs::write(&real, "").expect("seed");
        std::os::unix::fs::symlink(&real, &mid).expect("link 1");
        std::os::unix::fs::symlink(&mid, &link).expect("link 2");

        let mut c = Config::default();
        c.input.turbo_a = true;
        c.save_to(&link).expect("save through the chain");

        for l in [&link, &mid] {
            assert!(
                std::fs::symlink_metadata(l)
                    .expect("stat")
                    .file_type()
                    .is_symlink(),
                "a link in the chain was replaced by a regular file: {}",
                l.display()
            );
        }
        let back: Config =
            toml::from_str(&std::fs::read_to_string(&real).expect("read")).expect("parses");
        assert!(
            back.input.turbo_a,
            "the save did not reach the end of the chain"
        );
    }

    /// A BROKEN symlink must be followed too, not replaced.
    ///
    /// The intact-link case was fixed first and left this one behind: a freshly
    /// created dotfiles link whose target does not exist yet makes `canonicalize`
    /// fail with `NotFound`, and falling back to the link's own path destroys
    /// exactly the setup the resolution exists to protect. It is the more likely
    /// of the two in practice -- `ln -s` then launch is the natural order.
    /// (Review on #420 found it surviving inside the fix for the intact case.)
    #[cfg(unix)]
    #[test]
    fn saving_through_a_broken_symlink_creates_the_target_and_keeps_the_link() {
        let tmpdir = TempDir::new().expect("temp dir");
        let dotfiles = tmpdir.path().join("dotfiles");
        std::fs::create_dir(&dotfiles).expect("mkdir");
        let real = dotfiles.join("config.toml"); // deliberately does NOT exist
        let link = tmpdir.path().join("config.toml");
        std::os::unix::fs::symlink(&real, &link).expect("symlink");
        assert!(
            !real.exists(),
            "the target must not exist for this test to mean anything"
        );

        let mut c = Config::default();
        c.input.turbo_a = true;
        c.save_to(&link).expect("save through the broken link");

        assert!(
            std::fs::symlink_metadata(&link)
                .expect("stat link")
                .file_type()
                .is_symlink(),
            "the save replaced a broken symlink with a regular file"
        );
        let back: Config = toml::from_str(&std::fs::read_to_string(&real).expect("read target"))
            .expect("target parses");
        assert!(
            back.input.turbo_a,
            "the save did not populate the link's target"
        );
    }

    /// The scratch file is created EXCLUSIVELY, so anything already sitting at
    /// that path is a hard failure rather than something to truncate.
    ///
    /// `File::create` follows symlinks and truncates, which makes a predictable
    /// scratch name a CWE-377 surface. `create_new` turns that into a failed save.
    /// The save must still leave the real config untouched, which is the half that
    /// matters: a hostile or merely stale scratch file must not cost the user
    /// their settings. (Review on #420.)
    #[cfg(unix)]
    #[test]
    fn an_occupied_scratch_path_fails_the_save_without_truncating_it() {
        let tmpdir = TempDir::new().expect("temp dir");
        let path = tmpdir.path().join("config.toml");
        let mut c = Config::default();
        c.input.turbo_a = true;
        c.save_to(&path).expect("first save");

        // Occupy every scratch name this process can produce next, by driving the
        // counter and planting a decoy at each candidate. One of them will be the
        // name the next save picks.
        //
        // v3.7.2 — the window was 0..64, predicted from zero. `SCRATCH_SEQ` is
        // process-global and every `write_atomic` in every parallel test
        // advances it (each save tries up to `SCRATCH_ATTEMPTS` = 8 names), so
        // once the counter passed 56 the save found a free name above the
        // window, SUCCEEDED, and the "damaged the existing config" assertion
        // fired. Now the window starts at the counter's
        // CURRENT value; 512 names covers this save's own attempts plus every
        // atomic write other tests could make in between, with room to spare.
        let decoy = tmpdir.path().join("decoy.txt");
        std::fs::write(&decoy, "do not truncate me").expect("decoy");
        let mut planted = Vec::new();
        let first = crate::atomic_write::peek_scratch_seq();
        for seq in first..first + 512 {
            let mut name = path.as_os_str().to_os_string();
            name.push(format!(".{}.{seq}.tmp", std::process::id()));
            let p = std::path::PathBuf::from(name);
            if std::os::unix::fs::symlink(&decoy, &p).is_ok() {
                planted.push(p);
            }
        }
        assert!(!planted.is_empty(), "planted no decoys");

        // The save must fail rather than follow a planted link.
        let mut c2 = Config::default();
        c2.input.turbo_b = true;
        let _ = c2.save_to(&path);

        assert_eq!(
            std::fs::read_to_string(&decoy).expect("decoy readable"),
            "do not truncate me",
            "the save followed a planted symlink and truncated its target"
        );
        let back: Config = toml::from_str(&std::fs::read_to_string(&path).expect("read"))
            .expect("config still parses");
        assert!(
            back.input.turbo_a && !back.input.turbo_b,
            "a failed save damaged the existing config"
        );
        for p in planted {
            let _ = std::fs::remove_file(p);
        }
    }

    /// A symlinked config must stay a symlink.
    ///
    /// `fs::write` follows a symlink and writes through to its target;
    /// `fs::rename` replaces the link itself. Without resolving the path first,
    /// the atomic-write fix would silently convert a user's `config.toml` symlink
    /// -- a dotfiles-repository setup is the common case -- into a regular file on
    /// the first automatic save, and their repository would stop receiving
    /// changes. That is a regression introduced by the fix rather than by the bug,
    /// which is why it is pinned rather than left to the reasoning. (Review on
    /// #420.)
    #[cfg(unix)]
    #[test]
    fn saving_through_a_symlink_writes_the_target_and_keeps_the_link() {
        let tmpdir = TempDir::new().expect("temp dir");
        let real = tmpdir.path().join("real-config.toml");
        let link = tmpdir.path().join("config.toml");
        std::fs::write(&real, "").expect("seed target");
        std::os::unix::fs::symlink(&real, &link).expect("symlink");

        let mut c = Config::default();
        c.input.turbo_a = true;
        c.save_to(&link).expect("save through the link");

        assert!(
            std::fs::symlink_metadata(&link)
                .expect("stat link")
                .file_type()
                .is_symlink(),
            "the save replaced the symlink with a regular file"
        );
        let back: Config = toml::from_str(&std::fs::read_to_string(&real).expect("read target"))
            .expect("target parses");
        assert!(
            back.input.turbo_a,
            "the save did not reach the symlink's target"
        );
    }

    /// A FAILED rename must not leave its scratch file behind either.
    ///
    /// Added because a mutation exposed the gap rather than because it was
    /// planned: deleting the cleanup on the rename-failure path left every test
    /// passing. The success path is easy to cover and the failure path is the one
    /// that accumulates litter on a user's disk.
    ///
    /// `rename`-onto-a-directory is the portable way to force the failure -- it
    /// fails on Unix (`EISDIR`/`ENOTDIR`) and on Windows -- without needing a
    /// read-only mount or a full disk.
    #[test]
    fn a_failed_rename_cleans_up_after_itself() {
        let tmpdir = TempDir::new().expect("temp dir");
        let path = tmpdir.path().join("config.toml");
        // The target is a DIRECTORY, so the rename cannot succeed.
        std::fs::create_dir(&path).expect("mkdir");

        let err = Config::default().save_to(&path);
        assert!(err.is_err(), "renaming onto a directory reported success");

        let leftovers: Vec<_> = std::fs::read_dir(tmpdir.path())
            .expect("read dir")
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n != "config.toml")
            .collect();
        assert!(
            leftovers.is_empty(),
            "a failed save left its scratch file behind: {leftovers:?}"
        );
        assert!(path.is_dir(), "the existing target was destroyed");
    }

    /// A save must not leave a truncated config behind, and must not leave its
    /// temporary file behind either.
    ///
    /// Both halves are asserted. A `save_to` that wrote to the temp file and
    /// never renamed would leave the target stale and pass a "no `.tmp` file"
    /// check only by accident; one that renamed but wrote nothing would pass a
    /// round-trip check on an empty file.
    #[test]
    fn saving_leaves_no_temp_file_and_a_readable_config() {
        // `TempDir` rather than a hand-named directory under `temp_dir()`: it is
        // already this module's convention, cannot collide between concurrent
        // runs, and cleans up even when an assertion panics. (Review on #420.)
        let tmpdir = TempDir::new().expect("temp dir");
        let path = tmpdir.path().join("nested").join("config.toml");

        let mut c = Config::default();
        c.input.turbo_a = true;
        c.save_to(&path).expect("save");

        // Assert on the DIRECTORY, not on a reconstructed temp filename. The
        // scratch name now carries the process id, so a test that rebuilt
        // `path + ".tmp"` would be checking a file that never existed under any
        // implementation -- an assertion that passes for the wrong reason.
        let leftovers: Vec<_> = std::fs::read_dir(path.parent().expect("parent"))
            .expect("read dir")
            .filter_map(Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n != "config.toml")
            .collect();
        assert!(
            leftovers.is_empty(),
            "a scratch file survived a successful save: {leftovers:?}"
        );

        let back: Config = toml::from_str(&std::fs::read_to_string(&path).expect("read"))
            .expect("the written config did not parse");
        assert!(back.input.turbo_a, "the saved value did not round-trip");

        // Overwriting an existing file is the common case (`rename` must replace).
        c.input.turbo_a = false;
        c.save_to(&path).expect("second save");
        let back2: Config =
            toml::from_str(&std::fs::read_to_string(&path).expect("read")).expect("parse");
        assert!(
            !back2.input.turbo_a,
            "the second save did not replace the first"
        );

        // The mode of an existing file must survive the replacement.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("chmod");
            c.save_to(&path).expect("third save");
            let mode = std::fs::metadata(&path).expect("stat").permissions().mode() & 0o777;
            assert_eq!(
                mode, 0o600,
                "an atomic save widened the user's file permissions"
            );
        }
    }

    #[test]
    fn parse_pal_reads_64_colours_and_rejects_short() {
        // A 192-byte file → 64 RGB triples, in order.
        let mut bytes = Vec::with_capacity(192);
        for i in 0..64u8 {
            bytes.extend_from_slice(&[i, i.wrapping_add(1), i.wrapping_add(2)]);
        }
        let pal = parse_pal(&bytes).expect("192-byte .pal parses");
        assert_eq!(pal[0], [0, 1, 2]);
        assert_eq!(pal[63], [63, 64, 65]);
        // A longer file (e.g. 512-entry) uses the first 64 colours.
        bytes.extend_from_slice(&[0xAA; 300]);
        assert_eq!(parse_pal(&bytes).unwrap()[0], [0, 1, 2]);
        // Too short → None.
        assert!(parse_pal(&[0u8; 191]).is_none());
    }

    #[test]
    fn load_pal_file_reports_missing_and_short_files_without_touching_config() {
        let dir = TempDir::new().unwrap();
        let missing = dir.path().join("gone.pal");
        let err = load_pal_file(&missing).unwrap_err();
        assert!(err.contains("gone.pal"), "{err}");
        let short = dir.path().join("short.pal");
        std::fs::write(&short, [0u8; 100]).unwrap();
        assert!(load_pal_file(&short).unwrap_err().contains("100 bytes"));
        let good = dir.path().join("good.pal");
        let bytes: Vec<u8> = (0..192u16).map(|i| (i & 0xFF) as u8).collect();
        std::fs::write(&good, &bytes).unwrap();
        assert_eq!(load_pal_file(&good).unwrap()[1], [3, 4, 5]);
    }

    /// A FIFO set as the palette file blocked `File::open` until a writer
    /// appeared, although v3.5.1's notes promise palettes the regular-file
    /// check (Antigravity on #630; the closed-PR review sweep). Run on a
    /// thread, so a regression fails on the timeout instead of hanging.
    #[cfg(unix)]
    #[test]
    fn load_pal_file_refuses_a_fifo_without_blocking() {
        let dir = TempDir::new().unwrap();
        let fifo = dir.path().join("pipe.pal");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo runs");
        assert!(made.success(), "mkfifo {}", fifo.display());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(load_pal_file(&fifo));
        });
        let err = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("a FIFO must be refused before open")
            .unwrap_err();
        assert!(err.contains("not a regular file"), "{err}");
    }

    /// The configured path is user-supplied and can name anything: a huge
    /// file, a FIFO, or a device that never ends. Only the first 192 bytes are
    /// used, so only 192 are read. Until v2.9.3 this was `std::fs::read`, which
    /// on `/dev/zero` grows a buffer until the allocator fails (agy on #571).
    /// Since the closed-PR review sweep a device is refused outright as not a
    /// regular file; the 192-byte bound still caps a long regular file.
    #[cfg(target_os = "linux")]
    #[test]
    fn load_pal_file_reads_only_what_a_palette_needs() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(load_pal_file(std::path::Path::new("/dev/zero")));
        });
        let err = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("an endless file must not be read to its end")
            .unwrap_err();
        assert!(err.contains("not a regular file"), "{err}");
        let dir = TempDir::new().unwrap();
        let long = dir.path().join("long.pal");
        std::fs::write(&long, vec![7u8; 4096]).unwrap();
        assert_eq!(load_pal_file(&long).unwrap(), [[7u8; 3]; 64]);
    }

    #[test]
    fn ntsc_palette_defaults_off_and_neutral() {
        // Default = disabled + neutral params, so the shipped presentation keeps
        // the built-in palette (byte-identical).
        let g = GraphicsConfig::default();
        assert!(
            !g.ntsc_palette_enabled,
            "generated palette must default off"
        );
        let p = g.ntsc_palette.to_params();
        assert!((p.saturation - 1.0).abs() < f64::EPSILON);
        assert!((p.hue - 0.0).abs() < f64::EPSILON);
        assert!((p.contrast - 1.0).abs() < f64::EPSILON);
        assert!((p.brightness - 1.0).abs() < f64::EPSILON);
        assert!((p.gamma - 1.8).abs() < f64::EPSILON);
    }

    #[test]
    fn defaults_round_trip_through_toml() {
        let cfg = Config::default();
        let s = toml::to_string_pretty(&cfg).unwrap();
        let back: Config = toml::from_str(&s).unwrap();
        assert_eq!(cfg, back);
    }

    #[test]
    fn missing_keys_use_defaults() {
        // Empty TOML -> all defaults.
        let cfg: Config = toml::from_str("").unwrap();
        assert_eq!(cfg, Config::default());
    }

    #[test]
    fn shortcut_registry_defaults_are_byte_identical() {
        // v1.2.0 Workstream H2 — the system-bindings section *is* the
        // remappable shortcut registry the menu reads. Every field carries a
        // `#[serde(default)]` returning today's hardcoded hotkey, so a config
        // with NO `[input.system]` section (and an empty one) must reproduce
        // the exact bindings the app shipped with — i.e. a pre-H2 / default
        // build is byte-identical. This guards the H2 promise directly.
        let expected = SystemBindings::default();

        // (a) a config file with no `[input.system]` at all — the real
        // pre-H2 / default-build case (`InputConfig::system` is
        // `#[serde(default)]`). This is the byte-identical guarantee.
        let no_section: Config = toml::from_str("").unwrap();
        assert_eq!(no_section.input.system, expected);

        // (b) a `[input.system]` table that supplies ONLY the original
        // (pre-1.0) required fields and omits every newer hotkey parses to
        // today's defaults for the omitted keys — i.e. an on-disk config
        // written before those keys existed upgrades silently. Parsed as a bare
        // `SystemBindings` because the surrounding `InputConfig::player1/2/system`
        // are themselves required fields.
        let legacy_section: SystemBindings = toml::from_str(
            "quit = \"Escape\"\n\
             save_state = \"F1\"\n\
             load_state = \"F4\"\n\
             rewind = \"F5\"\n\
             reset = \"F2\"\n\
             power_cycle = \"F3\"\n",
        )
        .unwrap();
        assert_eq!(legacy_section, expected);

        // (c) pin the literal default key strings so an accidental rebinding of
        // a default in a future edit is caught here (the registry serialises
        // these verbatim, which is what the menu accelerator labels show).
        assert_eq!(expected.quit, "Escape");
        assert_eq!(expected.save_state, "F1");
        assert_eq!(expected.load_state, "F4");
        assert_eq!(expected.rewind, "F5");
        assert_eq!(expected.reset, "F2");
        assert_eq!(expected.power_cycle, "F3");
        assert_eq!(expected.debug_overlay, "Backquote");
        assert_eq!(expected.open_rom, "F12");
        assert_eq!(expected.movie_record, "F6");
        assert_eq!(expected.movie_play, "F7");
        assert_eq!(expected.movie_branch, "F8");
        assert_eq!(expected.disk_swap, "F9");
        assert_eq!(expected.insert_coin, "F10");
        // No key of ours has two meanings by default.
        let all = toml::Value::try_from(&expected).unwrap();
        let keys: Vec<_> = all.as_table().unwrap().values().collect();
        let once: std::collections::HashSet<_> = keys.iter().filter_map(|k| k.as_str()).collect();
        assert_eq!(keys.len(), once.len());
        let pads = toml::to_string(&InputConfig::default().player1).unwrap()
            + &toml::to_string(&InputConfig::default().player2).unwrap();
        for key in [&expected.race_restart, &expected.race_ghost_off] {
            assert!(!pads.contains(key.as_str()), "{key} is a button");
        }
        // How a race looks: a file from before it could be chosen has the defaults.
        let old: RaceConfig = toml::from_str("online = true\n").unwrap();
        assert_eq!((old.clock, old.ghost_strength), (true, 50));
        assert_eq!(old.ghost_tint, GhostTint::None);
        assert_eq!(
            old,
            RaceConfig {
                online: true,
                ..RaceConfig::default()
            }
        );
        assert_eq!(expected.race_restart, "BracketLeft");
        assert_eq!(expected.race_ghost_off, "BracketRight");
        assert_eq!(expected.fullscreen, "F11");
        assert_eq!(expected.toggle_menu_bar, "KeyM");
        assert_eq!(expected.fast_forward, "Tab");
        assert_eq!(expected.frame_advance, "Backslash");
        assert_eq!(expected.pause, "Space");
        assert_eq!(expected.speed_up, "Equal");
        assert_eq!(expected.speed_down, "Minus");
        assert_eq!(expected.speed_reset, "Digit0");

        // (d) serialising then re-parsing the registry is a fixed point.
        let s = toml::to_string_pretty(&expected).unwrap();
        let back: SystemBindings = toml::from_str(&s).unwrap();
        assert_eq!(back, expected);
    }

    #[test]
    fn movie_bindings_default_to_f6_f7_f8() {
        // v1.4.0 Sprint 4.2: the TAS movie keys default to F6/F7/F8 and
        // round-trip through TOML.
        let cfg = Config::default();
        assert_eq!(cfg.input.system.movie_record, "F6");
        assert_eq!(cfg.input.system.movie_play, "F7");
        assert_eq!(cfg.input.system.movie_branch, "F8");
        let s = toml::to_string_pretty(&cfg).unwrap();
        let back: Config = toml::from_str(&s).unwrap();
        assert_eq!(cfg, back);
    }

    #[test]
    fn system_bindings_without_movie_keys_fall_back_to_defaults() {
        // A v1.3.x-era `[input.system]` block lacks the movie keys; the
        // `#[serde(default)]` attributes must fill them in so an older
        // on-disk config keeps loading without manual edits.
        let toml_str = r#"
quit = "Escape"
save_state = "F1"
load_state = "F4"
rewind = "F5"
reset = "F2"
power_cycle = "F3"
debug_overlay = "Backquote"
open_rom = "F12"
"#;
        let sys: SystemBindings = toml::from_str(toml_str).unwrap();
        assert_eq!(sys.movie_record, "F6");
        assert_eq!(sys.movie_play, "F7");
        assert_eq!(sys.movie_branch, "F8");
        // The pre-existing keys still parse.
        assert_eq!(sys.open_rom, "F12");
    }

    #[test]
    fn partial_overrides_apply() {
        let toml_str = r#"
[input.player1]
up = "KeyI"
down = "KeyK"
left = "KeyJ"
right = "KeyL"
a = "KeyZ"
b = "KeyX"
select = "ShiftRight"
start = "Enter"

[input.player2]
up = "KeyW"
down = "KeyS"
left = "KeyA"
right = "KeyD"
a = "KeyQ"
b = "KeyE"
select = "KeyL"
start = "KeyP"

[input.system]
quit = "Escape"
save_state = "F1"
load_state = "F4"
rewind = "F5"
reset = "F2"
power_cycle = "F3"
debug_overlay = "Backquote"

[rewind]
enabled = false
max_seconds = 30
keyframe_period = 60

[graphics]
present_mode = "Mailbox"

[audio]
sample_rate = 48000
"#;
        let cfg: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(cfg.input.player1.up, "KeyI");
        assert!(!cfg.rewind.enabled);
        assert_eq!(cfg.audio.sample_rate, 48_000);
        assert_eq!(cfg.graphics.present_mode, "Mailbox");
    }

    /// What a version before v3.8.2 reads of `[rewind]`, every key required, and
    /// the budget it makes of it.
    #[derive(Serialize, Deserialize)]
    struct OldRewind {
        enabled: bool,
        max_seconds: u32,
        keyframe_period: u32,
    }

    impl OldRewind {
        fn budget(&self) -> usize {
            let bytes = (u64::from(self.max_seconds) * 60).max(60) * 200 * 1024;
            usize::try_from(bytes.min(32 * 1024 * 1024)).expect("32 MiB at most")
        }
    }

    /// v3.8.2 (S4.9) — the rewind length in seconds became a memory limit. A file
    /// from before keeps exactly its budget, whether it is only read, saved
    /// again, or changed in some other setting.
    #[test]
    fn an_old_rewind_setting_keeps_its_budget() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.toml");
        for max_seconds in [0, 1, 2, 3, 30, 60, 600, 100_000] {
            let old = OldRewind {
                enabled: false,
                max_seconds,
                keyframe_period: 17,
            };
            // The old file: today's with the old table and one other setting.
            let mut file: toml::Table =
                toml::from_str(&toml::to_string_pretty(&Config::default()).unwrap()).unwrap();
            file.insert("rewind".into(), toml::Value::try_from(&old).unwrap());
            file["audio"]["sample_rate"] = 48_000.into();
            std::fs::write(&path, toml::to_string(&file).unwrap()).unwrap();

            let mut cfg = Config::load_from(&path).unwrap();
            assert_eq!(cfg.rewind.budget_bytes(), old.budget(), "{max_seconds}");
            cfg.input.run_ahead = 2;
            cfg.save_to(&path).unwrap();
            let again = Config::load_from(&path).unwrap();
            assert_eq!(again.rewind.budget_bytes(), old.budget(), "{max_seconds}");
            assert_eq!(
                (again.rewind.enabled, again.rewind.keyframe_period),
                (false, 17)
            );
            assert_eq!(
                (again.audio.sample_rate, again.input.run_ahead),
                (48_000, 2)
            );

            // And the older version still reads what this one saved.
            let saved: toml::Table =
                toml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            let back: OldRewind = saved["rewind"].clone().try_into().expect("it parses");
            assert_eq!(back.budget(), old.budget(), "{max_seconds}");
        }
    }

    /// The `toml` blocks of a page of the user guide, with the line each is on.
    fn documented_tables(page: &str) -> Vec<(usize, String)> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/user-guide")
            .join(page);
        let text = std::fs::read_to_string(&path).expect("the page");
        let mut blocks: Vec<(usize, String)> = Vec::new();
        let mut inside = false;
        for (n, line) in text.lines().enumerate() {
            match line.trim() {
                "```toml" => {
                    inside = true;
                    blocks.push((n + 1, String::new()));
                }
                "```" => inside = false,
                _ if inside => {
                    let block = &mut blocks.last_mut().expect("opened").1;
                    block.push_str(line);
                    block.push('\n');
                }
                _ => {}
            }
        }
        blocks
    }

    /// Every table the user guide shows, word for word, is a config this version
    /// reads. A key a table leaves out is a default, not a reason to refuse the
    /// file: then every other setting in it would be lost.
    #[test]
    fn every_table_in_the_user_guide_loads() {
        let mut refused = Vec::new();
        let mut rewind = 0;
        for page in ["configuration.md", "save-states-and-rewind.md"] {
            for (line, text) in documented_tables(page) {
                match toml::from_str::<Config>(&text) {
                    Ok(cfg) if text.contains("[rewind]") => {
                        assert_eq!(cfg.rewind, RewindConfig::default(), "{page}:{line}");
                        rewind += 1;
                    }
                    Ok(_) => {}
                    Err(e) => refused.push(format!("{page}:{line}: {}", e.message())),
                }
            }
        }
        assert_eq!(refused, [""; 0]);
        assert!(rewind >= 3, "the pages show the table: {rewind}");
    }

    /// Every table of the file with each of its keys taken away in turn: the rest
    /// still loads, and the key is its default. A new required key fails here,
    /// before it costs a player every setting in a file that lacks it.
    #[test]
    fn no_missing_key_refuses_the_file() {
        /// The paths of every key in `table`, the keys of tables in it included.
        fn paths(table: &toml::Table, at: &[String], out: &mut Vec<Vec<String>>) {
            for (key, value) in table {
                let path = [at, std::slice::from_ref(key)].concat();
                match value {
                    toml::Value::Table(inner) => paths(inner, &path, out),
                    toml::Value::Array(items) => {
                        for (n, item) in items.iter().enumerate() {
                            if let toml::Value::Table(inner) = item {
                                paths(inner, &[&path[..], &[n.to_string()]].concat(), out);
                            }
                        }
                    }
                    _ => {}
                }
                out.push(path);
            }
        }
        fn remove(table: &mut toml::Table, path: &[String]) {
            let (key, rest) = path.split_first().expect("a path");
            if rest.is_empty() {
                assert!(table.remove(key).is_some());
                return;
            }
            match table.get_mut(key) {
                Some(toml::Value::Table(inner)) => remove(inner, rest),
                Some(toml::Value::Array(items)) => {
                    let n: usize = rest[0].parse().expect("an index");
                    let item = items[n].as_table_mut().expect("a table");
                    remove(item, &rest[1..]);
                }
                _ => panic!("no table at {key}"),
            }
        }
        // The default file, with an entry in each list and map it leaves empty.
        let mut full = Config::default();
        full.input.latency_reports.insert(
            "a game".into(),
            RememberedLatency {
                frames: 2,
                unanimous: true,
                frame_micros: 16_639,
            },
        );
        full.graphics
            .palettes
            .palettes
            .insert("mine".into(), CustomPalette::from_base([[1, 2, 3]; 64]));
        let (_, stack) = crate::shader_pass::ShaderPresetBank::builtins().remove(0);
        full.graphics.shader_stack = stack.clone();
        full.graphics
            .shader_presets
            .presets
            .insert("mine".into(), stack);
        let text = toml::to_string(&full).unwrap();
        let table: toml::Table = toml::from_str(&text).unwrap();
        let mut keys = Vec::new();
        paths(&table, &[], &mut keys);
        assert!(keys.len() > 150, "{}", keys.len());
        let mut refused = Vec::new();
        let mut moved = Vec::new();
        for key in &keys {
            let mut less = table.clone();
            remove(&mut less, key);
            let name = key.join(".");
            match toml::from_str::<Config>(&toml::to_string(&less).unwrap()) {
                Err(e) => refused.push(format!("{name}: {}", e.message())),
                Ok(cfg) if cfg != full => moved.push(name),
                Ok(_) => {}
            }
        }
        assert_eq!(refused, [""; 0]);
        // What does change the config: this test's own entries, which go or change
        // when a key of theirs goes, and two keys whose absence says how old a file is.
        moved.retain(|key| {
            ![
                "graphics.palettes",
                "graphics.shader_",
                "input.latency_reports",
            ]
            .iter()
            .any(|own| key.starts_with(own) || own.starts_with(&format!("{key}.")))
        });
        assert_eq!(
            moved,
            ["netplay.edge_match_v370_checked", "rewind.memory_mib"]
        );
    }

    /// What cannot be read is not the program's to delete: an entry with a mistake
    /// in it is set aside, and written back as it was with every save. A good one
    /// saved under its name since then takes its place.
    #[test]
    fn an_entry_that_does_not_load_is_kept_in_the_file() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.toml");
        let mut cfg = Config::default();
        let good = CustomPalette::from_base([[9, 8, 7]; 64]);
        cfg.graphics
            .palettes
            .palettes
            .insert("good".into(), good.clone());
        let mut file: toml::Table = toml::from_str(&toml::to_string(&cfg).unwrap()).unwrap();
        let typo: toml::Value = toml::from_str::<toml::Table>(
            "colours = [[1, 2, 3], [4, 5, 6]]\nmade = 2026-12-24\nnote = \"mine, 0x10\"\n",
        )
        .unwrap()
        .into();
        let wrong: toml::Value = toml::from_str::<toml::Table>("frames = \"two\"\n")
            .unwrap()
            .into();
        let palettes = file["graphics"]["palettes"]["palettes"]
            .as_table_mut()
            .unwrap();
        palettes.insert("typo".into(), typo.clone());
        let mut reports = toml::Table::new();
        reports.insert("a game".into(), wrong.clone());
        file["input"]
            .as_table_mut()
            .unwrap()
            .insert("latency_reports".into(), reports.into());
        let preset: toml::Value = toml::from_str::<toml::Table>("passes = \"crt\"\n")
            .unwrap()
            .into();
        let bank: toml::Table = std::iter::once(("typo".to_owned(), preset.clone())).collect();
        file["graphics"].as_table_mut().unwrap().insert(
            "shader_presets".into(),
            toml::Table::from_iter([("presets".to_owned(), bank.into())]).into(),
        );
        fs::write(&path, toml::to_string(&file).unwrap()).unwrap();

        // Twice: what was written back is read, and kept, again.
        for _ in 0..2 {
            let mut cfg = Config::load_from(&path).unwrap();
            assert_eq!(cfg.graphics.palettes.palettes.len(), 1);
            assert_eq!(cfg.graphics.palettes.palettes["good"], good);
            cfg.input.run_ahead = 2;
            cfg.save_to(&path).unwrap();
            let saved: toml::Table = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
            assert_eq!(saved["graphics"]["palettes"]["palettes"]["typo"], typo);
            assert_eq!(saved["input"]["latency_reports"]["a game"], wrong);
            assert_eq!(
                saved["graphics"]["shader_presets"]["presets"]["typo"],
                preset
            );
            assert_eq!(saved["input"]["run_ahead"].as_integer(), Some(2));
        }
        let mut cfg = Config::load_from(&path).unwrap();
        cfg.graphics
            .palettes
            .palettes
            .insert("typo".into(), good.clone());
        cfg.save_to(&path).unwrap();
        let cfg = Config::load_from(&path).unwrap();
        assert_eq!(cfg.graphics.palettes.palettes["typo"], good);

        // Replaced and then deleted in one session: neither comes back.
        fs::write(&path, toml::to_string(&file).unwrap()).unwrap();
        let mut cfg = Config::load_from(&path).unwrap();
        assert_eq!(cfg.unread_entries(), 3);
        cfg.save_palette("typo".into(), good);
        cfg.graphics.palettes.palettes.remove("typo");
        assert_eq!(cfg.unread_entries(), 2, "the preset of that name stays");
        assert!(!cfg.to_text().unwrap().contains("colours"));
    }

    /// "Add CRT presets" does not take the name of a preset that could not be read:
    /// the next save would have dropped it. Saving one under that name does.
    #[test]
    fn builtin_presets_leave_an_unread_name_alone() {
        let bank = crate::shader_pass::ShaderPresetBank::builtins();
        let name = &bank[0].0;
        let text = format!("[graphics.shader_presets.presets.\"{name}\"]\npasses = 7\n");
        let mut cfg = Config::from_text(&text).unwrap();
        assert_eq!(cfg.unread_entries(), 1);
        cfg.input.run_ahead = 3;
        cfg.reset();
        assert_eq!(cfg.input.run_ahead, Config::default().input.run_ahead);
        cfg.add_builtin_presets();
        assert_eq!(cfg.graphics.shader_presets.presets.len(), bank.len() - 1);
        let saved: toml::Table = toml::from_str(&cfg.to_text().unwrap()).unwrap();
        let kept = &saved["graphics"]["shader_presets"]["presets"][name];
        assert_eq!(kept["passes"].as_integer(), Some(7));
        cfg.save_preset(name.clone());
        assert_eq!(cfg.unread_entries(), 0);
        assert_eq!(cfg.graphics.shader_presets.presets.len(), bank.len());
    }

    /// A NaN in the file, in an entry that is kept or in a setting, is no change.
    #[test]
    fn a_nan_does_not_ask_for_a_save() {
        let text = "[input]\naxis_deadzone = nan\n\n[input.latency_reports.x]\nframes = nan\n";
        let mut cfg = Config::from_text(text).unwrap();
        assert_eq!(cfg.unread_entries(), 1);
        let before = cfg.clone();
        assert!(cfg != before && !cfg.differs(&before));
        cfg.input.run_ahead += 1;
        assert!(cfg.differs(&before));
    }

    /// Any one key of `[rewind]` may stand alone, and its budget is what it says.
    #[test]
    fn a_partial_rewind_table_loads() {
        const MIB: usize = 1024 * 1024;
        for (table, budget) in [
            ("", 32 * MIB),
            ("enabled = false", 32 * MIB),
            ("keyframe_period = 30", 32 * MIB),
            ("memory_mib = 64", 64 * MIB),
            ("max_seconds = 1", 60 * 200 * 1024),
        ] {
            let cfg: Config = toml::from_str(&format!("[rewind]\n{table}\n")).expect(table);
            assert_eq!(cfg.rewind.budget_bytes(), budget, "{table}");
        }
        let mut rewind = RewindConfig::default();
        rewind.set_memory_mib(5_000);
        assert_eq!(rewind.memory_mib, Some(256), "held in range as it is set");
    }

    /// v3.8.2 (S4.9) — the new limit: 32 MiB by default, what was chosen after a
    /// trip to disk, held in range when written by hand, and close to it for an
    /// older version, which drops the key it does not know when it saves.
    #[test]
    fn a_rewind_memory_limit_survives_the_disk_and_an_older_version() {
        const MIB: usize = 1024 * 1024;
        assert_eq!(RewindConfig::default().budget_bytes(), 32 * MIB);
        for (mib, older) in [(1, 12), (12, 12), (20, 24), (32, 32), (100, 32), (256, 32)] {
            let mut rewind = RewindConfig::default();
            rewind.set_memory_mib(mib);
            let text = toml::to_string(&rewind).unwrap();
            let back: RewindConfig = toml::from_str(&text).unwrap();
            assert_eq!(back.budget_bytes(), mib as usize * MIB);
            assert_eq!(back.memory_mib(), mib);
            let old: OldRewind = toml::from_str(&text).expect("an older version reads it");
            let after: RewindConfig = toml::from_str(&toml::to_string(&old).unwrap()).unwrap();
            assert_eq!(after.memory_mib(), older, "{mib} after an older version");
        }
        for (by_hand, held) in [(0, 1), (5_000, 256)] {
            let rewind = RewindConfig {
                memory_mib: Some(by_hand),
                ..RewindConfig::default()
            };
            assert_eq!(rewind.budget_bytes(), held * MIB, "{by_hand}");
        }
    }

    #[test]
    fn save_then_load_round_trips_through_disk() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("config.toml");
        let mut cfg = Config::default();
        cfg.input.player1.up = "KeyW".into();
        cfg.audio.sample_rate = 48_000;
        cfg.save_to(&path).unwrap();
        let back = Config::load_from(&path).unwrap();
        assert_eq!(cfg, back);
    }

    #[test]
    fn load_missing_file_returns_io_not_found() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("missing.toml");
        let err = Config::load_from(&path).unwrap_err();
        assert!(matches!(err, ConfigError::Io(_)));
    }

    #[test]
    fn legacy_video_and_keyboard_schema_migrates() {
        // Pre-v1.3.1 schema: [video] vsync + [input.keyboard_p1].
        let legacy = r#"
[video]
vsync = true

[input.keyboard_p1]
up = "KeyI"
down = "KeyK"
left = "KeyJ"
right = "KeyL"
a = "KeyZ"
b = "KeyX"
select = "ShiftRight"
start = "Enter"

[audio]
sample_rate = 48000
"#;
        let (cfg, notes) = Config::migrate_legacy(legacy).expect("legacy schema must be detected");
        // [video] vsync = true -> Fifo.
        assert_eq!(cfg.graphics.present_mode, "Fifo");
        // keyboard_p1 carried into player1.
        assert_eq!(cfg.input.player1.up, "KeyI");
        assert_eq!(cfg.input.player1.left, "KeyJ");
        // sample_rate preserved.
        assert_eq!(cfg.audio.sample_rate, 48_000);
        assert!(notes.iter().any(|n| n.contains("present_mode")));
        assert!(notes.iter().any(|n| n.contains("player1")));
        // The migrated value is valid current-schema TOML.
        let s = toml::to_string_pretty(&cfg).unwrap();
        let back: Config = toml::from_str(&s).unwrap();
        assert_eq!(cfg, back);
    }

    #[test]
    fn legacy_keycode_values_are_canonicalized_and_resolve() {
        use crate::input::parse_keycode;
        // Pre-v1.3.1 schema with the LEGACY default layout: the keycode
        // VALUES are old winit-0.29 `VirtualKeyCode` Debug names. This is
        // the shape the user's broken config has.
        let legacy = r#"
[input.keyboard_p1]
up = "Up"
down = "Down"
left = "Left"
right = "Right"
a = "Z"
b = "X"
select = "RShift"
start = "Return"

[input.keyboard_p2]
up = "W"
down = "S"
left = "A"
right = "D"
a = "Q"
b = "E"
select = "L"
start = "P"
"#;
        let (cfg, _) = Config::migrate_legacy(legacy).expect("legacy schema must be detected");
        // Canonicalized to current winit-0.30 names...
        assert_eq!(cfg.input.player1.up, "ArrowUp");
        assert_eq!(cfg.input.player1.a, "KeyZ");
        assert_eq!(cfg.input.player1.start, "Enter");
        assert_eq!(cfg.input.player1.select, "ShiftRight");
        assert_eq!(cfg.input.player2.up, "KeyW");
        assert_eq!(cfg.input.player2.start, "KeyP");
        // ...and EVERY migrated keycode value resolves via parse_keycode.
        for v in [
            &cfg.input.player1.up,
            &cfg.input.player1.down,
            &cfg.input.player1.left,
            &cfg.input.player1.right,
            &cfg.input.player1.a,
            &cfg.input.player1.b,
            &cfg.input.player1.select,
            &cfg.input.player1.start,
            &cfg.input.player2.up,
            &cfg.input.player2.down,
            &cfg.input.player2.left,
            &cfg.input.player2.right,
            &cfg.input.player2.a,
            &cfg.input.player2.b,
            &cfg.input.player2.select,
            &cfg.input.player2.start,
        ] {
            assert!(
                parse_keycode(v).is_some(),
                "migrated keycode {v:?} must resolve"
            );
        }
    }

    #[test]
    fn legacy_vsync_false_maps_to_mailbox() {
        let (cfg, _) = Config::migrate_legacy("[video]\nvsync = false\n").unwrap();
        assert_eq!(cfg.graphics.present_mode, "Mailbox");
    }

    #[test]
    fn current_schema_is_not_treated_as_legacy() {
        // A current-schema file (even a fully-populated one) must NOT trigger
        // migration.
        let current = toml::to_string_pretty(&Config::default()).unwrap();
        assert!(Config::migrate_legacy(&current).is_none());
        // Empty file is current-schema (all defaults), not legacy.
        assert!(Config::migrate_legacy("").is_none());
    }

    #[test]
    fn invalid_toml_is_not_migrated() {
        // Syntactically-broken TOML cannot be migrated (the caller's strict
        // parse reports the error and falls back to defaults).
        assert!(Config::migrate_legacy("this is = = not toml").is_none());
    }

    #[test]
    fn config_without_gamepad_sections_yields_default_xbox_layout() {
        use crate::input::GamepadMap;
        use gilrs::Button;
        use rustynes_core::Buttons;
        // v1.6.0 back-compat: a pre-v1.6.0 current-schema config has no
        // `[input.gamepad1]` / `[input.gamepad2]` tables. The `#[serde(default)]`
        // attributes must supply the legacy Xbox layout so behaviour is
        // byte-identical for users who never open the rebind UI.
        let toml_str = r#"
[input.player1]
up = "ArrowUp"
down = "ArrowDown"
left = "ArrowLeft"
right = "ArrowRight"
a = "KeyZ"
b = "KeyX"
select = "ShiftRight"
start = "Enter"

[input.player2]
up = "KeyW"
down = "KeyS"
left = "KeyA"
right = "KeyD"
a = "KeyQ"
b = "KeyE"
select = "KeyL"
start = "KeyP"

[input.system]
quit = "Escape"
save_state = "F1"
load_state = "F4"
rewind = "F5"
reset = "F2"
power_cycle = "F3"
debug_overlay = "Backquote"
"#;
        let cfg: Config = toml::from_str(toml_str).unwrap();
        // The gamepad sections defaulted to the Xbox layout...
        assert_eq!(cfg.input.gamepad1, GamepadBindings::default_xbox());
        assert_eq!(cfg.input.gamepad2, GamepadBindings::default_xbox());
        // ...and the resolved per-player map matches the pre-v1.6.0
        // hardcoded `gamepad_button_to_nes` behaviour exactly.
        let map = GamepadMap::from_config(&cfg.input.gamepad1);
        assert_eq!(map.lookup(Button::South), Some(Buttons::A));
        assert_eq!(map.lookup(Button::West), Some(Buttons::B));
        assert_eq!(map.lookup(Button::Start), Some(Buttons::START));
        assert_eq!(map.lookup(Button::Select), Some(Buttons::SELECT));
        assert_eq!(map.lookup(Button::DPadUp), Some(Buttons::UP));
        assert_eq!(map.lookup(Button::DPadDown), Some(Buttons::DOWN));
        assert_eq!(map.lookup(Button::DPadLeft), Some(Buttons::LEFT));
        assert_eq!(map.lookup(Button::DPadRight), Some(Buttons::RIGHT));
        // Unmapped buttons stay unmapped (North/East/triggers).
        assert_eq!(map.lookup(Button::North), None);
    }

    #[test]
    fn config_without_four_score_sections_loads_unchanged() {
        // v1.7.0 back-compat: a pre-v1.7.0 config has no `[input.player3]`
        // / `[input.player4]` / `[input.gamepad3]` / `[input.gamepad4]`
        // tables and no `four_score` flag. The `#[serde(default)]`
        // attributes must supply the default P3/P4 layouts + Four Score
        // off, so behaviour is byte-identical for existing users.
        let toml_str = r#"
[input.player1]
up = "ArrowUp"
down = "ArrowDown"
left = "ArrowLeft"
right = "ArrowRight"
a = "KeyZ"
b = "KeyX"
select = "ShiftRight"
start = "Enter"

[input.player2]
up = "KeyW"
down = "KeyS"
left = "KeyA"
right = "KeyD"
a = "KeyQ"
b = "KeyE"
select = "KeyL"
start = "KeyP"

[input.gamepad1]
up = "DPadUp"
down = "DPadDown"
left = "DPadLeft"
right = "DPadRight"
a = "South"
b = "West"
select = "Select"
start = "Start"
axis_deadzone = 0.5

[input.gamepad2]
up = "DPadUp"
down = "DPadDown"
left = "DPadLeft"
right = "DPadRight"
a = "South"
b = "West"
select = "Select"
start = "Start"
axis_deadzone = 0.5

[input.system]
quit = "Escape"
save_state = "F1"
load_state = "F4"
rewind = "F5"
reset = "F2"
power_cycle = "F3"
debug_overlay = "Backquote"
"#;
        let cfg: Config = toml::from_str(toml_str).unwrap();
        // Four Score off by default — adapter stays dormant.
        assert!(!cfg.input.four_score);
        // P3/P4 keyboard + gamepad maps defaulted in.
        assert_eq!(cfg.input.player3, PadBindings::default_player3());
        assert_eq!(cfg.input.player4, PadBindings::default_player4());
        assert_eq!(cfg.input.gamepad3, GamepadBindings::default_xbox());
        assert_eq!(cfg.input.gamepad4, GamepadBindings::default_xbox());
        // The pre-existing P1/P2 sections are untouched. The file saved P2
        // Select as `L`, the default until v2.7.3 moved it to `R` (DESK-02);
        // a saved binding is the user's and is kept as written.
        assert_eq!(cfg.input.player1, PadBindings::default_player1());
        assert_eq!(cfg.input.player2.select, "KeyL");
        // Apart from that saved key, the legacy file is today's default.
        assert_eq!(cfg, legacy_default());
    }

    #[test]
    fn fds_config_defaults_to_no_bios_and_round_trips() {
        // v2.2.0: a fresh config has no FDS BIOS path, and the disk-swap
        // system key defaults to F9. Both must round-trip through TOML.
        let cfg = Config::default();
        assert_eq!(cfg.fds.bios_path, None);
        assert_eq!(cfg.input.system.disk_swap, "F9");
        let s = toml::to_string_pretty(&cfg).unwrap();
        let back: Config = toml::from_str(&s).unwrap();
        assert_eq!(cfg, back);
    }

    #[test]
    fn emulation_fast_dotloop_defaults_on_for_pre_v2_2_3_configs() {
        // The subtle case this guards: `fast_dotloop` is the one `[emulation]`
        // field whose default is `true`, so a plain `#[serde(default)]` (bool ->
        // false) would silently opt every existing user OUT of the fast path on
        // upgrade — a ~11% slowdown, invisible because both paths render
        // identically. Cover all three shapes an on-disk config can take.

        // 1. A pre-v2.2.3 `[emulation]` section that predates the key.
        let older: EmulationConfig = toml::from_str("oam_decay = true\n").unwrap();
        assert!(older.fast_dotloop, "missing key must default ON");
        assert!(older.oam_decay, "sibling keys still parse");

        // 2. No `[emulation]` section at all (pre-v2.1.4).
        let absent: EmulationConfig = toml::from_str("").unwrap();
        assert!(absent.fast_dotloop, "empty section must default ON");

        // 3. An explicit opt-out must survive a round trip — the escape hatch
        //    is worthless if it silently reverts.
        let off = EmulationConfig {
            fast_dotloop: false,
            ..EmulationConfig::default()
        };
        let back: EmulationConfig = toml::from_str(&toml::to_string_pretty(&off).unwrap()).unwrap();
        assert!(!back.fast_dotloop, "explicit opt-out must round-trip");

        // 4. `Default` must agree with serde, and with the core's own default.
        assert!(EmulationConfig::default().fast_dotloop);
        // The accuracy knobs stay off — promotion must not have disturbed them.
        let d = EmulationConfig::default();
        assert!(!d.oam_decay);
        assert!(!d.ppu_oamaddr_corruption);
        assert!(!d.blargg_power_up_palette);
        assert!(!d.randomize_power_on_ram);
        assert_eq!(d.power_on_ram_seed, 0);
        assert!(!d.famicom_console);
    }

    #[test]
    fn emulation_famicom_console_defaults_off_and_round_trips() {
        // v2.9.8 — a config written before the key existed loads as the NES
        // model (byte-identical), and an explicit opt-in survives a save.
        let older: EmulationConfig = toml::from_str("oam_decay = false\n").unwrap();
        assert!(!older.famicom_console, "missing key must default OFF");
        let on = EmulationConfig {
            famicom_console: true,
            ..EmulationConfig::default()
        };
        let text = toml::to_string_pretty(&on).unwrap();
        assert!(text.contains("famicom_console = true"), "{text}");
        let back: EmulationConfig = toml::from_str(&text).unwrap();
        assert!(back.famicom_console, "opt-in must round-trip");
    }

    #[test]
    fn config_without_fds_section_loads_unchanged() {
        // v2.2.0 back-compat: a pre-v2.2.0 config has no `[fds]` section and
        // no `disk_swap` system key. The `#[serde(default)]` attributes must
        // supply both so an older on-disk config keeps loading byte-identically.
        let toml_str = r#"
[input.player1]
up = "ArrowUp"
down = "ArrowDown"
left = "ArrowLeft"
right = "ArrowRight"
a = "KeyZ"
b = "KeyX"
select = "ShiftRight"
start = "Enter"

[input.player2]
up = "KeyW"
down = "KeyS"
left = "KeyA"
right = "KeyD"
a = "KeyQ"
b = "KeyE"
select = "KeyL"
start = "KeyP"

[input.system]
quit = "Escape"
save_state = "F1"
load_state = "F4"
rewind = "F5"
reset = "F2"
power_cycle = "F3"
debug_overlay = "Backquote"
"#;
        let cfg: Config = toml::from_str(toml_str).unwrap();
        // No `[fds]` section -> default (no BIOS path).
        assert_eq!(cfg.fds, FdsConfig::default());
        assert!(cfg.fds.bios_path.is_none());
        // No `disk_swap` key -> the F9 default.
        assert_eq!(cfg.input.system.disk_swap, "F9");
        // The rest of the (pre-v2.2.0) config is behaviourally unchanged, apart
        // from the P2 Select key the file saved (see `legacy_default`).
        assert_eq!(cfg, legacy_default());
    }

    /// v3.5.0 (`FE-03`) — a `[recording]` table written before the A/V sync
    /// offset existed loads with no offset, and a set offset survives a save.
    #[test]
    fn a_recording_table_without_a_sync_offset_loads_with_none() {
        let cfg: Config = toml::from_str(
            "[recording]\nvideo_codec = \"vp9\"\ncrf = 30\npreset = \"slow\"\naudio_bitrate_k = 256\n",
        )
        .unwrap();
        assert_eq!(cfg.recording.audio_offset_ms, 0);
        assert_eq!(cfg.recording.video_codec, "vp9");

        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("config.toml");
        let mut cfg = Config::default();
        cfg.recording.audio_offset_ms = -85;
        cfg.save_to(&path).unwrap();
        assert_eq!(
            Config::load_from(&path).unwrap().recording.audio_offset_ms,
            -85
        );
    }

    /// v3.5.0 (`FE-07`) — `[input.device_keys]`: absent loads the old fixed
    /// layout; a partial table fills the rest from the defaults; a rebind is
    /// written and read back; the default table is not written at all.
    #[test]
    fn device_keys_load_partially_and_round_trip() {
        let cfg: Config = toml::from_str("").unwrap();
        assert!(cfg.input.device_keys.is_default());
        assert_eq!(cfg.input.device_keys.power_pad.len(), 12);
        assert_eq!(cfg.input.device_keys.family_keyboard.len(), 72);
        assert_eq!(cfg.input.device_keys.microphone, "KeyN");

        let mut cfg = Config::default();
        cfg.input.device_keys.microphone = "KeyV".into();
        let text = toml::to_string_pretty(&cfg).unwrap();
        assert!(text.contains("[input.device_keys]"), "{text}");
        let back: DeviceKeyBindings = toml::from_str("microphone = \"KeyV\"\n").unwrap();
        assert_eq!(back.microphone, "KeyV");
        assert_eq!(back.power_pad, DeviceKeyBindings::default_power_pad());
        assert_eq!(
            back.family_keyboard,
            DeviceKeyBindings::default_family_keyboard()
        );

        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("config.toml");
        cfg.input.device_keys.family_keyboard[70] = "Numpad5".into();
        cfg.save_to(&path).unwrap();
        let loaded = Config::load_from(&path).unwrap();
        assert_eq!(loaded.input.device_keys, cfg.input.device_keys);
        // Every default name parses back to a key.
        let d = DeviceKeyBindings::default();
        for name in d
            .power_pad
            .iter()
            .chain(&d.family_keyboard)
            .chain([&d.microphone])
        {
            assert!(
                name.is_empty() || crate::input::parse_keycode(name).is_some(),
                "{name}"
            );
        }
    }

    #[test]
    fn fds_bios_path_persists_through_disk() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("config.toml");
        let mut cfg = Config::default();
        cfg.fds.bios_path = Some(PathBuf::from("/home/user/disksys.rom"));
        cfg.save_to(&path).unwrap();
        let back = Config::load_from(&path).unwrap();
        assert_eq!(
            back.fds.bios_path,
            Some(PathBuf::from("/home/user/disksys.rom"))
        );
    }

    #[test]
    fn gamepad_default_deadzone_is_half() {
        let cfg = Config::default();
        assert!((cfg.input.gamepad1.axis_deadzone - 0.5).abs() < f32::EPSILON);
        // An older-schema gamepad table lacking `axis_deadzone` fills it
        // in via the field-level `#[serde(default)]`.
        let pad: GamepadBindings = toml::from_str(
            r#"
up = "DPadUp"
down = "DPadDown"
left = "DPadLeft"
right = "DPadRight"
a = "South"
b = "West"
select = "Select"
start = "Start"
"#,
        )
        .unwrap();
        assert!((pad.axis_deadzone - 0.5).abs() < f32::EPSILON);
    }

    // v1.5.0 "Lens" Workstream E (accessibility) — UI zoom + extended themes.

    #[test]
    fn ui_zoom_factor_defaults_to_one_and_round_trips() {
        let cfg = Config::default();
        assert!((cfg.ui.zoom_factor - 1.0).abs() < f32::EPSILON);
        // A config that predates the field (no `zoom_factor` key) fills it via
        // the field-level `#[serde(default)]`, staying byte-identical at 1.0.
        let ui: UiConfig = toml::from_str("theme = \"dark\"\n").unwrap();
        assert!((ui.zoom_factor - 1.0).abs() < f32::EPSILON);
        // Round-trips a non-default value.
        let mut cfg2 = Config::default();
        cfg2.ui.zoom_factor = 1.5;
        let back: Config = toml::from_str(&toml::to_string_pretty(&cfg2).unwrap()).unwrap();
        assert!((back.ui.zoom_factor - 1.5).abs() < f32::EPSILON);
    }

    #[test]
    fn ui_zoom_factor_clamps_to_supported_range() {
        let with_zoom = |z: f32| UiConfig {
            zoom_factor: z,
            ..UiConfig::default()
        };
        assert!((with_zoom(99.0).clamped_zoom_factor() - UiConfig::ZOOM_MAX).abs() < f32::EPSILON);
        assert!((with_zoom(0.01).clamped_zoom_factor() - UiConfig::ZOOM_MIN).abs() < f32::EPSILON);
        assert!((with_zoom(1.25).clamped_zoom_factor() - 1.25).abs() < f32::EPSILON);
    }

    #[test]
    fn ui_zoom_factor_non_finite_falls_back_to_default() {
        // A hand-edited config can put a non-finite value in `zoom_factor`;
        // `NaN`/`Infinity` would propagate into egui layout and panic, so they
        // must fall back to the 1.0 default rather than being clamped.
        let with_zoom = |z: f32| UiConfig {
            zoom_factor: z,
            ..UiConfig::default()
        };
        assert!((with_zoom(f32::NAN).clamped_zoom_factor() - 1.0).abs() < f32::EPSILON);
        assert!((with_zoom(f32::INFINITY).clamped_zoom_factor() - 1.0).abs() < f32::EPSILON);
        assert!((with_zoom(f32::NEG_INFINITY).clamped_zoom_factor() - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn extended_themes_serialize_with_stable_keys() {
        // The two original-trip keys are unchanged, and the new accessibility
        // variants use stable, hand-chosen keys (one hyphenated). Guarding the
        // wire format means an old config never silently maps to a new variant.
        for (theme, key) in [
            (AppTheme::Light, "light"),
            (AppTheme::Dark, "dark"),
            (AppTheme::System, "system"),
            (AppTheme::HighContrast, "high-contrast"),
            (AppTheme::Colorblind, "colorblind"),
        ] {
            let toml = toml::to_string(&UiConfig {
                theme,
                ..UiConfig::default()
            })
            .unwrap();
            assert!(
                toml.contains(&format!("theme = \"{key}\"")),
                "theme {theme:?} should serialize as {key:?}; got:\n{toml}"
            );
            let back: UiConfig = toml::from_str(&toml).unwrap();
            assert_eq!(back.theme, theme);
        }
        // `AppTheme::all()` covers every variant exactly once.
        assert_eq!(AppTheme::all().len(), 5);
    }

    /// v3.8.3 (`T-FRONTEND-REVIEW-834`) — a preset picked by hand is the player's, also
    /// when it is what the game has in use.
    #[test]
    fn a_picked_stack_that_is_the_games_own_is_the_players() {
        let mut stacks = crate::shader_pass::ShaderPresetBank::builtins().into_iter();
        let (_, stack) = stacks.next().expect("a preset");
        for picks in [false, true] {
            let mut cfg = Config::default();
            let own = cfg.graphics.shader_stack.clone();
            assert!(own != stack && cfg.set_game_stack(Some(stack.clone())));
            if picks {
                cfg.pick_stack(stack.clone());
            }
            let wanted = if picks { &stack } else { &own };
            let saved = Config::from_text(&cfg.to_text().unwrap()).unwrap();
            assert!(saved.graphics.shader_stack == *wanted, "saved: {picks}");
            cfg.set_game_stack(None);
            assert!(cfg.graphics.shader_stack == *wanted, "after it: {picks}");
        }
    }

    /// v3.8.3 — a value of the wrong kind costs that setting alone, and a copy of the
    /// file is kept, for the next save writes it without the value.
    #[test]
    fn a_value_that_does_not_fit_costs_only_itself() {
        let tmp = tempfile::TempDir::new().unwrap();
        let path = tmp.path().join("config.toml");
        let mut mine = Config::default();
        mine.audio.latency_ms = 77;
        mine.input.player1.a = "KeyQ".into();
        mine.netplay.last_join_address = "1.2.3.4:7000".into();
        let mut file = toml::Table::try_from(&mine).unwrap();
        let set = |file: &mut toml::Table, table: &str, key: &str, value: toml::Value| {
            file[table]
                .as_table_mut()
                .unwrap()
                .insert(key.into(), value);
        };
        set(&mut file, "netplay", "host_port", "seven".into());
        set(&mut file, "input", "turbo_period", (-3).into());
        file["input"]["player1"]["b"] = 5.into();
        file.insert("ui".into(), "none".into());
        let text = toml::to_string(&file).unwrap();
        fs::write(&path, &text).unwrap();
        let cfg = Config::load_or_default_at(&path);
        assert_eq!(cfg.audio.latency_ms, 77);
        assert_eq!(cfg.input.player1.a, "KeyQ");
        assert_eq!(cfg.netplay.last_join_address, "1.2.3.4:7000");
        let default = Config::default();
        assert_eq!(cfg.input.player1.b, default.input.player1.b);
        assert_eq!(cfg.input.turbo_period, default.input.turbo_period);
        assert_eq!(cfg.netplay.host_port, default.netplay.host_port);
        let bad = Config::without_what_does_not_fit(&text).unwrap().1;
        assert_eq!(
            bad,
            [
                "input.player1.b",
                "input.turbo_period",
                "netplay.host_port",
                "ui"
            ]
        );
        let copy = fs::read(tmp.path().join("config.toml.corrupt.bak")).unwrap();
        assert_eq!(copy, text.as_bytes());
        // In any table, also one that a default file does not have, and beside values that
        // are good.
        let mut whole = toml::Table::try_from(Config::default()).unwrap();
        let keys = toml::Table::try_from(DeviceKeyBindings::default()).unwrap();
        let input = whole["input"].as_table_mut().unwrap();
        input.insert("device_keys".into(), keys.into());
        assert!(!text.contains("device_keys"), "not in a default file");
        let tables = [
            "input",
            "input.device_keys",
            "input.player1",
            "graphics",
            "audio",
            "ui",
        ];
        for at in tables {
            let mut file = whole.clone();
            let mut table = &mut file;
            for step in at.split('.') {
                table = table[step].as_table_mut().unwrap();
            }
            let key = table.iter().find(|(_, v)| !v.is_table()).unwrap().0.clone();
            table.insert(key.clone(), toml::Value::Table(toml::Table::new()));
            let text = toml::to_string(&file).unwrap();
            let bad = Config::without_what_does_not_fit(&text).unwrap().1;
            assert_eq!(bad, [format!("{at}.{key}")]);
        }
        // What every load looks at is looked at here too.
        let old =
            "[netplay]\nedge_match = \"0123456789abcdef0123456789abcdef\"\nhost_port = \"x\"\n";
        fs::write(&path, old).unwrap();
        assert_eq!(Config::load_or_default_at(&path).netplay.edge_match, "");
        // A file that loads has nothing left out, and one without a culprit is not said to.
        assert!(Config::without_what_does_not_fit("[ui]\n").is_none());
        // What is no TOML at all has nothing to keep.
        assert!(Config::without_what_does_not_fit("[ui\n").is_none());
    }

    /// What the log says of a damaged file has nothing of the file in it but the names of
    /// settings: the line with the fault may be the one with the login.
    #[test]
    fn the_log_quotes_no_value_of_a_damaged_file() {
        for (text, says) in [
            ("[retroachievements]\ntoken = s3cret\n", "line 2"),
            ("[retroachievements]\ntoken = \"s3cret\n", "line 2"),
            (
                "[retroachievements]\ntoken = [\"s3cret\"]\n",
                "retroachievements.token",
            ),
            (
                "[retroachievements]\nenabled = \"s3cret\"\n",
                "retroachievements.enabled",
            ),
        ] {
            let e = Config::from_text(text).expect_err(text);
            let bad = Config::without_what_does_not_fit(text).map_or_else(Vec::new, |(_, b)| b);
            let said = why_unread(text, &e, &bad);
            assert!(!said.contains("s3cret"), "{said}");
            assert!(said.contains(says), "{text}: {said}");
        }
        // Nor of an entry of the player's own that does not load.
        let entry = toml::Value::String("s3cret".into()).try_into::<CustomPalette>();
        assert!(entry.unwrap_err().message().contains("s3cret"), "it quotes");
        let said = entry_unread(&["graphics", "palettes", "palettes"]);
        assert!(said.contains("[graphics.palettes.palettes]"), "{said}");
    }

    /// A name is one of the file's too, and can be anything: a login pasted at the wrong
    /// place, or a game's. Only settings are called by theirs (review on #861).
    #[test]
    fn the_log_names_no_key_that_is_no_setting() {
        for (text, says) in [
            (
                "[retroachievements.token]\n\"s3cret\" = 1\n",
                "retroachievements.token",
            ),
            (
                "[graphics.hd_packs]\n\"s3cret.nes\" = 1\n",
                "graphics.hd_packs",
            ),
            (
                "[graphics.hd_packs]\n\"audio.s3cret\" = 1\n",
                "graphics.hd_packs",
            ),
        ] {
            let e = Config::from_text(text).expect_err(text);
            let bad = Config::without_what_does_not_fit(text).map_or_else(Vec::new, |(_, b)| b);
            let said = why_unread(text, &e, &bad);
            assert!(!said.contains("s3cret"), "{said}");
            assert!(said.contains(says), "{text}: {said}");
        }
    }

    /// Every setting is known by its name, also one that a default file does not have.
    #[test]
    fn every_setting_is_known_by_its_name() {
        let known = setting_names();
        let text = include_str!("config.rs");
        let production = text.split("\nmod tests {").next().unwrap();
        let mut seen = 0;
        let mut missing = Vec::new();
        for line in production.lines() {
            let name = line
                .strip_prefix("    pub ")
                .and_then(|l| l.split_once(": "));
            let Some((name, _)) = name.filter(|(name, _)| !name.contains(['(', ' '])) else {
                continue;
            };
            seen += 1;
            if !known.contains(name) {
                missing.push(name);
            }
        }
        assert!(seen > 100, "{seen}");
        assert_eq!(missing, [""; 0]);
    }

    /// The copy holds what the file held, the `RetroAchievements` token included: it is
    /// for the owner only, and one that is there already is narrowed to that.
    #[cfg(unix)]
    #[test]
    fn a_damaged_configs_copy_is_for_the_owner_only() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.toml");
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        fs::write(&path, "token = \"dummy-not-a-token\"\nbad = [").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let _ = Config::load_or_default_at(&path);
        let copy = crate::atomic_write::set_aside_names(&path).next().unwrap();
        assert_eq!(fs::read(&copy).unwrap(), fs::read(&path).unwrap());
        assert_eq!(mode(&copy), 0o600);
        // Of these bytes, then of others.
        for text in ["", "another = ["] {
            fs::set_permissions(&copy, fs::Permissions::from_mode(0o644)).unwrap();
            if !text.is_empty() {
                fs::write(&path, text).unwrap();
            }
            let _ = Config::load_or_default_at(&path);
            assert_eq!(mode(&copy), 0o600, "{text}");
        }
        // And with every save of a good one.
        fs::set_permissions(&copy, fs::Permissions::from_mode(0o644)).unwrap();
        Config::default().save_to(&path).unwrap();
        assert_eq!(mode(&copy), 0o600);
    }

    /// With no name free for a copy, the damaged file is the only one there is.
    #[test]
    fn a_config_without_a_copy_is_not_replaced() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("config.toml");
        fs::write(&path, "mine = [").unwrap();
        for copy in crate::atomic_write::set_aside_names(&path) {
            fs::create_dir(copy).unwrap();
        }
        let mut cfg = Config::load_or_default_at(&path);
        for _ in 0..2 {
            assert!(cfg.save_to(&path).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), "mine = [");
            cfg.reset();
        }
        cfg.save_to(&dir.path().join("exported.toml")).unwrap();
    }

    #[test]
    fn an_unparseable_config_is_preserved_before_defaults_replace_it() {
        // Frontend audit CON-04. A config that fails to parse falls back to
        // defaults, and the next settings save overwrites the file -- so
        // unless the original is copied aside FIRST, a single corrupt byte
        // costs the user every setting they had, with only a stderr line.
        let dir = std::env::temp_dir().join(format!("rustynes-con04-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("config.toml");
        let garbage = "[graphics\nscale = = 3\n";
        std::fs::write(&path, garbage).expect("seed corrupt config");

        let cfg = Config::load_or_default_at(&path);
        assert_eq!(
            toml::to_string_pretty(&cfg).unwrap(),
            toml::to_string_pretty(&Config::default()).unwrap(),
            "an unparseable file still yields defaults"
        );
        let backup = dir.join("config.toml.corrupt.bak");
        assert_eq!(
            std::fs::read_to_string(&backup).ok().as_deref(),
            Some(garbage),
            "the unparseable original is kept byte-for-byte beside it"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_v370_minted_spectate_id_is_cleared_once_and_a_typed_one_kept() {
        // PR #648 review (Cursor, CodeRabbit): v3.7.0 saved its minted id in
        // `edge_match`, which every later build reads as typed and reuses.
        let minted = "0123456789abcdef0123456789abcdef";
        let mut np = NetplayConfig {
            edge_match: minted.to_string(),
            edge_match_v370_checked: false,
            ..NetplayConfig::default()
        };
        assert!(np.retire_v370_minted_match_id(), "a 32-hex id is cleared");
        assert_eq!(np.edge_match, "");
        assert!(np.edge_match_v370_checked);
        // Once only: an id of the same shape typed AFTER the check is kept.
        np.edge_match = minted.to_string();
        assert!(!np.retire_v370_minted_match_id());
        assert_eq!(np.edge_match, minted);
        // Ids of any other shape are the host's, and kept.
        for typed in [
            "game1",
            "0123456789ABCDEF0123456789ABCDEF",
            "0123456789abcdef0123456789abcde",
        ] {
            let mut np = NetplayConfig {
                edge_match: typed.to_string(),
                edge_match_v370_checked: false,
                ..NetplayConfig::default()
            };
            assert!(
                !np.retire_v370_minted_match_id(),
                "{typed:?} is not v3.7.0's shape"
            );
            assert_eq!(np.edge_match, typed);
        }
        // A config this build creates needs no check.
        assert!(NetplayConfig::default().edge_match_v370_checked);
    }

    #[test]
    fn loading_a_v370_config_clears_its_minted_id_and_writes_the_file_once() {
        let dir = std::env::temp_dir().join(format!("rustynes-v370id-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("config.toml");
        // What v3.7.0 wrote: the minted id, and no `edge_match_v370_checked`.
        let mut old = Config::default();
        old.netplay.edge_match = "fedcba9876543210fedcba9876543210".to_string();
        let mut text = toml::to_string_pretty(&old).unwrap();
        text = text.replace("edge_match_v370_checked = true\n", "");
        assert!(!text.contains("edge_match_v370_checked"));
        std::fs::write(&path, &text).expect("seed v3.7.0 config");

        let cfg = Config::load_or_default_at(&path);
        assert_eq!(cfg.netplay.edge_match, "", "the minted id is gone");
        let written = std::fs::read_to_string(&path).unwrap();
        assert!(
            written.contains("edge_match_v370_checked = true"),
            "the check is recorded"
        );
        assert!(
            !written.contains("fedcba9876543210"),
            "and the id is not on disk"
        );
        // A later load finds the marker and leaves the file byte for byte.
        std::fs::write(&path, written.as_bytes()).unwrap();
        let _ = Config::load_or_default_at(&path);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), written);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_config_that_is_not_utf8_is_preserved_too() {
        // Review finding on #548: `read_to_string` rejects invalid UTF-8
        // before the parser ever runs, and that path returned defaults with
        // no backup -- the same data loss CON-04 fixed, one branch earlier.
        let dir = std::env::temp_dir().join(format!("rustynes-con04u-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        let path = dir.join("config.toml");
        let bytes: &[u8] = b"[graphics]\nscale = 3\n# \xFF\xFE not UTF-8\n";
        std::fs::write(&path, bytes).expect("seed non-UTF-8 config");

        let _ = Config::load_or_default_at(&path);
        assert_eq!(
            std::fs::read(dir.join("config.toml.corrupt.bak"))
                .ok()
                .as_deref(),
            Some(bytes),
            "the raw bytes are kept, not a lossy decoding of them"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Today's default config as a pre-v2.7.3 file saved it: identical except
    /// P2 Select, which such a file stores as `KeyL` (DESK-02 moved the default
    /// to `KeyR`). Loading keeps the saved key.
    fn legacy_default() -> Config {
        let mut cfg = Config::default();
        cfg.input.player2.select = "KeyL".into();
        cfg
    }

    /// v2.7.3 (frontend audit DESK-02) — no two default bindings share a key.
    ///
    /// The audit found the Famicom microphone and the menu-bar toggle both on
    /// `M`; enumerating every binding found two more: P3 Select was also `M`
    /// (so M toggled the menu, held the mic, and pressed P3 Select at once), and
    /// P2 Select and P3 Right were both `L`. The bindings are enumerated by
    /// serialising each struct, so a binding added later is checked without
    /// anyone remembering to list it here. Expansion-device keys (Power Pad,
    /// Hyper Shots) are excluded: they are read only while that device is
    /// attached, and replace the pads rather than coexist with them.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn no_two_default_bindings_share_a_key() {
        fn keys_of<T: Serialize>(label: &str, value: &T, out: &mut Vec<(String, String)>) {
            let table = toml::Value::try_from(value).expect("bindings serialise");
            for (field, key) in table.as_table().expect("a table") {
                if let Some(key) = key.as_str() {
                    out.push((key.to_string(), format!("{label}.{field}")));
                }
            }
        }
        let input = InputConfig::default();
        let mut all = Vec::new();
        keys_of("player1", &input.player1, &mut all);
        keys_of("player2", &input.player2, &mut all);
        keys_of("player3", &input.player3, &mut all);
        keys_of("player4", &input.player4, &mut all);
        keys_of("system", &SystemBindings::default(), &mut all);
        all.push((
            format!("{:?}", crate::input::MICROPHONE_KEY),
            "microphone".to_string(),
        ));
        assert!(all.len() > 50, "enumerated {} bindings", all.len());
        let mut seen: std::collections::HashMap<&str, &str> = std::collections::HashMap::new();
        let mut clashes = Vec::new();
        for (key, what) in &all {
            if let Some(prev) = seen.insert(key, what) {
                clashes.push(format!("{key}: {prev} and {what}"));
            }
        }
        assert!(
            clashes.is_empty(),
            "default key clashes:\n  {}",
            clashes.join("\n  ")
        );
    }

    /// CON-05 (v2.7.3): the dead `[retroachievements] host` setting is gone
    /// from saved configs, and a file that still has it loads unchanged.
    #[test]
    fn the_dead_ra_host_setting_is_dropped_but_still_loads() {
        let saved = toml::to_string(&Config::default()).expect("serialise");
        assert!(!saved.contains("host ="), "no dead `host` key is written");
        let old: Config = toml::from_str(
            "[retroachievements]\nenabled = true\nusername = \"u\"\nhost = \"https://example.org\"\n",
        )
        .expect("an old file with `host` still loads");
        assert!(old.retroachievements.enabled);
        assert_eq!(old.retroachievements.username, "u");
    }

    /// A config that differs from `Config::default()` by a marker, so each
    /// save in the backup tests changes the file's content.
    fn marked(i: usize) -> Config {
        let mut c = Config::default();
        c.graphics.pacing_mode = format!("marker-{i}");
        c
    }

    fn pacing_in(path: &Path) -> String {
        let text = std::fs::read_to_string(path).expect("read back");
        toml::from_str::<Config>(&text)
            .expect("a valid config")
            .graphics
            .pacing_mode
    }

    /// v3.7.2 — replacing a config keeps the previous one as
    /// `config.toml.bak`.
    #[test]
    fn a_changed_save_keeps_the_previous_file_as_bak() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        marked(0).save_to(&path).expect("first save");
        assert!(
            !config_backup_paths(&path)[0].exists(),
            "a first save has nothing to back up"
        );
        marked(1).save_to(&path).expect("second save");
        assert_eq!(pacing_in(&path), "marker-1");
        assert_eq!(pacing_in(&config_backup_paths(&path)[0]), "marker-0");
    }

    /// Rotation keeps exactly three earlier versions, newest in `.bak`.
    #[test]
    fn backups_rotate_and_are_capped_at_three() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        for i in 0..6 {
            marked(i).save_to(&path).expect("save");
        }
        let backups = config_backup_paths(&path);
        assert_eq!(backups.len(), CONFIG_BACKUPS);
        assert_eq!(pacing_in(&path), "marker-5");
        assert_eq!(pacing_in(&backups[0]), "marker-4");
        assert_eq!(pacing_in(&backups[1]), "marker-3");
        assert_eq!(pacing_in(&backups[2]), "marker-2");
        assert!(
            !path.with_file_name("config.toml.bak.3").exists(),
            "no fourth backup"
        );
        let files = std::fs::read_dir(dir.path()).expect("list").count();
        assert_eq!(files, 1 + CONFIG_BACKUPS, "the config and three backups");
    }

    /// v3.8.2 — a volume that is no number (`nan` is one in TOML, in a settings file and
    /// in a share link) is silence, and one past the ends counts as the end.
    #[test]
    fn a_volume_that_is_no_number_is_silence() {
        for (volume, gain) in [(f32::NAN, 0.0), (-1.0, 0.0), (0.25, 0.25), (7.0, 1.0)] {
            let mut audio = AudioConfig {
                volume,
                ..AudioConfig::default()
            };
            assert_eq!(audio.effective_gain().to_bits(), f32::to_bits(gain));
            assert_eq!(audio.effective_gain_for(true).to_bits(), f32::to_bits(gain));
            (audio.volume, audio.volume_game) = (1.0, volume);
            assert_eq!(audio.effective_gain_for(true).to_bits(), f32::to_bits(gain));
            (audio.volume_game, audio.master_volume) = (1.0, volume);
            assert_eq!(audio.effective_gain_for(true).to_bits(), f32::to_bits(gain));
        }
    }

    /// v3.8.2 — a settings file from before with the "Menu" volume, which nothing ever
    /// sounded at: it loads, nothing else in it is lost, and it is gone when saved.
    #[test]
    fn a_menu_volume_from_before_costs_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let old = "[audio]\nvolume = 0.5\nmaster_volume = 0.25\nvolume_menu = 0.75\n\
                   volume_game = 0.125\nmuted = true\n\n[race]\nclock = false\n";
        std::fs::write(&path, old).unwrap();
        let config = Config::load_from(&path).expect("loads");
        let audio = &config.audio;
        assert_eq!(
            [audio.volume, audio.master_volume, audio.volume_game].map(f32::to_bits),
            [0.5, 0.25, 0.125].map(f32::to_bits)
        );
        assert!(audio.muted && !config.race.clock);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "no .bak");
        let again = toml::to_string(&config).unwrap();
        assert!(again.contains("volume_game") && !again.contains("volume_menu"));

        // A whole file, every setting in it other than the default as far as a few of each
        // section go: the key makes no difference to any of them.
        let mut changed = Config::default();
        changed.audio.volume_game = 0.5;
        changed.graphics.hide_overscan = !changed.graphics.hide_overscan;
        changed.input.system.save_state = "F9".into();
        changed.rewind.enabled = !changed.rewind.enabled;
        changed.race.whole_screen = !changed.race.whole_screen;
        let whole = toml::to_string(&changed).unwrap();
        let with = whole.replacen("volume_game = ", "volume_menu = 0.3\nvolume_game = ", 1);
        assert_ne!(whole, with);
        std::fs::write(&path, with).unwrap();
        let read = Config::load_from(&path).expect("loads");
        assert_eq!(toml::to_string(&read).unwrap(), whole);
    }

    /// Saving unchanged settings neither writes nor creates a backup, so an
    /// ordinary session does not churn the backups out.
    #[test]
    fn an_identical_save_makes_no_backup() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        marked(0).save_to(&path).expect("first save");
        let before = std::fs::metadata(&path)
            .expect("stat")
            .modified()
            .expect("mtime");
        marked(0).save_to(&path).expect("same again");
        marked(0).save_to(&path).expect("and again");
        assert!(!config_backup_paths(&path)[0].exists(), "no backup");
        let after = std::fs::metadata(&path)
            .expect("stat")
            .modified()
            .expect("mtime");
        assert_eq!(before, after, "the file was not rewritten");
    }

    /// A save that cannot keep a backup fails BEFORE replacing anything: the
    /// live config is left exactly as it was. The failure is injected by
    /// putting a non-empty directory where `.bak.2` must go, so shifting
    /// `.bak.1` there fails on every platform and whoever runs the test (a
    /// read-only directory would not stop root).
    #[test]
    fn a_failed_save_leaves_the_old_config_intact() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        marked(0).save_to(&path).expect("first save");
        let original = std::fs::read(&path).expect("read");
        let backups = config_backup_paths(&path);
        std::fs::write(&backups[1], b"an older backup").expect("plant .bak.1");
        std::fs::create_dir(&backups[2]).expect("obstruct .bak.2");
        std::fs::write(backups[2].join("occupant"), b"x").expect("non-empty");
        assert!(marked(1).save_to(&path).is_err(), "the rotation must fail");
        assert_eq!(
            std::fs::read(&path).expect("read"),
            original,
            "the live config is untouched"
        );
        assert_eq!(
            std::fs::read(&backups[1]).expect("read"),
            b"an older backup",
            "and so is the existing backup"
        );
    }

    /// v3.7.2 — a save whose FINAL replace keeps
    /// failing after the backup was taken must not rotate the older backups
    /// away on every retry. Live `A` with backups `B`, `C`, `D`: the first
    /// attempt legitimately keeps `A` (shifting to `A`, `B`, `C`; `D` is the
    /// oldest and drops, as on any change), and the two retries must change
    /// nothing (rotating on every retry would end with `A`, `A`, `A`).
    #[test]
    fn repeated_failed_saves_do_not_rotate_backups_away() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        let backups = config_backup_paths(&path);
        std::fs::write(&path, b"A").expect("live");
        std::fs::write(&backups[0], b"B").expect(".bak");
        std::fs::write(&backups[1], b"C").expect(".bak.1");
        std::fs::write(&backups[2], b"D").expect(".bak.2");
        for attempt in 0..3 {
            let result = save_bytes_keeping_backups(&path, b"X", |_, _| {
                Err(std::io::Error::other("injected: the replace failed"))
            });
            assert!(result.is_err(), "attempt {attempt} must report the failure");
        }
        assert_eq!(std::fs::read(&path).expect("read"), b"A", "live untouched");
        assert_eq!(std::fs::read(&backups[0]).expect("read"), b"A");
        assert_eq!(std::fs::read(&backups[1]).expect("read"), b"B");
        assert_eq!(std::fs::read(&backups[2]).expect("read"), b"C");
        // And a save that finally succeeds rotates exactly once more.
        save_bytes_keeping_backups(&path, b"X", |p, b| std::fs::write(p, b)).expect("ok");
        assert_eq!(std::fs::read(&path).expect("read"), b"X");
        assert_eq!(std::fs::read(&backups[0]).expect("read"), b"A");
        assert_eq!(std::fs::read(&backups[1]).expect("read"), b"B");
    }

    /// v3.7.2 — a failure writing the BACKUP
    /// itself (ENOSPC, a quota) must not move any existing backup. Live `A`,
    /// backups `B`, `C`, `D`, and three saves whose backup staging fails:
    /// every backup, and the live file, are exactly as before, and no staged
    /// file is left behind. (Shifting the backups before writing `.bak` would
    /// let the first failure drop `D` and leave no `.bak`, and each retry
    /// evict another.)
    #[test]
    fn a_failed_backup_write_moves_no_backup() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        let backups = config_backup_paths(&path);
        std::fs::write(&path, b"A").expect("live");
        std::fs::write(&backups[0], b"B").expect(".bak");
        std::fs::write(&backups[1], b"C").expect(".bak.1");
        std::fs::write(&backups[2], b"D").expect(".bak.2");
        for attempt in 0..3 {
            let result = rotate_config_backups_with(
                &path,
                b"A",
                |_, _| Err(std::io::Error::other("injected: no space left on device")),
                |_| Ok(()),
            );
            assert!(result.is_err(), "attempt {attempt} must report the failure");
            assert_eq!(
                std::fs::read(&backups[0]).expect(".bak"),
                b"B",
                "attempt {attempt}"
            );
            assert_eq!(
                std::fs::read(&backups[1]).expect(".bak.1"),
                b"C",
                "attempt {attempt}"
            );
            assert_eq!(
                std::fs::read(&backups[2]).expect(".bak.2"),
                b"D",
                "attempt {attempt}"
            );
        }
        assert_eq!(std::fs::read(&path).expect("live"), b"A");
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .expect("list")
            .map(|e| e.expect("entry").file_name())
            .collect();
        assert_eq!(names.len(), 4, "no staged leftovers: {names:?}");
        // And once staging works, the rotation happens exactly once.
        rotate_config_backups(&path, b"A").expect("rotate");
        assert_eq!(std::fs::read(&backups[0]).expect(".bak"), b"A");
        assert_eq!(std::fs::read(&backups[1]).expect(".bak.1"), b"B");
        assert_eq!(std::fs::read(&backups[2]).expect(".bak.2"), b"C");
    }

    /// v3.7.2 — `config.toml` holds the `RetroAchievements` token at mode
    /// 0600; every backup of it must be exactly 0600 too. A backup created with
    /// `OpenOptions` defaults would land at 0644 under the usual 022 umask,
    /// readable by every local user.
    #[cfg(unix)]
    #[test]
    fn config_backups_keep_the_config_owner_only_mode() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        marked(0).save_to(&path).expect("first save");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).expect("chmod");
        for i in 1..=4 {
            marked(i).save_to(&path).expect("changed save");
        }
        let mode = |p: &Path| std::fs::metadata(p).expect("stat").permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600, "config.toml");
        for backup in config_backup_paths(&path) {
            assert_eq!(mode(&backup), 0o600, "{}", backup.display());
        }
        // A live file someone loosened still gets owner-only backups...
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
        marked(5).save_to(&path).expect("changed save");
        assert_eq!(
            mode(&config_backup_paths(&path)[0]),
            0o600,
            "never wider than 0600"
        );
        // ...and a read-only one still gets writable (0600) backups, exactly.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o400)).expect("chmod");
        marked(6).save_to(&path).expect("changed save");
        assert_eq!(
            mode(&config_backup_paths(&path)[0]),
            0o600,
            "not read-only 0400"
        );
    }

    /// v3.7.2 — a save that finds its bytes already in place still runs the
    /// durability barrier (fsync of the file and its directory), with no
    /// rewrite and no backup, and reports the barrier's failure. An earlier
    /// save may have installed these bytes and then failed its directory
    /// fsync; a retry must not report durability it never established.
    #[test]
    fn an_identical_save_still_runs_the_durability_barrier() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        std::fs::write(&path, b"same").expect("live");
        let calls = std::cell::Cell::new(0);
        save_bytes_keeping_backups_with(
            &path,
            b"same",
            |_, _| panic!("no rewrite for identical bytes"),
            |p| {
                calls.set(calls.get() + 1);
                assert_eq!(p, path.as_path());
                Ok(())
            },
        )
        .expect("ok");
        assert_eq!(calls.get(), 1, "the barrier ran once");
        assert!(
            !config_backup_paths(&path)[0].exists(),
            "and nothing rotated"
        );
        let failed = save_bytes_keeping_backups_with(
            &path,
            b"same",
            |_, _| panic!("no rewrite for identical bytes"),
            |_| Err(std::io::Error::other("injected: directory fsync failed")),
        );
        assert!(failed.is_err(), "a failed barrier is reported, not Ok");
        // And the real barrier works on a real file.
        resync_unchanged(&path).expect("real fsync");
    }

    /// v3.7.2 — the backups' own directory is synced after `.bak` is installed.
    /// With `config.toml` a symlink into another directory the backups sit
    /// beside the LINK, while `write_atomic` syncs the TARGET's directory, so
    /// without this step a new `.bak` could vanish in a power loss.
    #[cfg(unix)]
    #[test]
    fn the_backup_directory_is_synced_beside_a_symlinked_config() {
        let link_dir = tempfile::tempdir().expect("link dir");
        let target_dir = tempfile::tempdir().expect("target dir");
        let target = target_dir.path().join("real.toml");
        std::fs::write(&target, b"A").expect("target");
        let link = link_dir.path().join("config.toml");
        std::os::unix::fs::symlink(&target, &link).expect("symlink");
        let synced = std::cell::RefCell::new(Vec::new());
        rotate_config_backups_with(&link, b"A", stage_backup, |p| {
            synced.borrow_mut().push(p.to_path_buf());
            Ok(())
        })
        .expect("rotate");
        let backup = config_backup_paths(&link).swap_remove(0);
        assert_eq!(std::fs::read(&backup).expect(".bak"), b"A");
        assert_eq!(backup.parent(), Some(link_dir.path()), "beside the link");
        assert_eq!(*synced.borrow(), vec![backup], "the link's directory");
        // A full save through the link works with the real sync.
        marked(1).save_to(&link).expect("save through the link");
        assert!(link.is_symlink(), "the link stays a link");
    }

    /// #719 review: the bounded read (at most `previous.len() + 1` bytes)
    /// still tells a `.bak` that merely STARTS with the config from one that
    /// holds it, whether it is one byte or many longer, and still matches
    /// an exact copy.
    #[test]
    fn a_backup_that_only_starts_with_the_config_does_not_hold_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bak = dir.path().join("config.toml.bak");
        for extra in [&b"x"[..], &b"xyz"[..], &[0u8; 4096][..]] {
            let mut body = b"A = 1\n".to_vec();
            body.extend_from_slice(extra);
            std::fs::write(&bak, &body).expect("write");
            assert!(
                !newest_backup_already_holds(&bak, b"A = 1\n"),
                "{} extra",
                extra.len()
            );
        }
        std::fs::write(&bak, b"A = 1\n").expect("write");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&bak, std::fs::Permissions::from_mode(0o600)).expect("chmod");
        }
        assert!(
            newest_backup_already_holds(&bak, b"A = 1\n"),
            "an exact copy holds it"
        );
    }

    /// A live file `A` whose matching `.bak` sits at `mode`, beside a `.bak.1`
    /// holding `B`, so a test can see that the no-churn shortcut rotated
    /// nothing.
    #[cfg(unix)]
    fn matching_backup_at(mode: u32) -> (tempfile::TempDir, PathBuf, Vec<PathBuf>) {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        let backups = config_backup_paths(&path);
        std::fs::write(&path, b"A").expect("live");
        std::fs::write(&backups[0], b"A").expect(".bak");
        std::fs::set_permissions(&backups[0], std::fs::Permissions::from_mode(mode))
            .expect("chmod");
        std::fs::write(&backups[1], b"B").expect(".bak.1");
        (dir, path, backups)
    }

    /// The full mode of `p` including setuid, setgid and sticky (`0o7777`),
    /// not following a symlink.
    #[cfg(unix)]
    fn full_mode(p: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::symlink_metadata(p)
            .expect("lstat")
            .permissions()
            .mode()
            & 0o7777
    }

    #[cfg(unix)]
    fn write_at(p: &Path, bytes: &[u8], mode: u32) {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::write(p, bytes).expect("write");
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).expect("chmod");
    }

    /// v3.7.3 — a rotation narrows every backup it MOVES to
    /// [`CONFIG_BACKUP_MODE`]. A `.bak` left at 0644 by an older build or a
    /// manual restore used to keep its mode as it aged into `.bak.1` and
    /// `.bak.2`, so the `RetroAchievements` token it holds stayed readable by
    /// other users for two more saves.
    #[cfg(unix)]
    #[test]
    fn a_rotation_tightens_the_backups_it_moves() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        let backups = config_backup_paths(&path);
        write_at(&backups[0], b"old", 0o644);
        write_at(&backups[1], b"older", 0o644);
        rotate_config_backups_with(&path, b"new", stage_backup, |_| Ok(())).expect("rotate");
        assert_eq!(std::fs::read(&backups[0]).expect(".bak"), b"new");
        assert_eq!(std::fs::read(&backups[1]).expect(".bak.1"), b"old");
        assert_eq!(std::fs::read(&backups[2]).expect(".bak.2"), b"older");
        for backup in &backups {
            assert_eq!(
                full_mode(backup),
                CONFIG_BACKUP_MODE,
                "{}",
                backup.display()
            );
        }
    }

    /// v3.7.3 — a `.bak.2` at 0644 behind a MISSING `.bak.1` is never renamed
    /// (the `.bak.1` -> `.bak.2` rename finds nothing to move), so only
    /// narrowing every slot, moved or not, reaches it.
    #[cfg(unix)]
    #[test]
    fn a_backup_behind_a_missing_slot_is_tightened() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        let backups = config_backup_paths(&path);
        write_at(&backups[2], b"oldest", 0o644);
        rotate_config_backups_with(&path, b"new", stage_backup, |_| Ok(())).expect("rotate");
        assert!(!backups[1].exists(), ".bak.1 still missing");
        assert_eq!(std::fs::read(&backups[2]).expect(".bak.2"), b"oldest");
        assert_eq!(full_mode(&backups[2]), CONFIG_BACKUP_MODE, ".bak.2");
    }

    /// v3.7.3 — the no-churn shortcut (an unchanged save, so nothing rotates)
    /// still narrows the older slots: before, a `.bak.1` at 0644 kept its mode
    /// for as long as the saves did not change the file.
    #[cfg(unix)]
    #[test]
    fn the_no_churn_shortcut_tightens_the_older_backups() {
        let (_dir, path, backups) = matching_backup_at(0o600);
        write_at(&backups[1], b"B", 0o644);
        write_at(&backups[2], b"C", 0o640);
        rotate_config_backups_with(&path, b"A", stage_backup, |_| Ok(())).expect("shortcut");
        assert_eq!(
            std::fs::read(&backups[1]).expect(".bak.1"),
            b"B",
            "nothing rotated"
        );
        for backup in &backups {
            assert_eq!(
                full_mode(backup),
                CONFIG_BACKUP_MODE,
                "{}",
                backup.display()
            );
        }
    }

    /// An UNCHANGED save (the live bytes already equal the new ones) never
    /// reaches `rotate_config_backups`, so before this it left every slot at
    /// whatever mode it had: a `.bak` at 0644 kept the `RetroAchievements`
    /// token readable by other users for as long as the settings did not
    /// change. The save itself must still write nothing and rotate nothing.
    #[cfg(unix)]
    #[test]
    fn an_unchanged_save_tightens_every_backup() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        let backups = config_backup_paths(&path);
        write_at(&path, b"same", 0o600);
        write_at(&backups[0], b"A", 0o644);
        write_at(&backups[1], b"B", 0o644);
        write_at(&backups[2], b"C", 0o640);
        let mut resynced = false;
        save_bytes_keeping_backups_with(
            &path,
            b"same",
            |_, _| panic!("an unchanged save must not replace the file"),
            |_| {
                resynced = true;
                Ok(())
            },
        )
        .expect("unchanged save");
        assert!(resynced, "the durability barrier still runs");
        for (backup, bytes) in backups.iter().zip([&b"A"[..], b"B", b"C"]) {
            assert_eq!(
                std::fs::read(backup).expect("slot"),
                bytes,
                "nothing rotated"
            );
            assert_eq!(
                full_mode(backup),
                CONFIG_BACKUP_MODE,
                "{}",
                backup.display()
            );
        }
    }

    /// A save with NO live file (the user deleted `config.toml`, keeping its
    /// backups) is a plain replace with no rotation, so before this the
    /// orphaned backups kept their 0644 mode indefinitely.
    #[cfg(unix)]
    #[test]
    fn a_save_with_no_live_file_tightens_the_orphaned_backups() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        let backups = config_backup_paths(&path);
        write_at(&backups[0], b"A", 0o644);
        write_at(&backups[2], b"C", 0o644);
        let mut replaced = false;
        save_bytes_keeping_backups_with(
            &path,
            b"fresh",
            |_, _| {
                replaced = true;
                Ok(())
            },
            |_| panic!("a save with no live file has nothing to resync"),
        )
        .expect("fresh save");
        assert!(replaced, "the fresh file is still written");
        assert!(!backups[1].exists(), "no rotation filled the gap");
        for backup in [&backups[0], &backups[2]] {
            assert_eq!(
                full_mode(backup),
                CONFIG_BACKUP_MODE,
                "{}",
                backup.display()
            );
        }
    }

    /// A live `config.toml` left at 0644 (an older build under a 022 umask, a
    /// restore with a plain `cp`) is narrowed by a save that CHANGES it.
    /// `write_atomic` gives the replacement the replaced file's mode, so
    /// before this the new file was installed 0644 again on every save.
    #[cfg(unix)]
    #[test]
    fn a_changing_save_narrows_a_loosened_live_config() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        marked(0).save_to(&path).expect("first save");
        write_at(&path, &std::fs::read(&path).expect("live"), 0o644);
        marked(1).save_to(&path).expect("changed save");
        assert_eq!(full_mode(&path), CONFIG_BACKUP_MODE, "config.toml");
        assert_eq!(pacing_in(&path), "marker-1", "the new settings");
    }

    /// The same for a save whose bytes are already in place, which writes
    /// and rotates nothing: the live file is still narrowed.
    #[cfg(unix)]
    #[test]
    fn an_unchanged_save_narrows_a_loosened_live_config() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        marked(0).save_to(&path).expect("first save");
        write_at(&path, &std::fs::read(&path).expect("live"), 0o644);
        marked(0).save_to(&path).expect("unchanged save");
        assert_eq!(full_mode(&path), CONFIG_BACKUP_MODE, "config.toml");
        assert!(
            !config_backup_paths(&path)[0].exists(),
            "an unchanged save still makes no backup"
        );
    }

    /// A symlinked `config.toml` (a dotfiles checkout) is narrowed at its
    /// real location, the file the save writes through to, and the link
    /// stays a link.
    #[cfg(unix)]
    #[test]
    fn a_symlinked_live_config_is_narrowed_at_its_target() {
        let elsewhere = tempfile::tempdir().expect("elsewhere");
        let target = elsewhere.path().join("config.toml");
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        marked(0).save_to(&target).expect("seed the target");
        write_at(&target, &std::fs::read(&target).expect("target"), 0o644);
        std::os::unix::fs::symlink(&target, &path).expect("symlink");
        marked(1).save_to(&path).expect("changed save");
        assert!(path.is_symlink(), "the link stays a link");
        assert_eq!(full_mode(&target), CONFIG_BACKUP_MODE, "the real file");
        assert_eq!(pacing_in(&target), "marker-1", "written through");
    }

    /// Narrowing never widens: a read-only 0400 `config.toml` stays 0400.
    #[cfg(unix)]
    #[test]
    fn a_stricter_live_config_is_not_widened() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        marked(0).save_to(&path).expect("first save");
        write_at(&path, &std::fs::read(&path).expect("live"), 0o400);
        marked(0).save_to(&path).expect("unchanged save");
        assert_eq!(full_mode(&path), 0o400, "config.toml");
        // And through a CHANGING save, where the owner-only writer replaces
        // the file: the cap clears bits only, so 0400 stays 0400.
        marked(1).save_to(&path).expect("changed save");
        assert_eq!(full_mode(&path), 0o400, "config.toml after a change");
        assert_eq!(pacing_in(&path), "marker-1", "the new settings");
        // 0444 proves the bits are really cleared (a 0400 file would pass
        // even if nothing ran): group and other read go, owner write is NOT
        // added, on an unchanged save and then on a changing one.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).expect("chmod");
        marked(1).save_to(&path).expect("unchanged save");
        assert_eq!(full_mode(&path), 0o400, "0444 after an unchanged save");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).expect("chmod");
        marked(2).save_to(&path).expect("changed save");
        assert_eq!(full_mode(&path), 0o400, "0444 after a change");
        assert_eq!(pacing_in(&path), "marker-2", "the new settings");
    }

    /// An UNCHANGED save through a symlinked `config.toml` narrows the real
    /// file too (the changing case is above), and leaves the link a link.
    #[cfg(unix)]
    #[test]
    fn an_unchanged_save_narrows_a_symlinked_live_config_at_its_target() {
        let elsewhere = tempfile::tempdir().expect("elsewhere");
        let target = elsewhere.path().join("config.toml");
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        marked(0).save_to(&target).expect("seed the target");
        write_at(&target, &std::fs::read(&target).expect("target"), 0o644);
        std::os::unix::fs::symlink(&target, &path).expect("symlink");
        marked(0).save_to(&path).expect("unchanged save");
        assert!(path.is_symlink(), "the link stays a link");
        assert_eq!(full_mode(&target), CONFIG_BACKUP_MODE, "the real file");
    }

    /// v3.7.3 — tightening only NARROWS: a backup already stricter than
    /// [`CONFIG_BACKUP_MODE`] (0400) stays 0400, on a rotation and on the
    /// no-churn shortcut. Before, both forced it to 0600, granting owner
    /// write it did not have.
    #[cfg(unix)]
    #[test]
    fn a_stricter_backup_is_not_widened() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        let backups = config_backup_paths(&path);
        write_at(&backups[0], b"old", 0o400);
        rotate_config_backups_with(&path, b"new", stage_backup, |_| Ok(())).expect("rotate");
        assert_eq!(std::fs::read(&backups[1]).expect(".bak.1"), b"old");
        assert_eq!(full_mode(&backups[1]), 0o400, ".bak.1 after a rotation");
        let (_dir, path, backups) = matching_backup_at(0o400);
        rotate_config_backups_with(&path, b"A", stage_backup, |_| Ok(())).expect("shortcut");
        assert_eq!(
            std::fs::read(&backups[1]).expect(".bak.1"),
            b"B",
            "nothing rotated"
        );
        assert_eq!(full_mode(&backups[0]), 0o400, ".bak on the shortcut");
    }

    /// v3.7.3 — setuid, setgid and sticky are cleared too (the mode is
    /// masked with `0o7777`, not `0o777`). The sticky bit is set only where
    /// the platform lets an unprivileged owner set it on a regular file
    /// (macOS refuses with `EFTYPE`); setuid is used otherwise.
    #[cfg(unix)]
    #[test]
    fn special_mode_bits_are_cleared() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        let backups = config_backup_paths(&path);
        write_at(&backups[0], b"old", 0o4600);
        std::fs::write(&backups[1], b"older").expect(".bak.1");
        if std::fs::set_permissions(&backups[1], std::fs::Permissions::from_mode(0o1600)).is_err() {
            std::fs::set_permissions(&backups[1], std::fs::Permissions::from_mode(0o4644))
                .expect("chmod .bak.1");
        }
        assert_ne!(full_mode(&backups[0]) & 0o7000, 0, "precondition: .bak");
        assert_ne!(full_mode(&backups[1]) & 0o7000, 0, "precondition: .bak.1");
        rotate_config_backups_with(&path, b"new", stage_backup, |_| Ok(())).expect("rotate");
        for backup in &backups {
            assert_eq!(
                full_mode(backup),
                CONFIG_BACKUP_MODE,
                "{}",
                backup.display()
            );
        }
    }

    /// v3.7.3 — a symlink in a backup slot is never followed, on a rotation
    /// or on the no-churn shortcut: the slot is opened with `O_NOFOLLOW` and
    /// chmodded through that descriptor, so the link's 0644 target (which is
    /// not a backup this code made) keeps its mode, and the link stays a link.
    #[cfg(unix)]
    #[test]
    fn a_symlink_in_a_backup_slot_is_not_followed() {
        let elsewhere = tempfile::tempdir().expect("elsewhere");
        let target = elsewhere.path().join("target");
        write_at(&target, b"not a backup", 0o644);
        // A rotation: the link at `.bak.1` moves to `.bak.2`.
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        let backups = config_backup_paths(&path);
        write_at(&backups[0], b"old", 0o644);
        std::os::unix::fs::symlink(&target, &backups[1]).expect("symlink .bak.1");
        rotate_config_backups_with(&path, b"new", stage_backup, |_| Ok(())).expect("rotate");
        assert!(backups[2].is_symlink(), ".bak.2 is the moved link");
        assert_eq!(full_mode(&backups[1]), CONFIG_BACKUP_MODE, ".bak.1");
        assert_eq!(full_mode(&target), 0o644, "target after a rotation");
        // The no-churn shortcut, with the link left in place at `.bak.1`.
        let (_dir, path, backups) = matching_backup_at(0o600);
        std::fs::remove_file(&backups[1]).expect("rm .bak.1");
        std::os::unix::fs::symlink(&target, &backups[1]).expect("symlink .bak.1");
        rotate_config_backups_with(&path, b"A", stage_backup, |_| Ok(())).expect("shortcut");
        assert!(backups[1].is_symlink(), ".bak.1 is still the link");
        assert_eq!(full_mode(&target), 0o644, "target after the shortcut");
        assert_eq!(std::fs::read(&target).expect("target"), b"not a backup");
    }

    /// v3.7.3 — tightening is best effort: a backup its owner cannot read
    /// (0044, so the `O_RDONLY` open fails with `EACCES`) is reported with a
    /// warning and does not fail the save, and it is not chmodded by path as
    /// a fallback. (Run as root the open succeeds and the slot is narrowed to
    /// 0044 & 0600 = 0; either way the rotation completes.)
    #[cfg(unix)]
    #[test]
    fn an_unreadable_backup_does_not_fail_the_rotation() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        let backups = config_backup_paths(&path);
        write_at(&backups[0], b"old", 0o044);
        rotate_config_backups_with(&path, b"new", stage_backup, |_| Ok(())).expect("rotate");
        assert_eq!(std::fs::read(&backups[0]).expect(".bak"), b"new");
        let moved = full_mode(&backups[1]);
        assert!(moved == 0o044 || moved == 0, ".bak.1 moved: {moved:o}");
    }

    /// v3.7.2 — the no-churn shortcut (`.bak` already equals the live file)
    /// still runs the backups' directory fsync: the save that installed
    /// `.bak` may have failed at exactly that step.
    #[cfg(unix)]
    #[test]
    fn the_no_churn_shortcut_runs_the_directory_barrier() {
        let (_dir, path, backups) = matching_backup_at(0o600);
        let synced = std::cell::RefCell::new(Vec::new());
        rotate_config_backups_with(&path, b"A", stage_backup, |p| {
            synced.borrow_mut().push(p.to_path_buf());
            Ok(())
        })
        .expect("shortcut");
        assert_eq!(
            *synced.borrow(),
            vec![backups[0].clone()],
            "the barrier ran"
        );
        assert_eq!(
            std::fs::read(&backups[1]).expect(".bak.1"),
            b"B",
            "nothing rotated"
        );
    }

    /// v3.7.2 — a matching `.bak` left at 0644 (an older build's migration
    /// backup under a 022 umask, or a manual restore) is tightened to 0600 by
    /// the shortcut rather than kept readable by other users.
    #[cfg(unix)]
    #[test]
    fn a_matching_0644_backup_is_tightened_to_0600() {
        use std::os::unix::fs::PermissionsExt as _;
        let (_dir, path, backups) = matching_backup_at(0o644);
        rotate_config_backups_with(&path, b"A", stage_backup, |_| Ok(())).expect("shortcut");
        let mode = std::fs::metadata(&backups[0])
            .expect("stat")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "tightened from 0644");
        assert_eq!(std::fs::read(&backups[0]).expect(".bak"), b"A");
        assert_eq!(
            std::fs::read(&backups[1]).expect(".bak.1"),
            b"B",
            "nothing rotated"
        );
    }

    /// v3.7.2 — a `.bak` that is a symlink is never accepted by the
    /// shortcut, even when its target holds exactly the live bytes: the
    /// normal path runs and installs a regular 0600 `.bak`.
    #[cfg(unix)]
    #[test]
    fn a_symlinked_backup_is_replaced_by_a_regular_file() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().expect("tempdir");
        let elsewhere = tempfile::tempdir().expect("elsewhere");
        let path = dir.path().join("config.toml");
        let backups = config_backup_paths(&path);
        std::fs::write(&path, b"A").expect("live");
        let decoy = elsewhere.path().join("decoy");
        std::fs::write(&decoy, b"A").expect("decoy");
        std::os::unix::fs::symlink(&decoy, &backups[0]).expect("symlink .bak");
        rotate_config_backups_with(&path, b"A", stage_backup, |_| Ok(())).expect("rotate");
        let meta = std::fs::symlink_metadata(&backups[0]).expect("lstat .bak");
        assert!(meta.file_type().is_file(), ".bak is a regular file now");
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read(&backups[0]).expect(".bak"), b"A");
        assert_eq!(
            std::fs::read(&decoy).expect("decoy"),
            b"A",
            "the link target was not written"
        );
    }

    /// v3.7.2 — a staging name that is already taken (an orphan from a
    /// crashed run whose pid was reused) is skipped, up to `STAGE_ATTEMPTS`
    /// names, as `atomic_write` does for its scratch names; past that the save
    /// fails with nothing moved.
    #[test]
    fn a_taken_staging_name_is_skipped() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("config.toml");
        std::fs::write(&path, b"A").expect("live");
        let taken = std::cell::Cell::new(0);
        rotate_config_backups_with(
            &path,
            b"A",
            |staged, bytes| {
                if taken.get() < 2 {
                    taken.set(taken.get() + 1);
                    return Err(std::io::ErrorKind::AlreadyExists.into());
                }
                stage_backup(staged, bytes)
            },
            |_| Ok(()),
        )
        .expect("the third name is free");
        assert_eq!(
            std::fs::read(config_backup_paths(&path).swap_remove(0)).expect(".bak"),
            b"A"
        );
        let always_taken = rotate_config_backups_with(
            &path,
            b"B",
            |_, _| Err(std::io::ErrorKind::AlreadyExists.into()),
            |_| Ok(()),
        );
        assert!(always_taken.is_err(), "bounded, not a hang");
        assert_eq!(
            std::fs::read(config_backup_paths(&path).swap_remove(0)).expect(".bak"),
            b"A",
            "nothing moved"
        );
    }

    /// v3.7.2 — in unit tests `default_path` never resolves a config path.
    /// v3.7.4 audit (#695's final Antigravity round): not even through
    /// `RUSTYNES_CONFIG_DIR`, which a developer may point at a real second
    /// profile. The test reads the variable only to say whether it was set:
    /// CI always sets it (`scripts/ci/isolated-home.sh`), so this is the
    /// branch that runs there, and the one that failed before the fix.
    #[test]
    fn unit_tests_cannot_obtain_the_real_config_path() {
        let set = std::env::var_os(CONFIG_DIR_ENV).is_some_and(|d| !d.is_empty());
        assert_eq!(
            Config::default_path(),
            None,
            "RUSTYNES_CONFIG_DIR {}",
            if set { "set" } else { "unset" }
        );
        assert_eq!(Config::default_data_dir(), None);
    }

    /// v3.7.4 audit (#695's final Antigravity round): the `cfg(test)` refusal
    /// in `load_or_default` had no test of its own, unlike `save`'s.
    #[test]
    #[should_panic(expected = "would read (and may migrate)")]
    fn load_or_default_refuses_in_tests() {
        let _ = Config::load_or_default();
    }

    /// The env-var overrides take precedence only when set and non-empty.
    #[test]
    fn a_directory_override_wins_only_when_set_and_non_empty() {
        let platform = Some(PathBuf::from("/platform/dir"));
        assert_eq!(
            dir_or_override(Some("/override".into()), platform.clone()),
            Some(PathBuf::from("/override"))
        );
        assert_eq!(dir_or_override(Some("".into()), platform.clone()), platform);
        assert_eq!(dir_or_override(None, platform.clone()), platform);
        assert_eq!(dir_or_override(None, None), None);
    }

    /// v3.7.2 — the backup names are built from the
    /// file name's raw bytes, so a non-UTF-8 name keeps them.
    #[cfg(unix)]
    #[test]
    fn backup_paths_keep_a_non_utf8_file_name() {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};
        let dir = tempfile::tempdir().expect("tempdir");
        let name = std::ffi::OsString::from_vec(b"conf\xffig.toml".to_vec());
        let path = dir.path().join(&name);
        let backups = config_backup_paths(&path);
        assert_eq!(
            backups[0].file_name().expect("name").as_bytes(),
            b"conf\xffig.toml.bak"
        );
        assert_eq!(
            backups[2].file_name().expect("name").as_bytes(),
            b"conf\xffig.toml.bak.2"
        );
        // And a real save / change round-trips through them, everywhere but
        // macOS: the name-building above is pure byte work and holds on every
        // Unix, but whether the FILESYSTEM accepts a non-UTF-8 name is not.
        // Linux and the BSDs' native filesystems store arbitrary bytes; macOS's
        // APFS requires valid UTF-8 and refuses the create with EILSEQ
        // ("Illegal byte sequence"), which failed this test on main's
        // `test (macos-latest)` (run 48471118419). (`not(macos)`, not `linux`,
        // since the v3.7.4 audit of #699's final Antigravity round, so another
        // Unix keeps the round trip rather than running neither branch.)
        #[cfg(not(target_os = "macos"))]
        {
            save_bytes_keeping_backups(&path, b"one", |p, b| std::fs::write(p, b)).expect("first");
            save_bytes_keeping_backups(&path, b"two", |p, b| std::fs::write(p, b)).expect("second");
            assert_eq!(std::fs::read(&backups[0]).expect("read the .bak"), b"one");
        }
        // On macOS, pin the reason the round trip is skipped, through the
        // function under test: the save surfaces the filesystem's refusal as
        // `ConfigError::Io` carrying EILSEQ instead of panicking. (No backup
        // check: the file never existed, so no rotation is attempted, and
        // `exists()` on a name APFS refuses is false whatever happened, so it
        // could not detect a regression.) If a macOS filesystem ever accepts the name, this turns red
        // and the skip gets revisited. CI's macOS runners use APFS; HFS+ or a
        // network volume may refuse with a different errno, which would also
        // turn this red rather than pass silently. (`libc` is an optional
        // dependency of this crate, so the errno is named here.)
        #[cfg(target_os = "macos")]
        {
            /// `EILSEQ` in macOS's `<sys/errno.h>`.
            const EILSEQ: i32 = 92;
            match save_bytes_keeping_backups(&path, b"one", |p, b| std::fs::write(p, b)) {
                Err(ConfigError::Io(e)) => {
                    assert_eq!(e.raw_os_error(), Some(EILSEQ), "expected EILSEQ, got {e:?}");
                }
                other => panic!("APFS should refuse a non-UTF-8 name with EILSEQ, got {other:?}"),
            }
        }
    }

    /// v3.7.2 — in this crate's unit tests `Config::save` (the user's
    /// real `config.toml`) refuses with a panic instead of writing.
    ///
    /// The refusal is checked BEFORE anything is read or written, so this test
    /// only ever reaches the panic. If the guard were removed this test would
    /// fail, after `save` had replaced the real file; the backup rotation in
    /// `save_to` would at least keep the previous one as `config.toml.bak`.
    #[test]
    #[should_panic(expected = "would overwrite the user's real config")]
    fn save_to_the_default_path_refuses_in_tests() {
        let _ = Config::default().save();
    }
}
