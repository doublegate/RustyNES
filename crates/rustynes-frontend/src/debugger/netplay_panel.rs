// SPDX-License-Identifier: GPL-3.0-only
//
// Provenance: attributed on uncertainty to GeraNES (GPL-3.0-only): the diagnostics snapshot, which its doc says mirrors `DesyncMonitor`. This is why the file is GPL-3.0-only (maintainer's decision, 2026-12-19, ADR 0055). See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the derivation record.

#![allow(
    clippy::missing_const_for_fn,
    clippy::items_after_statements,
    clippy::too_many_lines,
    clippy::needless_pass_by_ref_mut
)]
//! Netplay host/join panel + status HUD (v2.3.0 Stage 3).
//!
//! This panel is a **command + view surface** only: it never owns the
//! [`NetplayUi`](crate::netplay_ui::NetplayUi) session (that lives in `App`,
//! driven by the produce path). Edits here emit a [`NetplayRequest`] the app
//! drains each pacer iteration (mirroring the settings panel's
//! `take_apply`), and the app pushes back a status snapshot via
//! `set_netplay_status` (mirroring `set_movie_status`) which this panel
//! renders read-only.
//!
//! # Native vs wasm32
//!
//! Netplay drives a UDP socket (`std::net`), which does not exist on
//! `wasm32-unknown-unknown`. On wasm32 the panel renders a single
//! "netplay is native-only" note and emits no requests. The host/join
//! controls + status block are native-only.
//!
//! # HUD
//!
//! Beyond the panel, the app draws a compact status line in the debugger top
//! toolbar from the same [`NetplayStatusView`] (connecting / synced ping /
//! rollback + resim / desync), so the user sees liveness without opening the
//! panel.

/// A read-only snapshot of the netplay state the app pushes into the
/// debugger each pacer iteration (mirrors `MovieStatus`). On wasm32 the
/// netplay UI is absent, so this is a plain inert struct here.
#[derive(Clone, Debug, Default)]
pub struct NetplayStatusView {
    /// `"Idle"`, `"Connecting"`, `"InGame"`, or `"Error"`.
    pub phase: NetplayPhaseView,
    /// `true` if this peer hosts (player 0 / P1).
    pub is_host: bool,
    /// Frame being produced next (`InGame`).
    pub current_frame: u32,
    /// Newest both-confirmed frame (`InGame`).
    pub confirmed_frame: Option<u32>,
    /// The most recent tick rolled back + re-simulated.
    pub rolled_back: bool,
    /// Frames re-simulated on the most recent tick.
    pub resimulated_frames: u32,
    /// The most recent tick stalled for time-sync (no frame produced).
    pub stalled: bool,
    /// v3.8.3 — milliseconds to the furthest player and back, once measured.
    pub ping_ms: Option<u32>,
    /// v1.7.0 H8 — confirmed-but-unshown frames buffered while `Spectating`
    /// (how far behind the live match); `0` otherwise.
    pub spectator_pending: u32,
    /// Error / disconnect text (Error phase), else empty.
    pub message: String,
    /// v3.7.0 — why publishing to the spectate relay stopped, else empty.
    pub relay_note: String,
    /// v3.7.1 — the relay match id this hosted session publishes under.
    pub relay_match: String,
    /// v1.3.0 Workstream G1 — read-only desync diagnostics + room / input
    /// topology, rendered in the panel's "Diagnostics" section.
    pub diagnostics: NetplayDiagnosticsView,
}

