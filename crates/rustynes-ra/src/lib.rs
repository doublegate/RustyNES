//! `rustynes-ra` — the `RetroAchievements` session state (v1.8.6, native-only).
//!
//! [`RaSession`] bundles the safe [`rustynes_cheevos::RaClient`] together with all
//! the host-side state the achievement integration needs:
//!
//! - the **login state machine** (logged-out / logging-in / logged-in / error)
//!   plus the login-dialog text buffers (username + password + token);
//! - **hardcore**, as two facts: what the player wants, and whether it is in
//!   force (see below);
//! - the **unlock-toast queue** (transient HUD notifications) and the active
//!   **leaderboard trackers** + rich-presence string the HUD renders;
//! - the cached **achievement list** + **game summary** (refreshed when the
//!   game loads / an achievement unlocks);
//! - the **per-game progress** persistence bookkeeping (the loaded game's ROM
//!   bytes hash → `<data_dir>/ra-progress/<sha>.rap`).
//!
//! # When hardcore is in force (v3.8.2)
//!
//! Hardcore protects unlocks, so it is for a player who can earn one. Wanting it
//! ([`RaSession::hardcore_wanted`], the default) is not enough; the hosts' gates
//! ask [`RaSession::hardcore_blocks`]:
//!
//! | login | in force |
//! | --- | --- |
//! | none | no |
//! | under way, from a saved token | yes: it was there before the game |
//! | under way, typed | no |
//! | done | yes, once the host has reset the game |
//! | done, the server out of reach | yes: the login stands and unlocks are queued |
//! | done, and under way again for the same account | yes, until the answer |
//! | done, and under way for another account | no: that is a log out and a log in |
//! | refused, expired or unanswered | no |
//! | ended by the player | no |
//!
//! `hardcore_blocks` is rcheevos' own flag, which it reads for every unlock it
//! reports. While the gates are open an unlock is therefore a casual one,
//! whatever a host does. The way in is two steps, because only the host can reset
//! the console: [`RaSession::hardcore_due`] says that it should, and
//! [`RaSession::start_hardcore`] that it is about to. A host that cannot reset
//! yet (a recording, a netplay session) leaves the game casual.
//!
//! Until v3.8.2 the wish alone was the rule, so a player with no account could
//! not load a state.
//!
//! This crate was extracted from the desktop frontend in v1.8.6 so the mobile
//! bridge (`rustynes-mobile`) can drive the same session over `UniFFI`. It is
//! native-only: `rustynes-cheevos` compiles to an empty crate on `wasm32`, so a
//! wasm workspace build still succeeds (the desktop wasm host uses the separate
//! browser RA scaffolding instead).
//!
//! # Threading / borrow model
//!
//! [`rustynes_cheevos::RaClient`] is `Send` (v1.8.6) but `!Sync`: all of its
//! calls (and the C callback bridging) must run on a single driving thread at a
//! time — the same thread that owns the [`RaSession`]. On desktop that is the
//! emulator/main thread; on mobile the bridge's `Mutex` serializes access. The
//! per-frame hook borrows the session and the emulator as *disjoint* host
//! fields, so the `do_frame(&mut |a| nes.cpu_bus_peek(a))` read-closure can call
//! into the emulator while the client is mutably borrowed.

// `rustynes-cheevos` compiles to an empty crate on wasm32 (no C toolchain), so
// this crate's body — which names `RaClient` etc. — is likewise native-only. A
// wasm workspace build sees an empty crate; the desktop wasm host uses the
// separate browser RA scaffolding instead, and never depends on this crate.
#![cfg(not(target_arch = "wasm32"))]

// v3.4.0 (`T-RA-HARDCORE`) — the one table of what hardcore forbids, shared
// with the desktop frontend by path (see the module docs). A plain comment, not
// `///`: rustdoc joins an outer doc comment to the file's own `//!` docs and
// resolves the joined text's intra-doc links in THIS scope, where the module's
// `Feature` is not visible, so `RUSTDOCFLAGS="-D warnings" cargo doc` failed.
pub mod hardcore;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use rustynes_cheevos::{
    RaAchievement, RaClient, RaEvent, RaGameSummary, RaLeaderboard, RaScoreboardEntry, RaUser,
};

// Re-export the `rustynes_cheevos` types the hosts read off `RaSession` so a
// downstream consumer depends on `rustynes_ra::…` alone (the frontend + the
// mobile bridge never name `rustynes_cheevos` directly).
pub use rustynes_cheevos::{
    RaAchievement as Achievement, RaClient as Client, RaEvent as Event,
    RaGameSummary as GameSummary, RaLeaderboard as Leaderboard,
    RaScoreboardEntry as ScoreboardEntry, RaUser as User,
};

/// Where the completion of a login or of a game's load leaves its result for the
/// next poll.
type Answer = Arc<Mutex<Option<Result<(), String>>>>;

/// A cell for the next answer, and the completion that fills it. Each request has
/// its own, so a late answer is not taken for the next one's.
fn answer() -> (Answer, impl FnOnce(Result<(), String>)) {
    let cell = Answer::default();
    let filled = Arc::clone(&cell);
    (cell, move |result| {
        *filled.lock().unwrap_or_else(PoisonError::into_inner) = Some(result);
    })
}

/// Compile-time proof that [`RaSession`] is `Send` (the whole reason the
/// session was extracted into this crate): the mobile bridge moves it into a
/// `Mutex<Inner>` behind a `UniFFI` object, which requires `Send`.
const _: fn() = || {
    const fn assert_send<T: Send>() {}
    assert_send::<RaSession>();
};

/// The persisted `RetroAchievements` settings the session reads at construction +
/// auto-login time.
///
/// This is a plain, host-agnostic struct (extracted in v1.8.6 to sever the
/// frontend `config` coupling): the desktop frontend maps its
/// `RetroAchievementsConfig` onto it, and the mobile bridge builds it directly.
/// Note it intentionally carries no `host` field — the session never overrides
/// the rcheevos default host through this type.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RaConfig {
    /// Master enable. When `true` and a saved [`Self::token`] is present, the
    /// host can auto-login at startup.
    pub enabled: bool,
    /// The `RetroAchievements` username.
    pub username: String,
    /// The login **token** returned by a successful login (NOT the password).
    pub token: String,
    /// The player wants hardcore mode (no save-state load / rewind / cheats /
    /// RAM-watch). It needs a login to take effect.
    pub hardcore: bool,
}

/// How long a transient unlock / event toast stays on the HUD.
const TOAST_TTL: Duration = Duration::from_secs(5);

/// How long a login may go without an answer. Longer than the request's own 30 s
/// timeout, which answers it in every ordinary case; this is for the request that
/// is lost, or that waits behind others.
const LOGIN_LIMIT: Duration = Duration::from_secs(35);

/// Maximum number of toasts shown at once (oldest dropped beyond this).
const MAX_TOASTS: usize = 6;

