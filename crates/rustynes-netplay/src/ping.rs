// SPDX-License-Identifier: GPL-3.0-or-later
//! How long a datagram takes to a peer and back (v3.8.3, `T-NETPLAY-PING`).
//!
//! A sealed transport asks its peers once a second, and a peer's transport answers at its
//! next poll. The question carries the time it was asked at, by the asker's own clock, and
//! the answer brings it back: nothing is kept per question, and no clock is compared with
//! another's. The figure has the peer's wait for its next poll in it, which is up to a
//! frame, as an input's way has.
//!
//! These two are the transport's own and are no `NetMessage`: no session sees them, and
//! the wire format of the messages is as it was. A peer that does not know them drops
//! them as it drops any payload it cannot read, and there is no figure then. Without a
//! seal nothing is asked or answered, so that nobody can have us send datagrams to a third.

use std::time::{Duration, Instant};

/// The first byte, after the last tag of `NetMessage` (11).
const ASK: u8 = 12;
const ANSWER: u8 = 13;

/// How often a peer is asked.
const EVERY: Duration = Duration::from_secs(1);

/// How long an answer stands without another.
const STANDS: Duration = Duration::from_secs(5);

/// The first byte, then microseconds, little-endian.
type Datagram = [u8; 9];

/// The state of it for the peers of one transport.
#[derive(Debug)]
pub struct Ping {
    began: Instant,
    asked: Option<Instant>,
    /// Per peer: how long it took, and when it was heard.
    took: Vec<Option<(Duration, Instant)>>,
}

impl Ping {
    pub fn new(peers: usize) -> Self {
        Self {
            began: Instant::now(),
            asked: None,
            took: vec![None; peers],
        }
    }

    /// What to send to every peer now, if it is time.
    pub fn ask(&mut self, now: Instant) -> Option<Datagram> {
        if self.asked.is_some_and(|t| now.duration_since(t) < EVERY) {
            return None;
        }
        self.asked = Some(now);
        let at = u64::try_from(now.duration_since(self.began).as_micros()).ok()?;
        Some(datagram(ASK, at.to_le_bytes()))
    }

    /// Take `payload`, which came from the peer of this number. `None`: it is not one of
    /// these. Otherwise what to answer that peer, if anything.
    #[allow(clippy::option_option)] // "not ours" and "nothing to say" are two things.
    pub fn hear(&mut self, peer: usize, payload: &[u8], now: Instant) -> Option<Option<Datagram>> {
        let (&kind, rest) = payload.split_first()?;
        let at: [u8; 8] = rest.try_into().ok()?;
        match kind {
            ASK => Some(Some(datagram(ANSWER, at))),
            ANSWER => {
                let asked = Duration::from_micros(u64::from_le_bytes(at));
                // One from the future, or of long ago, is no answer to us.
                let took = now.duration_since(self.began).checked_sub(asked);
                if let Some(took) = took.filter(|&t| t < STANDS)
                    && let Some(slot) = self.took.get_mut(peer)
                {
                    *slot = Some((took, now));
                }
                Some(None)
            }
            _ => None,
        }
    }

    /// The way to the furthest peer and back; that one decides how the match feels.
    /// `None` until one has answered, and when none has for some seconds.
    pub fn round_trip(&self) -> Option<Duration> {
        let now = Instant::now();
        let heard = self.took.iter().flatten();
        heard
            .filter(|(_, at)| now.duration_since(*at) < STANDS)
            .map(|&(took, _)| took)
            .max()
    }
}

fn datagram(kind: u8, at: [u8; 8]) -> Datagram {
    let mut out = [0; 9];
    out[0] = kind;
    out[1..].copy_from_slice(&at);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NetMessage;

    #[test]
    fn the_time_is_the_askers_own() {
        let (mut us, mut them) = (Ping::new(2), Ping::new(1));
        let start = us.began;
        let after = |ms| start + Duration::from_millis(ms);
        let ask = us.ask(after(10)).expect("at once");
        assert!(us.ask(after(900)).is_none(), "once a second");
        assert!(us.ask(after(1010)).is_some());
        assert_eq!(
            NetMessage::from_bytes(&ask),
            None,
            "no message of a session"
        );
        let answer = them.hear(0, &ask, Instant::now()).unwrap().expect("one");
        assert_eq!(them.round_trip(), None, "a question is no answer");
        assert_eq!(us.hear(1, &answer, after(45)), Some(None));
        assert_eq!(us.took[1].unwrap().0, Duration::from_millis(35));
        assert_eq!(us.took[0], None);
        // Late, of another life, cut short, too long, or a session's.
        for (payload, at) in [
            (answer.to_vec(), after(6000)),
            (datagram(ANSWER, [0xFF; 8]).to_vec(), after(50)),
        ] {
            assert_eq!(us.hear(0, &payload, at), Some(None));
            assert_eq!(us.took[0], None);
        }
        let message = NetMessage::InputAck {
            player: 1,
            frame: 9,
        };
        for other in [
            &answer[..8],
            &[answer.as_slice(), &[0]].concat(),
            &message.to_bytes(),
            &[],
        ] {
            assert_eq!(us.hear(0, other, after(50)), None);
        }
    }
}
