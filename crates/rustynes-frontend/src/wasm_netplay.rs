//! v2.6.0 / v2.7.1: the wasm-only browser **netplay** path (WebRTC over a
//! WebSocket signaling server), generalized in v2.7.1 from 2 players to an
//! **N-peer mesh** (up to 4).
//!
//! # Scope (read this first)
//!
//! This is a **bounded, compile-verified** transport + signaling-handshake
//! path — NOT a polished multi-screen lobby. The native frontend
//! (`crate::netplay_ui`) drives a [`RollbackSession`] over a native
//! `UdpTransport` / `UdpMeshTransport`; a browser cannot open a raw UDP socket,
//! so this path drives the SAME session core over a [`WebRtcMeshTransport`]
//! instead, with each peer-to-peer WebRTC connection brokered through a
//! WebSocket **signaling server** (the reference server is `rustynes-netplay`'s
//! `signaling_server` example — see `docs/netplay-webrtc.md`).
//!
//! **What is verified:** this module COMPILES on `wasm32-unknown-unknown` for
//! both the `wasm-winit` and `wasm-canvas` frontends, and the signaling +
//! offer/answer/ICE mesh wiring is structurally complete (the pure N-peer
//! signaling *protocol* is unit-tested in `rustynes_netplay::signaling`, and what the page
//! takes from the server in `web_pairing`). Matches of two players run in Chromium and
//! Firefox on one machine (`tests/web/test_saves.py`, since v3.8.3). Larger rooms, and two
//! machines with a network between them, are pending.
//!
//! # Flow (N players)
//!
//! 1. [`BrowserNetplay::connect`] opens a `WebSocket` to the signaling server
//!    and `join`s a room (by code) announcing the ROM hash + desired
//!    `max_players`.
//! 2. The signaling server assigns the next free **slot** (`0..max_players`) and
//!    reports each higher-slot newcomer to the already-present peers
//!    (`peer-joined { slot }`).
//! 3. For every pair of peers the **lower slot offers to the higher slot**: on a
//!    `peer-joined`, the existing peer creates an `RtcDataChannel` + offer to the
//!    newcomer; the newcomer answers each inbound offer. Offers / answers / ICE
//!    candidates are routed peer-to-peer by `{ from, to }` slot through the relay.
//! 4. When **all `max_players - 1`** data channels are open, every player says what it
//!    runs (v3.8.4, [`IdentityGate`]): ROM, settings and emulation epoch, as in the native
//!    handshake. One that differs ends the attempt with the reason.
//! 5. The gate is then the transport of a [`RollbackSession`]; thereafter
//!    [`BrowserNetplay::tick`] drives the session each rAF frame, exactly like
//!    the native path drives it.
//!
//! Steps 2 to 4 go on in a tab that is not in front, which gets no frames: a timer drives
//! them (`Shared::step`). Each has an end, with a message, if the other side does not do
//! its part.
//!
//! All callbacks use the **safe** `Closure::wrap` / `JsCast` web-sys patterns;
//! `#![forbid(unsafe_code)]` holds across the crate.
//!
//! (Module-gated to `wasm32` at its `pub mod` declaration in `lib.rs`.)

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use rustynes_core::{Buttons, Nes};
use rustynes_netplay::hosted::{HostedIce, HostedIceError, IceServer};
use rustynes_netplay::{
    GateState, IdentityGate, NetplayError, RollbackSession, SessionConfig, SessionIdentity,
    SignalMessage, WebRtcTransport,
};
use wasm_bindgen::closure::Closure;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    MessageEvent, RtcConfiguration, RtcDataChannel, RtcDataChannelInit, RtcIceCandidate,
    RtcIceCandidateInit, RtcPeerConnection, RtcPeerConnectionIceEvent, RtcSdpType,
    RtcSessionDescriptionInit, WebSocket,
};
use web_time::Instant;

use crate::web_pairing::{Pairing, Seat, Stage, expected, peer_of};

/// How long a player who has joined may take until there is a connection to it. A browser
/// itself gives up on a pair without a way to each other after about half of this.
const CONNECT_LIMIT: Duration = Duration::from_secs(40);
/// How long everybody may take to say what they run, once all are connected.
const IDENTITY_LIMIT: Duration = Duration::from_secs(15);
/// How often [`Shared::step`] runs without a frame. A browser makes that once a second in a
/// tab that is not in front.
const STEP_MS: i32 = 200;
/// How long a match stands still until the player is told that it waits for another one.
const STALL_SAID: Duration = Duration::from_secs(2);
/// How many candidates of one player are kept until its description has come.
const MAX_EARLY_CANDIDATES: usize = 64;

/// `console.log` shim (no extra web-sys feature needed).
fn log(msg: &str) {
    web_sys::console::log_1(&JsValue::from_str(msg));
}

/// The coarse phase the browser netplay path is in (mirrors the native
/// `netplay_ui::NetplayPhase` shape for a shared HUD).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum BrowserNetplayPhase {
    /// No session — single-player.
    #[default]
    Idle,
    /// Connecting: WebSocket + WebRTC handshake in progress.
    Connecting,
    /// A rollback session is running over the mesh.
    InGame,
    /// Terminal error until reset.
    Error,
}

/// One peer-to-peer leg of the mesh: the `RtcPeerConnection` to a specific other
/// slot, plus its data channel once `onopen` fires.
struct PeerLeg {
    pc: RtcPeerConnection,
    /// Set once the data channel has opened.
    channel: Option<RtcDataChannel>,
    /// Receives from the moment there is a channel (v3.8.4): one that began with the
    /// session missed what a faster player had already said. Until the gate takes it.
    link: Option<WebRtcTransport>,
    since: Instant,
    /// Which of the descriptions have gone over the line to the server.
    pairing: Pairing,
    /// The other side's description is set, so candidates can be added.
    described: bool,
    /// The handlers of `pc` and the channel, which live as long as they do.
    handlers: Vec<Closure<dyn FnMut(JsValue)>>,
    /// The channel, open or not, to take its handler off.
    wired: Option<RtcDataChannel>,
}

impl PeerLeg {
    fn is_open(&self) -> bool {
        let open = |c: &RtcDataChannel| c.ready_state() == web_sys::RtcDataChannelState::Open;
        self.channel.as_ref().is_some_and(open)
    }

    /// The browser has given up on a way to this player.
    fn has_failed(&self) -> bool {
        self.pc.ice_connection_state() == web_sys::RtcIceConnectionState::Failed
    }
}

/// Nothing calls a handler after this, so the handlers can go.
impl Drop for PeerLeg {
    fn drop(&mut self) {
        self.pc.set_onicecandidate(None);
        self.pc.set_ondatachannel(None);
        if let Some(channel) = &self.wired {
            channel.set_onopen(None);
        }
        self.pc.close();
    }
}

