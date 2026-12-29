//! Stage 2: a real UDP [`Transport`] plus the direct host/join connection
//! layer (handshake, liveness).
//!
//! # What this adds over Stage 1
//!
//! Stage 1's [`RollbackSession`](crate::session::RollbackSession) is fully
//! transport-agnostic: it only ever [`send`](Transport::send)s and
//! [`poll`](Transport::poll)s [`NetMessage`]s. This module supplies:
//!
//! - [`UdpTransport`] — a [`Transport`] backed by a non-blocking
//!   [`UdpSocket`]. `send` serializes with [`NetMessage::to_bytes`] and
//!   `send_to`s the remote peer; `poll` drains every pending datagram,
//!   parsing each with [`NetMessage::from_bytes`] and **silently dropping any
//!   malformed, truncated, or foreign-version packet** — UDP is hostile input
//!   and the transport never panics on a bad datagram. Per-poll work is capped
//!   so a flood cannot spin the loop unbounded. The remote may be **unknown**
//!   at construction (host "listen" mode); until it is learned, `send` is a
//!   silent no-op and [`poll`](Transport::poll) reports each datagram's source
//!   so the connection can adopt it.
//! - [`NetplayConnection`] — a small host/join state machine that owns a
//!   `UdpTransport`, performs the [`NetMessage::Sync`] handshake (both sides
//!   exchange + confirm a matching magic and an identical [`SessionIdentity`]:
//!   the same ROM AND, since v2.9.8, the same machine configuration), and tracks
//!   the [`ConnectionState`]. There is no matchmaking — the joiner dials the
//!   host's `IP:port` via [`connect`](NetplayConnection::connect); the host can
//!   instead [`host`](NetplayConnection::host) WITHOUT a known remote and
//!   **adopt** the joiner's address from the first valid `Sync`.
//! - A periodic `Quality` message as a sign of life. (Until v3.8.2 this layer also
//!   gave a "ping" from it, the time from sending ours to the arrival of the peer's
//!   next. Nothing answers a `Quality`, so that was not a round trip, and a match
//!   began before the first was sent.)
//!
//! # Determinism boundary
//!
//! [`std::time::Instant`] / wall-clock and OS-level socket randomness live
//! **only** here, on the host side. The [`RollbackSession`] and its inputs stay
//! seeded and deterministic — nothing in this module is fed into the rollback
//! re-simulation. The connection measures RTT and frame advantage and hands
//! them to the caller as plain numbers; how (or whether) the caller uses them
//! does not perturb the byte-identical replay.
//!
//! [`RollbackSession`]: crate::session::RollbackSession
//! [`NetMessage::to_bytes`]: crate::message::NetMessage::to_bytes
//! [`NetMessage::from_bytes`]: crate::message::NetMessage::from_bytes

use std::io;
use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use crate::auth::{DatagramAuth, KeyShare, Refusal, fresh_key_share};
use crate::message::{IdentityMismatch, KEY_SHARE_LEN, NetMessage, SessionIdentity, SyncVerdict};
use crate::relay::RelayUdpSocket;
use crate::transport::Transport;

/// Largest datagram we will ever read. The longest [`NetMessage`] encoding is
/// the 37-byte `Sync` (1 tag + 4 magic + 32 hash); 1500 covers a standard MTU
/// with generous headroom for any future variant or batched payload, and
/// bounds the per-datagram receive buffer.
const RECV_BUF_LEN: usize = 1500;

/// Maximum datagrams drained in a single [`UdpTransport::poll`]. UDP is
/// hostile input: a peer (or an attacker) could flood the socket, so we cap
/// the per-poll drain to keep one frame's work bounded. Anything still queued
/// is read on the next poll. 1024 is far above the handful of messages a
/// well-behaved peer sends per frame.
const MAX_DATAGRAMS_PER_POLL: usize = 1024;

/// The shortest interval between two re-sends of the handshake `Sync` by a
/// sealed transport (see [`UdpTransport::enable_auth`]). Answering every
/// straggler would let a spoofer make this peer send one datagram per
/// datagram received; ten a second is plenty for a peer whose handshake reply
/// was lost.
const HANDSHAKE_REPLY_INTERVAL: Duration = Duration::from_millis(100);

/// How many copies of its one refusal a connection sends ([`NetMessage::refusal`]).
pub(crate) const REFUSAL_COPIES: usize = 3;

/// v3.4.0 (protocol 9, ADR 0046) — `true` if `a` and `b` name the same peer,
/// treating an IPv4 address and its IPv4-mapped IPv6 form as one (a dual-stack
/// socket reports either). The handshake uses it to take the peer's key share
/// only from the adopted peer.
pub(crate) fn same_peer(a: SocketAddr, b: SocketAddr) -> bool {
    a.port() == b.port() && a.ip().to_canonical() == b.ip().to_canonical()
}

/// The [`DisconnectReason`] for a handshake refused over `m`.
const fn refusal_reason(m: IdentityMismatch) -> DisconnectReason {
    match m {
        IdentityMismatch::Emulator { ours, theirs } => {
            DisconnectReason::EmulatorMismatch { ours, theirs }
        }
        IdentityMismatch::Rom => DisconnectReason::RomMismatch,
        IdentityMismatch::Config => DisconnectReason::ConfigMismatch,
    }
}

/// The sealing state of an authenticated [`UdpTransport`] (v3.4.0).
#[derive(Debug)]
struct Sealed {
    auth: DatagramAuth,
    /// Our own unsealed handshake `Sync`, re-sent to the peer while it is
    /// evidently still handshaking.
    handshake_reply: Vec<u8>,
    last_reply: Option<Instant>,
    ping: crate::ping::Ping,
}

/// The datagram backend a [`UdpTransport`] rides on. Either a plain
/// [`UdpSocket`] (the direct / hole-punched path) or a [`RelayUdpSocket`] (the
/// symmetric-NAT TURN-relay fallback). This is the **socket-source-agnostic**
/// abstraction that lets the SAME `UdpTransport` — and therefore the same
/// [`RollbackSession`](crate::session::RollbackSession) — run over either path
/// with no new transport type and no second session generic (v1.8.7).
///
/// `Direct` does plain `send_to(peer)` / `recv_from`; `Relayed` wraps each
/// outgoing datagram in a TURN Send Indication to the peer's *relayed* address
/// and unwraps inbound Data Indications, all internal to
/// [`RelayUdpSocket`]. Both are non-blocking, so dispatch is uniform.
#[derive(Debug)]
enum SocketKind {
    /// The direct / hole-punched path: a plain non-blocking UDP socket.
    Direct(UdpSocket),
    /// The symmetric-NAT fallback: gameplay framed through a TURN relay.
    Relayed(RelayUdpSocket),
}

/// A [`Transport`] over a non-blocking datagram socket talking to a single
/// remote peer that may be learned after construction.
///
/// The socket is either a direct [`UdpSocket`] or a TURN [`RelayUdpSocket`]
/// (chosen at construction); both present the same plain peer-addressed
/// datagram surface, so the transport — and the session above it — is identical
/// on either path.
///
/// `send` encodes via [`NetMessage::to_bytes`] and sends to the remote;
/// `poll` drains all pending datagrams (until `WouldBlock`), decoding each with
/// [`NetMessage::from_bytes`] and dropping anything that fails to parse. The
/// socket is non-blocking, so neither call ever blocks.
///
/// The remote may be **unknown** at construction: a host that "listens" binds
/// a port without knowing who will dial it. While `remote` is `None`, `send`
/// is a silent no-op (there is nowhere to send yet) and the connection adopts
/// the first valid peer via [`set_remote`](Self::set_remote). Once set, the
/// remote is fixed — later packets from a third party are still readable via
/// `poll` (the connection guards against hijack) but `send` only ever targets
/// the adopted peer.
///
/// This is host-side, non-deterministic I/O — it is deliberately **not** used
/// by the determinism harness, which keeps [`crate::MemoryTransport`].
#[derive(Debug)]
pub struct UdpTransport {
    socket: SocketKind,
    /// The peer we send to. `None` in host-listen mode until the first valid
    /// `Sync` is adopted via [`set_remote`](Self::set_remote). On the relay
    /// path this is the peer's **relayed** transport address.
    remote: Option<SocketAddr>,
    /// Count of datagrams that failed to parse (malformed / truncated /
    /// foreign-version) since construction. Exposed for diagnostics; never
    /// affects behaviour.
    dropped_invalid: u64,
    /// v3.4.0 — the datagram key, once the handshake has derived it. While
    /// `None` the transport carries plain `NetMessage` bytes (the handshake
    /// itself, a spectator, a test).
    sealed: Option<Box<Sealed>>,
    /// Datagrams a sealed transport refused (unsealed, forged, replayed).
    refused: u64,
    /// Times a sealed transport followed the peer to a new source address.
    roamed: u64,
}

impl UdpTransport {
    /// Wrap an already-bound socket and fix its remote peer. The socket is set
    /// non-blocking. Most callers should use [`NetplayConnection::connect`]
    /// instead, which also performs the handshake.
    ///
    /// # Errors
    ///
    /// Returns any error from setting the socket non-blocking.
    pub fn from_socket(socket: UdpSocket, remote: SocketAddr) -> io::Result<Self> {
        Self::from_socket_opt(socket, Some(remote))
    }