/// A read-only snapshot of the netplay desync diagnostics + session topology
/// (v1.3.0 Workstream G1), mirroring `GeraNES`'s `DesyncMonitor`.
///
/// Populated from the live [`RollbackSession`](rustynes_netplay::RollbackSession)'s
/// [`DesyncDiagnostics`](rustynes_netplay::DesyncDiagnostics) each tick; inert
/// (all-default) on `wasm32` and while no session is running. Purely
/// observational — nothing here feeds back into the rollback algorithm.
#[derive(Clone, Debug, Default)]
pub struct NetplayDiagnosticsView {
    /// Number of players in the session (2..=4), 0 when no session.
    pub num_players: u8,
    /// Which controller port this peer drives (0 = P1, 1 = P2, 2/3 = Four
    /// Score), for the input-topology line.
    pub local_player: u8,
    /// `true` if no checksum mismatch has ever been recorded this session.
    pub in_sync: bool,
    /// The earliest frame whose checksums disagreed, if any.
    pub first_desync_frame: Option<u32>,
    /// Consecutive mismatches ending at the most recent comparison.
    pub consecutive_mismatches: u32,
    /// Total confirmed-frame checksum comparisons recorded this session.
    pub total_compares: u64,
    /// Total mismatched comparisons recorded this session.
    pub mismatches: u64,
    /// The most recent comparison `(frame, local_crc, remote_crc, matched,
    /// same_framebuffer)`, for the local-vs-remote CRC readout.
    pub last_compare: Option<CrcCompareView>,
    /// The most recent comparisons (oldest first), capped at
    /// [`NetplayDiagnosticsView::HISTORY_SHOWN`] entries for the panel table.
    pub recent: Vec<CrcCompareView>,
    /// v3.7.0 (`T-NETPLAY-DESYNC-FORENSICS`) — the desync forensics line:
    /// the report once there is one, else where the investigation stands.
    /// `None` with forensics off.
    pub forensics: Option<String>,
}

impl NetplayDiagnosticsView {
    /// Maximum CRC-history rows carried into the view for the panel table.
    pub const HISTORY_SHOWN: usize = 12;
}

/// One recorded CRC comparison, copied for the read-only panel view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CrcCompareView {
    /// The confirmed frame compared.
    pub frame: u32,
    /// Our combined gameplay digest.
    pub local: u64,
    /// The peer's reported digest.
    pub remote: u64,
    /// `true` if the digests matched (in sync at this frame).
    pub matched: bool,
    /// `true` if the framebuffer-only hashes matched (a mismatch here with
    /// `matched == false` means the picture itself diverged; equal here means
    /// only the cycle term diverged — a timing bug).
    pub same_framebuffer: bool,
}

/// The coarse netplay phase, decoupled from the native-only
/// `netplay_ui::NetplayPhase` so this panel module compiles on wasm32 too.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum NetplayPhaseView {
    /// Single-player (no netplay).
    #[default]
    Idle,
    /// Handshake in progress.
    Connecting,
    /// Rollback session running.
    InGame,
    /// v1.7.0 H8 — read-only spectator session running.
    Spectating,
    /// Terminal error.
    Error,
}

/// A request the netplay panel emits for the app to act on. Drained by the
/// app via `NetplayPanelState::take_request` each pacer iteration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetplayRequest {
    /// Host (listen) on the given local UDP port. The joiner's address is
    /// learned from its first `Sync`, so no remote is pre-entered.
    Host {
        /// Local UDP port to bind.
        port: u16,
        /// How many players (2..=4) the host runs the session with. 3-4
        /// players use the Four Score adapter.
        num_players: u8,
    },
    /// Join a host at the given `host:port` address.
    Join {
        /// The host's `IP:port`.
        remote: String,
    },
    /// v1.7.0 H8 — spectate (watch read-only) a match at the given `host:port`.
    Spectate {
        /// The host's `IP:port`.
        remote: String,
    },
    /// v3.7.0 (`T-NETPLAY-EDGE-SPECTATE`) — watch a match through the hosted
    /// spectate relay.
    EdgeSpectate {
        /// The match id the host publishes under.
        match_id: String,
    },
    /// Leave the current session (back to single-player).
    Leave,
}

