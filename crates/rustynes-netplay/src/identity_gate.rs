// SPDX-License-Identifier: GPL-3.0-or-later
//! Every peer says what it runs before the first frame (v3.8.4).
//!
//! The native connections finish a [`NetMessage::Sync`] handshake with each peer before a
//! [`RollbackSession`](crate::RollbackSession) exists. The browser had none: it began the
//! session as soon as the data channels were open, the session sent its one `Sync` over a
//! channel that may lose it, and a peer that was a moment slower had not begun to listen.
//! Two machines that differ (another emulation epoch, other settings) could then play
//! until their checksums parted, where ADR 0045 asks for a refusal with a reason at the
//! start.
//!
//! [`IdentityGate`] holds one transport per peer, so it knows who said what. It sends our
//! `Sync` until each peer has it and answers [`GateState::Open`] once every peer's has been
//! accepted; the session then takes the gate as its transport, as a mesh.
//!
//! # No new message, and no protocol number
//!
//! That a peer has our `Sync` shows in what it sends: it begins to play only when it has
//! everybody's, so its first message that is no `Sync` is the acknowledgement. Until then
//! ours is sent again, by [`IdentityGate::tick`] and, once the session runs, by the polls
//! of the session.
//!
//! What a peer that is already playing sends meanwhile is kept for the session.

use core::time::Duration;
use std::collections::VecDeque;

use web_time::Instant;

use crate::message::{IdentityMismatch, KEY_SHARE_LEN, NetMessage, SessionIdentity, SyncVerdict};
use crate::session::{MAX_PLAYERS, NetplayError};
use crate::transport::Transport;

/// How long after our `Sync` it is sent again, at the next tick. By the clock and not by the
/// number of ticks: a page that is not in front has one a second.
const RESEND: Duration = Duration::from_millis(125);

/// How many messages of one peer are kept until the session begins. A peer that plays ahead
/// stands still after a few frames, and sends again what was not acknowledged.
const MAX_EARLY: usize = 256;

/// What [`IdentityGate::tick`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateState {
    /// Every peer runs the same machine: the session may begin.
    Open,
    /// This player has not said what it runs yet; there may be more of them.
    Waiting(u8),
}

/// One peer: its connection and how far it is.
struct Link<T> {
    slot: u8,
    transport: T,
    /// Its `Sync` came and was accepted.
    accepted: bool,
    /// It plays, so it has ours.
    plays: bool,
    early: VecDeque<NetMessage>,
}

/// The connections to every other peer, and what is known of each.
pub struct IdentityGate<T> {
    identity: SessionIdentity,
    links: Vec<Link<T>>,
    /// When ours was sent last.
    said: Instant,
    clock: fn() -> Instant,
}

impl<T: Transport> IdentityGate<T> {
    /// A gate over one transport for each other player, by slot. Each must have been
    /// receiving since its connection opened. Our `Sync` goes out at once. Without any it is
    /// open from the start, as there is nobody to ask.
    pub fn new(identity: SessionIdentity, links: impl IntoIterator<Item = (u8, T)>) -> Self {
        let links = links
            .into_iter()
            .take(MAX_PLAYERS)
            .map(|(slot, transport)| Link {
                slot,
                transport,
                accepted: false,
                plays: false,
                early: VecDeque::new(),
            })
            .collect();
        let mut gate = Self {
            identity,
            links,
            said: Instant::now(),
            clock: Instant::now,
        };
        gate.say_ours();
        gate
    }

    /// Our `Sync`, to every peer.
    ///
    /// For a host that ends the attempt because of what a peer said: the peer is to learn the
    /// reason too, and not only that somebody left. Also one that plays: v3.8.3 began without
    /// having heard from anybody.
    pub fn say_ours(&mut self) {
        self.say(|_| true);
    }