/// How long a leaderboard-scoreboard popup stays on the HUD after a submission.
const SCOREBOARD_TTL: Duration = Duration::from_secs(8);

/// Maximum number of scoreboard popups shown at once (oldest dropped beyond this).
const MAX_SCOREBOARDS: usize = 2;

/// How long the achievement progress indicator lingers after its last update
/// if rcheevos never sends an explicit hide.
const PROGRESS_TTL: Duration = Duration::from_secs(2);

/// One active challenge indicator (a "you are attempting a challenge"
/// achievement badge shown while its trigger is primed).
#[derive(Clone, Debug, Default)]
pub struct ChallengeIndicators {
    /// achievement id → badge name (the small 8-char RA badge token).
    pub active: HashMap<u32, String>,
}

/// The currently-shown achievement progress indicator (the transient
/// "12/50" style overlay rcheevos asks the HUD to show/update/hide).
#[derive(Clone, Debug, Default)]
pub struct ProgressIndicator {
    /// `true` while the indicator should be drawn.
    pub visible: bool,
    /// The measured-progress string (e.g. "12 / 50").
    pub measured: String,
    /// When the indicator was last shown/updated; it auto-hides after a beat
    /// even if rcheevos does not send an explicit hide.
    pub updated: Option<Instant>,
}

/// A leaderboard-scoreboard popup (shown for a few seconds after the player
/// submits an entry): the player's new rank "#N of M" plus the top entries.
#[derive(Clone, Debug)]
pub struct ScoreboardPopup {
    /// The leaderboard id this scoreboard is for.
    pub leaderboard_id: u32,
    /// The score the player just submitted (formatted).
    pub submitted_score: String,
    /// The player's best submitted score (formatted).
    pub best_score: String,
    /// The player's new 1-based rank in the leaderboard.
    pub new_rank: u32,
    /// The total number of entries in the leaderboard.
    pub num_entries: u32,
    /// The top entries the server returned.
    pub top_entries: Vec<RaScoreboardEntry>,
    /// When the popup was created; it expires after `SCOREBOARD_TTL`.
    pub created: Instant,
}

/// The coarse login state of an [`RaSession`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum LoginState {
    /// Not logged in (the login dialog accepts a username + password/token).
    #[default]
    LoggedOut,
    /// A login request is in flight (waiting on `poll_http_completions`).
    LoggingIn,
    /// Logged in successfully.
    LoggedIn,
    /// The last login attempt failed with this message.
    Error(String),
}

/// One transient HUD toast (achievement unlock, game-completed, server error).
#[derive(Clone, Debug)]
pub struct Toast {
    /// The toast headline (e.g. the achievement title).
    pub title: String,
    /// Optional secondary line (points, error detail).
    pub detail: String,
    /// Wall-clock instant the toast was created; it expires after `TOAST_TTL`.
    pub created: Instant,
    /// `true` for an error/warning toast (rendered in a warmer color).
    pub is_error: bool,
    /// For an achievement-unlock toast, the RA media-server URL of the unlocked
    /// badge PNG (empty for non-achievement toasts). The HUD draws the badge
    /// image next to the toast text when this is set.
    pub badge_url: String,
}

/// An active leaderboard tracker shown on the HUD (keyed by leaderboard id).
#[derive(Clone, Debug, Default)]
pub struct Trackers {
    /// id → current display string (e.g. a running timer / score).
    pub active: HashMap<u32, String>,
}

/// The `RetroAchievements` session, held by a host as `Option<RaSession>`.
#[allow(clippy::struct_excessive_bools)] // independent facts, each read by itself
pub struct RaSession {
    /// The safe rcheevos client.
    client: RaClient,
    /// Mirror of `client.get_hardcore_enabled()` so the UI + the gating
    /// predicate can read it cheaply: hardcore is in force.
    hardcore: bool,
    /// The player wants hardcore (see the crate docs).
    hardcore_wanted: bool,
    /// Hardcore has ended since the host last asked
    /// ([`Self::take_hardcore_lifted`]).
    hardcore_lifted: bool,
    /// Login state machine.
    pub login: LoginState,
    /// The login under way uses a saved token.
    saved_login: bool,
    /// The result of the login under way, once there is one.
    login_answer: Answer,
    /// The result of the last game load asked for, once there is one.
    load_answer: Answer,
    /// When the login under way began ([`LOGIN_LIMIT`]).
    login_began: Option<Instant>,
    /// Login-dialog username buffer.
    pub username_input: String,
    /// Login-dialog password buffer (never persisted; only the returned token
    /// is written to config).
    pub password_input: String,
    /// Transient HUD toasts (expire after `TOAST_TTL`).
    pub toasts: Vec<Toast>,
    /// Active leaderboard trackers (HUD).
    pub trackers: Trackers,
    /// Active challenge indicators (HUD) — achievements currently being
    /// attempted, drawn as small primed badges.
    pub challenges: ChallengeIndicators,
    /// The transient achievement progress indicator (HUD).
    pub progress: ProgressIndicator,
    /// Active leaderboard-scoreboard popups (HUD), shown after a submission.
    pub scoreboards: Vec<ScoreboardPopup>,
    /// The current rich-presence string (HUD), refreshed each frame.
    pub rich_presence: String,
    /// Cached achievement list (refreshed on load / unlock; the panel renders
    /// from this rather than rebuilding the list every UI frame).
    pub achievements: Vec<RaAchievement>,
    /// Cached leaderboard list.
    pub leaderboards: Vec<RaLeaderboard>,
    /// Cached game summary (points / unlock counts).
    pub summary: RaGameSummary,
    /// `true` once a game has been (successfully) loaded into the client.
    pub game_loaded: bool,
    /// The load asked for has been answered, with no achievements in it.
    no_achievements: bool,
    /// SHA-256 of the loaded game's ROM bytes — the progress-sidecar key.
    game_sha256: Option<[u8; 32]>,
    /// Sidecar progress bytes loaded at `begin_load_game` time, pending until
    /// the async game-load completes (then applied in `reconcile_game_loaded`).
    pending_progress: Option<Vec<u8>>,
    /// Set `true` for one poll when a login just succeeded, so the host can
    /// (re-)identify the currently-loaded ROM (a ROM opened *before* logging in
    /// could not be identified yet — `rc_client` must be logged in first).
    /// Consumed via [`Self::take_just_logged_in`].
    just_logged_in: bool,
}

impl RaSession {
    /// Construct a session from the persisted config. Remembers whether hardcore
    /// is wanted and applies the unofficial-off default; does NOT begin a login (the
    /// caller drives [`Self::auto_login`] once, to keep `new` side-effect-free
    /// w.r.t. the network).
    #[must_use]
    pub fn new(config: &RaConfig) -> Self {
        if cfg!(test) {
            return Self::without_network(config);
        }
        Self::with_client(config, RaClient::new())
    }