/// Persistent state of the netplay panel (text fields + pending request +
/// pushed status snapshot).
// The host/join text fields + `seeded` flag drive the native host/join
// controls; on wasm32 the panel is an informational note, so they are unused
// there (the struct is shared so the app's `set_status` / `take_request`
// surface stays target-agnostic).
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
#[derive(Debug, Default)]
pub struct NetplayPanelState {
    /// Host port text buffer (default seeded from config on first sync).
    host_port: String,
    /// Number of players the host runs with (2..=4; v2.5.0).
    host_num_players: u8,
    /// Join "host:port" address buffer.
    join_remote: String,
    /// v1.7.0 H8 — spectate "host:port" address buffer.
    spectate_remote: String,
    /// `true` once the fields have been seeded from config (so we don't
    /// clobber user edits on later syncs).
    seeded: bool,
    /// v3.8.3 — what is wrong with a field, since a button was pressed on it.
    problem: Option<Problem>,
    /// v3.8.3 — a setting was changed here and is not in the file yet.
    unsaved: bool,
    /// Pending request, drained by the app.
    request: Option<NetplayRequest>,
    /// Latest status pushed by the app.
    status: NetplayStatusView,
}

/// v3.8.3 — a field a button could not do anything with. It did nothing, and said nothing.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Problem {
    Port,
    MatchId,
}

impl NetplayPanelState {
    /// Have what was changed here saved: the field is left, or the window or the program
    /// is closed with it.
    pub fn save_changes(&mut self) {
        if std::mem::take(&mut self.unsaved) {
            #[cfg(not(target_arch = "wasm32"))]
            crate::after_ui::save_config();
        }
    }

    /// Host was pressed.
    #[cfg(not(target_arch = "wasm32"))]
    fn host(&mut self, config: &mut crate::config::NetplayConfig) {
        let Ok(port) = self.host_port.trim().parse::<u16>() else {
            self.problem = Some(Problem::Port);
            return;
        };
        let num_players = self.host_num_players.clamp(2, 4);
        config.host_port = port;
        config.num_players = num_players;
        self.problem = None;
        self.request = Some(NetplayRequest::Host { port, num_players });
    }

    /// Watch was pressed.
    #[cfg(not(target_arch = "wasm32"))]
    fn watch(&mut self, config: &crate::config::NetplayConfig) {
        let match_id = config.edge_match.trim().to_string();
        if match_id.is_empty() {
            self.problem = Some(Problem::MatchId);
            return;
        }
        self.problem = None;
        self.request = Some(NetplayRequest::EdgeSpectate { match_id });
    }

    /// Say `what` is wrong with a field, below it.
    #[cfg(not(target_arch = "wasm32"))]
    fn say_problem(&self, ui: &mut egui::Ui, what: Problem) {
        if self.problem == Some(what) {
            let text = match what {
                Problem::Port => crate::t!(NpBadPort),
                Problem::MatchId => crate::t!(NpNoMatchId),
            };
            ui.colored_label(egui::Color32::from_rgb(0xE0, 0x40, 0x40), text);
        }
    }

    /// Drain the pending request (host / join / leave), if any.
    pub fn take_request(&mut self) -> Option<NetplayRequest> {
        self.request.take()
    }

    /// Push the latest netplay status for the panel + HUD to render.
    pub fn set_status(&mut self, status: NetplayStatusView) {
        self.status = status;
    }

    /// The current status snapshot (used by the app for the toolbar HUD).
    #[must_use]
    pub fn status(&self) -> &NetplayStatusView {
        &self.status
    }

    /// Seed the editable fields from config once (host port + last join addr).
    /// Native-only: the wasm32 panel has no host/join controls.
    #[cfg(not(target_arch = "wasm32"))]
    fn seed(&mut self, host_port: u16, last_join: &str, num_players: u8) {
        if self.seeded {
            return;
        }
        self.host_port = host_port.to_string();
        self.join_remote = last_join.to_string();
        // Once, as a start. (Until v3.8.3 it was filled in again as soon as it was empty,
        // so it could not be cleared to type another.)
        self.spectate_remote = last_join.to_string();
        self.host_num_players = num_players.clamp(2, 4);
        self.seeded = true;
    }
}