/// A candidate as the server relays it.
struct Candidate {
    text: String,
    sdp_mid: String,
    m_line: u32,
}

/// Shared connection state mutated by the (async) signaling + WebRTC callbacks
/// and read by the per-frame [`BrowserNetplay::tick`]. `Rc<RefCell<…>>` because
/// every web-sys callback runs on the single browser main thread.
#[derive(Default)]
struct Shared {
    phase: BrowserNetplayPhase,
    /// Our assigned slot (`0..max_players`). The lower slot of any pair offers.
    slot: u8,
    /// The room's total player count (2..=4), learned from `Joined`.
    max_players: u8,
    /// One leg per *other* peer, keyed by that peer's slot. Built lazily as
    /// offers/peer-joined nudges arrive.
    legs: BTreeMap<u8, PeerLeg>,
    /// Candidates that came before the description they belong to, by player (v3.8.4). A
    /// browser refuses them then, and until v3.8.4 they were lost.
    early: BTreeMap<u8, Vec<Candidate>>,
    /// When this player got its place. The players before it are there and make the
    /// connection to it ([`Shared::missing`]).
    joined: Option<Instant>,
    /// Asks every player what it runs, once all are connected, and when that began.
    gate: Option<(IdentityGate<WebRtcTransport>, Instant)>,
    /// Every player runs the same machine: the next tick begins the session.
    agreed: bool,
    /// One does not, and may not know yet ([`farewell`]).
    refused: bool,
    /// The ICE servers (STUN, and TURN with credentials when the hosted
    /// service supplied them) for each new peer connection.
    ice_servers: Vec<IceServer>,
    /// v3.4.0: `false` while hosted TURN credentials are being fetched. The
    /// room `join` is held back until then, so no peer connection is ever
    /// built before the relay servers are known.
    ice_ready: bool,
    /// The `join` frame held back while `ice_ready` is `false`.
    pending_join: Option<String>,
    /// v3.4.0 — which `connect` this state belongs to, bumped by every
    /// [`BrowserNetplay::connect`] and [`BrowserNetplay::leave`]. A hosted
    /// TURN fetch still in flight when the session it was started for has
    /// gone compares its own generation with this one and, if they differ,
    /// changes nothing and sends nothing (Antigravity on #613).
    generation: u64,
    /// A short status / error message for the HUD.
    message: String,
}

impl Shared {
    /// The room's number of players, which the first of them chose: it is not what a
    /// guest had set in its own window (v3.8.3). With the guest's, it began alone with
    /// the first other player or waited for one that no room had.
    fn players(&self) -> u8 {
        self.max_players.clamp(2, 4)
    }

    /// Whether this attempt takes `msg` from the server ([`expected`]).
    fn expects(&self, msg: &SignalMessage) -> bool {
        let stage = match self.phase {
            BrowserNetplayPhase::Connecting => Stage::Connecting,
            BrowserNetplayPhase::InGame => Stage::Playing,
            BrowserNetplayPhase::Idle | BrowserNetplayPhase::Error => Stage::Over,
        };
        let seat = self.joined.map(|_| Seat {
            slot: self.slot,
            players: self.players(),
        });
        let leg = peer_of(msg).and_then(|peer| self.legs.get(&peer));
        expected(msg, stage, seat, leg.map(|leg| leg.pairing))
    }

    /// The server's word for this player's place.
    fn take_place(&mut self, slot: u8, max_players: u8) {
        self.slot = slot;
        self.max_players = max_players;
        self.joined = Some(Instant::now());
        if slot >= self.players() || self.players() != max_players {
            // The session takes both for granted.
            self.end("the server gave this player a place that the room does not have".into());
        }
    }

    /// v3.8.4 — the part of connecting that needs no console: whether everybody is
    /// connected, runs the same, and does so in time. Whatever does not ends the attempt
    /// with a message. Until v3.8.4 each of these waited for ever.
    fn step(&mut self, identity: SessionIdentity) {
        if self.phase != BrowserNetplayPhase::Connecting {
            return;
        }
        // What a player said comes before that it left: a refusal says why.
        let never = |l: &PeerLeg| {
            l.channel.is_none() && (l.has_failed() || l.since.elapsed() > CONNECT_LIMIT)
        };
        if let Err(why) = self.ask(identity) {
            self.end(why);
        } else if let Some(slot) = self.missing() {
            self.end(format!(
                "no connection to player {} came about: it offers none",
                slot + 1
            ));
        } else if let Some((&slot, _)) = self.legs.iter().find(|(_, l)| never(l)) {
            self.end(format!("no connection to player {} came about", slot + 1));
        } else if let Some(slot) = self.gone() {
            self.end(format!("player {} left", slot + 1));
        }
    }

    /// A player who was here first and has offered no connection in all that time. One that
    /// comes later is waited for as long as it takes.
    fn missing(&self) -> Option<u8> {
        let late = self.joined.is_some_and(|at| at.elapsed() > CONNECT_LIMIT);
        (0..self.slot).find(|slot| late && !self.legs.contains_key(slot))
    }

    /// Make the gate when everybody is connected, and hear what has come.
    fn ask(&mut self, identity: SessionIdentity) -> Result<(), String> {
        let others = usize::from(self.players() - 1);
        if self.gate.is_none() {
            if self.legs.values().filter(|l| l.is_open()).count() != others {
                return Ok(());
            }
            let links = self.legs.iter_mut();
            let links: Vec<_> = links
                .filter_map(|(&s, l)| Some((s, l.link.take()?)))
                .collect();
            self.gate = Some((IdentityGate::new(identity, links), Instant::now()));
        }
        let Some((gate, since)) = self.gate.as_mut() else {
            return Ok(());
        };
        match gate.tick() {
            Ok(GateState::Open) => self.agreed = true,
            Ok(GateState::Waiting(slot)) if since.elapsed() > IDENTITY_LIMIT => {
                return Err(format!("player {} did not say what it runs", slot + 1));
            }
            Ok(GateState::Waiting(_)) => {}
            Err((slot, why)) => {
                self.refused = true;
                return Err(format!("player {}: {}", slot + 1, describe_err(&why)));
            }
        }
        Ok(())
    }

    /// v3.8.4 — the browser would not take a step of connecting to `peer`.
    fn negotiation_failed(&mut self, generation: u64, peer: u8, what: &str) {
        if self.generation == generation && self.phase == BrowserNetplayPhase::Connecting {
            self.end(format!("no connection to player {}: {what}", peer + 1));
        }
    }

    /// v3.8.3 — the server has done its part once every player is connected to every
    /// other, and what becomes of it is then no matter. Before that nobody else can come.
    fn signaling_failed(&mut self, why: &str) {
        if self.phase == BrowserNetplayPhase::Connecting {
            self.end(why.to_string());
        }
    }