    /// Wrap an already-bound socket with an optional remote. `None` means
    /// host-listen mode: `send` is a no-op until [`set_remote`](Self::set_remote)
    /// adopts the first peer. The socket is set non-blocking.
    ///
    /// # Errors
    ///
    /// Returns any error from setting the socket non-blocking.
    pub fn from_socket_opt(socket: UdpSocket, remote: Option<SocketAddr>) -> io::Result<Self> {
        socket.set_nonblocking(true)?;
        Ok(Self {
            socket: SocketKind::Direct(socket),
            remote,
            dropped_invalid: 0,
            sealed: None,
            refused: 0,
            roamed: 0,
        })
    }

    /// Wrap an allocated TURN [`RelayUdpSocket`] and fix the peer's **relayed**
    /// transport address (the address the peer's own TURN allocation listens
    /// on, exchanged over signaling). Every datagram then rides the relay, but
    /// the transport surface is identical to the direct path, so the same
    /// [`RollbackSession`](crate::session::RollbackSession) drives it — this is
    /// the symmetric-NAT fallback hand-off (v1.8.7). The underlying socket is
    /// set non-blocking.
    ///
    /// # Errors
    ///
    /// Returns any error from setting the underlying socket non-blocking.
    pub fn from_relay(relay: RelayUdpSocket, peer_relayed: SocketAddr) -> io::Result<Self> {
        relay.socket().set_nonblocking(true)?;
        Ok(Self {
            socket: SocketKind::Relayed(relay),
            remote: Some(peer_relayed),
            dropped_invalid: 0,
            sealed: None,
            refused: 0,
            roamed: 0,
        })
    }

    /// Bind a fresh non-blocking socket to `local` and fix its `remote` peer.
    ///
    /// # Errors
    ///
    /// Returns any bind or socket-configuration error.
    pub fn bind(local: SocketAddr, remote: SocketAddr) -> io::Result<Self> {
        let socket = UdpSocket::bind(local)?;
        Self::from_socket(socket, remote)
    }

    /// Bind a fresh non-blocking socket to `local` with NO remote yet (host
    /// "listen" mode). The remote is adopted later from the first valid `Sync`
    /// via [`set_remote`](Self::set_remote); until then `send` is a no-op.
    ///
    /// # Errors
    ///
    /// Returns any bind or socket-configuration error.
    pub fn bind_listening(local: SocketAddr) -> io::Result<Self> {
        let socket = UdpSocket::bind(local)?;
        Self::from_socket_opt(socket, None)
    }

    /// The local address the socket is bound to (resolves an ephemeral
    /// `:0` port to the concrete one the OS picked). On the relay path this is
    /// the local UDP port the relay traffic flows over (NOT the relayed
    /// transport address peers send to).
    ///
    /// # Errors
    ///
    /// Returns any error from the underlying `local_addr` call.
    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        match &self.socket {
            SocketKind::Direct(s) => s.local_addr(),
            SocketKind::Relayed(r) => r.socket().local_addr(),
        }
    }

    /// `true` if this transport rides a TURN relay (the symmetric-NAT
    /// fallback) rather than a direct / hole-punched socket. Surfaced so the
    /// frontend can report "relayed" in its connection status.
    #[must_use]
    pub const fn is_relayed(&self) -> bool {
        matches!(self.socket, SocketKind::Relayed(_))
    }

    /// The remote peer address, once known. `None` in host-listen mode before
    /// the first peer is adopted.
    #[must_use]
    pub const fn remote_addr(&self) -> Option<SocketAddr> {
        self.remote
    }

    /// Adopt `remote` as the peer IF none is set yet (host-listen mode learning
    /// its joiner from the first valid `Sync`). Returns `true` if it was
    /// adopted, `false` if a remote was already bound (later packets from a
    /// different source must NOT hijack an established session).
    pub const fn set_remote(&mut self, remote: SocketAddr) -> bool {
        if self.remote.is_none() {
            self.remote = Some(remote);
            true
        } else {
            false
        }
    }

    /// Total datagrams dropped for being malformed / truncated / foreign
    /// version. Diagnostic only.
    #[must_use]
    pub const fn dropped_invalid(&self) -> u64 {
        self.dropped_invalid
    }

    /// v3.4.0 (protocol 9, ADR 0046) — seal every datagram from now on, and
    /// open every one received, with `auth`. Called by [`NetplayConnection`]
    /// the moment its handshake derives the key; a caller that builds its own
    /// transport and handshake does the same.
    ///
    /// Once sealed, a datagram that does not open is refused before it is
    /// parsed, whatever its source, so a third party cannot put a message into
    /// the session, and one that opens is accepted from any source: if it
    /// comes from a new address the transport follows the peer there (on the
    /// direct path), which is what keeps a session alive across a NAT
    /// rebinding. The one unsealed datagram still answered is a `Sync` from
    /// the peer's address: the peer has not finished its handshake (our reply
    /// was lost), so `handshake_reply`, our own unsealed `Sync`, is re-sent to
    /// the peer at most every 100 ms. It is never parsed and never reaches the
    /// session.
    pub fn enable_auth(&mut self, auth: DatagramAuth, handshake_reply: Vec<u8>) {
        self.sealed = Some(Box::new(Sealed {
            auth,
            handshake_reply,
            last_reply: None,
            ping: crate::ping::Ping::new(1),
        }));
    }

    /// `true` once [`Self::enable_auth`] has sealed the transport.
    #[must_use]
    pub const fn is_sealed(&self) -> bool {
        self.sealed.is_some()
    }

    /// Datagrams a sealed transport refused: unsealed, forged, replayed or
    /// from an unknown sender. Diagnostic only.
    #[must_use]
    pub const fn refused_datagrams(&self) -> u64 {
        self.refused
    }

    /// Times a sealed transport followed the peer to a new source address
    /// (a NAT rebinding). Diagnostic only.
    #[must_use]
    pub const fn roamed(&self) -> u64 {
        self.roamed
    }

    /// Send raw bytes to the peer, over whichever socket this transport has.
    fn send_raw(&mut self, bytes: &[u8]) {
        if let Some(remote) = self.remote {
            self.send_raw_to(bytes, remote);
        }
    }

    /// Send raw bytes to `remote`, adopted or not.
    fn send_raw_to(&mut self, bytes: &[u8], remote: SocketAddr) {
        match &mut self.socket {
            SocketKind::Direct(s) => {
                let _ = s.send_to(bytes, remote);
            }
            SocketKind::Relayed(r) => {
                let _ = r.send_to(bytes, remote);
            }
        }
    }

    /// Turn one received datagram into a message, if it is one: decoded as is
    /// while unsealed, opened and then decoded once sealed.
    fn accept_datagram(&mut self, data: &[u8], from: SocketAddr) -> Option<NetMessage> {
        let Some(sealed) = self.sealed.as_mut() else {
            let msg = NetMessage::from_bytes(data);
            if msg.is_none() {
                self.dropped_invalid = self.dropped_invalid.saturating_add(1);
            }
            return msg;
        };
        match sealed.auth.open(data) {
            Ok((_sender, payload)) => {
                let ping = sealed.ping.hear(0, payload, Instant::now());
                let msg = NetMessage::from_bytes(payload);
                if msg.is_none() && ping.is_none() {
                    self.dropped_invalid = self.dropped_invalid.saturating_add(1);
                    return None;
                }
                // Genuine and new: follow the peer if its address changed. On
                // the relay path the address is the peer's relayed one, which
                // the TURN permission pins, so it is never re-pointed.
                if matches!(self.socket, SocketKind::Direct(_))
                    && self.remote.is_some_and(|r| !same_peer(r, from))
                {
                    self.remote = Some(from);
                    self.roamed = self.roamed.saturating_add(1);
                }
                if let Some(Some(answer)) = ping {
                    let answer = sealed.auth.seal(&answer);
                    self.send_raw(&answer);
                }
                msg
            }
            Err(why) => {
                self.refused = self.refused.saturating_add(1);
                let now = Instant::now();
                if why == Refusal::Unsealed
                    // A whole `Sync` (any protocol's, which decodes to name
                    // its mismatch), not just its tag byte: a truncated
                    // `[0x02]` gets no reply (Antigravity on #613).
                    && matches!(NetMessage::from_bytes(data), Some(NetMessage::Sync { .. }))
                    && self.remote.is_some_and(|r| same_peer(r, from))
                    && sealed.last_reply.is_none_or(|t| {
                        now.saturating_duration_since(t) >= HANDSHAKE_REPLY_INTERVAL
                    })
                {
                    sealed.last_reply = Some(now);
                    let reply = sealed.handshake_reply.clone();
                    self.send_raw(&reply);
                }
                None
            }
        }
    }

    /// Drain all pending datagrams, returning each decoded [`NetMessage`]
    /// paired with the source [`SocketAddr`] it arrived from. Malformed /
    /// truncated / foreign-version datagrams are dropped (and counted), never
    /// surfaced or panicked on. Per-poll work is capped. This is the
    /// source-aware primitive [`poll`](Transport::poll) is built on, and the
    /// one the connection uses to ADOPT a peer in host-listen mode.
    fn poll_with_source(&mut self) -> Vec<(NetMessage, SocketAddr)> {
        if let Some(sealed) = self.sealed.as_mut()
            && let Some(ask) = sealed.ping.ask(Instant::now())
        {
            let ask = sealed.auth.seal(&ask);
            self.send_raw(&ask);
        }
        let mut out = Vec::new();
        let mut buf = [0u8; RECV_BUF_LEN];
        for _ in 0..MAX_DATAGRAMS_PER_POLL {
            // Read one datagram, dispatching over the socket source. Both arms
            // map to the same three outcomes: a decoded `(len, from)`, "stray —
            // keep draining", or "empty / fatal — stop".
            let recv = match &self.socket {
                SocketKind::Direct(s) => match s.recv_from(&mut buf) {
                    Ok((len, from)) => RecvStep::Got(len, from),
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => RecvStep::Empty,
                    // Windows surfaces an ICMP port-unreachable for a prior
                    // send_to as a ConnectionReset on the *next* recv. It is
                    // not fatal and not tied to a specific inbound datagram —
                    // keep draining; the peer may simply not be listening yet.
                    Err(e) if e.kind() == io::ErrorKind::ConnectionReset => RecvStep::Stray,
                    Err(_) => RecvStep::Empty,
                },
                SocketKind::Relayed(r) => match r.recv_step(&mut buf) {
                    Ok(Some((len, from))) => RecvStep::Got(len, from),
                    // A stray relay datagram (not from the server / not a Data
                    // Indication) was consumed — keep draining.
                    Ok(None) => RecvStep::Stray,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => RecvStep::Empty,
                    Err(_) => RecvStep::Empty,
                },
            };
            match recv {
                RecvStep::Got(len, from) => {
                    // We accept datagrams from any source (a NAT may rewrite
                    // the peer's address); a foreign or malformed packet fails
                    // to decode, and once sealed (v3.4.0) one without the key
                    // fails to open, and is dropped. We do NOT trust the
                    // address to gate parsing.
                    if let Some(msg) = self.accept_datagram(&buf[..len], from) {
                        out.push((msg, from));
                    }
                }
                RecvStep::Stray => {}
                RecvStep::Empty => break,
            }
        }
        out
    }
}