/// Render the netplay panel. Native: full host/join controls + status. On any
/// host/join/leave click a [`NetplayRequest`] is queued for the app. wasm32:
/// a "native-only" note.
#[cfg(not(target_arch = "wasm32"))]
pub fn show(
    ctx: &egui::Context,
    detached: &mut std::collections::HashSet<&'static str>,
    open: &mut bool,
    state: &mut NetplayPanelState,
    config: &mut crate::config::Config,
) {
    state.seed(
        config.netplay.host_port,
        &config.netplay.last_join_address,
        config.netplay.num_players,
    );
    super::detachable_window(
        ctx,
        detached,
        "netplay",
        crate::t!(StatusNetplay),
        super::WindowCfg {
            default_pos: Some([600.0, 96.0]),
            default_size: Some([400.0, 320.0]),
            resizable: Some(true),
            ..Default::default()
        },
        open,
        |ui| {
            let before = config.netplay.clone();
            body(ui, state, config);
            // Something else was asked for.
            if state.request.is_some() {
                state.problem = None;
            }
            state.unsaved |= config.netplay != before;
            // Not for every letter typed. Until v3.8.3 nothing here asked for a save, and
            // what was set lasted until the next one somebody else asked for.
            if !ui.ctx().egui_wants_keyboard_input() {
                state.save_changes();
            }
        },
    );
}

/// wasm32 variant: netplay needs `std::net`, which is absent in the browser,
/// so the panel is informational only.
#[cfg(target_arch = "wasm32")]
pub fn show(
    ctx: &egui::Context,
    detached: &mut std::collections::HashSet<&'static str>,
    open: &mut bool,
    _state: &mut NetplayPanelState,
    _config: &mut crate::config::Config,
) {
    super::detachable_window(
        ctx,
        detached,
        "netplay",
        crate::t!(StatusNetplay),
        super::WindowCfg {
            default_pos: Some([600.0, 96.0]),
            default_size: Some([320.0, 120.0]),
            resizable: Some(false),
            ..Default::default()
        },
        open,
        |ui| {
            ui.label(egui::RichText::new(crate::t!(NpUseBrowserPanel)).strong());
            ui.label(crate::t!(NpWasmNativeOnly));
            ui.label(egui::RichText::new(crate::t!(NpWasmTip)).weak());
        },
    );
}