    /// A session that can reach no server at all, which is what a test gets where
    /// the program would talk to the real one.
    #[doc(hidden)]
    #[must_use]
    pub fn without_network(config: &RaConfig) -> Self {
        Self::with_fetch(config, Box::new(|_| Err("no network in tests".into())))
    }

    /// A session whose server calls go to `fetch` instead of the network, for
    /// the tests of this crate and of its hosts. No shipped path calls it.
    #[doc(hidden)]
    #[must_use]
    pub fn with_fetch(config: &RaConfig, fetch: rustynes_cheevos::Fetch) -> Self {
        Self::with_client(config, RaClient::with_fetch(fetch))
    }

    fn with_client(config: &RaConfig, mut client: RaClient) -> Self {
        client.set_hardcore_enabled(false); // rcheevos starts with it on
        client.set_unofficial_enabled(false);
        Self {
            client,
            hardcore: false,
            hardcore_wanted: config.hardcore,
            hardcore_lifted: false,
            login: LoginState::LoggedOut,
            saved_login: false,
            login_answer: Answer::default(),
            load_answer: Answer::default(),
            login_began: None,
            username_input: config.username.clone(),
            password_input: String::new(),
            toasts: Vec::new(),
            trackers: Trackers::default(),
            challenges: ChallengeIndicators::default(),
            progress: ProgressIndicator::default(),
            scoreboards: Vec::new(),
            rich_presence: String::new(),
            achievements: Vec::new(),
            leaderboards: Vec::new(),
            summary: RaGameSummary::default(),
            game_loaded: false,
            no_achievements: false,
            game_sha256: None,
            pending_progress: None,
            just_logged_in: false,
        }
    }

    /// Whether the player wants hardcore. For the settings control only: what is
    /// refused is [`Self::hardcore_blocks`].
    #[must_use]
    pub const fn hardcore_wanted(&self) -> bool {
        self.hardcore_wanted
    }

    /// Whether hardcore should be in force and is not: the host resets the game
    /// and calls [`Self::start_hardcore`] as soon as it can.
    #[must_use]
    pub const fn hardcore_due(&self) -> bool {
        self.hardcore_wanted
            && !self.hardcore
            && match self.login {
                LoginState::LoggedIn => true,
                LoginState::LoggingIn => self.saved_login,
                LoginState::LoggedOut | LoginState::Error(_) => false,
            }
    }

    /// The predicate the host's gating sites consult: while hardcore is in
    /// force, the "soft" affordances (save-state load, rewind, cheats,
    /// frame-advance, RAM-watch / memory editing) are refused. The crate docs
    /// have the table.
    ///
    /// Save-state SAVE and Reset/PowerCycle are NOT gated by this (they stay
    /// allowed); only the loosely-cheating affordances are.
    #[must_use]
    pub const fn hardcore_blocks(&self) -> bool {
        self.hardcore
    }

    /// Hardcore pause-gating (rcheevos throttles how often the player may pause
    /// in hardcore to prevent pause-abuse). Returns `(allowed, frames_remaining)`:
    /// `allowed` is `false` when a pause must be deferred, with the number of
    /// frames still required. In softcore (or with no game loaded) it is always
    /// `(true, 0)`.
    ///
    /// Only call this when the user is actually trying to pause — the underlying
    /// rcheevos call is stateful (each call advances the throttle window).
    #[must_use]
    pub fn can_pause(&mut self) -> (bool, u32) {
        if !self.hardcore || !self.game_loaded {
            return (true, 0);
        }
        self.client.can_pause()
    }

    /// Remember whether the player wants hardcore. `false` ends it at once,
    /// which RA allows mid-session. `true` starts nothing: the host then asks
    /// [`Self::hardcore_due`].
    pub fn set_hardcore_wanted(&mut self, wanted: bool) {
        self.hardcore_wanted = wanted;
        if !wanted {
            self.lift_hardcore();
        }
    }

    /// Put hardcore in force if it is due. Nothing else does.
    ///
    /// Returns `true` when it did. RA requires that switching to hardcore
    /// mid-session "must result in a full reset of the game" (compliance
    /// requirements, section B; section G makes it an automatic rejection), so
    /// on `true` a host with a game running must power-cycle the console, then
    /// call [`Self::reset`]. Until that call rcheevos evaluates nothing.
    ///
    /// Also drops a saved-progress blob still waiting for its game to load (see
    /// [`Self::begin_load_game`]).
    #[must_use]
    pub fn start_hardcore(&mut self) -> bool {
        if !self.hardcore_due() {
            return false;
        }
        self.client.set_hardcore_enabled(true);
        self.hardcore = self.client.get_hardcore_enabled();
        self.pending_progress = None;
        // With a game loaded rcheevos raises `Reset` here. The caller is about to
        // do it; left in the queue, the event would reset the game again.
        let _ = self.drain_events();
        self.hardcore
    }

    fn lift_hardcore(&mut self) {
        self.hardcore_lifted |= self.hardcore;
        self.client.set_hardcore_enabled(false);
        self.hardcore = self.client.get_hardcore_enabled();
    }

    /// Whether hardcore has ended since the last call, so that the host can give
    /// back what it had taken away (the Game Genie codes).
    #[must_use]
    pub const fn take_hardcore_lifted(&mut self) -> bool {
        core::mem::replace(&mut self.hardcore_lifted, false)
    }

    /// Show the player a line where the unlocks are shown.
    pub fn notify(&mut self, detail: &str) {
        self.push_toast("RetroAchievements", detail, false);
    }

    /// Begin a username + password login (the dialog "Login" button). On
    /// success the returned token is surfaced via `Self::user_token` for the
    /// caller to persist. Ignored while a login is under way, which rcheevos
    /// refuses.
    pub fn begin_login_password(&mut self, username: &str, password: &str) {
        if let Some(done) = self.expect_login(username, false) {
            self.client.begin_login_password(username, password, done);
        }
    }

    /// Begin a token login (used by [`Self::auto_login`]). Ignored while a login
    /// is under way. The token is a saved one, so hardcore may now be due.
    pub fn begin_login_token(&mut self, username: &str, token: &str) {
        if let Some(done) = self.expect_login(username, true) {
            self.client.begin_login_token(username, token, done);
        }
    }

    /// Enter `LoggingIn` and return the completion that records the answer for
    /// [`Self::reconcile_login`]; `None` while a login is under way.
    ///
    /// Another account than the one logged in is a log out first: hardcore ends
    /// and the game's achievements, which are the first account's, are unloaded.
    /// The new one's hardcore then takes a reset of its own.
    fn expect_login(
        &mut self,
        username: &str,
        saved: bool,
    ) -> Option<impl FnOnce(Result<(), String>) + use<>> {
        if self.login == LoginState::LoggingIn {
            return None;
        }
        let other = |u: RaUser| !u.username.eq_ignore_ascii_case(username);
        if self.client.user_info().is_some_and(other) {
            self.logout();
        }
        self.login = LoginState::LoggingIn;
        self.login_began = Some(Instant::now());
        self.saved_login = saved;
        let (cell, done) = answer();
        self.login_answer = cell;
        Some(done)
    }