/// The outcome of one datagram read inside [`UdpTransport::poll_with_source`],
/// uniform across the direct and relay socket sources.
enum RecvStep {
    /// A datagram of `len` bytes arrived from `SocketAddr`.
    Got(usize, SocketAddr),
    /// A datagram was consumed but should not surface (a stray / benign error);
    /// keep draining the socket.
    Stray,
    /// The socket is empty or hit a fatal error; stop draining.
    Empty,
}

impl Transport for UdpTransport {
    fn send(&mut self, msg: &NetMessage) {
        // In host-listen mode the remote is not known yet — there is nowhere
        // to send, so this is a silent no-op until the peer is adopted.
        if self.remote.is_none() {
            return;
        }
        let mut bytes = msg.to_bytes();
        // v3.4.0 — once the handshake has derived a key, every datagram is
        // sealed.
        if let Some(sealed) = self.sealed.as_mut() {
            bytes = sealed.auth.seal(&bytes);
        }
        // A failed send (e.g. transient ICMP port-unreachable surfacing as
        // ConnectionReset on Windows, or a full socket buffer) is non-fatal:
        // the rollback protocol tolerates loss, and the next resend covers it.
        // We deliberately swallow the error rather than propagate or panic.
        self.send_raw(&bytes);
    }

    // No source filter here, deliberately (v3.2.0 review). A filter on
    // `self.remote` was tried and removed: it dropped every datagram after a
    // NAT rebinding (the peer's public port changes mid-session) and after an
    // IPv4 peer reappears as its IPv4-mapped IPv6 form, ending the session,
    // while protecting nothing -- a UDP source is trivially spoofed. Since
    // v3.4.0 the datagram MAC is the authentication (`enable_auth`): a source
    // proves nothing, a key does. Adoption (`set_remote`) is still
    // first-come, so a stray `Sync` cannot re-point it.
    fn poll(&mut self) -> Vec<NetMessage> {
        self.poll_with_source()
            .into_iter()
            .map(|(msg, _from)| msg)
            .collect()
    }

    fn round_trip(&self) -> Option<Duration> {
        self.sealed.as_ref()?.ping.round_trip()
    }
}

/// The handshake / liveness state of a [`NetplayConnection`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectionState {
    /// The `Sync` handshake has not yet completed (no matching peer `Sync`
    /// with an identical [`SessionIdentity`] confirmed).
    Connecting,
    /// The peer confirmed a matching magic + identical identity. Gameplay
    /// traffic can flow; the rollback session can run.
    Synced,
    /// The connection was torn down — either an explicit disconnect, a
    /// handshake timeout, or a rejected ROM hash. Terminal.
    Disconnected,
}

/// Why a [`NetplayConnection`] is in [`ConnectionState::Disconnected`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisconnectReason {
    /// The peer never completed the handshake before the timeout elapsed.
    HandshakeTimeout,
    /// The peer announced a different ROM hash in its `Sync`.
    RomMismatch,
    /// v2.9.8 — the peer runs the same ROM on a differently configured
    /// machine: another console model, power-on RAM fill, die revision,
    /// overclock, Four Score, Vs. setting, Game Genie code, region or
    /// cartridge header. Both players must match their emulation settings.
    ConfigMismatch,
    /// v3.0.0 (ADR 0045) — the peer runs a version of `RustyNES` that emulates
    /// differently (`theirs` is its emulation epoch, `None` when it predates
    /// the epoch: v2.9.9 or earlier). Render with
    /// [`crate::emulator_mismatch_text`].
    EmulatorMismatch {
        /// This build's emulation epoch.
        ours: u32,
        /// The peer's epoch, if it sent one.
        theirs: Option<u32>,
    },
    /// The peer was synced but then went silent past the disconnect timeout
    /// (no datagram of any kind received for [`NetplayConnection`]'s
    /// `peer_disconnect_timeout`). See [`PeerLink`] for the graded liveness
    /// signal that precedes this terminal state.
    PeerTimeout,
}

/// The liveness of an already-[`Synced`](ConnectionState::Synced) peer, graded
/// by how long it has been since the last datagram of any kind arrived.
///
/// This is the **run-time** counterpart to the one-shot
/// [`DisconnectReason::HandshakeTimeout`]: once gameplay is underway, a peer
/// can stall (packet loss, a paused laptop, a flaky LTE handoff) without ever
/// formally disconnecting. GGPO-style netcode surfaces that as a graded signal
/// so the frontend can show a "connection interrupted" overlay *before*
/// tearing the match down, then only give up after a much longer grace period.
///
/// # Why not Mesen's 150 ms
///
/// Mesen's netplay declares a peer stalled after ~150 ms of silence, which is
/// famously trigger-happy: a single dropped `Quality` ping (they are sent only
/// once per second here) or a routine Wi-Fi/LTE retransmit spike routinely
/// exceeds 150 ms of inter-arrival gap on a real internet path whose RTT is
/// already 60-120 ms, producing spurious "desynced/interrupted" flapping on
/// otherwise-healthy connections. We instead grade liveness against the packet
/// cadence: the [`Interrupted`](Self::Interrupted) warning fires only after
/// `peer_interrupt_timeout` (default **2 s** — two full ping intervals plus
/// slack, so a single lost ping never trips it), and the terminal
/// [`TimedOut`](Self::TimedOut) only after `peer_disconnect_timeout`
/// (default **5 s**), matching the multi-second grace windows GGPO/Parsec use.
/// Both are configurable via
/// [`with_peer_timeouts`](NetplayConnection::with_peer_timeouts) for LAN play
/// (where much tighter bounds are appropriate) or high-latency relayed play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PeerLink {
    /// A datagram arrived within `peer_interrupt_timeout`; the link is healthy.
    Live,
    /// No datagram for at least `peer_interrupt_timeout` but less than
    /// `peer_disconnect_timeout` — the frontend should warn, but the session is
    /// still recoverable (a late packet returns the link to
    /// [`Live`](Self::Live)).
    Interrupted,
    /// No datagram for at least `peer_disconnect_timeout`; the connection is
    /// (or is about to be) torn down with [`DisconnectReason::PeerTimeout`].
    TimedOut,
}

/// A direct host/join netplay connection: owns a [`UdpTransport`], performs the
/// [`NetMessage::Sync`] handshake, and watches that the peer is there.
///
/// # Lifecycle
///
/// 1. The joiner calls [`NetplayConnection::connect`] (binds the socket, fixes
///    the host peer, sends the opening `Sync`); the host can instead call
///    [`NetplayConnection::host`] (binds a listening socket with NO remote and
///    adopts the joiner's address from its first valid `Sync`). Either way the
///    connection starts [`ConnectionState::Connecting`].
/// 2. The caller [`pump`](NetplayConnection::pump)s periodically (e.g. once
///    per frame). `pump` re-sends `Sync` until the peer's matching `Sync`
///    arrives, and emits periodic `Quality` keep-alives.
/// 3. Once both sides confirm, the state becomes [`ConnectionState::Synced`].
/// 4. The caller then takes the [`UdpTransport`] (via
///    [`into_transport`](NetplayConnection::into_transport)) and hands it to a
///    [`RollbackSession`](crate::session::RollbackSession), OR keeps the
///    connection and drives the session through
///    [`transport_mut`](NetplayConnection::transport_mut).
///
/// Because the same `Sync` messages the connection exchanges are exactly what
/// `RollbackSession::new` also sends/validates, the handshake is robust to
/// either layer driving it — but doing it here first gives the frontend a clear
/// "connected / rejected / timed out" signal before gameplay starts.
#[derive(Debug)]
pub struct NetplayConnection {
    transport: UdpTransport,
    identity: SessionIdentity,
    state: ConnectionState,
    disconnect_reason: Option<DisconnectReason>,

    /// We have seen the peer's matching `Sync`.
    peer_synced: bool,