#[cfg(not(target_arch = "wasm32"))]
fn body(ui: &mut egui::Ui, state: &mut NetplayPanelState, config: &mut crate::config::Config) {
    use NetplayPhaseView::{Connecting, Error, Idle, InGame, Spectating};

    // --- Status block ---
    ui.label(egui::RichText::new(crate::t!(NpStatus)).strong());
    let st = &state.status;
    match st.phase {
        Idle => {
            ui.label(crate::t!(NpSinglePlayer));
        }
        Connecting => {
            ui.colored_label(
                egui::Color32::from_rgb(0xF0, 0xC0, 0x40),
                crate::tf!(
                    NpConnectingAs,
                    if st.is_host {
                        crate::t!(NpHostP1)
                    } else {
                        crate::t!(NpJoinerP2)
                    }
                ),
            );
            // v3.7.1 — a host waiting for its peer already knows the id it
            // will publish under, and needs it to invite spectators now.
            if !st.relay_match.is_empty() {
                relay_match_row(ui, &st.relay_match);
            }
        }
        InGame => {
            ui.colored_label(
                egui::Color32::from_rgb(0x40, 0xC0, 0x40),
                crate::tf!(
                    NpInGameAs,
                    if st.is_host {
                        crate::t!(NpHostP1)
                    } else {
                        crate::t!(NpJoinerP2)
                    }
                ),
            );
            ui.label(crate::tf!(
                NpInGameStats,
                st.current_frame,
                st.confirmed_frame
                    .map_or_else(|| "-".to_string(), |f| f.to_string()),
            ));
            if let Some(ms) = st.ping_ms {
                ui.label(crate::tf!(NpPing, ms));
            }
            // v3.7.0 — a spectate-relay publisher that stopped (refused or
            // disconnected). Play is unaffected, so this is a note, not an
            // error state.
            if !st.relay_note.is_empty() {
                ui.colored_label(egui::Color32::from_rgb(0xE0, 0xB0, 0x40), &st.relay_note);
            } else if !st.relay_match.is_empty() {
                relay_match_row(ui, &st.relay_match);
            }
            let mut sync = Vec::new();
            if st.rolled_back {
                sync.push(crate::tf!(NpRollback, st.resimulated_frames));
            }
            if st.stalled {
                sync.push(crate::t!(NpStalled).to_string());
            }
            if !sync.is_empty() {
                ui.label(sync.join("   "));
            }
            diagnostics_section(ui, &st.diagnostics);
        }
        Spectating => {
            ui.colored_label(
                egui::Color32::from_rgb(0x40, 0xA0, 0xE0),
                crate::t!(NpSpectating),
            );
            ui.label(crate::tf!(
                NpSpectateStats,
                st.current_frame,
                st.confirmed_frame
                    .map_or_else(|| "-".to_string(), |f| f.to_string()),
                st.spectator_pending,
            ));
            ui.label(egui::RichText::new(crate::t!(NpSpectateNote)).weak());
        }
        Error => {
            ui.colored_label(
                egui::Color32::from_rgb(0xE0, 0x40, 0x40),
                crate::tf!(NpError, st.message),
            );
        }
    }

    ui.separator();

    let active = !matches!(st.phase, Idle);

    // --- Host ---
    ui.add_enabled_ui(!active, |ui| {
        ui.label(egui::RichText::new(crate::t!(NpHostHeading)).strong());
        ui.horizontal(|ui| {
            ui.label(crate::t!(NpLocalPort));
            let port = egui::TextEdit::singleline(&mut state.host_port).desired_width(70.0);
            if ui.add(port).changed() {
                state.problem = None;
            }
        });
        if state.host_num_players < 2 {
            state.host_num_players = 2;
        }
        ui.horizontal(|ui| {
            ui.label(crate::t!(NpPlayers));
            for n in 2u8..=4 {
                ui.selectable_value(&mut state.host_num_players, n, n.to_string());
            }
        });
        if state.host_num_players > 2 {
            ui.label(egui::RichText::new(crate::t!(NpFourScoreNote)).weak());
        }
        ui.label(egui::RichText::new(crate::t!(NpHostNote)).weak());
        // v3.7.0 — applies to the session this peer hosts or joins next.
        ui.checkbox(
            &mut config.netplay.desync_forensics,
            crate::t!(NpForensicsOptIn),
        );
        ui.checkbox(&mut config.netplay.edge_publish, crate::t!(NpEdgePublish));
        if ui.button(crate::t!(NpHostButton)).clicked() {
            state.host(&mut config.netplay);
        }
        state.say_problem(ui, Problem::Port);
    });

    ui.separator();

    // --- Join ---
    ui.add_enabled_ui(!active, |ui| {
        ui.label(egui::RichText::new(crate::t!(NpJoinHeading)).strong());
        ui.horizontal(|ui| {
            ui.label(crate::t!(NpHostPort));
            ui.add(
                egui::TextEdit::singleline(&mut state.join_remote)
                    .hint_text(crate::t!(NpIpPortHint))
                    .desired_width(180.0),
            );
        });
        if ui.button(crate::t!(NpJoinButton)).clicked() {
            config.netplay.last_join_address = state.join_remote.trim().to_string();
            state.request = Some(NetplayRequest::Join {
                remote: state.join_remote.trim().to_string(),
            });
        }
    });

    ui.separator();

    // --- Spectate (read-only) (v1.7.0 H8) ---
    ui.add_enabled_ui(!active, |ui| {
        ui.label(egui::RichText::new(crate::t!(NpSpectateHeading)).strong());
        ui.horizontal(|ui| {
            ui.label(crate::t!(NpHostPort));
            ui.add(
                egui::TextEdit::singleline(&mut state.spectate_remote)
                    .hint_text(crate::t!(NpIpPortHint))
                    .desired_width(180.0),
            );
        });
        ui.label(egui::RichText::new(crate::t!(NpSpectateHint)).weak());
        if ui.button(crate::t!(NpSpectateButton)).clicked() {
            state.request = Some(NetplayRequest::Spectate {
                remote: state.spectate_remote.trim().to_string(),
            });
        }
        // v3.7.0 — through the hosted relay, by match id.
        ui.horizontal(|ui| {
            ui.label(crate::t!(NpEdgeMatch));
            let id = &mut config.netplay.edge_match;
            let id = ui.add(egui::TextEdit::singleline(id).desired_width(120.0));
            if id.changed() {
                state.problem = None;
            }
            if ui.button(crate::t!(NpEdgeWatch)).clicked() {
                state.watch(&config.netplay);
            }
        });
        state.say_problem(ui, Problem::MatchId);
        if config.netplay.edge_publish && config.netplay.edge_match_is_guessable() {
            ui.colored_label(
                egui::Color32::from_rgb(0xE0, 0xB0, 0x40),
                crate::t!(NpEdgeGuessable),
            );
        }
        ui.label(egui::RichText::new(crate::t!(NpEdgeNote)).weak());
    });

    ui.separator();

    // --- Leave ---
    ui.add_enabled_ui(active, |ui| {
        if ui.button(crate::t!(NpLeave)).clicked() {
            state.request = Some(NetplayRequest::Leave);
        }
    });

    ui.separator();
    ui.label(egui::RichText::new(crate::t!(NpPeersNote)).weak());
}