    /// The session is over, for the reason the lobby then shows.
    fn end(&mut self, why: String) {
        log(&format!("browser netplay: ended: {why}"));
        self.phase = BrowserNetplayPhase::Error;
        self.message = why;
    }

    /// A player whose connection has ended, if any. This, and not the server's word, says
    /// that somebody left a match: the server only knows who still talks to the server.
    ///
    /// While connecting, a channel that is not there yet is no player who left.
    fn gone(&self) -> Option<u8> {
        let connecting = self.phase == BrowserNetplayPhase::Connecting;
        self.legs.iter().find_map(|(&slot, leg)| {
            let closed = leg.channel.as_ref().map_or(!connecting, |c| {
                matches!(
                    c.ready_state(),
                    web_sys::RtcDataChannelState::Closing | web_sys::RtcDataChannelState::Closed
                )
            });
            (closed || leg.has_failed()).then_some(slot)
        })
    }
}

/// The browser netplay driver.
///
/// Owned by the wasm `App`, driven once per rAF frame. Holds the signaling
/// socket alive for the session's lifetime (dropping it tears signaling down);
/// the per-peer connections live in [`Shared::legs`].
pub struct BrowserNetplay {
    shared: Rc<RefCell<Shared>>,
    identity: rustynes_netplay::SessionIdentity,
    /// The rollback session, once every data channel is open.
    session: Option<RollbackSession<IdentityGate<WebRtcTransport>>>,
    /// Since when the match stands still, if it does ([`Self::waits`]).
    stalled: Option<Instant>,
    /// Runs [`Shared::step`] while there is no session yet.
    timer: Option<StepTimer>,
    /// Whether a session has cleared the console's save RAM ([`Self::has_cleared_ram`]).
    cleared_ram: bool,
    config: SessionConfig,
    // Kept alive for the connection's lifetime (never read directly): dropping
    // the socket / closures would tear down signaling.
    keepalive_socket: Option<WebSocket>,
    keepalive_closures: Vec<Closure<dyn FnMut(JsValue)>>,
}

impl BrowserNetplay {
    /// A fresh, idle driver.
    #[must_use]
    pub fn new(identity: rustynes_netplay::SessionIdentity) -> Self {
        Self {
            shared: Rc::new(RefCell::new(Shared::default())),
            identity,
            session: None,
            stalled: None,
            timer: None,
            cleared_ram: false,
            config: SessionConfig::default(),
            keepalive_socket: None,
            keepalive_closures: Vec::new(),
        }
    }

    /// Whether this driver has cleared the console's save RAM for a session. A
    /// connection that failed before that has not touched the player's save, so
    /// the caller goes on saving it.
    #[must_use]
    pub const fn has_cleared_ram(&self) -> bool {
        self.cleared_ram
    }

    /// The current phase (for the HUD).
    #[must_use]
    pub fn phase(&self) -> BrowserNetplayPhase {
        self.shared.borrow().phase
    }

    /// `true` while connecting or in-game (so the produce path drives via
    /// [`tick`](Self::tick) instead of `run_frame`).
    #[must_use]
    pub fn is_active(&self) -> bool {
        !matches!(self.phase(), BrowserNetplayPhase::Idle)
    }

    /// v3.8.4 — this player's place (from 0) and the room's number of players, while a
    /// session runs. The server gives the place; what the player asked for in the lobby may
    /// have been another.
    #[must_use]
    pub fn seat(&self) -> Option<(u8, u8)> {
        let s = self.session.as_ref()?;
        Some((s.local_player(), s.num_players()))
    }

    /// v3.8.4 — whether the match has been standing still for a while, because another
    /// player's part has not come. A tab that is not in front plays nothing.
    #[must_use]
    pub fn waits(&self) -> bool {
        self.stalled
            .is_some_and(|since| since.elapsed() > STALL_SAID)
    }

    /// A copy of the latest status message.
    #[must_use]
    pub fn message(&self) -> String {
        self.shared.borrow().message.clone()
    }

    /// Set the number of players (2..=4) for the session. 3-4 players
    /// auto-enable the Four Score adapter in the session core and form a full
    /// WebRTC mesh (every peer connected to every other). Clamped into `2..=4`.
    pub fn set_num_players(&mut self, num_players: u8) {
        self.config.num_players = num_players.clamp(2, 4);
    }