    /// v3.4.0 (protocol 9) — this connection's random key share, sent in
    /// every handshake `Sync`.
    key_share: KeyShare,
    /// The peer's key share, from the first accepted `Sync` the adopted peer
    /// sent with a non-zero one.
    peer_share: Option<KeyShare>,

    // --- timing (host-side, non-deterministic) ---
    started: Instant,
    handshake_timeout: Duration,
    last_sync_sent: Instant,
    sync_resend_interval: Duration,
    last_ping_sent: Instant,
    ping_interval: Duration,
    /// When we last received *any* datagram from the peer. Drives the graded
    /// [`PeerLink`] liveness signal and the [`DisconnectReason::PeerTimeout`]
    /// terminal state once [`Synced`](ConnectionState::Synced).
    last_recv: Instant,
    /// Silence after which a synced peer is reported [`PeerLink::Interrupted`].
    peer_interrupt_timeout: Duration,
    /// Silence after which a synced peer is torn down with
    /// [`DisconnectReason::PeerTimeout`].
    peer_disconnect_timeout: Duration,
}

impl NetplayConnection {
    /// How often to re-send the opening `Sync` while connecting.
    const DEFAULT_SYNC_RESEND: Duration = Duration::from_millis(100);
    /// How often to send a `Quality` ping once synced.
    const DEFAULT_PING_INTERVAL: Duration = Duration::from_secs(1);
    /// Default handshake timeout.
    const DEFAULT_HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
    /// Default peer-interrupt threshold: silence after which a synced peer is
    /// reported [`PeerLink::Interrupted`]. Two full [`DEFAULT_PING_INTERVAL`]s
    /// (2 s) so a single lost ping never trips it — deliberately far above
    /// Mesen's trigger-happy ~150 ms (see [`PeerLink`]).
    const DEFAULT_PEER_INTERRUPT: Duration = Duration::from_secs(2);
    /// Default peer-disconnect threshold: silence after which a synced peer is
    /// torn down with [`DisconnectReason::PeerTimeout`]. Matches the multi-second
    /// grace window GGPO/Parsec use.
    const DEFAULT_PEER_DISCONNECT: Duration = Duration::from_secs(5);

    /// Bind `local`, fix `remote`, send the opening `Sync`, and return a
    /// connection in [`ConnectionState::Connecting`]. Drive it to
    /// [`ConnectionState::Synced`] by calling [`pump`](Self::pump)
    /// periodically.
    ///
    /// `identity` is [`SessionIdentity::of`] the local machine; the peer must
    /// announce an identical one (same ROM, same configuration) or the
    /// connection is rejected with [`DisconnectReason::RomMismatch`] or
    /// [`DisconnectReason::ConfigMismatch`].
    ///
    /// # Errors
    ///
    /// Returns any socket bind / configuration error.
    pub fn connect(
        local: SocketAddr,
        remote: SocketAddr,
        identity: SessionIdentity,
    ) -> io::Result<Self> {
        let transport = UdpTransport::bind(local, remote)?;
        Ok(Self::with_transport(transport, identity))
    }

    /// Bind `local` and start "listening" as the host WITHOUT a known remote:
    /// the joiner's address is adopted from the first valid [`NetMessage::Sync`]
    /// (right magic + matching identity) seen in [`pump`](Self::pump). This is
    /// the joiner-dials-host flow — the host no longer needs to pre-enter the
    /// joiner's `IP:port`; it only shares its own listening `IP:port`.
    ///
    /// Drive to [`ConnectionState::Synced`] by calling [`pump`](Self::pump)
    /// periodically. Until a peer is adopted, outgoing `Sync`/ping sends are
    /// silent no-ops (there is no remote to send to); the handshake timeout
    /// still applies, so a host nobody ever dials eventually
    /// [`Disconnected`](ConnectionState::Disconnected)s.
    ///
    /// # Errors
    ///
    /// Returns any socket bind / configuration error.
    pub fn host(local: SocketAddr, identity: SessionIdentity) -> io::Result<Self> {
        let transport = UdpTransport::bind_listening(local)?;
        Ok(Self::with_transport(transport, identity))
    }

    /// Build a connection around an existing [`UdpTransport`] (e.g. one bound
    /// with custom socket options). Sends the opening `Sync` immediately.
    #[must_use]
    pub fn with_transport(mut transport: UdpTransport, identity: SessionIdentity) -> Self {
        let key_share = fresh_key_share();
        // Announce ourselves right away so a peer already listening syncs fast.
        transport.send(&NetMessage::Sync {
            magic: NetMessage::SYNC_MAGIC,
            identity,
            key_share,
        });
        let now = Instant::now();
        Self {
            transport,
            identity,
            state: ConnectionState::Connecting,
            disconnect_reason: None,
            peer_synced: false,
            key_share,
            peer_share: None,
            started: now,
            handshake_timeout: Self::DEFAULT_HANDSHAKE_TIMEOUT,
            last_sync_sent: now,
            sync_resend_interval: Self::DEFAULT_SYNC_RESEND,
            last_ping_sent: now,
            ping_interval: Self::DEFAULT_PING_INTERVAL,
            last_recv: now,
            peer_interrupt_timeout: Self::DEFAULT_PEER_INTERRUPT,
            peer_disconnect_timeout: Self::DEFAULT_PEER_DISCONNECT,
        }
    }

    /// Override the handshake timeout (default 10s). Builder-style.
    #[must_use]
    pub const fn with_handshake_timeout(mut self, timeout: Duration) -> Self {
        self.handshake_timeout = timeout;
        self
    }

    /// Override the synced-peer liveness thresholds (defaults: interrupt 2 s,
    /// disconnect 5 s). Builder-style. Tighten these for LAN play or loosen
    /// them for high-latency relayed play; keep `interrupt < disconnect`.
    ///
    /// See [`PeerLink`] for why these are seconds, not Mesen's ~150 ms.
    #[must_use]
    pub const fn with_peer_timeouts(mut self, interrupt: Duration, disconnect: Duration) -> Self {
        self.peer_interrupt_timeout = interrupt;
        self.peer_disconnect_timeout = disconnect;
        self
    }

    /// The graded liveness of an already-[`Synced`](ConnectionState::Synced)
    /// peer (or [`PeerLink::TimedOut`] once disconnected for that reason).
    ///
    /// Before the handshake completes this always reports [`PeerLink::Live`]
    /// (the handshake has its own [`DisconnectReason::HandshakeTimeout`]).
    #[must_use]
    pub fn peer_link(&self) -> PeerLink {
        if matches!(self.disconnect_reason, Some(DisconnectReason::PeerTimeout)) {
            return PeerLink::TimedOut;
        }
        if !matches!(self.state, ConnectionState::Synced) {
            return PeerLink::Live;
        }
        let silent = self.last_recv.elapsed();
        if silent >= self.peer_disconnect_timeout {
            PeerLink::TimedOut
        } else if silent >= self.peer_interrupt_timeout {
            PeerLink::Interrupted
        } else {
            PeerLink::Live
        }
    }

    /// Override the ping interval (default 1s). Builder-style.
    #[must_use]
    pub const fn with_ping_interval(mut self, interval: Duration) -> Self {
        self.ping_interval = interval;
        self
    }

    /// The current handshake / liveness state.
    #[must_use]
    pub const fn state(&self) -> ConnectionState {
        self.state
    }

    /// Why the connection disconnected, if it has.
    #[must_use]
    pub const fn disconnect_reason(&self) -> Option<DisconnectReason> {
        self.disconnect_reason
    }

    /// `true` once the handshake has fully completed.
    #[must_use]
    pub const fn is_synced(&self) -> bool {
        matches!(self.state, ConnectionState::Synced)
    }