/// v3.7.1 — the spectate-relay match id a host publishes under, with a
/// button that copies it. The label alone was selectable only with the
/// mouse; the button is a focusable widget, so a keyboard-only host can
/// Tab to it and copy the id to pass on (viewers need nothing else).
/// Native only, like the session status it belongs to.
#[cfg(not(target_arch = "wasm32"))]
fn relay_match_row(ui: &mut egui::Ui, id: &str) {
    ui.horizontal(|ui| {
        ui.label(crate::tf!(NpEdgePublishingAs, id));
        if ui.button(crate::t!(NpEdgeCopyMatch)).clicked() {
            ui.ctx().copy_text(id.to_owned());
        }
    });
}

/// Render the read-only "Diagnostics" section (v1.3.0 Workstream G1): the room
/// / input topology, the in-sync / desynced status, lifetime compare counts,
/// the last local-vs-remote CRC, and a rolling CRC-match history table. All
/// observational — it mirrors the live session's `DesyncDiagnostics` and never
/// affects the session.
#[cfg(not(target_arch = "wasm32"))]
fn diagnostics_section(ui: &mut egui::Ui, diag: &NetplayDiagnosticsView) {
    ui.separator();
    egui::CollapsingHeader::new(crate::t!(NpDiagnostics))
        .default_open(true)
        .show(ui, |ui| {
            // --- Room / input topology ---
            ui.label(egui::RichText::new(crate::t!(NpTopology)).strong());
            if diag.num_players >= 2 {
                ui.label(crate::tf!(
                    NpTopologyPlayers,
                    diag.num_players,
                    if diag.num_players > 2 {
                        " — Four Score"
                    } else {
                        ""
                    }
                ));
                let port_label = |p: u8| match p {
                    0 => "P1 ($4016)",
                    1 => "P2 ($4017)",
                    2 => "P3 (Four Score)",
                    _ => "P4 (Four Score)",
                };
                ui.label(crate::tf!(
                    NpYouDrive,
                    diag.local_player + 1,
                    port_label(diag.local_player),
                ));
            } else {
                ui.label(egui::RichText::new(crate::t!(NpNoSession)).weak());
            }

            ui.separator();

            // --- Sync status ---
            ui.label(egui::RichText::new(crate::t!(NpStateChecksums)).strong());
            if diag.in_sync {
                ui.colored_label(
                    egui::Color32::from_rgb(0x40, 0xC0, 0x40),
                    crate::tf!(NpInSync, diag.total_compares),
                );
            } else {
                let frame = diag
                    .first_desync_frame
                    .map_or_else(|| "?".to_string(), |f| f.to_string());
                ui.colored_label(
                    egui::Color32::from_rgb(0xE0, 0x40, 0x40),
                    crate::tf!(NpDesynced, frame, diag.mismatches, diag.total_compares,),
                );
                if diag.consecutive_mismatches > 0 {
                    ui.label(crate::tf!(
                        NpConsecutiveMismatches,
                        diag.consecutive_mismatches
                    ));
                }
            }

            if let Some(text) = &diag.forensics {
                ui.label(crate::tf!(NpForensics, text));
            }

            if let Some(last) = diag.last_compare {
                let kind = if last.matched {
                    crate::t!(NpKindMatch)
                } else if last.same_framebuffer {
                    crate::t!(NpKindTiming)
                } else {
                    crate::t!(NpKindState)
                };
                ui.label(crate::tf!(
                    NpLastCompare,
                    last.frame,
                    format!("{:#018x}", last.local),
                    format!("{:#018x}", last.remote),
                    kind,
                ));
            }

            // --- Rolling CRC-match history ---
            if !diag.recent.is_empty() {
                ui.separator();
                ui.label(egui::RichText::new(crate::t!(NpRecentCrc)).strong());
                egui::Grid::new("netplay-crc-history")
                    .num_columns(4)
                    .striped(true)
                    .show(ui, |ui| {
                        ui.label(egui::RichText::new(crate::t!(NpColFrame)).weak());
                        ui.label(egui::RichText::new(crate::t!(NpColLocal)).weak());
                        ui.label(egui::RichText::new(crate::t!(NpColRemote)).weak());
                        ui.label(egui::RichText::new(crate::t!(NpColOk)).weak());
                        ui.end_row();
                        // Newest first for readability.
                        for c in diag.recent.iter().rev() {
                            ui.label(c.frame.to_string());
                            ui.label(format!("{:#018x}", c.local));
                            ui.label(format!("{:#018x}", c.remote));
                            if c.matched {
                                ui.colored_label(
                                    egui::Color32::from_rgb(0x40, 0xC0, 0x40),
                                    crate::t!(NpYes),
                                );
                            } else {
                                ui.colored_label(
                                    egui::Color32::from_rgb(0xE0, 0x40, 0x40),
                                    crate::t!(NpNoUpper),
                                );
                            }
                            ui.end_row();
                        }
                    });
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_is_idempotent() {
        let mut s = NetplayPanelState::default();
        s.seed(7000, "1.2.3.4:7000", 3);
        s.seed(9999, "other", 2); // second seed must NOT clobber.
        assert_eq!(s.host_port, "7000");
        assert_eq!(s.join_remote, "1.2.3.4:7000");
        assert_eq!(s.host_num_players, 3);
    }

    /// What is said of a field goes when the field is edited.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn editing_the_field_takes_its_complaint_back() {
        let ctx = egui::Context::default();
        let mut config = crate::config::Config::default();
        let mut s = NetplayPanelState::default();
        s.seed(7000, "", 2);
        for problem in [Problem::Port, Problem::MatchId] {
            let text = |s: &NetplayPanelState, c: &crate::config::Config| match problem {
                Problem::Port => s.host_port.clone(),
                Problem::MatchId => c.netplay.edge_match.clone(),
            };
            // From field to field, with a letter for each, until it is this one's turn.
            let edited = (0..60).any(|_| {
                s.problem = Some(problem);
                let before = text(&s, &config);
                let key = egui::Event::Key {
                    key: egui::Key::Tab,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                };
                for event in [Some(key), Some(egui::Event::Text("1".into())), None] {
                    let input = egui::RawInput {
                        events: event.into_iter().collect(),
                        ..Default::default()
                    };
                    let mut out = ctx.run_ui(input, |ui| body(ui, &mut s, &mut config));
                    out.textures_delta.clear();
                }
                text(&s, &config) != before
            });
            assert!(edited, "{problem:?}: the field was not reached");
            assert_eq!(s.problem, None);
        }
    }

    /// v3.8.3 — a button that cannot do anything says why, and stops saying it once it
    /// can.
    #[test]
    fn a_field_that_does_not_do_is_named() {
        let mut config = crate::config::NetplayConfig::default();
        let mut s = NetplayPanelState::default();
        for bad in ["", "70000", "seven"] {
            s.host_port = bad.into();
            s.host(&mut config);
            assert_eq!((s.problem, s.take_request()), (Some(Problem::Port), None));
        }
        s.host_port = " 7001 ".into();
        s.host(&mut config);
        assert_eq!(s.problem, None);
        assert!(matches!(
            s.take_request(),
            Some(NetplayRequest::Host { port: 7001, .. })
        ));
        assert_eq!(config.host_port, 7001);
        config.edge_match = "  ".into();
        s.watch(&config);
        assert_eq!(
            (s.problem, s.take_request()),
            (Some(Problem::MatchId), None)
        );
    }

    /// v3.8.3 — what is changed in the window is asked to be saved, and the address to
    /// watch can be cleared.
    #[test]
    fn changes_are_saved_and_the_address_stays_empty() {
        let ctx = egui::Context::default();
        let mut config = crate::config::Config::default();
        config.netplay.last_join_address = "1.2.3.4:7000".into();
        let mut s = NetplayPanelState::default();
        let draw = |s: &mut NetplayPanelState, config: &mut crate::config::Config| {
            let (mut out, mut open) = (std::collections::HashSet::new(), true);
            let mut drawn = ctx.run_ui(egui::RawInput::default(), |ui| {
                show(ui.ctx(), &mut out, &mut open, s, config);
            });
            drawn.textures_delta.clear();
        };
        draw(&mut s, &mut config);
        assert_eq!(s.spectate_remote, "1.2.3.4:7000");
        s.spectate_remote.clear();
        draw(&mut s, &mut config);
        assert_eq!(s.spectate_remote, "", "it was filled in again");
        assert!(!crate::after_ui::is_queued(), "nothing was changed");
        // As a change the body made.
        s.unsaved = true;
        draw(&mut s, &mut config);
        assert!(crate::after_ui::is_queued() && !s.unsaved);
        // Closed with a field still being typed in: the overlay asks for it, and so does
        // the end of the program.
        let overlay = include_str!("mod.rs");
        assert!(overlay.contains("} else {\n            self.netplay_ui.save_changes();"));
        let app = include_str!("../app.rs");
        let end = app.split("fn write_what_is_left(").nth(1).expect("there");
        let saves = end.find("debugger.save_changes();").expect("saves");
        assert!(saves < end.find("self.run_after_ui();").expect("runs"));
    }

    #[test]
    fn take_request_drains() {
        let mut s = NetplayPanelState::default();
        assert!(s.take_request().is_none());
        s.request = Some(NetplayRequest::Leave);
        assert_eq!(s.take_request(), Some(NetplayRequest::Leave));
        assert!(s.take_request().is_none());
    }

    #[test]
    fn status_round_trips() {
        let mut s = NetplayPanelState::default();
        s.set_status(NetplayStatusView {
            phase: NetplayPhaseView::InGame,
            current_frame: 42,
            ..NetplayStatusView::default()
        });
        assert_eq!(s.status().current_frame, 42);
        assert_eq!(s.status().phase, NetplayPhaseView::InGame);
    }

    #[test]
    fn diagnostics_view_round_trips_through_status() {
        let mut s = NetplayPanelState::default();
        let diag = NetplayDiagnosticsView {
            num_players: 2,
            local_player: 1,
            in_sync: false,
            first_desync_frame: Some(60),
            forensics: Some("first divergence entering frame 61".to_string()),
            consecutive_mismatches: 3,
            total_compares: 10,
            mismatches: 3,
            last_compare: Some(CrcCompareView {
                frame: 90,
                local: 0xAAAA,
                remote: 0xBBBB,
                matched: false,
                same_framebuffer: true,
            }),
            recent: vec![CrcCompareView {
                frame: 30,
                local: 1,
                remote: 1,
                matched: true,
                same_framebuffer: true,
            }],
        };
        s.set_status(NetplayStatusView {
            phase: NetplayPhaseView::InGame,
            diagnostics: diag,
            ..NetplayStatusView::default()
        });
        let st = s.status();
        assert!(!st.diagnostics.in_sync);
        assert_eq!(st.diagnostics.first_desync_frame, Some(60));
        assert_eq!(st.diagnostics.consecutive_mismatches, 3);
        assert_eq!(st.diagnostics.local_player, 1);
        assert_eq!(st.diagnostics.recent.len(), 1);
        let last = st.diagnostics.last_compare.expect("last compare set");
        assert!(!last.matched);
        assert!(last.same_framebuffer);
    }
}