    /// Auto-login from config at startup if enabled and a token is saved.
    /// Returns `true` if a login was started.
    pub fn auto_login(&mut self, config: &RaConfig) -> bool {
        if config.enabled && !config.username.is_empty() && !config.token.is_empty() {
            self.begin_login_token(&config.username, &config.token);
            true
        } else {
            false
        }
    }

    /// Log out and clear the cached per-game state. Ends hardcore; that it is
    /// wanted is kept.
    pub fn logout(&mut self) {
        self.end_login(LoginState::LoggedOut);
    }

    /// Leave nobody logged in, in `state`, with no game and no hardcore.
    fn end_login(&mut self, state: LoginState) {
        self.client.logout();
        self.lift_hardcore();
        self.login = state;
        self.login_answer = Answer::default();
        self.login_began = None;
        self.saved_login = false;
        self.password_input.clear();
        self.clear_game_caches();
        self.game_loaded = false;
        self.game_sha256 = None;
    }

    /// The logged-in user info, if any.
    #[must_use]
    pub fn user_info(&self) -> Option<RaUser> {
        self.client.user_info()
    }

    /// Consume the "a login just succeeded" edge (true for exactly one poll
    /// after login completes). The host uses it to (re-)identify a ROM that was
    /// loaded before the user logged in.
    pub fn take_just_logged_in(&mut self) -> bool {
        core::mem::take(&mut self.just_logged_in)
    }

    /// The persisted login token from the current user (write this to config
    /// after a successful login). `None` if not logged in.
    #[must_use]
    pub fn user_token(&self) -> Option<String> {
        self.client.user_info().map(|u| u.token)
    }

    /// Begin loading a game from its ROM bytes. `sha256` keys the progress
    /// sidecar so a later [`Self::serialize_progress`] / load can find it.
    /// `sidecar` (if any) is the previously-saved progress blob, applied once
    /// the async game-load completes (see `reconcile_game_loaded`).
    ///
    /// v3.4.0 — in hardcore the sidecar is NOT applied. It restores hit counts
    /// an earlier session accumulated onto a console that has just been
    /// powered on, which is the "resume" RA's compliance requirements say
    /// "must drop to Casual mode" (section B); its file is also ordinary,
    /// editable data. Hardcore therefore starts every game's achievement
    /// state from zero; casual keeps the convenience.
    pub fn begin_load_game(&mut self, rom: &[u8], sha256: [u8; 32], sidecar: Option<Vec<u8>>) {
        self.game_sha256 = Some(sha256);
        self.game_loaded = false;
        self.pending_progress =
            if hardcore::refuses(hardcore::Feature::ProgressRestore, self.hardcore) {
                None
            } else {
                sidecar
            };
        self.clear_game_caches();
        let (cell, done) = answer();
        self.load_answer = cell;
        self.no_achievements = false;
        self.client.begin_load_game(rom, done);
    }

    /// Whether the client has no game and none is on its way: none was asked for, it
    /// was refused (nobody was logged in), or a login that ended has unloaded it.
    #[must_use]
    pub fn needs_game(&self) -> bool {
        self.game_sha256.is_none() || matches!(self.load_result(), Some(Err(_)))
    }