    /// Begin a browser netplay session: open the WebSocket to `signaling_url`,
    /// join `room` (announcing the desired player count), and wire the N-peer
    /// WebRTC mesh handshake. The local player is the signaling slot.
    ///
    /// `ice_servers` is the STUN/TURN server URL list for each peer connection's
    /// `RtcConfiguration` (NAT traversal); pass the configured `[netplay]
    /// stun_servers`, or [`rustynes_netplay::DEFAULT_STUN_SERVERS`] for the public
    /// default. An empty list falls back to the public default.
    ///
    /// v3.4.0: `turn_credentials_url` is the hosted service's
    /// `/turn-credentials` endpoint when a hosted base is configured
    /// (`NetplayConfig::hosted_turn_url`), else `None`. With it, short-lived
    /// TURN credentials are fetched first and the room is joined only once
    /// they arrived (or the fetch failed or was refused, in which case the
    /// session continues with STUN only and the HUD message says why). With
    /// `None` nothing is fetched and the behaviour is the pre-v3.4.0 one.
    ///
    /// This kicks off the async handshake and returns immediately; progress is
    /// observed via [`phase`](Self::phase) and driven by [`tick`](Self::tick).
    ///
    /// # Errors
    ///
    /// Returns a `JsValue` if the WebSocket cannot be created.
    pub fn connect(
        &mut self,
        signaling_url: &str,
        room: &str,
        ice_servers: &[String],
        turn_credentials_url: Option<&str>,
    ) -> Result<(), JsValue> {
        if let Some(ws) = PARTING.take() {
            let _ = ws.close(); // the same room may be asked for again
        }
        let stun = configured_servers(ice_servers);
        let generation = {
            let mut s = self.shared.borrow_mut();
            s.generation = s.generation.wrapping_add(1);
            s.phase = BrowserNetplayPhase::Connecting;
            s.message = format!("connecting to {signaling_url} (room {room})");
            s.ice_servers.clone_from(&stun);
            s.ice_ready = turn_credentials_url.is_none();
            s.pending_join = None;
            s.max_players = self.config.num_players;
            s.generation
        };

        // The signaling WebSocket. Each peer-to-peer RtcPeerConnection is created
        // lazily during the handshake (in `handle_signal`).
        let ws = WebSocket::new(signaling_url)?;

        // Inbound signaling: drive the N-peer offer/answer/ICE state machine.
        let shared_for_msg = Rc::clone(&self.shared);
        let ws_for_msg = ws.clone();
        let on_message = Closure::<dyn FnMut(JsValue)>::wrap(Box::new(move |ev: JsValue| {
            let ev: MessageEvent = ev.unchecked_into();
            let Some(text) = ev.data().as_string() else {
                return;
            };
            let Some(msg) = SignalMessage::parse(&text) else {
                return;
            };
            handle_signal(&ws_for_msg, &shared_for_msg, msg);
        }));
        ws.set_onmessage(Some(on_message.as_ref().unchecked_ref()));

        // On open, announce ourselves to the room with the desired player count.
        let ws_for_open = ws.clone();
        let room_owned = room.to_string();
        // Rooms are matched by game; the configuration is compared in the
        // session's `Sync` handshake (v2.9.8), where a mismatch has a reason.
        let rom_hex_open = hex32(&self.identity.rom_hash);
        let max_players = self.config.num_players;
        let shared_for_open = Rc::clone(&self.shared);
        let on_open = Closure::<dyn FnMut(JsValue)>::wrap(Box::new(move |_ev: JsValue| {
            let join = SignalMessage::Join {
                room: room_owned.clone(),
                rom_hash: rom_hex_open.clone(),
                max_players,
            }
            .to_json();
            let mut s = shared_for_open.borrow_mut();
            if s.ice_ready {
                drop(s);
                let _ = ws_for_open.send_with_str(&join);
            } else {
                // The credential fetch below sends it when it completes.
                s.pending_join = Some(join);
            }
        }));
        ws.set_onopen(Some(on_open.as_ref().unchecked_ref()));

        // Surface a socket error / close as a terminal netplay error.
        let shared_for_err = Rc::clone(&self.shared);
        let on_error = Closure::<dyn FnMut(JsValue)>::wrap(Box::new(move |_ev: JsValue| {
            shared_for_err
                .borrow_mut()
                .signaling_failed("signaling socket error");
        }));
        ws.set_onerror(Some(on_error.as_ref().unchecked_ref()));
        // v3.8.3: a server that ends the connection makes no error, only this.
        let shared_for_close = Rc::clone(&self.shared);
        let on_close = Closure::<dyn FnMut(JsValue)>::wrap(Box::new(move |_ev: JsValue| {
            shared_for_close
                .borrow_mut()
                .signaling_failed("the signaling server closed the connection");
        }));
        ws.set_onclose(Some(on_close.as_ref().unchecked_ref()));

        // v3.4.0: fetch hosted TURN credentials, then release the held join.
        if let Some(url) = turn_credentials_url {
            let shared = Rc::clone(&self.shared);
            let ws_for_fetch = ws.clone();
            let url = url.to_string();
            wasm_bindgen_futures::spawn_local(async move {
                let result = fetch_hosted_ice(&url).await;
                let join = {
                    let mut s = shared.borrow_mut();
                    // The session this fetch was for has gone (`leave`, or a
                    // later `connect` on this driver): touch nothing, and
                    // above all do not send a join on its socket.
                    if s.generation != generation {
                        return;
                    }
                    match result {
                        Ok(ice) => {
                            // The configured STUN list first, then the hosted
                            // STUN + TURN servers.
                            s.ice_servers = stun.into_iter().chain(ice.ice_servers).collect();
                        }
                        Err(e) => {
                            log(&format!("rustynes: {e}"));
                            s.message = format!("{e}; continuing with STUN only");
                        }
                    }
                    s.ice_ready = true;
                    s.pending_join.take()
                };
                if let Some(join) = join {
                    let _ = ws_for_fetch.send_with_str(&join);
                }
            });
        }

        self.timer = start_timer(&self.shared, self.identity);

        // Keep everything alive.
        self.keepalive_closures
            .extend([on_message, on_open, on_error, on_close]);
        self.keepalive_socket = Some(ws);
        Ok(())
    }

    /// Per-frame hook, called from the wasm produce path in place of
    /// `run_frame` while [`is_active`](Self::is_active).
    ///
    /// - **Connecting**: begins the session once every other player is connected
    ///   and runs the same machine; otherwise produces nothing.
    /// - **`InGame`**: feeds `local_buttons` and advances the session.
    ///
    /// The caller must not run a frame of its own while [`Self::is_active`].
    ///
    /// Returns whether a frame ran (v3.8.4; before, every tick counted as one). A session
    /// that waits for another player runs none.
    pub fn tick(&mut self, nes: &mut Nes, local_buttons: Buttons) -> bool {
        match self.phase() {
            BrowserNetplayPhase::Idle | BrowserNetplayPhase::Error => false,
            BrowserNetplayPhase::Connecting => {
                self.shared.borrow_mut().step(self.identity);
                self.try_promote(nes);
                false
            }
            BrowserNetplayPhase::InGame => {
                let gone = self.shared.borrow().gone();
                if let Some(slot) = gone {
                    let why = format!("player {} left", slot + 1);
                    self.shared.borrow_mut().end(why);
                    return false;
                }
                let Some(session) = self.session.as_mut() else {
                    return false;
                };
                session.add_local_input(local_buttons);
                match session.advance(nes) {
                    Ok(outcome) => {
                        if outcome.produced_frame {
                            self.stalled = None;
                        } else {
                            self.stalled.get_or_insert_with(Instant::now);
                        }
                        outcome.produced_frame
                    }
                    Err(e) => {
                        self.shared.borrow_mut().end(describe_err(&e));
                        false
                    }
                }
            }
        }
    }

    /// Once every other player is connected and runs the same machine, start the session.
    fn try_promote(&mut self, nes: &mut Nes) {
        let (gate, slot, players) = {
            let mut s = self.shared.borrow_mut();
            if s.phase != BrowserNetplayPhase::Connecting || !s.agreed {
                return;
            }
            let Some((gate, _)) = s.gate.take() else {
                return;
            };
            (gate, s.slot, s.players())
        };
        // CRITICAL for cross-peer determinism: both peers were running the ROM
        // single-player (for a DIFFERENT number of frames each) before the
        // handshake completed, so their current state diverges. Power-cycle to
        // the deterministic cold-boot state (zeroed WRAM, fixed phase — the same
        // byte-identical power-on the determinism contract relies on) so the
        // rollback session's frame-0 checkpoint is identical on every peer.
        // Without this, the first checksum (frame == checksum_interval) trips a
        // desync immediately.
        //
        // v2.9.0: with cleared save RAM as well. A power cycle keeps battery
        // RAM since v2.9.0, and each peer's own save would differ (CodeRabbit
        // on #561). The caller has made sure the browser holds the player's
        // save, and lets its record go after this tick
        // (`App::produce_one_frame_browser_netplay`).
        self.cleared_ram = true;
        rustynes_core::power_on_for_movie(nes);
        let mut cfg = self.config;
        cfg.local_player = slot;
        cfg.num_players = players;
        self.session = Some(RollbackSession::new(cfg, gate, self.identity));
        self.shared.borrow_mut().phase = BrowserNetplayPhase::InGame;
        self.timer = None;
        log("browser netplay: mesh complete, session started");
    }

