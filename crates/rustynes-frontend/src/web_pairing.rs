// SPDX-License-Identifier: GPL-3.0-or-later
//! v3.8.4 - which message of the signalling server a browser match takes.
//!
//! The server is another machine, and what it says may come twice, from the wrong player, or
//! for a place that no room has. A description that the browser refuses ends the attempt, so
//! one that was not asked for must not reach it. [`expected`] is the one rule; what it refuses
//! changes nothing.
//!
//! Of two players the one with the lower place offers, when the server says that the other one
//! has come, and the other one answers. Each happens once in an attempt: a connection that
//! fails ends it.
//!
//! Compiled for the browser, and for the tests.

use rustynes_netplay::SignalMessage;

/// How far an attempt is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// It is being made.
    Connecting,
    /// The match runs.
    Playing,
    /// There is none, or it has ended.
    Over,
}

/// This player's place, which the server gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seat {
    /// The place, from 0.
    pub slot: u8,
    /// How many the room has.
    pub players: u8,
}

/// How far the connection to one other player is, as soon as there is one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pairing {
    /// This player has offered, and the answer has not come.
    Offered,
    /// Both descriptions are there, or on their way into the browser.
    Agreed,
}

/// Whom a message is about.
#[must_use]
pub const fn peer_of(msg: &SignalMessage) -> Option<u8> {
    match msg {
        SignalMessage::PeerJoined { slot } | SignalMessage::PeerLeft { slot } => Some(*slot),
        SignalMessage::Offer { from, .. }
        | SignalMessage::Answer { from, .. }
        | SignalMessage::Candidate { from, .. } => Some(*from),
        _ => None,
    }
}

/// Whether `msg` is to be acted on. `with` is the connection to the player it is about
/// ([`peer_of`]).
#[must_use]
pub const fn expected(
    msg: &SignalMessage,
    stage: Stage,
    seat: Option<Seat>,
    with: Option<Pairing>,
) -> bool {
    let connecting = matches!(stage, Stage::Connecting);
    let Some(peer) = peer_of(msg) else {
        return connecting
            && match msg {
                // The connections are made by it, so it holds.
                SignalMessage::Joined { .. } | SignalMessage::Matched { .. } => seat.is_none(),
                SignalMessage::Error { .. } | SignalMessage::RoomList { .. } => true,
                // What a player says to a server.
                _ => false,
            };
    };
    // Nobody has a place before this player knows its own.
    let Some(Seat { slot, players }) = seat else {
        return false;
    };
    if peer >= players || peer == slot {
        return false;
    }
    if let SignalMessage::Offer { to, .. }
    | SignalMessage::Answer { to, .. }
    | SignalMessage::Candidate { to, .. } = msg
        && *to != slot
    {
        return false; // for somebody else
    }
    match msg {
        SignalMessage::PeerJoined { .. } => connecting && peer > slot && with.is_none(),
        SignalMessage::Offer { .. } => connecting && peer < slot && with.is_none(),
        SignalMessage::Answer { .. } => {
            connecting && peer > slot && matches!(with, Some(Pairing::Offered))
        }
        // In a match only another way to somebody who is in it is of use: a player who comes
        // now is not of it, and one whose line to the server broke is still playing.
        SignalMessage::Candidate { .. } => !matches!(stage, Stage::Over),
        _ => connecting, // it has left
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: u8 = 1;
    const STAGES: [Stage; 3] = [Stage::Connecting, Stage::Playing, Stage::Over];
    const WITH: [Option<Pairing>; 3] = [None, Some(Pairing::Offered), Some(Pairing::Agreed)];

    /// Every message that is about `peer`.
    fn about(peer: u8) -> [SignalMessage; 5] {
        about_to(peer, ME)
    }

    fn about_to(peer: u8, to: u8) -> [SignalMessage; 5] {
        let sdp = String::new;
        [
            SignalMessage::PeerJoined { slot: peer },
            SignalMessage::PeerLeft { slot: peer },
            SignalMessage::Offer {
                from: peer,
                to,
                sdp: sdp(),
            },
            SignalMessage::Answer {
                from: peer,
                to,
                sdp: sdp(),
            },
            SignalMessage::Candidate {
                from: peer,
                to,
                candidate: sdp(),
                sdp_mid: sdp(),
                sdp_m_line_index: 0,
            },
        ]
    }

    /// The whole table for the second of three players, against what each row says.
    #[test]
    fn each_message_is_taken_from_the_right_player_and_once() {
        let seat = Some(Seat {
            slot: ME,
            players: 3,
        });
        for peer in [0, 1, 2, 3, 7, 255] {
            for stage in STAGES {
                for with in WITH {
                    let taken = about(peer).map(|m| expected(&m, stage, seat, with));
                    let new = stage == Stage::Connecting && with.is_none();
                    let offered = with == Some(Pairing::Offered);
                    let other = peer == 0 || peer == 2;
                    let want = [
                        peer == 2 && new,
                        other && stage == Stage::Connecting,
                        peer == 0 && new,
                        peer == 2 && stage == Stage::Connecting && offered,
                        other && stage != Stage::Over,
                    ];
                    assert_eq!(taken, want, "{peer} {stage:?} {with:?}");
                }
            }
        }
    }

    #[test]
    fn what_is_for_somebody_else_is_not_taken() {
        let seat = Some(Seat {
            slot: ME,
            players: 3,
        });
        for (peer, to) in [(0, 0), (0, 2), (2, 0), (2, 2), (0, 255)] {
            for with in WITH {
                let [.., offer, answer, candidate] = about_to(peer, to);
                for msg in [offer, answer, candidate] {
                    assert!(!expected(&msg, Stage::Connecting, seat, with), "{msg:?}");
                }
            }
        }
    }

    #[test]
    fn nobody_has_a_place_before_this_player_has_one() {
        for peer in 0..4 {
            for msg in about(peer) {
                assert!(!expected(&msg, Stage::Connecting, None, None), "{msg:?}");
            }
        }
    }

    #[test]
    fn this_players_place_is_given_once() {
        let seat = Some(Seat {
            slot: 0,
            players: 2,
        });
        let given = [
            SignalMessage::Joined {
                slot: 1,
                max_players: 2,
            },
            SignalMessage::Matched {
                room: String::new(),
                slot: 1,
                max_players: 2,
            },
        ];
        for msg in &given {
            assert!(expected(msg, Stage::Connecting, None, None));
            assert!(!expected(msg, Stage::Connecting, seat, None));
            assert!(!expected(msg, Stage::Playing, None, None));
        }
        let error = SignalMessage::Error {
            reason: String::new(),
        };
        assert!(expected(&error, Stage::Connecting, None, None));
        assert!(expected(&error, Stage::Connecting, seat, None));
        assert!(!expected(&error, Stage::Playing, seat, None));
        let ours = SignalMessage::Join {
            room: String::new(),
            rom_hash: String::new(),
            max_players: 2,
        };
        assert!(!expected(&ours, Stage::Connecting, None, None));
    }
}