    fn load_result(&self) -> Option<Result<(), String>> {
        self.load_answer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// [`Self::begin_load_game`] for a game this session was given before and
    /// [needs](Self::needs_game) again. Saved progress it has not used yet stays.
    pub fn load_game_again(&mut self, rom: &[u8], sha256: [u8; 32]) {
        let sidecar = self.pending_progress.take();
        self.begin_load_game(rom, sha256, sidecar);
    }

    /// Whether a login or a game's load is under way, so that a host which runs no
    /// frames (it is paused) has to go on polling with [`Self::idle`].
    #[must_use]
    pub fn waits_for_server(&self) -> bool {
        let game = !self.game_loaded && !self.no_achievements && !self.needs_game();
        self.login == LoginState::LoggingIn || game
    }

    /// Unload the current game (on ROM close).
    pub fn unload_game(&mut self) {
        self.client.unload_game();
        self.game_loaded = false;
        self.game_sha256 = None;
        self.pending_progress = None;
        self.clear_game_caches();
    }

    /// The loaded game's ROM-bytes SHA-256 (the progress-sidecar key).
    #[must_use]
    pub const fn game_sha256(&self) -> Option<[u8; 32]> {
        self.game_sha256
    }

    /// Serialize the runtime achievement progress (for the sidecar file).
    #[must_use]
    pub fn serialize_progress(&mut self) -> Vec<u8> {
        self.client.serialize_progress()
    }

    /// Deserialize previously-saved progress, reading current memory through
    /// `read`.
    pub fn deserialize_progress(&mut self, data: &[u8], read: &mut dyn FnMut(u16) -> u8) {
        if let Err(e) = self.client.deserialize_progress(data, read) {
            self.push_toast("RA progress load failed", &e, true);
        }
    }

    /// Drive one emulated frame of achievement logic (memory read via `read`),
    /// then drain + apply the resulting events. Returns `true` if a `Reset`
    /// event fired (the caller should `nes.reset()`).
    #[must_use]
    pub fn do_frame(&mut self, read: &mut dyn FnMut(u16) -> u8) -> bool {
        self.client.poll_http_completions();
        self.reconcile_login();
        self.reconcile_game_loaded(read);
        self.client.do_frame(read);
        self.drain_events()
    }

    /// Drive the periodic (paused / menu) queue, then drain events. Returns
    /// `true` on a `Reset` request.
    #[must_use]
    pub fn idle(&mut self, read: &mut dyn FnMut(u16) -> u8) -> bool {
        self.client.poll_http_completions();
        self.reconcile_login();
        self.reconcile_game_loaded(read);
        self.client.idle(read);
        self.drain_events()
    }

    /// Reset achievement/leaderboard state (after the emulator resets).
    pub fn reset(&mut self, read: &mut dyn FnMut(u16) -> u8) {
        self.client.reset(read);
    }

    /// Refresh the rich-presence string + cached lists/summary from the client
    /// (cheap; call once per frame for the HUD/panel).
    pub fn refresh_views(&mut self) {
        self.rich_presence = self.client.rich_presence();
    }

    /// Rebuild the cached achievement + leaderboard lists + summary. Called on
    /// game load (after the async completion) and after an unlock so the panel
    /// reflects the new lock state without rebuilding every UI frame.
    pub fn refresh_lists(&mut self) {
        self.achievements = self.client.achievement_list();
        self.leaderboards = self.client.leaderboard_list();
        self.summary = self.client.user_game_summary();
    }

    /// Expire transient HUD elements: toasts older than `TOAST_TTL`, scoreboard
    /// popups older than `SCOREBOARD_TTL`, and the progress indicator once it
    /// has gone stale past `PROGRESS_TTL` (call once per frame).
    pub fn expire_toasts(&mut self) {
        let now = Instant::now();
        self.toasts
            .retain(|t| now.duration_since(t.created) < TOAST_TTL);
        self.scoreboards
            .retain(|s| now.duration_since(s.created) < SCOREBOARD_TTL);
        if self.progress.visible
            && let Some(updated) = self.progress.updated
            && now.duration_since(updated) >= PROGRESS_TTL
        {
            self.progress.visible = false;
        }
    }

    // --- internal ---------------------------------------------------------

    /// Act on the answer to the login under way, once `poll_http_completions`
    /// has delivered it. The user is read back from the client.
    ///
    /// Until v3.8.2 a failure was expected as a server-error event. rcheevos
    /// raises none for a login, so a refused one stayed "Logging in" for good.
    fn reconcile_login(&mut self) {
        if self.login != LoginState::LoggingIn {
            return;
        }
        let answer = self
            .login_answer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        match (answer, self.client.user_info()) {
            (None, _) => {
                if self
                    .login_began
                    .is_some_and(|began| began.elapsed() >= LOGIN_LIMIT)
                {
                    self.fail_login("the server did not answer");
                }
            }
            (Some(Ok(())), Some(u)) => {
                self.login = LoginState::LoggedIn;
                self.login_began = None;
                self.saved_login = false;
                self.just_logged_in = true;
                self.password_input.clear();
                self.notify(&format!("Logged in as {}", u.display_name));
            }
            (Some(Ok(())), None) => self.fail_login("the server named no user"),
            (Some(Err(why)), _) => self.fail_login(&why),
        }
    }

    fn fail_login(&mut self, why: &str) {
        let was_hardcore = self.hardcore;
        self.end_login(LoginState::Error(why.to_owned()));
        self.push_toast("RetroAchievements login failed", why, true);
        if was_hardcore {
            self.notify("Hardcore mode is off: you are not logged in");
        }
    }

    /// Once the async game-load completes, mark the game loaded, refresh the
    /// cached lists, and apply the pending progress sidecar (if any). Detected
    /// by the client's game summary reporting achievements (a game with zero
    /// achievements is never interesting for RA so stays "unloaded" here).
    fn reconcile_game_loaded(&mut self, read: &mut dyn FnMut(u16) -> u8) {
        if self.game_loaded || self.game_sha256.is_none() {
            return;
        }
        let summary = self.client.user_game_summary();
        if summary.num_core_achievements == 0 && summary.num_unofficial_achievements == 0 {
            // Not loaded yet, or, if the load has been answered, nothing to track.
            self.no_achievements = self.load_result().is_some();
            return;
        }
        self.game_loaded = true;
        self.refresh_lists();
        // v3.4.0 — RA: "Hardcore state must be visibly indicated in the UI
        // during play. This is normally done when the player starts a game"
        // (compliance requirements, section E). Both hosts show these toasts;
        // the desktop status bar also keeps a persistent HARDCORE marker.
        let mode = if self.hardcore {
            "Hardcore mode"
        } else {
            "Casual mode"
        };
        self.push_toast("RetroAchievements", mode, false);
        if let Some(blob) = self.pending_progress.take()
            && !blob.is_empty()
        {
            if let Err(e) = self.client.deserialize_progress(&blob, read) {
                self.push_toast("RA progress load failed", &e, true);
            } else {
                // Re-snapshot the lists so the restored unlocks show.
                self.refresh_lists();
            }
        }
    }

    /// Drain rcheevos events into toasts / trackers / indicators / list-refresh.
    /// Returns `true` if a `Reset` event fired.
    #[allow(clippy::too_many_lines)] // a flat dispatch over every rcheevos event
    fn drain_events(&mut self) -> bool {
        let mut reset_requested = false;
        let mut refresh = false;
        for ev in self.client.take_events() {
            match ev {
                RaEvent::AchievementTriggered {
                    title,
                    points,
                    badge_url,
                    ..
                } => {
                    self.push_toast_with_badge(
                        "Achievement Unlocked",
                        &format!("{title} ({points})"),
                        false,
                        badge_url,
                    );
                    refresh = true;
                }
                RaEvent::LeaderboardStarted { title, .. } => {
                    self.push_toast("Leaderboard started", &title, false);
                }
                RaEvent::LeaderboardSubmitted { title, .. } => {
                    self.push_toast("Leaderboard submitted", &title, false);
                }
                RaEvent::LeaderboardFailed { title, .. } => {
                    self.push_toast("Leaderboard failed", &title, true);
                }
                RaEvent::LeaderboardTracker { id, show, display } => match show {
                    Some(false) => {
                        self.trackers.active.remove(&id);
                    }
                    _ => {
                        self.trackers.active.insert(id, display);
                    }
                },
                RaEvent::LeaderboardScoreboard {
                    leaderboard_id,
                    submitted_score,
                    best_score,
                    new_rank,
                    num_entries,
                    top_entries,
                } => {
                    self.push_scoreboard(ScoreboardPopup {
                        leaderboard_id,
                        submitted_score,
                        best_score,
                        new_rank,
                        num_entries,
                        top_entries,
                        created: Instant::now(),
                    });
                }
                RaEvent::ChallengeIndicator {
                    id,
                    show,
                    badge_name,
                } => {
                    if show {
                        self.challenges.active.insert(id, badge_name);
                    } else {
                        self.challenges.active.remove(&id);
                    }
                }
                RaEvent::ProgressIndicator {
                    show,
                    measured_progress,
                } => {
                    if show == Some(false) {
                        self.progress.visible = false;
                    } else {
                        self.progress.visible = true;
                        self.progress.measured = measured_progress;
                        self.progress.updated = Some(Instant::now());
                    }
                }
                RaEvent::GameCompleted => {
                    self.push_toast("Game Completed!", "All achievements unlocked", false);
                    refresh = true;
                }
                RaEvent::SubsetCompleted => {
                    self.push_toast("Subset Completed!", "", false);
                    refresh = true;
                }
                RaEvent::Reset => {
                    reset_requested = true;
                }
                RaEvent::Disconnected => {
                    self.push_toast("RetroAchievements", "Server disconnected", true);
                }
                RaEvent::Reconnected => {
                    self.push_toast("RetroAchievements", "Server reconnected", false);
                }
                RaEvent::ServerError { msg, .. } => {
                    self.push_toast("RA server error", &msg, true);
                }
                // Other: an event type the wrapper does not model in detail.
                RaEvent::Other { .. } => {}
            }
        }
        if refresh {
            self.refresh_lists();
        }
        reset_requested
    }

    /// Push a transient toast, capping the queue at `MAX_TOASTS`.
    fn push_toast(&mut self, title: &str, detail: &str, is_error: bool) {
        self.push_toast_with_badge(title, detail, is_error, String::new());
    }

    /// Push a transient toast carrying an optional badge URL (used for
    /// achievement-unlock toasts so the HUD can show the badge image).
    fn push_toast_with_badge(
        &mut self,
        title: &str,
        detail: &str,
        is_error: bool,
        badge_url: String,
    ) {
        self.toasts.push(Toast {
            title: title.to_string(),
            detail: detail.to_string(),
            created: Instant::now(),
            is_error,
            badge_url,
        });
        while self.toasts.len() > MAX_TOASTS {
            self.toasts.remove(0);
        }
    }

    /// Push a scoreboard popup, capping the queue at `MAX_SCOREBOARDS`.
    fn push_scoreboard(&mut self, popup: ScoreboardPopup) {
        self.scoreboards.push(popup);
        while self.scoreboards.len() > MAX_SCOREBOARDS {
            self.scoreboards.remove(0);
        }
    }

    fn clear_game_caches(&mut self) {
        self.achievements.clear();
        self.leaderboards.clear();
        self.trackers.active.clear();
        self.challenges.active.clear();
        self.progress = ProgressIndicator::default();
        self.scoreboards.clear();
        self.summary = RaGameSummary::default();
        self.rich_presence.clear();
    }
}

#[cfg(test)]
mod fake_server;

#[cfg(test)]
mod tests {
    use super::fake_server::{FakeServer, Login};
    use super::*;