    /// Tear the session down and return to single-player.
    pub fn leave(&mut self) {
        self.session = None;
        self.stalled = None;
        let refused = {
            let mut s = self.shared.borrow_mut();
            let gate = s.gate.take().filter(|_| s.refused);
            gate.map(|(gate, _)| (gate, std::mem::take(&mut s.legs)))
        };
        self.timer = None;
        if let Some(ws) = self.keepalive_socket.take() {
            // Its handlers go with this session, and must not be called after.
            ws.set_onmessage(None);
            ws.set_onopen(None);
            ws.set_onerror(None);
            ws.set_onclose(None);
            if let Some((gate, legs)) = refused {
                PARTING.set(Some(ws.clone()));
                wasm_bindgen_futures::spawn_local(farewell(gate, legs, ws));
            } else {
                let _ = ws.close();
            }
        }
        self.keepalive_closures.clear();
        // Reset everything but the generation, which moves on so a fetch
        // started by the session just left cannot match the next one. Each leg closes its
        // connection as it goes.
        let mut s = self.shared.borrow_mut();
        let next = s.generation.wrapping_add(1);
        *s = Shared {
            generation: next,
            ..Shared::default()
        };
    }
}

/// The servers of the settings, without those that no browser takes.
fn configured_servers(entries: &[String]) -> Vec<IceServer> {
    let server = |url: &String| {
        let server = IceServer::from_entry(url);
        if server.is_none() {
            // Not the entry itself, which may have a credential in it.
            log("browser netplay: a relay of the list has no user, credential or host");
        }
        server
    };
    entries.iter().filter_map(server).collect()
}

thread_local! {
    /// The line to the server of an attempt that this player ended by refusing somebody. It is
    /// open for a moment longer ([`farewell`]), and keeps the place in the room. Each attempt
    /// has a driver of its own, so this is the page's.
    static PARTING: RefCell<Option<WebSocket>> = const { RefCell::new(None) };
}

/// This player has refused another one, and is gone. The other one hears for a moment longer
/// what this one runs, so that it can say the same, and not only that somebody left.
#[allow(clippy::future_not_send)] // one thread, as `fetch_hosted_ice`
async fn farewell(
    mut gate: IdentityGate<WebRtcTransport>,
    legs: BTreeMap<u8, PeerLeg>,
    ws: WebSocket,
) {
    for _ in 0..10 {
        gate.say_ours();
        let pause = js_sys::Promise::new(&mut |resolve, _| {
            let set = web_sys::window().map(|w| {
                w.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, STEP_MS)
            });
            if !matches!(set, Some(Ok(_))) {
                let _ = resolve.call0(&JsValue::UNDEFINED); // no pause, rather than no end
            }
        });
        let _ = JsFuture::from(pause).await;
    }
    drop((gate, legs));
    let _ = ws.close();
}

/// An interval of the page and its handler, which must not go before it.
struct StepTimer {
    id: i32,
    _step: Closure<dyn FnMut()>,
}

impl Drop for StepTimer {
    fn drop(&mut self) {
        if let Some(window) = web_sys::window() {
            window.clear_interval_with_handle(self.id);
        }
    }
}

/// What of connecting needs no console goes on without frames too.
fn start_timer(shared: &Rc<RefCell<Shared>>, identity: SessionIdentity) -> Option<StepTimer> {
    let shared = Rc::clone(shared);
    let step = Closure::<dyn FnMut()>::new(move || shared.borrow_mut().step(identity));
    let window = web_sys::window()?;
    let id = window
        .set_interval_with_callback_and_timeout_and_arguments_0(
            step.as_ref().unchecked_ref(),
            STEP_MS,
        )
        .ok()?;
    Some(StepTimer { id, _step: step })
}

/// Build an `RtcPeerConnection` with the configured STUN/TURN servers for ICE.
///
/// Each entry becomes one `RTCIceServer` (`urls`, plus `username` /
/// `credential` for a TURN server from the hosted service, v3.4.0); an empty
/// list falls back to [`rustynes_netplay::DEFAULT_STUN_SERVERS`]. A self-hosted
/// deployment can still pass its own `coturn` URLs via the `[netplay]
/// stun_servers` config.
fn new_peer_connection(servers: &[IceServer]) -> Result<RtcPeerConnection, JsValue> {
    let cfg = RtcConfiguration::new();
    let ice_servers = js_sys::Array::new();
    let default_servers: Vec<IceServer> = rustynes_netplay::DEFAULT_STUN_SERVERS
        .iter()
        .map(|s| IceServer::from_url(s))
        .collect();
    let list: &[IceServer] = if servers.is_empty() {
        &default_servers
    } else {
        servers
    };
    for s in list {
        let server = js_sys::Object::new();
        let urls = js_sys::Array::new();
        for u in &s.urls {
            urls.push(&JsValue::from_str(u));
        }
        js_sys::Reflect::set(&server, &JsValue::from_str("urls"), &urls)?;
        if let (Some(user), Some(cred)) = (&s.username, &s.credential) {
            js_sys::Reflect::set(
                &server,
                &JsValue::from_str("username"),
                &JsValue::from_str(user),
            )?;
            js_sys::Reflect::set(
                &server,
                &JsValue::from_str("credential"),
                &JsValue::from_str(cred),
            )?;
        }
        ice_servers.push(&server);
    }
    cfg.set_ice_servers(&ice_servers);
    RtcPeerConnection::new_with_configuration(&cfg)
}

/// How long the browser waits for the hosted TURN credentials, headers and
/// body together, before going ahead with STUN only (v3.4.0).
const HOSTED_ICE_TIMEOUT_MS: i32 = 5000;

