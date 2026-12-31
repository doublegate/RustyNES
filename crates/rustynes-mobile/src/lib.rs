//! `rustynes-mobile` — the platform-agnostic mobile control surface over
//! [`rustynes_core`].
//!
//! This crate is the **shared bridge** for the mobile hosts: the Android shell
//! (`rustynes-android`, v1.8.0) and the iOS shell (`rustynes-ios`, v1.9.0). It
//! exposes a small, typed control surface — load a ROM from a byte buffer (never
//! a path), set the per-port controller mask, run a frame, borrow the
//! framebuffer/audio, and save/restore state — and lets `UniFFI` generate the
//! Kotlin and Swift bindings from the `#[uniffi::export]` annotations, so the
//! foreign-language surface is type-checked and the hand-rolled `unsafe` FFI is
//! confined to the platform crates' surface/audio glue.
//!
//! ## Determinism contract
//!
//! The bridge is a *thin* host over the byte-identical core: every method
//! forwards directly into [`rustynes_core::Nes`] with no timing feedback, hidden
//! state, or wall-clock dependence. A state saved on desktop loads here and a
//! `.rnm` TAS replays identically — the cross-platform determinism contract is
//! preserved because this crate adds **no new determinism surface**. All input
//! converges on the single late-latched [`Buttons`] mask per port, exactly as the
//! desktop and wasm hosts do.
//!
//! The hot render path in the platform crates borrows the framebuffer pointer
//! directly (handing it to `wgpu`); [`NesController::run_frame`] returning an
//! owned `Vec<u8>` is the typed-surface convenience used by the spike and by
//! callers that copy frames across the FFI boundary.
//!
//! ## What a buffer can hold (v2.9.7 "Tandem")
//!
//! [`NesController::new`] and [`NesController::load_rom`] tell the image apart
//! by its leading magic, as the desktop does: an iNES / NES 2.0 / UNIF
//! cartridge, an NSF / `NSFe` music file (tracks through `nsf_*`), or a Famicom
//! Disk System disk (sides through `*_disk_side`, the written image through
//! `disk_image_bytes`). A disk boots only with the host's FDS BIOS, which the
//! app never ships: the host passes it to [`NesController::new_with_fds_bios`]
//! or [`NesController::set_fds_bios`], and a disk without it fails with the
//! typed [`MobileError::MissingFdsBios`]. A Vs. `DualSystem` board becomes a
//! two-console cabinet ([`NesController::is_dual_system`],
//! [`NesController::sub_framebuffer`], ports 2/3 on the right-hand half, an
//! `RVSD` save state); netplay, movies and Lua, which assume one console, are
//! refused on it with [`MobileError::DualSystem`].

// UniFFI-generated scaffolding binds some parameters with a leading underscore.
#![allow(clippy::used_underscore_binding)]
// UniFFI maps `Vec<u8>`/`Vec<f32>` FFI parameters to *owned* foreign buffers; the
// `#[uniffi::export]` surface therefore takes ROM/state buffers by value even
// though some are only read. This is dictated by the binding ABI, not a smell.
#![allow(clippy::needless_pass_by_value)]

use std::collections::BTreeMap;
use std::net::{SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};

use rustynes_core::{Buttons, Emu, GenieCode, Nes, Region, VsDualSystem};
use rustynes_gamedb::shared_save::{self, MainUnit};
// v3.5.0 (`FE-06`) — the shared warning codes, declared to UniFFI below as a remote enum.
pub use rustynes_core::HostWarning;
use rustynes_netplay::{
    AdvanceOutcome, ConnectionState, DEFAULT_STUN_SERVERS, DisconnectReason, MeshError, MeshHost,
    MeshJoiner, NatConfig, NatConnect, NatPhase, NetplayConnection, NetplayError, RollbackSession,
    SessionConfig, Transport, TurnConfig, UdpTransport,
};

uniffi::setup_scaffolding!();

// v3.7.0 (D24, `T-MOBILE-EXTRAS` row 3) — the desktop's 20-band equalizer and
// Game Genie code database, compiled from the desktop's own source files rather
// than copied, so one fix reaches the desktop, Android and iOS together (see
// `extras`). Both modules are private here; the bridge reaches them only through
// `extras`, and uses a subset of each (the 5-band voicing, the "browse all" and
// filter lists are the desktop's alone), hence the `dead_code` allowance.
#[allow(dead_code)]
#[path = "../../rustynes-frontend/src/eq.rs"]
mod eq;
mod extras;
#[allow(dead_code)]
#[path = "../../rustynes-frontend/src/genie_db.rs"]
mod genie_db;
mod pacing;
mod resume;
pub use pacing::FramePacer;
pub use resume::{AutoState, ResumeOutcome};

pub use extras::{
    CheatDbEntry, box_art_candidate_urls, cheat_database_lookup, equalizer_band_frequencies,
};

/// NES visible framebuffer width in pixels.
pub const FRAME_WIDTH: u32 = 256;
/// NES visible framebuffer height in pixels.
pub const FRAME_HEIGHT: u32 = 240;
/// Default host audio sample rate (Hz) when a caller does not specify one.
pub const DEFAULT_SAMPLE_RATE: u32 = 48_000;

/// Errors surfaced across the mobile FFI boundary.
///
/// Variants carry a human-readable message rather than the rich core error types
/// so the generated Kotlin/Swift enums stay flat and stable across releases.
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum MobileError {
    /// The supplied bytes are not a loadable iNES/NES 2.0 ROM image.
    // The field is named `reason` (not `message`): UniFFI maps error variants to
    // Kotlin `Exception` subclasses, and a `message` field would collide with
    // `Throwable.message`, breaking the generated bindings' compile.
    #[error("failed to load ROM: {reason}")]
    RomLoad {
        /// Underlying core error rendered as text.
        reason: String,
    },
    /// A save-state blob failed to decode / restore.
    #[error("failed to restore save state: {reason}")]
    SaveState {
        /// Underlying snapshot error rendered as text.
        reason: String,
    },
    /// A controller port index outside `0..=3` was supplied.
    #[error("invalid controller port {port} (valid range 0..=3)")]
    InvalidPort {
        /// The out-of-range port index the caller passed.
        port: u32,
    },
    /// A custom palette blob was not a valid `.pal` (needs ≥ 192 bytes).
    #[error("invalid palette: {reason}")]
    Palette {
        /// What was wrong with the palette bytes.
        reason: String,
    },
    /// A `.rnm` movie failed to decode or seek.
    #[error("movie error: {reason}")]
    Movie {
        /// Underlying movie error rendered as text.
        reason: String,
    },
    /// An HD-pack `.zip` failed to load.
    #[error("HD-pack error: {reason}")]
    HdPack {
        /// What was wrong with the HD-pack.
        reason: String,
    },
    /// A Lua script failed to start or compile.
    #[error("script error: {reason}")]
    Script {
        /// Underlying script error rendered as text.
        reason: String,
    },
    /// An action was refused because a hardcore `RetroAchievements` session is
    /// active (v1.8.6). Loading a save-state is the loosely-cheating affordance
    /// hardcore mode forbids; saving a state is still allowed.
    #[error("action blocked: a hardcore RetroAchievements session is active")]
    HardcoreBlocked,
    /// A direct-IP / LAN netplay call failed (v1.8.6) — a bad host:port address,
    /// a socket bind/connect error, or a session teardown reason. STUN/TURN is
    /// deliberately out of scope, so this only ever covers the direct-IP path.
    #[error("netplay error: {reason}")]
    Netplay {
        /// What went wrong (parse / bind / connect / disconnect detail).
        reason: String,
    },
    /// A cheat operation failed (v1.9.9) — a malformed Game Genie code (bad
    /// length / character). Raw-RAM pokes/peeks cannot fail, so this only ever
    /// covers Game Genie code parsing.
    #[error("cheat error: {reason}")]
    Cheat {
        /// What was wrong with the cheat code.
        reason: String,
    },
    /// Battery save RAM could not be loaded (v2.7.4): the cartridge has no
    /// battery, or the save is not the cartridge's save size.
    #[error("battery save error: {reason}")]
    Battery {
        /// Why the save was refused.
        reason: String,
    },
    /// A Famicom Disk System image was loaded before the host supplied the
    /// FDS BIOS (v2.9.7). The disk system cannot run without it, and the BIOS
    /// is Nintendo IP that the app never ships: the host asks the user for
    /// `disksys.rom` (8 KiB), hands it to [`NesController::set_fds_bios`] or
    /// [`NesController::new_with_fds_bios`], and loads the disk again.
    #[error(
        "this is a Famicom Disk System image and needs the FDS BIOS (disksys.rom, 8 KiB); \
         choose the BIOS file, then load the disk again"
    )]
    MissingFdsBios,
    /// The bytes offered as the FDS BIOS were refused (v2.9.7): the BIOS is
    /// exactly 8 KiB, so anything else is another file.
    #[error("invalid FDS BIOS: {reason}")]
    FdsBios {
        /// Why the BIOS was refused.
        reason: String,
    },
    /// The action is not available while a Vs. `DualSystem` cabinet is loaded
    /// (v2.9.7): netplay, movies and Lua assume one console's state and one
    /// memory map, so the core scopes them out of the two-console cabinet
    /// (see `rustynes_core::vs_dualsystem`).
    #[error("not available on a Vs. DualSystem cabinet: {reason}")]
    DualSystem {
        /// Which feature was refused.
        reason: String,
    },
}

/// A single NES controller button, used by [`NesController::set_button`] for
/// the press/release convenience API. Maps 1:1 onto a [`Buttons`] bit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum NesButton {
    /// The A face button.
    A,
    /// The B face button.
    B,
    /// The Select button.
    Select,
    /// The Start button.
    Start,
    /// D-pad up.
    Up,
    /// D-pad down.
    Down,
    /// D-pad left.
    Left,
    /// D-pad right.
    Right,
}

impl NesButton {
    const fn bit(self) -> Buttons {
        match self {
            Self::A => Buttons::A,
            Self::B => Buttons::B,
            Self::Select => Buttons::SELECT,
            Self::Start => Buttons::START,
            Self::Up => Buttons::UP,
            Self::Down => Buttons::DOWN,
            Self::Left => Buttons::LEFT,
            Self::Right => Buttons::RIGHT,
        }
    }
}

/// The console region the loaded ROM runs under, mirrored across the FFI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum NesRegion {
    /// NTSC (60 Hz, 262 scanlines).
    Ntsc,
    /// PAL (50 Hz, 312 scanlines).
    Pal,
    /// Dendy (50 Hz PAL famiclone with NTSC-style timing).
    Dendy,
}

impl From<Region> for NesRegion {
    fn from(r: Region) -> Self {
        match r {
            Region::Ntsc => Self::Ntsc,
            Region::Pal => Self::Pal,
            Region::Dendy => Self::Dendy,
        }
    }
}

/// Immutable metadata about the loaded cartridge, returned by
/// [`NesController::info`].
#[derive(Debug, Clone, uniffi::Record)]
pub struct RomInfo {
    /// iNES/NES 2.0 mapper number.
    pub mapper_id: u16,
    /// Console region.
    pub region: NesRegion,
    /// PRG ROM size in bytes.
    pub prg_rom_len: u64,
    /// CHR ROM size in bytes (0 for CHR-RAM carts).
    pub chr_rom_len: u64,
    /// Whether the cartridge reports a Vs. System arcade board.
    pub is_vs_system: bool,
}

/// The logged-in `RetroAchievements` user, surfaced across the FFI (v1.8.6).
#[derive(Debug, Clone, uniffi::Record)]
pub struct RaUserInfo {
    /// The user's display name (the RA profile name shown on the HUD).
    pub display_name: String,
    /// The login username (stable identifier; persisted for token re-login).
    pub username: String,
    /// The user's total hardcore points (softcore score is not surfaced here;
    /// the HUD shows the headline hardcore figure).
    pub score: u32,
}

/// The coarse `RetroAchievements` login state, mirrored across the FFI (v1.8.6).
///
/// Flattens [`rustynes_ra::LoginState`] — the `Error` message is read separately
/// off the toast queue so this enum stays a stable, payload-free shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum RaLoginStatus {
    /// Not logged in.
    LoggedOut,
    /// A login request is in flight.
    LoggingIn,
    /// Logged in successfully.
    LoggedIn,
    /// The last login attempt failed (detail is in the toast queue).
    Error,
}

/// One transient `RetroAchievements` HUD toast, marshalled across the FFI.
///
/// (v1.8.6.) The host renders these; the bridge TTLs them out (`expire_toasts`)
/// and exposes the current live set via [`NesController::ra_poll_toasts`].
#[derive(Debug, Clone, uniffi::Record)]
pub struct RaToast {
    /// The toast headline (e.g. the achievement title).
    pub title: String,
    /// The secondary line (points, error detail).
    pub detail: String,
    /// `true` for an error/warning toast.
    pub is_error: bool,
    /// For an achievement-unlock toast, the RA media-server URL of the unlocked
    /// badge PNG (empty otherwise).
    pub badge_url: String,
}

/// One achievement in the loaded game's list, marshalled across the FFI
/// (v1.8.6). A flat projection of [`rustynes_ra::Achievement`].
#[derive(Debug, Clone, uniffi::Record)]
pub struct RaAchievementInfo {
    /// The `RetroAchievements` achievement id.
    pub id: u32,
    /// The achievement title.
    pub title: String,
    /// The achievement description.
    pub description: String,
    /// The point value.
    pub points: u32,
    /// `true` if the user has earned this achievement (softcore and/or hardcore).
    pub unlocked: bool,
    /// The RA media-server URL of the unlocked (color) badge PNG.
    pub badge_url: String,
    /// The RA media-server URL of the locked (greyed) badge PNG.
    pub badge_locked_url: String,
    /// The measured progress toward this achievement (`0.0..=100.0`).
    pub measured_percent: f32,
}

// --- Netplay (v1.8.6) — direct-IP / same-LAN only ----------------------------

/// The coarse phase a netplay session is in (v1.8.6; `Negotiating` added in
/// v1.8.7).
///
/// Mirrored across the FFI — a flat projection of the internal
/// `NetplaySession` / `ConnectionState` / `NatPhase`. The direct-IP / LAN path
/// (v1.8.6) starts at `Connecting`; the room-code / internet path (v1.8.7)
/// starts at `Negotiating` (NAT traversal) and converges on the same
/// `Connecting → InGame` tail once a transport is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum NpPhase {
    /// No session — single-player (the host loop runs `run_frame`).
    Idle,
    /// NAT traversal is in progress (v1.8.7 room-code path): registering with the
    /// signaling room, STUN discovery, address exchange, hole-punch, or TURN
    /// relay fallback. The granular step is in [`NpStatus::detail`].
    Negotiating,
    /// The `Sync` handshake is in progress (host listening or joiner dialing, or
    /// the post-traversal handshake over the now-open mapping).
    Connecting,
    /// A rollback session is running (synced; rolling back as needed).
    InGame,
    /// The connection / session ended in an error (terminal until `np_leave`).
    Error,
}

/// What a single [`NesController::np_advance_frame`] did (v1.8.6).
///
/// The host loop branches on `produced_frame`: present + drain audio only when
/// it is `true`; a `false`/`stalled` tick is a time-sync stall (or a
/// connecting/error tick) and must be skipped for present/audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct NpTick {
    /// `true` if the emulator advanced a frame this tick (present it + drain
    /// audio). `false` while connecting, on error, or on a time-sync stall.
    pub produced_frame: bool,
    /// `true` if a rollback + re-simulation happened this tick.
    pub rolled_back: bool,
    /// `true` if the tick stalled (produced nothing) — for time-sync, while
    /// connecting, or on error. Always the inverse of `produced_frame`.
    pub stalled: bool,
    /// The frame index just produced (only meaningful when `produced_frame`).
    pub frame: u64,
}

impl NpTick {
    /// A tick that produced nothing (connecting / stall / idle / error).
    const STALLED: Self = Self {
        produced_frame: false,
        rolled_back: false,
        stalled: true,
        frame: 0,
    };
}

/// A copyable status snapshot for the netplay panel/HUD (v1.8.6; `detail` +
/// `relayed` added in v1.8.7), returned by [`NesController::np_status`].
// This is a flat FFI status record, not a behavioural config — the several
// independent bool flags (host / stalled / desync / relayed) are each a distinct
// piece of HUD state, so a bitflag/enum would only obscure the generated Kotlin /
// Swift surface.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, uniffi::Record)]
pub struct NpStatus {
    /// The current coarse phase.
    pub phase: NpPhase,
    /// `true` if this peer is the host (player 0 / P1).
    pub is_host: bool,
    /// Number of players in the session (2 for the direct-IP path).
    pub num_players: u8,
    /// Always `None`: the protocol has nothing to measure a round trip with
    /// (`T-NETPLAY-PING`), and the figure given while connecting until v3.8.1 was
    /// not one. Kept so that the apps, which show it only when it is there, need no
    /// change when it can be filled in.
    pub ping_ms: Option<u32>,
    /// The frame the session is producing next (`InGame` only; 0 otherwise).
    pub current_frame: u64,
    /// Newest frame confirmed by both peers (`InGame` only), or `None`.
    pub confirmed_frame: Option<u64>,
    /// `true` if the most recent tick stalled for time-sync (no frame produced).
    pub stalled: bool,
    /// `true` if a desync was detected (terminal — the session moved to `Error`).
    /// The detail is in `message`.
    pub desync: bool,
    /// An error / disconnect / desync message (`Error` phase), else empty.
    pub message: String,
    /// A short human-readable sub-step for the `Negotiating` phase (v1.8.7) —
    /// e.g. `"Registering"`, `"Discovering"`, `"Exchanging"`, `"Punching"`,
    /// `"Relaying"`. Empty outside `Negotiating`. The host renders it under the
    /// room code while NAT traversal runs.
    pub detail: String,
    /// `true` once the session is running over a TURN relay rather than a direct
    /// hole-punched path (v1.8.7). Always `false` for the direct-IP / LAN path
    /// and for the cone-NAT hole-punch path. (Currently always `false`: the
    /// relay-fallback transport hand-off is a tracked carryover — see
    /// `np_tick_negotiating`.)
    pub relayed: bool,
}

/// How long the hosted TURN credential request may take before the session
/// goes ahead without a relay (v3.4.0).
const HOSTED_ICE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

/// Endpoints for a room-code (internet) netplay session (v1.8.7), mapped onto
/// [`NatConfig`] by [`NesController::np_host_room`] / `np_join_room`.
///
/// All fields are caller-supplied so the deployment can point at the
/// maintainer's relay (or any other). An empty `stun_servers` falls back to the
/// crate's [`DEFAULT_STUN_SERVERS`]. The `turn_*` trio is optional: with all
/// three present a TURN relay is configured for the symmetric-NAT fallback;
/// otherwise the session is punch-or-fail (cone-NAT only).
#[derive(Debug, Clone, uniffi::Record)]
pub struct NpNetConfig {
    /// STUN servers (`host:port`, optional `stun:` scheme) for public-address
    /// discovery. Empty → [`DEFAULT_STUN_SERVERS`].
    pub stun_servers: Vec<String>,
    /// The TURN relay's `host:port` for the symmetric-NAT fallback. `None`
    /// disables the relay path. Resolved at run time (never a bare IP in config).
    pub turn_url: Option<String>,
    /// The TURN long-term-credential username (required alongside `turn_url`).
    pub turn_user: Option<String>,
    /// The TURN long-term-credential password / shared secret.
    pub turn_secret: Option<String>,
    /// The signaling relay URL (e.g. `wss://relay.example` or `ws://host:9000`).
    pub signaling_url: String,
}

impl NpNetConfig {
    /// Project the FFI config onto the orchestrator's [`NatConfig`]: substitute
    /// the default STUN list when none was supplied, and build a [`TurnConfig`]
    /// only when the URL resolves AND both credentials are present.
    ///
    /// v3.4.0 (`T-HOSTED-NETPLAY`): when the build carries a hosted base
    /// (`RUSTYNES_HOSTED_BASE` at compile time, see
    /// [`rustynes_netplay::hosted`]; unset by default), an empty signaling URL
    /// means the hosted lobby, and a missing TURN trio means "ask the hosted
    /// service for short-lived credentials". The fetch is one blocking HTTPS
    /// `POST` with an empty body (the Worker refuses `GET`, so a third-party page
    /// cannot spend the TURN budget with an `<img>`; both apps call
    /// `np_host_room` / `np_join_room` off the main thread); any
    /// refusal or failure leaves the relay path off, which is exactly the
    /// pre-v3.4.0 punch-or-fail behaviour. A user-supplied TURN trio always
    /// wins, and without a hosted base nothing here changes at all.
    fn to_nat_config(&self) -> NatConfig {
        self.to_nat_config_with(
            rustynes_netplay::hosted::resolve_base("").as_deref(),
            |base| {
                rustynes_netplay::hosted::fetch_ice(base, HOSTED_ICE_TIMEOUT)
                    .ok()
                    .as_ref()
                    .and_then(rustynes_netplay::hosted::turn_config)
            },
        )
    }

    /// [`to_nat_config`](Self::to_nat_config) with the hosted base and the
    /// credential fetch injected, so the tests need neither a build-time
    /// variable nor a network.
    fn to_nat_config_with(
        &self,
        hosted: Option<&str>,
        fetch_turn: impl FnOnce(&str) -> Option<TurnConfig>,
    ) -> NatConfig {
        let mut cfg = self.to_nat_config_static();
        if let Some(base) = hosted {
            if cfg.signaling_url.trim().is_empty() {
                cfg.signaling_url = rustynes_netplay::hosted::signaling_url(base);
            }
            if cfg.turn.is_none() {
                cfg.turn = fetch_turn(base);
            }
        }
        cfg
    }

    /// The pre-v3.4.0 mapping: the caller's endpoints only.
    fn to_nat_config_static(&self) -> NatConfig {
        let stun_servers = if self.stun_servers.is_empty() {
            DEFAULT_STUN_SERVERS
                .iter()
                .map(|s| (*s).to_string())
                .collect()
        } else {
            self.stun_servers.clone()
        };
        let turn = match (
            self.turn_url.as_deref(),
            self.turn_user.as_deref(),
            self.turn_secret.as_deref(),
        ) {
            (Some(url), Some(user), Some(secret)) => {
                // Resolve the TURN server to a concrete `SocketAddr` (the config
                // takes a host:port, not a bare IP). A URL that does not resolve
                // disables the relay path rather than failing the whole session.
                let host = url.strip_prefix("turn:").unwrap_or(url);
                host.to_socket_addrs()
                    .ok()
                    .and_then(|mut a| a.next())
                    .map(|server| TurnConfig {
                        server,
                        username: user.to_string(),
                        credential: secret.to_string(),
                    })
            }
            _ => None,
        };
        NatConfig {
            stun_servers,
            turn,
            signaling_url: self.signaling_url.clone(),
        }
    }
}

/// An active netplay session. Exactly one variant is live; `None` in
/// [`Inner::netplay`] means single-player.
///
/// The room-code (internet) path (v1.8.7) starts at `Negotiating` (NAT
/// traversal); the direct-IP / LAN path (v1.8.6) starts at `Connecting`. Both
/// converge on the same tail: `Connecting` → (handshake completes) → `InGame`.
/// The `Negotiating` variant owns the [`NatConnect`] orchestrator doing
/// signaling + STUN/punch + TURN; once it reaches [`NatPhase::Synced`] the
/// handed-off [`NetplayConnection`] promotes it to `Connecting`. The
/// `Connecting` variant owns the [`NetplayConnection`] doing the `Sync`
/// handshake; once it reports [`ConnectionState::Synced`], the bound +
/// handshaken [`UdpTransport`] is moved into a fresh [`RollbackSession`] and the
/// session promotes to `InGame`. A traversal / handshake timeout or rom-mismatch
/// tears the session down (back to `None`) with a recorded error message.
///
/// v3.8.3: a host for three or four players gathers them first (`MeshHosting`), and
/// who joins by address learns from the host how many play and which one they are
/// (`Joining`), as on the desktop.
enum NetplaySession {
    /// NAT traversal is in progress (v1.8.7 room-code path). `bool` is `is_host`.
    Negotiating(Box<NatConnect>, bool),
    /// The `Sync` handshake is in progress. `bool` is `is_host`.
    Connecting(Box<NetplayConnection>, bool),
    /// Waiting for two or three others.
    MeshHosting(Box<MeshHost>),
    /// Waiting for the host's answer.
    Joining(Box<MeshJoiner>),
    /// A rollback session is running. `bool` is `is_host`.
    InGame(Box<RollbackSession<SessionTransport>>, bool),
}

/// To one peer or to three.
type SessionTransport = Box<dyn Transport + Send>;

/// How long who joins waits for the host to answer at all, and how long a session of
/// three or four waits for everybody. The desktop's own two limits.
const NP_HANDSHAKE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);
const NP_GATHER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

// --- Creator / power tools (v1.9.9 "Workshop") -------------------------------

/// One active Game Genie cheat code, marshalled across the FFI (v1.9.9). A flat
/// projection of [`rustynes_core::GenieCode`].
#[derive(Debug, Clone, uniffi::Record)]
pub struct GenieCodeInfo {
    /// The canonical upper-case Game Genie code (6 or 8 characters).
    pub code: String,
    /// The PRG address (`$8000..=$FFFF`) the code substitutes.
    pub addr: u16,
    /// The substitute data byte.
    pub data: u8,
    /// The compare byte (8-character codes only), or `None` for a 6-character
    /// code (which substitutes unconditionally).
    pub compare: Option<u8>,
}

/// A read-only snapshot of the CPU register file for the debugger inspector
/// (v1.9.9). A flat projection of [`rustynes_core::CpuDebugView`]; purely
/// observational (it never advances or mutates the core).
#[derive(Debug, Clone, Copy, uniffi::Record)]
pub struct CpuRegs {
    /// Accumulator.
    pub a: u8,
    /// X index register.
    pub x: u8,
    /// Y index register.
    pub y: u8,
    /// Stack pointer.
    pub s: u8,
    /// Program counter.
    pub pc: u16,
    /// Raw processor-status flags (the P register bits).
    pub p: u8,
    /// `true` when the CPU is jammed on an illegal halt opcode.
    pub jammed: bool,
    /// Cumulative CPU cycle count since power-on.
    pub cycles: u64,
}

/// One disassembled 6502 instruction for the debugger inspector (v1.9.9). A flat
/// projection of `rustynes_cpu`'s `DisasmLine`.
#[derive(Debug, Clone, uniffi::Record)]
pub struct DisasmRow {
    /// The address the instruction starts at.
    pub addr: u16,
    /// The raw opcode bytes (1..=3).
    pub bytes: Vec<u8>,
    /// The mnemonic (`"LDA"`, `"JMP"`, ...).
    pub mnemonic: String,
    /// The formatted operand (`"#$42"`, `"$1234,X"`, or empty).
    pub operand: String,
}

/// A machine-readable code for a drainable host-facing warning (v2.0.3 host-i18n
/// follow-up to PR #235).
///
/// Prior to v2.0.3 the bridge queued warnings as pre-baked English `String`s, which
/// left non-English hosts (the Kotlin / Swift shells and any downstream localizer)
/// unable to translate them: the wire carried presentation, not meaning. This enum
/// makes the *meaning* the contract. Hosts drain the codes via
/// [`NesController::drain_warning_codes`] and are free to render their own localized
/// copy per variant; hosts that don't localize keep calling
/// [`NesController::drain_warnings`] (or [`host_warning_message`]) and get the exact,
/// byte-identical English they got before.
///
/// **v3.5.0 (`FE-06`): defined in `rustynes-core`**, at the surface the desktop and
/// browser frontends share with this bridge, so every host takes the codes and the
/// English text from one place (`rustynes_core::host_warning`, which also records
/// which host produces which code). This is a UniFFI *remote* declaration of that
/// type: it re-states the variants for the binding generator, the compiler checks
/// that they match the core definition, and the generated Kotlin / Swift differ
/// from the v3.4.x bindings only in these doc comments (verified by generating
/// both before and after the move: every non-comment line and the C header are
/// identical). The `message` / `Display` used below are the core's.
///
/// Grow it by adding the variant in `rustynes-core` first, then here; do **not**
/// repurpose an existing variant, so a host's per-code localization table never
/// silently shifts meaning under it.
///
/// Generated binding names:
///   * Kotlin: `enum class HostWarning { PRE_TIMEBASE_MOVIE, RECOVERED_FROM_INTERNAL_ERROR }`
///   * Swift:  `enum HostWarning { case preTimebaseMovie, recoveredFromInternalError }`
#[uniffi::remote(Enum)]
pub enum HostWarning {
    /// A `.rnm` recorded on a pre-v2.0.0 "Timebase" build was loaded (no longer
    /// produced since v2.9.8; see `rustynes_core::HostWarning::PreTimebaseMovie`).
    PreTimebaseMovie,
    /// A call panicked inside the bridge and was contained; the machine is frozen
    /// until the player reopens the game, power cycles or loads a state (see
    /// `rustynes_core::HostWarning::RecoveredFromInternalError`).
    RecoveredFromInternalError,
}

/// The default (English) presentation string for a [`HostWarning`] code (v2.0.3).
///
/// An additive `UniFFI` free function so a host that drains codes via
/// [`NesController::drain_warning_codes`] can still obtain the canonical English text
/// for any variant (e.g. as a fallback when it has no localized copy) without
/// duplicating the string on its side. Byte-identical to what
/// [`NesController::drain_warnings`] returns for the same code.
#[uniffi::export]
#[must_use]
pub fn host_warning_message(kind: HostWarning) -> String {
    kind.message()
}

/// The largest ROM image the bridge accepts, compressed or not: 16 MiB. Any
/// real NES / FDS / UNIF image is well under it.
const MAX_ROM_BYTES: usize = 16 * 1024 * 1024;

/// The size of the Famicom Disk System BIOS (`disksys.rom`): 8 KiB, mapped at
/// `$E000-$FFFF`. The core refuses any other size; the bridge checks first so
/// the host gets [`MobileError::FdsBios`] at the moment it offers the file,
/// not a ROM-load failure at the next disk.
const FDS_BIOS_LEN: usize = 0x2000;

/// How many frames a Vs. System coin insertion holds the acceptor signal
/// before the bridge clears it: the same three frames (about 50 ms) the
/// desktop uses, inside the 40-70 ms window the hardware's coin switch reads
/// true for (see `Nes::insert_coin`).
const VS_COIN_HOLD_FRAMES: u8 = 3;

/// What kind of image a byte buffer holds, told apart by its leading magic --
/// the same test the desktop's load path applies (`is_fds_image` and
/// `is_nsf_image` in `rustynes-frontend`'s `app.rs`), so a file that loads on
/// one host loads the same way on the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ImageKind {
    /// An iNES / NES 2.0 / UNIF cartridge (anything that is not the two below;
    /// the cartridge parser reports a malformed one).
    Cartridge,
    /// A Famicom Disk System disk: the fwNES header (`FDS\x1A`) or the
    /// headerless raw form, whose first side opens with the disk-info block
    /// signature `\x01*NINTENDO-HVC*`.
    Disk,
    /// An NSF music file: classic `NESM\x1A` or the chunked `NSFE` container.
    Nsf,
}

impl ImageKind {
    /// Classify `bytes` by magic. Never misfires on a cartridge: an iNES image
    /// opens with `NES\x1A`, which matches neither prefix.
    fn of(bytes: &[u8]) -> Self {
        if bytes.starts_with(b"FDS\x1A") || bytes.starts_with(b"\x01*NINTENDO-HVC*") {
            Self::Disk
        } else if bytes.starts_with(b"NESM\x1A") || bytes.starts_with(b"NSFE") {
            Self::Nsf
        } else {
            Self::Cartridge
        }
    }
}

/// Check that `bios` is an FDS BIOS by the one property the bridge can
/// verify: its size. Its contents are the user's own dump and are not
/// fingerprinted (a patched or translated BIOS is as valid as the original).
fn check_fds_bios(bios: &[u8]) -> Result<(), MobileError> {
    if bios.len() == FDS_BIOS_LEN {
        Ok(())
    } else {
        Err(MobileError::FdsBios {
            reason: format!(
                "the file is {} bytes; the FDS BIOS (disksys.rom) is exactly {FDS_BIOS_LEN}",
                bios.len()
            ),
        })
    }
}

/// A Vs. `DualSystem` cabinet held by the controller (v2.9.7, plan item 7).
///
/// ## Why the main console lives in `Inner::nes`, not here
///
/// Every one of the bridge's ~60 single-console methods reads `Inner::nes`:
/// ROM info, battery RAM, cheats, the debugger, the palette, audio. Rather
/// than branch each of them on "is this a cabinet", the cabinet's MAIN
/// console is kept in `Inner::nes` at rest, and [`DualSwap`] moves it into the
/// [`VsDualSystem`] only for the calls that need the pair (a frame, a
/// snapshot, a restore, a reset), then moves it back. So every
/// single-console method keeps working, on the main console, the one a
/// cabinet's left screen and speaker belong to; the SUB console never leaves
/// the cabinet. While at rest, the cabinet's own `main` slot holds a spare
/// console built from the same ROM, which never runs.
///
/// A swap moves `size_of::<Nes>()` bytes each way, 21,448 on x86-64 when
/// this was written (the framebuffer and the larger buffers are heap
/// allocations that move as pointers). Two such copies per frame are a few
/// microseconds against a cabinet frame of several milliseconds.
struct DualCabinet {
    /// The two consoles and their cross-wiring.
    system: Box<VsDualSystem>,
    /// The (decompressed, database-corrected) ROM, kept so a power cycle can
    /// rebuild the whole cabinet, wiring included, exactly as a fresh load
    /// does. Stored after `rustynes_gamedb::correct_rom`, so the rebuild sees
    /// the same header the load did.
    rom: Vec<u8>,
}

/// Moves the cabinet's main console out of `Inner::nes` and into the
/// [`VsDualSystem`] for the guard's lifetime (see [`DualCabinet`]). The
/// reverse move is in `Drop`, so it also runs when a panic unwinds out of a
/// frame: `contained_frame` then finds the real main console back in
/// `Inner::nes`, not the spare.
struct DualSwap<'a> {
    nes: &'a mut Nes,
    system: &'a mut VsDualSystem,
}

impl<'a> DualSwap<'a> {
    const fn new(nes: &'a mut Nes, system: &'a mut VsDualSystem) -> Self {
        core::mem::swap(nes, system.main_mut());
        Self { nes, system }
    }
}

impl Drop for DualSwap<'_> {
    fn drop(&mut self) {
        core::mem::swap(self.nes, self.system.main_mut());
    }
}

impl core::ops::Deref for DualSwap<'_> {
    type Target = VsDualSystem;
    fn deref(&self) -> &VsDualSystem {
        self.system
    }
}

impl core::ops::DerefMut for DualSwap<'_> {
    fn deref_mut(&mut self) -> &mut VsDualSystem {
        self.system
    }
}

/// A console built from a host buffer: the console the controller runs, and
/// the cabinet it belongs to when the image is a Vs. `DualSystem` board.
struct Built {
    nes: Nes,
    dual: Option<DualCabinet>,
    /// v3.7.0 — the Game Genie database keys of the image as the host passed
    /// it (decompressed, before `correct_rom` rewrites a header; see
    /// `extras::database_keys`).
    rom_crcs: [Option<u32>; 2],
    /// v3.7.0 — whether `rustynes_core::game_corrections` lists this image
    /// (the core turned its correction on at build).
    correction_listed: bool,
}

/// Build whatever `rom` holds (v2.9.7): a cartridge, an FDS disk (booted with
/// `fds_bios`), an NSF, or a Vs. `DualSystem` cabinet. The size cap and the
/// zip extraction apply to all of them, as before.
///
/// v2.9.8: a cartridge also gets the game database's load-time corrections,
/// through the two functions every platform calls -- `rustynes_gamedb::
/// correct_rom` rewrites the header before the core parses it, and
/// `correct_console` applies a hardwired-mirroring override to the built
/// console. Before v2.9.8 the bridge skipped both, so Android and iOS ran
/// every image with its dump's header: no mapper, submapper or region fix
/// (Seicross hung in its protection loop) and none of v2.9.8's NES 2.0 guard
/// or PAL / Dendy promotion. The database is the vendored table only; the
/// desktop's editable user overlay is never configured here. An FDS disk or an
/// NSF has no iNES header, so `correct_rom` leaves it alone. A cabinet gets the
/// header correction (its stored bytes are the corrected ones, so a power-cycle
/// rebuild sees them too) and the mirroring correction on both consoles
/// (`seat_cabinet`).
///
/// # Errors
/// [`MobileError::RomLoad`] for an oversized or unparseable image,
/// [`MobileError::MissingFdsBios`] for a disk with no BIOS set.
fn build_console(
    rom: Vec<u8>,
    fds_bios: Option<&[u8]>,
    sample_rate: u32,
) -> Result<Built, MobileError> {
    check_rom_size(&rom)?;
    let mut rom = decompress_rom(rom);
    let rom_crcs = extras::database_keys(&rom);
    let crc = rustynes_gamedb::correct_rom(&mut rom);
    let load_err = |e: rustynes_core::rustynes_mappers::RomError| MobileError::RomLoad {
        reason: e.to_string(),
    };
    let (mut nes, dual) = match ImageKind::of(&rom) {
        ImageKind::Nsf => (
            Nes::from_nsf_with_sample_rate(&rom, sample_rate).map_err(load_err)?,
            None,
        ),
        ImageKind::Disk => {
            let bios = fds_bios.ok_or(MobileError::MissingFdsBios)?;
            (
                Nes::from_disk_with_sample_rate(&rom, bios, sample_rate).map_err(load_err)?,
                None,
            )
        }
        ImageKind::Cartridge => {
            match Emu::from_rom_with_sample_rate(&rom, sample_rate).map_err(load_err)? {
                Emu::Single(mut nes) => {
                    if let Some(crc) = crc {
                        rustynes_gamedb::correct_console(&mut nes, crc);
                    }
                    (*nes, None)
                }
                Emu::Dual(system) => {
                    let (nes, system) = seat_cabinet(system, &rom, sample_rate)?;
                    (nes, Some(DualCabinet { system, rom }))
                }
            }
        }
    };
    // v3.8.2 (S3.1) — a new console records HD tiles; with no pack loaded, which
    // is how every load starts, nothing reads them.
    nes.set_hd_tile_telemetry(false);
    // v3.7.0 — the core switches a listed dump's correction on as it builds the
    // bus, so the freshly built console says whether this image is listed.
    let correction_listed = nes.coherent_midline_copy();
    Ok(Built {
        nes,
        dual,
        rom_crcs,
        correction_listed,
    })
}

/// Finish a freshly built cabinet: apply the Vs. database's PPU palette and
/// DIP bank to both consoles (as the desktop's cabinet path does, since a
/// dump's iNES 1.0 header carries neither), then take the main console out
/// for `Inner::nes`, leaving a never-run spare in its slot (see
/// [`DualCabinet`]).
fn seat_cabinet(
    mut system: Box<VsDualSystem>,
    rom: &[u8],
    sample_rate: u32,
) -> Result<(Nes, Box<VsDualSystem>), MobileError> {
    if let Some(entry) = rustynes_core::vs_db::lookup(system.main()) {
        let pair: [&mut Nes; 2] = system.split_mut().into();
        for console in pair {
            console.set_vs_ppu_type(entry.vs_ppu_type);
            console.set_vs_dip(entry.vs_dip);
        }
    }
    // v2.9.8 — the game database's mirroring correction on both consoles
    // (`rom` is already header-corrected), as the desktop's cabinet path does.
    if let Some(crc) = rustynes_gamedb::rom_crc32(rom) {
        let pair: [&mut Nes; 2] = system.split_mut().into();
        for console in pair {
            rustynes_gamedb::correct_console(console, crc);
        }
    }
    let mut nes =
        Nes::from_rom_with_sample_rate(rom, sample_rate).map_err(|e| MobileError::RomLoad {
            reason: e.to_string(),
        })?;
    // v3.8.2 (S3.1) — all three off before the swap, so none is ever seated
    // recording HD tiles. Nothing composites from the cabinet's own slots (the
    // spare and the sub); the main console follows `sync_hd_telemetry`.
    nes.set_hd_tile_telemetry(false);
    for console in <[&mut Nes; 2]>::from(system.split_mut()) {
        console.set_hd_tile_telemetry(false);
    }
    core::mem::swap(&mut nes, system.main_mut());
    Ok((nes, system))
}

/// Refuse a single-console feature while a cabinet is loaded.
fn refuse_on_cabinet(g: &Inner, what: &str) -> Result<(), MobileError> {
    if g.dual.is_some() {
        Err(MobileError::DualSystem {
            reason: format!("{what} runs on one console"),
        })
    } else {
        Ok(())
    }
}

/// v2.9.9 (NF-22) — run `f` on every loaded console: the single console, or
/// both consoles of a Vs. `DualSystem` cabinet. Between calls the cabinet's
/// MAIN console is the one seated in `g.nes` (see [`DualSwap`]), so the sub
/// is the only one reached through the cabinet. The palette and Four Score
/// setters used to write `g.nes` alone, so the two screens disagreed.
fn for_each_console(g: &mut Inner, mut f: impl FnMut(&mut Nes)) {
    f(&mut g.nes);
    if let Some(cab) = g.dual.as_mut() {
        f(cab.system.sub_mut());
    }
}

/// v2.9.9 (NF-18) — whether a netplay session owns the timeline: present,
/// connecting, or ended in an error not yet acknowledged with `np_leave`
/// (the same test [`NesController::np_is_active`] answers the host with).
const fn netplay_owns_timeline(g: &Inner) -> bool {
    g.netplay.is_some() || g.netplay_error.is_some()
}

/// v2.9.9 (NF-18) — whether a movie is recording or playing back.
const fn movie_owns_timeline(g: &Inner) -> bool {
    g.recorder.is_some() || g.playback.is_some()
}

/// v2.9.9 (NF-18) — why a Reset, a Power Cycle or a state load must not run
/// now, or `None` when it may.
///
/// A `.rnm` and a netplay session both carry controller input and nothing
/// else, so an action outside that stream breaks them: a recording no longer
/// replays, playback continues from a state it never recorded, and a netplay
/// peer desyncs (the action happens on this device only). The desktop has
/// refused these since v2.9.9 (`session_policy`) and refused movies under
/// netplay since v2.3.0; the bridge checked only for a cabinet or hardcore,
/// and neither host gated the calls.
const fn timeline_refusal(g: &Inner) -> Option<&'static str> {
    if movie_owns_timeline(g) {
        Some("a movie is recording or playing")
    } else if netplay_owns_timeline(g) {
        Some("a netplay session is active")
    } else {
        None
    }
}

/// v3.5.0 — why an FDS disk swap or a Vs. coin must not run now, or `None`.
///
/// The desktop's rule (`session_policy`, `TimelineAction::DiskSwap` /
/// `InsertCoin`): refused during a netplay session, which exchanges controller
/// input only, so the swap or the coin would happen on this device alone and
/// desync the peer (the coin is never released either: the frame loop that
/// counts it down is the session's); refused during playback, which drives the
/// machine from the movie; ALLOWED during a recording, which records both in
/// its input stream from `.rnm` format 7 (`T-MOVIE-INPUT-STREAM`). Until v3.5.0
/// the bridge asked nothing at all before either (found by the ora-movie
/// agent). The error variants are the existing ones (`Netplay`, `Movie`), so
/// the generated Kotlin / Swift error types do not change.
fn media_refusal(g: &Inner, what: &str) -> Result<(), MobileError> {
    if netplay_owns_timeline(g) {
        Err(MobileError::Netplay {
            reason: format!("{what} is refused during a netplay session (the peer would desync)"),
        })
    } else if g.playback.is_some() {
        Err(MobileError::Movie {
            reason: format!("{what} is refused while a movie plays back"),
        })
    } else {
        Ok(())
    }
}

/// v2.9.9 (NF-18) — refuse to start netplay while a movie records or plays
/// (the desktop's v2.3.0 rule). Uses the existing `Netplay` error, so the
/// generated Kotlin / Swift bindings are unchanged.
fn refuse_netplay_during_movie(g: &Inner) -> Result<(), MobileError> {
    if movie_owns_timeline(g) {
        Err(MobileError::Netplay {
            reason: "stop the movie before starting netplay".into(),
        })
    } else {
        Ok(())
    }
}

/// Run `f` on the loaded cabinet with its main console seated (see
/// [`DualSwap`]). `None` when no cabinet is loaded.
fn with_cabinet<T>(g: &mut Inner, f: impl FnOnce(&mut VsDualSystem) -> T) -> Option<T> {
    let Inner { nes, dual, .. } = g;
    let cabinet = dual.as_mut()?;
    let mut seated = DualSwap::new(nes, &mut cabinet.system);
    Some(f(&mut seated))
}

/// One cabinet frame (v2.9.7): the four host ports routed through the
/// cabinet (P1/P2 to the main console, P3/P4 to the sub), the coin latch
/// counted down, both consoles run in the core's soft lockstep, and the sub
/// console's audio drained and discarded. The host plays the main console's
/// speaker (it stays in `Inner::nes` and drains as before); the sub's samples
/// are synthesized all the same, and without the drain its buffer would grow
/// for as long as the cabinet runs. The drain goes through a fixed stack
/// buffer so the per-frame path allocates nothing, as the desktop's does.
///
/// Movie, Lua, `RetroAchievements` and HD-pack hooks are deliberately not
/// run: the entry points that start them refuse on a cabinet.
fn run_cabinet_frame(masks: &[AtomicU8; 4], g: &mut Inner) {
    let clear_coin = tick_coin(g);
    with_cabinet(g, |cab| {
        for (p, m) in masks.iter().enumerate() {
            cab.set_buttons(p, Buttons::from_bits_truncate(m.load(Ordering::Acquire)));
        }
        if clear_coin {
            cab.clear_coin();
        }
        cab.run_frame();
        let mut scratch = [0.0_f32; 1024];
        while cab.sub_mut().drain_audio_into(&mut scratch) == scratch.len() {}
    });
}

/// Count down a held coin insertion; `true` on the frame it must clear.
const fn tick_coin(g: &mut Inner) -> bool {
    if g.coin_frames == 0 {
        return false;
    }
    g.coin_frames -= 1;
    g.coin_frames == 0
}

/// v3.8.2 — an FDS game's disk from before a session took the console
/// ([`Inner::disk_held`]).
struct DiskHeld {
    /// [`rustynes_core::Nes::disk_image_bytes`] then.
    image: Vec<u8>,
    /// Whether the host had still to store it.
    dirty: bool,
    /// The console with the disk in it: the core has no way to put an image
    /// into a running console, but a snapshot carries it.
    console: Vec<u8>,
    /// A write of the game's that the session cut off, until the host is told
    /// ([`NesController::disk_save_refusal`]).
    lost: Option<&'static str>,
}

/// Mutable state behind the controller's lock.
// Four independent flags (three netplay status bits and `frozen`), each read
// on its own by a different caller; folding them into an enum would encode
// combinations that are all legal, so the lint's state-machine advice does
// not apply.
#[allow(clippy::struct_excessive_bools)]
struct Inner {
    nes: Nes,
    sample_rate: u32,
    /// Active TAS recording (`.rnm`), if any — captured each frame before the tick.
    recorder: Option<rustynes_core::MovieRecorder>,
    /// Active TAS playback: the loaded movie + the next frame index. While set,
    /// `run_frame` drives input from the movie instead of the host masks.
    playback: Option<(rustynes_core::Movie, usize)>,
    /// v2.9.8 — the player's emulation options as they were before a movie's
    /// were applied; put back by [`end_playback`] when playback ends. `None`
    /// whenever no movie is playing.
    playback_player_options: Option<rustynes_core::HardwareOptions>,
    /// v2.9.0 — the battery RAM as it stood when a movie session replaced it,
    /// which [`NesController::battery_ram`] reports instead of the live RAM
    /// until the next `load_rom`, or (v3.8.2) the power cycle that gives the
    /// game its own save back once the session has ended. A power-on movie starts from cleared save RAM
    /// and playback loads the movie's own; the host writes `battery_ram` to the
    /// `.sav` whenever it differs from its last write, so without this the
    /// movie's RAM -- zeros, for a power-on movie -- replaced the player's
    /// save (Copilot on #561; the desktop's `EmuCore::start_sandboxed_session` is
    /// the same rule).
    battery_held: Option<Vec<u8>>,
    /// v3.8.3 — a Datach game's own save as it begins: the adapter's memory as the file
    /// has it, which stays there unchanged ([`NesController::battery_ram`]). Empty for
    /// every other game.
    own_head: Vec<u8>,
    /// v3.8.3 — the session with the Datach's memory, once
    /// [`NesController::open_main_unit`] has begun it.
    main_unit: Option<MainUnit>,
    /// Why a save of an earlier version, longer than this one writes, could not be copied
    /// (v3.8.3). It is not loaded then.
    longer_not_kept: Option<String>,
    /// v3.8.4 — whether the player has the four-player adapter plugged in, while a match
    /// has it as it needs ([`settle_player`]). Without this it stayed as the match had it,
    /// and the next match was refused for "different emulation settings".
    four_score_held: Option<bool>,
    /// v3.8.2 — the same for an FDS game, whose save is its disk: what
    /// [`NesController::disk_image_bytes`], `disk_is_dirty` and
    /// `clear_disk_dirty` answer from while a session has the console. Until
    /// v3.8.2 only the cartridge's battery was held here, so a movie played on
    /// a disk game had its disk writes stored over the player's (the desktop
    /// had the same defect until v2.9.9, NF-16).
    disk_held: Option<DiskHeld>,
    /// v3.8.3 — sound that is due before the console's own: it was taken out of it while a
    /// state was looked at (`resume.rs`).
    audio_kept: Vec<f32>,
    /// v3.8.2 — the mirroring override the game was loaded with: the database's
    /// correction, or none. Four screens given by the player go back to it
    /// ([`NesController::set_four_screens`]). Whether they are on is read off the
    /// console, since a loaded state brings its own override.
    mirroring_at_load: Option<rustynes_core::rustynes_mappers::Mirroring>,
    /// Active HD-pack compositor (v1.8.5), if a pack is loaded. `composite_hd_frame`
    /// runs it over the current frame's snapshots.
    hd_pack: Option<rustynes_hdpack::hdpack::HdCompositor>,
    /// Active Lua script (v1.8.6), if loaded — its `on_frame` callback runs each
    /// frame after the tick (sandboxed; gated writes; no io/os/net).
    script: Option<rustynes_script::ScriptEngine>,
    /// Active `RetroAchievements` session (v1.8.6), created lazily on the first
    /// `ra_*` call. **Unlike** `script`/`hd_pack`/movie state, this is NOT
    /// cleared by `load_rom`: the RA login persists across ROM swaps (a fresh
    /// ROM re-identifies via `ra_load_game`). Native-only; the bridge is never a
    /// wasm target so it is always compiled.
    ra: Option<rustynes_ra::RaSession>,
    /// v3.8.2 — the game last given to [`NesController::ra_load_game`], for the next
    /// login: one that fails, or that is another account's, unloads it. Held here so
    /// that no app has to notice. Gone with the game.
    ra_game: Option<(Vec<u8>, [u8; 32])>,
    /// v3.8.2 — the player's Game Genie codes, by address, while the console may not
    /// have them ([`codes_must_wait`]). `None` when it has them.
    codes_waiting: Option<BTreeMap<u16, GenieCode>>,
    /// v3.8.2 — where the console was when it was powered on ([`moment`]). While it
    /// is there still, nobody has played the game. `None` once its RAM was edited.
    power_on: Option<(u64, u64)>,
    /// Active direct-IP / LAN netplay session (v1.8.6), if any. **Cleared by
    /// `load_rom`** (like `script`/`hd_pack`/movie state — a ROM swap ends any
    /// session, the same way the desktop tears down on ROM change). `None` means
    /// single-player; the host loop runs `run_frame` instead of
    /// `np_advance_frame`.
    netplay: Option<NetplaySession>,
    /// Persisted netplay status fields that outlive a single tick or the live
    /// session object (v1.8.6): the terminal error/desync message, a sticky
    /// desync flag, and the most-recent-tick stall flag, all for
    /// [`NesController::np_status`]. Reset when a session starts / on `np_leave`.
    netplay_error: Option<String>,
    netplay_desync: bool,
    netplay_last_stalled: bool,
    /// v3.8.2 — ticks in a row on which the match stood still ([`NP_SILENT_TICKS`]).
    netplay_stalled_ticks: u32,
    /// v3.7.0 (`T-NETPLAY-DESYNC-FORENSICS`) — opt the next session into
    /// desync forensics ([`NesController::np_set_desync_forensics`]).
    netplay_forensics: bool,
    /// v3.7.0 — a session that ended in a desync with forensics on, kept so
    /// [`NesController::np_forensics`] can finish the exchange, and when it
    /// ended. Dropped on `np_leave`, when a session starts, and (v3.7.1,
    /// `T-MOBILE-FORENSICS-DEADLINE`) once [`rustynes_netplay::FORENSICS_DEADLINE`]
    /// passes with no report: a peer that never opted in never answers, and
    /// until then the bridge held the session, its UDP socket and its forensic
    /// buffers for good.
    netplay_ended: Option<(Box<RollbackSession<SessionTransport>>, std::time::Instant)>,
    /// v3.8.3 — the port that `netplay` or `netplay_ended` was opened on by
    /// [`NesController::np_host`], or 0 if another way began that session. The next one
    /// hosted may want the same port, and then the session on it has to go first.
    netplay_port: u16,
    /// Sticky flag: the live session fell back to a TURN relay (symmetric NAT),
    /// so gameplay rides the relay rather than a direct / hole-punched socket
    /// (v1.8.7). Set when `np_tick_negotiating` hands a relayed connection off;
    /// surfaced via [`NpStatus::relayed`]. Reset when a session starts / on
    /// `np_leave` (it outlives the `NatConnect` object, which is consumed at
    /// hand-off, so it cannot be re-derived from the live session later).
    netplay_relayed: bool,
    /// Drainable host-facing warnings (v2.0.1 Timebase re-port). Currently the sole
    /// producer is [`NesController::movie_play`]: a `.rnm` recorded on a pre-v2.0.0
    /// "Timebase" build replays its recorded *input* faithfully, but exact
    /// framebuffer/audio reproduction is not guaranteed across the engine-timebase
    /// boundary (ADR 0028). The host drains this via
    /// [`NesController::drain_warnings`] and surfaces it (a toast / log line),
    /// mirroring the desktop + wasm frontends' identical movie-load warning. This is
    /// pure host-shell wiring — the deterministic core never reads it.
    ///
    /// v2.0.3: stores machine-readable [`HostWarning`] codes rather than pre-baked
    /// English so hosts can localize; the legacy [`NesController::drain_warnings`] maps
    /// each code back through [`HostWarning::message`] for byte-identical output.
    warnings: Vec<HostWarning>,
    /// v2.7.4 — set when a panic poisoned the lock (see [`NesController::lock`]).
    /// A frozen machine runs no further emulated cycle: the frame paths return
    /// the last picture instead, because the panic may have left the core
    /// half-way through an update and emulating on from there could, for
    /// instance, let a confused game overwrite its own battery save. Cleared by
    /// a fresh start -- a new ROM, a power cycle, or a loaded save state.
    frozen: bool,
    /// v2.9.7 — the Famicom Disk System BIOS the host supplied, if any
    /// (validated at 8 KiB). Kept across `load_rom`, so the host sets it once
    /// and every later disk boots with it; a cartridge or NSF ignores it.
    fds_bios: Option<Vec<u8>>,
    /// v2.9.7 — the Vs. `DualSystem` cabinet, when the loaded ROM is one.
    /// `nes` then holds the cabinet's MAIN console (see [`DualCabinet`]).
    /// Cleared by a `load_rom` of anything else.
    dual: Option<DualCabinet>,
    /// v2.9.7 — frames left before a Vs. coin insertion clears (see
    /// [`VS_COIN_HOLD_FRAMES`]); 0 when no coin is held.
    coin_frames: u8,
    /// v3.7.0 — the 20-band output equalizer (`extras`). Kept across
    /// `load_rom`, re-voiced there for the new sample rate.
    eq: extras::EqState,
    /// v3.7.0 — the loaded image's Game Genie database keys (`extras`).
    rom_crcs: [Option<u32>; 2],
    /// v3.7.0 (`T-MOBILE-GAME-CORRECTIONS`) — whether the loaded image is one
    /// `rustynes_core::game_corrections` lists.
    correction_listed: bool,
    /// v3.7.0 — the player's "show the hardware's picture" setting (the
    /// desktop's `disable_game_corrections`). Kept across `load_rom`.
    corrections_disabled: bool,
    /// v3.8.2 (`T-MOBILE-CHIP-REVISIONS`) — the player's chip revisions, kept
    /// across `load_rom`: the late 2A03's repeated sample fetch, and the MMC5A.
    late_2a03: bool,
    mmc5a: bool,
}

/// The handle the mobile shells drive the emulator through.
///
/// Cheap to share (`Arc`); every method is internally synchronised so the UI
/// thread (input/lifecycle) and the native emulation thread can both hold the
/// same instance. This is the Android/iOS analogue of the desktop
/// `Arc<Mutex<EmuCore>>` handle.
#[derive(uniffi::Object)]
pub struct NesController {
    inner: Mutex<Inner>,
    /// v2.7.4 (frontend audit MOB-01) — the per-port controller masks, OUTSIDE
    /// the lock. Touch and gamepad events arrive on the UI thread at up to
    /// 240 Hz; when these lived in [`Inner`], every one waited for `inner`,
    /// which `run_frame` holds for a whole frame (and a netplay rollback, a Lua
    /// callback, a `RetroAchievements` evaluation). Input now writes these
    /// atomics without locking, and each frame latches them into the core just
    /// before it runs ([`Self::latch_input`]) -- the same point at which a
    /// `set_buttons` that waited for the lock used to land, so the emulated
    /// input timing is unchanged.
    masks: [AtomicU8; 4],
    /// v3.8.3: held while this controller reads or writes the file of the Datach's memory,
    /// and taken before `inner`. Without it, of two stores at once the one that had copied
    /// the memory first could write last.
    main_unit_file: Mutex<()>,
}

impl NesController {
    fn store_main_unit_by(
        &self,
        write: impl Fn(&std::path::Path, &[u8]) -> std::io::Result<()>,
    ) -> Option<String> {
        // The copy is made in here as well: whoever comes later has the newer memory.
        let _one = lock_file(&self.main_unit_file);
        let (unit, main) = {
            let g = self.lock();
            let unit = g.main_unit.clone()?;
            let ram = g
                .battery_held
                .as_deref()
                .unwrap_or_else(|| g.nes.save_data());
            let main = ram[..g.own_head.len()].to_vec();
            drop(g);
            (unit, main)
        };
        if !unit.due(&main) {
            return None;
        }
        // With the console released: it plays on while the file is written.
        let done = unit.store(&main, write);
        // Of the session it was, which another cartridge can have ended meanwhile.
        let mut g = self.lock();
        if let Some(now) = g.main_unit.as_mut() {
            now.stored(&unit, &main, done.is_ok());
        }
        drop(g);
        done.err().map(|e| shared_save::trouble(&e))
    }

    /// v2.9.0 — what [`Inner::battery_held`] should hold for the current
    /// cartridge: a copy of its battery RAM, or `None` without a battery.
    fn held_battery(g: &Inner) -> Option<Vec<u8>> {
        g.nes.has_battery().then(|| g.nes.save_data().to_vec())
    }

    /// v3.8.2 — what [`Inner::disk_held`] should hold for the current game: its
    /// disk as it stands, or `None` for a game without one.
    ///
    /// Changes nothing: the session may yet be refused, and then a write under way
    /// is not lost. So the refusal is asked for, and put back as if it had not been.
    fn held_disk(g: &mut Inner) -> Option<DiskHeld> {
        (g.nes.disk_side_count() != 0).then(|| {
            let mut console = Vec::new();
            g.nes.snapshot_core_into_slim(&mut console);
            let told = g.nes.disk_refusal();
            let lost = g.nes.take_last_disk_save_refusal();
            g.nes.set_disk_refusal(told);
            DiskHeld {
                image: g.nes.disk_image_bytes(),
                dirty: g.nes.disk_is_dirty(),
                console,
                lost,
            }
        })
    }

    /// v2.9.0 — start holding the save for a session, unless one is already
    /// held (a second session must not hold the first one's).
    fn hold_saves(g: &mut Inner) {
        if g.battery_held.is_none() {
            g.battery_held = Self::held_battery(g);
        }
        if g.disk_held.is_none() {
            g.disk_held = Self::held_disk(g);
        }
    }

    /// v3.8.2 — power-cycle a single console, and give the game its own save
    /// back if a session that has ended left it with another's. The caller has
    /// refused a session that still runs.
    ///
    /// Not sooner than a power cycle: after a movie the game runs on in the
    /// movie's progress, and its next save would write that over the player's
    /// (the desktop's `EmuCore::power_cycle_console` is the same rule).
    fn power_cycle_single(g: &mut Inner) {
        // The disk, first: a power cycle leaves it in the drive as it is. The
        // console's own snapshot always restores; if it did not, the save
        // would stay held, which loses nothing.
        let held = g.battery_held.is_some() || g.disk_held.is_some();
        let disk_back = match &g.disk_held {
            Some(held) => g.nes.restore(&held.console).is_ok(),
            None => true,
        };
        g.nes.power_cycle();
        if disk_back && let Some(held) = g.disk_held.take() {
            // Still to be stored only if it was when the session began.
            if held.dirty {
                g.nes.mark_disk_dirty();
            } else {
                g.nes.clear_disk_dirty();
            }
        }
        // The battery, second: a power cycle keeps the RAM it finds.
        if let Some(held) = g.battery_held.take()
            && !g.nes.load_save_data(&held)
        {
            g.battery_held = Some(held);
        }
        if held {
            // A step back would lead into the session, and bring its save.
            g.nes.rewind_clear();
        }
    }

    /// Lock the inner state, recovering from a poisoned mutex so a panic on one
    /// call can never wedge the whole FFI surface.
    ///
    /// v2.7.4 (frontend audit MOB-07) — recovery is no longer silent. Poisoning
    /// became reachable in v2.7.4: the mobile libraries now unwind (MOB-03), so
    /// a panic inside a method holding this lock is caught by `UniFFI` and
    /// leaves `Inner` possibly half-updated. The recovery therefore ends any
    /// netplay session (its peers are simulating a game this one may have left
    /// mid-frame, so the session cannot be trusted), queues
    /// [`HostWarning::RecoveredFromInternalError`] for the host, and clears the
    /// poison so it happens once per panic. It does NOT power-cycle: that would
    /// silently throw away the player's unsaved progress, where a warning lets
    /// them decide.
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|poisoned| {
            let mut g = poisoned.into_inner();
            self.inner.clear_poison();
            if g.netplay.take().is_some() || g.netplay_error.is_some() {
                g.netplay_error = Some("session ended after an internal error".into());
                g.netplay_last_stalled = true;
            }
            g.warnings.push(HostWarning::RecoveredFromInternalError);
            g.frozen = true;
            g
        })
    }

    /// Copy the host's current masks into the core (MOB-01). Called under the
    /// lock, before a frame runs.
    fn latch_input(&self, g: &mut Inner) {
        for (p, m) in self.masks.iter().enumerate() {
            g.nes
                .set_buttons(p, Buttons::from_bits_truncate(m.load(Ordering::Acquire)));
        }
    }

    /// Run a frame path with its panics contained here, not in the bindings
    /// (v2.7.4). The frame methods are not throwing methods in the generated
    /// Kotlin and Swift, so a panic that reached `UniFFI`'s own guard came out
    /// as `try!` in Swift, which aborts the app, and as an `InternalException`
    /// the Android frame loop does not catch. Here the panic unwinds out of
    /// `body`, dropping the guard and so poisoning the lock; taking the lock
    /// again runs the MOB-07 recovery, which ends netplay, warns the host once
    /// and freezes the machine; then `frozen` answers for the frame instead.
    /// A frozen machine takes the same `frozen` path without running `body`.
    ///
    /// Only the frame paths are wrapped: they are the calls that execute
    /// emulated cycles, and the ones a host makes sixty times a second, so the
    /// ones where a core defect surfaces. Other methods keep `UniFFI`'s guard.
    /// v2.9.2 (audit AUD-11) adds the one per-frame call that runs no cycle,
    /// [`Self::composite_hd_frame`]: it too is made every frame, and it walks
    /// user-supplied HD-pack data.
    fn contained_frame<T>(
        &self,
        body: impl FnOnce(&Self, &mut Inner) -> T,
        frozen: impl FnOnce(&mut Inner) -> T,
    ) -> T {
        let ran = catch_ffi_panic(|| {
            let mut g = self.lock();
            if g.frozen {
                return None;
            }
            let value = body(self, &mut g);
            drop(g);
            Some(value)
        });
        match ran {
            Ok(Some(value)) => value,
            Ok(None) => frozen(&mut self.lock()),
            Err(msg) => {
                // The bridge has no logger (the shims own theirs); stderr
                // reaches the Xcode console, and the host shows the warning.
                eprintln!("rustynes-mobile: a frame panicked; the machine is frozen: {msg}");
                frozen(&mut self.lock())
            }
        }
    }

    /// The body of one frame, shared by [`Self::run_frame`] and
    /// [`Self::step_frame`]: a cabinet runs its own frame (v2.9.7, see
    /// [`run_cabinet_frame`]); a single console latches input, runs the movie
    /// hook, the frame, and the Lua and `RetroAchievements` hooks, as before,
    /// and counts down a held Vs. coin.
    fn tick_frame(&self, g: &mut Inner) {
        settle_player(g);
        if g.dual.is_some() {
            run_cabinet_frame(&self.masks, g);
            return;
        }
        self.latch_input(g);
        if tick_coin(g) {
            g.nes.clear_coin();
        }
        enforce_hardcore(g);
        pre_tick_movie(g);
        let playing = g.playback.is_some();
        // v3.4.0 — a recording re-applies the Game Genie codes it captured in
        // the hook above, so hardcore removes them again here, after it and
        // before the frame (CodeRabbit on #613).
        drop_hardcore_codes(g);
        #[cfg(test)]
        injected_frame_fault();
        let _ = g.nes.run_frame();
        if playing {
            end_playback_if_over(g);
        }
        post_frame_script(g);
        post_frame_ra(g);
    }

    /// Clear every port's mask (a new cartridge starts with nothing held).
    fn clear_input(&self) {
        for m in &self.masks {
            m.store(0, Ordering::Release);
        }
    }

    /// The loaded ROM's SHA-256 (the foreign-movie-import stamp / netplay
    /// handshake key). Not part of the FFI surface — a private helper for the
    /// `movie_import_*` methods.
    fn rom_sha256(&self) -> [u8; 32] {
        let g = self.lock();
        let sha = *g.nes.rom_sha256();
        drop(g);
        sha
    }
}

#[uniffi::export]
impl NesController {
    /// Construct a controller from a ROM buffer at the given host sample rate
    /// (Hz). Pass [`DEFAULT_SAMPLE_RATE`] when unsure.
    ///
    /// The buffer's leading magic picks the loader, as on the desktop: an
    /// iNES / NES 2.0 / UNIF cartridge (a Vs. `DualSystem` board becomes a
    /// two-console cabinet, see [`Self::is_dual_system`]), an NSF / `NSFe` music
    /// file (v2.9.7), or a Famicom Disk System disk (v2.9.7), which needs the
    /// BIOS: construct a disk through [`Self::new_with_fds_bios`]. A `.zip` is
    /// unpacked first.
    ///
    /// # Errors
    /// [`MobileError::RomLoad`] if the bytes are not a loadable image;
    /// [`MobileError::MissingFdsBios`] for an FDS disk (this constructor has
    /// no BIOS to boot it with).
    #[uniffi::constructor]
    pub fn new(rom: Vec<u8>, sample_rate: u32) -> Result<Arc<Self>, MobileError> {
        Self::new_with_fds_bios(rom, None, sample_rate)
    }

    /// v2.9.7 — construct a controller as [`Self::new`] does, with the host's
    /// Famicom Disk System BIOS (`disksys.rom`, 8 KiB) available for an FDS
    /// disk. The BIOS is kept, so a later [`Self::load_rom`] of another disk
    /// boots with it too. `None` is exactly [`Self::new`].
    ///
    /// Hosts that store the BIOS once (a file in app storage, chosen by the
    /// user) pass it here on every load; a cartridge or NSF ignores it.
    ///
    /// # Errors
    /// [`MobileError::FdsBios`] if `fds_bios` is not 8 KiB (checked first,
    /// whatever `rom` is); otherwise as [`Self::new`], with
    /// [`MobileError::MissingFdsBios`] only when `fds_bios` is `None`.
    #[uniffi::constructor]
    pub fn new_with_fds_bios(
        rom: Vec<u8>,
        fds_bios: Option<Vec<u8>>,
        sample_rate: u32,
    ) -> Result<Arc<Self>, MobileError> {
        if let Some(bios) = fds_bios.as_deref() {
            check_fds_bios(bios)?;
        }
        let Built {
            nes,
            dual,
            rom_crcs,
            correction_listed,
        } = build_console(rom, fds_bios.as_deref(), sample_rate)?;
        let power_on = Some(moment(&nes));
        Ok(Arc::new(Self {
            masks: [const { AtomicU8::new(0) }; 4],
            main_unit_file: Mutex::new(()),
            inner: Mutex::new(Inner {
                mirroring_at_load: nes.mirroring_override(),
                own_head: nes.save_data()[..nes.shared_save_len()].to_vec(),
                nes,
                fds_bios,
                dual,
                coin_frames: 0,
                sample_rate,
                recorder: None,
                playback: None,
                playback_player_options: None,
                battery_held: None,
                main_unit: None,
                longer_not_kept: None,
                four_score_held: None,
                disk_held: None,
                audio_kept: Vec::new(),
                hd_pack: None,
                script: None,
                ra: None,
                ra_game: None,
                codes_waiting: None,
                power_on,
                netplay: None,
                netplay_error: None,
                netplay_desync: false,
                netplay_forensics: false,
                netplay_ended: None,
                netplay_port: 0,
                netplay_last_stalled: false,
                netplay_stalled_ticks: 0,
                netplay_relayed: false,
                warnings: Vec::new(),
                frozen: false,
                eq: extras::EqState::FLAT,
                rom_crcs,
                correction_listed,
                corrections_disabled: false,
                late_2a03: false,
                mmc5a: false,
            }),
        }))
    }

    /// Replace the loaded image in place, resetting per-port input. Accepts
    /// everything [`Self::new`] does; an FDS disk boots with the BIOS set by
    /// [`Self::set_fds_bios`] or [`Self::new_with_fds_bios`]. Loading anything
    /// but a cabinet ends cabinet mode.
    ///
    /// # Errors
    /// [`MobileError::RomLoad`] if `rom` is not a loadable image;
    /// [`MobileError::MissingFdsBios`] for a disk when no BIOS is set. The
    /// running game is untouched on any error.
    pub fn load_rom(&self, rom: Vec<u8>, sample_rate: u32) -> Result<(), MobileError> {
        // Copy the BIOS out rather than build under the lock: parsing (and a
        // zip inflate) must not hold up the frame thread.
        let bios = self.lock().fds_bios.clone();
        let Built {
            nes,
            dual,
            rom_crcs,
            correction_listed,
        } = build_console(rom, bios.as_deref(), sample_rate)?;
        let mut g = self.lock();
        g.mirroring_at_load = nes.mirroring_override();
        g.nes = nes;
        g.dual = dual;
        g.rom_crcs = rom_crcs;
        g.correction_listed = correction_listed;
        g.coin_frames = 0;
        g.frozen = false;
        self.clear_input();
        g.sample_rate = sample_rate;
        // A new cartridge invalidates any in-flight movie + HD-pack + script.
        // The new machine is built from the player's settings, so there are
        // no options to restore.
        g.recorder = None;
        g.playback = None;
        g.playback_player_options = None;
        g.battery_held = None;
        g.own_head = g.nes.save_data()[..g.nes.shared_save_len()].to_vec();
        g.main_unit = None;
        // Of the last cartridge's save (v3.8.4).
        g.longer_not_kept = None;
        g.disk_held = None;
        g.audio_kept.clear();
        g.hd_pack = None;
        g.script = None;
        // A new cartridge ends any in-flight netplay session (the peers would
        // be running a different ROM now — the handshake guards on rom_hash).
        g.netplay = None;
        g.netplay_error = None;
        g.netplay_desync = false;
        g.netplay_last_stalled = false;
        g.netplay_relayed = false;
        g.netplay_port = 0;
        // Nor is the report of a match in the game before one of this game's.
        g.netplay_ended = None;
        // Drop any undrained warnings from the previous cartridge (they refer to a
        // movie that is no longer loaded).
        g.warnings.clear();
        // The RA session is deliberately preserved across ROM swaps (the login
        // outlives a single game) — just unload the previous game's achievement
        // set; a fresh `ra_load_game` from the host re-identifies the new ROM.
        if let Some(ra) = g.ra.as_mut() {
            ra.unload_game();
        }
        // v3.7.0 — the player's EQ re-voiced for this rate (its history
        // cleared), and the player's correction setting on the new console.
        g.eq.revoice(sample_rate);
        extras::sync_idle_corrections(&mut g);
        extras::sync_idle_chips(&mut g);
        g.ra_game = None;
        g.codes_waiting = None;
        g.power_on = Some(moment(&g.nes));
        start_ra_hardcore_if_due(&mut g);
        drop(g);
        Ok(())
    }

    /// Run one full frame and return a freshly-allocated copy of the RGBA8
    /// framebuffer (`FRAME_WIDTH * FRAME_HEIGHT * 4` bytes).
    ///
    /// The native hot path borrows the framebuffer pointer directly instead of
    /// copying; this owned-`Vec` form is the typed-surface convenience.
    ///
    /// On a Vs. `DualSystem` cabinet this runs both consoles and returns the
    /// MAIN (left) screen; [`Self::sub_framebuffer`] reads the right one.
    pub fn run_frame(&self) -> Vec<u8> {
        self.contained_frame(
            |this, g| {
                this.tick_frame(g);
                g.nes.framebuffer().to_vec()
            },
            |g| g.nes.framebuffer().to_vec(),
        )
    }

    /// The picture as it stands, in the format of [`Self::run_frame`], without running
    /// a frame (v3.8.3). For a netplay session, whose [`Self::np_advance_frame`]
    /// returns none: until v3.8.3 each app coloured that picture itself, from a table
    /// of its own, and lost the player's palette (Android) or the colour emphasis
    /// (iOS) in a match.
    pub fn framebuffer_bytes(&self) -> Vec<u8> {
        self.lock().nes.framebuffer().to_vec()
    }

    /// Run one frame and discard the framebuffer copy — for callers that read
    /// the framebuffer through the native surface path and only need the tick.
    pub fn step_frame(&self) {
        self.contained_frame(Self::tick_frame, |_| ());
    }

    /// Drain the audio samples produced since the last call (interleaved mono
    /// `f32`, host sample rate). The resampler/DRC lives in the platform host.
    ///
    /// v3.7.0: the player's 20-band equalizer runs on these samples
    /// ([`Self::set_equalizer_gains`]); flat (the default) it does not run.
    pub fn drain_audio(&self) -> Vec<f32> {
        let mut g = self.lock();
        let mut samples = std::mem::take(&mut g.audio_kept);
        samples.append(&mut g.nes.drain_audio());
        g.eq.process(&mut samples);
        drop(g);
        samples
    }

    /// Drain the same audio as little-endian `f32` **bytes** (4 per sample).
    ///
    /// `UniFFI` marshals `Vec<u8>` as a single `ByteArray` (one bulk copy, no
    /// per-element boxing), so the Android sink writes it straight to a
    /// `PCM_FLOAT` `AudioTrack` — the allocation-light per-frame hot path, vs
    /// [`Self::drain_audio`]'s boxed `List<Float>`. Identical samples, just a
    /// cheaper transport; the determinism contract (timing-only) is untouched.
    pub fn drain_audio_bytes(&self) -> Vec<u8> {
        let samples = self.drain_audio();
        let mut out = Vec::with_capacity(samples.len() * 4);
        for s in &samples {
            out.extend_from_slice(&s.to_le_bytes());
        }
        out
    }

    /// Set the entire 8-bit controller mask for `port` (`0..=3`). Bit order
    /// matches [`Buttons`]: A, B, Select, Start, Up, Down, Left, Right.
    ///
    /// # Errors
    /// Returns [`MobileError::InvalidPort`] if `port > 3`.
    pub fn set_buttons(&self, port: u32, mask: u8) -> Result<(), MobileError> {
        let p = port_index(port)?;
        // Lock-free (MOB-01): latched into the core at the next frame.
        self.masks[p].store(mask, Ordering::Release);
        Ok(())
    }

    /// Press or release a single button on `port` (`0..=3`), preserving the
    /// other buttons' state. Convenience over [`Self::set_buttons`] for touch /
    /// key event handlers.
    ///
    /// # Errors
    /// Returns [`MobileError::InvalidPort`] if `port > 3`.
    pub fn set_button(
        &self,
        port: u32,
        button: NesButton,
        pressed: bool,
    ) -> Result<(), MobileError> {
        let p = port_index(port)?;
        // Lock-free (MOB-01). One atomic read-modify-write per edge, so a
        // press and a release racing on two threads cannot lose either bit.
        let bit = button.bit().bits();
        if pressed {
            self.masks[p].fetch_or(bit, Ordering::AcqRel);
        } else {
            self.masks[p].fetch_and(!bit, Ordering::AcqRel);
        }
        Ok(())
    }

    /// The current 8-bit controller mask for `port` (`0..=3`).
    ///
    /// # Errors
    /// Returns [`MobileError::InvalidPort`] if `port > 3`.
    pub fn buttons(&self, port: u32) -> Result<u8, MobileError> {
        let p = port_index(port)?;
        Ok(self.masks[p].load(Ordering::Acquire))
    }

    /// Enable/disable the Four Score adapter (4-controller multiplexer).
    pub fn set_four_score(&self, enabled: bool) {
        let mut g = self.lock();
        // A match has the adapter as its number of players asks (v3.8.4); this is for
        // after it.
        if let Some(players_own) = g.four_score_held.as_mut() {
            *players_own = enabled;
        } else {
            // v2.9.9 (NF-22) — both consoles of a cabinet.
            for_each_console(&mut g, |nes| nes.set_four_score(enabled));
        }
    }

    /// Soft-reset (the front-panel Reset button); preserves power-on alignment.
    /// On a cabinet both consoles reset.
    ///
    /// v2.9.9 (NF-18): a no-op while a movie or a netplay session owns the
    /// timeline (see `timeline_refusal`); the call returns nothing, so the
    /// host learns of it only by the console not resetting, and should grey
    /// the control the same way.
    pub fn reset(&self) {
        let mut g = self.lock();
        if timeline_refusal(&g).is_some() {
            return;
        }
        let cabinet = with_cabinet(&mut g, |cab| {
            cab.main_mut().reset();
            cab.sub_mut().reset();
        });
        if cabinet.is_none() {
            g.nes.reset();
        }
    }

    /// Cold power-cycle (re-randomises power-on state from the seeded PRNG).
    ///
    /// v2.9.7: a cabinet is rebuilt from its ROM, both consoles and the
    /// cross-wiring together, so it powers on exactly as a fresh load does
    /// (cycling each console alone would leave the wiring's latches as they
    /// were). The rebuild re-parses a ROM that already parsed once; should it
    /// fail anyway, the cabinet power-cycles in place
    /// (`VsDualSystem::power_cycle`, v2.9.8, which re-wires the pair).
    ///
    /// v2.9.9 (NF-18): a no-op while a movie or a netplay session owns the
    /// timeline, as [`Self::reset`] is.
    ///
    /// v3.8.2: once such a session has ended, this also gives the game its own
    /// save back (battery RAM or disk), and saving goes on from there.
    pub fn power_cycle(&self) {
        let mut g = self.lock();
        if timeline_refusal(&g).is_some() {
            return;
        }
        let sample_rate = g.sample_rate;
        let rebuilt = g.dual.as_ref().map(|cab| {
            Emu::from_rom_with_sample_rate(&cab.rom, sample_rate)
                .ok()
                .and_then(|emu| match emu {
                    Emu::Dual(system) => seat_cabinet(system, &cab.rom, sample_rate).ok(),
                    Emu::Single(_) => None,
                })
        });
        match rebuilt {
            Some(Some((nes, system))) => {
                // v2.9.9 (NF-22) — the rebuild boots both consoles from the
                // ROM, which drops the host's palette and Four Score choice;
                // carry them over from the outgoing main console.
                let palette = g.nes.custom_palette();
                let four_score = g.nes.four_score();
                g.nes = nes;
                sync_hd_telemetry(&mut g);
                if let Some(cab) = g.dual.as_mut() {
                    cab.system = system;
                }
                for_each_console(&mut g, |nes| {
                    nes.set_custom_palette(palette);
                    nes.set_four_score(four_score);
                });
            }
            // v2.9.8: the fallback cycles the cabinet as a whole, which
            // re-wires the pair. Cycling the two consoles one by one (what
            // this did until v2.9.8) dropped the wiring their mappers carry,
            // so the sub ran the main's program.
            Some(None) => {
                with_cabinet(&mut g, VsDualSystem::power_cycle);
            }
            None => Self::power_cycle_single(&mut g),
        }
        g.coin_frames = 0;
        g.frozen = false;
        g.power_on = Some(moment(&g.nes));
        start_ra_hardcore_if_due(&mut g);
        drop(g);
    }

    /// Encode the entire emulator state into a `.rns` save-state blob. The blob
    /// is platform-independent — it loads on desktop, Android, and iOS alike.
    ///
    /// v2.9.7: on a Vs. `DualSystem` cabinet the blob is the core's `RVSD`
    /// container, both consoles and the wiring's latches in one blob (the
    /// same one the libretro core's cabinet serializes). It restores only
    /// into a cabinet, and a single console's `.rns` does not restore into one.
    pub fn save_state(&self) -> Vec<u8> {
        let mut g = self.lock();
        with_cabinet(&mut g, |cab| cab.snapshot()).unwrap_or_else(|| g.nes.snapshot())
    }

    /// Restore emulator state from a `.rns` blob produced by [`Self::save_state`]
    /// (on any platform).
    ///
    /// # Errors
    /// Returns [`MobileError::SaveState`] if the blob is malformed or was
    /// produced by a different ROM. Returns [`MobileError::HardcoreBlocked`] if a
    /// hardcore `RetroAchievements` session is active (loading a state is the
    /// loosely-cheating affordance hardcore forbids; `save_state` stays allowed).
    pub fn load_state(&self, data: Vec<u8>) -> Result<(), MobileError> {
        resume::load(self, &data, &|_, _| true).map(drop)
    }

    /// v2.7.4 (frontend audit MOB-05) — whether the cartridge's header sets
    /// the battery bit, i.e. whether its save RAM is an in-game save to keep.
    ///
    /// The save RAM slice is not the question: NROM, MMC1 and MMC3 expose work
    /// RAM whatever the header says, and persisting it would give a volatile
    /// cartridge a save it never had. Same rule as the desktop (FE-01).
    pub fn has_battery(&self) -> bool {
        self.lock().nes.has_battery()
    }

    /// v2.7.4 (MOB-05) — a copy of the battery-backed save RAM, for the host
    /// to write to its `.sav`. Empty when the cartridge has no battery.
    ///
    /// There is no dirty flag: the host compares with the bytes it last wrote,
    /// as the desktop does, and writes on a difference (and at ROM unload and
    /// when the app stops).
    ///
    /// v2.9.0: while a movie session holds the save (see `Inner::battery_held`),
    /// this is the RAM from before the session, so the movie's RAM never
    /// reaches the `.sav`. v3.8.3: of a Datach game it is what its own file is to hold,
    /// which begins with the bytes the file had; what the adapter's memory holds goes to
    /// its own file ([`Self::store_main_unit`]).
    pub fn battery_ram(&self) -> Vec<u8> {
        let g = self.lock();
        let out = g
            .battery_held
            .clone()
            .or_else(|| Self::held_battery(&g))
            .unwrap_or_default();
        // Asked every second: a second copy only where it is another one.
        let out = if g.own_head.is_empty() {
            out
        } else {
            rustynes_core::shared_save::image(&g.own_head, &out)
        };
        drop(g);
        out
    }

    /// v3.8.3 — before the host reads the `.sav` at `path`: for an MMC1 board with two RAM
    /// chips, a file with both, as up to v3.8.2, is copied to `<path>.before-v3.8.3` or the
    /// next free name (`Nes::longer_save_len`), since the next write is shorter. If that
    /// fails, [`Self::load_battery_ram`] refuses the save, so that the host does not write
    /// over it. Every other game has nothing to do here.
    pub fn keep_longer_save(&self, path: String) {
        let longer = self.lock().nes.longer_save_len();
        let kept = longer.map_or(Ok(()), |longer| {
            let path = std::path::Path::new(&path);
            rustynes_gamedb::longer_save::keep(path, longer, shared_save::write)
        });
        self.lock().longer_not_kept = kept.err().map(|e| e.to_string());
    }

    /// v3.8.3 (`T-DATACH-SHARED-MAIN-UNIT`) — give a Datach game the adapter's memory, which
    /// all its games share, from the file beside the game's `.sav` at `path`. The rules are
    /// in `docs/mappers.md`. Every other game has nothing to do here.
    ///
    /// The host calls it when the game before has stored its own ([`Self::store_main_unit`])
    /// and before this one runs, after the `.sav` and after a state it is resumed from: the
    /// memory is the adapter's, and another game may have changed it since that state.
    ///
    /// Returns why the file cannot be used, for the player. It is then not written either.
    pub fn open_main_unit(&self, path: String) -> Option<String> {
        let _one = lock_file(&self.main_unit_file);
        let mut g = self.lock();
        let len = g.nes.shared_save_len();
        let opened = (len > 0).then(|| {
            let main = &mut g.nes.save_data_mut()[..len];
            MainUnit::open(std::path::Path::new(&path), main)
        });
        let (unit, why) = match opened {
            Some(Err(e)) => (None, Some(shared_save::trouble(&e))),
            opened => (opened.and_then(Result::ok), None),
        };
        g.main_unit = unit;
        drop(g);
        why
    }

    /// v3.8.3 — store the Datach's memory if this game changed it. The host calls it
    /// whenever it writes the `.sav`. Returns why it could not be stored, for the player, and
    /// at every call until it is; `None` when the file has it. While a movie session holds
    /// the save, it is what was there before.
    pub fn store_main_unit(&self) -> Option<String> {
        self.store_main_unit_by(shared_save::write)
    }

    /// v3.4.0 — whether a `.sav` of `len` bytes is one
    /// [`Self::load_battery_ram`] takes, for the host to ask BEFORE it reads
    /// the file (so a file of a refused size is never read into memory). The
    /// cartridge's save size, or an earlier layout the board still reads:
    /// mapper 157 with the cartridge's own X24C01 (*Battle Rush*),
    /// whose v3.3.0 save was the main unit's 256-byte 24C02 alone and whose
    /// current one is 384 bytes, both chips (`T-DATACH-EXT-EEPROM-BATTERY`),
    /// and an MMC1 board with two RAM chips, 16 KiB up to v3.8.2 and 8 KiB
    /// now. `false` without a battery. A host reads the file whole, so no
    /// accepted size is large.
    pub fn accepts_battery_ram_len(&self, len: u64) -> bool {
        let g = self.lock();
        g.nes.has_battery() && usize::try_from(len).is_ok_and(|n| g.nes.accepts_save_len(n))
    }

    /// v2.7.4 (MOB-05) — load a `.sav` into the battery-backed save RAM. Call
    /// right after constructing the controller (or `load_rom`), before the
    /// first frame, so the game boots with its save.
    ///
    /// # Errors
    /// [`MobileError::Battery`] if the cartridge has no battery, or `bytes` is
    /// not a size the cartridge takes: its save size, or (v3.4.0) an earlier
    /// layout the board still reads (`Nes::accepts_save_len`). Nothing is copied on a
    /// refusal: a partial
    /// copy would mix two saves, and a file of the wrong size is more likely
    /// another game's or another emulator's than a truncated one of ours.
    pub fn load_battery_ram(&self, bytes: Vec<u8>) -> Result<(), MobileError> {
        let mut g = self.lock();
        if !g.nes.has_battery() {
            drop(g);
            return Err(MobileError::Battery {
                reason: "this cartridge has no battery".into(),
            });
        }
        if g.nes.longer_save_len() == Some(bytes.len())
            && let Some(why) = g.longer_not_kept.clone()
        {
            // It stays refused until a copy is there: a host may ask twice.
            drop(g);
            return Err(MobileError::Battery {
                reason: format!("a save of an earlier version could not be copied: {why}"),
            });
        }
        // v3.4.0: the board loads the bytes and names the sizes it takes
        // (`Nes::load_save_data`), so mapper 157's v3.3.0 main-unit-only save
        // still loads beside its current 384-byte image. A refused length
        // changes nothing.
        if !g.nes.load_save_data(&bytes) {
            let expected = g.nes.save_data().len();
            drop(g);
            return Err(MobileError::Battery {
                reason: format!(
                    "the save is {} bytes; this cartridge's is {expected}",
                    bytes.len()
                ),
            });
        }
        // v2.9.7: a cabinet's two consoles each hold a copy of the shared
        // work RAM (the core converges them write by write), so a loaded save
        // goes into the sub console's copy too, or the halves would boot on
        // different saves.
        if let Some(cab) = g.dual.as_mut() {
            let sub = cab.system.sub_mut().save_data_mut();
            if sub.len() == bytes.len() {
                sub.copy_from_slice(&bytes);
            }
        }
        g.own_head = g.nes.save_data()[..g.nes.shared_save_len()].to_vec();
        drop(g);
        Ok(())
    }

    // --- Famicom Disk System (v2.9.7 "Tandem", plan item 6) -------------

    /// v2.9.7 — hand the bridge the FDS BIOS (`disksys.rom`, 8 KiB) the user
    /// chose. It is kept for every later [`Self::load_rom`] of a disk; the
    /// running game is not touched. The host stores the file itself (the BIOS
    /// is Nintendo IP and is never bundled) and passes it again to
    /// [`Self::new_with_fds_bios`] when it builds the next controller.
    ///
    /// # Errors
    /// [`MobileError::FdsBios`] if `bios` is not exactly 8 KiB; a BIOS already
    /// set is kept.
    pub fn set_fds_bios(&self, bios: Vec<u8>) -> Result<(), MobileError> {
        check_fds_bios(&bios)?;
        self.lock().fds_bios = Some(bios);
        Ok(())
    }

    /// v2.9.7 — whether an FDS BIOS has been set on this controller.
    pub fn has_fds_bios(&self) -> bool {
        self.lock().fds_bios.is_some()
    }

    /// v2.9.7 — the number of disk sides in the inserted FDS image; 0 for a
    /// cartridge or NSF, which is how a host tells an FDS game apart.
    pub fn disk_side_count(&self) -> u32 {
        u32::try_from(self.lock().nes.disk_side_count()).unwrap_or(u32::MAX)
    }

    /// v2.9.7 — the 0-based inserted disk side, or `None` when the disk is
    /// ejected (and always for a cartridge or NSF). A game's "insert side B"
    /// prompt is a request for [`Self::set_disk_side`].
    pub fn inserted_disk_side(&self) -> Option<u32> {
        self.lock()
            .nes
            .inserted_disk_side()
            .and_then(|s| u32::try_from(s).ok())
    }

    /// v2.9.7 — insert side `side` (0-based), or eject with `None`. Inserting
    /// opens the core's short "not ready" window that the BIOS waits out; an
    /// out-of-range side is ignored, as is any call on a cartridge or NSF.
    ///
    /// # Errors
    /// v3.5.0: [`MobileError::Netplay`] during a netplay session and
    /// [`MobileError::Movie`] during playback (see `media_refusal`); the disk
    /// is left as it was.
    pub fn set_disk_side(&self, side: Option<u32>) -> Result<(), MobileError> {
        let side = side.and_then(|s| usize::try_from(s).ok());
        let mut g = self.lock();
        media_refusal(&g, "a disk swap")?;
        g.nes.set_disk_side(side);
        drop(g);
        Ok(())
    }

    /// v2.9.9 (re-audit NF-21) — the loaded game's persistent identity,
    /// `Nes::rom_sha256` as lowercase hex: SHA-256 of an iNES / NES 2.0
    /// image's bytes after its 16-byte header, of the whole image for FDS, NSF
    /// and UNIF, and of the unpacked image (never the archive) for a `.zip`.
    ///
    /// This is the key the desktop gives a game's save-state slots, battery
    /// `.sav` and cheats, and what a movie and netplay record. Until v2.9.9 both
    /// hosts keyed their stores by the whole FILE's SHA-256 instead, header
    /// and zip container included, so two dumps differing only in their
    /// header did not share saves and a re-zipped ROM lost them; the hosts
    /// now key by this and move their old keys once
    /// (`docs/android.md`, `docs/ios.md`). For a cabinet it is the main
    /// console's, which runs the same image.
    #[must_use]
    pub fn rom_identity(&self) -> String {
        hex_lower(&self.rom_sha256())
    }

    /// v2.9.7 — the FDS disk image as it stands, including anything the game
    /// has written to it, in the headerless `.fds` layout. The host writes it
    /// to its own save file (keyed by [`Self::rom_identity`]) and, on the next
    /// launch, builds from the pristine image and passes the file to
    /// [`Self::boot_saved_disk`], which is how a disk game's progress persists
    /// (FDS games save to the disk; there is no battery RAM). Loading the saved
    /// file AS the ROM instead would change the game's identity (v3.2.0).
    /// Empty for a cartridge or NSF.
    ///
    /// v3.8.2: while a session has the console (`Inner::disk_held`), the disk
    /// from before it.
    pub fn disk_image_bytes(&self) -> Vec<u8> {
        let g = self.lock();
        g.disk_held
            .as_ref()
            .map_or_else(|| g.nes.disk_image_bytes(), |held| held.image.clone())
    }

    /// v2.9.7 — whether the game has written to the disk, or (v3.8.3) a state brought
    /// another one, since the last [`Self::clear_disk_dirty`]; the host's cue to save
    /// [`Self::disk_image_bytes`].
    pub fn disk_is_dirty(&self) -> bool {
        let g = self.lock();
        g.disk_held
            .as_ref()
            .map_or_else(|| g.nes.disk_is_dirty(), |held| held.dirty)
    }

    /// v2.9.7 — clear the disk's dirty flag after the host saved the image.
    pub fn clear_disk_dirty(&self) {
        let mut g = self.lock();
        if let Some(held) = &mut g.disk_held {
            held.dirty = false;
        } else {
            g.nes.clear_disk_dirty();
        }
    }

    /// v3.8.2 (`T-FDS-REFUSAL-REPORT`) — why the game's last write to the disk is
    /// not in [`Self::disk_image_bytes`], or `None`. Told once, for the host to
    /// log: the player lost a save, and the file shows nothing. `closing` when
    /// the game goes away with this call, so that a write it leaves half done
    /// counts too; the drive says that by itself only once its motor stops.
    ///
    /// While a movie or netplay has the console its writes are not the player's
    /// (`Inner::disk_held`), and nothing is told of them; only of one of the
    /// player's that the session cut off as it began.
    pub fn disk_save_refusal(&self, closing: bool) -> Option<String> {
        let mut g = self.lock();
        let why = if closing {
            g.nes.take_last_disk_save_refusal()
        } else {
            g.nes.take_disk_save_refusal()
        };
        let why = match &mut g.disk_held {
            Some(held) => held.lost.take(),
            None => why,
        };
        drop(g);
        why.map(str::to_owned)
    }

    /// v3.2.0 — boot the host's SAVED copy of the loaded FDS disk (the
    /// [`Self::disk_image_bytes`] it wrote last session) in place of the
    /// pristine image, KEEPING the pristine image's identity.
    ///
    /// This is the desktop's `.fds.sav` design (`boot_saved_disk` in the
    /// frontend, NF-17). A host that instead loaded the saved file as the ROM
    /// would change [`Self::rom_identity`] at the game's first disk save,
    /// because the core hashes the bytes it boots: every store keyed on it --
    /// save states, cheats, RA progress, overrides -- would be orphaned, and
    /// the save file itself (keyed by identity) would never be found again.
    ///
    /// Call it right after building the controller from the pristine image,
    /// with the file keyed by that controller's `rom_identity()`. The BIOS
    /// and sample rate are the controller's own.
    ///
    /// # Errors
    /// [`MobileError::RomLoad`] if the loaded console is not an FDS disk, or
    /// the saved image does not parse; the pristine disk stays loaded, so the
    /// host can log it and play on (the bad file is not overwritten until
    /// the game writes to the disk again).
    pub fn boot_saved_disk(&self, saved: Vec<u8>) -> Result<(), MobileError> {
        check_rom_size(&saved)?;
        let not_disk = || MobileError::RomLoad {
            reason: "the loaded game is not an FDS disk".into(),
        };
        // What the parse needs, read under the lock; the parse runs with it
        // released so the render and audio paths are not held up by it.
        let (bios, pristine, sample_rate) = {
            let g = self.lock();
            if g.nes.disk_side_count() == 0 {
                return Err(not_disk());
            }
            let bios = g.fds_bios.clone().ok_or_else(not_disk)?;
            // A save with fewer sides is a damaged one, though it parses (v3.8.4).
            g.nes
                .check_disk_save(&saved)
                .map_err(|e| MobileError::RomLoad {
                    reason: format!("saved FDS disk: {e}"),
                })?;
            (bios, *g.nes.rom_sha256(), g.sample_rate)
        };
        let mut nes = Nes::from_disk_with_sample_rate(&saved, &bios, sample_rate).map_err(|e| {
            MobileError::RomLoad {
                reason: format!("saved FDS disk: {e}"),
            }
        })?;
        nes.set_rom_identity(pristine);
        let mut g = self.lock();
        // Replacing the console mid-movie or mid-session would desynchronise
        // it, as a Reset or a state load would, so the same NF-18 rule applies
        // (`CodeRabbit` on #604 and #605). Both hosts call this right after
        // building the controller, before either can exist; this guards the
        // public API, not a path the apps take today.
        if let Some(why) = timeline_refusal(&g) {
            return Err(MobileError::RomLoad {
                reason: format!("saved disk boot refused: {why}"),
            });
        }
        // Install it only over the disk it was read for: a different game
        // loaded while the lock was released must not be replaced.
        if *g.nes.rom_sha256() != pristine {
            return Err(MobileError::RomLoad {
                reason: "a different game was loaded meanwhile".into(),
            });
        }
        g.nes = nes;
        g.disk_held = None;
        sync_hd_telemetry(&mut g);
        // A whole new console: nothing a contained panic or a coin pulse left
        // behind applies to it (as after a state load).
        g.frozen = false;
        g.coin_frames = 0;
        g.power_on = Some(moment(&g.nes));
        // As at every other power-on: hardcore may have waited for one, if a movie
        // has ended since.
        start_ra_hardcore_if_due(&mut g);
        drop(g);
        Ok(())
    }

    // --- NSF music files (v2.9.7 "Tandem", plan item 6) -----------------

    /// v2.9.7 — the number of songs in the loaded NSF; 0 for a cartridge or
    /// disk, which is how a host tells an NSF apart.
    pub fn nsf_song_count(&self) -> u32 {
        u32::from(self.lock().nes.nsf_song_count())
    }

    /// v2.9.7 — the playing song, 0-based (the file's header numbers songs
    /// from 1; the header's starting song 1 is index 0 here).
    pub fn nsf_current_song(&self) -> u32 {
        u32::from(self.lock().nes.nsf_current_song())
    }

    /// v2.9.7 — play song `song` (0-based) from its start. A song past the
    /// last selects the last one; no-op on a cartridge or disk.
    pub fn nsf_set_song(&self, song: u32) {
        let song = u8::try_from(song).unwrap_or(u8::MAX);
        self.lock().nes.nsf_set_song(song);
    }

    // --- Vs. DualSystem cabinet (v2.9.7 "Tandem", plan item 7) ----------

    /// v2.9.7 — whether the loaded ROM is a Vs. `DualSystem` cabinet: two
    /// consoles, two screens. A host that sees `true` shows
    /// [`Self::sub_framebuffer`] beside (or under) the main frame, and routes
    /// ports 0/1 to the left cabinet half and 2/3 to the right one through
    /// the ordinary [`Self::set_buttons`].
    ///
    /// Detection is the core's: the NES 2.0 header's Vs. hardware type, OR the
    /// Vs. database's record for the ROM's SHA-256 (the circulating dumps are
    /// iNES 1.0, so the database is what flags them).
    pub fn is_dual_system(&self) -> bool {
        self.lock().dual.is_some()
    }

    /// v2.9.7 — the cabinet's SUB console (right screen) framebuffer, RGBA8
    /// in the same layout as [`Self::run_frame`]'s; empty when no cabinet is
    /// loaded. Read it after the frame, like the main one.
    pub fn sub_framebuffer(&self) -> Vec<u8> {
        self.lock()
            .dual
            .as_ref()
            .map_or_default(|cab| cab.system.sub_framebuffer().to_vec())
    }

    /// v2.9.7 — drop a coin into acceptor `acceptor` of a Vs. System machine.
    /// On a cabinet, acceptors 0/1 belong to the main (left) half and 2/3 to
    /// the sub (right) half; a single Vs. console has 0 and 1. The coin
    /// switch reads closed for three frames, then the bridge releases it, as
    /// the desktop does. An acceptor the machine lacks, and any call on a
    /// non-Vs. cartridge, does nothing.
    ///
    /// # Errors
    /// v3.5.0: [`MobileError::Netplay`] during a netplay session and
    /// [`MobileError::Movie`] during playback (see `media_refusal`); no coin is
    /// inserted.
    pub fn insert_coin(&self, acceptor: u32) -> Result<(), MobileError> {
        let acceptor = u8::try_from(acceptor).unwrap_or(u8::MAX);
        let mut g = self.lock();
        media_refusal(&g, "a coin insert")?;
        // Seated: at rest the cabinet's own main slot holds the spare, so
        // acceptors 0/1 must be latched with the real main console in place.
        if with_cabinet(&mut g, |cab| cab.insert_coin(acceptor)).is_none() {
            g.nes.insert_coin(acceptor);
        }
        g.coin_frames = VS_COIN_HOLD_FRAMES;
        drop(g);
        Ok(())
    }

    /// The number of frames emulated since power-on.
    pub fn frame(&self) -> u64 {
        self.lock().nes.frame()
    }

    /// How long one frame of the loaded game lasts, in nanoseconds (v3.8.3): the pace
    /// to run it at. A PAL or a Dendy console draws 50 pictures a second and an NTSC
    /// one 60; both apps ran every game at 60 until v3.8.3.
    pub fn frame_period_nanos(&self) -> u64 {
        let period = self.lock().nes.frame_duration();
        u64::try_from(period.as_nanos()).unwrap_or(u64::MAX)
    }

    /// The host audio sample rate (Hz) the core is producing samples for.
    pub fn sample_rate(&self) -> u32 {
        self.lock().sample_rate
    }

    /// Cartridge metadata for the loaded ROM.
    pub fn info(&self) -> RomInfo {
        let g = self.lock();
        RomInfo {
            mapper_id: g.nes.mapper_id(),
            region: g.nes.region().into(),
            prg_rom_len: g.nes.prg_rom_len() as u64,
            chr_rom_len: g.nes.chr_rom_len() as u64,
            is_vs_system: g.nes.is_vs_system(),
        }
    }

    /// Load a custom 64-colour palette from `.pal` bytes (≥ 192 bytes, RGB triples;
    /// extra colours — e.g. a 512-colour Mesen palette — are ignored). Presentation
    /// only; the rendered output is byte-identical to the built-in palette once
    /// [`Self::clear_palette`] restores it.
    ///
    /// # Errors
    /// [`MobileError::Palette`] if fewer than 192 bytes were supplied.
    pub fn load_palette(&self, bytes: Vec<u8>) -> Result<(), MobileError> {
        if bytes.len() < 192 {
            return Err(MobileError::Palette {
                reason: format!("need >= 192 bytes, got {}", bytes.len()),
            });
        }
        let mut pal = [[0u8; 3]; 64];
        for (i, chunk) in bytes[..192].as_chunks::<3>().0.iter().enumerate() {
            pal[i] = [chunk[0], chunk[1], chunk[2]];
        }
        // v2.9.9 (NF-22) — both consoles of a cabinet.
        for_each_console(&mut self.lock(), |nes| nes.set_custom_palette(Some(pal)));
        Ok(())
    }

    /// Clear the custom palette, restoring the built-in NES palette (on both
    /// consoles of a cabinet, v2.9.9).
    pub fn clear_palette(&self) {
        for_each_console(&mut self.lock(), |nes| nes.set_custom_palette(None));
    }

    /// The per-pixel **palette-index** framebuffer (256×240 `u16`s as little-endian
    /// bytes, 2 per pixel; each value is `(emphasis << 6) | colour`, 0..=511). Feeds
    /// the GPU Bisqwit-NTSC composite, which needs the raw indices, not the RGBA.
    pub fn index_framebuffer_bytes(&self) -> Vec<u8> {
        // Copy the indices out under the lock (one statement), then build the bytes
        // lock-free — keeps the guard's hold tight (clippy significant_drop).
        let idx = self.lock().nes.index_framebuffer().to_vec();
        let mut out = Vec::with_capacity(idx.len() * 2);
        for v in idx {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    /// The current frame's NTSC colour phase (`0..=2` NTSC, `0..=1` PAL/Dendy) —
    /// the Bisqwit composite's `videoPhase`.
    pub fn ntsc_phase(&self) -> u8 {
        self.lock().nes.ntsc_phase()
    }

    /// Start recording a TAS movie from a fresh power-on (the ROM is power-cycled so
    /// the recording starts from the same state a replay reconstructs).
    ///
    /// v2.9.9 (NF-18): nothing starts during netplay (movies and netplay are
    /// mutually exclusive; the netplay tick never captures a frame anyway).
    pub fn movie_record_from_power_on(&self) {
        let mut g = self.lock();
        // v2.9.7: a `.rnm` holds one console; a cabinet records nothing.
        if g.dual.is_some() || netplay_owns_timeline(&g) {
            return;
        }
        // v2.9.0 — the session replaces the save RAM; keep reporting the
        // player's (`Inner::battery_held`).
        Self::hold_saves(&mut g);
        // v2.9.0 — cleared cartridge RAM as well, the state playback
        // reconstructs; see `rustynes_core::power_on_for_movie`.
        // v2.9.8 — a power-on recording is the player's own run: restore
        // their options if a movie was playing, before they are captured.
        end_playback(&mut g);
        g.recorder = None; // over already, for the codes that waited for its end
        settle_player(&mut g);
        rustynes_core::power_on_for_movie(&mut g.nes);
        // v3.4.0 — a hardcore recording captures no Game Genie code.
        drop_hardcore_codes(&mut g);
        g.recorder = Some(rustynes_core::MovieRecorder::power_on(&g.nes));
    }

    /// Start recording a TAS movie branching from the current state (embeds a
    /// save-state as the start point).
    ///
    /// v2.9.9 (NF-18): nothing starts during netplay, as above.
    pub fn movie_record_from_here(&self) {
        let mut g = self.lock();
        // v2.9.7: a `.rnm` holds one console; a cabinet records nothing.
        if g.dual.is_some() || netplay_owns_timeline(&g) {
            return;
        }
        // v2.9.8 — a branch continues the machine as it is, movie options
        // included (the desktop's rule); the player's return at the next load.
        // Over a recording it is the player's machine, with the codes that waited.
        g.recorder = None;
        settle_player(&mut g);
        g.playback = None;
        g.playback_player_options = None;
        drop_hardcore_codes(&mut g);
        g.recorder = Some(rustynes_core::MovieRecorder::from_current_state(&g.nes));
    }

    /// Finish recording and return the serialized `.rnm` movie bytes (empty if not
    /// recording). The caller writes them to storage.
    pub fn movie_stop_recording(&self) -> Vec<u8> {
        let mut g = self.lock();
        let rec = g.recorder.take();
        settle_player(&mut g);
        drop(g);
        rec.map_or_default(|r| r.finish().serialize())
    }

    /// Load + play a `.rnm` movie: seek the emulator to its start point and drive
    /// input from the recorded stream each frame until it ends. Stops any recording.
    ///
    /// # Errors
    /// [`MobileError::Movie`] if the bytes are not a valid movie or the ROM differs.
    pub fn movie_play(&self, bytes: Vec<u8>) -> Result<(), MobileError> {
        refuse_on_cabinet(&self.lock(), "movie playback")?;
        // v3.4.0 — RA hardcore prohibits recorded-input playback.
        refuse_hardcore(&self.lock(), rustynes_ra::hardcore::Feature::MoviePlayback)?;
        // v2.9.9 (NF-18) — movies and netplay are mutually exclusive.
        if netplay_owns_timeline(&self.lock()) {
            return Err(MobileError::Movie {
                reason: "leave netplay before playing a movie".into(),
            });
        }
        let movie = rustynes_core::Movie::deserialize(&bytes).map_err(|e| MobileError::Movie {
            reason: e.to_string(),
        })?;
        // v2.9.8: `deserialize` refuses every movie older than format 3, so the
        // pre-v2.0.0 "Timebase" warning (`HostWarning::PreTimebaseMovie`) that
        // used to be queued here can no longer arise.
        let mut g = self.lock();
        // The checks above ran under guards since released, and a netplay
        // session (or a cabinet load) can start on another thread in between;
        // repeat them under the guard that installs the movie, so the refusal
        // and the install are one step (#583 review, CodeRabbit). The early
        // checks stay: they refuse before the movie is parsed.
        refuse_on_cabinet(&g, "movie playback")?;
        if netplay_owns_timeline(&g) {
            return Err(MobileError::Movie {
                reason: "leave netplay before playing a movie".into(),
            });
        }
        // v2.9.0 — held only if the seek succeeds: a refused seek (another
        // ROM, a bad start state) leaves the console, and saving, unchanged.
        let before = g.battery_held.is_none().then(|| Self::held_battery(&g));
        let disk_before = g.disk_held.is_none().then(|| Self::held_disk(&mut g));
        // v2.9.8 — the player's options, kept to restore when playback ends
        // (an earlier movie's saved ones win: they are the player's).
        let player_options = g
            .playback_player_options
            .clone()
            .unwrap_or_else(|| rustynes_core::HardwareOptions::capture(&g.nes));
        movie
            .seek_to_start(&mut g.nes)
            .map_err(|e| MobileError::Movie {
                reason: e.to_string(),
            })?;
        if let Some(before) = before {
            g.battery_held = before;
        }
        if let Some(before) = disk_before {
            g.disk_held = before;
        }
        g.recorder = None;
        g.playback = Some((movie, 0));
        g.playback_player_options = Some(player_options);
        drop(g);
        Ok(())
    }

    /// Drain host-facing warnings accumulated since the last call, as pre-baked English
    /// strings (v2.0.1 Timebase re-port). Currently the sole producer is
    /// [`Self::movie_play`], which queues a pre-v2.0.0-Timebase `.rnm` notice (ADR 0028).
    /// The host surfaces these as a toast / log line, mirroring the desktop + wasm
    /// frontends. Empty when there is nothing to report; draining clears the queue.
    ///
    /// This is the **legacy, English-only** drain, kept working unchanged so existing
    /// Kotlin / Swift hosts are unbroken: as of v2.0.3 it delegates to the queued
    /// [`HostWarning`] codes' [`HostWarning::message`], so the returned strings are
    /// byte-identical to before. Localizing hosts should prefer
    /// [`Self::drain_warning_codes`]. Both drain the same underlying queue, so call
    /// exactly one of them per batch.
    pub fn drain_warnings(&self) -> Vec<String> {
        std::mem::take(&mut self.lock().warnings)
            .iter()
            .map(HostWarning::message)
            .collect()
    }

    /// Drain host-facing warnings accumulated since the last call, as machine-readable
    /// [`HostWarning`] codes (v2.0.3 host-i18n follow-up to PR #235).
    ///
    /// The additive, localization-friendly counterpart to [`Self::drain_warnings`]: a
    /// host renders its own translated copy per code (falling back to
    /// [`host_warning_message`] for the canonical English when it has none). Both
    /// methods drain the *same* queue and clear it, so call exactly one per batch;
    /// neither re-emits after draining. Empty when there is nothing to report.
    pub fn drain_warning_codes(&self) -> Vec<HostWarning> {
        std::mem::take(&mut self.lock().warnings)
    }

    /// Stop any active movie recording or playback.
    pub fn movie_stop(&self) {
        let mut g = self.lock();
        g.recorder = None;
        end_playback(&mut g);
        settle_player(&mut g);
        drop(g);
    }

    /// Whether a TAS recording is in progress.
    pub fn movie_is_recording(&self) -> bool {
        self.lock().recorder.is_some()
    }

    /// Whether a TAS movie is playing back.
    pub fn movie_is_playing(&self) -> bool {
        self.lock().playback.is_some()
    }

    /// Load an HD-pack from `.zip` bytes (a SAF stream). Replaces any active pack.
    ///
    /// # Errors
    /// [`MobileError::HdPack`] if the bytes are not a valid HD-pack archive.
    pub fn load_hdpack_from_zip_bytes(&self, bytes: Vec<u8>) -> Result<(), MobileError> {
        let pack =
            rustynes_hdpack::hdpack::HdPack::load_from_zip_bytes(&bytes).ok_or_else(|| {
                MobileError::HdPack {
                    reason: "not a valid HD-pack zip (no usable hires.txt)".into(),
                }
            })?;
        let mut g = self.lock();
        g.hd_pack = Some(rustynes_hdpack::hdpack::HdCompositor::new(pack));
        sync_hd_telemetry(&mut g);
        drop(g);
        Ok(())
    }

    /// Unload the active HD-pack (revert to the stock framebuffer).
    pub fn unload_hdpack(&self) {
        let mut g = self.lock();
        g.hd_pack = None;
        sync_hd_telemetry(&mut g);
        drop(g);
    }

    /// `[width, height]` of the active HD-pack's upscaled output, or `[0, 0]` if no
    /// pack is loaded.
    pub fn hdpack_dimensions(&self) -> Vec<u32> {
        self.lock().hd_pack.as_ref().map_or_else(
            || vec![0, 0],
            |c| {
                let (w, h) = c.dimensions();
                vec![w, h]
            },
        )
    }

    /// Composite the current frame through the active HD-pack and return the upscaled
    /// RGBA8 bytes (`hdpack_dimensions` w*h*4), or empty if no pack is loaded. Call
    /// after `run_frame`.
    ///
    /// v2.9.2 (audit AUD-11) — runs under `contained_frame`, like the
    /// frame paths. The hosts call it once per frame whenever a pack is loaded,
    /// it is not a throwing method in the generated bindings, and it walks
    /// pack data the user supplied; before v2.9.2 a panic in it went through
    /// `UniFFI`'s own guard, which in Swift is a `try!` that aborts the app.
    /// Now the panic is caught here, the host is warned once
    /// ([`HostWarning::RecoveredFromInternalError`]) and the machine freezes
    /// exactly as after a frame-path panic, returning empty (the host then
    /// shows the held stock picture) until a fresh start. A frozen machine
    /// returns empty without compositing.
    pub fn composite_hd_frame(&self) -> Vec<u8> {
        self.contained_frame(|_, g| composite_hd_locked(g), |_| Vec::new())
    }

    /// Load + start a Lua script (the same sandboxed engine the desktop uses).
    /// Replaces any active script; its `on_frame` callback then runs each frame after
    /// the tick (gated writes; no io/os/net).
    ///
    /// # Errors
    /// [`MobileError::Script`] if the engine fails to start or the script fails to
    /// compile / load.
    pub fn load_script(&self, src: String) -> Result<(), MobileError> {
        refuse_on_cabinet(&self.lock(), "a Lua script")?;
        // v3.4.0 — RA hardcore prohibits scripting.
        refuse_hardcore(&self.lock(), rustynes_ra::hardcore::Feature::Scripting)?;
        let mut engine = rustynes_script::ScriptEngine::new().map_err(|e| MobileError::Script {
            reason: e.to_string(),
        })?;
        engine.load(&src).map_err(|e| MobileError::Script {
            reason: e.to_string(),
        })?;
        self.lock().script = Some(engine);
        Ok(())
    }

    /// Unload the active script.
    pub fn unload_script(&self) {
        self.lock().script = None;
    }

    /// Whether a script is loaded.
    pub fn script_is_loaded(&self) -> bool {
        self.lock().script.is_some()
    }

    /// Drain the script's log output (its `print` / `emu.log` lines) since the last
    /// call. Empty if no script is loaded.
    pub fn drain_script_log(&self) -> Vec<String> {
        self.lock()
            .script
            .as_ref()
            .map_or_default(rustynes_script::ScriptEngine::drain_log)
    }

    // --- RetroAchievements (v1.8.6) --------------------------------------
    //
    // All methods take `&self`, lock internally, and create the session lazily
    // (`ensure_ra`) on the first call. The session persists for the controller's
    // life — including across `load_rom` — so the login outlives a single game.

    /// Create (or seed) the `RetroAchievements` session with the given hardcore
    /// flag. Idempotent: if a session already exists this just sets hardcore.
    ///
    /// v3.8.2 — hardcore is only wanted until somebody logs in: call this first,
    /// then [`Self::ra_login_token`] or [`Self::ra_login_password`], and the
    /// login starts it (power-cycling the game). Returns whether hardcore is
    /// wanted afterwards; the host shows that, not the value it passed, as a
    /// switch that would have reset a movie or netplay is refused.
    pub fn ra_init(&self, hardcore: bool) -> bool {
        let mut g = self.lock();
        let on = set_ra_hardcore(&mut g, hardcore);
        drop(g);
        on
    }

    /// Whether a `RetroAchievements` session has been created.
    pub fn ra_is_enabled(&self) -> bool {
        self.lock().ra.is_some()
    }

    /// Begin a username + password login. The completion is reconciled on a
    /// later frame; poll [`Self::ra_login_status`] / [`Self::ra_poll_toasts`].
    pub fn ra_login_password(&self, user: String, password: String) {
        let mut g = self.lock();
        // Seed `false`: a lazily-created session defaults to softcore (matching
        // the host's default-off hardcore setting). An already-created session
        // keeps its existing hardcore flag (`ensure_ra` only uses the seed on
        // creation). Hardcore is set explicitly via `ra_init` / `ra_set_hardcore`.
        ensure_ra(&mut g, false).begin_login_password(&user, &password);
        // The account before it, if any, is out as of now, and so is its hardcore.
        settle_ra(&mut g);
        drop(g);
    }

    /// Begin a token login (re-login with a previously-returned token, no
    /// password). Completion reconciled on a later frame.
    pub fn ra_login_token(&self, user: String, token: String) {
        let mut g = self.lock();
        // Seed `false` (softcore default); see `ra_login_password` for the
        // rationale. An existing session keeps its hardcore flag.
        ensure_ra(&mut g, false).begin_login_token(&user, &token);
        // v3.8.2 — the token is a saved one, so hardcore, if wanted, counts from now
        // if the game has only just been opened, and else once it is accepted.
        start_ra_hardcore_if_due(&mut g);
        // As above, or the token was refused at once.
        settle_ra(&mut g);
        drop(g);
    }

    /// Let the server's answers in while the game is paused, for a login that is made
    /// in the settings (v3.8.3). A frame does the same. No emulated time passes: until
    /// v3.8.3 the iOS app ran a frame four times a second for it, so that the game
    /// went on behind the settings and a recording got frames nobody had played.
    pub fn ra_poll(&self) {
        let mut g = self.lock();
        if netplay_owns_timeline(&g) {
            poll_ra_in_netplay(&mut g);
        } else {
            idle_ra(&mut g);
        }
        drop(g);
    }

    /// Log out and clear the cached per-game achievement state.
    pub fn ra_logout(&self) {
        let mut g = self.lock();
        if let Some(ra) = g.ra.as_mut() {
            ra.logout();
        }
        settle_ra(&mut g);
        drop(g);
    }

    /// The coarse login state (the `Error` detail is read off the toast queue).
    pub fn ra_login_status(&self) -> RaLoginStatus {
        let g = self.lock();
        let status =
            g.ra.as_ref()
                .map_or(RaLoginStatus::LoggedOut, |ra| match &ra.login {
                    rustynes_ra::LoginState::LoggedOut => RaLoginStatus::LoggedOut,
                    rustynes_ra::LoginState::LoggingIn => RaLoginStatus::LoggingIn,
                    rustynes_ra::LoginState::LoggedIn => RaLoginStatus::LoggedIn,
                    rustynes_ra::LoginState::Error(_) => RaLoginStatus::Error,
                });
        drop(g);
        status
    }

    /// The logged-in user, or `None` if not logged in.
    pub fn ra_user(&self) -> Option<RaUserInfo> {
        let g = self.lock();
        let user = g.ra.as_ref().and_then(|ra| {
            ra.user_info().map(|u| RaUserInfo {
                display_name: u.display_name,
                username: u.username,
                score: u.score,
            })
        });
        drop(g);
        user
    }

    /// The persisted login token (write this to host storage after a successful
    /// login so a later launch can `ra_login_token`). `None` if not logged in.
    pub fn ra_token(&self) -> Option<String> {
        let g = self.lock();
        let token = g.ra.as_ref().and_then(rustynes_ra::RaSession::user_token);
        drop(g);
        token
    }

    /// Toggle hardcore mode (creating the session if needed).
    ///
    /// v3.4.0 — for a player who is logged in, switching hardcore ON resets the
    /// game (a power cycle) and is refused while a movie or netplay owns the
    /// timeline; see `set_ra_hardcore`. Returns whether hardcore is wanted
    /// afterwards, so a refused switch reports casual and the host reconciles
    /// its toggle with it. Without a login the switch is only remembered
    /// (v3.8.2).
    pub fn ra_set_hardcore(&self, hardcore: bool) -> bool {
        let mut g = self.lock();
        let on = set_ra_hardcore(&mut g, hardcore);
        drop(g);
        on
    }

    /// Whether hardcore is in force, so that what it forbids is refused. Never
    /// without a login (v3.8.2), whatever the host's switch says.
    pub fn ra_hardcore(&self) -> bool {
        hardcore_active(&self.lock())
    }

    /// Begin identifying + loading the achievement set for the loaded ROM.
    /// `sha256` keys the per-game progress sidecar; `sidecar` (if non-empty) is
    /// previously-saved progress applied once the async load completes. The host
    /// calls this after a fresh ROM is loaded and the user is logged in.
    ///
    /// # Errors
    /// [`MobileError::SaveState`] if `sha256` is not 32 bytes.
    pub fn ra_load_game(
        &self,
        rom: Vec<u8>,
        sha256: Vec<u8>,
        sidecar: Vec<u8>,
    ) -> Result<(), MobileError> {
        let sha: [u8; 32] = sha256
            .as_slice()
            .try_into()
            .map_err(|_| MobileError::SaveState {
                reason: format!("ra sha256 must be 32 bytes, got {}", sha256.len()),
            })?;
        let pending = (!sidecar.is_empty()).then_some(sidecar);
        // The game in the archive is what the server knows, and not the archive (v3.8.4):
        // the hosts hand over the file as it is.
        check_rom_size(&rom)?;
        let rom = decompress_rom(rom);
        let mut g = self.lock();
        // Seed `false` (softcore default); see `ra_login_password` for the
        // rationale. An existing session keeps its hardcore flag.
        ensure_ra(&mut g, false).begin_load_game(&rom, sha, pending);
        g.ra_game = Some((rom, sha));
        drop(g);
        Ok(())
    }

    /// Unload the current game's achievement set (e.g. on ROM close). Keeps the
    /// login.
    pub fn ra_unload_game(&self) {
        let mut g = self.lock();
        g.ra_game = None;
        if let Some(ra) = g.ra.as_mut() {
            ra.unload_game();
        }
        drop(g);
    }

    /// The loaded game's ROM-bytes SHA-256 (the progress-sidecar key), or empty
    /// if no game is loaded into the session.
    pub fn ra_game_sha256(&self) -> Vec<u8> {
        let g = self.lock();
        let sha =
            g.ra.as_ref()
                .and_then(rustynes_ra::RaSession::game_sha256)
                .map_or_else(Vec::new, |s| s.to_vec());
        drop(g);
        sha
    }

    /// Serialize the runtime achievement progress for the per-game sidecar file
    /// (empty if no session / nothing to persist). The host writes it to storage.
    pub fn ra_serialize_progress(&self) -> Vec<u8> {
        let mut g = self.lock();
        let blob =
            g.ra.as_mut()
                .map_or_default(rustynes_ra::RaSession::serialize_progress);
        drop(g);
        blob
    }

    /// The current live HUD toasts (achievement unlocks, login/server messages).
    /// This does NOT drain: `expire_toasts` (run per frame in `post_frame_ra`)
    /// TTLs them out after `TOAST_TTL`, so the host can poll this repeatedly and
    /// assign the result unconditionally — the set both gains new toasts and
    /// clears itself once they expire. The host renders these as-is.
    pub fn ra_poll_toasts(&self) -> Vec<RaToast> {
        let g = self.lock();
        let toasts = g.ra.as_ref().map_or_else(Vec::new, |ra| {
            ra.toasts
                .iter()
                .map(|t| RaToast {
                    title: t.title.clone(),
                    detail: t.detail.clone(),
                    is_error: t.is_error,
                    badge_url: t.badge_url.clone(),
                })
                .collect()
        });
        drop(g);
        toasts
    }

    /// The current rich-presence string (empty if none).
    pub fn ra_rich_presence(&self) -> String {
        let g = self.lock();
        let rp = g.ra.as_ref().map_or_default(|ra| ra.rich_presence.clone());
        drop(g);
        rp
    }

    /// The cached achievement list for the loaded game (empty if no game loaded).
    pub fn ra_achievement_list(&self) -> Vec<RaAchievementInfo> {
        let g = self.lock();
        let list = g.ra.as_ref().map_or_else(Vec::new, |ra| {
            ra.achievements
                .iter()
                .map(|a| RaAchievementInfo {
                    id: a.id,
                    title: a.title.clone(),
                    description: a.description.clone(),
                    points: a.points,
                    unlocked: a.unlocked,
                    badge_url: a.badge_url.clone(),
                    badge_locked_url: a.badge_locked_url.clone(),
                    measured_percent: a.measured_percent,
                })
                .collect()
        });
        drop(g);
        list
    }

    /// The cached game progress summary as a flat `[num_core, num_unofficial,
    /// num_unlocked, num_unsupported, points_core, points_unlocked]` (all zeros
    /// if no game is loaded). A flat `Vec<u32>` keeps the FFI shape minimal.
    pub fn ra_game_summary(&self) -> Vec<u32> {
        let g = self.lock();
        let s = g.ra.as_ref().map_or_default(|ra| ra.summary);
        drop(g);
        vec![
            s.num_core_achievements,
            s.num_unofficial_achievements,
            s.num_unlocked_achievements,
            s.num_unsupported_achievements,
            s.points_core,
            s.points_unlocked,
        ]
    }

    // --- Netplay (v1.8.6) — direct-IP / same-LAN only --------------------
    //
    // The drive model differs from Lua/RA: netplay REPLACES `run_frame`, it is
    // not a `post_frame` hook (rollback re-runs frames and may stall). The host
    // loop calls `np_advance_frame` instead of `run_frame` whenever
    // `np_is_active()` is true. STUN/TURN is out of scope — only the direct-IP
    // host/join handshake is wired here (the joiner dials the host's IP:port;
    // the host listens and adopts the joiner from its first `Sync`).

    /// Host a session on this network: bind `0.0.0.0:local_port` and **listen** as
    /// player 0 (P1), learning each joiner's address from its first valid `Sync`.
    /// Returns the actual bound local port (pass `local_port = 0` to let the OS
    /// pick one, then share the returned port + this device's LAN IP with the
    /// others).
    ///
    /// `num_players` is clamped into `2..=4`. With three or four (v3.8.3) the session
    /// begins when all have joined, everyone sends to everyone, and the Four Score is
    /// plugged in. Each device plays one player. Until v3.8.3 the number was taken
    /// and ignored: every session was for two.
    ///
    /// A previous session ends only once the new one is sure to start (v3.8.3), so a
    /// port that is taken costs nobody their match.
    ///
    /// # Errors
    /// [`MobileError::Netplay`] if the socket bind fails.
    pub fn np_host(&self, local_port: u16, num_players: u8) -> Result<u16, MobileError> {
        let failed = |e: std::io::Error| MobileError::Netplay {
            reason: format!("host bind failed: {e}"),
        };
        let mut g = self.lock();
        refuse_on_cabinet(&g, "netplay")?;
        refuse_netplay_during_movie(&g)?;
        let local = SocketAddr::from(([0, 0, 0, 0], local_port));
        // The same port again is this device's own, so the session on it goes first.
        if local_port != 0 && local_port == g.netplay_port {
            g.netplay = None;
            g.netplay_ended = None;
            // Nor is anything else of it left, should the port not be had again.
            g.netplay_port = 0;
            g.netplay_error = None;
            g.netplay_desync = false;
            g.netplay_last_stalled = false;
            g.netplay_relayed = false;
        }
        let socket = UdpSocket::bind(local).map_err(failed)?;
        socket.set_nonblocking(true).map_err(failed)?;
        // Resolve the ephemeral `:0` port to the concrete one the OS picked so
        // the host can show "share this port with the joiner".
        let bound = socket.local_addr().map_or(local_port, |a| a.port());
        let identity = next_session_identity(&mut g);
        let players = num_players.clamp(2, 4);
        let session = if players > 2 {
            // Its own address in the roster is the unspecified one it is bound to:
            // each joiner puts the address it dialled there.
            let own = SocketAddr::from(([0, 0, 0, 0], bound));
            let host = MeshHost::from_socket(socket, own, players, identity).map_err(failed)?;
            NetplaySession::MeshHosting(Box::new(host.with_timeout(NP_GATHER_TIMEOUT)))
        } else {
            let transport = UdpTransport::from_socket_opt(socket, None).map_err(failed)?;
            let conn = NetplayConnection::with_transport(transport, identity);
            NetplaySession::Connecting(Box::new(conn), true)
        };
        install_session(&mut g, session);
        g.netplay_port = bound;
        drop(g);
        Ok(bound)
    }

    /// Join a session hosted at `address` (a `host:port` string, e.g.
    /// `192.168.1.50:7000`): bind an ephemeral local port and begin the
    /// handshake. The host says how many play and which player this is. A previous
    /// session ends once this one is sure to start.
    ///
    /// # Errors
    /// [`MobileError::Netplay`] if `address` is not a valid `host:port`, or the
    /// socket bind/connect fails.
    pub fn np_join(&self, address: String) -> Result<(), MobileError> {
        refuse_on_cabinet(&self.lock(), "netplay")?;
        refuse_netplay_during_movie(&self.lock())?;
        // Resolve via `ToSocketAddrs` so a hostname (`my-laptop.local:7000`) works
        // as well as a raw IP — `SocketAddr::parse` rejects hostnames. This runs
        // off the UI thread (the host calls `np_join` on a worker), so the brief
        // DNS resolution is fine. Take the first resolved address.
        let remote: SocketAddr = address
            .to_socket_addrs()
            .map_err(|e| MobileError::Netplay {
                reason: format!("invalid host:port '{address}': {e}"),
            })?
            .next()
            .ok_or_else(|| MobileError::Netplay {
                reason: format!("host:port '{address}' resolved to no addresses"),
            })?;
        let failed = |e: std::io::Error| MobileError::Netplay {
            reason: format!("connect failed: {e}"),
        };
        let mut g = self.lock();
        // Repeated under the guard that installs the session: the checks
        // above were made under guards released before the DNS lookup, and a
        // movie can start in between (#583 review, CodeRabbit).
        refuse_on_cabinet(&g, "netplay")?;
        refuse_netplay_during_movie(&g)?;
        let local = SocketAddr::from(([0, 0, 0, 0], 0));
        let socket = UdpSocket::bind(local).map_err(failed)?;
        // The last thing that can fail with nothing wrong in the match that runs.
        socket.set_nonblocking(true).map_err(failed)?;
        let identity = next_session_identity(&mut g);
        // Player 1 until the host has answered.
        let joiner = MeshJoiner::from_socket(socket, remote, 1, identity)
            .map_err(failed)?
            .with_timeout(NP_HANDSHAKE_TIMEOUT)
            .with_gather_timeout(NP_GATHER_TIMEOUT);
        install_session(&mut g, NetplaySession::Joining(Box::new(joiner)));
        drop(g);
        Ok(())
    }

    /// Host a room-code (internet) session (v1.8.7): connect to the signaling
    /// relay, announce a new room + the loaded ROM's hash, and return the
    /// **6-char room code** to share with the joiner. NAT traversal (STUN
    /// hole-punch, with the optional TURN fallback in `cfg`) runs as the host
    /// loop drives [`Self::np_advance_frame`]; poll [`Self::np_status`] for the
    /// `Negotiating` sub-step. A previous session ends once this one is sure to
    /// start.
    ///
    /// A room is for two (v3.8.3 says so to the relay as well): the traversal finds
    /// a way to one other device. Three or four play on one network, through
    /// [`Self::np_host`]. More than two are refused rather than ignored; fewer mean two.
    ///
    /// # Errors
    /// [`MobileError::Netplay`] for more than two players, or if the local UDP socket
    /// bind fails. (Signaling /
    /// STUN / punch failures surface later as the session moving to `Error` —
    /// poll [`Self::np_status`].)
    pub fn np_host_room(&self, num_players: u8, cfg: NpNetConfig) -> Result<String, MobileError> {
        if num_players > 2 {
            return Err(MobileError::Netplay {
                reason: "a room is for two players; three or four play on one network".into(),
            });
        }
        // v2.7.4 (audit MOB-09): resolve the TURN host BEFORE taking the lock.
        // `to_nat_config` does a blocking DNS lookup, and under the lock it
        // stalled the emulation thread's next frame for as long as DNS took.
        let nat_cfg = cfg.to_nat_config();
        let mut g = self.lock();
        refuse_on_cabinet(&g, "netplay")?;
        refuse_netplay_during_movie(&g)?;
        let socket = NatConnect::open_socket().map_err(|e| MobileError::Netplay {
            reason: format!("host room failed: {e}"),
        })?;
        let identity = next_session_identity(&mut g);
        // Seed the room-code + STUN-transaction PRNG from a non-deterministic
        // source so two concurrent hosts don't collide on a room code. This is
        // host-side orchestration, NOT emulator state, so it does not touch the
        // determinism contract (the ROM + input + seed that the core consumes
        // are untouched).
        let seed = nondeterministic_seed();
        let (nat, room) = NatConnect::host_on(socket, 2, identity, nat_cfg, seed);
        install_session(&mut g, NetplaySession::Negotiating(Box::new(nat), true));
        drop(g);
        Ok(room)
    }

    /// Join a room-code (internet) session (v1.8.7) by its `room_code`: connect
    /// to the signaling relay, announce the loaded ROM's hash, and begin NAT
    /// traversal as player 1 (P2). Drive [`Self::np_advance_frame`] and poll
    /// [`Self::np_status`] for the `Negotiating` sub-step; on success the session
    /// converges on `Connecting` → `InGame`. A previous session ends once this one is
    /// sure to start.
    ///
    /// # Errors
    /// [`MobileError::Netplay`] if `room_code` is not one (v3.8.3: read before
    /// anything else, so that a mistyped one ends no match), or if the local UDP
    /// socket bind fails. (A code nobody hosts, an unreachable relay, or a failed
    /// traversal surface later as the session moving to `Error`.)
    pub fn np_join_room(&self, room_code: String, cfg: NpNetConfig) -> Result<(), MobileError> {
        let room =
            rustynes_netplay::parse_room_code(&room_code).ok_or_else(|| MobileError::Netplay {
                reason: "that is not a room code: it has six letters and digits, and never \
                         0, O, 1, I or L"
                    .into(),
            })?;
        // v2.7.4 (MOB-09): the TURN DNS lookup runs before the lock; see
        // `np_host_room`.
        let nat_cfg = cfg.to_nat_config();
        let mut g = self.lock();
        refuse_on_cabinet(&g, "netplay")?;
        refuse_netplay_during_movie(&g)?;
        let socket = NatConnect::open_socket().map_err(|e| MobileError::Netplay {
            reason: format!("join room failed: {e}"),
        })?;
        let identity = next_session_identity(&mut g);
        let seed = nondeterministic_seed();
        let nat = NatConnect::join_on(socket, &room, identity, nat_cfg, seed);
        install_session(&mut g, NetplaySession::Negotiating(Box::new(nat), false));
        drop(g);
        Ok(())
    }

    /// Drive one netplay tick. **The host loop calls this instead of
    /// `run_frame`** whenever [`Self::np_is_active`] is true. `local_mask` is
    /// this peer's live 8-bit controller mask (same bit order as
    /// [`Self::set_buttons`]).
    ///
    /// - **Negotiating** (v1.8.7 room-code path): pumps the NAT-traversal
    ///   orchestrator (signaling + STUN/punch + TURN fallback; no emulation). On
    ///   [`NatPhase::Synced`] it hands the open transport off to a
    ///   [`NetplayConnection`] and promotes to `Connecting`. On
    ///   [`NatPhase::Failed`], tears the session down to an error. Returns a
    ///   stalled tick.
    /// - **Connecting**: pumps the handshake (no emulation). On `Synced`,
    ///   promotes the connection into a [`RollbackSession`] (and power-cycles the
    ///   core to the deterministic cold boot so frame 0 is byte-identical across
    ///   peers). On timeout / rom-mismatch, tears the session down to an error.
    ///   Returns a stalled tick.
    /// - **`InGame`**: feeds `local_mask`, advances the rollback session, and
    ///   reports `produced_frame` (a `false` tick is a time-sync stall — skip
    ///   present + audio this tick). A [`NetplayError`] (desync / rom-mismatch /
    ///   restore) tears the session down to an error and returns a stalled tick.
    /// - **No session**: returns a stalled tick (the caller should not call this
    ///   when `!np_is_active()`, but it is safe).
    pub fn np_advance_frame(&self, local_mask: u8) -> NpTick {
        self.contained_frame(
            |_, g| {
                #[cfg(test)]
                injected_frame_fault();
                let tick = match g.netplay.take() {
                    Some(NetplaySession::Negotiating(nat, is_host)) => {
                        np_tick_negotiating(g, *nat, is_host)
                    }
                    Some(NetplaySession::Connecting(conn, is_host)) => {
                        np_tick_connecting(g, *conn, is_host)
                    }
                    Some(NetplaySession::MeshHosting(host)) => np_tick_mesh_hosting(g, host),
                    Some(NetplaySession::Joining(joiner)) => np_tick_joining(g, joiner),
                    Some(NetplaySession::InGame(session, is_host)) => {
                        np_tick_in_game(g, *session, is_host, local_mask)
                    }
                    None => NpTick::STALLED,
                };
                g.netplay_last_stalled = tick.stalled;
                poll_ra_in_netplay(g);
                tick
            },
            // Recovery already ended any session, so a frozen tick is a stall.
            |_| NpTick::STALLED,
        )
    }

    /// Tear any netplay session down and return to single-player. No-op if idle.
    pub fn np_leave(&self) {
        let mut g = self.lock();
        g.netplay = None;
        g.netplay_error = None;
        g.netplay_desync = false;
        g.netplay_last_stalled = false;
        g.netplay_relayed = false;
        g.netplay_port = 0;
        g.netplay_ended = None;
        settle_player(&mut g);
        drop(g);
    }

    /// v3.7.0 (`T-NETPLAY-DESYNC-FORENSICS`) — opt the next session into
    /// desync forensics: per-frame state digests are exchanged with a peer
    /// that opted in too, and on the first frame they differ, the differing
    /// parts of the machine state. Off by default, because it sends parts of
    /// this machine's state to the peer. A running session keeps what it
    /// started with.
    pub fn np_set_desync_forensics(&self, on: bool) {
        self.lock().netplay_forensics = on;
    }

    /// v3.7.0 — the desync forensics report (`ForensicReport`'s text: the
    /// first diverging frame, each differing state section, its first
    /// differing byte and where it lives), once there is one, from the
    /// running session or from one that ended in a desync. Polling it after a
    /// desync also keeps that session's exchange going, so the app calls it
    /// each frame until it returns a report or it gives up. `None` with
    /// forensics off or nothing found.
    ///
    /// v3.7.1: a session that ended in a desync is released once this has
    /// returned its report, or, if the peer sends nothing for
    /// [`rustynes_netplay::FORENSICS_DEADLINE`] (10 s), after it has returned
    /// [`rustynes_netplay::NO_PEER_STATE`] once, as the desktop does. Either
    /// way later calls return `None`.
    pub fn np_forensics(&self) -> Option<String> {
        let mut g = self.lock();
        if let Some((ended, since)) = g.netplay_ended.as_mut() {
            ended.pump_forensics();
            // A report ends the exchange, so the session goes with it, as the
            // desktop's `tick_investigating` ends it with `fail` (Antigravity
            // on #659: only the deadline released it). Returned once; later
            // calls return `None`.
            if let Some(report) = ended.forensics_report() {
                let report = report.to_string();
                g.netplay_ended = None;
                return Some(report);
            }
            // v3.7.1 (`T-MOBILE-FORENSICS-DEADLINE`): give up on the peer as
            // the desktop does (`NetplayUi::tick_investigating`), on the same
            // shared deadline. Reported once, as the "report"; the session,
            // its socket and its buffers are released here.
            if since.elapsed() > rustynes_netplay::FORENSICS_DEADLINE {
                g.netplay_ended = None;
                return Some(rustynes_netplay::NO_PEER_STATE.to_string());
            }
            return None;
        }
        match &g.netplay {
            Some(NetplaySession::InGame(session, _)) => {
                session.forensics_report().map(ToString::to_string)
            }
            _ => None,
        }
    }

    /// `true` while a netplay session is active or connecting (so the host loop
    /// drives via [`Self::np_advance_frame`] instead of `run_frame`). The error
    /// state also keeps the session present until [`Self::np_leave`], so this
    /// stays `true` through an error to stop single-player input bleeding in.
    pub fn np_is_active(&self) -> bool {
        let g = self.lock();
        let active = g.netplay.is_some() || g.netplay_error.is_some();
        drop(g);
        active
    }

    /// A copyable status snapshot for the netplay panel/HUD.
    pub fn np_status(&self) -> NpStatus {
        let g = self.lock();
        let status = match &g.netplay {
            Some(NetplaySession::Negotiating(nat, is_host)) => NpStatus {
                phase: NpPhase::Negotiating,
                is_host: *is_host,
                num_players: 2,
                ping_ms: None,
                current_frame: 0,
                confirmed_frame: None,
                stalled: g.netplay_last_stalled,
                desync: false,
                message: String::new(),
                detail: nat_phase_detail(&nat.phase()),
                relayed: false,
            },
            Some(NetplaySession::Connecting(_, is_host)) => NpStatus {
                phase: NpPhase::Connecting,
                is_host: *is_host,
                num_players: 2,
                ping_ms: None,
                current_frame: 0,
                confirmed_frame: None,
                stalled: g.netplay_last_stalled,
                desync: false,
                message: String::new(),
                detail: String::new(),
                relayed: g.netplay_relayed,
            },
            Some(NetplaySession::MeshHosting(host)) => NpStatus {
                phase: NpPhase::Connecting,
                is_host: true,
                num_players: host.num_players(),
                ping_ms: None,
                current_frame: 0,
                confirmed_frame: None,
                stalled: g.netplay_last_stalled,
                desync: false,
                message: String::new(),
                detail: format!(
                    "{} of {} players",
                    host.joiners_ready() + 1,
                    host.num_players()
                ),
                relayed: false,
            },
            // How many play is not known before the host has answered.
            Some(NetplaySession::Joining(joiner)) => NpStatus {
                phase: NpPhase::Connecting,
                is_host: false,
                num_players: 2,
                ping_ms: None,
                current_frame: 0,
                confirmed_frame: None,
                stalled: g.netplay_last_stalled,
                desync: false,
                message: String::new(),
                detail: if joiner.host_answered() {
                    "waiting for the other players".into()
                } else {
                    String::new()
                },
                relayed: false,
            },
            Some(NetplaySession::InGame(session, is_host)) => NpStatus {
                phase: NpPhase::InGame,
                is_host: *is_host,
                num_players: session.num_players(),
                // Measured by the sealed transports (v3.8.3). `None` before the first
                // answer, and when none has come for a while.
                ping_ms: session
                    .transport()
                    .round_trip()
                    .map(|trip| u32::try_from(trip.as_millis()).unwrap_or(u32::MAX)),
                current_frame: u64::from(session.current_frame()),
                confirmed_frame: session.last_confirmed_frame().map(u64::from),
                stalled: g.netplay_last_stalled,
                desync: false,
                message: String::new(),
                detail: String::new(),
                relayed: g.netplay_relayed,
            },
            None => NpStatus {
                phase: if g.netplay_error.is_some() {
                    NpPhase::Error
                } else {
                    NpPhase::Idle
                },
                is_host: false,
                num_players: 0,
                ping_ms: None,
                current_frame: 0,
                confirmed_frame: None,
                stalled: g.netplay_last_stalled,
                desync: g.netplay_desync,
                message: g.netplay_error.clone().unwrap_or_default(),
                detail: String::new(),
                relayed: false,
            },
        };
        drop(g);
        status
    }

    // --- Cheats (v1.9.9 "Workshop") --------------------------------------
    //
    // Game Genie codes forward straight into the core's own cheat engine (which
    // applies them on every PRG read), so they persist across frames exactly as
    // on the desktop. Raw-RAM editing exposes the existing `poke_ram` / `peek`
    // core paths (one-shot writes / side-effect-free reads) — the bridge adds NO
    // new per-frame mutation, so with no cheats set the build stays byte-identical.

    /// Add a Game Genie code (6 or 8 characters, case-insensitive). The core
    /// applies it on every PRG read until removed. Idempotent on the canonical
    /// form.
    ///
    /// # Errors
    /// [`MobileError::Cheat`] if the code is not a valid Game Genie code.
    pub fn cheat_add_genie(&self, code: String) -> Result<(), MobileError> {
        let mut g = self.lock();
        // v3.4.0 — RA hardcore disables cheats, the Game Genie included.
        refuse_hardcore(&g, rustynes_ra::hardcore::Feature::Cheats)?;
        let code = GenieCode::new(&code).map_err(|e| MobileError::Cheat {
            reason: e.to_string(),
        })?;
        change_codes(&mut g, |codes| {
            codes.insert(code.addr(), code);
        });
        drop(g);
        Ok(())
    }

    /// Remove a previously-added Game Genie code (no-op if not present).
    pub fn cheat_remove_genie(&self, code: String) {
        change_codes(&mut self.lock(), |codes| {
            codes.retain(|_, c| !c.code().eq_ignore_ascii_case(&code));
        });
    }

    /// Remove every active Game Genie code.
    pub fn cheat_clear_genie(&self) {
        change_codes(&mut self.lock(), BTreeMap::clear);
    }

    /// The player's Game Genie codes. Under a movie or a netplay session the console
    /// may still have others: it gets these when that is over. None in hardcore.
    pub fn cheat_genie_codes(&self) -> Vec<GenieCodeInfo> {
        let g = self.lock();
        let codes = if hardcore_active(&g) {
            BTreeMap::new()
        } else {
            wanted_codes(&g)
        };
        let codes = codes
            .values()
            .map(|c| GenieCodeInfo {
                code: c.code().to_string(),
                addr: c.addr(),
                data: c.data(),
                compare: c.compare(),
            })
            .collect();
        drop(g);
        codes
    }

    /// Write one byte into CPU RAM (`$0000..=$1FFF`, the 2 KiB internal RAM and
    /// its mirrors) via the core's existing `poke_ram` path — the raw-RAM editor
    /// affordance. A one-shot write (the game may overwrite it next frame); it
    /// adds no per-frame mutation surface.
    ///
    /// Defense-in-depth: the address is masked to the documented `$0000..=$1FFF`
    /// internal-RAM mirror region here at the bridge boundary, so the bound is
    /// enforced by the bridge itself rather than relying on the core.
    pub fn poke_ram(&self, addr: u16, value: u8) {
        let addr = addr & 0x1FFF;
        let mut g = self.lock();
        // v3.4.0 — a memory editor: refused (a no-op) in RA hardcore.
        // v3.8.2 — nor while a movie or a netplay session has the console: a movie
        // cannot carry it, and the peer does not get it. The desktop's rule.
        let refused = refuse_hardcore(&g, rustynes_ra::hardcore::Feature::MemoryEditor).is_err();
        if refused || timeline_refusal(&g).is_some() {
            return;
        }
        g.nes.poke_ram(addr, value);
        g.power_on = None;
        drop(g);
    }

    /// Read one byte from the CPU bus at `addr`, side-effect-free (the core's
    /// `peek`). The single-address convenience over [`Self::debug_read_memory`].
    ///
    /// v3.4.0 — returns 0 in RA hardcore (a memory viewer is prohibited).
    pub fn peek_byte(&self, addr: u16) -> u8 {
        let mut g = self.lock();
        if refuse_hardcore(&g, rustynes_ra::hardcore::Feature::MemoryEditor).is_err() {
            return 0;
        }
        let v = g.nes.peek(addr);
        drop(g);
        v
    }

    // --- Read-only debugger inspector (v1.9.9 "Workshop") ----------------
    //
    // Purely observational: every method snapshots core state without advancing
    // or mutating emulation, so the determinism contract is untouched. The host
    // gates the debugger UI off the App-Store build.

    /// A read-only snapshot of the CPU registers (`rustynes_core::CpuDebugView`).
    ///
    /// v3.4.0 — all zero in RA hardcore (debuggers are prohibited).
    pub fn debug_cpu_state(&self) -> CpuRegs {
        let g = self.lock();
        if refuse_hardcore(&g, rustynes_ra::hardcore::Feature::Debugger).is_err() {
            return CpuRegs {
                a: 0,
                x: 0,
                y: 0,
                s: 0,
                pc: 0,
                p: 0,
                jammed: false,
                cycles: 0,
            };
        }
        let v = g.nes.cpu_snapshot();
        drop(g);
        CpuRegs {
            a: v.a,
            x: v.x,
            y: v.y,
            s: v.s,
            pc: v.pc,
            p: v.p,
            jammed: v.jammed,
            cycles: v.cycles,
        }
    }

    /// Read `len` bytes from the CPU bus starting at `start` (wrapping at the
    /// 64 KiB boundary), side-effect-free. `len` is capped at 64 KiB so a
    /// malformed request can never over-allocate. Feeds the debugger hex view.
    ///
    /// v3.4.0 — empty in RA hardcore (a memory viewer is prohibited).
    pub fn debug_read_memory(&self, start: u16, len: u32) -> Vec<u8> {
        let len = (len as usize).min(0x1_0000);
        let mut g = self.lock();
        if refuse_hardcore(&g, rustynes_ra::hardcore::Feature::MemoryEditor).is_err() {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(len);
        let mut addr = start;
        for _ in 0..len {
            out.push(g.nes.peek(addr));
            addr = addr.wrapping_add(1);
        }
        drop(g);
        out
    }

    /// Disassemble `count` 6502 instructions starting at `pc` (the debugger code
    /// view). `count` is capped at 256. Reads a bounded byte window with the
    /// side-effect-free `peek`, so the disassembler runs over an owned buffer and
    /// never re-enters the core.
    pub fn debug_disassemble(&self, pc: u16, count: u32) -> Vec<DisasmRow> {
        let count = (count as usize).min(256);
        // Up to 3 bytes per instruction, plus a small tail so the final
        // instruction's operand is fully readable; capped at the address space.
        let window = count.saturating_mul(3).saturating_add(3).min(0x1_0000);
        let mut g = self.lock();
        // v3.4.0 — empty in RA hardcore (debuggers are prohibited).
        if refuse_hardcore(&g, rustynes_ra::hardcore::Feature::Debugger).is_err() {
            return Vec::new();
        }
        let mut buf = vec![0u8; window];
        let mut addr = pc;
        for slot in &mut buf {
            *slot = g.nes.peek(addr);
            addr = addr.wrapping_add(1);
        }
        drop(g);
        let lines = rustynes_core::rustynes_cpu::disasm::disassemble_at(
            |a| {
                let off = a.wrapping_sub(pc) as usize;
                buf.get(off).copied().unwrap_or(0)
            },
            pc,
            count,
        );
        lines
            .into_iter()
            .map(|l| DisasmRow {
                addr: l.addr,
                bytes: l.bytes,
                mnemonic: l.mnemonic.to_string(),
                operand: l.operand,
            })
            .collect()
    }

    // --- Foreign movie import (v1.9.9 "Workshop") ------------------------
    //
    // Each importer transcodes a foreign movie into the native `.rnm` byte
    // stream stamped with the CURRENTLY-loaded ROM's hash, then returns those
    // bytes — the host plays them via the existing [`Self::movie_play`] and/or
    // saves them as a `.rnm`. The core importers validate their input and return
    // a `Result` (they never panic on a malformed file); the only parsing the
    // bridge itself does is the `.bk2` ZIP member extraction below, which caps
    // member sizes. The produced movie is for the loaded ROM regardless of which
    // game the foreign file was authored against (it transcodes the input log).

    /// Import an `FCEUX` `.fm2` movie (UTF-8 text) and return the native `.rnm`
    /// bytes for the loaded ROM.
    ///
    /// # Errors
    /// [`MobileError::Movie`] if the bytes are not valid UTF-8 or not a parseable
    /// `.fm2`.
    pub fn movie_import_fm2(&self, bytes: Vec<u8>) -> Result<Vec<u8>, MobileError> {
        let text = String::from_utf8(bytes).map_err(|e| MobileError::Movie {
            reason: format!("fm2 is not valid UTF-8: {e}"),
        })?;
        let rom_sha = self.rom_sha256();
        let (movie, _meta) =
            rustynes_core::movie_interop::import_fm2(&text, rom_sha).map_err(|e| {
                MobileError::Movie {
                    reason: e.to_string(),
                }
            })?;
        Ok(movie.serialize())
    }

    /// Import a `BizHawk` `.bk2` movie (a ZIP archive containing `Header.txt` and
    /// `Input Log.txt`) and return the native `.rnm` bytes for the loaded ROM.
    ///
    /// # Errors
    /// [`MobileError::Movie`] if the archive is malformed, is missing either
    /// member, or the input log does not parse.
    pub fn movie_import_bk2(&self, bytes: Vec<u8>) -> Result<Vec<u8>, MobileError> {
        let (header, input_log) = read_bk2_members(&bytes)?;
        let rom_sha = self.rom_sha256();
        let (movie, _meta) = rustynes_core::bk2_interop::import_bk2(&header, &input_log, rom_sha)
            .map_err(|e| MobileError::Movie {
            reason: e.to_string(),
        })?;
        Ok(movie.serialize())
    }

    /// Import a Nestopia `.fcm` movie and return the native `.rnm` bytes for the
    /// loaded ROM.
    ///
    /// # Errors
    /// [`MobileError::Movie`] if the bytes are not a parseable `.fcm`.
    pub fn movie_import_fcm(&self, bytes: Vec<u8>) -> Result<Vec<u8>, MobileError> {
        let rom_sha = self.rom_sha256();
        let (movie, _meta) =
            rustynes_core::import_fcm(&bytes, rom_sha).map_err(|e| MobileError::Movie {
                reason: e.to_string(),
            })?;
        Ok(movie.serialize())
    }

    /// Import a Famtasia `.fmv` movie and return the native `.rnm` bytes for the
    /// loaded ROM.
    ///
    /// # Errors
    /// [`MobileError::Movie`] if the bytes are not a parseable `.fmv`.
    pub fn movie_import_fmv(&self, bytes: Vec<u8>) -> Result<Vec<u8>, MobileError> {
        let rom_sha = self.rom_sha256();
        let (movie, _meta) =
            rustynes_core::import_fmv(&bytes, rom_sha).map_err(|e| MobileError::Movie {
                reason: e.to_string(),
            })?;
        Ok(movie.serialize())
    }

    /// Import a `VirtuaNES` `.vmv` movie and return the native `.rnm` bytes for the
    /// loaded ROM.
    ///
    /// # Errors
    /// [`MobileError::Movie`] if the bytes are not a parseable `.vmv`.
    pub fn movie_import_vmv(&self, bytes: Vec<u8>) -> Result<Vec<u8>, MobileError> {
        let rom_sha = self.rom_sha256();
        let (movie, _meta) =
            rustynes_core::import_vmv(&bytes, rom_sha).map_err(|e| MobileError::Movie {
                reason: e.to_string(),
            })?;
        Ok(movie.serialize())
    }
}

/// v2.7.4 (frontend audit MOB-02) — refuse a buffer over [`MAX_ROM_BYTES`]
/// before anything copies it. Only zip entries were bounded before: a plain
/// image of any size went to the core, which copies the whole buffer and then
/// splits it into PRG and CHR, so a mistaken or hostile multi-hundred-MiB file
/// meant several allocations of that size on a device with a per-app memory
/// limit. The caller's own buffer already exists by the time this runs; the
/// check stops the copies after it.
fn check_rom_size(rom: &[u8]) -> Result<(), MobileError> {
    if rom.len() > MAX_ROM_BYTES {
        return Err(MobileError::RomLoad {
            reason: format!(
                "ROM file is {} bytes, which exceeds the {} MiB limit",
                rom.len(),
                MAX_ROM_BYTES / (1024 * 1024)
            ),
        });
    }
    Ok(())
}

/// If `bytes` is a ZIP archive (PK magic), extract the first NES-format entry
/// (`.nes` / `.fds` / `.unf` / `.unif`, and since v2.9.7 `.nsf` / `.nsfe`); otherwise return `bytes` unchanged. Lets
/// the host hand a still-compressed ROM straight through — the same convenience the
/// desktop has — without unzipping on the Kotlin/Swift side. A malformed archive or
/// a zip with no ROM entry falls back to the original bytes (the cartridge loader
/// then reports a clean error).
fn decompress_rom(bytes: Vec<u8>) -> Vec<u8> {
    use std::io::Read;
    // Bound both the declared size AND the actual read so a zip bomb (or a bogus huge
    // entry) can't OOM the app — any real NES/FDS/UNIF image is well under 16 MiB.
    const MAX_ENTRY_BYTES: u64 = MAX_ROM_BYTES as u64;
    if bytes.len() < 4 || &bytes[..4] != b"PK\x03\x04" {
        return bytes;
    }
    // The archive borrows `bytes`, so do every read inside this closure and hand
    // back an owned `Vec`; only then is it safe to fall back to moving `bytes`.
    let extracted = (|| {
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).ok()?;
        let idx = (0..archive.len()).find(|&i| {
            // zip 9: an entry whose name decodes as neither UTF-8 nor CP437
            // is skipped, the same as an unreadable entry.
            archive.by_index(i).is_ok_and(|e| {
                e.name().is_ok_and(|n| {
                    std::path::Path::new(n.as_ref())
                        .extension()
                        .is_some_and(|ext| {
                            ["nes", "fds", "unf", "unif", "nsf", "nsfe"]
                                .iter()
                                .any(|k| ext.eq_ignore_ascii_case(k))
                        })
                })
            })
        })?;
        let e = archive.by_index(idx).ok()?;
        if e.size() > MAX_ENTRY_BYTES {
            return None;
        }
        let mut out = Vec::new();
        e.take(MAX_ENTRY_BYTES).read_to_end(&mut out).ok()?;
        (!out.is_empty()).then_some(out)
    })();
    extracted.unwrap_or(bytes)
}

/// Extract a `.bk2`'s `Header.txt` + `Input Log.txt` members (v1.9.9). A `.bk2`
/// is a ZIP archive; this opens it, finds the two members by name
/// (case-insensitive), and reads each with a hard size cap so a malformed /
/// hostile archive can never OOM the app. Returns `(header, input_log)` text.
///
/// # Errors
/// [`MobileError::Movie`] if the bytes are not a ZIP, either member is missing /
/// oversized, or a member is not valid UTF-8.
fn read_bk2_members(bytes: &[u8]) -> Result<(String, String), MobileError> {
    use std::io::Read;
    // A `.bk2` text log is small; cap each member generously so a zip bomb can't
    // blow up. 16 MiB is far beyond any real movie's Header/Input Log.
    const MAX_MEMBER_BYTES: u64 = 16 * 1024 * 1024;
    let err = |reason: String| MobileError::Movie { reason };
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| err(format!("not a valid .bk2 (zip) archive: {e}")))?;

    let mut read_member = |wanted: &str| -> Result<String, MobileError> {
        // Match the member name case-insensitively on its final path component so
        // a `Header.txt` / `header.txt` / nested entry all resolve.
        let idx = (0..archive.len())
            .find(|&i| {
                archive.by_index(i).is_ok_and(|e| {
                    e.name().is_ok_and(|name| {
                        std::path::Path::new(name.as_ref())
                            .file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| n.eq_ignore_ascii_case(wanted))
                    })
                })
            })
            .ok_or_else(|| err(format!(".bk2 is missing '{wanted}'")))?;
        let entry = archive
            .by_index(idx)
            .map_err(|e| err(format!("cannot read '{wanted}': {e}")))?;
        if entry.size() > MAX_MEMBER_BYTES {
            return Err(err(format!("'{wanted}' is implausibly large")));
        }
        let mut buf = Vec::new();
        entry
            .take(MAX_MEMBER_BYTES)
            .read_to_end(&mut buf)
            .map_err(|e| err(format!("cannot read '{wanted}': {e}")))?;
        String::from_utf8(buf).map_err(|e| err(format!("'{wanted}' is not valid UTF-8: {e}")))
    };

    let header = read_member("Header.txt")?;
    let input_log = read_member("Input Log.txt")?;
    Ok((header, input_log))
}

/// v3.8.2 (S3.1) — run the PPU's per-pixel HD telemetry exactly while a pack is
/// loaded. Called wherever the pack or the console changes. It costs about a
/// tenth of the frame time, and until v3.8.2 every frame paid it, pack or not.
fn sync_hd_telemetry(g: &mut Inner) {
    let wanted = g.hd_pack.is_some();
    g.nes.set_hd_tile_telemetry(wanted);
}

/// The lock of a file. One whose holder panicked guards nothing that could be half done.
fn lock_file(file: &Mutex<()>) -> std::sync::MutexGuard<'_, ()> {
    file.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The body of [`NesController::composite_hd_frame`], under the lock (a free
/// function because the `#[uniffi::export]` impl admits only methods).
fn composite_hd_locked(g: &mut Inner) -> Vec<u8> {
    if g.hd_pack.is_none() {
        return Vec::new();
    }
    // Does nothing when the call sites did their work; it is here because the
    // compositor indexes the records, and an unarmed console has none.
    sync_hd_telemetry(g);
    // Snapshot the pack's watched memory (PPU bus or CPU bus per the tag bit).
    let watched_addrs = g
        .hd_pack
        .as_ref()
        .map_or_else(Vec::new, |c| c.watched_addresses().to_vec());
    let mut watched = rustynes_hdpack::hdpack::WatchedMemory::new();
    for tagged in watched_addrs {
        let lo = (tagged & 0xFFFF) as u16;
        let val = if tagged & rustynes_hdpack::hdpack::PPU_MEMORY_MARKER != 0 {
            g.nes.ppu_bus_peek(lo)
        } else {
            g.nes.cpu_bus_peek(lo)
        };
        watched.set(tagged, val);
    }
    let Some(comp) = g.hd_pack.as_mut() else {
        return Vec::new();
    };
    #[cfg(test)]
    injected_frame_fault();
    let hd_tiles = g.nes.hd_tile_source();
    let framebuffer = g.nes.framebuffer();
    let fetched = rustynes_hdpack::hdpack::HdFetched {
        ids: g.nes.hd_tile_content_ids(),
        bytes: g.nes.hd_tile_contents().as_flattened(),
    };
    comp.composite_fetched(framebuffer, hd_tiles, fetched, &watched)
        .to_vec()
}

/// Apply movie playback (drive input from the loaded movie) and recording (capture
/// the upcoming frame's input) around a tick. Called holding the lock, immediately
/// before `Nes::run_frame`.
fn pre_tick_movie(g: &mut Inner) {
    // Playback: drive input from the next movie frame, then advance the index.
    let pb = g.playback.as_mut().and_then(|(movie, idx)| {
        let fi = movie.frames.get(*idx).copied();
        if fi.is_some() {
            *idx += 1;
        }
        fi
    });
    if let Some(fi) = pb {
        // v2.9.8 — hold the movie's options against anything the host pushed
        // since the last frame, then drive all four ports.
        if let Some((movie, _)) = g.playback.as_ref() {
            let held = movie.options.apply_live(&mut g.nes);
            debug_assert!(held.is_ok(), "movie options re-apply");
        }
        fi.apply_to(&mut g.nes);
    }
    if pb.is_none() {
        // One without a frame.
        end_playback_if_over(g);
    }
    // Recording: hold the recording's options (v2.9.8), then capture the
    // inputs the upcoming frame will consume.
    if let Some(rec) = g.recorder.as_mut() {
        let held = rec.options().apply_live(&mut g.nes);
        debug_assert!(held.is_ok(), "captured options re-apply");
        rec.capture(&g.nes);
    }
}

/// Stop playback once the movie is exhausted.
///
/// After its last frame has run (v3.8.4): that frame is the movie's, and was run with the
/// player's options until then.
fn end_playback_if_over(g: &mut Inner) {
    let over = |(m, i): &(rustynes_core::Movie, usize)| *i >= m.frames.len();
    if g.playback.as_ref().is_some_and(over) {
        end_playback(g);
    }
}

/// v2.9.8 — end any movie playback and put the player's emulation options back
/// on the console ([`rustynes_core::HardwareOptions::restore_after_playback`]).
fn end_playback(g: &mut Inner) {
    g.playback = None;
    if let Some(opts) = g.playback_player_options.take() {
        let restored = opts.restore_after_playback(&mut g.nes);
        debug_assert!(restored.is_ok(), "player options re-apply");
    }
}

/// Run the loaded Lua script's `on_frame` callback after a tick. Errors are swallowed
/// (the host reads them via the script log) so a buggy script can't wedge the
/// emulator. Called holding the lock, after `Nes::run_frame`.
fn post_frame_script(g: &mut Inner) {
    if let Some(engine) = g.script.as_mut() {
        let _ = engine.on_frame(&mut g.nes);
    }
}

/// Drive one frame of `RetroAchievements` logic after a tick (v1.8.6). Polls the
/// HTTP completions, reconciles login/game-load, evaluates the achievement
/// triggers against the live CPU bus, refreshes the HUD model, and honours a
/// `Reset` request from the server. Called holding the lock, after the tick.
///
/// The disjoint field borrow (`&mut g.ra` for the session + `&g.nes` for the
/// read closure) is what lets the achievement engine read emulator memory while
/// the client is mutably borrowed — Rust splits the two `Inner` fields.
fn post_frame_ra(g: &mut Inner) {
    // Split the two `Inner` fields into disjoint mutable borrows: the RA client
    // needs `&mut`, and `cpu_bus_peek` also takes `&mut self` (it may settle the
    // open-bus latch). Borrowing the fields separately lets the read closure
    // drive `nes` while the client is mutably borrowed.
    let Inner { nes, ra, .. } = g;
    let Some(ra) = ra.as_mut() else { return };
    let reset = ra.do_frame(&mut |a| nes.cpu_bus_peek(a));
    ra.refresh_views();
    ra.expire_toasts();
    if reset {
        power_cycle_for_ra(g);
    }
    settle_ra(g);
}

/// v3.8.3 — let the server's answers in while no frame runs.
fn idle_ra(g: &mut Inner) {
    let Inner {
        nes, ra: Some(ra), ..
    } = g
    else {
        return;
    };
    let reset = ra.idle(&mut |a| nes.cpu_bus_peek(a));
    ra.refresh_views();
    ra.expire_toasts();
    if reset {
        power_cycle_for_ra(g);
    }
    settle_ra(g);
}

/// v3.8.2 — let a login that was under way when the session began be answered, and end
/// the hardcore of one that is refused. No achievement is evaluated: a rollback may
/// take the frame back.
fn poll_ra_in_netplay(g: &mut Inner) {
    let Inner {
        nes, ra: Some(ra), ..
    } = g
    else {
        return;
    };
    ra.expire_toasts();
    if ra.waits_for_server() {
        let _ = ra.idle(&mut |a| nes.cpu_bus_peek(a));
        settle_ra(g);
    }
}

/// A short human-readable label for a [`NatPhase`], for [`NpStatus::detail`].
fn nat_phase_detail(phase: &NatPhase) -> String {
    match phase {
        NatPhase::Registering => "Registering",
        NatPhase::Discovering => "Discovering",
        NatPhase::Exchanging => "Exchanging",
        NatPhase::Punching => "Punching",
        NatPhase::Relaying => "Relaying",
        NatPhase::Synced => "Synced",
        NatPhase::Failed(reason) => return reason.clone(),
    }
    .to_string()
}

/// A non-deterministic 64-bit seed for the NAT orchestrator's room-code +
/// STUN-transaction PRNG (v1.8.7). Drawn from wall-clock + the address of a
/// stack local so two concurrently-launched hosts don't collide on a room code.
///
/// This seeds ONLY host-side network orchestration — never the emulator core's
/// power-on PRNG — so the cross-platform determinism contract (same ROM + seed +
/// input ⇒ byte-identical state) is untouched: the core still cold-boots
/// deterministically when the session promotes to `InGame`.
fn nondeterministic_seed() -> u64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    // OS randomness first (v3.2.0): this seeds the room code and, through the
    // session RNG, the STUN / TURN transaction ids, which should not be
    // guessable. The time-and-address mix below is the fallback only.
    let mut buf = [0u8; 8];
    if getrandom::fill(&mut buf).is_ok() {
        return u64::from_le_bytes(buf);
    }
    // Truncating the 128-bit nanosecond count to 64 bits is intentional — this is
    // a PRNG seed, not a timestamp, so the discarded high bits don't matter.
    #[allow(clippy::cast_possible_truncation)]
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let stack = std::ptr::addr_of!(nanos) as u64;
    nanos ^ stack.rotate_left(17)
}

/// Drive a `Negotiating` netplay session one tick (v1.8.7 room-code path). Pumps
/// the [`NatConnect`] orchestrator (signaling + STUN/punch + TURN fallback). On
/// [`NatPhase::Synced`] it hands the open (punched) transport off to a
/// [`NetplayConnection`] and promotes the session to `Connecting` — which the
/// existing [`np_tick_connecting`] then drives through the `Sync` handshake and
/// into the [`RollbackSession`] (NO duplication of that tail). On
/// [`NatPhase::Failed`] it records an error and leaves `netplay = None`.
/// Returns a stalled tick (negotiation produces no emulator frame). Called
/// holding the lock, having `take()`n the session out.
///
/// ## Relay-fallback transport hand-off (v1.8.7 — wired)
///
/// For the direct / cone-NAT path, `NatConnect::into_connection` hands off the
/// hole-punched `UdpSocket`. For the **symmetric-NAT TURN-relay** path it hands
/// off a relay-backed [`UdpTransport`] built from the orchestrator's
/// `RelayUdpSocket` + the peer's relayed transport address — both are now a
/// single [`UdpTransport`] over an internal `Direct`/`Relayed` socket source, so
/// the existing [`NetplayConnection`] / [`RollbackSession`] drive either path
/// unchanged (no second session generic). We record `NatConnect::is_relayed`
/// into the sticky `netplay_relayed` flag here, since the `NatConnect` is
/// consumed by `into_connection` and the relayed-ness cannot be re-derived from
/// the live session later; [`NpStatus::relayed`] reads that flag.
fn np_tick_negotiating(g: &mut Inner, mut nat: NatConnect, is_host: bool) -> NpTick {
    match nat.pump() {
        NatPhase::Synced => {
            // The transport (direct OR relayed) is ready; record whether we fell
            // back to the relay BEFORE consuming the orchestrator, then hand the
            // connection off and converge on the existing Connecting → InGame
            // tail.
            g.netplay_relayed = nat.is_relayed();
            let conn = nat.into_connection();
            g.netplay = Some(NetplaySession::Connecting(Box::new(conn), is_host));
            NpTick::STALLED
        }
        NatPhase::Failed(reason) => {
            g.netplay = None;
            g.netplay_error = Some(format!("nat traversal failed: {reason}"));
            NpTick::STALLED
        }
        // Still registering / discovering / exchanging / punching / relaying —
        // keep negotiating.
        _ => {
            g.netplay = Some(NetplaySession::Negotiating(Box::new(nat), is_host));
            NpTick::STALLED
        }
    }
}

/// Drive a `Connecting` netplay session one tick (v1.8.6). Pumps the `Sync`
/// handshake; on `Synced` it power-cycles the core to the deterministic cold
/// boot (so frame 0 is byte-identical across peers — both ran a different number
/// of single-player frames before connecting) and promotes the bound transport
/// into a fresh [`RollbackSession`], storing it back as `InGame`. A handshake
/// timeout / rom-mismatch records an error and leaves `netplay = None`. Called
/// holding the lock, having `take()`n the session out.
fn np_tick_connecting(g: &mut Inner, mut conn: NetplayConnection, is_host: bool) -> NpTick {
    match conn.pump(0) {
        ConnectionState::Connecting => {
            g.netplay = Some(NetplaySession::Connecting(Box::new(conn), is_host));
        }
        ConnectionState::Synced => {
            let local_player = u8::from(!is_host); // host = 0 (P1), joiner = 1 (P2).
            enter_game(g, Box::new(conn.into_transport()), 2, local_player);
        }
        ConnectionState::Disconnected => {
            let why = match conn.disconnect_reason() {
                Some(DisconnectReason::RomMismatch) => {
                    "peer is running a different ROM".to_string()
                }
                Some(DisconnectReason::ConfigMismatch) => {
                    rustynes_netplay::CONFIG_MISMATCH_TEXT.to_string()
                }
                Some(DisconnectReason::EmulatorMismatch { ours, theirs }) => {
                    rustynes_netplay::emulator_mismatch_text(ours, theirs)
                }
                Some(DisconnectReason::HandshakeTimeout) => {
                    "handshake timed out (no peer answered)".to_string()
                }
                Some(DisconnectReason::PeerTimeout) => {
                    "peer stopped responding (connection timed out)".to_string()
                }
                None => "connection closed".to_string(),
            };
            g.netplay = None;
            g.netplay_error = Some(why);
        }
    }
    NpTick::STALLED
}

/// Begin the match over `transport`, as player `local_player` of `num_players`.
fn enter_game(g: &mut Inner, transport: SessionTransport, num_players: u8, local_player: u8) {
    // CRITICAL for cross-peer determinism: power-cycle to the cold boot
    // so the session's frame-0 checkpoint matches on every peer (see the
    // desktop `netplay_ui::enter_game`). v2.9.0: with cleared save
    // RAM too -- a power cycle now keeps battery RAM, and each peer's
    // own save would differ (CodeRabbit on #561) -- and with the
    // player's save held, so the session's RAM never reaches the host's
    // `.sav` (`Inner::battery_held`).
    NesController::hold_saves(g);
    // The session sets the adapter by its number of players, before every frame.
    let players_own = g.nes.four_score();
    g.four_score_held.get_or_insert(players_own);
    rustynes_core::power_on_for_movie(&mut g.nes);
    let config = SessionConfig {
        num_players,
        local_player,
        ..SessionConfig::default()
    };
    let identity = rustynes_netplay::SessionIdentity::of(&g.nes);
    let mut session = RollbackSession::new(config, transport, identity);
    if g.netplay_forensics {
        session.enable_forensics(rustynes_netplay::ForensicsConfig::default());
    }
    g.netplay_ended = None;
    g.netplay_stalled_ticks = 0;
    g.netplay = Some(NetplaySession::InGame(Box::new(session), local_player == 0));
}

/// Why a session of several players, or a joiner's handshake, did not come about.
fn mesh_failure(e: &MeshError, host_answered: Option<bool>) -> String {
    match (e, host_answered) {
        (MeshError::Timeout, Some(true)) => {
            "the host stopped answering, or its other players did not all join in time".into()
        }
        (MeshError::Timeout, Some(false)) => "handshake timed out (no peer answered)".into(),
        (MeshError::Timeout, None) => "the other players did not all join in time".into(),
        (MeshError::RomMismatch, _) => "peer is running a different ROM".into(),
        (MeshError::ConfigMismatch, _) => rustynes_netplay::CONFIG_MISMATCH_TEXT.into(),
        (MeshError::EmulatorMismatch { .. }, _) => e.to_string(),
    }
}

/// Gather the players of a session hosted for three or four, one tick.
fn np_tick_mesh_hosting(g: &mut Inner, mut host: Box<MeshHost>) -> NpTick {
    match host.pump() {
        Ok(None) => g.netplay = Some(NetplaySession::MeshHosting(host)),
        Ok(Some(transport)) => enter_game(g, Box::new(transport), host.num_players(), 0),
        Err(e) => g.netplay_error = Some(mesh_failure(&e, None)),
    }
    NpTick::STALLED
}

/// Wait for the host's answer, one tick.
fn np_tick_joining(g: &mut Inner, mut joiner: Box<MeshJoiner>) -> NpTick {
    match joiner.pump() {
        Ok(None) => g.netplay = Some(NetplaySession::Joining(joiner)),
        Ok(Some(transport)) => {
            let (num, local) = (joiner.num_players(), joiner.my_player());
            // `MeshJoiner` refuses a roster that puts this device out of range. This
            // is the second check, because `RollbackSession::new` only
            // `debug_assert!`s it, and a release build would index out of range.
            if (2..=4).contains(&num) && local < num {
                enter_game(g, Box::new(transport), num, local);
            } else {
                g.netplay_error = Some(format!(
                    "the host's roster is unusable (player {local} of {num})"
                ));
            }
        }
        Err(e) => g.netplay_error = Some(mesh_failure(&e, Some(joiner.host_answered()))),
    }
    NpTick::STALLED
}

/// v3.8.2 — how many ticks in a row a match may stand still before it ends with a
/// reason: five seconds at 60 Hz, the desktop's limit.
///
/// It stands still when the peer's inputs stop, and it stood for ever if they never
/// came back. Counted in ticks and not by the clock, because a phone that comes back
/// from another app has let time pass without giving the peer's messages a chance.
const NP_SILENT_TICKS: u32 = 300;

/// Drive an `InGame` rollback session one tick (v1.8.6): feed the local input,
/// advance the emulator, and map the [`AdvanceOutcome`] to an [`NpTick`]. A
/// [`NetplayError`] tears the session down to an error (a desync also sets the
/// sticky `netplay_desync` flag). Called holding the lock, having `take()`n the
/// session out.
fn np_tick_in_game(
    g: &mut Inner,
    mut session: RollbackSession<SessionTransport>,
    is_host: bool,
    local_mask: u8,
) -> NpTick {
    session.add_local_input(Buttons::from_bits_truncate(local_mask));
    match session.advance(&mut g.nes) {
        Ok(AdvanceOutcome {
            produced_frame,
            rolled_back,
            frame,
            ..
        }) => {
            g.netplay_stalled_ticks = if produced_frame {
                0
            } else {
                g.netplay_stalled_ticks + 1
            };
            if g.netplay_stalled_ticks >= NP_SILENT_TICKS {
                g.netplay_stalled_ticks = 0;
                g.netplay = None;
                g.netplay_error =
                    Some("peer connection lost (no data for several seconds)".to_string());
                return NpTick::STALLED;
            }
            g.netplay = Some(NetplaySession::InGame(Box::new(session), is_host));
            NpTick {
                produced_frame,
                rolled_back,
                stalled: !produced_frame,
                frame: u64::from(frame),
            }
        }
        Err(e) => {
            let desync = matches!(e, NetplayError::Desync { .. });
            // v3.7.0 — keep a desynced session with forensics on, so
            // `np_forensics` can finish the exchange.
            if desync
                && !matches!(
                    session.forensics_status(),
                    rustynes_netplay::ForensicsStatus::Off
                )
            {
                g.netplay_ended = Some((Box::new(session), std::time::Instant::now()));
            }
            g.netplay = None;
            g.netplay_error = Some(format!("netplay error: {e}"));
            g.netplay_desync = desync;
            NpTick::STALLED
        }
    }
}

/// Lazily create the `RetroAchievements` session on the first `ra_*` call, then
/// return a mutable handle to it. The session persists for the controller's life
/// (across ROM swaps); `hardcore` only seeds the initial flag when it is first
/// created (a later `ra_set_hardcore` overrides it).
/// v3.4.0 (`T-RA-HARDCORE`) — whether a hardcore `RetroAchievements` session is
/// active (the bridge's one hardcore predicate).
fn hardcore_active(g: &Inner) -> bool {
    g.ra.as_ref()
        .is_some_and(rustynes_ra::RaSession::hardcore_blocks)
}

/// v3.4.0 — refuse `feature` with [`MobileError::HardcoreBlocked`] when hardcore
/// forbids it. The rule is `rustynes_ra::hardcore`, the same table the desktop
/// enforces (RA's Hardcore Compliance Requirements, section B).
fn refuse_hardcore(g: &Inner, feature: rustynes_ra::hardcore::Feature) -> Result<(), MobileError> {
    if rustynes_ra::hardcore::refuses(feature, hardcore_active(g)) {
        Err(MobileError::HardcoreBlocked)
    } else {
        Ok(())
    }
}

/// v3.4.0 — the hardcore rules that must hold on every frame, whatever route
/// armed them, applied before the frame runs: a playing movie is stopped
/// (recorded-input playback is prohibited; recording is allowed), the core's
/// Game Genie codes are removed (cheats are disabled), and a loaded Lua script
/// is unloaded (scripting is prohibited). A no-op outside hardcore.
fn enforce_hardcore(g: &mut Inner) {
    use rustynes_ra::hardcore::{Feature, refuses};
    let on = hardcore_active(g);
    if refuses(Feature::MoviePlayback, on) && g.playback.is_some() {
        end_playback(g);
    }
    drop_hardcore_codes(g);
    if refuses(Feature::Scripting, on) {
        g.script = None;
    }
}

/// v3.4.0 — remove the core's Game Genie codes when hardcore is active
/// ("Cheats are disabled", mountable devices included). Called by
/// [`enforce_hardcore`] before the movie hook AND again after it in
/// `tick_frame`: a recording holds the options it captured at its start by
/// re-applying them every frame (`pre_tick_movie`), codes included, so a clear
/// made only before the hook would be undone for the frame it protects. Also
/// called when a recording starts, so a hardcore recording never captures one.
fn drop_hardcore_codes(g: &mut Inner) {
    if rustynes_ra::hardcore::refuses(rustynes_ra::hardcore::Feature::Cheats, hardcore_active(g))
        && g.nes.genie_codes().next().is_some()
    {
        // Kept for when hardcore ends (`settle_codes`), once: a recording puts the
        // same ones back every frame, and the player may have removed some since.
        if g.codes_waiting.is_none() {
            g.codes_waiting = Some(wanted_codes(g));
        }
        g.nes.clear_genie_codes();
    }
}

/// v3.8.2 — whether the player's Game Genie codes may not go into the console now.
/// Hardcore allows none. And codes change the program, so a movie would not replay
/// and a netplay session would part from its peer. The desktop's rule too
/// (`App::give_back_genie_codes`).
fn codes_must_wait(g: &Inner) -> bool {
    hardcore_active(g) || timeline_refusal(g).is_some()
}

/// The codes the player has on, which are not the console's while they wait or while
/// a movie is played with its own.
fn wanted_codes(g: &Inner) -> BTreeMap<u16, GenieCode> {
    if let Some(codes) = &g.codes_waiting {
        return codes.clone();
    }
    g.playback_player_options.as_ref().map_or_else(
        || g.nes.genie_codes().map(|c| (c.addr(), c.clone())).collect(),
        |options| {
            let codes = options.genie_codes.iter();
            codes
                .filter_map(|c| GenieCode::new(c).ok())
                .map(|c| (c.addr(), c))
                .collect()
        },
    )
}

/// Change the player's codes: in the console now, or once it may have them.
fn change_codes(g: &mut Inner, change: impl FnOnce(&mut BTreeMap<u16, GenieCode>)) {
    let mut codes = wanted_codes(g);
    change(&mut codes);
    g.codes_waiting = Some(codes);
    settle_codes(g);
}

/// Put everything of the player's that waits on the console, unless a movie or a
/// netplay session still holds its options: the picture corrections, the chip
/// revisions and the Game Genie codes.
///
/// Asked before every frame, where something they wait for ends, and before a recorder
/// or a netplay handshake takes the options as they are (v3.8.2, review on #845: a
/// setting changed during a recording was missing from the next one if no frame ran in
/// between).
fn settle_player(g: &mut Inner) {
    extras::sync_idle_corrections(g);
    extras::sync_idle_chips(g);
    settle_codes(g);
    if !netplay_owns_timeline(g)
        && let Some(enabled) = g.four_score_held.take()
    {
        for_each_console(g, |nes| nes.set_four_score(enabled));
    }
}

/// Make way for a new netplay session, and say who we are in it. The previous one is
/// dropped first, so that what waited for it counts.
///
/// Whoever calls this has everything that could still fail behind them (v3.8.3): the
/// room code is read and the socket is open. Before, a mistyped code or a port that
/// was taken ended the match that ran, and a desync report nobody had collected.
fn next_session_identity(g: &mut Inner) -> rustynes_netplay::SessionIdentity {
    g.netplay = None;
    g.netplay_error = None;
    g.netplay_last_stalled = false;
    g.netplay_relayed = false;
    g.netplay_ended = None;
    // That port goes with the session it was opened for. Kept, a later try to host on it
    // took the running match for the one that has it.
    g.netplay_port = 0;
    settle_player(g);
    rustynes_netplay::SessionIdentity::of(&g.nes)
}

/// Put a new session in the place that [`next_session_identity`] has cleared.
fn install_session(g: &mut Inner, session: NetplaySession) {
    g.netplay = Some(session);
    g.netplay_desync = false;
    g.netplay_last_stalled = true;
}

/// Put the codes that wait into the console, if it may have them by now. Asked
/// before every frame and where something they wait for ends.
fn settle_codes(g: &mut Inner) {
    if g.codes_waiting.is_none() || codes_must_wait(g) {
        return;
    }
    g.nes.clear_genie_codes();
    for code in g.codes_waiting.take().unwrap_or_default().values() {
        if let Err(e) = g.nes.add_genie_code(code.code()) {
            // Not expected: each has been decoded before.
            eprintln!("rustynes: Game Genie code {} lost: {e}", code.code());
        }
    }
}

/// v3.4.0 — set hardcore on the session (creating it if needed), applying RA's
/// mid-session rule: "Switching from casual mode to hardcore mode is not
/// allowed mid-session. This action must result in a full reset of the game"
/// (compliance requirements, section B; an automatic rejection otherwise).
///
/// Creating the session counts as a switch from casual: a session that does
/// not exist yet is created casual and then switched, so `ra_init(true)` and
/// `ra_set_hardcore(true)` on a fresh controller obey the same refusal and the
/// same reset. Until the v3.4.0 review (Codex and `CodeRabbit` on #613) a missing
/// session was created directly in hardcore, with no timeline check and no
/// reset, so a casual recording, and the Game Genie codes it holds, ran on into
/// a hardcore session.
///
/// v3.8.2 — the switch is what the player wants; it takes a login to be in force
/// (`rustynes_ra`'s crate docs have the table). Without one, ON is remembered and
/// resets nothing.
///
/// With one, switching ON while a movie or a netplay session owns the timeline is
/// refused (the reset would break the recording or desync the peer); the
/// session is still created, casual. Otherwise the forbidden features are torn
/// down and a single console is power-cycled, then `rc_client_reset` runs,
/// which also re-enables the processing rcheevos suspends at the switch. A Vs.
/// cabinet is outside RA's scope and is left running.
///
/// Returns whether hardcore is wanted after the call, which is what the host's
/// switch shows: `false` after a refused ON.
fn set_ra_hardcore(g: &mut Inner, hardcore: bool) -> bool {
    let blocked = timeline_refusal(g).is_some();
    let ra = ensure_ra(g, false);
    let before = ra.hardcore_wanted();
    ra.set_hardcore_wanted(hardcore);
    if ra.hardcore_due() && blocked {
        // Not switched on, nor off if it was wanted and is waiting already.
        ra.set_hardcore_wanted(before);
        return before;
    }
    start_ra_hardcore_if_due(g);
    settle_ra(g);
    g.ra.as_ref()
        .is_some_and(rustynes_ra::RaSession::hardcore_wanted)
}

/// v3.8.2 — put hardcore in force if it is due (`RaSession::hardcore_due`:
/// wanted, and logged in or logging in with a saved token). The only way in, and
/// it resets a console that has been played, so nothing done before it counts.
///
/// Asked when that may have changed (a login, the host's switch) and whenever the
/// console is powered on. A game that has just been opened ([`Inner::power_on`])
/// has nothing to reset. One that has been played is restarted for a login that has
/// succeeded, never for one that is still being tried and may fail. While a movie or
/// a netplay session owns the timeline the game stays a casual one, until the next
/// power-on. The desktop's `App::start_ra_hardcore_if_due` is the same rule.
fn start_ra_hardcore_if_due(g: &mut Inner) {
    let blocked = timeline_refusal(g).is_some();
    let played = g.dual.is_none() && g.power_on != Some(moment(&g.nes));
    let Some(ra) = g.ra.as_mut().filter(|ra| ra.hardcore_due()) else {
        return;
    };
    if played && ra.login != rustynes_ra::LoginState::LoggedIn {
        return;
    }
    if blocked {
        ra.notify(
            "This game goes on without hardcore, which starts at the next Power Cycle or game",
        );
        return;
    }
    if !ra.start_hardcore() {
        return;
    }
    enforce_hardcore(g);
    if played {
        power_cycle_for_ra(g);
        if let Some(ra) = g.ra.as_mut() {
            ra.notify("Hardcore mode is on, so the game was restarted");
        }
    } else if let Inner {
        nes, ra: Some(ra), ..
    } = g
    {
        // rcheevos waits for this once hardcore starts with a game loaded.
        ra.reset(&mut |a| nes.cpu_bus_peek(a));
    }
}

/// Where a console is on its timeline: it moves with every cycle, restore and reset.
const fn moment(nes: &Nes) -> (u64, u64) {
    (nes.cycle(), nes.timeline_generation())
}

/// v3.8.2 — act on what a poll of the session, or a call to it, changed: a login
/// that has just succeeded, and a hardcore that has ended, after which the
/// player's Game Genie codes come back.
fn settle_ra(g: &mut Inner) {
    let Some(ra) = g.ra.as_mut() else { return };
    let logged_in = ra.take_just_logged_in();
    settle_codes(g);
    if !logged_in {
        return;
    }
    start_ra_hardcore_if_due(g);
    // The apps ask for a game's achievements once. The session may have lost them
    // since, or have refused them because nobody was logged in.
    if let Inner {
        ra: Some(ra),
        ra_game: Some((rom, sha256)),
        ..
    } = g
        && ra.needs_game()
    {
        ra.load_game_again(rom, *sha256);
    }
}

/// v3.4.0 — the full reset RA requires when hardcore takes effect over a
/// running game, and on rcheevos' `Reset` request: a cold power cycle (a soft
/// reset would keep the RAM a casual session prepared), then `rc_client_reset`.
/// Before v3.4.0 the `Reset` request soft-reset the console and never called
/// `rc_client_reset`, so achievement processing stayed suspended for the rest
/// of the session after the player switched hardcore on.
fn power_cycle_for_ra(g: &mut Inner) {
    // With the player's own save, if a session before had it held.
    NesController::power_cycle_single(g);
    let Inner { nes, ra, .. } = g;
    if let Some(ra) = ra.as_mut() {
        ra.reset(&mut |a| nes.cpu_bus_peek(a));
    }
    g.coin_frames = 0;
    g.frozen = false;
}

fn ensure_ra(g: &mut Inner, hardcore: bool) -> &mut rustynes_ra::RaSession {
    if g.ra.is_none() {
        let config = rustynes_ra::RaConfig {
            enabled: false,
            username: String::new(),
            token: String::new(),
            hardcore,
        };
        // No test reaches the real server.
        g.ra = Some(if cfg!(test) {
            rustynes_ra::RaSession::without_network(&config)
        } else {
            rustynes_ra::RaSession::new(&config)
        });
    }
    g.ra.as_mut().expect("session just created")
}

/// Validate and convert an FFI `u32` port into a `0..=3` array index.
const fn port_index(port: u32) -> Result<usize, MobileError> {
    if port <= 3 {
        Ok(port as usize)
    } else {
        Err(MobileError::InvalidPort { port })
    }
}

/// v2.7.4 (frontend audit MOB-03) — run a hand-written FFI entry point's body,
/// turning a panic into `Err(message)` instead of letting it cross the
/// `extern "C"` boundary.
///
/// For the JNI (`rustynes-android`) and C-ABI (`rustynes-ios`) shims, which
/// `UniFFI` does not generate and so does not wrap. A panic escaping an
/// `extern "C"` function aborts the process (Rust 1.81+); caught here, the shim
/// logs the message and returns a harmless value -- a null handle, a dropped
/// frame -- and the app keeps running. The bridge's own frame paths use it
/// too (`NesController::contained_frame`), because `UniFFI`'s wrapping of a
/// non-throwing method hands the panic to the host as an error it does not
/// expect.
///
/// **Only effective in an unwinding build.** The workspace `release` profile
/// aborts on panic, so the mobile libraries are built with `release-mobile`,
/// which differs from it only in `panic = "unwind"`. Under `abort` this is a
/// plain call: nothing reaches the catch.
///
/// `AssertUnwindSafe` is deliberate. After a caught panic the renderer or sink
/// may be mid-update; every shim entry either replaces that state wholesale on
/// its next call (a frame upload, a resize) or only affects presentation, and
/// none of it is emulator state, so the determinism contract is untouched.
///
/// # Errors
/// The panic's message when `f` panicked (or a placeholder for a non-string
/// payload).
pub fn catch_ffi_panic<T>(f: impl FnOnce() -> T) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(|payload| {
        payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic with a non-string payload".to_owned())
    })
}

// A test-only fault injector for the frame paths' panic containment: the
// next frame body on this thread panics. Compiled out of every real build.
#[cfg(test)]
thread_local! {
    static PANIC_IN_NEXT_FRAME: core::cell::Cell<bool> = const { core::cell::Cell::new(false) };
}

#[cfg(test)]
fn panic_in_next_frame() {
    PANIC_IN_NEXT_FRAME.with(|c| c.set(true));
}

#[cfg(test)]
fn injected_frame_fault() {
    assert!(
        !PANIC_IN_NEXT_FRAME.with(|c| c.replace(false)),
        "injected mid-frame panic"
    );
}

/// The crate version string (`CARGO_PKG_VERSION`), exposed to the shells so the
/// About screen can render the native core version.
#[uniffi::export]
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// v3.4.1 — whether this build carries a hosted netplay base
/// (`RUSTYNES_HOSTED_BASE` at compile time; see [`rustynes_netplay::hosted`]).
///
/// The shells gate room-code play on it. `NpNetConfig::to_nat_config`
/// already treats an EMPTY signaling URL as "use the hosted lobby" when a base
/// is compiled in, but both apps refused to get that far: Android forwarded its
/// placeholder relay URL (non-empty, so never substituted) and disabled the
/// room-code buttons on it, and iOS accepted only an explicit `ws://` /
/// `wss://` URL. With this, a fresh install of a build that carries a base can
/// host and join with no setup, an explicit user URL still wins, and a build
/// without a base (F-Droid, a plain source build) behaves exactly as before.
#[uniffi::export]
pub fn np_hosted_available() -> bool {
    rustynes_netplay::hosted::resolve_base("").is_some()
}

/// v3.5.0 (`T-MOBILE-RELAY-VALIDATE`) — whether `url` is a signaling relay URL
/// the room-code connect path can dial.
///
/// The verdict is `rustynes_netplay::signaling_client::validate_signaling_url`,
/// the same parser `SignalingClient::connect` uses, so a URL this accepts is
/// one the bridge will dial as written and a URL it refuses is one the bridge
/// would have refused (or, before v3.5.0, silently dialled on the scheme's
/// default port: a non-numeric or out-of-range port). Both shells call this
/// in place of their own checks (Android's `RELAY_URL` regex, iOS's
/// `URL(string:)` plus a host test), so the three agree by construction; the
/// shared table in `crates/rustynes-netplay/testdata/relay_urls.tsv` pins the
/// verdicts. The shells trim user input before asking and treat an empty URL
/// as "use the hosted lobby" ([`np_hosted_available`]) before asking; this
/// function refuses the empty string and any surrounding whitespace.
#[uniffi::export]
pub fn np_validate_relay_url(url: String) -> bool {
    rustynes_netplay::signaling_client::validate_signaling_url(&url).is_ok()
}

/// v2.9.9 (re-audit NF-21) — the identity of `rom`, without building a console.
///
/// It is what [`NesController::rom_identity`] reports for a console built
/// from `rom`, so a host can key a library entry without the FDS BIOS a disk
/// would need to boot. Same preparation as a load: a
/// buffer over the size limit is refused and a `.zip` is unpacked first (the
/// game database's load-time correction rewrites only the header, which the
/// identity leaves out).
///
/// # Errors
/// [`MobileError::RomLoad`] for a buffer over the 16 MiB limit.
#[uniffi::export]
pub fn rom_identity_of_file(rom: Vec<u8>) -> Result<String, MobileError> {
    check_rom_size(&rom)?;
    let rom = decompress_rom(rom);
    Ok(hex_lower(&Nes::rom_identity_of(&rom)))
}

/// Lowercase hex of a digest (the hosts' key spelling, as their own
/// `sha256Hex` helpers write it).
fn hex_lower(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

/// The core's built-in 2C02 composite palette: 512 packed `0xAARRGGBB` values.
///
/// Each is a signed 32-bit integer so Kotlin reads an `Int`, indexed by the
/// palette-index framebuffer's `(emphasis << 6) | colour`.
///
/// v2.9.8: the Android netplay path turns that framebuffer into pixels
/// without advancing the core, and until now it did so with its own Kotlin
/// copy of the palette and of the emphasis rule. The copy kept the 13/16
/// attenuation after the core moved to the documented emphasis model
/// (`T-EMPHASIS-MODEL`), so emphasised netplay frames were tinted
/// differently from the same frames off netplay. Taking the table from the
/// core leaves one definition.
#[uniffi::export]
#[must_use]
pub fn default_palette_argb() -> Vec<i32> {
    use rustynes_core::rustynes_ppu::{PpuPalette, build_rgba_lut};
    build_rgba_lut(PpuPalette::Composite2C02)
        .iter()
        .map(|&[r, g, b, a]| i32::from_be_bytes([a, r, g, b]))
        .collect()
}

// Test-only accessor for the confirmed-entering digest, used by the loopback
// determinism check. Not part of the FFI surface (no `#[uniffi::export]`).
#[cfg(test)]
impl NesController {
    fn np_confirmed_digest_for_test(&self, frame: u32) -> Option<u64> {
        let g = self.lock();
        let d = match &g.netplay {
            Some(NetplaySession::InGame(session, _)) => session.confirmed_entering_digest(frame),
            _ => None,
        };
        drop(g);
        d
    }
}

#[cfg(test)]
#[path = "../../rustynes-core/tests/support/disk_game.rs"]
mod disk_game;
#[cfg(test)]
#[path = "../../rustynes-ra/src/fake_server.rs"]
#[allow(dead_code)] // the unlocks are for the desktop's tests
mod fake_server;

#[cfg(test)]
mod tests {
    use super::fake_server::{FakeServer, Login};
    use super::*;

    /// Give `ctrl` a session on `server`, as the first `ra_*` call would on the
    /// real one.
    fn use_server(ctrl: &NesController, server: &FakeServer) {
        let server = server.clone();
        ctrl.lock().ra = Some(rustynes_ra::RaSession::with_fetch(
            &rustynes_ra::RaConfig::default(),
            Box::new(move |r| server.answer(r.url, r.post)),
        ));
    }

    /// Run frames until the login is no longer under way.
    fn settle_login(ctrl: &NesController) -> RaLoginStatus {
        let start = std::time::Instant::now();
        loop {
            ctrl.step_frame();
            match ctrl.ra_login_status() {
                RaLoginStatus::LoggingIn => std::thread::yield_now(),
                settled => return settled,
            }
            assert!(
                start.elapsed().as_secs() < 10,
                "the login was never answered"
            );
        }
    }

    /// Log a player in with a typed password.
    fn log_in(ctrl: &NesController) {
        ctrl.ra_login_password(
            "User".into(),
            format!("for-the-test-{}", std::process::id()),
        );
        assert_eq!(settle_login(ctrl), RaLoginStatus::LoggedIn);
    }

    /// A console with a player logged in, casual.
    fn logged_in() -> Arc<NesController> {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        use_server(&ctrl, &FakeServer::default());
        log_in(&ctrl);
        ctrl
    }

    /// Put the session in hardcore past the bridge's own checks.
    fn switch_directly(ctrl: &NesController) {
        let mut g = ctrl.lock();
        let ra = g.ra.as_mut().expect("session");
        ra.set_hardcore_wanted(true);
        assert!(ra.start_hardcore());
        drop(g);
    }

    /// A minimal NROM-128 (mapper 0) image: 16 KiB PRG + 8 KiB CHR with the
    /// reset vector pointing at a tight `JMP $8000` loop, enough to boot and
    /// tick frames deterministically without any commercial ROM.
    pub fn tiny_nrom() -> Vec<u8> {
        let mut rom = vec![0u8; 16 + 16 * 1024 + 8 * 1024];
        rom[0..4].copy_from_slice(b"NES\x1a");
        rom[4] = 1; // 1 x 16 KiB PRG
        rom[5] = 1; // 1 x 8 KiB CHR
        // PRG starts at offset 16; reset vector at $FFFC-$FFFD -> $8000.
        let prg = 16;
        rom[prg] = 0x4c; // JMP $8000
        rom[prg + 1] = 0x00;
        rom[prg + 2] = 0x80;
        let reset = prg + 0x3ffc; // $FFFC within the 16 KiB window
        rom[reset] = 0x00;
        rom[reset + 1] = 0x80;
        rom
    }

    /// v2.9.8 — the netplay palette the Android shell reads is the core's own,
    /// emphasis included, packed `0xAARRGGBB`.
    #[test]
    fn default_palette_argb_is_the_cores_lut() {
        let argb = default_palette_argb();
        let lut = rustynes_core::rustynes_ppu::build_rgba_lut(
            rustynes_core::rustynes_ppu::PpuPalette::Composite2C02,
        );
        assert_eq!(argb.len(), 512);
        for (i, (&packed, &[r, g, b, a])) in argb.iter().zip(lut.iter()).enumerate() {
            assert_eq!(packed.to_be_bytes(), [a, r, g, b], "entry {i}");
        }
        // Emphasis is the documented model, not the old 13/16 attenuation:
        // colour $00 with red emphasis keeps nothing of the 13/16 result.
        let [_, r, g, b] = argb[1 << 6].to_be_bytes();
        let [_, r0, g0, b0] = argb[0x00].to_be_bytes();
        let old = |c: u8| u8::try_from((u16::from(c) * 13) >> 4).unwrap();
        assert_ne!((r, g, b), (r0, old(g0), old(b0)));
    }

    #[test]
    fn boots_and_runs_a_frame() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        let fb = ctrl.run_frame();
        assert_eq!(fb.len(), (FRAME_WIDTH * FRAME_HEIGHT * 4) as usize);
        assert_eq!(ctrl.frame(), 1);
    }

    /// v2.7.4 (frontend audit MOB-02): a buffer over the ROM cap is refused
    /// at the bridge, before the core copies it. A VALID image padded past the
    /// cap loaded on v2.7.3, because only zip entries were checked -- the
    /// cartridge loader ignores trailing bytes, so nothing else refused it.
    #[test]
    fn a_rom_over_the_size_cap_is_refused_at_the_bridge() {
        let mut rom = tiny_nrom();
        rom.resize(MAX_ROM_BYTES + 1, 0);
        match NesController::new(rom.clone(), DEFAULT_SAMPLE_RATE) {
            Err(MobileError::RomLoad { reason }) => {
                assert!(reason.contains("exceeds"), "{reason}");
            }
            Err(other) => panic!("wrong error: {other}"),
            Ok(_) => panic!("an oversized ROM loaded"),
        }
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        assert!(matches!(
            ctrl.load_rom(rom, DEFAULT_SAMPLE_RATE),
            Err(MobileError::RomLoad { .. })
        ));
        // Exactly at the cap is still accepted.
        let mut at_cap = tiny_nrom();
        at_cap.resize(MAX_ROM_BYTES, 0);
        assert!(ctrl.load_rom(at_cap, DEFAULT_SAMPLE_RATE).is_ok());
    }

    /// v2.7.4 (frontend audit MOB-01): input must not wait for the frame lock.
    /// Touch events arrive on the UI thread; on v2.7.3 `set_buttons` took the
    /// same mutex `run_frame` holds for a whole frame (and a rollback, and a
    /// script), so a slow frame stalled the UI. Here the lock is held by the
    /// test itself; the input call must still return.
    #[test]
    fn input_does_not_wait_for_the_frame_lock() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        let held = ctrl.lock();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                ctrl.set_buttons(0, 0x81).unwrap();
                ctrl.set_button(1, NesButton::Start, true).unwrap();
                tx.send((ctrl.buttons(0).unwrap(), ctrl.buttons(1).unwrap()))
                    .unwrap();
            });
            let got = rx.recv_timeout(std::time::Duration::from_secs(2));
            drop(held); // let a blocked thread finish either way
            assert_eq!(got, Ok((0x81, 0x08)), "input blocked on the frame lock");
        });
    }

    /// The masks set lock-free are latched into the core at the next frame.
    #[test]
    fn held_input_reaches_the_core_at_the_next_frame() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        ctrl.set_buttons(0, 0x81).unwrap();
        ctrl.set_button(1, NesButton::Up, true).unwrap();
        ctrl.step_frame();
        let (p1, p2) = {
            let g = ctrl.lock();
            (g.nes.buttons(0).bits(), g.nes.buttons(1).bits())
        };
        assert_eq!((p1, p2), (0x81, 0x10));
    }

    /// An NROM whose header sets the battery bit (flags 6 bit 1) and whose
    /// program writes its save RAM every frame: `LDA #$A5; STA $6000;
    /// INC $6001; JMP $C005`. `battery: false` clears the bit.
    pub fn battery_nrom(battery: bool) -> Vec<u8> {
        let mut v = b"NES\x1A".to_vec();
        v.extend_from_slice(&[1, 1, if battery { 0x02 } else { 0 }, 0]);
        v.resize(16, 0);
        let mut prg = vec![0xEAu8; 0x4000];
        prg[..11].copy_from_slice(&[
            0xA9, 0xA5, 0x8D, 0x00, 0x60, 0xEE, 0x01, 0x60, 0x4C, 0x05, 0xC0,
        ]);
        prg[0x3FFC] = 0x00;
        prg[0x3FFD] = 0xC0;
        v.extend_from_slice(&prg);
        v.extend(core::iter::repeat_n(0u8, 0x2000));
        v
    }

    /// v2.7.4 (frontend audit MOB-05 / AND-09): the bridge exposed no battery
    /// RAM, so neither mobile app could keep an in-game save. A save written in
    /// one session comes back in the next through the new API.
    #[test]
    fn a_battery_save_round_trips_through_the_bridge() {
        let ctrl = NesController::new(battery_nrom(true), DEFAULT_SAMPLE_RATE).expect("load");
        assert!(ctrl.has_battery());
        for _ in 0..3 {
            ctrl.step_frame();
        }
        let saved = ctrl.battery_ram();
        assert_eq!(saved.len(), 0x2000, "NROM's 8 KiB work RAM");
        assert_eq!(saved[0], 0xA5, "the program ran");

        // A fresh session (a relaunch) gets the bytes back before its first frame.
        let next = NesController::new(battery_nrom(true), DEFAULT_SAMPLE_RATE).expect("load");
        assert_eq!(next.battery_ram()[0], 0, "power-on RAM is not the save");
        next.load_battery_ram(saved.clone()).expect("load the save");
        assert_eq!(next.battery_ram(), saved);
    }

    /// v3.8.3: a `.sav` with both RAM chips of an MMC1 SOROM is taken, gives the second
    /// one, and is copied beside itself first.
    #[test]
    fn a_save_of_two_ram_chips_is_taken_and_kept() {
        let mut rom = battery_nrom(true);
        (rom[6], rom[7], rom[10]) = (0x12, 0x08, 0x77);
        let ctrl = NesController::new(rom, DEFAULT_SAMPLE_RATE).expect("load");
        assert_eq!(ctrl.battery_ram().len(), 0x2000);
        assert!(ctrl.accepts_battery_ram_len(0x4000));
        let both = [[0x11u8; 0x2000], [0x22; 0x2000]].concat();
        let path = std::env::temp_dir().join(format!("rustynes-chips-{}.sav", std::process::id()));
        std::fs::write(&path, &both).unwrap();
        ctrl.keep_longer_save(path.display().to_string());
        let kept = rustynes_gamedb::longer_save::copy_path(&path, 0);
        let copy = std::fs::read(&kept);
        let _ = std::fs::remove_file(&kept);
        // No copy: the app hears why, and does not save over the file.
        let names = (0..rustynes_core::save_copy::COPIES)
            .map(|n| rustynes_gamedb::longer_save::copy_path(&path, n));
        for name in names.clone() {
            std::fs::write(name, [0]).unwrap();
        }
        ctrl.keep_longer_save(path.display().to_string());
        // Asking again changes nothing (review on #863).
        let refused = [0; 2].map(|_| ctrl.load_battery_ram(both.clone()).is_err());
        let empty = ctrl.battery_ram();
        for name in names {
            let _ = std::fs::remove_file(name);
        }
        // Nor is that the next cartridge's trouble (v3.8.4).
        let mut other = battery_nrom(true);
        (other[6], other[7], other[10]) = (0x12, 0x08, 0x77);
        other[0x20] ^= 1;
        let switched = NesController::new(other.clone(), DEFAULT_SAMPLE_RATE).expect("load");
        switched.lock().longer_not_kept = Some("the last one's".into());
        assert!(switched.load_battery_ram(both.clone()).is_err(), "fixture");
        switched
            .load_rom(other, DEFAULT_SAMPLE_RATE)
            .expect("the next one");
        assert!(switched.load_battery_ram(both.clone()).is_ok());
        ctrl.keep_longer_save(path.display().to_string());
        let _ = (std::fs::remove_file(&path), std::fs::remove_file(&kept));
        assert_eq!(copy.unwrap(), both);
        assert_eq!(refused, [true; 2]);
        assert_eq!(empty, [0; 0x2000], "not loaded");
        ctrl.load_battery_ram(both).expect("the earlier layout");
        assert_eq!(ctrl.battery_ram(), [0x22; 0x2000]);
    }

    /// v2.9.0 (Copilot on #561): a power-on movie starts from cleared save
    /// RAM, and the host writes `battery_ram` whenever it changes, so the
    /// zeros replaced the player's save. For the rest of the session the
    /// bridge reports the RAM from before the movie; a new ROM ends that.
    #[test]
    fn a_power_on_movie_does_not_reach_the_save() {
        let ctrl = NesController::new(battery_nrom(true), DEFAULT_SAMPLE_RATE).expect("load");
        for _ in 0..3 {
            ctrl.step_frame();
        }
        let save = ctrl.battery_ram();
        assert_eq!(save[0], 0xA5);
        ctrl.movie_record_from_power_on();
        assert_eq!(
            ctrl.battery_ram(),
            save,
            "the movie's cleared RAM is not reported"
        );
        let movie = ctrl.movie_stop_recording();
        ctrl.movie_play(movie).expect("play");
        ctrl.step_frame();
        assert_eq!(
            ctrl.battery_ram(),
            save,
            "still the player's save after playback"
        );

        ctrl.load_rom(battery_nrom(true), DEFAULT_SAMPLE_RATE)
            .expect("reload");
        assert_eq!(
            ctrl.battery_ram()[0],
            0,
            "a new cartridge reports its own RAM"
        );
    }

    /// v3.8.2: a login after a movie restarts the game into hardcore, and that power
    /// cycle too gives the game its own save back.
    #[test]
    fn a_restart_into_hardcore_after_a_movie_brings_the_save_back() {
        let ctrl = NesController::new(battery_nrom(true), DEFAULT_SAMPLE_RATE).expect("load");
        use_server(&ctrl, &FakeServer::default());
        ctrl.ra_init(true);
        let mut save = ctrl.battery_ram();
        save[0x10] = 0x77;
        ctrl.load_battery_ram(save).expect("the player's save");
        ctrl.movie_record_from_power_on();
        ctrl.step_frame();
        ctrl.movie_stop_recording();
        log_in(&ctrl);
        assert!(ctrl.ra_hardcore());
        assert_eq!(ctrl.lock().nes.save_data()[0x10], 0x77);
        assert!(ctrl.lock().battery_held.is_none(), "and saving goes on");
    }

    /// v3.8.2: once the movie is over, a power cycle gives the game its own
    /// save back, and saving goes on. A Reset does not: work RAM, which holds
    /// the movie's progress, outlives it.
    #[test]
    fn a_power_cycle_after_a_movie_brings_the_save_back() {
        let ctrl = NesController::new(battery_nrom(true), DEFAULT_SAMPLE_RATE).expect("load");
        // `battery_nrom` never writes $6010, so this is the player's alone.
        let mut save = ctrl.battery_ram();
        save[0x10] = 0x77;
        ctrl.load_battery_ram(save).expect("the player's save");
        ctrl.movie_record_from_power_on();
        ctrl.step_frame();
        ctrl.power_cycle(); // refused: the movie has the console
        let movie = ctrl.movie_stop_recording();
        assert_ne!(movie, [] as [u8; 0]);
        let live = |c: &NesController| c.lock().nes.save_data()[0x10];
        ctrl.reset();
        assert_eq!(live(&ctrl), 0, "the movie's RAM is still in the console");
        assert!(ctrl.lock().battery_held.is_some(), "and still held off");

        ctrl.power_cycle();
        assert_eq!(live(&ctrl), 0x77, "the player's own save");
        assert!(ctrl.lock().battery_held.is_none());
        ctrl.lock().nes.save_data_mut()[0x10] = 0x78;
        assert_eq!(ctrl.battery_ram()[0x10], 0x78, "what is saved now is kept");
    }

    /// A disk game that writes for ever, and its BIOS: disk I/O on, the drive in
    /// write mode with the motor on, then $AB to the write register again and
    /// again. Every byte stored marks the disk dirty.
    pub fn disk_writing_game() -> (Arc<NesController>, Vec<u8>) {
        let mut bios = synthetic_fds_bios();
        bios[..18].copy_from_slice(&[
            0xA9, 0x01, 0x8D, 0x23, 0x40, // LDA #$01; STA $4023
            0xA9, 0x60, 0x8D, 0x25, 0x40, // LDA #$60; STA $4025
            0xA9, 0xAB, 0x8D, 0x24, 0x40, // LDA #$AB; STA $4024
            0x4C, 0x0A, 0xE0, // JMP $E00A
        ]);
        let ctrl = NesController::new_with_fds_bios(
            synthetic_fds_disk(1),
            Some(bios.clone()),
            DEFAULT_SAMPLE_RATE,
        )
        .expect("disk loads");
        (ctrl, bios)
    }

    /// A session's disk: one with another last byte, and written to.
    pub fn put_other_disk_in(ctrl: &NesController, bios: &[u8]) {
        let mut other = synthetic_fds_disk(1);
        *other.last_mut().expect("disk") = 0x5A;
        let mut theirs = Nes::from_disk(&other, bios).expect("disk");
        theirs.set_rom_identity(*ctrl.lock().nes.rom_sha256());
        let mut g = ctrl.lock();
        g.nes.restore(&theirs.snapshot()).expect("state");
        g.nes.clear_disk_dirty(); // what counts below is the game's own write
        drop(g);
        run_until_disk_dirty(ctrl);
    }

    pub fn run_until_disk_dirty(ctrl: &NesController) {
        for _ in 0..600 {
            if ctrl.lock().nes.disk_is_dirty() {
                return;
            }
            ctrl.step_frame();
        }
        panic!("fixture: the BIOS never wrote");
    }

    /// v3.8.2 (review on #838): a disk write the host had not stored when a movie
    /// began is stored from the player's disk during the movie, or is still due
    /// after it. Neither way is it lost, and neither way is it stored twice.
    #[test]
    fn a_disk_write_not_yet_stored_survives_a_movie() {
        for stored_during in [false, true] {
            let (ctrl, bios) = disk_writing_game();
            run_until_disk_dirty(&ctrl);
            let players = ctrl.disk_image_bytes();
            assert!(players != synthetic_fds_disk(1), "fixture: written to");

            ctrl.movie_record_from_power_on();
            put_other_disk_in(&ctrl, &bios); // the movie writes too
            assert!(ctrl.lock().nes.disk_image_bytes() != players, "fixture");
            assert!(ctrl.disk_is_dirty(), "still due");
            if stored_during {
                assert!(ctrl.disk_image_bytes() == players);
                ctrl.clear_disk_dirty();
                assert!(!ctrl.disk_is_dirty());
            }
            let _ = ctrl.movie_stop_recording();
            ctrl.power_cycle();
            assert_eq!(ctrl.disk_is_dirty(), !stored_during);
            assert!(ctrl.lock().nes.disk_image_bytes() == players);
        }
    }

    /// v3.8.2 (review on #838): a write of the game's that a movie cuts off is
    /// told, once; the desktop logs it as the session begins.
    #[test]
    fn a_disk_write_cut_off_by_a_movie_is_told() {
        // A refused movie cuts nothing off, and what is still to be told stays so.
        let other = NesController::new(battery_nrom(true), DEFAULT_SAMPLE_RATE).expect("load");
        other.movie_record_from_power_on();
        let foreign = other.movie_stop_recording();
        let (ctrl, _) = disk_writing_game();
        run_until_disk_dirty(&ctrl);
        assert!(ctrl.movie_play(foreign).is_err(), "a movie for another ROM");
        assert_eq!(ctrl.disk_save_refusal(false), None, "the drive still turns");
        assert!(
            ctrl.disk_save_refusal(true).is_some(),
            "were it closed here"
        );

        let (ctrl, _) = disk_writing_game();
        run_until_disk_dirty(&ctrl);
        ctrl.movie_record_from_power_on();
        assert!(ctrl.disk_save_refusal(false).is_some());
        assert_eq!(ctrl.disk_save_refusal(true), None, "told once");
    }

    /// v3.8.2: the disk is an FDS game's save, and a movie's writes to it are
    /// not the player's. Before, `disk_is_dirty` answered for the movie's disk
    /// and the app stored it over the player's file.
    #[test]
    fn a_movie_does_not_reach_the_disk_save() {
        let (ctrl, bios) = disk_writing_game();
        let write = || run_until_disk_dirty(&ctrl);
        let players = ctrl.disk_image_bytes();
        assert!(!ctrl.disk_is_dirty());

        ctrl.movie_record_from_power_on();
        put_other_disk_in(&ctrl, &bios);
        // Not `assert_eq!` on a disk: a failure would print all of it.
        assert!(ctrl.lock().nes.disk_image_bytes() != players, "fixture");
        assert!(!ctrl.disk_is_dirty(), "nothing of the player's to store");
        assert!(ctrl.disk_image_bytes() == players);
        // v3.8.2 — and its lost write is nobody's loss.
        assert_eq!(ctrl.disk_save_refusal(true), None);
        ctrl.clear_disk_dirty();
        let _ = ctrl.movie_stop_recording();
        assert!(!ctrl.disk_is_dirty(), "nor after its end");

        ctrl.power_cycle();
        assert!(ctrl.lock().nes.disk_image_bytes() == players, "given back");
        assert!(!ctrl.disk_is_dirty());
        write();
        assert!(ctrl.disk_is_dirty(), "and the game saves again");

        // v3.8.2 — the write goes on for ever, so closing here loses it.
        assert_eq!(ctrl.disk_save_refusal(false), None, "the drive still turns");
        assert!(ctrl.disk_save_refusal(true).is_some());
        assert_eq!(ctrl.disk_save_refusal(true), None, "told once");
    }

    /// A movie that cannot start leaves the console, and saving, unchanged.
    #[test]
    fn a_refused_movie_leaves_the_save_live() {
        let ctrl = NesController::new(battery_nrom(true), DEFAULT_SAMPLE_RATE).expect("load");
        // Another ROM must differ in its BODY. Since v2.9.8 a ROM's identity
        // (`Nes::rom_sha256`, which a movie records) leaves out the 16-byte
        // header, so the battery_nrom(false) twin this test used to build
        // differs only in the header and is now, correctly, the same game.
        let mut other_rom = battery_nrom(true);
        *other_rom.last_mut().expect("CHR") = 0xFF;
        let other = NesController::new(other_rom, DEFAULT_SAMPLE_RATE).expect("load");
        other.movie_record_from_power_on();
        let foreign = other.movie_stop_recording();
        assert!(ctrl.movie_play(foreign).is_err(), "a movie for another ROM");
        for _ in 0..3 {
            ctrl.step_frame();
        }
        assert_eq!(ctrl.battery_ram()[0], 0xA5, "the live RAM is reported");
    }

    /// A cartridge without the battery bit has nothing to persist, even though
    /// NROM exposes work RAM whatever the header says -- keying on the RAM
    /// slice would give a volatile cartridge a save it never had.
    #[test]
    fn a_cart_without_a_battery_has_nothing_to_persist() {
        let ctrl = NesController::new(battery_nrom(false), DEFAULT_SAMPLE_RATE).expect("load");
        assert!(!ctrl.has_battery());
        ctrl.step_frame();
        assert_eq!(ctrl.battery_ram(), [] as [u8; 0]);
        assert!(matches!(
            ctrl.load_battery_ram(vec![0; 0x2000]),
            Err(MobileError::Battery { .. })
        ));
    }

    /// A save of the wrong size is refused and leaves the cartridge untouched:
    /// a partial copy would mix two saves.
    #[test]
    fn a_battery_save_of_the_wrong_size_is_refused() {
        let ctrl = NesController::new(battery_nrom(true), DEFAULT_SAMPLE_RATE).expect("load");
        for _ in 0..3 {
            ctrl.step_frame();
        }
        let before = ctrl.battery_ram();
        for len in [0, 0x1FFF, 0x2001] {
            assert!(matches!(
                ctrl.load_battery_ram(vec![0x11; len]),
                Err(MobileError::Battery { .. })
            ));
        }
        assert_eq!(ctrl.battery_ram(), before);
    }

    /// v3.4.0 (`T-DATACH-EXT-EEPROM-BATTERY`): *Battle Rush*'s save through
    /// the bridge is the 384-byte image of both EEPROMs (the main unit's
    /// 24C02, then the cartridge's X24C01), and a v3.3.0 save of the same
    /// game, the 24C02's 256 bytes alone, still loads. The image is a mapper
    /// 157 NES 2.0 header with the battery bit and PRG-NVRAM byte 10 `$10`.
    #[test]
    fn a_datach_save_round_trips_both_eeproms_through_the_bridge() {
        let rom = || {
            let mut v = b"NES\x1A".to_vec();
            v.extend_from_slice(&[2, 0, 0xD2, 0x98, 0, 0, 0x10, 0x07]);
            v.resize(16, 0);
            let mut prg = vec![0xEAu8; 0x8000];
            for at in [0x7FFA, 0x7FFC, 0x7FFE] {
                prg[at] = 0x00;
                prg[at + 1] = 0xC0;
            }
            v.extend_from_slice(&prg);
            v
        };
        let ctrl = NesController::new(rom(), DEFAULT_SAMPLE_RATE).expect("load");
        assert!(ctrl.has_battery());
        let mut full = vec![0xFFu8; 384];
        full[0x37] = 0xC4;
        full[256 + 0x15] = 0x6B;
        assert_eq!(ctrl.battery_ram().len(), 384);
        ctrl.load_battery_ram(full.clone()).expect("the full image");
        assert_eq!(ctrl.battery_ram(), full);

        let next = NesController::new(rom(), DEFAULT_SAMPLE_RATE).expect("load");
        next.load_battery_ram(full[..256].to_vec())
            .expect("a v3.3.0 save");
        let got = next.battery_ram();
        assert_eq!(&got[..256], &full[..256]);
        assert!(
            got[256..].iter().all(|&b| b == 0xFF),
            "cartridge chip erased"
        );
        for len in [128, 255, 300, 385] {
            assert!(matches!(
                next.load_battery_ram(vec![0x11; len]),
                Err(MobileError::Battery { .. })
            ));
        }
        assert_eq!(next.battery_ram(), got, "a refusal changes nothing");
        // What the hosts ask before reading the file.
        for (len, takes) in [(384u64, true), (256, true), (255, false), (300, false)] {
            assert_eq!(next.accepts_battery_ram_len(len), takes, "{len}");
        }
        let plain = NesController::new(battery_nrom(true), DEFAULT_SAMPLE_RATE).expect("load");
        assert!(plain.accepts_battery_ram_len(0x2000));
        assert!(
            !plain.accepts_battery_ram_len(256),
            "only the Datach's old size"
        );
        let volatile = NesController::new(battery_nrom(false), DEFAULT_SAMPLE_RATE).expect("load");
        assert!(
            !volatile.accepts_battery_ram_len(0x2000),
            "no battery, no save"
        );
    }

    /// v2.7.4 (MOB-03): a panic inside a shim body becomes an error value
    /// carrying its message; a normal return passes through untouched.
    #[test]
    fn a_panic_in_an_ffi_body_is_caught_with_its_message() {
        assert_eq!(catch_ffi_panic(|| 7), Ok(7));
        let err = catch_ffi_panic(|| -> u32 { panic!("resize with a zero-size surface") });
        assert_eq!(err, Err("resize with a zero-size surface".to_owned()));
        let n = 3;
        let err = catch_ffi_panic(|| -> u32 { panic!("frame {n} out of range") });
        assert_eq!(err, Err("frame 3 out of range".to_owned()));
    }

    #[test]
    fn rejects_garbage_rom() {
        // `NesController` is a UniFFI object (no `Debug`), so match rather than
        // `unwrap_err` to avoid requiring `Debug` on the `Ok` arm.
        match NesController::new(vec![0u8; 8], DEFAULT_SAMPLE_RATE) {
            Err(MobileError::RomLoad { .. }) => {}
            Err(other) => panic!("wrong error: {other}"),
            Ok(_) => panic!("garbage ROM unexpectedly loaded"),
        }
    }

    #[test]
    fn button_press_release_preserves_other_bits() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        ctrl.set_button(0, NesButton::A, true).unwrap();
        ctrl.set_button(0, NesButton::Start, true).unwrap();
        assert_eq!(
            ctrl.buttons(0).unwrap(),
            (Buttons::A | Buttons::START).bits()
        );
        ctrl.set_button(0, NesButton::A, false).unwrap();
        assert_eq!(ctrl.buttons(0).unwrap(), Buttons::START.bits());
    }

    #[test]
    fn invalid_port_is_rejected() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        assert!(matches!(
            ctrl.set_buttons(4, 0xff),
            Err(MobileError::InvalidPort { port: 4 })
        ));
    }

    #[test]
    fn save_state_round_trips() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        for _ in 0..10 {
            ctrl.step_frame();
        }
        let blob = ctrl.save_state();
        for _ in 0..10 {
            ctrl.step_frame();
        }
        let later = ctrl.frame();
        ctrl.load_state(blob).expect("restore");
        assert_eq!(ctrl.frame(), 10);
        assert_ne!(later, 10);
    }

    #[test]
    fn load_state_preserves_held_input() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        ctrl.step_frame();
        let blob = ctrl.save_state();
        // Hold A, then restore a state captured before A was held: the host mask
        // must survive (and be re-applied to the core) rather than be lost.
        ctrl.set_button(0, NesButton::A, true).unwrap();
        ctrl.load_state(blob).expect("restore");
        assert_eq!(ctrl.buttons(0).unwrap(), Buttons::A.bits());
        // ...and it reaches the core on the next frame (MOB-01's latch).
        ctrl.step_frame();
        assert_eq!(ctrl.lock().nes.buttons(0), Buttons::A);
    }

    #[test]
    fn info_reports_nrom() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        let info = ctrl.info();
        assert_eq!(info.mapper_id, 0);
        assert_eq!(info.region, NesRegion::Ntsc);
    }

    // --- Creator / power tools (v1.9.9 "Workshop") -----------------------

    #[test]
    fn genie_codes_round_trip() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        assert!(ctrl.cheat_genie_codes().is_empty());
        // "GOSSIP" is a canonical valid 6-character Game Genie code.
        ctrl.cheat_add_genie("GOSSIP".to_string())
            .expect("valid genie code");
        let codes = ctrl.cheat_genie_codes();
        assert_eq!(codes.len(), 1);
        assert_eq!(codes[0].code, "GOSSIP");
        assert!((0x8000..=0xFFFF).contains(&codes[0].addr));
        ctrl.cheat_remove_genie("GOSSIP".to_string());
        assert!(ctrl.cheat_genie_codes().is_empty());
    }

    #[test]
    fn genie_rejects_bad_code() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        match ctrl.cheat_add_genie("NOPE".to_string()) {
            Err(MobileError::Cheat { .. }) => {}
            other => panic!("expected Cheat error, got {other:?}"),
        }
        assert!(ctrl.cheat_genie_codes().is_empty());
    }

    #[test]
    fn raw_ram_poke_peek_round_trips() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        ctrl.poke_ram(0x0010, 0x42);
        assert_eq!(ctrl.peek_byte(0x0010), 0x42);
    }

    #[test]
    fn debug_cpu_state_is_observational() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        ctrl.step_frame();
        let before = ctrl.frame();
        let regs = ctrl.debug_cpu_state();
        // The tight `JMP $8000` loop keeps the PC parked in the reset window.
        assert!(!regs.jammed);
        assert!((0x8000..=0x8002).contains(&regs.pc));
        // Reading debug state must NOT advance the core.
        assert_eq!(ctrl.frame(), before);
    }

    #[test]
    fn debug_read_memory_caps_length_and_reads_prg() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        let win = ctrl.debug_read_memory(0x8000, 16);
        assert_eq!(win.len(), 16);
        assert_eq!(win[0], 0x4C, "PRG at $8000 is the JMP opcode");
        // An over-large request is capped at the 64 KiB address space.
        assert_eq!(ctrl.debug_read_memory(0, u32::MAX).len(), 0x1_0000);
    }

    #[test]
    fn debug_disassemble_decodes_reset_loop() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        let rows = ctrl.debug_disassemble(0x8000, 4);
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].addr, 0x8000);
        assert_eq!(rows[0].mnemonic, "JMP");
        // The count is capped so a hostile request can't allocate unbounded.
        assert_eq!(ctrl.debug_disassemble(0x8000, u32::MAX).len(), 256);
    }

    #[test]
    fn foreign_movie_import_errors_gracefully() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        // Malformed input must surface a clean Movie error, never panic / OOB.
        assert!(matches!(
            ctrl.movie_import_fm2(vec![0xFF, 0xFE, 0xFF]),
            Err(MobileError::Movie { .. })
        ));
        assert!(matches!(
            ctrl.movie_import_bk2(b"not a zip".to_vec()),
            Err(MobileError::Movie { .. })
        ));
        assert!(matches!(
            ctrl.movie_import_fcm(b"garbage".to_vec()),
            Err(MobileError::Movie { .. })
        ));
        assert!(matches!(
            ctrl.movie_import_fmv(b"garbage".to_vec()),
            Err(MobileError::Movie { .. })
        ));
        assert!(matches!(
            ctrl.movie_import_vmv(b"garbage".to_vec()),
            Err(MobileError::Movie { .. })
        ));
    }

    // The happy path: a minimal but valid `.fm2` transcodes to non-empty native
    // `.rnm` bytes that `movie_play` accepts. The header needs only a leading
    // `version 3` line (per `import_fm2`'s required-first-key contract); the
    // ROM's SHA-256 is supplied internally by the bridge (not carried in the
    // `.fm2`), so any loaded ROM works. Two input-log lines (`|c|p0|p1|port2|`,
    // each pad an 8-char `RLDUTSBA` field) exercise the frame path: line 1 is
    // all-released, line 2 presses A (last column).
    #[test]
    fn fm2_import_happy_path_transcodes_and_plays() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        let fm2 = "version 3\n\
                   |0|........|........||\n\
                   |0|.......A|........||\n";
        let rnm = ctrl
            .movie_import_fm2(fm2.as_bytes().to_vec())
            .expect("minimal valid .fm2 must transcode");
        assert!(!rnm.is_empty(), "transcode must yield native .rnm bytes");
        // The produced movie is power-on anchored against the loaded ROM, so
        // playback must accept it.
        ctrl.movie_play(rnm).expect("native .rnm must replay");
        // ADR 0028: a freshly-transcoded (current-epoch) movie is NOT pre-v2.0.0,
        // so no host warning is queued and `drain_warnings` stays empty.
        assert!(
            ctrl.drain_warnings().is_empty(),
            "a current-epoch .rnm must not raise the pre-Timebase movie warning",
        );
    }

    // v2.9.8 (ADR 0044): a movie older than `.rnm` format 3 does not record the
    // emulation options it ran with, so `movie_play` refuses it with an error that
    // says to re-record it, and queues no warning (the pre-v2.0.0 "Timebase"
    // warning it used to raise for version-1 movies can no longer arise). The old
    // blob is synthesized by rewriting the 2-byte LE version field of a valid
    // current movie.
    #[test]
    fn a_movie_older_than_format_3_is_refused_without_a_warning() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        let fm2 = "version 3\n\
                   |0|........|........||\n\
                   |0|.......A|........||\n";
        let mut rnm = ctrl
            .movie_import_fm2(fm2.as_bytes().to_vec())
            .expect("minimal valid .fm2 must transcode");
        assert_eq!(
            u16::from_le_bytes([rnm[8], rnm[9]]),
            rustynes_core::MOVIE_FORMAT_VERSION,
            "transcoded movie must carry the current MOVIE_FORMAT_VERSION",
        );
        for old in [1u16, 2] {
            rnm[8..10].copy_from_slice(&old.to_le_bytes());
            let err = ctrl
                .movie_play(rnm.clone())
                .expect_err("an old .rnm must be refused");
            assert!(
                err.to_string().contains("re-record"),
                "the error says what to do: {err}"
            );
            assert!(!ctrl.movie_is_playing());
            assert!(
                ctrl.drain_warnings().is_empty(),
                "a refusal queues no warning"
            );
        }
    }

    // v2.0.3 host-i18n (PR #235 follow-up): the machine-readable `HostWarning` code
    // must (a) map to the EXACT legacy English string via `message()` /
    // `host_warning_message` — so the default `drain_warnings` stays byte-identical and
    // the desktop/wasm parity is unchanged — and (b) be drainable as codes via the new
    // additive `drain_warning_codes`, which shares (and clears) the same queue.
    #[test]
    fn host_warning_code_maps_to_exact_legacy_english() {
        // The canonical pre-v2.0.3 string, reconstructed independently of the enum so a
        // drift in `HostWarning::message` is caught. This is the concatenation of the
        // original multi-line literal `movie_play` used to push verbatim.
        let expected = "this movie was recorded on a pre-v2.0.0 build -- input replay \
             proceeds, but exact framebuffer/audio reproduction is not guaranteed across \
             the engine-timebase boundary (see ADR 0028)";
        assert_eq!(
            HostWarning::PreTimebaseMovie.message(),
            expected,
            "the code must render the exact legacy English (byte-identical default drain)",
        );
        // The exported free function is the host-facing accessor for the same text.
        assert_eq!(
            host_warning_message(HostWarning::PreTimebaseMovie),
            expected
        );
        // Display delegates to the same message.
        assert_eq!(format!("{}", HostWarning::PreTimebaseMovie), expected);

        // Since v2.9.8 no path produces this code (a pre-format-3 movie is
        // refused before playback), so the shared-queue half of this test lives
        // with the remaining producer, the panic-recovery `RecoveredFromInternalError` code.
    }

    // v1.8.6 — the RA bridge surfaces the lazy session + the login lifecycle.
    #[test]
    fn ra_session_created_lazily_and_hardcore_round_trips() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        // No `ra_*` call yet → no session.
        assert!(!ctrl.ra_is_enabled());
        assert_eq!(ctrl.ra_login_status(), RaLoginStatus::LoggedOut);
        assert!(ctrl.ra_user().is_none());

        // Wanted, which the host's switch shows, and not in force: no login.
        assert!(ctrl.ra_init(true));
        assert!(ctrl.ra_is_enabled());
        assert!(!ctrl.ra_hardcore());
        assert!(!ctrl.ra_set_hardcore(false));

        // `ra_game_summary` is a fixed-width flat vector even with no game.
        assert_eq!(ctrl.ra_game_summary().len(), 6);
        assert!(ctrl.ra_achievement_list().is_empty());
    }

    // v1.8.6 — a token login that fails says so in a toast. Until v3.8.2 this
    // asked the real server, with a made-up user, and accepted no answer.
    #[test]
    fn ra_token_login_surfaces_error_toast() {
        for offline in [false, true] {
            let server = FakeServer::new(Login::Refuse);
            server.set_offline(offline);
            let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
            use_server(&ctrl, &server);
            ctrl.ra_login_token("nobody".to_string(), "deadbeeftoken".to_string());
            assert_eq!(ctrl.ra_login_status(), RaLoginStatus::LoggingIn);
            assert_eq!(settle_login(&ctrl), RaLoginStatus::Error);
            assert!(ctrl.ra_poll_toasts().iter().any(|t| t.is_error));
        }
    }

    /// v3.8.2 — the phone apps' order at a game's start: `ra_init`, then the
    /// saved login. Hardcore counts while it is tried, and ends, giving the codes
    /// back, if it fails.
    #[test]
    fn a_saved_login_is_hardcore_until_it_fails() {
        for accepted in [true, false] {
            let server = FakeServer::new(Login::Hold);
            let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
            ctrl.cheat_add_genie("SXIOPO".into()).expect("casual");
            use_server(&ctrl, &server);
            assert!(ctrl.ra_init(true));
            assert!(!ctrl.ra_hardcore());
            ctrl.ra_login_token("User".into(), "ApiToken".into());
            assert!(ctrl.ra_hardcore());
            ctrl.step_frame();
            assert!(ctrl.cheat_genie_codes().is_empty());
            let state = ctrl.save_state();
            assert!(ctrl.load_state(state.clone()).is_err());
            let before = ctrl.lock().nes.frame();
            server.set_login(if accepted {
                Login::Accept
            } else {
                Login::Refuse
            });
            settle_login(&ctrl);
            assert!(ctrl.lock().nes.frame() > before, "no restart");
            assert_eq!(ctrl.ra_hardcore(), accepted);
            assert_eq!(ctrl.cheat_genie_codes().is_empty(), accepted);
            assert_eq!(ctrl.load_state(state).is_err(), accepted);
        }
    }

    /// v3.8.2 — a power cycle is one, also when it starts a hardcore that waited.
    #[test]
    fn a_power_cycle_into_hardcore_is_one_power_cycle() {
        let ctrl = logged_in();
        ctrl.movie_record_from_here();
        ctrl.step_frame();
        ctrl.ra_logout();
        ctrl.ra_init(true);
        log_in(&ctrl);
        ctrl.movie_stop_recording();
        assert!(!ctrl.ra_hardcore(), "it waits");
        let before = ctrl.lock().nes.timeline_generation();
        ctrl.power_cycle();
        assert!(ctrl.ra_hardcore());
        assert_eq!(ctrl.lock().nes.timeline_generation(), before + 1);
    }

    /// v3.8.2 — a saved login made while a game is played, which the server then
    /// refuses, costs the player nothing. One it accepts restarts the game then.
    /// RAM edited in a game that has run no frame counts as played.
    #[test]
    fn only_an_accepted_login_restarts_a_game_that_was_played() {
        for (accepted, frames) in [(false, 30), (true, 30), (false, 0), (true, 0)] {
            let server = FakeServer::new(Login::Hold);
            let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
            use_server(&ctrl, &server);
            ctrl.ra_init(true);
            for _ in 0..frames {
                ctrl.step_frame();
            }
            ctrl.poke_ram(0x0300, 0x5A);
            ctrl.ra_login_token("User".into(), "expired".into());
            assert!(!ctrl.ra_hardcore(), "not while it is tried");
            ctrl.step_frame();
            assert_eq!(ctrl.peek_byte(0x0300), 0x5A);
            server.set_login(if accepted {
                Login::Accept
            } else {
                Login::Refuse
            });
            settle_login(&ctrl);
            assert_eq!(ctrl.ra_hardcore(), accepted);
            assert_eq!(ctrl.lock().nes.peek(0x0300) != 0x5A, accepted, "restarted");
        }
    }

    /// The codes the console runs with, and those the app is shown.
    fn codes(ctrl: &NesController) -> (Vec<String>, Vec<String>) {
        let g = ctrl.lock();
        let console = g.nes.genie_codes().map(|c| c.code().into()).collect();
        drop(g);
        let shown = ctrl.cheat_genie_codes().into_iter().map(|c| c.code);
        (console, shown.collect())
    }

    /// v3.8.2 — codes change the program, so they do not come back into a console that
    /// a recording has: the movie would not replay. They do once it is over, before
    /// another frame runs.
    #[test]
    fn codes_wait_for_the_end_of_a_recording() {
        let ctrl = logged_in();
        ctrl.cheat_add_genie("SXIOPO".into()).expect("casual");
        ctrl.ra_init(true);
        assert!(ctrl.cheat_genie_codes().is_empty());
        ctrl.movie_record_from_here();
        ctrl.step_frame();
        ctrl.ra_logout();
        assert!(!ctrl.ra_hardcore());
        for _ in 0..3 {
            assert!(codes(&ctrl).0.is_empty(), "the movie has none");
            ctrl.step_frame();
        }
        ctrl.movie_stop_recording();
        assert_eq!(codes(&ctrl).0, ["SXIOPO"]);
    }

    /// v3.8.2 — nor does a change to them reach the console of a movie or of a netplay
    /// session, whose peer would go on without it. The app is shown what will be on.
    #[test]
    fn a_code_changed_during_a_session_waits_for_its_end() {
        type Step = fn(&NesController);
        let sessions: [(&str, Step, Step, Step); 3] = [
            (
                "recording",
                NesController::movie_record_from_here,
                NesController::step_frame,
                |c| drop(c.movie_stop_recording()),
            ),
            (
                "playback",
                |c| {
                    c.movie_record_from_power_on();
                    for _ in 0..30 {
                        c.step_frame();
                    }
                    let movie = c.movie_stop_recording();
                    c.movie_play(movie).expect("play");
                },
                NesController::step_frame,
                NesController::movie_stop,
            ),
            (
                "netplay",
                |c| {
                    c.np_host(0, 2).expect("host bind");
                },
                |c| {
                    c.np_advance_frame(0);
                },
                NesController::np_leave,
            ),
        ];
        for (what, start, step, stop) in sessions {
            let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
            ctrl.cheat_add_genie("SXIOPO".into()).expect("free");
            ctrl.cheat_add_genie("AAAAAA".into()).expect("free");
            let both = codes(&ctrl).0;
            assert_eq!(both.len(), 2);
            start(&ctrl);
            step(&ctrl);
            assert_eq!(codes(&ctrl).0, both, "{what}: it began with them");
            ctrl.cheat_remove_genie("aaaaaa".into());
            ctrl.cheat_add_genie("GOSSIP".into()).expect("it waits");
            assert!(
                ctrl.cheat_add_genie("NOPE".into()).is_err(),
                "still checked"
            );
            step(&ctrl);
            let (console, shown) = codes(&ctrl);
            assert_eq!(console, both, "{what}: goes on as it began");
            assert_eq!(shown.len(), 2, "{what}: {shown:?}");
            assert!(shown.contains(&"GOSSIP".into()) && shown.contains(&"SXIOPO".into()));
            stop(&ctrl);
            assert_eq!(codes(&ctrl).0, shown, "{what}: over");
        }
    }

    /// v3.8.2 — a recording started over another one is a new session: it begins with
    /// the codes the player has on by then.
    #[test]
    fn a_recording_over_another_begins_with_the_codes_that_waited() {
        type Start = fn(&NesController);
        let starts: [Start; 2] = [
            NesController::movie_record_from_power_on,
            NesController::movie_record_from_here,
        ];
        for start in starts {
            let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
            ctrl.cheat_add_genie("SXIOPO".into()).expect("free");
            start(&ctrl);
            ctrl.cheat_clear_genie();
            ctrl.cheat_add_genie("GOSSIP".into()).expect("it waits");
            ctrl.step_frame();
            assert_eq!(codes(&ctrl).0, ["SXIOPO"]);
            start(&ctrl);
            ctrl.step_frame();
            assert_eq!(codes(&ctrl).0, ["GOSSIP"]);
            assert!(ctrl.movie_is_recording());
        }
    }

    /// v3.8.2 — a movie cannot carry a RAM edit, and a netplay peer does not get it.
    #[test]
    fn ram_is_not_edited_during_a_session() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        let edit = |value| {
            ctrl.poke_ram(0x0300, value);
            ctrl.peek_byte(0x0300) == value
        };
        assert!(edit(1));
        ctrl.movie_record_from_here();
        assert!(!edit(2), "recording");
        ctrl.movie_stop_recording();
        assert!(edit(3));
        ctrl.np_host(0, 2).expect("host bind");
        assert!(!edit(4), "netplay");
        ctrl.np_leave();
        assert!(edit(5));
    }

    /// v3.8.2 — a saved login still under way when a netplay session begins is
    /// answered during it.
    #[test]
    fn a_login_is_answered_during_netplay() {
        let server = FakeServer::new(Login::Hold);
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        use_server(&ctrl, &server);
        ctrl.ra_init(true);
        ctrl.ra_login_token("User".into(), "expired".into());
        assert!(ctrl.ra_hardcore());
        ctrl.np_host(0, 2).expect("host bind");
        server.set_login(Login::Refuse);
        let start = std::time::Instant::now();
        while ctrl.ra_login_status() == RaLoginStatus::LoggingIn && start.elapsed().as_secs() < 5 {
            ctrl.np_advance_frame(0);
            std::thread::yield_now();
        }
        assert_eq!(ctrl.ra_login_status(), RaLoginStatus::Error);
        assert!(!ctrl.ra_hardcore());
    }

    /// v3.8.2 — the app asks for a game's achievements once, perhaps before anybody
    /// is logged in. A login that loses them, or was not there yet, is followed by
    /// one that has them, whoever logs in.
    #[test]
    fn a_later_login_has_the_achievements_of_the_game() {
        let load = |c: &NesController| {
            c.ra_load_game(tiny_nrom(), vec![1; 32], Vec::new())
                .expect("32 bytes");
        };
        let has_them = |c: &NesController| {
            let start = std::time::Instant::now();
            while c.ra_achievement_list().is_empty() && start.elapsed().as_secs() < 5 {
                c.step_frame();
            }
            !c.ra_achievement_list().is_empty()
        };
        for hardcore in [false, true] {
            // The saved login is refused; the player then types the password.
            let server = FakeServer::new(Login::Refuse);
            let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
            use_server(&ctrl, &server);
            ctrl.ra_init(hardcore);
            ctrl.ra_login_token("User".into(), "expired".into());
            load(&ctrl);
            assert_eq!(settle_login(&ctrl), RaLoginStatus::Error);
            server.set_login(Login::Accept);
            log_in(&ctrl);
            assert!(has_them(&ctrl), "after a refused one");
            // Another account.
            ctrl.ra_login_password(
                "Other".into(),
                format!("for-the-test-{}", std::process::id()),
            );
            assert!(ctrl.ra_achievement_list().is_empty());
            assert_eq!(settle_login(&ctrl), RaLoginStatus::LoggedIn);
            assert!(has_them(&ctrl), "another account");
            // Out, and in again.
            ctrl.ra_logout();
            log_in(&ctrl);
            assert!(has_them(&ctrl), "in again");
            assert_eq!(ctrl.ra_hardcore(), hardcore);
        }
        // Nobody was logged in when the game was opened.
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        use_server(&ctrl, &FakeServer::default());
        ctrl.ra_init(false);
        load(&ctrl);
        log_in(&ctrl);
        assert!(has_them(&ctrl), "the first login");
        // A game that was closed does not come back.
        ctrl.ra_logout();
        ctrl.ra_unload_game();
        log_in(&ctrl);
        for _ in 0..20 {
            ctrl.step_frame();
        }
        assert!(ctrl.ra_achievement_list().is_empty());
        assert_eq!(ctrl.ra_game_sha256(), [0u8; 0]);
    }

    /// v3.8.2 — booting the saved disk is a power-on, so it starts a hardcore that
    /// waited for one.
    #[test]
    fn booting_the_saved_disk_starts_a_hardcore_that_waited() {
        let ctrl = NesController::new_with_fds_bios(
            disk_game::disk(),
            Some(disk_game::bios()),
            DEFAULT_SAMPLE_RATE,
        )
        .expect("load");
        use_server(&ctrl, &FakeServer::default());
        ctrl.ra_init(true);
        ctrl.step_frame();
        ctrl.movie_record_from_here();
        log_in(&ctrl);
        ctrl.movie_stop_recording();
        assert!(!ctrl.ra_hardcore(), "it waits");
        ctrl.boot_saved_disk(disk_game::disk()).expect("boot");
        assert!(ctrl.ra_hardcore());
    }

    /// v3.8.2 — a second account does not take over the first one's game: the game
    /// is restarted for it. The first one again goes on playing.
    #[test]
    fn another_account_starts_the_game_again() {
        for (name, same) in [("user", true), ("Other", false)] {
            let ctrl = logged_in();
            ctrl.ra_init(true);
            assert!(ctrl.ra_hardcore());
            for _ in 0..30 {
                ctrl.step_frame();
            }
            let before = ctrl.lock().nes.frame();
            ctrl.ra_login_password(name.into(), format!("for-the-test-{}", std::process::id()));
            assert_eq!(ctrl.ra_hardcore(), same, "{name}: while it is tried");
            assert_eq!(settle_login(&ctrl), RaLoginStatus::LoggedIn);
            assert!(ctrl.ra_hardcore());
            assert_eq!(ctrl.lock().nes.frame() > before, same, "{name}");
        }
    }

    /// v3.8.2 — what the game wrote to its disk survives the restart, and the host is
    /// still told that it is to be saved.
    #[test]
    fn a_disk_save_survives_the_restart_into_hardcore() {
        let ctrl = NesController::new_with_fds_bios(
            disk_game::disk(),
            Some(disk_game::bios()),
            DEFAULT_SAMPLE_RATE,
        )
        .expect("load");
        use_server(&ctrl, &FakeServer::default());
        ctrl.ra_init(true);
        disk_game::play(&mut ctrl.lock().nes);
        let before = ctrl.lock().nes.frame();
        log_in(&ctrl);
        assert!(ctrl.ra_hardcore() && ctrl.lock().nes.frame() < before);
        assert!(disk_game::is_saved(&ctrl.disk_image_bytes()));
        assert!(ctrl.disk_is_dirty());
    }

    /// Where the bridge would make a session on the real server, a test gets one that
    /// reaches nothing.
    #[test]
    fn a_test_never_reaches_the_real_server() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        ctrl.ra_login_token(
            "nobody".into(),
            format!("for-the-test-{}", std::process::id()),
        );
        assert_eq!(settle_login(&ctrl), RaLoginStatus::Error);
        let told = ctrl.ra_poll_toasts();
        assert!(told.iter().any(|t| t.detail == "no network in tests"));
    }

    /// v3.8.2 — a login over a running game restarts it, or, when that would
    /// break a recording, leaves it casual until the next power-on.
    #[test]
    fn a_typed_login_starts_hardcore_with_a_restart() {
        type Next = fn(&NesController);
        let nexts: [Option<Next>; 3] = [
            None,
            Some(NesController::power_cycle),
            Some(|c| c.load_rom(tiny_nrom(), DEFAULT_SAMPLE_RATE).unwrap()),
        ];
        for next in nexts {
            let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
            use_server(&ctrl, &FakeServer::default());
            ctrl.ra_init(true);
            for _ in 0..30 {
                ctrl.step_frame();
            }
            ctrl.poke_ram(0x0300, 0x5A);
            if next.is_some() {
                ctrl.movie_record_from_here();
            }
            log_in(&ctrl);
            if let Some(next) = next {
                assert!(!ctrl.ra_hardcore());
                assert_eq!(ctrl.peek_byte(0x0300), 0x5A);
                assert!(ctrl.movie_is_recording());
                ctrl.reset();
                assert!(!ctrl.ra_hardcore(), "a Reset keeps RAM");
                // Asked again, it is still wanted, and still waits.
                assert!(ctrl.ra_init(true) && ctrl.ra_set_hardcore(true));
                assert!(!ctrl.ra_hardcore() && ctrl.movie_is_recording());
                ctrl.movie_stop_recording();
                next(&ctrl);
            }
            assert!(ctrl.ra_hardcore());
            assert_ne!(ctrl.lock().nes.peek(0x0300), 0x5A, "a new start");
            // Powered on by the player, it has not been restarted on top of that.
            let told = ctrl.ra_poll_toasts();
            let restarted = told.iter().any(|t| t.detail.contains("was restarted"));
            assert_eq!(restarted, next.is_none());
            ctrl.ra_logout();
            assert!(!ctrl.ra_hardcore());
        }
    }

    // v1.8.6 — a hardcore session refuses `load_state` but still allows
    // `save_state`.
    #[test]
    fn hardcore_blocks_load_state_only() {
        let ctrl = logged_in();
        ctrl.step_frame();
        let blob = ctrl.save_state();
        ctrl.ra_init(true); // hardcore on
        // save_state stays allowed.
        let _ = ctrl.save_state();
        // load_state is refused.
        match ctrl.load_state(blob.clone()) {
            Err(MobileError::HardcoreBlocked) => {}
            other => panic!("expected HardcoreBlocked, got {other:?}"),
        }
        // Softcore re-allows it.
        ctrl.ra_set_hardcore(false);
        ctrl.load_state(blob).expect("softcore load");
    }

    // ---- v3.4.0 (`T-RA-HARDCORE`): the bridge enforces the hardcore table ----

    /// A short `.rnm` recorded on `ctrl` from its current state (casual).
    fn short_movie(ctrl: &NesController) -> Vec<u8> {
        ctrl.movie_record_from_here();
        for _ in 0..20 {
            ctrl.step_frame();
        }
        let bytes = ctrl.movie_stop_recording();
        assert!(!bytes.is_empty(), "the recording produced a movie");
        bytes
    }

    /// Every start site RA hardcore forbids refuses on the bridge: Game Genie,
    /// Lua, movie playback, and the memory / debugger reads and pokes (which
    /// return nothing rather than an error, to keep the generated bindings).
    #[test]
    fn hardcore_refuses_cheats_scripts_playback_and_memory_tools() {
        let ctrl = logged_in();
        ctrl.step_frame();
        let movie = short_movie(&ctrl);
        ctrl.ra_init(true);
        assert!(matches!(
            ctrl.cheat_add_genie("SXIOPO".into()),
            Err(MobileError::HardcoreBlocked)
        ));
        assert!(matches!(
            ctrl.load_script(String::new()),
            Err(MobileError::HardcoreBlocked)
        ));
        assert!(matches!(
            ctrl.movie_play(movie.clone()),
            Err(MobileError::HardcoreBlocked)
        ));
        ctrl.poke_ram(0x0300, 0xAB);
        assert_eq!(ctrl.peek_byte(0x0300), 0, "no memory view in hardcore");
        assert_eq!(ctrl.debug_read_memory(0x8000, 16).len(), 0);
        assert_eq!(ctrl.debug_disassemble(0x8000, 4).len(), 0);
        assert_eq!(ctrl.debug_cpu_state().pc, 0, "no CPU view in hardcore");
        assert_ne!(ctrl.lock().nes.peek(0x0300), 0xAB, "the poke was refused");

        // Casual allows every one of them again.
        ctrl.ra_set_hardcore(false);
        ctrl.cheat_add_genie("SXIOPO".into()).expect("casual cheat");
        ctrl.load_script(String::new()).expect("casual script");
        ctrl.poke_ram(0x0300, 0xAB);
        assert_eq!(ctrl.peek_byte(0x0300), 0xAB);
        ctrl.movie_play(movie).expect("casual playback");
        assert_ne!(ctrl.debug_cpu_state().pc, 0);
    }

    /// Features already running when hardcore takes effect stop on the next
    /// frame: playback ends, Game Genie codes leave the core, the script is
    /// unloaded.
    #[test]
    fn hardcore_tears_down_running_features_on_the_next_frame() {
        let ctrl = logged_in();
        ctrl.step_frame();
        let movie = short_movie(&ctrl);
        ctrl.cheat_add_genie("SXIOPO".into()).expect("cheat");
        ctrl.load_script(String::new()).expect("script");
        ctrl.movie_play(movie).expect("play");
        assert!(ctrl.movie_is_playing() && ctrl.script_is_loaded());
        // Hardcore taking effect under all three. No bridge call reaches this
        // state any more (switching on, or creating a session in hardcore, is
        // refused while a movie plays; `creating_a_hardcore_session_obeys_the_switch_rule`),
        // so the session is switched directly: the per-frame enforcement is
        // the backstop for any route that does.
        switch_directly(&ctrl);
        ctrl.step_frame();
        assert!(!ctrl.movie_is_playing(), "playback stopped");
        assert!(!ctrl.script_is_loaded(), "script unloaded");
        assert!(
            ctrl.cheat_genie_codes().is_empty(),
            "Game Genie codes removed"
        );
    }

    /// A recording re-applies the options it captured at its start, Game
    /// Genie codes included, in the movie hook every frame (`pre_tick_movie`).
    /// A hardcore frame must still run without them, so the codes are removed
    /// after the hook, not only before it (`CodeRabbit` on #613). The session is
    /// switched directly, as in the test above, to put a recording that holds
    /// a code under hardcore.
    #[test]
    fn hardcore_runs_a_recording_frame_without_its_captured_codes() {
        let ctrl = logged_in();
        ctrl.cheat_add_genie("SXIOPO".into()).expect("casual cheat");
        ctrl.movie_record_from_here();
        ctrl.step_frame();
        assert_eq!(ctrl.cheat_genie_codes().len(), 1, "casual keeps the code");
        switch_directly(&ctrl);
        for _ in 0..2 {
            ctrl.step_frame();
            assert!(
                ctrl.cheat_genie_codes().is_empty(),
                "the movie hook put the recording's code back"
            );
        }
        assert!(ctrl.movie_is_recording(), "recording is allowed");
    }

    /// `ra_init(true)` is a switch from casual like any other (Codex and
    /// `CodeRabbit` on #613). A casual recording, and the Game Genie code it
    /// holds, must not run on into hardcore: a movie refuses the switch, and the
    /// call reports casual; with nothing owning the timeline the console is
    /// power-cycled. Creating a session with the call starts nothing at all
    /// (v3.8.2), as nobody can be logged in to it.
    #[test]
    fn creating_a_hardcore_session_obeys_the_switch_rule() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        ctrl.cheat_add_genie("SXIOPO".into())
            .expect("no session: casual");
        ctrl.movie_record_from_here();
        ctrl.step_frame();
        assert!(ctrl.ra_init(true), "remembered");
        ctrl.step_frame();
        assert!(!ctrl.ra_hardcore(), "hardcore created under a recording");
        assert!(ctrl.movie_is_recording(), "the recording survived");
        assert_eq!(ctrl.cheat_genie_codes().len(), 1, "casual keeps the code");

        let ctrl = logged_in();
        ctrl.movie_record_from_here();
        ctrl.step_frame();
        assert!(!ctrl.ra_init(true), "a refused switch reports casual");
        assert!(!ctrl.ra_hardcore(), "hardcore started under a recording");
        assert!(ctrl.movie_is_recording(), "the recording survived");

        let ctrl = logged_in();
        for _ in 0..30 {
            ctrl.step_frame();
        }
        let before = ctrl.lock().nes.frame();
        assert!(ctrl.ra_init(true), "an accepted creation reports hardcore");
        assert!(ctrl.ra_hardcore());
        let after = ctrl.lock().nes.frame();
        assert!(after < before, "no power cycle: frame {before} -> {after}");
    }

    /// RA: switching casual -> hardcore mid-session "must result in a full
    /// reset of the game". The bridge power-cycles the console (the frame
    /// counter restarts), and ignores the switch while a movie records.
    #[test]
    fn switching_hardcore_on_power_cycles_and_waits_for_a_recording() {
        let ctrl = logged_in();
        for _ in 0..30 {
            ctrl.step_frame();
        }
        let before = ctrl.lock().nes.frame();
        assert!(
            ctrl.ra_set_hardcore(true),
            "an accepted switch reports hardcore"
        );
        assert!(ctrl.ra_hardcore());
        let after = ctrl.lock().nes.frame();
        assert!(after < before, "no power cycle: frame {before} -> {after}");

        let ctrl = logged_in();
        ctrl.movie_record_from_here();
        ctrl.step_frame();
        assert!(
            !ctrl.ra_set_hardcore(true),
            "a refused switch reports casual (Codex on #613)"
        );
        assert!(!ctrl.ra_hardcore(), "switched on during a recording");
        assert!(ctrl.movie_is_recording(), "the recording survived");
    }

    // v1.8.6 — a lazily-created session (login/load before `ra_init`) defaults
    // to softcore, so `load_state` is NOT silently blocked. Regression guard for
    // the #164 review: the login/load call sites must seed `false`, not `true`.
    #[test]
    fn lazy_session_defaults_softcore() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        // The session a first call makes. A login on it would reach the network,
        // so the default is read off it, and the login made on the fake server.
        assert!(!ensure_ra(&mut ctrl.lock(), false).hardcore_wanted());
        use_server(&ctrl, &FakeServer::default());
        ctrl.ra_login_token("nobody".to_string(), "deadbeeftoken".to_string());
        assert_eq!(settle_login(&ctrl), RaLoginStatus::LoggedIn);
        assert!(
            !ctrl.ra_hardcore(),
            "a lazily-created session must default to softcore"
        );
    }

    // --- FDS, NSF and the Vs. DualSystem cabinet (v2.9.7 "Tandem") ------

    /// A synthetic 8 KiB FDS BIOS: a `JMP $E000` idle loop at the reset
    /// vector and an `RTI` for NMI / IRQ. Enough for the core to build the
    /// disk system and run frames; it never reads the disk, which these tests
    /// do not need (the core's own suites and the libretro ABI harness drive
    /// real disk traffic). The real `disksys.rom` is Nintendo IP and is never
    /// committed; the host supplies it.
    fn synthetic_fds_bios() -> Vec<u8> {
        let mut bios = vec![0u8; FDS_BIOS_LEN];
        bios[..3].copy_from_slice(&[0x4C, 0x00, 0xE0]); // $E000: JMP $E000
        bios[0x80] = 0x40; // $E080: RTI
        // NMI $E080, RESET $E000, IRQ $E080.
        bios[0x1FFA..].copy_from_slice(&[0x80, 0xE0, 0x00, 0xE0, 0x80, 0xE0]);
        bios
    }

    /// A fwNES-headed disk image with `sides` sides, each opening with the
    /// disk-info block signature -- the only part the container parser needs.
    pub fn synthetic_fds_disk(sides: u8) -> Vec<u8> {
        const SIDE: usize = 65_500;
        let mut disk = vec![0u8; 16 + usize::from(sides) * SIDE];
        disk[..4].copy_from_slice(b"FDS\x1A");
        disk[4] = sides;
        for s in 0..usize::from(sides) {
            let base = 16 + s * SIDE;
            disk[base] = 0x01;
            disk[base + 1..base + 15].copy_from_slice(b"*NINTENDO-HVC*");
        }
        disk
    }

    /// A minimal classic NSF with three songs: `init` enables the APU and
    /// programs a constant-volume pulse-1 tone, `play` is a bare `RTS`.
    /// Loaded at `$8000`; init `$8000`, play `$800C`.
    fn synthetic_nsf() -> Vec<u8> {
        let mut f = vec![0u8; 0x80];
        f[0..5].copy_from_slice(b"NESM\x1A");
        f[0x05] = 1; // version
        f[0x06] = 3; // total songs
        f[0x07] = 1; // starting song (1-based in the header)
        f[0x09] = 0x80; // load $8000
        f[0x0B] = 0x80; // init $8000
        f[0x0C] = 0x0C;
        f[0x0D] = 0x80; // play $800C
        f.extend_from_slice(&[
            0xA9, 0x0F, 0x8D, 0x15, 0x40, // LDA #$0F; STA $4015
            0xA9, 0xBF, 0x8D, 0x00, 0x40, // LDA #$BF; STA $4000
            0x60, // RTS (end of init)
            0xA0, // padding so play lands at $800C
            0x60, // play: RTS
        ]);
        f
    }

    /// A header-flagged Vs. `DualSystem` cabinet image: NES 2.0, mapper 99,
    /// byte 13 = Vs. hardware type 5, 64 KiB PRG (main half then sub half,
    /// each a `JMP $8000` idle loop) and 8 KiB CHR-RAM. The same shape the
    /// core's snapshot bench builds; no commercial dump is needed because the
    /// NES 2.0 header alone routes the image to the cabinet.
    pub fn synthetic_dual_cabinet() -> Vec<u8> {
        let mut rom = vec![0u8; 16 + 0x10000];
        rom[0..4].copy_from_slice(b"NES\x1a");
        rom[4] = 0x04; // 4 x 16 KiB PRG
        rom[6] = 0x30; // mapper 99, low nibble
        rom[7] = 0x69; // mapper 99 high nibble | NES 2.0 | Vs. System
        rom[11] = 0x07; // CHR-RAM: 64 << 7 = 8 KiB
        rom[13] = 0x50; // Vs. hardware type 5 (DualSystem)
        for half in [0usize, 0x8000] {
            let prg = &mut rom[16 + half..16 + half + 0x8000];
            prg[0..3].copy_from_slice(&[0x4C, 0x00, 0x80]); // $8000: JMP $8000
            prg[0x7FFA..0x8000].copy_from_slice(&[0x00, 0x80, 0x00, 0x80, 0x00, 0x80]);
        }
        rom
    }

    /// Plan item 6: an NSF loads through the ordinary constructor (it used to
    /// be refused as "not an iNES image"), reports its songs 0-based, and
    /// selects a track.
    #[test]
    fn an_nsf_loads_and_selects_a_track() {
        let ctrl = match NesController::new(synthetic_nsf(), DEFAULT_SAMPLE_RATE) {
            Ok(c) => c,
            Err(e) => panic!("an NSF must load on mobile: {e}"),
        };
        assert_eq!(ctrl.nsf_song_count(), 3);
        assert_eq!(ctrl.nsf_current_song(), 0, "header song 1 is index 0");
        let mut samples = 0;
        for _ in 0..4 {
            ctrl.step_frame();
            samples += ctrl.drain_audio().len();
        }
        assert!(samples > 0, "the NSF plays");
        ctrl.nsf_set_song(2);
        assert_eq!(ctrl.nsf_current_song(), 2);
        ctrl.nsf_set_song(99);
        assert_eq!(
            ctrl.nsf_current_song(),
            2,
            "out of range clamps to the last"
        );
        assert_eq!(ctrl.disk_side_count(), 0, "an NSF has no disk");
    }

    /// Plan item 6: a disk image with no BIOS set names the missing BIOS
    /// rather than reporting a generic ROM-parse failure.
    #[test]
    fn a_disk_without_a_bios_names_the_missing_bios() {
        match NesController::new(synthetic_fds_disk(1), DEFAULT_SAMPLE_RATE) {
            Err(MobileError::MissingFdsBios) => {}
            Err(other) => panic!("wrong error: {other}"),
            Ok(_) => panic!("an FDS image cannot boot without a BIOS"),
        }
    }

    /// Plan item 6: with the host's BIOS, a two-sided disk loads, reports
    /// its sides, and swaps and ejects them; the disk image is readable for
    /// the host's `.fds` save and starts clean.
    #[test]
    fn a_disk_loads_with_a_host_bios_and_swaps_sides() {
        let ctrl = match NesController::new_with_fds_bios(
            synthetic_fds_disk(2),
            Some(synthetic_fds_bios()),
            DEFAULT_SAMPLE_RATE,
        ) {
            Ok(c) => c,
            Err(e) => panic!("a disk with a BIOS must load: {e}"),
        };
        assert!(ctrl.has_fds_bios());
        assert_eq!(ctrl.disk_side_count(), 2);
        assert_eq!(ctrl.inserted_disk_side(), Some(0));
        ctrl.step_frame();
        ctrl.set_disk_side(Some(1)).expect("no session: allowed");
        assert_eq!(ctrl.inserted_disk_side(), Some(1));
        ctrl.set_disk_side(None).expect("no session: allowed");
        assert_eq!(ctrl.inserted_disk_side(), None, "ejected");
        ctrl.set_disk_side(Some(7)).expect("no session: allowed");
        assert_eq!(ctrl.inserted_disk_side(), None, "out of range is ignored");
        assert!(!ctrl.disk_is_dirty());
        assert_ne!(ctrl.disk_image_bytes(), [] as [u8; 0]);
        assert_eq!(ctrl.nsf_song_count(), 0, "a disk is not an NSF");
    }

    /// v3.2.0: a saved disk boots under the PRISTINE disk's identity, so the
    /// stores keyed on it (and the save file itself) survive the game's first
    /// disk write; a cartridge refuses it and keeps running.
    #[test]
    fn a_saved_disk_boots_under_the_pristine_identity() {
        let ctrl = NesController::new_with_fds_bios(
            synthetic_fds_disk(1),
            Some(synthetic_fds_bios()),
            DEFAULT_SAMPLE_RATE,
        )
        .expect("disk loads");
        let pristine = ctrl.rom_identity();
        let mut saved = ctrl.disk_image_bytes();
        let last = saved.len() - 1;
        saved[last] ^= 0x5A; // stands in for the game's own write
        assert_ne!(
            rom_identity_of_file(saved.clone()).unwrap(),
            pristine,
            "fixture: the saved bytes hash differently"
        );

        ctrl.boot_saved_disk(saved.clone())
            .expect("the saved disk boots");
        assert_eq!(
            ctrl.rom_identity(),
            pristine,
            "identity is the pristine disk's"
        );
        assert_eq!(
            ctrl.disk_image_bytes(),
            saved,
            "and the saved bytes are loaded"
        );
        ctrl.step_frame();

        // v3.8.4: another number of sides is not this disk's save.
        let running = ctrl.disk_image_bytes();
        assert!(ctrl.boot_saved_disk(saved.repeat(2)).is_err());
        assert_eq!(ctrl.disk_image_bytes(), running);

        let cart = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        let before = cart.rom_identity();
        assert!(
            cart.boot_saved_disk(saved).is_err(),
            "a cartridge refuses it"
        );
        assert_eq!(cart.rom_identity(), before, "and keeps running");
    }

    /// While a movie owns the timeline the saved disk is refused, as a Reset
    /// or a state load is (NF-18): replacing the console would desynchronise
    /// the recording (`CodeRabbit` on #604 and #605).
    #[test]
    fn a_saved_disk_is_refused_while_a_movie_records() {
        let ctrl = NesController::new_with_fds_bios(
            synthetic_fds_disk(1),
            Some(synthetic_fds_bios()),
            DEFAULT_SAMPLE_RATE,
        )
        .expect("disk loads");
        let mut saved = ctrl.disk_image_bytes();
        let last = saved.len() - 1;
        saved[last] ^= 0x5A;
        ctrl.movie_record_from_here();
        assert!(ctrl.movie_is_recording());
        let before = ctrl.disk_image_bytes();
        assert!(
            ctrl.boot_saved_disk(saved).is_err(),
            "refused under a movie"
        );
        assert_eq!(ctrl.disk_image_bytes(), before, "the running disk is kept");
    }

    /// Plan item 6: the BIOS set on a controller persists across `load_rom`,
    /// so a host that stored it once can swap disks without re-supplying it.
    #[test]
    fn a_bios_set_once_serves_later_disk_loads() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        assert!(!ctrl.has_fds_bios());
        assert!(matches!(
            ctrl.load_rom(synthetic_fds_disk(1), DEFAULT_SAMPLE_RATE),
            Err(MobileError::MissingFdsBios)
        ));
        ctrl.set_fds_bios(synthetic_fds_bios()).expect("8 KiB BIOS");
        ctrl.load_rom(synthetic_fds_disk(1), DEFAULT_SAMPLE_RATE)
            .expect("disk loads once the BIOS is set");
        assert_eq!(ctrl.disk_side_count(), 1);
    }

    /// Plan item 6: a BIOS that is not exactly 8 KiB is refused with a typed
    /// error, at both entry points, and a refused BIOS replaces nothing.
    #[test]
    fn a_bios_of_the_wrong_size_is_refused() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        for len in [0, 0x1FFF, 0x2001, 0x4000] {
            assert!(matches!(
                ctrl.set_fds_bios(vec![0; len]),
                Err(MobileError::FdsBios { .. })
            ));
        }
        assert!(!ctrl.has_fds_bios());
        assert!(matches!(
            NesController::new_with_fds_bios(tiny_nrom(), Some(vec![0; 16]), DEFAULT_SAMPLE_RATE),
            Err(MobileError::FdsBios { .. })
        ));
    }

    /// Plan item 7: a Vs. `DualSystem` cabinet builds a dual controller that
    /// runs both consoles, presents two framebuffers, and snapshots the pair
    /// (the core's `RVSD` container) so a restore returns both byte for byte.
    #[test]
    fn a_dual_cabinet_runs_two_screens_and_snapshots_the_pair() {
        let ctrl = NesController::new(synthetic_dual_cabinet(), DEFAULT_SAMPLE_RATE)
            .expect("the cabinet loads");
        assert!(ctrl.is_dual_system());
        // The count is the main console's own; a Vs. cabinet reports its
        // power-on frame as 1, so the test counts from there.
        let start = ctrl.frame();
        let len = (FRAME_WIDTH * FRAME_HEIGHT * 4) as usize;
        let main = ctrl.run_frame();
        assert_eq!(main.len(), len);
        assert_eq!(ctrl.sub_framebuffer().len(), len);
        for _ in 0..5 {
            ctrl.step_frame();
        }
        assert_eq!(ctrl.frame(), start + 6, "the main console advanced");
        ctrl.set_buttons(3, 0x81)
            .expect("port 3 reaches the sub console");
        ctrl.insert_coin(2).expect("no session: allowed");
        let state = ctrl.save_state();
        assert_eq!(&state[..4], b"RVSD", "the cabinet's own container");
        for _ in 0..10 {
            ctrl.step_frame();
        }
        let later = ctrl.save_state();
        assert_ne!(later, state);
        ctrl.load_state(state.clone()).expect("the pair restores");
        assert_eq!(ctrl.frame(), start + 6);
        assert_eq!(ctrl.save_state(), state, "both consoles restored exactly");
        // A single console's `.rns` is not a cabinet's.
        let single = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        assert!(ctrl.load_state(single.save_state()).is_err());
        assert!(!single.is_dual_system());
        assert_eq!(single.sub_framebuffer(), [] as [u8; 0]);
    }

    /// Plan item 7: the features the core scopes out of a cabinet (one
    /// rollback state, one memory map: netplay, movies, Lua) are refused
    /// with a typed error instead of silently driving the main console alone.
    #[test]
    fn a_dual_cabinet_refuses_the_single_console_features() {
        let ctrl = NesController::new(synthetic_dual_cabinet(), DEFAULT_SAMPLE_RATE)
            .expect("the cabinet loads");
        assert!(matches!(
            ctrl.np_host(0, 2),
            Err(MobileError::DualSystem { .. })
        ));
        assert!(matches!(
            ctrl.np_join("127.0.0.1:1".into()),
            Err(MobileError::DualSystem { .. })
        ));
        assert!(matches!(
            ctrl.movie_play(Vec::new()),
            Err(MobileError::DualSystem { .. })
        ));
        assert!(matches!(
            ctrl.load_script("function on_frame() end".into()),
            Err(MobileError::DualSystem { .. })
        ));
        ctrl.movie_record_from_power_on();
        assert!(!ctrl.movie_is_recording(), "no cabinet movie");
        // Loading an ordinary cartridge leaves cabinet mode.
        ctrl.load_rom(tiny_nrom(), DEFAULT_SAMPLE_RATE)
            .expect("load");
        assert!(!ctrl.is_dual_system());
    }

    /// A cabinet power cycle rebuilds both consoles from the ROM, which would
    /// replace battery RAM with fresh bytes for the host to write over the
    /// `.sav` -- the defect v2.9.0 fixed on the desktop (a review finding
    /// on #577). It cannot happen today: mapper 99 exposes no save RAM, so a
    /// cabinet's `battery_ram()` is empty even with the header's battery bit.
    /// This pins that premise. If it fails, the board has gained a save, and
    /// `power_cycle` must carry both consoles' `save_data` across the rebuild
    /// before this test is relaxed.
    #[test]
    fn a_dual_cabinet_has_no_save_for_a_power_cycle_to_lose() {
        let mut rom = synthetic_dual_cabinet();
        rom[6] |= 0x02; // battery
        rom[10] = 0x50; // NES 2.0: 64 << 5 = 2 KiB PRG-NVRAM
        let ctrl = NesController::new(rom, DEFAULT_SAMPLE_RATE).expect("the cabinet loads");
        assert!(ctrl.is_dual_system());
        assert!(
            ctrl.battery_ram().is_empty(),
            "a cabinet now has save RAM: make power_cycle preserve it"
        );
    }

    /// Plan item 7: a power cycle rebuilds the cabinet (both consoles and the
    /// wiring) instead of cycling the main console alone.
    #[test]
    fn a_dual_cabinet_power_cycles_as_a_pair() {
        let ctrl = NesController::new(synthetic_dual_cabinet(), DEFAULT_SAMPLE_RATE)
            .expect("the cabinet loads");
        let fresh = ctrl.save_state();
        let start = ctrl.frame();
        for _ in 0..8 {
            ctrl.step_frame();
        }
        ctrl.power_cycle();
        assert!(ctrl.is_dual_system());
        assert_eq!(ctrl.frame(), start);
        assert_eq!(
            ctrl.save_state(),
            fresh,
            "the rebuilt pair is the fresh pair"
        );
    }

    // --- Netplay (v1.8.6) — direct-IP / same-LAN -------------------------

    #[test]
    fn netplay_idle_by_default() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        assert!(!ctrl.np_is_active());
        assert_eq!(ctrl.np_status().phase, NpPhase::Idle);
        // np_advance_frame with no session is a safe stall.
        let tick = ctrl.np_advance_frame(0);
        assert!(!tick.produced_frame && tick.stalled);
    }

    #[test]
    fn netplay_host_binds_and_reports_connecting() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        // Bind an OS-picked port (0) — must return the concrete bound port.
        let port = ctrl.np_host(0, 2).expect("host bind");
        assert_ne!(port, 0, "np_host returns the OS-picked bound port");
        assert!(ctrl.np_is_active());
        let status = ctrl.np_status();
        assert_eq!(status.phase, NpPhase::Connecting);
        assert!(status.is_host);
        // Leaving returns to idle cleanly.
        ctrl.np_leave();
        assert!(!ctrl.np_is_active());
        assert_eq!(ctrl.np_status().phase, NpPhase::Idle);
    }

    /// v2.7.4 (frontend audit MOB-07): recovering a poisoned lock is not
    /// silent. The mobile libraries now unwind (MOB-03), so a panic can leave
    /// `Inner` half-updated with its mutex poisoned; the next call used to take
    /// the state and carry on as if nothing happened, including a netplay
    /// session whose peers were now simulating a different game. Recovery ends
    /// that session, tells the host once, and clears the poison.
    #[test]
    fn recovering_from_a_panic_ends_netplay_and_warns_once() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        ctrl.np_host(0, 2).expect("host bind");
        let poisoned = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _g = ctrl.lock();
            panic!("a bug mid-frame");
        }));
        assert!(poisoned.is_err());
        assert!(ctrl.inner.is_poisoned());

        let status = ctrl.np_status();
        assert_eq!(status.phase, NpPhase::Error, "the session must not survive");
        assert!(
            !ctrl.inner.is_poisoned(),
            "the poison is cleared once handled"
        );
        assert_eq!(
            ctrl.drain_warning_codes(),
            vec![HostWarning::RecoveredFromInternalError]
        );
        // Recovered once, warned once: later calls are ordinary.
        ctrl.step_frame();
        assert_eq!(ctrl.drain_warning_codes(), [] as [HostWarning; 0]);
    }

    /// v2.7.4 (review of MOB-03): a panic while a frame runs must not reach the
    /// host. `run_frame` is not a throwing method in the generated bindings,
    /// so a panic `UniFFI` catches becomes `try!` in Swift (the app aborts)
    /// and an `InternalException` the Android frame loop does not catch. The
    /// bridge contains it itself, freezes the machine (no further emulated
    /// cycle runs on a state the panic may have left half-updated), warns
    /// once, and thaws on a fresh start: a new ROM, a power cycle, or a loaded
    /// state.
    #[test]
    fn a_panic_mid_frame_freezes_the_game_instead_of_reaching_the_host() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        ctrl.run_frame();
        let before = ctrl.frame();

        panic_in_next_frame();
        let fb = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ctrl.run_frame()))
            .expect("the panic must be contained inside the bridge");
        assert_eq!(
            fb.len(),
            (FRAME_WIDTH * FRAME_HEIGHT * 4) as usize,
            "a whole picture"
        );
        assert_eq!(
            ctrl.drain_warning_codes(),
            vec![HostWarning::RecoveredFromInternalError]
        );

        // Frozen: every frame path returns without emulating.
        ctrl.run_frame();
        ctrl.step_frame();
        let _ = ctrl.np_advance_frame(0);
        assert_eq!(ctrl.frame(), before, "no cycle may run after the panic");
        assert!(ctrl.drain_warning_codes().is_empty(), "warned once");

        // The same through step_frame and np_advance_frame, each thawed by one
        // of the three fresh starts.
        ctrl.power_cycle();
        let cycled = ctrl.frame();
        // Two frames: the first after a cold boot does not bump the counter.
        ctrl.run_frame();
        ctrl.run_frame();
        assert!(ctrl.frame() > cycled, "a power cycle thaws the machine");
        let state = ctrl.save_state();

        panic_in_next_frame();
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ctrl.step_frame()))
            .expect("contained in step_frame");
        let frozen = ctrl.frame();
        ctrl.step_frame();
        assert_eq!(ctrl.frame(), frozen);
        ctrl.load_state(state).expect("restore");
        let restored = ctrl.frame();
        ctrl.step_frame();
        assert_eq!(ctrl.frame(), restored + 1, "a loaded state thaws it");

        panic_in_next_frame();
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ctrl.np_advance_frame(0)))
            .expect("contained in np_advance_frame");
        let frozen = ctrl.frame();
        ctrl.run_frame();
        assert_eq!(ctrl.frame(), frozen);
        ctrl.load_rom(tiny_nrom(), DEFAULT_SAMPLE_RATE)
            .expect("reload");
        let loaded = ctrl.frame();
        ctrl.run_frame();
        ctrl.run_frame();
        assert!(ctrl.frame() > loaded, "a new ROM thaws it");
        let _ = ctrl.drain_warning_codes();
    }

    /// An HD-pack `.zip` holding only a `hires.txt` with one `<bgm>`
    /// declaration: the smallest pack `HdPack::load_from_zip_bytes` accepts
    /// (an audio-only pack is valid), with no image to encode.
    fn audio_only_hdpack_zip() -> Vec<u8> {
        use std::io::Write as _;
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zip.start_file("hires.txt", opts).expect("entry");
        zip.write_all(b"<ver>106\n<scale>1\n<bgm>0,1,title.ogg\n")
            .expect("write");
        zip.finish().expect("finish").into_inner()
    }

    /// v3.8.2 (S3.1): the console's HD telemetry runs exactly while a pack is
    /// loaded, a pack loaded before any frame composites the console's own
    /// picture, and a new ROM (which drops the pack) starts without it.
    #[test]
    fn hd_telemetry_runs_only_while_a_pack_is_loaded() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        let armed = |ctrl: &NesController| ctrl.lock().nes.hd_tile_telemetry();
        assert!(!armed(&ctrl), "freshly loaded, no pack");
        ctrl.run_frame();
        ctrl.load_hdpack_from_zip_bytes(audio_only_hdpack_zip())
            .expect("an audio-only pack loads");
        assert!(armed(&ctrl), "a pack loaded in the middle of a game");
        // Before any frame has run with it: the stock picture, no panic.
        let stock = ctrl.lock().nes.framebuffer().to_vec();
        assert!(ctrl.composite_hd_frame() == stock, "scale 1, no tile rules");
        ctrl.power_cycle();
        assert!(armed(&ctrl), "a power cycle keeps it");
        ctrl.unload_hdpack();
        assert!(!armed(&ctrl), "the pack removed");
        assert_eq!(ctrl.composite_hd_frame(), [] as [u8; 0]);

        ctrl.load_hdpack_from_zip_bytes(audio_only_hdpack_zip())
            .expect("an audio-only pack loads");
        ctrl.load_rom(tiny_nrom(), DEFAULT_SAMPLE_RATE)
            .expect("load");
        assert!(!armed(&ctrl), "a new ROM drops the pack");
    }

    /// v3.8.2 (S3.1): none of a cabinet's three consoles (the one in play, the
    /// spare in its slot, the sub) records HD tiles, nor after the power cycle
    /// that builds them all again.
    #[test]
    fn a_cabinet_has_no_hd_telemetry() {
        // Off as they are seated, before any caller has switched them.
        let rom = synthetic_dual_cabinet();
        let made = Emu::from_rom_with_sample_rate(&rom, DEFAULT_SAMPLE_RATE);
        let Ok(Emu::Dual(system)) = made else {
            panic!("a cabinet");
        };
        let (main, system) = seat_cabinet(system, &rom, DEFAULT_SAMPLE_RATE).expect("seated");
        for (name, nes) in [
            ("main", &main),
            ("spare", system.main()),
            ("sub", system.sub()),
        ] {
            assert!(!nes.hd_tile_telemetry(), "{name}");
        }
        let ctrl = NesController::new(rom, DEFAULT_SAMPLE_RATE).expect("the cabinet loads");
        for pass in ["loaded", "power-cycled"] {
            let g = ctrl.lock();
            let cab = g.dual.as_ref().expect("a cabinet");
            let consoles = [&g.nes, cab.system.main(), cab.system.sub()];
            assert!(
                consoles.iter().all(|nes| !nes.hd_tile_telemetry()),
                "{pass}"
            );
            drop(g);
            ctrl.power_cycle();
        }
    }

    /// AUD-11 (v2.9.2 full audit): `composite_hd_frame` is a per-frame call
    /// the hosts make after `run_frame` whenever a pack is loaded, it is not a
    /// throwing method in the bindings, and it walks pack data the user
    /// supplied. A panic in it must be contained like the frame paths': no
    /// unwind into the host (in Swift, `try!` would abort the app), one
    /// warning, and the machine frozen until a fresh start.
    #[test]
    fn a_panic_while_compositing_an_hd_frame_is_contained() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        ctrl.load_hdpack_from_zip_bytes(audio_only_hdpack_zip())
            .expect("an audio-only pack loads");
        ctrl.run_frame();
        ctrl.run_frame();
        assert!(
            !ctrl.composite_hd_frame().is_empty(),
            "a loaded pack composites a picture"
        );

        panic_in_next_frame();
        let out =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ctrl.composite_hd_frame()))
                .expect("the panic must be contained inside the bridge");
        assert!(out.is_empty(), "no HD picture from a failed composite");
        assert_eq!(
            ctrl.drain_warning_codes(),
            vec![HostWarning::RecoveredFromInternalError]
        );

        // Frozen, as after a frame-path panic: no cycle runs, and the HD path
        // keeps answering (empty, so the host shows the held stock picture).
        let frozen = ctrl.frame();
        ctrl.run_frame();
        assert_eq!(ctrl.frame(), frozen, "no cycle may run after the panic");
        assert_eq!(ctrl.composite_hd_frame(), [] as [u8; 0]);
        assert!(ctrl.drain_warning_codes().is_empty(), "warned once");

        // A fresh start thaws it.
        ctrl.power_cycle();
        let cycled = ctrl.frame();
        ctrl.run_frame();
        ctrl.run_frame();
        assert!(ctrl.frame() > cycled, "a power cycle thaws the machine");
        assert!(
            !ctrl.composite_hd_frame().is_empty(),
            "the HD path composites again after a fresh start"
        );
    }

    #[test]
    fn netplay_join_rejects_bad_address() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        match ctrl.np_join("not-an-address".to_string()) {
            Err(MobileError::Netplay { .. }) => {}
            other => panic!("expected Netplay parse error, got {other:?}"),
        }
        assert!(!ctrl.np_is_active(), "a failed join leaves no session");
    }

    #[test]
    fn load_rom_clears_netplay_session() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        let _ = ctrl.np_host(0, 2).expect("host bind");
        assert!(ctrl.np_is_active());
        // A ROM swap ends any session.
        ctrl.load_rom(tiny_nrom(), DEFAULT_SAMPLE_RATE)
            .expect("reload");
        assert!(!ctrl.np_is_active());
        assert_eq!(ctrl.np_status().phase, NpPhase::Idle);
    }

    /// v2.9.8 — the bridge applies the game database's load-time corrections,
    /// through the same two functions every platform calls
    /// (`rustynes_gamedb::correct_rom` / `correct_console`).
    ///
    /// Until v2.9.8 the bridge handed the raw image to the core, so neither
    /// Android nor iOS received any database fix. The image is one the
    /// database matches as Gradius (Europe) with every corrected field wrong:
    /// uncorrected it is NROM with 32 KiB of CHR, which NROM refuses, so the
    /// load failed outright; corrected it is CNROM, PAL, vertical mirroring.
    /// Both entry points (`new` and `load_rom`) and a power cycle are checked:
    /// the cycle must keep the corrections, since a cabinet rebuilds from the
    /// stored bytes and a console keeps its override.
    #[test]
    fn the_bridge_applies_the_game_database_corrections() {
        use rustynes_core::rustynes_mappers::Mirroring;
        let rom = rustynes_gamedb::test_support::gradius_europe_with_a_wrong_header();
        let check = |ctrl: &NesController, when: &str| {
            let (region, mirroring) = {
                let g = ctrl.lock();
                (g.nes.region(), g.nes.mirroring_override())
            };
            assert_eq!(region, rustynes_core::Region::Pal, "{when}: region");
            assert_eq!(mirroring, Some(Mirroring::Vertical), "{when}: mirroring");
        };
        let ctrl = NesController::new(rom.clone(), DEFAULT_SAMPLE_RATE)
            .expect("the corrected image loads through new()");
        check(&ctrl, "new");
        ctrl.power_cycle();
        check(&ctrl, "after a power cycle");

        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        ctrl.load_rom(rom, DEFAULT_SAMPLE_RATE)
            .expect("the corrected image loads through load_rom()");
        check(&ctrl, "load_rom");
    }

    /// A host whose two-player session has just ended on a desync, with its evidence
    /// still awaited, and the port it had.
    fn host_of_a_desynced_session() -> (Arc<NesController>, u16) {
        use std::net::Ipv4Addr;

        let host = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("host load");
        let join = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("join load");
        host.np_set_desync_forensics(true); // the joiner never opts in
        let host_port = host.np_host(0, 2).expect("host bind");
        join.np_join(SocketAddr::from((Ipv4Addr::LOCALHOST, host_port)).to_string())
            .expect("join connect");
        for _ in 0..500 {
            if host.np_status().phase == NpPhase::InGame
                && join.np_status().phase == NpPhase::InGame
            {
                break;
            }
            host.np_advance_frame(0);
            join.np_advance_frame(0);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(host.np_status().phase, NpPhase::InGame);
        drop(join); // the peer goes away, as one that never answers

        {
            let mut g = host.lock();
            let Some(NetplaySession::InGame(session, _)) = g.netplay.take() else {
                panic!("the host is in game");
            };
            assert!(!matches!(
                session.forensics_status(),
                rustynes_netplay::ForensicsStatus::Off
            ));
            // Within the deadline: kept, nothing to report yet.
            g.netplay_ended = Some((session, std::time::Instant::now()));
        }
        (host, host_port)
    }

    /// The pace is the machine's own: what the console plays in a second of it is a
    /// second of sound.
    #[test]
    fn a_game_is_paced_at_its_own_regions_rate() {
        for (region, frames) in [(0u8, 601), (1, 500), (3, 500)] {
            let mut rom = tiny_nrom();
            rom[7] = 0x08; // NES 2.0
            rom[12] = region;
            let ctrl = NesController::new(rom, DEFAULT_SAMPLE_RATE).expect("load");
            let period = ctrl.frame_period_nanos();
            let ten_seconds = 10_000_000_000 / period;
            assert!(ten_seconds.abs_diff(frames) <= 1, "{region}: {ten_seconds}");
            for _ in 0..10 {
                ctrl.step_frame();
            }
            let _ = ctrl.drain_audio();
            let mut samples = 0;
            for _ in 0..200 {
                ctrl.step_frame();
                samples += ctrl.drain_audio().len() as u64;
            }
            let played = samples * 1_000_000_000 / u64::from(DEFAULT_SAMPLE_RATE);
            let paced = 200 * period;
            // The core's Dendy sound is 0.9 % short of its frames: it is made with the NTSC
            // clock (`T-DENDY-AUDIO-CLOCK`). The app's rate control takes that up.
            let slack = if region == 3 { 100 } else { 1000 };
            assert!(
                played.abs_diff(paced) < paced / slack,
                "{region}: {played} ns of sound, {paced} ns of frames"
            );
        }
    }

    /// `T-RA-LOGIN-FOLLOWUPS`: a login made in the settings while the game is paused is
    /// answered, and no emulated time passes for it.
    #[test]
    fn a_login_is_answered_while_the_game_stands_still() {
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        use_server(&ctrl, &FakeServer::default());
        ctrl.movie_record_from_power_on();
        for _ in 0..3 {
            ctrl.step_frame();
        }
        let _ = ctrl.drain_audio();
        let at = |c: &NesController| moment(&c.lock().nes);
        let before = at(&ctrl);
        ctrl.ra_login_token("bob".into(), "tok".into());
        for _ in 0..500 {
            if ctrl.ra_login_status() != RaLoginStatus::LoggingIn {
                break;
            }
            ctrl.ra_poll();
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(ctrl.ra_login_status(), RaLoginStatus::LoggedIn);
        assert_eq!(at(&ctrl), before);
        assert_eq!(ctrl.drain_audio(), [0.0f32; 0]);
        let movie = rustynes_core::Movie::deserialize(&ctrl.movie_stop_recording()).expect("movie");
        assert_eq!(movie.len(), 3);
    }

    /// A new session starts from nothing: what the one before left for the status line
    /// and its ended session are gone. One that cannot start takes nothing away
    /// (`T-NETPLAY-MOBILE-REPLACE-ORDER`).
    #[test]
    fn a_session_that_cannot_start_leaves_what_there_was() {
        use std::net::Ipv4Addr;

        let (host, port) = host_of_a_desynced_session();
        let taken = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        host.np_host(taken.local_addr().unwrap().port(), 2)
            .expect_err("the port is taken");
        assert!(
            host.lock().netplay_ended.is_some(),
            "the report can still be collected"
        );
        {
            let mut g = host.lock();
            g.netplay_last_stalled = false;
            g.netplay_relayed = true;
            g.netplay_desync = true;
        }
        // A port that a session here once had, and another program has now, is not
        // this device's own any more.
        host.np_host(0, 2).expect("hosts");
        let once = host.lock().netplay_port;
        assert_ne!(once, 0);
        host.np_join(format!("127.0.0.1:{port}")).expect("joins");
        let _others = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, once)).expect("it is free");
        host.np_host(once, 2).expect_err("the port is taken");
        assert!(host.lock().netplay.is_some(), "the match that runs goes on");
        let (host, port) = host_of_a_desynced_session();
        // The port the ended session still has is this device's own.
        assert_eq!(host.np_host(port, 2).expect("hosts again"), port);
        let status = host.np_status();
        assert!(status.stalled && !status.relayed && !status.desync);
        assert!(host.lock().netplay_ended.is_none());
        // Another game has no use for the report of this one.
        let (host, _) = host_of_a_desynced_session();
        host.load_rom(tiny_nrom(), DEFAULT_SAMPLE_RATE)
            .expect("load");
        assert!(host.lock().netplay_ended.is_none());
    }

    /// Bring `all` into their game and let it run: `true` once everyone is in.
    fn play_together(all: &[&Arc<NesController>], frames: usize) -> bool {
        let playing = |c: &&Arc<NesController>| c.np_status().phase == NpPhase::InGame;
        for _ in 0..1500 {
            if all.iter().all(playing) {
                break;
            }
            for c in all {
                c.np_advance_frame(0);
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        for i in 0..frames {
            for (n, c) in all.iter().enumerate() {
                c.np_advance_frame(1 << ((i + n) % 8));
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        all.iter().all(playing)
    }

    /// `T-NETPLAY-MOBILE-ROOM-CODE-CHECK`, `T-NETPLAY-MOBILE-REPLACE-ORDER`: a match
    /// that runs goes on after a mistyped code and after a port that is taken.
    #[test]
    fn a_refused_start_does_not_end_the_match_that_runs() {
        use std::net::Ipv4Addr;

        let host = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("host load");
        let join = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("join load");
        let port = host.np_host(0, 2).expect("host bind");
        join.np_join(format!("127.0.0.1:{port}")).expect("join");
        assert!(play_together(&[&host, &join], 30));

        let cfg = NpNetConfig {
            stun_servers: Vec::new(),
            signaling_url: "ws://127.0.0.1:1".into(),
            turn_url: None,
            turn_user: None,
            turn_secret: None,
        };
        let taken = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let taken = taken.local_addr().unwrap().port();
        for (what, refused) in [
            ("code", join.np_join_room("BAD!".into(), cfg.clone()).err()),
            (
                "code",
                join.np_join_room("ABCDE0".into(), cfg.clone()).err(),
            ),
            ("two players", join.np_host_room(3, cfg).err()),
            ("bind", join.np_host(taken, 2).err()),
            ("invalid", join.np_join("nowhere".into()).err()),
        ] {
            let why = refused.unwrap_or_else(|| panic!("{what}: it started"));
            assert!(why.to_string().contains(what), "{what}: {why}");
        }
        let before = join.np_status().current_frame;
        assert!(play_together(&[&host, &join], 30), "still in it");
        assert!(join.np_status().current_frame > before);
    }

    /// A match has the colours of the game before it, the player's own palette included.
    #[test]
    fn a_match_is_drawn_with_the_players_palette() {
        let host = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("host load");
        let join = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("join load");
        host.step_frame();
        assert_eq!(
            host.framebuffer_bytes()[..3],
            default_palette_argb()[0].to_be_bytes()[1..]
        );
        let mut palette = vec![0u8; 192];
        palette[..3].copy_from_slice(&[0xFE, 0x01, 0x23]);
        host.load_palette(palette).expect("a palette");
        let port = host.np_host(0, 2).expect("host bind");
        join.np_join(format!("127.0.0.1:{port}")).expect("join");
        assert!(play_together(&[&host, &join], 30));
        assert_eq!(host.framebuffer_bytes()[..4], [0xFE, 0x01, 0x23, 0xFF]);
        assert_eq!(host.framebuffer_bytes().len(), 256 * 240 * 4);
    }

    /// v3.8.4. A match sets the four-player adapter by its number of players, and it stayed
    /// so: the next match, of two, was refused for other settings. The player's own choice
    /// comes back, also one made during the match.
    #[test]
    fn the_four_player_adapter_is_the_players_again_after_a_match() {
        let load = || NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        let adapter = |c: &NesController| c.lock().nes.four_score();
        let host = load();
        let guests = [load(), load()];
        let port = host.np_host(0, 3).expect("host bind");
        for guest in &guests {
            guest.np_join(format!("127.0.0.1:{port}")).expect("join");
        }
        assert!(play_together(&[&host, &guests[0], &guests[1]], 30));
        assert!(adapter(&host) && adapter(&guests[0]) && adapter(&guests[1]));
        // One leaves, one goes straight into the next match, and one changes its mind.
        guests[1].set_four_score(true);
        assert!(adapter(&guests[1]), "not during the match");
        guests[0].np_leave();
        guests[1].np_leave();
        assert_eq!((adapter(&guests[0]), adapter(&guests[1])), (false, true));
        let port = host.np_host(0, 2).expect("host bind");
        let fresh = load();
        fresh.np_join(format!("127.0.0.1:{port}")).expect("join");
        assert!(
            play_together(&[&host, &fresh], 30),
            "{:?}",
            fresh.np_status()
        );
        assert!(!adapter(&host));
        // And the ping of the match is there (`T-NETPLAY-PING`).
        let measured = (0..400).any(|_| {
            for c in [&host, &fresh] {
                c.np_advance_frame(0);
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            host.np_status().ping_ms.is_some()
        });
        assert!(measured, "no round trip in two seconds");
    }

    /// v3.8.4. A disk is its own save, and a match starts with it as it is.
    #[test]
    fn disks_with_other_saves_do_not_begin_a_match() {
        for same in [true, false] {
            let (host, _) = disk_writing_game();
            let (join, bios) = disk_writing_game();
            if !same {
                put_other_disk_in(&join, &bios);
                let sha = *host.lock().nes.rom_sha256();
                join.lock().nes.set_rom_identity(sha);
            }
            let port = host.np_host(0, 2).expect("host bind");
            join.np_join(format!("127.0.0.1:{port}")).expect("join");
            let began = play_together(&[&host, &join], 5);
            assert_eq!(began, same, "{:?}", join.np_status());
            let said = [&host, &join].map(|c| c.np_status().message);
            assert_eq!(said.iter().any(|m| m.contains("another save on it")), !same);
        }
    }

    /// v3.8.4. The game in an archive is what the achievement server is asked about.
    #[test]
    fn an_archived_game_is_identified_by_what_is_in_it() {
        use std::io::Write as _;
        let rom = tiny_nrom();
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("game.nes", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&rom).unwrap();
        let archive = zip.finish().unwrap().into_inner();
        for file in [rom.clone(), archive] {
            let ctrl = NesController::new(file.clone(), DEFAULT_SAMPLE_RATE).expect("load");
            ctrl.ra_load_game(file, vec![1; 32], Vec::new()).unwrap();
            assert_eq!(ctrl.lock().ra_game.as_ref().unwrap().0, rom);
        }
        let huge = vec![0; MAX_ROM_BYTES + 1];
        let ctrl = NesController::new(rom, DEFAULT_SAMPLE_RATE).expect("load");
        assert!(ctrl.ra_load_game(huge, vec![1; 32], Vec::new()).is_err());
    }

    /// v3.8.4. The last frame of a movie is the movie's: it ran with the player's options.
    #[test]
    fn every_frame_of_a_movie_runs_as_it_was_recorded() {
        let load = || NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        let cycles = |c: &NesController| c.lock().nes.cycle();
        for frames in [1, 3] {
            let recorded = load();
            recorded.lock().nes.set_cpu_overclock(20);
            recorded.movie_record_from_power_on();
            for _ in 0..frames {
                recorded.run_frame();
            }
            let movie = recorded.movie_stop_recording();
            let played = load();
            played.movie_play(movie).expect("play");
            for frame in 0..frames {
                assert!(played.movie_is_playing(), "frame {frame}");
                played.run_frame();
            }
            assert_eq!(cycles(&played), cycles(&recorded), "{frames} frames");
            assert!(!played.movie_is_playing());
            let players_own = load().lock().nes.cpu_overclock();
            assert_eq!(played.lock().nes.cpu_overclock(), players_own);
        }
    }

    /// v3.8.4. A disk's save that lost its end, and one that is whole.
    #[test]
    fn a_disk_save_that_lost_its_end_is_refused() {
        let disk = synthetic_fds_disk(2);
        let load = || {
            NesController::new_with_fds_bios(
                disk.clone(),
                Some(synthetic_fds_bios()),
                DEFAULT_SAMPLE_RATE,
            )
            .expect("a disk")
        };
        let whole = load().disk_image_bytes();
        for length in [whole.len() / 2, whole.len() - 1] {
            let ctrl = load();
            let why = ctrl.boot_saved_disk(whole[..length].to_vec()).unwrap_err();
            assert!(why.to_string().contains("sides of the disk: 2"), "{why}");
            assert_eq!(ctrl.disk_side_count(), 2, "the original disk stays");
        }
        load().boot_saved_disk(whole).expect("a whole one");
    }

    /// `T-NETPLAY-MESH-NATIVE` on phones: three and four devices, each its own player.
    #[test]
    fn three_and_four_players_stay_in_sync() {
        for players in [3u8, 4] {
            let load = || NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
            let host = load();
            let port = host.np_host(0, players).expect("host bind");
            let status = host.np_status();
            assert_eq!(status.num_players, players);
            assert_eq!(status.detail, format!("1 of {players} players"));
            let guests: Vec<_> = (1..players).map(|_| load()).collect();
            for guest in &guests {
                guest.np_join(format!("127.0.0.1:{port}")).expect("join");
            }
            let mut all = vec![&host];
            all.extend(&guests);
            assert!(
                play_together(&all, 150),
                "{players}: {:?}",
                host.np_status()
            );
            let mut seats = Vec::new();
            for c in &all {
                assert_eq!(c.np_status().num_players, players);
                let g = c.lock();
                assert!(g.nes.four_score());
                let Some(NetplaySession::InGame(session, _)) = &g.netplay else {
                    panic!("in game");
                };
                seats.push(session.local_player());
                drop(g);
            }
            seats.sort_unstable();
            assert_eq!(seats, (0..players).collect::<Vec<_>>());
            let confirmed = |c: &&Arc<NesController>| c.np_status().confirmed_frame;
            let last = all.iter().filter_map(confirmed).min().expect("confirmed");
            let last = u32::try_from(last).unwrap();
            assert!(last > 60, "{last}");
            let digest = host.np_confirmed_digest_for_test(last);
            assert!(digest.is_some());
            for guest in &guests {
                assert_eq!(guest.np_confirmed_digest_for_test(last), digest);
            }
        }
    }

    /// v3.7.1 (`T-MOBILE-FORENSICS-DEADLINE`): a session that ended in a
    /// desync with forensics on, whose peer never answers, is released once
    /// `FORENSICS_DEADLINE` passes: `np_forensics` returns the no-state text
    /// once, the ended session is gone, and its UDP socket with it (the port
    /// binds again). Before, the bridge held all of it until `np_leave`. A real
    /// desync is not reachable on one core, so the test makes the move
    /// `np_advance_frame` makes on one, then backdates its end.
    #[test]
    fn an_ended_desync_session_is_released_at_the_forensics_deadline() {
        use std::net::{Ipv4Addr, UdpSocket};

        let (host, host_port) = host_of_a_desynced_session();
        assert_eq!(host.np_forensics(), None, "within the deadline");
        assert!(
            host.lock().netplay_ended.is_some(),
            "kept within the deadline"
        );

        // Past it: reported once, released, socket closed.
        let past = std::time::Instant::now()
            .checked_sub(rustynes_netplay::FORENSICS_DEADLINE + std::time::Duration::from_secs(1))
            .expect("a past instant");
        host.lock().netplay_ended.as_mut().expect("still ended").1 = past;
        assert_eq!(
            host.np_forensics().as_deref(),
            Some(rustynes_netplay::NO_PEER_STATE),
            "the deadline reports that the peer sent no state"
        );
        assert!(
            host.lock().netplay_ended.is_none(),
            "the session is released"
        );
        assert_eq!(host.np_forensics(), None, "reported once");
        UdpSocket::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, host_port)))
            .expect("the ended session's socket is closed, so its port binds again");
    }

    /// End-to-end loopback: two `NesController`s over `127.0.0.1` complete the
    /// host/join handshake (the host LISTENS and adopts the joiner's address from
    /// its first `Sync`), reach `InGame`, and advance ~120 frames with fixed
    /// inputs. Asserts both reach `InGame`, neither errors/desyncs, and their
    /// `confirmed_entering_digest` agree at a confirmed frame — the determinism /
    /// no-desync check. Real 2-device play needs two devices on the same LAN; the
    /// rollback/transport correctness itself is proven by `rustynes-netplay`'s
    /// own suites.
    #[test]
    fn two_controllers_handshake_and_stay_in_sync() {
        use std::net::{Ipv4Addr, UdpSocket};

        let host = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("host load");
        let join = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("join load");

        // The host listens on an OS-picked port; the joiner dials it.
        let host_port = host.np_host(0, 2).expect("host bind");
        let host_addr = SocketAddr::from((Ipv4Addr::LOCALHOST, host_port));
        // Sanity: the probe-free path — the joiner connects to the bound port.
        let _ = UdpSocket::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)));
        join.np_join(host_addr.to_string()).expect("join connect");

        // Pump both until both reach InGame or a bounded number of rounds.
        let mut rounds = 0;
        while !(host.np_status().phase == NpPhase::InGame
            && join.np_status().phase == NpPhase::InGame)
            && rounds < 500
        {
            host.np_advance_frame(0);
            join.np_advance_frame(0);
            rounds += 1;
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!(
            host.np_status().phase,
            NpPhase::InGame,
            "host reached InGame"
        );
        assert_eq!(
            join.np_status().phase,
            NpPhase::InGame,
            "joiner reached InGame"
        );

        // Advance ~120 frames with a fixed input on each side; neither errors.
        for _ in 0..120 {
            host.np_advance_frame(Buttons::A.bits());
            join.np_advance_frame(Buttons::A.bits());
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let hs = host.np_status();
        let js = join.np_status();
        assert_ne!(
            hs.phase,
            NpPhase::Error,
            "host did not error: {}",
            hs.message
        );
        assert_ne!(
            js.phase,
            NpPhase::Error,
            "joiner did not error: {}",
            js.message
        );
        assert!(!hs.desync && !js.desync, "no desync detected");

        // The joiner vanishes. The host waits for it, and not for ever (v3.8.2).
        let after = |ticks: u32| {
            for _ in 0..ticks {
                host.np_advance_frame(0);
            }
            host.np_status()
        };
        // It plays on as far as it may predict; then it stands still.
        while !after(1).stalled {}
        let waiting = after(NP_SILENT_TICKS - 2);
        assert_eq!(waiting.phase, NpPhase::InGame, "{}", waiting.message);
        assert!(waiting.stalled);

        // Both peers confirmed a common prefix; their confirmed digests must
        // agree (the cross-peer determinism property). Find a frame both have
        // confirmed and compare via the live sessions.
        let common = hs
            .confirmed_frame
            .zip(js.confirmed_frame)
            .map(|(a, b)| a.min(b));
        if let Some(common) = common {
            // Pick a confirmed frame below the boundary to compare digests.
            let probe = u32::try_from(common.saturating_sub(2)).unwrap_or(0);
            let hd = host.np_confirmed_digest_for_test(probe);
            let jd = join.np_confirmed_digest_for_test(probe);
            if let (Some(hd), Some(jd)) = (hd, jd) {
                assert_eq!(hd, jd, "confirmed entering digests agree at frame {probe}");
            }
        }

        let lost = after(1);
        assert_eq!(lost.phase, NpPhase::Error);
        assert!(lost.message.contains("connection lost"), "{}", lost.message);
        assert!(!lost.desync);
    }

    // --- Netplay (v1.8.7) — room-code / internet path --------------------
    //
    // The loopback proof for the room-code (NAT-traversal) path: two
    // `NesController`s drive `np_host_room` / `np_join_room` against an
    // in-process WebSocket signaling relay + a mock STUN responder (the same
    // harness shape as `rustynes-netplay`'s `tests/nat_loopback.rs`), pump
    // `np_advance_frame` until both reach `InGame`, and assert their confirmed
    // digests agree. On loopback there is no NAT, so the hole-punch path
    // succeeds (no TURN needed) — proving the Negotiating → Connecting → InGame
    // wiring through the bridge end-to-end.

    mod room {
        // Test-harness scaffolding — relax the pedantic/nursery lints that fire
        // on the mock relay + the long end-to-end flow (matching the allow-set on
        // `rustynes-netplay`'s `tests/nat_loopback.rs`); not worth fracturing the
        // mock for.
        #![allow(
            clippy::items_after_statements,
            clippy::collection_is_never_read,
            clippy::manual_let_else,
            clippy::collapsible_if,
            clippy::redundant_clone
        )]
        use super::*;
        use std::collections::HashMap;
        use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
        use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
        use std::sync::mpsc::Sender as MpscSender;
        use std::sync::{Arc, Mutex};
        use std::thread;
        use std::time::{Duration, Instant};

        use rustynes_netplay::{Action, ClientId, Relay, SignalMessage};

        const MAGIC_COOKIE: u32 = 0x2112_A442;

        /// Build a STUN Binding Success Response with an XOR-MAPPED-ADDRESS for a
        /// v4 `addr` (echoing the source the responder saw) — the loopback peer
        /// address that the other side can actually reach.
        fn build_stun_success(addr: SocketAddr, tx: &[u8; 12]) -> Vec<u8> {
            let SocketAddr::V4(v4) = addr else {
                panic!("mock stun is loopback v4 only");
            };
            let cookie_be = MAGIC_COOKIE.to_be_bytes();
            let cookie_hi16 = u16::try_from(MAGIC_COOKIE >> 16).unwrap();
            let x_port = v4.port() ^ cookie_hi16;
            let mut x_addr = v4.ip().octets();
            for (b, k) in x_addr.iter_mut().zip(cookie_be.iter()) {
                *b ^= *k;
            }
            let mut value = vec![0u8, 0x01]; // reserved + family v4
            value.extend_from_slice(&x_port.to_be_bytes());
            value.extend_from_slice(&x_addr);

            let mut attr = Vec::new();
            attr.extend_from_slice(&0x0020u16.to_be_bytes()); // XOR-MAPPED-ADDRESS
            attr.extend_from_slice(&u16::try_from(value.len()).unwrap().to_be_bytes());
            attr.extend_from_slice(&value);

            let mut msg = Vec::new();
            msg.extend_from_slice(&0x0101u16.to_be_bytes()); // Binding Success
            msg.extend_from_slice(&u16::try_from(attr.len()).unwrap().to_be_bytes());
            msg.extend_from_slice(&MAGIC_COOKIE.to_be_bytes());
            msg.extend_from_slice(tx);
            msg.extend_from_slice(&attr);
            msg
        }

        /// A mock STUN server echoing each Binding Request's source address.
        fn spawn_mock_stun() -> (SocketAddr, Arc<AtomicBool>, thread::JoinHandle<()>) {
            let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind mock stun");
            socket
                .set_read_timeout(Some(Duration::from_millis(50)))
                .unwrap();
            let addr = socket.local_addr().unwrap();
            let stop = Arc::new(AtomicBool::new(false));
            let stop_t = Arc::clone(&stop);
            let handle = thread::spawn(move || {
                let mut buf = [0u8; 512];
                while !stop_t.load(Ordering::Relaxed) {
                    match socket.recv_from(&mut buf) {
                        Ok((len, from)) if len >= 20 => {
                            let tx: [u8; 12] = buf[8..20].try_into().unwrap();
                            let resp = build_stun_success(from, &tx);
                            let _ = socket.send_to(&resp, from);
                        }
                        Ok(_) => {}
                        Err(e)
                            if e.kind() == std::io::ErrorKind::WouldBlock
                                || e.kind() == std::io::ErrorKind::TimedOut => {}
                        Err(_) => break,
                    }
                }
            });
            (addr, stop, handle)
        }

        type Outbox = Arc<Mutex<HashMap<ClientId, MpscSender<SignalMessage>>>>;

        /// A mock signaling relay: a real WebSocket server on `127.0.0.1`
        /// driving the production [`Relay`] routing logic.
        fn spawn_mock_relay() -> (String, Arc<AtomicBool>) {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind mock relay");
            listener.set_nonblocking(true).unwrap();
            let addr = listener.local_addr().unwrap();
            let url = format!("ws://{addr}");
            let stop = Arc::new(AtomicBool::new(false));
            let stop_t = Arc::clone(&stop);

            let relay = Arc::new(Mutex::new(Relay::new()));
            let outbox: Outbox = Arc::new(Mutex::new(HashMap::new()));
            let next_id = Arc::new(AtomicU64::new(1));

            thread::spawn(move || {
                let mut workers = Vec::new();
                while !stop_t.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _peer)) => {
                            stream.set_nonblocking(false).ok();
                            let relay = Arc::clone(&relay);
                            let outbox = Arc::clone(&outbox);
                            let id = next_id.fetch_add(1, Ordering::Relaxed);
                            let stop_w = Arc::clone(&stop_t);
                            workers.push(thread::spawn(move || {
                                relay_client_worker(stream, id, &relay, &outbox, &stop_w);
                            }));
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(2));
                        }
                        Err(_) => break,
                    }
                }
            });
            (url, stop)
        }

        fn relay_client_worker(
            stream: TcpStream,
            id: ClientId,
            relay: &Mutex<Relay>,
            outbox: &Outbox,
            stop: &AtomicBool,
        ) {
            use tungstenite::Message;

            let mut ws = match tungstenite::accept(stream) {
                Ok(ws) => ws,
                Err(_) => return,
            };
            let _ = ws
                .get_ref()
                .set_read_timeout(Some(Duration::from_millis(10)));
            let (out_tx, out_rx) = std::sync::mpsc::channel::<SignalMessage>();
            outbox.lock().unwrap().insert(id, out_tx);

            while !stop.load(Ordering::Relaxed) {
                while let Ok(msg) = out_rx.try_recv() {
                    if ws.send(Message::Text(msg.to_json().into())).is_err() {
                        return;
                    }
                }
                match ws.read() {
                    Ok(Message::Text(txt)) => {
                        if let Some(msg) = SignalMessage::parse(&txt) {
                            let actions = relay.lock().unwrap().handle(id, msg);
                            dispatch(&actions, outbox);
                        }
                    }
                    Ok(Message::Close(_)) => break,
                    Ok(_) => {}
                    Err(tungstenite::Error::Io(e))
                        if matches!(
                            e.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) => {}
                    Err(_) => break,
                }
            }
            let _ = relay.lock().unwrap().disconnect(id);
        }

        fn dispatch(actions: &[Action], outbox: &Outbox) {
            let map = outbox.lock().unwrap();
            for action in actions {
                if let Action::Send { to, msg } = action {
                    if let Some(tx) = map.get(to) {
                        let _ = tx.send(msg.clone());
                    }
                }
            }
        }

        /// End-to-end loopback for the v1.8.7 room-code path: two
        /// `NesController`s host/join by room code through the bridge, traverse
        /// NAT (signaling + STUN + loopback hole-punch), reach `InGame`, advance
        /// frames, and agree on their confirmed digests. The room-code create /
        /// join + the `Negotiating → Connecting → InGame` transition are all
        /// exercised through the public FFI surface.
        #[test]
        #[allow(clippy::too_many_lines)]
        fn two_controllers_host_join_by_room_code() {
            let host = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("host load");
            let join = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("join load");

            let (stun_addr, stun_stop, stun_handle) = spawn_mock_stun();
            let (relay_url, relay_stop) = spawn_mock_relay();
            // Let the relay listener come up.
            thread::sleep(Duration::from_millis(20));

            let cfg = NpNetConfig {
                stun_servers: vec![stun_addr.to_string()],
                turn_url: None,
                turn_user: None,
                turn_secret: None,
                signaling_url: relay_url.clone(),
            };

            let room = host
                .np_host_room(2, cfg.clone())
                .expect("host room returns a code");
            assert_eq!(room.len(), 6, "room code is 6 chars");
            assert_eq!(host.np_status().phase, NpPhase::Negotiating);
            assert!(host.np_is_active());

            join.np_join_room(room, cfg).expect("join by room code");
            assert_eq!(join.np_status().phase, NpPhase::Negotiating);

            // Pump both through Negotiating → Connecting → InGame (bounded).
            let deadline = Instant::now() + Duration::from_secs(20);
            while Instant::now() < deadline
                && !(host.np_status().phase == NpPhase::InGame
                    && join.np_status().phase == NpPhase::InGame)
            {
                host.np_advance_frame(0);
                join.np_advance_frame(0);
                let hs = host.np_status();
                let js = join.np_status();
                assert_ne!(hs.phase, NpPhase::Error, "host negotiation: {}", hs.message);
                assert_ne!(js.phase, NpPhase::Error, "join negotiation: {}", js.message);
                thread::sleep(Duration::from_millis(2));
            }

            assert_eq!(
                host.np_status().phase,
                NpPhase::InGame,
                "host reached InGame via room code (detail: {})",
                host.np_status().detail
            );
            assert_eq!(
                join.np_status().phase,
                NpPhase::InGame,
                "joiner reached InGame via room code (detail: {})",
                join.np_status().detail
            );

            // Advance frames with fixed input; neither errors / desyncs.
            for _ in 0..120 {
                host.np_advance_frame(Buttons::A.bits());
                join.np_advance_frame(Buttons::A.bits());
                std::thread::sleep(Duration::from_millis(1));
            }
            let hs = host.np_status();
            let js = join.np_status();
            assert_ne!(
                hs.phase,
                NpPhase::Error,
                "host did not error: {}",
                hs.message
            );
            assert_ne!(
                js.phase,
                NpPhase::Error,
                "joiner did not error: {}",
                js.message
            );
            assert!(
                !hs.desync && !js.desync,
                "no desync over the room-code path"
            );
            assert!(
                !hs.relayed && !js.relayed,
                "loopback uses the direct punch path"
            );

            // Confirmed digests agree (cross-peer determinism after handoff).
            let common = hs
                .confirmed_frame
                .zip(js.confirmed_frame)
                .map(|(a, b)| a.min(b));
            if let Some(common) = common {
                let probe = u32::try_from(common.saturating_sub(2)).unwrap_or(0);
                let hd = host.np_confirmed_digest_for_test(probe);
                let jd = join.np_confirmed_digest_for_test(probe);
                if let (Some(hd), Some(jd)) = (hd, jd) {
                    assert_eq!(hd, jd, "confirmed digests agree at frame {probe}");
                }
            }

            stun_stop.store(true, Ordering::Relaxed);
            relay_stop.store(true, Ordering::Relaxed);
            let _ = stun_handle.join();
        }
    }

    /// v2.9.9 (NF-18) — movies and netplay are mutually exclusive in the
    /// bridge, and neither lets a Reset, a Power Cycle or a state load change
    /// the machine under it -- the desktop's rule since v2.3.0.
    ///
    /// A `.rnm` and a netplay session both carry controller input only, so an
    /// action outside that stream breaks them: a recording no longer replays,
    /// and a netplay peer desyncs. Before v2.9.9 these entry points checked
    /// only for a cabinet or hardcore, and neither host gated them.
    #[test]
    fn a_movie_or_netplay_session_refuses_timeline_changes() {
        // A recording: Reset, Power Cycle and a state load leave the machine
        // as it is; netplay refuses to start.
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        let blob = ctrl.save_state();
        ctrl.movie_record_from_here();
        for _ in 0..3 {
            ctrl.step_frame();
        }
        let before = ctrl.save_state();
        ctrl.reset();
        ctrl.power_cycle();
        assert_eq!(
            ctrl.save_state(),
            before,
            "Reset / Power Cycle during a movie"
        );
        assert!(
            ctrl.load_state(blob.clone()).is_err(),
            "load during a movie"
        );
        assert_eq!(ctrl.save_state(), before, "the load changed the machine");
        assert!(
            ctrl.np_host(0, 2).is_err(),
            "netplay started during a movie"
        );
        assert!(!ctrl.np_is_active());
        let movie = ctrl.movie_stop_recording();

        // Netplay (connecting is enough: the session owns the timeline): no
        // movie may start, and the console is left alone.
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        ctrl.np_host(0, 2).expect("host bind");
        let before = ctrl.save_state();
        ctrl.movie_record_from_power_on();
        ctrl.movie_record_from_here();
        assert!(
            !ctrl.movie_is_recording(),
            "a recording started during netplay"
        );
        assert!(ctrl.movie_play(movie).is_err(), "playback during netplay");
        assert!(!ctrl.movie_is_playing());
        ctrl.reset();
        ctrl.power_cycle();
        assert!(ctrl.load_state(blob).is_err(), "load during netplay");
        assert_eq!(
            ctrl.save_state(),
            before,
            "the console changed under netplay"
        );
        ctrl.np_leave();
    }

    /// v3.5.0 — a disk swap and a coin are refused during a netplay session
    /// (the peer would desync) and during playback, allowed outside both and
    /// during a recording (format 7 records them). Found by the ora-movie
    /// agent: until v3.5.0 the bridge asked nothing before either.
    #[test]
    fn disk_swaps_and_coins_are_refused_during_netplay_and_playback() {
        // Disk: normal path, then netplay.
        let disk = NesController::new_with_fds_bios(
            synthetic_fds_disk(2),
            Some(synthetic_fds_bios()),
            DEFAULT_SAMPLE_RATE,
        )
        .expect("disk loads");
        disk.step_frame();
        disk.set_disk_side(Some(1)).expect("outside netplay");
        assert_eq!(disk.inserted_disk_side(), Some(1));
        disk.np_host(0, 2).expect("host bind");
        let err = disk.set_disk_side(Some(0)).expect_err("during netplay");
        assert!(matches!(err, MobileError::Netplay { .. }), "{err}");
        assert_eq!(disk.inserted_disk_side(), Some(1), "the disk did not move");
        disk.np_leave();
        disk.set_disk_side(Some(0)).expect("after leaving");
        assert_eq!(disk.inserted_disk_side(), Some(0));

        // Coin: normal path (the bridge latches the hold even on a non-Vs.
        // cartridge, where the core ignores the coin), then netplay.
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        ctrl.insert_coin(0).expect("outside netplay");
        assert_eq!(ctrl.lock().coin_frames, VS_COIN_HOLD_FRAMES);
        ctrl.step_frame();
        let held = ctrl.lock().coin_frames;
        ctrl.np_host(0, 2).expect("host bind");
        let err = ctrl.insert_coin(0).expect_err("during netplay");
        assert!(matches!(err, MobileError::Netplay { .. }), "{err}");
        assert_eq!(ctrl.lock().coin_frames, held, "no coin latched");
        ctrl.np_leave();

        // A recording allows both (format 7 records them); playback refuses.
        let ctrl = NesController::new(tiny_nrom(), DEFAULT_SAMPLE_RATE).expect("load");
        ctrl.movie_record_from_here();
        ctrl.insert_coin(0).expect("during a recording");
        for _ in 0..4 {
            ctrl.step_frame();
        }
        let movie = ctrl.movie_stop_recording();
        ctrl.movie_play(movie).expect("play");
        assert!(ctrl.movie_is_playing());
        let err = ctrl.insert_coin(0).expect_err("during playback");
        assert!(matches!(err, MobileError::Movie { .. }), "{err}");
        let err = ctrl.set_disk_side(None).expect_err("during playback");
        assert!(matches!(err, MobileError::Movie { .. }), "{err}");
    }

    /// v2.9.9 (NF-22) — on a Vs. `DualSystem` cabinet the palette and Four
    /// Score setters reach BOTH consoles, and a Power Cycle (which rebuilds
    /// the cabinet from its ROM) keeps them.
    ///
    /// `set_four_score` and `load_palette` wrote `g.nes`, the main console
    /// (seated outside the cabinet between calls), never the sub, so the two
    /// screens used different palettes; and `power_cycle` rebuilt both
    /// consoles from the ROM, which reset the main one to the default too.
    #[test]
    fn cabinet_palette_and_four_score_reach_both_consoles_and_survive_power_cycle() {
        let ctrl = NesController::new(synthetic_dual_cabinet(), DEFAULT_SAMPLE_RATE)
            .expect("cabinet loads");
        let mut pal = vec![0u8; 192];
        pal[0] = 0x12;
        ctrl.load_palette(pal).unwrap();
        ctrl.set_four_score(true);
        let check = |when: &str| {
            let g = ctrl.lock();
            let sub = g.dual.as_ref().expect("a cabinet").system.sub();
            for (name, nes) in [("main", &g.nes), ("sub", sub)] {
                assert_eq!(
                    nes.custom_palette().map(|p| p[0][0]),
                    Some(0x12),
                    "{when}: {name} palette"
                );
                assert!(nes.four_score(), "{when}: {name} Four Score");
            }
        };
        check("after the setters");
        ctrl.power_cycle();
        check("after a Power Cycle");
        ctrl.clear_palette();
        let g = ctrl.lock();
        let cleared = g.nes.custom_palette().is_none()
            && g.dual
                .as_ref()
                .unwrap()
                .system
                .sub()
                .custom_palette()
                .is_none();
        drop(g);
        assert!(cleared, "clear_palette reaches both consoles");
    }

    /// v2.9.9 (re-audit NF-21) — the identity the hosts key their stores by is
    /// the core's: the bytes after the header, so a header-only difference and
    /// a zip container do not change it, and the free function agrees with a
    /// built console without needing one.
    #[test]
    fn rom_identity_is_the_cores_and_ignores_the_header_and_the_zip() {
        use std::io::Write as _;
        let rom = tiny_nrom();
        let ctrl = NesController::new(rom.clone(), DEFAULT_SAMPLE_RATE).expect("load");
        let id = ctrl.rom_identity();
        let built = Nes::from_rom(&rom).expect("parse");
        assert_eq!(id, hex_lower(built.rom_sha256()));
        assert_ne!(
            id,
            hex_lower(built.image_sha256()),
            "the identity is not the whole file's hash"
        );
        assert_eq!(rom_identity_of_file(rom.clone()).expect("in range"), id);

        // A header-only difference (unused iNES 1.0 padding byte).
        let mut reheaded = rom.clone();
        reheaded[12] = 0x01;
        assert_eq!(rom_identity_of_file(reheaded).expect("in range"), id);

        // The same image in a `.zip`.
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zip.start_file("game.nes", opts).expect("entry");
        zip.write_all(&rom).expect("write");
        let zipped = zip.finish().expect("finish").into_inner();
        assert_eq!(rom_identity_of_file(zipped.clone()).expect("in range"), id);
        let from_zip = NesController::new(zipped, DEFAULT_SAMPLE_RATE).expect("zip load");
        assert_eq!(from_zip.rom_identity(), id);

        // An FDS disk is keyed by the whole image, as the core does, and
        // without the BIOS a console would need.
        let disk = synthetic_fds_disk(1);
        let fds = NesController::new_with_fds_bios(
            disk.clone(),
            Some(synthetic_fds_bios()),
            DEFAULT_SAMPLE_RATE,
        )
        .expect("disk load");
        assert_eq!(
            rom_identity_of_file(disk).expect("in range"),
            fds.rom_identity()
        );
        // Over the limit: refused, as a load is.
        assert!(rom_identity_of_file(vec![0; MAX_ROM_BYTES + 1]).is_err());
    }

    /// v3.4.0: the hosted base only fills what the caller left empty, and a
    /// build without one maps the config exactly as before.
    mod hosted_config {
        use super::*;

        fn cfg(signaling: &str, turn: bool) -> NpNetConfig {
            NpNetConfig {
                stun_servers: vec![],
                turn_url: turn.then(|| "127.0.0.1:3478".to_string()),
                turn_user: turn.then(|| "user".to_string()),
                turn_secret: turn.then(|| "secret".to_string()),
                signaling_url: signaling.to_string(),
            }
        }

        fn relay() -> TurnConfig {
            TurnConfig {
                server: "198.51.100.7:3478".parse().expect("addr"),
                username: "hosted-user".into(),
                credential: "hosted-cred".into(),
            }
        }

        /// v3.5.0 (`T-MOBILE-RELAY-VALIDATE`): the exported validator gives
        /// every row of the shared relay-URL table the same verdict as the
        /// parser the connect path uses (the netplay crate runs the table
        /// against that parser directly).
        #[test]
        fn the_exported_relay_validator_matches_the_shared_table() {
            let mut rows = 0;
            let mut accepted = 0;
            let mut wrong = Vec::new();
            for line in include_str!("../../rustynes-netplay/testdata/relay_urls.tsv").lines() {
                if line.starts_with('#') || line.is_empty() {
                    continue;
                }
                let mut f = line.splitn(3, '\t');
                let accept = f.next() == Some("accept");
                let url = f.next().expect("url");
                let url = if url == "<empty>" {
                    String::new()
                } else {
                    url.replace("\\n", "\n")
                };
                rows += 1;
                accepted += usize::from(accept);
                if np_validate_relay_url(url.clone()) != accept {
                    wrong.push(format!("{url:?}: want accept={accept}"));
                }
            }
            assert!(
                accepted >= 10 && rows - accepted >= 20,
                "{accepted} of {rows}"
            );
            assert!(
                wrong.is_empty(),
                "{} of {rows} wrong: {wrong:?}",
                wrong.len()
            );
        }

        /// v3.5.0 (`T-MOBILE-RELAY-VALIDATE`): both shells decide "is this a
        /// relay URL" by calling the bridge and nothing else. Kotlin and Swift
        /// cannot be compiled in this crate's test run, so this is a source
        /// check of the two gates: each must return the bridge's verdict and
        /// must not carry a parser of its own (Android's old `RELAY_URL`
        /// regex, iOS's old `URL(string:)` host test), which is how the three
        /// disagreed before.
        #[test]
        fn the_shells_ask_the_bridge_and_parse_nothing_themselves() {
            fn body<'a>(src: &'a str, start: &str, end: &str) -> &'a str {
                let i = src
                    .find(start)
                    .unwrap_or_else(|| panic!("{start:?} not found"));
                let rest = &src[i..];
                let j = rest
                    .find(end)
                    .unwrap_or_else(|| panic!("end of {start:?} not found"));
                &rest[..j]
            }
            // Line endings normalised first: a Windows checkout has CRLF, so
            // the `"\n}\n"` end marker never matched there (Windows CI on
            // #624, the same trap as v3.4.1's `release_anchor_audit`).
            let kt = include_str!(
                "../../../android/app/src/main/java/com/doublegate/rustynes/Netplay.kt"
            )
            .replace("\r\n", "\n");
            let kt = kt.as_str();
            let gate = body(kt, "fun onlineNetplayConfigured(", "\n}\n");
            assert!(
                gate.contains("return npValidateRelayUrl(url)"),
                "Android gate: {gate}"
            );
            assert!(
                !gate.contains("Regex") && !gate.contains(".matches("),
                "Android gate parses: {gate}"
            );
            assert!(
                !kt.contains("RELAY_URL"),
                "Android still carries its own relay regex"
            );
            assert!(kt.contains("import uniffi.rustynes_mobile.npValidateRelayUrl"));

            let swift =
                include_str!("../../../ios/RustyNES/NetplayModel.swift").replace("\r\n", "\n");
            let swift = swift.as_str();
            let gate = body(swift, "var signalingConfigured: Bool {", "\n    }\n");
            assert!(
                gate.contains("return npValidateRelayUrl(url: u)"),
                "iOS gate: {gate}"
            );
            assert!(!gate.contains("URL(string"), "iOS gate parses: {gate}");
        }

        /// v3.4.1: the shells' room-code gate reports exactly whether a base
        /// is compiled in. The value is the build's, so the assertion is too:
        /// a stock (CI) build reports false, a release build true.
        #[test]
        fn hosted_availability_follows_the_compiled_base() {
            assert_eq!(
                np_hosted_available(),
                rustynes_netplay::hosted::BUILD_HOSTED_BASE
                    .and_then(rustynes_netplay::hosted::normalize_base)
                    .is_some()
            );
        }

        #[test]
        fn without_a_hosted_base_nothing_changes_and_nothing_is_fetched() {
            let c = cfg("", false);
            let nat = c.to_nat_config_with(None, |_| panic!("fetched without a hosted base"));
            assert_eq!(nat.signaling_url, "");
            assert!(nat.turn.is_none());
            // And the real entry point, in a stock build, agrees.
            if rustynes_netplay::hosted::BUILD_HOSTED_BASE.is_none() {
                let real = c.to_nat_config();
                assert_eq!(real.signaling_url, nat.signaling_url);
                assert!(real.turn.is_none());
            }
        }

        #[test]
        fn a_hosted_base_fills_the_lobby_and_the_relay() {
            let mut asked = None;
            let nat =
                cfg("", false).to_nat_config_with(Some("https://h.example.workers.dev"), |b| {
                    asked = Some(b.to_string());
                    Some(relay())
                });
            assert_eq!(nat.signaling_url, "wss://h.example.workers.dev/signal");
            assert_eq!(asked.as_deref(), Some("https://h.example.workers.dev"));
            let t = nat.turn.expect("hosted relay");
            assert_eq!(t.username, "hosted-user");
            assert_eq!(t.server, relay().server);
        }

        #[test]
        fn the_callers_endpoints_win() {
            let nat = cfg("wss://mine.example/", true)
                .to_nat_config_with(Some("https://h.dev"), |_| {
                    panic!("fetched despite a configured relay")
                });
            assert_eq!(nat.signaling_url, "wss://mine.example/");
            assert_eq!(nat.turn.expect("configured relay").username, "user");
        }

        #[test]
        fn a_refused_fetch_leaves_the_relay_off() {
            let nat = cfg("", false).to_nat_config_with(Some("https://h.dev"), |_| None);
            assert_eq!(nat.signaling_url, "wss://h.dev/signal");
            assert!(nat.turn.is_none());
        }
    }

    /// A directory of a test's own, gone with it.
    struct Dir(std::path::PathBuf);
    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("rustynes-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A Datach image; `n` makes it another game.
    fn datach(n: u8) -> Vec<u8> {
        let mut rom = b"NES\x1A".to_vec();
        rom.extend_from_slice(&[2, 0, 0xD2, 0x98, 0, 0, 0x10, 0x07]);
        rom.resize(16, 0);
        rom.resize(16 + 0x8000, 0xEA);
        for at in [0x7FFA, 0x7FFC, 0x7FFE] {
            (rom[16 + at], rom[17 + at]) = (0x00, 0xC0);
        }
        rom[16] = n;
        rom
    }

    /// One Datach game as the Android and iOS hosts run it: its `.sav`, then the memory.
    struct Playing {
        ctrl: Arc<NesController>,
        sav: std::path::PathBuf,
        last: Vec<u8>,
        told: Option<String>,
    }
    impl Playing {
        fn new(dir: &Dir, n: u8) -> Self {
            let sav = dir.0.join(format!("{n}.sav"));
            let ctrl = NesController::new(datach(n), 48_000).unwrap();
            if let Ok(bytes) = std::fs::read(&sav) {
                ctrl.load_battery_ram(bytes).unwrap();
            }
            let last = ctrl.battery_ram();
            Self {
                ctrl,
                sav,
                last,
                told: None,
            }
        }
        fn open(mut self) -> Self {
            self.told = self
                .ctrl
                .open_main_unit(self.sav.to_str().unwrap().to_string());
            self
        }
        /// What both hosts' savers do.
        fn flush(&mut self) -> Option<String> {
            let why = self.ctrl.store_main_unit();
            let now = self.ctrl.battery_ram();
            if now != self.last {
                std::fs::write(&self.sav, &now).unwrap();
                self.last = now;
            }
            why
        }
        fn fill(&self, bytes: std::ops::Range<usize>, value: u8) {
            self.ctrl.lock().nes.save_data_mut()[bytes].fill(value);
        }
        fn main(&self) -> Vec<u8> {
            self.ctrl.lock().nes.save_data()[..256].to_vec()
        }
    }

    /// The table in `docs/mappers.md` ("Where the Datach's memory is saved"), by the calls
    /// the hosts make: opening writes nothing, and each byte goes to its one home.
    #[test]
    fn every_state_of_the_two_datach_files() {
        let own = |len: usize, main: u8| [vec![main; 256], vec![0x44; len - 256]].concat();
        for mine in [
            None,
            Some(own(384, 0x33)),
            Some(own(256, 0x33)),
            Some(own(384, 0xFF)),
        ] {
            for held in [
                None,
                Some(vec![0x22; 256]),
                Some(vec![0xFF; 256]),
                Some(vec![0x22; 100]),
                Some(vec![0x22; 300]),
            ] {
                let case = format!(
                    "own {:?}, shared {:?}",
                    mine.as_ref().map(|b| (b.len(), b[0])),
                    held.as_ref().map(|b| (b.len(), b[0]))
                );
                let dir = Dir::new("datach-table");
                let unit = dir.0.join("datach-main-unit.sav");
                let sav = dir.0.join("1.sav");
                for (path, bytes) in [(&sav, &mine), (&unit, &held)] {
                    if let Some(bytes) = bytes {
                        std::fs::write(path, bytes).unwrap();
                    }
                }
                let is = |path: &std::path::Path, bytes: &Option<Vec<u8>>| {
                    std::fs::read(path).ok() == *bytes
                };
                let good = held.as_ref().is_none_or(|b| b.len() == 256);
                let mut game = Playing::new(&dir, 1).open();
                assert_eq!(game.told.is_none(), good, "{case}: told");
                let begins = mine.as_ref().map_or(0xFF, |b| b[0]);
                let finds = held.as_ref().filter(|_| good).map_or(begins, |b| b[0]);
                assert_eq!(game.main(), [finds; 256], "{case}: finds");
                assert_eq!(game.flush(), None, "{case}");
                assert!(is(&sav, &mine) && is(&unit, &held), "{case}: opened");

                // The adapter's memory goes to its file only.
                game.fill(0..256, 0x55);
                assert_eq!(game.flush(), None, "{case}");
                assert!(is(&sav, &mine), "{case}: own, after the main unit's change");
                let now = if good { Some(vec![0x55; 256]) } else { held };
                assert!(is(&unit, &now), "{case}: shared, after its change");

                // And the cartridge's to its own, behind what stood there.
                game.fill(256..384, 0x66);
                assert_eq!(game.flush(), None, "{case}");
                let whole = [vec![begins; 256], vec![0x66; 128]].concat();
                assert!(is(&sav, &Some(whole)), "{case}: own, after its change");
                assert!(is(&unit, &now), "{case}: shared, after the other's change");
            }
        }
    }

    /// Android prepares the next game while the one before plays on, and gives it the
    /// memory when that one has stored its own.
    #[test]
    fn a_datach_game_finds_what_the_one_before_left_last() {
        let dir = Dir::new("datach-switch");
        std::fs::write(dir.0.join("2.sav"), [0x33; 384]).unwrap();
        let mut a = Playing::new(&dir, 1).open();
        // A game that has used nothing takes nothing away from the next one.
        assert_eq!(a.flush(), None);
        let mut b = Playing::new(&dir, 2).open();
        assert_eq!(b.main(), [0x33; 256], "its own, from before v3.8.3");
        b.flush();
        assert_eq!(std::fs::read(&b.sav).unwrap(), [0x33; 384]);

        // And one that has, up to its last frame, leaves it.
        let mut a = Playing::new(&dir, 1).open();
        let b = Playing::new(&dir, 2);
        a.fill(0..256, 0x11);
        a.flush();
        let mut b = b.open();
        assert_eq!(b.main(), [0x11; 256]);
        b.flush();
        assert_eq!(std::fs::read(&b.sav).unwrap(), [0x33; 384], "still there");
        // A late write of the one before does not undo what the next has done.
        b.fill(0..256, 0x22);
        b.flush();
        a.fill(0..256, 0x12);
        a.flush();
        assert_eq!(Playing::new(&dir, 1).open().main(), [0x22; 256]);
    }

    /// Android's automatic state: its save is what the `.sav` is to hold, the game goes on
    /// from it although the adapter's memory is not in that file, and finds in the adapter
    /// what another game has left there since.
    #[test]
    fn a_resumed_datach_game_finds_the_adapter_as_it_is_now() {
        let dir = Dir::new("datach-resume");
        std::fs::write(dir.0.join("1.sav"), [0x33; 384]).unwrap();
        let mut a = Playing::new(&dir, 1).open();
        a.fill(0..256, 0x11);
        a.fill(256..384, 0x44);
        a.flush();
        let auto = a.ctrl.auto_state().unwrap();
        assert_eq!(auto.battery, a.ctrl.battery_ram());
        assert_eq!(auto.battery, std::fs::read(&a.sav).unwrap());
        let mut b = Playing::new(&dir, 2).open();
        b.fill(0..256, 0x22);
        b.flush();

        let a = Playing::new(&dir, 1);
        let went = a.ctrl.resume_auto_state(auto.state.clone(), true).unwrap();
        assert_eq!(went, ResumeOutcome::Resumed);
        let mut a = a.open();
        assert_eq!(a.main(), [0x22; 256]);
        a.flush();
        assert_eq!(b.main(), Playing::new(&dir, 2).open().main());
        // Another save of the cartridge's own is still a reason not to.
        a.fill(256..384, 0x45);
        a.flush();
        let went = Playing::new(&dir, 1)
            .ctrl
            .resume_auto_state(auto.state, true);
        assert_eq!(went.unwrap(), ResumeOutcome::SaveIsNewer);
    }

    /// v3.8.4. After an update from v3.8.2: the state is older than the save, which differs
    /// from it in the adapter's memory only, and no game has written the shared file yet.
    #[test]
    fn a_resumed_datach_game_has_the_adapter_of_its_save_where_nothing_is_shared() {
        for shared in [None, Some([0x77; 256])] {
            let dir = Dir::new("datach-resume-old");
            std::fs::write(dir.0.join("1.sav"), [0x33; 384]).unwrap();
            let old = Playing::new(&dir, 1);
            old.ctrl.lock().nes.save_data_mut()[..256].fill(0x11);
            let auto = old.ctrl.auto_state().unwrap();
            let unit = dir.0.join("datach-main-unit.sav");
            assert!(!unit.exists(), "fixture");
            if let Some(shared) = shared {
                std::fs::write(&unit, shared).unwrap();
            }
            let game = Playing::new(&dir, 1);
            let went = game.ctrl.resume_auto_state(auto.state, true).unwrap();
            assert_eq!(went, ResumeOutcome::Resumed);
            assert_eq!(game.open().main(), shared.unwrap_or([0x33; 256]));
        }
    }

    /// A host stores from the timer of its saver and from the switch of the games, on
    /// different threads. What the game has last is what the file has in the end.
    #[test]
    fn two_stores_at_once_leave_the_newer_memory() {
        let dir = Dir::new("datach-at-once");
        let a = Playing::new(&dir, 1).open();
        let path = dir.0.join("datach-main-unit.sav");
        let over = std::sync::atomic::AtomicBool::new(false);
        let stale = std::thread::scope(|s| {
            for _ in 0..3 {
                s.spawn(|| {
                    while !over.load(Ordering::Relaxed) {
                        a.ctrl.store_main_unit();
                    }
                });
            }
            // Once this store is over, no other may put an older memory in its place.
            let stale = (0..1500u32).find(|round| {
                let value = (round % 200) as u8 + 1; // neither $00 nor $FF, the unused ones
                a.fill(0..256, value);
                a.ctrl.store_main_unit();
                (0..3).any(|_| std::fs::read(&path).unwrap() != [value; 256])
            });
            over.store(true, Ordering::Relaxed);
            stale
        });
        assert_eq!(stale, None, "an older memory was written last");
    }

    /// A record that is damaged during the game: every try that fails says so, until a store
    /// has worked again. How often the player hears of it is the host's to decide.
    #[test]
    fn a_failing_store_says_so_each_time() {
        let dir = Dir::new("datach-said");
        let a = Playing::new(&dir, 1).open();
        let path = dir.0.join("datach-main-unit.sav");
        for _ in 0..2 {
            std::fs::write(&path, [7; 100]).unwrap();
            a.fill(0..256, 0x11);
            for _ in 0..2 {
                let why = a.ctrl.store_main_unit();
                assert!(why.is_some_and(|why| why.contains("not saved")));
            }
            assert_eq!(std::fs::read(&path).unwrap(), [7; 100]);
            std::fs::remove_file(&path).unwrap();
            assert_eq!(a.ctrl.store_main_unit(), None);
            assert_eq!(std::fs::read(&path).unwrap(), [0x11; 256]);
            a.fill(0..256, 0x22);
            assert_eq!(a.ctrl.store_main_unit(), None);
        }
    }

    /// The controller gets another cartridge while the store of the one before is under way:
    /// that store says nothing about the new one's session.
    #[test]
    fn a_store_belongs_to_its_session() {
        let dir = Dir::new("datach-session");
        let a = Playing::new(&dir, 1).open();
        a.fill(0..256, 0x11);
        let next = dir.0.join("2.sav").to_str().unwrap().to_string();
        std::thread::scope(|s| {
            let (ctrl, next) = (&a.ctrl, &next);
            a.ctrl.store_main_unit_by(|path, bytes| {
                shared_save::write(path, bytes)?;
                // On a thread of its own, as a host does; it may have to wait for this one.
                let (done, waits) = std::sync::mpsc::channel();
                s.spawn(move || {
                    ctrl.load_rom(datach(2), 48_000).unwrap();
                    ctrl.open_main_unit(next.clone());
                    let _ = done.send(());
                });
                let _ = waits.recv_timeout(std::time::Duration::from_millis(300));
                std::fs::write(path, [0x22; 256]) // and what is on file is another's now
            });
        });
        // The new session knows the file as it read it, so this change is one.
        let read = a.main();
        a.fill(0..256, if read[0] == 0x11 { 0x22 } else { 0x11 });
        a.ctrl.store_main_unit();
        let path = dir.0.join("datach-main-unit.sav");
        assert_eq!(std::fs::read(path).unwrap(), a.main());
    }

    /// While a movie has the console, the memory is what it was before, and a new cartridge
    /// in the same controller has no part in it.
    #[test]
    fn the_datach_memory_is_the_players() {
        let dir = Dir::new("datach-held");
        let mut a = Playing::new(&dir, 1).open();
        a.fill(0..256, 0x11);
        NesController::hold_saves(&mut a.ctrl.lock());
        a.fill(0..256, 0x99);
        a.flush();
        let path = dir.0.join("datach-main-unit.sav");
        assert_eq!(std::fs::read(&path).unwrap(), [0x11; 256]);
        a.ctrl.load_rom(datach(2), 48_000).unwrap();
        a.fill(0..256, 0x99);
        assert_eq!(a.ctrl.store_main_unit(), None);
        assert_eq!(std::fs::read(&path).unwrap(), [0x11; 256]);
        assert_eq!(a.ctrl.battery_ram()[..256], [0xFF; 256]);
    }
}