    /// What the scripted server takes for a password. Made here and not written down: a
    /// scanner takes a written one for a real one.
    fn test_password() -> String {
        format!("for-the-test-{}", std::process::id())
    }

    fn session(server: &FakeServer, hardcore: bool) -> RaSession {
        let server = server.clone();
        RaSession::with_fetch(
            &cfg(true, hardcore, "User", "ApiToken"),
            Box::new(move |r| server.answer(r.url, r.post)),
        )
    }

    /// Run frames, with `ram` at `$0000`, until `done`; panics after 10 s.
    fn frames_until(s: &mut RaSession, ram: u8, mut done: impl FnMut(&RaSession) -> bool) {
        let start = Instant::now();
        loop {
            let _ = s.do_frame(&mut |a| if a == 0 { ram } else { 0 });
            if done(s) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(10), "{:?}", s.login);
            std::thread::yield_now();
        }
    }

    /// Without an account nothing can be unlocked, so nothing is refused, though
    /// hardcore is wanted by default.
    #[test]
    fn hardcore_refuses_nothing_without_a_login() {
        let mut s = session(&FakeServer::default(), true);
        assert!(!s.hardcore_blocks());
        s.begin_load_game(&[0u8; 16], [1u8; 32], None);
        for _ in 0..20 {
            let _ = s.do_frame(&mut |_| 0);
            assert!(!s.hardcore_blocks());
        }
    }

    /// A refused, expired or unanswered login ends. It used to stay "Logging in".
    #[test]
    fn a_login_that_fails_says_so() {
        for offline in [false, true] {
            let server = FakeServer::new(Login::Refuse);
            server.set_offline(offline);
            let mut s = session(&server, true);
            s.begin_login_password("User", &test_password());
            frames_until(&mut s, 0, |s| matches!(s.login, LoginState::Error(_)));
            assert!(!s.hardcore_blocks());
            assert!(s.toasts.iter().any(|t| t.is_error));
        }
    }

    fn cfg(enabled: bool, hardcore: bool, user: &str, token: &str) -> RaConfig {
        RaConfig {
            enabled,
            username: user.to_string(),
            token: token.to_string(),
            hardcore,
        }
    }

    /// Logged in, hardcore wanted or not, and nothing started.
    fn logged_in(server: &FakeServer, hardcore: bool) -> RaSession {
        let mut s = session(server, hardcore);
        s.begin_login_password("User", &test_password());
        frames_until(&mut s, 0, |s| s.login == LoginState::LoggedIn);
        s
    }

    /// `start_hardcore` reports the switch on (the one RA requires a full reset
    /// for) and nothing else, and only for a player who is logged in.
    #[test]
    fn start_hardcore_reports_only_the_switch_on() {
        let mut out = session(&FakeServer::default(), true);
        assert!(!out.hardcore_due() && !out.start_hardcore(), "no login");

        let mut s = logged_in(&FakeServer::default(), false);
        assert!(!s.hardcore_due() && !s.start_hardcore(), "not wanted");
        s.set_hardcore_wanted(true);
        assert!(s.hardcore_due() && !s.hardcore_blocks(), "due, not started");
        assert!(s.start_hardcore() && s.hardcore_blocks());
        assert!(!s.hardcore_due() && !s.start_hardcore(), "already on");
        s.set_hardcore_wanted(false);
        assert!(!s.hardcore_blocks(), "ended at once");
        assert!(s.take_hardcore_lifted() && !s.take_hardcore_lifted());
    }

    /// A saved login counts while it is tried, a typed one when it is accepted.
    #[test]
    fn only_a_saved_login_counts_before_its_answer() {
        let server = FakeServer::new(Login::Hold);
        let mut typed = session(&server, true);
        typed.begin_login_password("User", &test_password());
        assert!(!typed.hardcore_due());
        let mut saved = session(&server, true);
        assert!(saved.auto_login(&cfg(true, true, "User", "ApiToken")));
        assert!(saved.start_hardcore() && saved.hardcore_blocks());

        server.set_login(Login::Accept);
        frames_until(&mut typed, 0, RaSession::hardcore_due);
        assert!(!typed.hardcore_blocks(), "the host has not reset yet");
        frames_until(&mut saved, 0, |s| s.login == LoginState::LoggedIn);
        assert!(saved.hardcore_blocks() && !saved.hardcore_due(), "no reset");
    }

    /// A saved login that is refused, or never answered, lifts hardcore.
    #[test]
    fn a_saved_login_that_fails_lifts_hardcore() {
        for offline in [false, true] {
            let server = FakeServer::new(Login::Refuse);
            server.set_offline(offline);
            let mut s = session(&server, true);
            s.auto_login(&cfg(true, true, "User", "ApiToken"));
            assert!(s.start_hardcore());
            frames_until(&mut s, 0, |s| matches!(s.login, LoginState::Error(_)));
            assert!(!s.hardcore_blocks() && !s.hardcore_due());
            assert!(s.take_hardcore_lifted() && s.hardcore_wanted());
        }
    }

    /// Losing the server is not logging out.
    #[test]
    fn a_lost_connection_keeps_hardcore() {
        let server = FakeServer::default();
        let mut s = logged_in(&server, true);
        s.begin_load_game(&nrom(), [1u8; 32], None);
        assert!(s.start_hardcore());
        s.reset(&mut |_| 0);
        frames_until(&mut s, 0, |s| s.game_loaded);
        frames(&mut s, 0, 10);
        server.set_offline(true);
        frames_until(&mut s, 1, |s| {
            s.toasts.iter().any(|t| t.detail == "Server disconnected")
        });
        assert_eq!(s.login, LoginState::LoggedIn);
        assert!(s.hardcore_blocks());
        server.set_offline(false);
        frames_until(&mut s, 1, |_| !server.awards().is_empty());
        assert_eq!(server.awards(), [true]);
    }