/// `POST` `/turn-credentials` (empty body) with the page's `fetch`, giving up
/// after [`HOSTED_ICE_TIMEOUT_MS`]. The body is parsed by the same
/// [`rustynes_netplay::hosted::parse_turn_credentials`] the native client
/// uses (unit-tested there), refusals included: they carry a JSON body.
///
/// `POST`, not `GET`: the Worker refuses a `GET` (a third-party page can make
/// a browser send one with no `Origin`; `services/hosted/src/turn.ts`, "Why
/// POST only"). A body-less `POST` is still a CORS simple request, so it
/// needs no preflight.
///
/// One deadline covers the whole exchange: the same timer promise is raced
/// against the request (which resolves when the HEADERS arrive) and then
/// against `response.text()`, so a server that sends headers and stalls the
/// body still ends in `Transport("timed out")` and the held `join` goes out
/// with STUN only, instead of the session waiting in `Connecting` forever.
/// The abandoned fetch is left to finish or fail on its own; nothing reads it.
/// The timer is cleared whichever way the function returns.
///
/// `fetch` and `setTimeout` are reached through `js_sys::Reflect` on the
/// global object, which needs no extra `web-sys` features (and so adds
/// nothing to either wasm build's feature set).
// Always driven by `wasm_bindgen_futures::spawn_local` on the single browser
// thread, so the JS handles' non-`Send`-ness is irrelevant (the idiom of
// `wasm_idb.rs` / `wasm_cheevos.rs`).
#[allow(clippy::future_not_send)]
async fn fetch_hosted_ice(url: &str) -> Result<HostedIce, HostedIceError> {
    let transport = |what: &str| HostedIceError::Transport(what.to_string());
    let global = js_sys::global();
    let fetch: js_sys::Function = js_sys::Reflect::get(&global, &JsValue::from_str("fetch"))
        .ok()
        .and_then(|f| f.dyn_into().ok())
        .ok_or_else(|| transport("no fetch"))?;
    let set_timeout: js_sys::Function =
        js_sys::Reflect::get(&global, &JsValue::from_str("setTimeout"))
            .ok()
            .and_then(|f| f.dyn_into().ok())
            .ok_or_else(|| transport("no setTimeout"))?;
    let clear_timeout: Option<js_sys::Function> =
        js_sys::Reflect::get(&global, &JsValue::from_str("clearTimeout"))
            .ok()
            .and_then(|f| f.dyn_into().ok());
    let init = js_sys::Object::new();
    js_sys::Reflect::set(
        &init,
        &JsValue::from_str("method"),
        &JsValue::from_str("POST"),
    )
    .map_err(|_| transport("fetch did not start"))?;
    let request: js_sys::Promise = fetch
        .call2(&global, &JsValue::from_str(url), &init)
        .ok()
        .and_then(|p| p.dyn_into().ok())
        .ok_or_else(|| transport("fetch did not start"))?;
    // A promise that resolves to `undefined` after the timeout. Racing it
    // against the request, and then against the body read, bounds the whole
    // wait by the one deadline (a settled promise stays settled, so once the
    // timer has fired the second race resolves to `undefined` at once).
    let mut timer_id = JsValue::UNDEFINED;
    let timeout = js_sys::Promise::new(&mut |resolve, _reject| {
        if let Ok(id) = set_timeout.call2(&global, &resolve, &JsValue::from(HOSTED_ICE_TIMEOUT_MS))
        {
            timer_id = id;
        }
    });
    // v3.4.0 (Antigravity on #613): cancel the timer however this function
    // returns, so a fast answer does not leave it (and the resolve callback
    // it holds) alive for the full five seconds. Clearing a timer that has
    // already fired is a no-op.
    let _timer = ClearTimerOnDrop {
        global: global.clone(),
        clear: clear_timeout,
        id: timer_id,
    };
    let race = js_sys::Promise::race(&js_sys::Array::of2(&request, &timeout));
    let response = JsFuture::from(race)
        .await
        .map_err(|_| transport("network error"))?;
    if response.is_undefined() {
        return Err(transport("timed out"));
    }
    let text_fn: js_sys::Function = js_sys::Reflect::get(&response, &JsValue::from_str("text"))
        .ok()
        .and_then(|f| f.dyn_into().ok())
        .ok_or_else(|| transport("not a Response"))?;
    let text_promise: js_sys::Promise = text_fn
        .call0(&response)
        .ok()
        .and_then(|p| p.dyn_into().ok())
        .ok_or_else(|| transport("unreadable body"))?;
    let body_race = js_sys::Promise::race(&js_sys::Array::of2(&text_promise, &timeout));
    let body = JsFuture::from(body_race)
        .await
        .map_err(|_| transport("unreadable body"))?;
    if body.is_undefined() {
        return Err(transport("timed out"));
    }
    let body = body
        .as_string()
        .ok_or_else(|| transport("unreadable body"))?;
    rustynes_netplay::hosted::parse_turn_credentials(&body)
}

/// Calls `clearTimeout(id)` when dropped (see `fetch_hosted_ice`).
struct ClearTimerOnDrop {
    global: js_sys::Object,
    clear: Option<js_sys::Function>,
    id: JsValue,
}

impl Drop for ClearTimerOnDrop {
    fn drop(&mut self) {
        if let Some(clear) = &self.clear
            && !self.id.is_undefined()
        {
            let _ = clear.call1(&self.global, &self.id);
        }
    }
}

/// Drive the N-peer WebRTC mesh handshake in response to one inbound signaling
/// message.
///
/// - `Joined { slot, max_players }`: record our slot + room size.
/// - `PeerJoined { slot }`: a higher-slot peer joined — we offer to it (lower
///   slot offers to higher).
/// - `Offer { from, .. }`: a lower-slot peer offered to us — we answer.
/// - `Answer { from, .. }` / `Candidate { from, .. }`: feed the leg to peer
///   `from`.
fn handle_signal(ws: &WebSocket, shared: &Rc<RefCell<Shared>>, msg: SignalMessage) {
    if !shared.borrow().expects(&msg) {
        return;
    }
    match msg {
        SignalMessage::Joined { slot, max_players } => {
            shared.borrow_mut().take_place(slot, max_players);
        }
        SignalMessage::PeerJoined { slot: peer } => {
            // We are the existing (lower) peer: create the leg + offer to `peer`.
            offer_to_peer(ws, shared, peer);
        }
        SignalMessage::Offer {
            from: peer, sdp, ..
        } => {
            // A lower-slot peer offered to us: create the leg + answer.
            answer_to_peer(ws, shared, peer, sdp);
        }
        SignalMessage::Answer {
            from: peer, sdp, ..
        } => {
            let (pc, generation) = {
                let mut s = shared.borrow_mut();
                let generation = s.generation;
                let Some(leg) = s.legs.get_mut(&peer) else {
                    return;
                };
                leg.pairing = Pairing::Agreed; // now, and not when the browser has taken it
                (leg.pc.clone(), generation)
            };
            spawn_set_remote_answer(pc, shared, generation, peer, sdp);
        }
        SignalMessage::Candidate {
            from: peer,
            candidate,
            sdp_mid,
            sdp_m_line_index,
            ..
        } => {
            let candidate = Candidate {
                text: candidate,
                sdp_mid,
                m_line: sdp_m_line_index,
            };
            let mut s = shared.borrow_mut();
            let described = s.legs.get(&peer).filter(|l| l.described);
            if let Some(pc) = described.map(|l| l.pc.clone()) {
                add_ice_candidate(&pc, &candidate);
            } else {
                let early = s.early.entry(peer).or_default();
                if early.len() < MAX_EARLY_CANDIDATES {
                    early.push(candidate);
                }
            }
        }
        SignalMessage::PeerLeft { slot } => {
            shared.borrow_mut().end(format!("player {} left", slot + 1));
        }
        SignalMessage::Error { reason } => {
            shared.borrow_mut().end(reason);
        }
        // v2.2.0 "Capstone": a `QuickMatch` reply. Identical to `Joined` for the
        // WebRTC pairing that follows (record our slot + room size); the extra
        // `room` code is surfaced so the matchmade user can see / share it.
        SignalMessage::Matched {
            room,
            slot,
            max_players,
        } => {
            let mut s = shared.borrow_mut();
            s.message = format!("matched into room {room}");
            s.take_place(slot, max_players);
        }
        // v2.2.0 "Capstone": the lobby directory reply. The browser lobby-browse
        // UI is not wired yet, so record the open-room count for display; the
        // codes are reachable via a subsequent `Join`.
        SignalMessage::RoomList { rooms } => {
            let mut s = shared.borrow_mut();
            s.message = format!("{} open room(s)", rooms.len());
        }
        // Client->server message types are never inbound to a client:
        // `Join` / `ListRooms` / `QuickMatch` (requests we send), and
        // `PublicAddr` (the native-UDP mobile rendezvous; the browser SDP/ICE
        // path does not use it).
        SignalMessage::Join { .. }
        | SignalMessage::ListRooms { .. }
        | SignalMessage::QuickMatch { .. }
        | SignalMessage::PublicAddr { .. } => {}
    }
}