    /// Our `Sync`, to those of whom `to` says so.
    fn say(&mut self, to: fn(&Link<T>) -> bool) {
        let sync = NetMessage::Sync {
            magic: NetMessage::SYNC_MAGIC,
            identity: self.identity,
            key_share: [0; KEY_SHARE_LEN],
        };
        for link in self.links.iter_mut().filter(|l| to(l)) {
            link.transport.send(&sync);
        }
    }

    /// Send ours again when it is time.
    fn beat(&mut self) {
        let now = (self.clock)();
        if now.saturating_duration_since(self.said) >= RESEND {
            self.said = now;
            self.say(|link| !link.plays);
        }
    }

    /// Take in what has come, once a frame until the gate is open.
    ///
    /// # Errors
    ///
    /// A player runs something else: its slot, and what differs.
    pub fn tick(&mut self) -> Result<GateState, (u8, NetplayError)> {
        for link in &mut self.links {
            for msg in link.transport.poll() {
                let NetMessage::Sync {
                    magic, identity, ..
                } = msg
                else {
                    link.plays = true;
                    if link.early.len() < MAX_EARLY {
                        link.early.push_back(msg);
                    }
                    continue;
                };
                match self.identity.check_sync(magic, &identity) {
                    SyncVerdict::Ignore => {}
                    SyncVerdict::Accept => link.accepted = true,
                    SyncVerdict::Refuse(why) => return Err((link.slot, refusal(why))),
                }
            }
        }
        self.beat();
        let waiting = self.links.iter().find(|l| !l.accepted);
        Ok(waiting.map_or(GateState::Open, |l| GateState::Waiting(l.slot)))
    }
}

/// The error a session gives for the same `Sync`.
const fn refusal(why: IdentityMismatch) -> NetplayError {
    match why {
        IdentityMismatch::Rom => NetplayError::RomMismatch,
        IdentityMismatch::Config => NetplayError::ConfigMismatch,
        IdentityMismatch::Emulator { ours, theirs } => {
            NetplayError::EmulatorMismatch { ours, theirs }
        }
    }
}

/// The mesh of the session: a message goes to every peer, and what they send comes as one
/// stream.
impl<T: Transport> Transport for IdentityGate<T> {
    fn send(&mut self, msg: &NetMessage) {
        for link in &mut self.links {
            link.transport.send(msg);
        }
    }

    fn poll(&mut self) -> Vec<NetMessage> {
        let mut all = Vec::new();
        for link in &mut self.links {
            all.extend(link.early.drain(..));
            let new = link.transport.poll();
            link.plays |= new.iter().any(|m| !matches!(m, NetMessage::Sync { .. }));
            all.extend(new);
        }
        self.beat();
        all
    }