    #[test]
    fn logging_out_ends_hardcore_and_keeps_the_wish() {
        let mut s = logged_in(&FakeServer::default(), true);
        assert!(s.start_hardcore());
        s.logout();
        assert!(!s.hardcore_blocks() && !s.hardcore_due() && s.hardcore_wanted());
        assert!(s.take_hardcore_lifted());
    }

    /// The integrity rule: an unlock is a hardcore one only when hardcore was
    /// started, and rcheevos evaluates nothing between that and the host's reset.
    #[test]
    fn a_casual_game_never_reports_a_hardcore_unlock() {
        // Due, and never started, as when the host has to wait: casual.
        let server = FakeServer::default();
        let mut s = logged_in(&server, true);
        s.begin_load_game(&nrom(), [1u8; 32], None);
        frames_until(&mut s, 0, |s| s.game_loaded);
        assert!(s.hardcore_due());
        frames(&mut s, 0, 10);
        frames_until(&mut s, 1, |_| !server.awards().is_empty());
        assert_eq!(server.awards(), [false]);

        // Started over a running game: nothing until the reset.
        let server = FakeServer::default();
        let mut s = logged_in(&server, true);
        s.begin_load_game(&nrom(), [1u8; 32], None);
        frames_until(&mut s, 0, |s| s.game_loaded);
        frames(&mut s, 0, 10);
        assert!(s.start_hardcore());
        frames(&mut s, 1, 30);
        assert!(server.awards().is_empty(), "before the reset");
        s.reset(&mut |_| 0);
        frames(&mut s, 0, 10);
        frames_until(&mut s, 1, |_| !server.awards().is_empty());
        assert_eq!(server.awards(), [true]);
    }

    /// The host resets when it starts hardcore. The event rcheevos raises for the
    /// same reset must not ask for a second one.
    #[test]
    fn starting_hardcore_asks_for_one_reset() {
        let mut s = logged_in(&FakeServer::default(), true);
        s.begin_load_game(&nrom(), [1u8; 32], None);
        frames_until(&mut s, 0, |s| s.game_loaded);
        assert!(s.start_hardcore());
        s.reset(&mut |_| 0);
        for _ in 0..10 {
            assert!(!s.do_frame(&mut |_| 0));
        }
    }

    /// Another account does not take over the game the first one was playing: it is
    /// a log out and a log in, so the host has to reset the game again. The same
    /// account goes on.
    #[test]
    fn another_account_does_not_inherit_the_game() {
        for (name, same) in [("user", true), ("Other", false)] {
            let mut s = logged_in(&FakeServer::default(), true);
            s.begin_load_game(&nrom(), [1u8; 32], None);
            frames_until(&mut s, 0, |s| s.game_loaded);
            assert!(s.start_hardcore());
            s.reset(&mut |_| 0);
            s.begin_login_password(name, &test_password());
            assert_eq!(s.hardcore_blocks(), same, "{name}: while it is tried");
            frames_until(&mut s, 0, |s| s.login == LoginState::LoggedIn);
            assert!(s.user_info().unwrap().username.eq_ignore_ascii_case(name));
            assert_eq!((s.hardcore_blocks(), s.hardcore_due()), (same, !same));
            assert_eq!(s.game_loaded, same, "{name}: the first one's unlocks");
        }
    }

    /// A login whose answer never comes (a lost request, a completion that is
    /// never called) ends by itself, and another can be made.
    #[test]
    fn a_login_without_an_answer_ends() {
        let server = FakeServer::new(Login::Hold);
        let mut s = session(&server, true);
        s.begin_login_token("User", "ApiToken");
        assert!(s.start_hardcore());
        let _ = s.do_frame(&mut |_| 0);
        assert_eq!(s.login, LoginState::LoggingIn, "in time");
        s.login_began = Instant::now().checked_sub(LOGIN_LIMIT);
        let _ = s.do_frame(&mut |_| 0);
        assert!(matches!(s.login, LoginState::Error(_)));
        assert!(!s.hardcore_blocks());
        server.set_login(Login::Accept);
        s.begin_login_password("User", &test_password());
        frames_until(&mut s, 0, |s| s.login == LoginState::LoggedIn);
    }

    /// The answer to a login that was given up is not the next one's.
    #[test]
    fn a_login_given_up_does_not_answer_for_the_next() {
        let server = FakeServer::new(Login::Hold);
        let mut s = session(&server, true);
        s.begin_login_token("User", "ApiToken");
        let first = Arc::clone(&s.login_answer);
        s.begin_login_token("User", "ApiToken");
        assert!(Arc::ptr_eq(&first, &s.login_answer), "one at a time");
        s.logout();
        *first.lock().unwrap() = Some(Err("late".into()));
        assert_eq!(s.login, LoginState::LoggedOut);
        let _ = s.do_frame(&mut |_| 0);
        assert_eq!(s.login, LoginState::LoggedOut);
        server.set_login(Login::Accept);
    }

    /// A login that was given up, and is answered only after the next one has begun,
    /// neither ends that one nor puts its own user in: rcheevos has one login state
    /// for both.
    #[test]
    fn a_late_answer_leaves_the_next_login_alone() {
        for late in [Login::Refuse, Login::Accept] {
            let (go, wait) = std::sync::mpsc::channel::<()>();
            let (first, second) = (FakeServer::new(late), FakeServer::default());
            let mut slow = Some(wait);
            // One that has not been sent yet would not be sent at all.
            let (sent_tx, sent) = std::sync::mpsc::channel::<()>();
            let mut s = RaSession::with_fetch(
                &cfg(true, false, "", ""),
                Box::new(move |r| {
                    if let Some(wait) = slow.take() {
                        let _ = sent_tx.send(());
                        let _ = wait.recv_timeout(Duration::from_secs(20));
                        return first.answer(r.url, r.post);
                    }
                    second.answer(r.url, r.post)
                }),
            );
            s.begin_login_password("Old", &test_password());
            sent.recv_timeout(Duration::from_secs(20)).unwrap();
            s.login_began = Instant::now().checked_sub(LOGIN_LIMIT);
            let _ = s.do_frame(&mut |_| 0);
            assert!(matches!(s.login, LoginState::Error(_)), "given up");
            s.begin_login_password("New", &test_password());
            go.send(()).unwrap();
            frames_until(&mut s, 0, |s| {
                let user = s.user_info().map(|u| u.username);
                assert_ne!(user.as_deref(), Some("Old"), "{late:?}");
                s.login != LoginState::LoggingIn
            });
            assert_eq!(s.login, LoginState::LoggedIn, "{late:?}");
        }
    }