/// Create the peer connection to `peer`, wiring its ICE trickle to
/// the signaling relay with the `{ from: our_slot, to: peer }` routing.
fn new_leg(
    ws: &WebSocket,
    shared: &Rc<RefCell<Shared>>,
    peer: u8,
    pairing: Pairing,
) -> Option<RtcPeerConnection> {
    let (ice_servers, our_slot) = {
        let s = shared.borrow();
        (s.ice_servers.clone(), s.slot)
    };
    let Ok(pc) = new_peer_connection(&ice_servers) else {
        let why = "the browser made no peer connection";
        shared.borrow_mut().end(why.to_string());
        return None;
    };

    // Trickle our ICE candidates to `peer` through the relay.
    let ws_ice = ws.clone();
    let on_ice = Closure::<dyn FnMut(JsValue)>::wrap(Box::new(move |ev: JsValue| {
        let ev: RtcPeerConnectionIceEvent = ev.unchecked_into();
        if let Some(cand) = ev.candidate() {
            let msg = SignalMessage::Candidate {
                from: our_slot,
                to: peer,
                candidate: cand.candidate(),
                sdp_mid: cand.sdp_mid().unwrap_or_default(),
                sdp_m_line_index: u32::from(cand.sdp_m_line_index().unwrap_or(0)),
            };
            let _ = ws_ice.send_with_str(&msg.to_json());
        }
    }));
    pc.set_onicecandidate(Some(on_ice.as_ref().unchecked_ref()));

    shared.borrow_mut().legs.insert(
        peer,
        PeerLeg {
            pc: pc.clone(),
            channel: None,
            link: None,
            since: Instant::now(),
            pairing,
            described: false,
            handlers: vec![on_ice],
            wired: None,
        },
    );
    Some(pc)
}

/// Lower-slot side of a pair: create a data channel to `peer` + send an offer.
fn offer_to_peer(ws: &WebSocket, shared: &Rc<RefCell<Shared>>, peer: u8) {
    let Some(pc) = new_leg(ws, shared, peer, Pairing::Offered) else {
        return;
    };
    let channel = create_unreliable_channel(&pc);
    wire_channel_open(&channel, shared, peer);
    spawn_offer(pc, ws.clone(), Rc::clone(shared), peer);
}

/// Higher-slot side of a pair: adopt the remote data channel + send an answer.
fn answer_to_peer(ws: &WebSocket, shared: &Rc<RefCell<Shared>>, peer: u8, offer_sdp: String) {
    let Some(pc) = new_leg(ws, shared, peer, Pairing::Agreed) else {
        return;
    };
    wire_ondatachannel(&pc, shared, peer);
    spawn_answer(pc, ws.clone(), Rc::clone(shared), peer, offer_sdp);
}

/// Create an unreliable + unordered data channel (matching UDP semantics the
/// rollback protocol tolerates).
fn create_unreliable_channel(pc: &RtcPeerConnection) -> RtcDataChannel {
    let init = RtcDataChannelInit::new();
    init.set_ordered(false);
    init.set_max_retransmits(0);
    pc.create_data_channel_with_data_channel_dict("rustynes-netplay", &init)
}

/// Install the `onopen` handler that stashes the open channel into the leg for
/// `peer`, and begin to receive.
fn wire_channel_open(channel: &RtcDataChannel, shared: &Rc<RefCell<Shared>>, peer: u8) {
    let weak = Rc::downgrade(shared);
    let generation = shared.borrow().generation;
    let chan = channel.clone();
    let on_open = Closure::<dyn FnMut(JsValue)>::wrap(Box::new(move |_ev: JsValue| {
        let Some(shared) = weak.upgrade() else {
            return;
        };
        let mut s = shared.borrow_mut();
        if s.generation == generation
            && let Some(leg) = s.legs.get_mut(&peer)
        {
            leg.channel = Some(chan.clone());
        }
    }));
    channel.set_onopen(Some(on_open.as_ref().unchecked_ref()));
    if let Some(leg) = shared.borrow_mut().legs.get_mut(&peer) {
        // Nothing would be told of one that is open already.
        if channel.ready_state() == web_sys::RtcDataChannelState::Open {
            leg.channel = Some(channel.clone());
        }
        leg.link = Some(WebRtcTransport::new(channel.clone()));
        leg.wired = Some(channel.clone());
        leg.handlers.push(on_open);
    }
}

/// The answerer's `ondatachannel`: the remote peer created the channel, so we
/// adopt it for the leg to `peer` when it arrives. One is what a player has.
fn wire_ondatachannel(pc: &RtcPeerConnection, shared: &Rc<RefCell<Shared>>, peer: u8) {
    let weak = Rc::downgrade(shared);
    let generation = shared.borrow().generation;
    let on_dc = Closure::<dyn FnMut(JsValue)>::wrap(Box::new(move |ev: JsValue| {
        let ev: web_sys::RtcDataChannelEvent = ev.unchecked_into();
        let Some(shared) = weak.upgrade() else {
            return;
        };
        // Of this attempt: the legs of a refused one stay for a moment ([`farewell`]).
        let first = {
            let s = shared.borrow();
            let leg = s.legs.get(&peer).filter(|_| s.generation == generation);
            leg.is_some_and(|l| l.wired.is_none())
        };
        if first {
            wire_channel_open(&ev.channel(), &shared, peer);
        }
    }));
    pc.set_ondatachannel(Some(on_dc.as_ref().unchecked_ref()));
    if let Some(leg) = shared.borrow_mut().legs.get_mut(&peer) {
        leg.handlers.push(on_dc);
    }
}