    /// Always `None`.
    #[deprecated(
        since = "3.8.2",
        note = "nothing answers a `Quality` message, so there was never a round trip to time"
    )]
    #[must_use]
    pub const fn ping_ms(&self) -> Option<u32> {
        None
    }

    /// Always 0, which is what every release's desktop and mobile program sent.
    #[deprecated(since = "3.8.2", note = "no peer ever reported one")]
    #[must_use]
    pub const fn remote_frame_advantage(&self) -> i32 {
        0
    }

    /// Borrow the underlying transport (e.g. to drive a session, or inspect
    /// dropped-datagram stats).
    #[must_use]
    pub const fn transport(&self) -> &UdpTransport {
        &self.transport
    }

    /// `true` if the underlying transport rides a TURN relay (the symmetric-NAT
    /// fallback) rather than a direct / hole-punched socket. Surfaced so the
    /// frontend's connection status can report whether gameplay is relayed.
    #[must_use]
    pub const fn is_relayed(&self) -> bool {
        self.transport.is_relayed()
    }

    /// Mutably borrow the underlying transport — the surface a
    /// [`RollbackSession`](crate::session::RollbackSession) drives. NOTE: a
    /// session calls `poll` itself, which consumes inbound datagrams; if you
    /// run the session through this, do NOT also call [`pump`](Self::pump)
    /// (which polls too), or you will race the two pollers. Pick one driver.
    pub const fn transport_mut(&mut self) -> &mut UdpTransport {
        &mut self.transport
    }

    /// Consume the connection, yielding the bound + handshaken transport to
    /// hand to a [`RollbackSession`](crate::session::RollbackSession).
    #[must_use]
    pub fn into_transport(self) -> UdpTransport {
        self.transport
    }

    /// An accepted (right magic, same identity) `Sync` from `from`: adopt the
    /// peer if we are still listening, take its key share, echo ours once and
    /// mark the peer synced.
    fn accept_sync(&mut self, key_share: KeyShare, from: SocketAddr, remote_known: bool) {
        // v3.4.0 (protocol 9): a `Sync` with no key share is not a
        // handshake `Sync` (a NAT punch packet, or the one a
        // running session sends), so it can neither adopt a peer
        // nor complete the handshake: the key needs the share.
        if key_share == [0; KEY_SHARE_LEN] {
            return;
        }
        // Right magic + our ROM. If we are a listening host with no
        // remote yet, adopt THIS source as the peer (only the first
        // such packet — `set_remote` is a no-op once bound, so a
        // later third party cannot hijack the session).
        if !remote_known {
            let _ = self.transport.set_remote(from);
        }
        // The key share is taken from the adopted peer only, and
        // only the first one: a third party's `Sync`, or a second
        // share from the peer's address, cannot change the key the
        // handshake derives.
        if !self
            .transport
            .remote_addr()
            .is_some_and(|peer| same_peer(peer, from))
        {
            return;
        }
        match self.peer_share {
            None => self.peer_share = Some(key_share),
            Some(first) if first != key_share => return,
            Some(_) => {}
        }
        // Peer is running our ROM. Echo a Sync so it learns we are
        // here too (the handshake is symmetric: each side needs the
        // other's Sync), then mark the peer as synced. The echo now
        // has a concrete remote to reach (just adopted, if it was a
        // listening host).
        if !self.peer_synced {
            self.transport.send(&NetMessage::Sync {
                magic: NetMessage::SYNC_MAGIC,
                identity: self.identity,
                key_share: self.key_share,
            });
        }
        self.peer_synced = true;
    }

    /// Derive the pair key from both shares, seal the transport and enter
    /// [`ConnectionState::Synced`]. Returns `false` (and disconnects) when no
    /// key can be derived: equal shares, a 2^-128 chance or a peer reflecting
    /// ours.
    fn complete_handshake(&mut self) -> bool {
        let Some(auth) = self
            .peer_share
            .and_then(|theirs| DatagramAuth::pair(&self.identity, self.key_share, theirs))
        else {
            self.state = ConnectionState::Disconnected;
            self.disconnect_reason = Some(DisconnectReason::HandshakeTimeout);
            return false;
        };
        let reply = NetMessage::Sync {
            magic: NetMessage::SYNC_MAGIC,
            identity: self.identity,
            key_share: self.key_share,
        }
        .to_bytes();
        self.transport.enable_auth(auth, reply);
        self.state = ConnectionState::Synced;
        true
    }

    /// `true` if `from` is not the known remote (always `false` while a
    /// listening host has adopted no one).
    fn is_stranger(&self, from: SocketAddr) -> bool {
        self.transport
            .remote_addr()
            .is_some_and(|peer| !same_peer(peer, from))
    }

    /// Drive the connection: poll the socket, advance the handshake, and emit
    /// periodic `Sync` resends and `Quality` keep-alives. Call periodically (e.g.
    /// once per frame) while the state is [`ConnectionState::Connecting`], and
    /// optionally afterwards to keep the link alive.
    ///
    /// The argument was this peer's frame advantage. Nothing read it at the other end,
    /// and since v3.8.2 it is not sent; it stays so that callers compile.
    ///
    /// Returns the current [`ConnectionState`]. Idempotent once
    /// [`ConnectionState::Synced`] or [`ConnectionState::Disconnected`].
    pub fn pump(&mut self, _local_frame_advantage: i32) -> ConnectionState {
        if matches!(self.state, ConnectionState::Disconnected) {
            return self.state;
        }

        let now = Instant::now();

        // 1. Drain inbound datagrams (with their source addresses, so a
        //    host-listen connection can ADOPT the peer) and react to the
        //    handshake / ping traffic.
        for (msg, from) in self.transport.poll_with_source() {
            // A host that has not yet adopted a remote ignores everything
            // EXCEPT a valid Sync (right magic + matching identity), whose
            // source it adopts. Until then there is no peer to talk to.
            let remote_known = self.transport.remote_addr().is_some();
            // A datagram from the adopted peer — or ANY datagram while we are
            // still a listening host awaiting adoption — is proof of life:
            // refresh the liveness clock that drives `PeerLink` /
            // `DisconnectReason::PeerTimeout`. Once a peer is adopted, a
            // datagram from any OTHER source (a third party that can reach the
            // socket) must NOT refresh the clock, or it could indefinitely mask
            // a genuine peer timeout. v3.4.0: "the adopted peer" is
            // `same_peer`, as everywhere else here: a dual-stack socket can
            // report the peer in its IPv4-mapped IPv6 form (CodeRabbit on
            // #613; `a_mapped_address_keeps_a_synced_peer_live`).
            if self
                .transport
                .remote_addr()
                .is_none_or(|peer| same_peer(peer, from))
            {
                self.last_recv = now;
            }
            match msg {
                NetMessage::Sync {
                    magic,
                    identity,
                    key_share,
                } => {
                    let m = match self.identity.check_sync(magic, &identity) {
                        // Foreign / corrupt — ignore, never panic.
                        SyncVerdict::Ignore => continue,
                        SyncVerdict::Accept => None,
                        // v3.4.0 (Antigravity on #613): once the remote is
                        // known only it may refuse us; the handshake is
                        // unsealed, so a mismatched `Sync` from any other
                        // source is ignored rather than disconnecting. A
                        // listening host has adopted nobody and so has nothing
                        // to lose: it still refuses whoever dialed it.
                        SyncVerdict::Refuse(_) if self.is_stranger(from) => continue,
                        SyncVerdict::Refuse(m) => Some(m),
                    };
                    if let Some(m) = m {
                        // Tell the peer too (v3.8.2). A listening host has
                        // adopted nobody, so none of its own `Sync`s went
                        // anywhere, and the joiner ended at its time-out
                        // without a reason. This connection is over and sends
                        // nothing again, so a lost datagram is not made up
                        // for: hence the copies, once per connection.
                        if let Some(answer) = NetMessage::refusal(magic, self.identity) {
                            for _ in 0..REFUSAL_COPIES {
                                self.transport.send_raw_to(&answer, from);
                            }
                        }
                        // A mismatched emulator, ROM or configuration is
                        // rejected the same way whether or not we have adopted
                        // this peer yet.
                        self.state = ConnectionState::Disconnected;
                        self.disconnect_reason = Some(refusal_reason(m));
                        return self.state;
                    }
                    self.accept_sync(key_share, from, remote_known);
                }
                // Input / InputAck / Checksum belong to the session, not the
                // connection layer. A `Roster` belongs to the N-peer mesh
                // handshake (`mesh_net`), not this 2-player connection. If pump()
                // is the sole poller during the handshake these can only be
                // early/stray and are safely ignored; once a session takes over
                // polling it sees the session-bound ones.
                // A `Quality` has done its work by arriving (`last_recv`, above).
                NetMessage::Quality { .. }
                | NetMessage::Input { .. }
                | NetMessage::InputAck { .. }
                | NetMessage::Checksum { .. }
                | NetMessage::Roster { .. }
                | NetMessage::InputBatch { .. }
                | NetMessage::StateDigest { .. }
                | NetMessage::ForensicChunk { .. }
                | NetMessage::ForensicAck { .. }
                | NetMessage::ConfirmedInputs { .. }
                | NetMessage::StateCheckpoint { .. } => {}
            }
        }

        // 2. Promote to Synced once the peer has acknowledged our ROM, and
        //    (v3.4.0, protocol 9) seal the transport with the key both shares
        //    derive: from here on nothing unsealed reaches the session. Equal
        //    shares (a 2^-128 chance, or a peer reflecting ours) derive no key
        //    and end the handshake.
        if self.peer_synced
            && matches!(self.state, ConnectionState::Connecting)
            && !self.complete_handshake()
        {
            return self.state;
        }

        // 2b. Once synced, enforce the run-time peer-liveness disconnect: a peer
        //     that goes silent past `peer_disconnect_timeout` is terminal. The
        //     softer `Interrupted` grade is surfaced via `peer_link()` without
        //     tearing the session down (a late packet recovers it). See
        //     `PeerLink` for why this is seconds, not Mesen's ~150 ms.
        if matches!(self.state, ConnectionState::Synced)
            && now.saturating_duration_since(self.last_recv) >= self.peer_disconnect_timeout
        {
            self.state = ConnectionState::Disconnected;
            self.disconnect_reason = Some(DisconnectReason::PeerTimeout);
            return self.state;
        }

        // 3. While still connecting, re-send Sync periodically and enforce the
        //    handshake timeout.
        if matches!(self.state, ConnectionState::Connecting) {
            if now.saturating_duration_since(self.started) >= self.handshake_timeout {
                self.state = ConnectionState::Disconnected;
                self.disconnect_reason = Some(DisconnectReason::HandshakeTimeout);
                return self.state;
            }
            if now.saturating_duration_since(self.last_sync_sent) >= self.sync_resend_interval {
                self.transport.send(&NetMessage::Sync {
                    magic: NetMessage::SYNC_MAGIC,
                    identity: self.identity,
                    key_share: self.key_share,
                });
                self.last_sync_sent = now;
            }
        }

        // 4. Emit the periodic keep-alive.
        if now.saturating_duration_since(self.last_ping_sent) >= self.ping_interval {
            self.transport.send(&NetMessage::Quality {
                ping_ms: 0,
                frame_advantage: 0,
            });
            self.last_ping_sent = now;
        }

        self.state
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    /// Bind a loopback `UdpTransport` to an ephemeral port; fill in the remote
    /// once the peer's port is known via [`UdpTransport::local_addr`].
    fn bind_loopback(remote: SocketAddr) -> UdpTransport {
        let local = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
        UdpTransport::bind(local, remote).expect("bind loopback udp")
    }

    /// A pair of connected loopback transports on ephemeral ports. Bind two
    /// bare sockets first so each transport is constructed already pointing at
    /// the other's concrete ephemeral port.
    fn transport_pair() -> (UdpTransport, UdpTransport) {
        let local = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
        let sa = UdpSocket::bind(local).unwrap();
        let sb = UdpSocket::bind(local).unwrap();
        let addr_a = sa.local_addr().unwrap();
        let addr_b = sb.local_addr().unwrap();
        let a = UdpTransport::from_socket(sa, addr_b).unwrap();
        let b = UdpTransport::from_socket(sb, addr_a).unwrap();
        (a, b)
    }

    #[test]
    fn netmessage_roundtrips_over_loopback_socket() {
        let (mut a, mut b) = transport_pair();
        let msgs = [
            NetMessage::Input {
                player: 1,
                frame: 0x0102_0304,
                input: 0x5A,
            },
            NetMessage::InputAck {
                player: 1,
                frame: 77,
            },
            NetMessage::Checksum {
                frame: 9,
                hash: 0xDEAD_BEEF_0BAD_F00D,
                fb_hash: 0x00FF_00FF_00FF_00FF,
            },
            NetMessage::Quality {
                ping_ms: 12,
                frame_advantage: -3,
            },
        ];
        for m in &msgs {
            a.send(m);
        }
        // Localhost UDP is reliable in-order for a handful of small datagrams;
        // give the loopback a brief, bounded chance to deliver.
        let got = drain(&mut b, msgs.len());
        assert_eq!(got, msgs);
    }

    /// v3.8.2 took the "ping" away. What v3.8.1 published still compiles, and says that
    /// there is none.
    #[allow(deprecated)]
    #[test]
    fn what_v3_8_1_published_is_still_there() {
        let _: fn(&mut NetplayConnection, i32) -> ConnectionState = NetplayConnection::pump;
        let ping: fn(&NetplayConnection) -> Option<u32> = NetplayConnection::ping_ms;
        let ahead: fn(&NetplayConnection) -> i32 = NetplayConnection::remote_frame_advantage;
        let (transport, _peer) = transport_pair();
        let id = SessionIdentity::new([0; 32], [0; 32]);
        let mut a = NetplayConnection::with_transport(transport, id);
        a.pump(5);
        assert_eq!((ping(&a), ahead(&a)), (None, 0));
    }

    #[test]
    fn malformed_and_foreign_datagrams_are_dropped_not_panicked() {
        let (a, mut b) = transport_pair();
        // Send raw junk straight at b: an empty packet, an unknown tag, a
        // truncated Sync, and a valid one. Only the valid one should surface;
        // none may panic.
        let SocketKind::Direct(raw) = a.socket else {
            panic!("transport_pair builds a Direct transport");
        };
        let dst = b.local_addr().unwrap();
        raw.send_to(&[], dst).unwrap();
        raw.send_to(&[250, 1, 2, 3], dst).unwrap();
        // Tag 2 == Sync but truncated to 3 bytes (needs 37): must fail decode.
        raw.send_to(&[2u8, 1, 2], dst).unwrap();
        let valid = NetMessage::InputAck {
            player: 1,
            frame: 5,
        }
        .to_bytes();
        raw.send_to(&valid, dst).unwrap();

        let got = drain(&mut b, 1);
        assert_eq!(
            got,
            vec![NetMessage::InputAck {
                player: 1,
                frame: 5
            }]
        );
        assert!(b.dropped_invalid() >= 3, "malformed datagrams were dropped");
    }

    #[test]
    fn handshake_succeeds_over_loopback() {
        let hash = SessionIdentity::new([0x11u8; 32], [0; 32]);
        let (ta, tb) = transport_pair();
        let mut a = NetplayConnection::with_transport(ta, hash);
        let mut b = NetplayConnection::with_transport(tb, hash);

        // Pump both until synced or a bounded number of rounds elapse.
        let mut rounds = 0;
        while !(a.is_synced() && b.is_synced()) && rounds < 200 {
            a.pump(0);
            b.pump(0);
            rounds += 1;
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(a.is_synced(), "a synced");
        assert!(b.is_synced(), "b synced");
        assert_eq!(a.state(), ConnectionState::Synced);
    }

    #[test]
    fn synced_peer_liveness_grades_then_times_out() {
        // Drive two connections to Synced, then stop pumping `b` so `a` receives
        // no more datagrams. With tight (test-scale) liveness thresholds, `a`
        // should progress Live -> Interrupted -> TimedOut and finally disconnect
        // with `PeerTimeout`. This is the run-time RTT liveness, distinct from
        // the connect-time handshake timeout.
        let hash = SessionIdentity::new([0x21u8; 32], [0; 32]);
        let (ta, tb) = transport_pair();
        let mut a = NetplayConnection::with_transport(ta, hash)
            .with_peer_timeouts(Duration::from_millis(60), Duration::from_millis(150));
        let mut b = NetplayConnection::with_transport(tb, hash);

        let mut rounds = 0;
        while !(a.is_synced() && b.is_synced()) && rounds < 200 {
            a.pump(0);
            b.pump(0);
            rounds += 1;
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(a.is_synced() && b.is_synced(), "both synced");
        assert_eq!(a.peer_link(), PeerLink::Live, "fresh sync is Live");

        // Silence `b`: only pump `a`. It grades up as the silence grows, then
        // tears down. Bound the loop so a failure can't hang.
        let mut saw_interrupted = false;
        let mut timed_out = false;
        for _ in 0..200 {
            std::thread::sleep(Duration::from_millis(5));
            let state = a.pump(0);
            if a.peer_link() == PeerLink::Interrupted {
                saw_interrupted = true;
            }
            if matches!(state, ConnectionState::Disconnected) {
                timed_out = true;
                break;
            }
        }
        assert!(saw_interrupted, "peer_link passed through Interrupted");
        assert!(timed_out, "silent peer eventually times out");
        assert_eq!(a.disconnect_reason(), Some(DisconnectReason::PeerTimeout));
        assert_eq!(a.peer_link(), PeerLink::TimedOut);
    }

    /// v3.4.0 (review of #613) — the liveness clock treats an IPv4 peer
    /// and its IPv4-mapped IPv6 form as one, as `accept_datagram` and
    /// `accept_sync` already do. A dual-stack socket reports an IPv4 sender
    /// as `[::ffff:a.b.c.d]:p` while the connection names it `a.b.c.d:p`; the
    /// check compared them with `==`, so a live peer's datagrams never
    /// refreshed `last_recv` and a synced session ended in `PeerTimeout`.
    ///
    /// Skipped, with a note, where a `[::]` socket does not receive IPv4
    /// (Windows sets `IPV6_V6ONLY` by default; so can a Linux sysctl).
    #[test]
    fn a_mapped_address_keeps_a_synced_peer_live() {
        let any6 = SocketAddr::from((std::net::Ipv6Addr::UNSPECIFIED, 0));
        let Ok(dual) = UdpSocket::bind(any6) else {
            eprintln!("skipped: no IPv6 socket on this host");
            return;
        };
        let port = dual.local_addr().unwrap().port();
        let v4 = UdpSocket::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
        let v4_addr = v4.local_addr().unwrap();
        let a_addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        dual.set_read_timeout(Some(Duration::from_millis(200)))
            .unwrap();
        v4.send_to(b"probe", a_addr).unwrap();
        let mut buf = [0u8; 16];
        match dual.recv_from(&mut buf) {
            Ok((_, from)) if from.is_ipv6() && same_peer(from, v4_addr) => {}
            other => {
                eprintln!("skipped: this host's [::] socket is not dual-stack ({other:?})");
                return;
            }
        }
        // The other direction too: the test has `a` (the dual-stack socket)
        // SEND to its peer's plain IPv4 address. Linux maps that destination
        // itself; macOS refuses it (the v3.4.0 release PR's macos-latest run
        // passed the receive probe above and then never synced). Production
        // binds IPv4 (`0.0.0.0`) on every frontend, so only a library user
        // binding `[::]` meets this; where the host cannot send that way, the
        // case the test exercises cannot arise, and it skips rather than fail.
        v4.set_read_timeout(Some(Duration::from_millis(200)))
            .unwrap();
        let sent = dual.send_to(b"probe", v4_addr).is_ok();
        if !sent || v4.recv_from(&mut buf).is_err() {
            eprintln!("skipped: this host's [::] socket cannot send to an IPv4 address");
            return;
        }
        v4.set_read_timeout(None).unwrap();
        let hash = SessionIdentity::new([0x45u8; 32], [0; 32]);
        // `a` names its peer in IPv4 form and hears it in mapped form.
        let mut a = NetplayConnection::with_transport(
            UdpTransport::from_socket(dual, v4_addr).unwrap(),
            hash,
        )
        .with_peer_timeouts(Duration::from_millis(100), Duration::from_millis(250))
        .with_ping_interval(Duration::from_millis(20));
        let mut b =
            NetplayConnection::with_transport(UdpTransport::from_socket(v4, a_addr).unwrap(), hash)
                .with_ping_interval(Duration::from_millis(20));
        for _ in 0..200 {
            a.pump(0);
            b.pump(0);
            if a.is_synced() && b.is_synced() {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(a.is_synced() && b.is_synced(), "both synced");
        // Both keep talking for well past the 250 ms disconnect threshold.
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(800) {
            a.pump(0);
            b.pump(0);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(
            a.state(),
            ConnectionState::Synced,
            "a live peer in mapped form is not timed out: {:?}",
            a.disconnect_reason()
        );
        assert_eq!(a.peer_link(), PeerLink::Live);
    }

    #[test]
    fn host_listen_adopts_joiner_from_first_sync() {
        // The host binds WITHOUT a known remote; the joiner dials the host's
        // concrete port. The host must adopt the joiner's address from its
        // first Sync and both must reach Synced.
        let hash = SessionIdentity::new([0x33u8; 32], [0; 32]);
        let host_sock = UdpSocket::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
        let host_addr = host_sock.local_addr().unwrap();
        let host_transport = UdpTransport::from_socket_opt(host_sock, None).unwrap();
        assert!(
            host_transport.remote_addr().is_none(),
            "host starts with no remote"
        );
        let mut host = NetplayConnection::with_transport(host_transport, hash);

        // Joiner dials the host's address from an ephemeral local port.
        let join_transport = bind_loopback(host_addr);
        let mut join = NetplayConnection::with_transport(join_transport, hash);

        let mut rounds = 0;
        while !(host.is_synced() && join.is_synced()) && rounds < 200 {
            host.pump(0);
            join.pump(0);
            rounds += 1;
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(host.is_synced(), "host synced after adopting joiner");
        assert!(join.is_synced(), "joiner synced");
        assert_eq!(
            host.transport().remote_addr(),
            Some(join.transport().local_addr().unwrap()),
            "host adopted the joiner's source address"
        );
    }

    #[test]
    fn host_listen_ignores_foreign_then_adopts_real_peer() {
        // A listening host receives junk + a foreign-magic Sync from a stray
        // socket FIRST; neither must bind it as the peer. Only the valid Sync
        // from the real joiner is adopted.
        let hash = SessionIdentity::new([0x44u8; 32], [0; 32]);
        let host_sock = UdpSocket::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
        let host_addr = host_sock.local_addr().unwrap();
        let host_transport = UdpTransport::from_socket_opt(host_sock, None).unwrap();
        let mut host = NetplayConnection::with_transport(host_transport, hash);

        // A stray third party blasts noise + a bad-magic Sync at the host.
        let stray = UdpSocket::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
        stray.send_to(&[0xFF, 0x00, 0x11], host_addr).unwrap();
        stray
            .send_to(
                &NetMessage::InputAck {
                    player: 1,
                    frame: 1,
                }
                .to_bytes(),
                host_addr,
            )
            .unwrap();
        // Pump so the host drains the stray traffic; it must adopt no one.
        for _ in 0..10 {
            host.pump(0);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(
            host.transport().remote_addr().is_none(),
            "host must not adopt a non-Sync / junk source"
        );

        // Now the real joiner dials in and completes the handshake.
        let mut join = NetplayConnection::with_transport(bind_loopback(host_addr), hash);
        let mut rounds = 0;
        while !(host.is_synced() && join.is_synced()) && rounds < 200 {
            host.pump(0);
            join.pump(0);
            rounds += 1;
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(host.is_synced() && join.is_synced());
        assert_eq!(
            host.transport().remote_addr(),
            Some(join.transport().local_addr().unwrap()),
            "host adopted the REAL joiner, not the stray"
        );
    }

    #[test]
    fn handshake_rejects_rom_mismatch() {
        let (ta, tb) = transport_pair();
        let mut a =
            NetplayConnection::with_transport(ta, SessionIdentity::new([0x11u8; 32], [0; 32]));
        let mut b =
            NetplayConnection::with_transport(tb, SessionIdentity::new([0x22u8; 32], [0; 32]));

        let mut rounds = 0;
        while !matches!(
            (a.state(), b.state()),
            (ConnectionState::Disconnected, _) | (_, ConnectionState::Disconnected)
        ) && rounds < 200
        {
            a.pump(0);
            b.pump(0);
            rounds += 1;
            std::thread::sleep(Duration::from_millis(2));
        }
        // At least one side must reject the mismatched ROM.
        let a_rejected = a.disconnect_reason() == Some(DisconnectReason::RomMismatch);
        let b_rejected = b.disconnect_reason() == Some(DisconnectReason::RomMismatch);
        assert!(a_rejected || b_rejected, "a rom mismatch must be rejected");
        assert!(!a.is_synced() && !b.is_synced());
    }

    /// v3.0.0 (ADR 0045) — same ROM and configuration on a build that
    /// emulates differently (another emulation epoch): refused, with the
    /// reason that says so, not a configuration mismatch and not a timeout.
    #[test]
    fn handshake_rejects_another_emulation_epoch() {
        let (ta, tb) = transport_pair();
        let id = SessionIdentity::new([0x11u8; 32], [0xC0; 32]);
        let mut other = id;
        other.epoch = id.epoch + 1;
        let mut a = NetplayConnection::with_transport(ta, id);
        let mut b = NetplayConnection::with_transport(tb, other);

        let mut rounds = 0;
        while !matches!(
            (a.state(), b.state()),
            (ConnectionState::Disconnected, _) | (_, ConnectionState::Disconnected)
        ) && rounds < 200
        {
            a.pump(0);
            b.pump(0);
            rounds += 1;
            std::thread::sleep(Duration::from_millis(2));
        }
        let a_rejected = a.disconnect_reason()
            == Some(DisconnectReason::EmulatorMismatch {
                ours: id.epoch,
                theirs: Some(other.epoch),
            });
        let b_rejected = b.disconnect_reason()
            == Some(DisconnectReason::EmulatorMismatch {
                ours: other.epoch,
                theirs: Some(id.epoch),
            });
        assert!(
            a_rejected || b_rejected,
            "another epoch must be refused with that reason"
        );
        assert!(!a.is_synced() && !b.is_synced());
    }

    /// v3.8.2 (review on #843): a listening host that refuses the player who dialed
    /// it answers, so the reason is known on both sides, and it is the right one:
    /// each side names the other's epoch, or says that it is the ROM.
    #[test]
    fn a_refusing_host_tells_the_player_who_dialed_it() {
        let host = SessionIdentity::new([0x11u8; 32], [0xC0; 32]);
        let older = SessionIdentity {
            epoch: host.epoch - 1,
            ..host
        };
        let epochs = |ours, theirs| DisconnectReason::EmulatorMismatch {
            ours,
            theirs: Some(theirs),
        };
        for (theirs, host_says, player_says) in [
            (
                older,
                epochs(host.epoch, older.epoch),
                epochs(older.epoch, host.epoch),
            ),
            (
                SessionIdentity::new([0x22u8; 32], [0xC0; 32]),
                DisconnectReason::RomMismatch,
                DisconnectReason::RomMismatch,
            ),
        ] {
            let sock = UdpSocket::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).unwrap();
            let addr = sock.local_addr().unwrap();
            let listening = UdpTransport::from_socket_opt(sock, None).unwrap();
            let mut a = NetplayConnection::with_transport(listening, host);
            let mut b = NetplayConnection::with_transport(bind_loopback(addr), theirs);
            for _ in 0..200 {
                b.pump(0);
                a.pump(0);
                if b.state() == ConnectionState::Disconnected {
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            assert_eq!(a.disconnect_reason(), Some(host_says));
            assert_eq!(b.disconnect_reason(), Some(player_says));
        }
    }

    /// v3.8.2 raised the epoch from 14 to 15 (ADR 0045): a v3.8.1 peer speaks the
    /// same protocol, and this side refuses it with a reason that names both.
    #[test]
    fn an_epoch_14_peer_is_refused_with_a_reason() {
        let (ta, mut tb) = transport_pair();
        let ours = SessionIdentity::new([0x11u8; 32], [0xC0; 32]);
        let mut theirs = ours;
        theirs.epoch = 14;
        let mut a = NetplayConnection::with_transport(ta, ours);
        for _ in 0..200 {
            tb.send(&NetMessage::Sync {
                magic: NetMessage::SYNC_MAGIC,
                identity: theirs,
                key_share: [7; crate::message::KEY_SHARE_LEN],
            });
            if a.pump(0) == ConnectionState::Disconnected {
                break;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let Some(DisconnectReason::EmulatorMismatch { ours, theirs }) = a.disconnect_reason()
        else {
            panic!(
                "refused as another emulator, not {:?}",
                a.disconnect_reason()
            );
        };
        assert_eq!((ours, theirs), (rustynes_core::EMULATION_EPOCH, Some(14)));
        let why = crate::message::emulator_mismatch_text(ours, theirs);
        let both = format!("epoch 14; this one is {}", rustynes_core::EMULATION_EPOCH);
        assert!(why.contains(&both), "{why}");
        assert!(!a.is_synced());
    }

    /// v3.8.2: a joiner from another emulation epoch dials a listening host. The
    /// host has adopted nobody, so its own `Sync` had nowhere to go: it refused and
    /// fell silent, and the joiner ended at its handshake time-out. Both now name
    /// both epochs.
    #[test]
    fn a_joiner_a_listening_host_refuses_is_told_why() {
        let ours = SessionIdentity::new([0x11u8; 32], [0xC0; 32]);
        let epoch = SessionIdentity {
            epoch: ours.epoch + 1,
            ..ours
        };
        let rom = SessionIdentity::new([0x22u8; 32], [0xC0; 32]);
        let config = SessionIdentity::new([0x11u8; 32], [0xC1; 32]);
        for theirs in [epoch, rom, config] {
            let local = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
            let mut host = NetplayConnection::host(local, ours).unwrap();
            let at = host.transport.local_addr().unwrap();
            let mut join = NetplayConnection::connect(local, at, theirs).unwrap();
            for _ in 0..200 {
                host.pump(0);
                if join.pump(0) == ConnectionState::Disconnected {
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            let why = |a: &SessionIdentity, b| Some(refusal_reason(a.check(b).unwrap_err()));
            assert_eq!(host.disconnect_reason(), why(&ours, &theirs));
            assert_eq!(join.disconnect_reason(), why(&theirs, &ours));
        }
    }

    /// The answer to an older version is in that version's own protocol: it ignores
    /// ours. Each magic and length is what its release sent, and what v3.0.0 and every
    /// one since refuses with the epochs when they differ.
    #[test]
    fn an_older_peer_is_refused_in_its_own_protocol() {
        let ours = SessionIdentity::new([0x11u8; 32], [0xC0; 32]);
        let theirs = SessionIdentity {
            epoch: ours.epoch - 1,
            ..ours
        };
        for (magic, len) in [
            (NetMessage::PROTOCOL_6_SYNC_MAGIC, 73),
            (NetMessage::PROTOCOL_7_SYNC_MAGIC, 73),
            (NetMessage::PROTOCOL_8_SYNC_MAGIC, 73),
            (NetMessage::PROTOCOL_9_SYNC_MAGIC, 89),
            (NetMessage::SYNC_MAGIC, 89),
        ] {
            let local = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
            let peer = UdpSocket::bind(local).unwrap();
            peer.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut host = NetplayConnection::host(local, ours).unwrap();
            let mut hello = NetMessage::Sync {
                magic,
                identity: theirs,
                key_share: [7; KEY_SHARE_LEN],
            }
            .to_bytes();
            hello.truncate(len);
            peer.send_to(&hello, host.transport.local_addr().unwrap())
                .unwrap();
            for _ in 0..200 {
                if host.pump(0) == ConnectionState::Disconnected {
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            let mut buf = [0u8; 256];
            let (got, _) = peer.recv_from(&mut buf).expect("the refusal is answered");
            assert_eq!(got, len, "{magic:08X}");
            match NetMessage::from_bytes(&buf[..got]) {
                Some(NetMessage::Sync {
                    magic: m, identity, ..
                }) => {
                    assert_eq!((m, identity), (magic, ours));
                }
                other => panic!("{magic:08X}: {other:?}"),
            }
        }
    }

    /// Protocols 4 and 5 know no epoch and ignore every later magic, so there is
    /// nothing to tell them: an answer would only be longer than the question.
    #[test]
    fn a_peer_without_an_epoch_is_not_answered() {
        let id = SessionIdentity::new([0x11u8; 32], [0xC0; 32]);
        for magic in NetMessage::OLDER_SYNC_MAGICS {
            let answered = NetMessage::refusal(magic, id).is_some();
            let knows_epochs = magic != NetMessage::PROTOCOL_4_SYNC_MAGIC
                && magic != NetMessage::PROTOCOL_5_SYNC_MAGIC;
            assert_eq!(answered, knows_epochs, "{magic:08X}");
        }
    }

    /// v2.9.8 — same ROM, different machine configuration: refused, with the
    /// reason that says so (not a ROM mismatch, not a timeout).
    #[test]
    fn handshake_rejects_config_mismatch() {
        let (ta, tb) = transport_pair();
        let rom = [0x11u8; 32];
        let mut a = NetplayConnection::with_transport(ta, SessionIdentity::new(rom, [0xA0; 32]));
        let mut b = NetplayConnection::with_transport(tb, SessionIdentity::new(rom, [0xB0; 32]));

        let mut rounds = 0;
        while !matches!(
            (a.state(), b.state()),
            (ConnectionState::Disconnected, _) | (_, ConnectionState::Disconnected)
        ) && rounds < 200
        {
            a.pump(0);
            b.pump(0);
            rounds += 1;
            std::thread::sleep(Duration::from_millis(2));
        }
        let a_rejected = a.disconnect_reason() == Some(DisconnectReason::ConfigMismatch);
        let b_rejected = b.disconnect_reason() == Some(DisconnectReason::ConfigMismatch);
        assert!(
            a_rejected || b_rejected,
            "a config mismatch must be rejected as one"
        );
        assert!(!a.is_synced() && !b.is_synced());
    }

    #[test]
    fn handshake_times_out_with_no_peer() {
        // Point at a dead port; no peer will ever answer.
        let dst = SocketAddr::from((Ipv4Addr::LOCALHOST, 9));
        let t = bind_loopback(dst);
        let mut c = NetplayConnection::with_transport(t, SessionIdentity::new([0u8; 32], [0; 32]))
            .with_handshake_timeout(Duration::from_millis(50));
        let mut rounds = 0;
        while !matches!(c.state(), ConnectionState::Disconnected) && rounds < 200 {
            c.pump(0);
            rounds += 1;
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(c.state(), ConnectionState::Disconnected);
        assert_eq!(
            c.disconnect_reason(),
            Some(DisconnectReason::HandshakeTimeout)
        );
    }

    /// v3.4.0 (Antigravity on #613) — once the remote is known, only that
    /// remote can refuse the handshake. Before, a mismatched `Sync` from any
    /// third source disconnected a dialing client (the handshake is unsealed,
    /// so anyone reaching the port could end it). The control shows the real
    /// peer's refusal still disconnects with the reason.
    #[test]
    fn a_dialing_connection_ignores_a_refusal_from_a_stranger() {
        let local = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
        let peer = UdpSocket::bind(local).unwrap();
        let stranger = UdpSocket::bind(local).unwrap();
        let id = SessionIdentity::new([0x46u8; 32], [0; 32]);
        let other = SessionIdentity::new([0x47u8; 32], [0; 32]);
        let mut c = NetplayConnection::connect(local, peer.local_addr().unwrap(), id).unwrap();
        let me = c.transport.local_addr().unwrap();
        let refusal = NetMessage::Sync {
            magic: NetMessage::SYNC_MAGIC,
            identity: other,
            key_share: [7; KEY_SHARE_LEN],
        }
        .to_bytes();
        for _ in 0..20 {
            stranger.send_to(&refusal, me).unwrap();
            std::thread::sleep(Duration::from_millis(1));
            assert_ne!(
                c.pump(0),
                ConnectionState::Disconnected,
                "a stranger's refusal is ignored: {:?}",
                c.disconnect_reason()
            );
        }
        for _ in 0..50 {
            peer.send_to(&refusal, me).unwrap();
            std::thread::sleep(Duration::from_millis(1));
            if c.pump(0) == ConnectionState::Disconnected {
                break;
            }
        }
        assert_eq!(c.disconnect_reason(), Some(DisconnectReason::RomMismatch));
    }

    /// v3.4.0 (Antigravity on #613) — a sealed transport re-sends its
    /// handshake reply only for a datagram that IS a `Sync`, not for any
    /// whose first byte is the `Sync` tag: a truncated one-byte `[0x02]` from
    /// the peer's address gets nothing. The full `Sync` that follows is still
    /// answered (and the truncated one must not have used up the rate limit).
    #[test]
    fn a_truncated_sync_gets_no_handshake_reply() {
        let local = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
        let peer = UdpSocket::bind(local).unwrap();
        peer.set_read_timeout(Some(Duration::from_millis(50)))
            .unwrap();
        let sock = UdpSocket::bind(local).unwrap();
        let me = sock.local_addr().unwrap();
        let mut t = UdpTransport::from_socket(sock, peer.local_addr().unwrap()).unwrap();
        let auth =
            DatagramAuth::pair(&SessionIdentity::new([1; 32], [2; 32]), [1; 16], [2; 16]).unwrap();
        t.enable_auth(auth, b"REPLY".to_vec());
        let mut buf = [0u8; 64];
        // The first poll asks how far the peer is (`crate::ping`), and the next in a second.
        assert_eq!(t.poll(), Vec::new());
        peer.recv_from(&mut buf).expect("the question");

        peer.send_to(&[NetMessage::TAG_SYNC], me).unwrap();
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(t.poll(), Vec::new());
        assert!(peer.recv_from(&mut buf).is_err(), "no reply to [0x02]");

        let sync = NetMessage::Sync {
            magic: NetMessage::SYNC_MAGIC,
            identity: SessionIdentity::new([1; 32], [2; 32]),
            key_share: [2; KEY_SHARE_LEN],
        }
        .to_bytes();
        peer.send_to(&sync, me).unwrap();
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(t.poll(), Vec::new());
        let (len, _) = peer.recv_from(&mut buf).expect("a full Sync is answered");
        assert_eq!(&buf[..len], b"REPLY");
    }

    /// Drain `b` until at least `want` messages have arrived or a bounded
    /// number of attempts elapse (localhost delivery is near-instant but not
    /// strictly synchronous; the bounded retry avoids both a flake and a hang).
    fn drain(b: &mut UdpTransport, want: usize) -> Vec<NetMessage> {
        let mut got = Vec::new();
        for _ in 0..100 {
            got.extend(b.poll());
            if got.len() >= want {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        got
    }
}