    /// A game asked for before a login is asked for again after it, if the login
    /// state has lost it since, and only then. Its saved progress is not lost.
    #[test]
    fn a_game_lost_with_a_login_is_loaded_after_the_next() {
        let server = FakeServer::new(Login::Refuse);
        let mut s = session(&server, false);
        s.begin_load_game(&nrom(), [1; 32], None);
        assert!(s.needs_game(), "nobody was logged in");
        s.begin_login_token("User", "expired");
        s.begin_load_game(&nrom(), [1; 32], Some(vec![7]));
        assert!(!s.needs_game(), "it waits for the login");
        frames_until(&mut s, 0, |s| matches!(s.login, LoginState::Error(_)));
        assert!(s.needs_game(), "the login failed");
        server.set_login(Login::Accept);
        s.begin_login_password("User", &test_password());
        frames_until(&mut s, 0, |s| s.login == LoginState::LoggedIn);
        assert!(s.needs_game());
        s.load_game_again(&nrom(), [1; 32]);
        assert!(!s.needs_game());
        assert_eq!(s.pending_progress.as_deref(), Some(&[7u8][..]));
        assert!(s.waits_for_server());
        frames_until(&mut s, 0, |s| s.game_loaded);
        assert!(!s.needs_game() && !s.waits_for_server());
    }

    /// A game without achievements is an answer too: a paused host stops polling.
    #[test]
    fn a_game_without_achievements_is_not_waited_for() {
        let server = FakeServer::default();
        server.drop_achievements();
        let mut s = logged_in(&server, false);
        s.begin_load_game(&nrom(), [1; 32], None);
        assert!(s.waits_for_server());
        frames_until(&mut s, 0, |s| !s.waits_for_server());
        assert!(!s.game_loaded && !s.needs_game());
    }

    fn nrom() -> Vec<u8> {
        let mut rom = vec![0u8; 16 + 0x4000];
        rom[..5].copy_from_slice(b"NES\x1a\x01");
        rom
    }

    fn frames(s: &mut RaSession, ram: u8, n: u32) {
        for _ in 0..n {
            let _ = s.do_frame(&mut |a| if a == 0 { ram } else { 0 });
        }
    }

    /// v3.4.0 — saved achievement progress is not restored in hardcore (a
    /// resumed session must drop to casual), whether hardcore was on when
    /// the game was identified or was switched on before its load finished.
    #[test]
    fn hardcore_never_restores_saved_progress() {
        let blob = Some(vec![1, 2, 3]);
        let mut s = logged_in(&FakeServer::default(), true);
        s.begin_load_game(&[0u8; 16], [1u8; 32], blob.clone());
        assert_eq!(s.pending_progress, blob, "casual keeps it");
        assert!(s.start_hardcore());
        assert_eq!(s.pending_progress, None, "switching on drops it");
        s.begin_load_game(&[0u8; 16], [1u8; 32], blob);
        assert_eq!(s.pending_progress, None, "hardcore never queues it");
    }

    #[test]
    fn auto_login_requires_enabled_user_and_token() {
        // Disabled → no login.
        let mut s = RaSession::new(&cfg(false, true, "bob", "tok"));
        assert!(!s.auto_login(&cfg(false, true, "bob", "tok")));
        assert_eq!(s.login, LoginState::LoggedOut);

        // Enabled but missing token → no login.
        let mut s = RaSession::new(&cfg(true, true, "bob", ""));
        assert!(!s.auto_login(&cfg(true, true, "bob", "")));

        // Enabled + user + token → login started.
        let mut s = session(&FakeServer::default(), true);
        assert!(s.auto_login(&cfg(true, true, "bob", "tok")));
        assert_eq!(s.login, LoginState::LoggingIn);
    }

    #[test]
    fn toasts_expire_and_cap() {
        let mut s = RaSession::new(&cfg(false, false, "", ""));
        for i in 0..(MAX_TOASTS + 4) {
            s.push_toast("t", &format!("{i}"), false);
        }
        assert_eq!(s.toasts.len(), MAX_TOASTS);
        // Force expiry by back-dating (checked subtraction to satisfy clippy).
        let past = Instant::now()
            .checked_sub(TOAST_TTL + Duration::from_secs(1))
            .expect("instant in range");
        for t in &mut s.toasts {
            t.created = past;
        }
        s.expire_toasts();
        assert!(s.toasts.is_empty());
    }

    #[test]
    fn game_sha_round_trips() {
        let mut s = RaSession::new(&cfg(false, false, "", ""));
        assert!(s.game_sha256().is_none());
        s.begin_load_game(&[0u8; 16], [7u8; 32], None);
        assert_eq!(s.game_sha256(), Some([7u8; 32]));
        s.unload_game();
        assert!(s.game_sha256().is_none());
    }

    // softcore (and no-game) never gates pausing.
    #[test]
    fn can_pause_unblocked_in_softcore() {
        let mut s = RaSession::new(&cfg(false, false, "", ""));
        assert!(!s.hardcore_blocks());
        assert_eq!(s.can_pause(), (true, 0));
    }

    // scoreboard popups cap + clear with the game caches; the progress /
    // challenge HUD state resets too.
    #[test]
    fn hud_state_caps_and_clears() {
        let mut s = RaSession::new(&cfg(false, false, "", ""));
        for i in 0..(MAX_SCOREBOARDS + 3) {
            s.push_scoreboard(ScoreboardPopup {
                leaderboard_id: u32::try_from(i).unwrap(),
                submitted_score: String::new(),
                best_score: String::new(),
                new_rank: 1,
                num_entries: 10,
                top_entries: Vec::new(),
                created: Instant::now(),
            });
        }
        assert_eq!(s.scoreboards.len(), MAX_SCOREBOARDS);
        s.challenges.active.insert(1, "abcd".to_string());
        s.progress.visible = true;
        s.clear_game_caches();
        assert!(s.scoreboards.is_empty());
        assert!(s.challenges.active.is_empty());
        assert!(!s.progress.visible);
    }

    // expiry drops a stale progress indicator + an old scoreboard.
    #[test]
    fn hud_transients_expire() {
        let mut s = RaSession::new(&cfg(false, false, "", ""));
        let past = Instant::now()
            .checked_sub(SCOREBOARD_TTL + Duration::from_secs(1))
            .expect("instant in range");
        s.push_scoreboard(ScoreboardPopup {
            leaderboard_id: 1,
            submitted_score: String::new(),
            best_score: String::new(),
            new_rank: 1,
            num_entries: 1,
            top_entries: Vec::new(),
            created: past,
        });
        s.progress.visible = true;
        s.progress.updated = Instant::now().checked_sub(PROGRESS_TTL + Duration::from_secs(1));
        s.expire_toasts();
        assert!(s.scoreboards.is_empty());
        assert!(!s.progress.visible);
    }
}