    fn round_trip(&self) -> Option<core::time::Duration> {
        let trips = self.links.iter().map(|l| l.transport.round_trip());
        trips.collect::<Option<Vec<_>>>()?.into_iter().max()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::{LinkConditions, MemoryTransport};
    use crate::{RollbackSession, SessionConfig};
    use rustynes_core::{Buttons, Nes};

    /// Loses the first `lose` messages it is given to send.
    struct Lossy {
        inner: MemoryTransport,
        lose: usize,
    }

    impl Transport for Lossy {
        fn send(&mut self, msg: &NetMessage) {
            if self.lose > 0 {
                self.lose -= 1;
            } else {
                self.inner.send(msg);
            }
        }
        fn poll(&mut self) -> Vec<NetMessage> {
            self.inner.poll()
        }
    }

    const ROM: [u8; 32] = [7; 32];

    /// The gates of a full mesh, one for each identity, that lose the first `lose` messages
    /// in every direction.
    fn mesh(identities: &[SessionIdentity], lose: usize) -> Vec<IdentityGate<Lossy>> {
        let n = identities.len();
        let mut links: Vec<Vec<(u8, Lossy)>> = (0..n).map(|_| Vec::new()).collect();
        let lossy = |inner| Lossy { inner, lose };
        for a in 0..n {
            for b in a + 1..n {
                let (x, y) = MemoryTransport::pair(LinkConditions::fixed_latency(2), 1);
                links[a].push((u8::try_from(b).unwrap(), lossy(x)));
                links[b].push((u8::try_from(a).unwrap(), lossy(y)));
            }
        }
        let gates = links.into_iter().zip(identities);
        let gates = gates.map(|(l, i)| IdentityGate {
            said: clock(),
            clock,
            ..IdentityGate::new(*i, l)
        });
        gates.collect()
    }

    std::thread_local! {
        static NOW: core::cell::Cell<Instant> = core::cell::Cell::new(Instant::now());
    }

    fn clock() -> Instant {
        NOW.get()
    }

    fn pass(time: Duration) {
        NOW.set(NOW.get() + time);
    }

    const FRAME: Duration = Duration::from_micros(16_639);

    /// A page that is not in front ticks once a second, and has 15 seconds for all of this.
    #[test]
    fn a_page_in_the_background_says_it_at_every_tick() {
        let mut gates = mesh(&[SessionIdentity::new(ROM, [1; 32]); 2], 3);
        let mut open = [None; 2];
        for second in 0..15 {
            pass(Duration::from_secs(1));
            for (gate, open) in gates.iter_mut().zip(&mut open) {
                if gate.tick().unwrap() == GateState::Open {
                    open.get_or_insert(second);
                }
            }
        }
        for open in open {
            assert!(open.is_some_and(|at| at < 8), "{open:?}");
        }
    }

    /// The opening messages are lost, as over a channel that sends nothing twice. Nobody is
    /// let in before it has heard from everybody, and then all are.
    #[test]
    fn every_peer_is_heard_before_the_gate_opens() {
        for n in 2..=4 {
            let mut gates = mesh(&vec![SessionIdentity::new(ROM, [1; 32]); n], 3);
            let mut open = vec![false; n];
            for tick in 0..60 {
                pass(FRAME);
                for (i, gate) in gates.iter_mut().enumerate() {
                    match gate.tick().unwrap() {
                        GateState::Open => open[i] = true,
                        GateState::Waiting(slot) => assert_ne!(usize::from(slot), i),
                    }
                }
                assert!(
                    tick > 8 || !open.contains(&true),
                    "{n} players, tick {tick}"
                );
            }
            assert_eq!(open, vec![true; n]);
        }
    }

    /// One of four runs something else. It is refused by each of the others, by its place.
    #[test]
    fn a_peer_with_another_machine_is_named() {
        let ours = SessionIdentity::new(ROM, [1; 32]);
        let mut epoch = ours;
        epoch.epoch += 1;
        for odd in [
            epoch,
            SessionIdentity::new(ROM, [2; 32]),
            SessionIdentity::new([8; 32], [1; 32]),
        ] {
            let mut gates = mesh(&[ours, ours, odd, ours], 3);
            let mut refused = [None; 4];
            for _ in 0..60 {
                pass(FRAME);
                for (i, gate) in gates.iter_mut().enumerate() {
                    match gate.tick() {
                        Ok(GateState::Open) => panic!("player {i} was let in"),
                        Ok(GateState::Waiting(_)) => {}
                        Err((slot, why)) => {
                            assert!(!matches!(why, NetplayError::Desync { .. }));
                            refused[i] = Some(slot);
                        }
                    }
                }
            }
            assert_eq!([refused[0], refused[1], refused[3]], [Some(2); 3]);
            assert!(refused[2].is_some());
        }
    }

    /// A player of v3.8.3 has no gate and plays at once. That is no sign that it has our
    /// `Sync`, which it needs to say why there is no match.
    #[test]
    fn a_refused_player_hears_why_though_it_already_plays() {
        let ours = SessionIdentity::new(ROM, [1; 32]);
        let mut old = ours;
        old.epoch -= 1;
        let (x, mut theirs) = MemoryTransport::pair(LinkConditions::fixed_latency(0), 1);
        let mut gate = IdentityGate {
            said: clock(),
            clock,
            ..IdentityGate::new(ours, [(1, x)])
        };
        theirs.poll();
        theirs.send(&NetMessage::Quality {
            frame_advantage: 0,
            ping_ms: 0,
        });
        gate.tick().expect("it has not said what it runs");
        pass(RESEND);
        gate.tick().expect("nor now");
        assert!(theirs.poll().is_empty(), "one that plays is not told again");
        theirs.send(&NetMessage::Sync {
            magic: NetMessage::SYNC_MAGIC,
            identity: old,
            key_share: [0; KEY_SHARE_LEN],
        });
        gate.tick().expect_err("another version");
        theirs.poll();
        gate.say_ours();
        let heard = theirs.poll();
        assert!(matches!(heard[..], [NetMessage::Sync { identity, .. }] if identity == ours));
    }

    /// The first player is through and plays while the second has not heard from it: the
    /// second still gets its `Sync`, and nothing the first sent in the meantime is lost.
    #[test]
    fn a_player_that_is_through_goes_on_saying_what_it_runs() {
        let nes = || {
            let mut rom = b"NES\x1A\x01\x01\0\0\0\0\0\0\0\0\0\0".to_vec();
            rom.resize(16 + 0x4000 + 0x2000, 0xEA);
            rom[16 + 0x3FFD] = 0xC0;
            Nes::from_rom(&rom).unwrap()
        };
        let (mut one, mut two) = (nes(), nes());
        let identity = SessionIdentity::of(&one);
        let mut gates = mesh(&[identity; 2], 0);
        let (mut second, mut first) = (gates.pop().unwrap(), gates.pop().unwrap());
        // Everything the second would get at first is lost.
        first.links[0].transport.lose = 100;
        for _ in 0..4 {
            second.links[0].transport.poll();
        }
        while first.tick().unwrap() != GateState::Open {
            pass(FRAME);
        }
        let session = |local_player, gate| {
            let config = SessionConfig {
                local_player,
                ..SessionConfig::default()
            };
            RollbackSession::new(config, gate, identity)
        };
        let mut a = session(0, first);
        let mut ticks = 0;
        while second.tick().unwrap() != GateState::Open {
            pass(FRAME);
            a.add_local_input(Buttons::A);
            a.advance(&mut one).unwrap();
            ticks += 1;
            assert!(ticks < 200, "it was never told");
        }
        assert!(ticks > 5, "nothing was lost");
        let mut b = session(1, second);
        for _ in 0..120 {
            pass(FRAME);
            a.add_local_input(Buttons::A);
            a.advance(&mut one).unwrap();
            b.add_local_input(Buttons::B);
            b.advance(&mut two).unwrap();
        }
        assert!(a.last_confirmed_frame() > Some(60) && b.last_confirmed_frame() > Some(60));
        assert_eq!(a.confirmed_input(50), b.confirmed_input(50));
        // Both play, so neither says it any more.
        for gate in [a.transport(), b.transport()] {
            assert!(gate.links[0].plays && gate.links[0].early.is_empty());
        }
    }

    /// A peer that plays but never says what it runs is not taken at its word, and cannot
    /// fill the memory.
    #[test]
    fn inputs_are_no_identity() {
        let (x, mut y) = MemoryTransport::pair(LinkConditions::PERFECT, 1);
        let mut gate = IdentityGate::new(SessionIdentity::new(ROM, [1; 32]), [(1, x)]);
        for frame in 0..1000 {
            y.send(&NetMessage::Input {
                player: 1,
                frame,
                input: 0,
            });
            assert_eq!(gate.tick().unwrap(), GateState::Waiting(1));
        }
        assert_eq!(gate.links[0].early.len(), MAX_EARLY);
        // What it said is not lost for the session, should it be let in later.
        let kept = gate.poll();
        assert_eq!(kept.len(), MAX_EARLY);
        assert!(matches!(kept[0], NetMessage::Input { frame: 0, .. }));
    }
}