/// Run `steps` of connecting to `peer`. One that the browser refuses ends the attempt, with
/// a message (v3.8.4); until then it waited for ever.
fn negotiate(
    shared: Rc<RefCell<Shared>>,
    peer: u8,
    steps: impl Future<Output = Result<(), &'static str>> + 'static,
) {
    let generation = shared.borrow().generation;
    wasm_bindgen_futures::spawn_local(async move {
        if let Err(what) = steps.await {
            shared
                .borrow_mut()
                .negotiation_failed(generation, peer, what);
        }
    });
}

/// Set `sdp` as this side's description.
#[allow(clippy::future_not_send)] // one thread, as `fetch_hosted_ice`
async fn describe_ourselves(
    pc: &RtcPeerConnection,
    kind: RtcSdpType,
    sdp: &str,
) -> Result<(), &'static str> {
    let desc = RtcSessionDescriptionInit::new(kind);
    desc.set_sdp(sdp);
    let set = JsFuture::from(pc.set_local_description(&desc)).await;
    set.map(|_| ())
        .map_err(|_| "this browser does not take its own description")
}

/// Set the other side's description, and add the candidates that came before it.
#[allow(clippy::future_not_send)] // one thread, as `fetch_hosted_ice`
async fn describe_peer(
    pc: &RtcPeerConnection,
    shared: &Rc<RefCell<Shared>>,
    generation: u64,
    peer: u8,
    kind: RtcSdpType,
    sdp: &str,
) -> Result<(), &'static str> {
    let desc = RtcSessionDescriptionInit::new(kind);
    desc.set_sdp(sdp);
    let set = JsFuture::from(pc.set_remote_description(&desc)).await;
    set.map_err(|_| "this browser does not take the other one's description")?;
    let early = {
        let mut s = shared.borrow_mut();
        if s.generation != generation {
            return Ok(());
        }
        if let Some(leg) = s.legs.get_mut(&peer) {
            leg.described = true;
        }
        s.early.remove(&peer).unwrap_or_default()
    };
    for candidate in &early {
        add_ice_candidate(pc, candidate);
    }
    Ok(())
}

/// Lower slot: `createOffer` -> `setLocalDescription` -> send the offer SDP to
/// `peer` (with `{ from: our_slot, to: peer }` routing).
fn spawn_offer(pc: RtcPeerConnection, ws: WebSocket, shared: Rc<RefCell<Shared>>, peer: u8) {
    let from = shared.borrow().slot;
    negotiate(shared, peer, async move {
        let offer = JsFuture::from(pc.create_offer()).await;
        let sdp = sdp_of(&offer.map_err(|_| "this browser makes no offer")?);
        describe_ourselves(&pc, RtcSdpType::Offer, &sdp).await?;
        let offer = SignalMessage::Offer {
            from,
            to: peer,
            sdp,
        };
        // A socket that is closed says so itself.
        let _ = ws.send_with_str(&offer.to_json());
        Ok(())
    });
}

/// Higher slot: on an inbound offer from `peer`, `setRemoteDescription` ->
/// `createAnswer` -> `setLocalDescription` -> send the answer SDP back.
fn spawn_answer(
    pc: RtcPeerConnection,
    ws: WebSocket,
    shared: Rc<RefCell<Shared>>,
    peer: u8,
    offer_sdp: String,
) {
    let (from, generation) = {
        let s = shared.borrow();
        (s.slot, s.generation)
    };
    let of = Rc::clone(&shared);
    negotiate(shared, peer, async move {
        let offer = RtcSdpType::Offer;
        describe_peer(&pc, &of, generation, peer, offer, &offer_sdp).await?;
        let answer = JsFuture::from(pc.create_answer()).await;
        let sdp = sdp_of(&answer.map_err(|_| "this browser makes no answer")?);
        describe_ourselves(&pc, RtcSdpType::Answer, &sdp).await?;
        let answer = SignalMessage::Answer {
            from,
            to: peer,
            sdp,
        };
        let _ = ws.send_with_str(&answer.to_json());
        Ok(())
    });
}

/// Lower slot: on the inbound answer, `setRemoteDescription`.
fn spawn_set_remote_answer(
    pc: RtcPeerConnection,
    shared: &Rc<RefCell<Shared>>,
    generation: u64,
    peer: u8,
    answer_sdp: String,
) {
    let of = Rc::clone(shared);
    negotiate(Rc::clone(shared), peer, async move {
        let answer = RtcSdpType::Answer;
        describe_peer(&pc, &of, generation, peer, answer, &answer_sdp).await
    });
}

/// Feed one trickled ICE candidate to the peer connection. One that the browser does not
/// take is no end: it is one way of several, and that none is left says the connection.
fn add_ice_candidate(pc: &RtcPeerConnection, one: &Candidate) {
    let init = RtcIceCandidateInit::new(&one.text);
    if !one.sdp_mid.is_empty() {
        init.set_sdp_mid(Some(&one.sdp_mid));
    }
    init.set_sdp_m_line_index(Some(u16::try_from(one.m_line).unwrap_or(0)));
    let Ok(cand) = RtcIceCandidate::new(&init) else {
        log("browser netplay: a candidate that is none");
        return;
    };
    let promise = pc.add_ice_candidate_with_opt_rtc_ice_candidate(Some(&cand));
    wasm_bindgen_futures::spawn_local(async move {
        if JsFuture::from(promise).await.is_err() {
            log("browser netplay: the browser did not take a candidate");
        }
    });
}

/// Pull the `sdp` string out of an `RtcSessionDescription`-shaped `JsValue`.
fn sdp_of(desc: &JsValue) -> String {
    js_sys::Reflect::get(desc, &JsValue::from_str("sdp"))
        .ok()
        .and_then(|v| v.as_string())
        .unwrap_or_default()
}

/// Lowercase-hex a 32-byte ROM hash for the signaling `rom_hash` field.
fn hex32(bytes: &[u8; 32]) -> String {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(64);
    for b in bytes {
        let _ = write!(s, "{b:02x}");
    }
    s
}

/// Map a [`NetplayError`] to a HUD message.
fn describe_err(e: &NetplayError) -> String {
    match e {
        NetplayError::Desync {
            frame,
            same_framebuffer,
            ..
        } => format!(
            "desync at frame {frame} ({})",
            if *same_framebuffer {
                "timing/cycle — same picture"
            } else {
                "state — picture differs"
            }
        ),
        NetplayError::RomMismatch => "rom mismatch".to_string(),
        NetplayError::ConfigMismatch | NetplayError::EmulatorMismatch { .. } => e.to_string(),
        other => format!("netplay error: {other}"),
    }
}
