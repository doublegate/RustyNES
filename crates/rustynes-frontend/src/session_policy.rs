// SPDX-License-Identifier: GPL-3.0-or-later
//! Which timeline-changing actions a running session refuses (v2.9.9, NF-11).
//!
//! # Why this is its own module
//!
//! A netplay session exchanges controller input and nothing else, and a
//! `.rnm` movie records the controllers plus (since v3.5.0, format 7) the
//! non-controller inputs: expansion devices, the microphone, Vs. coins and
//! service, FDS disk swaps and Datach barcode scans
//! (`rustynes_core::ExtraInput`). Anything that changes the machine OUTSIDE
//! the stream its owner carries -- a Reset, a Power Cycle, a state load
//! always; a disk swap, a scan or a coin outside a recording -- therefore
//! breaks whichever owns the timeline:
//!
//! - **during a recording** the action is not in the movie, so the saved file
//!   no longer replays the run it claims to (and an attested recording would
//!   carry an attestation of a run its own input cannot reproduce);
//! - **during playback** the replay runs on from a state it never recorded;
//! - **during netplay** the action happens on ONE peer, and the periodic
//!   checksum then reports a desync.
//!
//! The menu has greyed these items since v1.2.0 (`ui_shell`'s
//! `hw_interactive` / `rom_interactive`), but a greyed menu item is only one of
//! the ways to reach an action: the bound hotkey, the Save-States manager, the
//! browser grid and a script reach the same handlers without passing through
//! the menu, and the v2.9.9 re-audit found five of them unguarded. The rule
//! therefore lives here, as one pure decision every dispatch site asks, so a
//! new route to an action cannot forget half of it.
//!
//! # The rule
//!
//! | action | movie recording | movie playing | netplay | RA hardcore |
//! | --- | --- | --- | --- | --- |
//! | Reset, Power Cycle | refused | refused | refused | allowed |
//! | disk swap / insert / eject | **allowed** (recorded) | refused | refused | allowed |
//! | Datach barcode scan | **allowed** (recorded) | refused | refused | allowed |
//! | Vs. coin insert | **allowed** (recorded) | refused | refused | allowed |
//! | state load | refused | refused | refused | refused |
//!
//! Reset and Power Cycle stay legal in hardcore because rcheevos treats them
//! as legitimate (they are what a real console offers); a state load is the
//! one thing hardcore exists to forbid. A disk swap is an ordinary act of
//! play on a real Famicom, so hardcore allows it too, and so is swiping a
//! card through a Datach (v3.2.0) or dropping a coin into a Vs. cabinet.
//!
//! **v3.5.0 (`T-MOVIE-INPUT-STREAM`)**: a recording now carries the disk, the
//! scan and the coin, so a recording allows them and records them. Playback
//! still refuses them (the movie drives those inputs, so the player's would be
//! overwritten on the next frame, or worse, half-applied), and netplay still
//! refuses them (it carries none of them). The coin row is new: until v3.5.0
//! the coin was not asked about at all, and the bound hotkey inserted one on
//! one netplay peer only, which nothing then cleared -- the emulation thread
//! that counts the coin down idles during netplay -- so the session desynced.
//!
//! When more than one owner refuses, the hardcore reason is reported first
//! (it is the one the player cannot end on their own), then the movie, then
//! netplay — the order the pre-v2.9.9 load sites already reported in.
//!
//! Nothing here reads the `App`, a lock or a clock, so the rule is tested
//! natively below.
//!
//! # Hardcore's other restrictions (v3.4.0)
//!
//! The table above covers the actions that change the machine outside the
//! input stream. RA hardcore forbids more than that — cheats, rewind,
//! slowdown, frame advance, the debugger, memory editors, scripting, movie
//! playback — and that list is [`hardcore`](crate::session_policy::hardcore): the SAME source file the mobile
//! bridge compiles through `rustynes_ra::hardcore`, included here by path so
//! the gates compile in a build without the `retroachievements` feature (where
//! no session exists, so nothing is ever refused).

#[path = "../../rustynes-ra/src/hardcore.rs"]
pub mod hardcore;

/// An action that changes the machine outside the controller-input stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimelineAction {
    /// A soft Reset (the console's reset button).
    Reset,
    /// A Power Cycle (off, then on: power-on RAM, a fresh session).
    PowerCycle,
    /// Any FDS disk change: cycle sides, insert a specific side, or eject.
    DiskSwap,
    /// v3.2.0 — a barcode swiped through the Datach reader (mapper 157).
    BarcodeScan,
    /// v3.5.0 — a coin dropped into a Vs. System acceptor.
    InsertCoin,
    /// Restoring a save state (slot, manager, browser grid, or a script).
    LoadState,
    /// v3.7.4 — the Data Recorder's transport: attach or detach it, Play,
    /// Record, Stop or Rewind. A movie records it (`ExtraInput::tape`).
    TapeTransport,
    /// v3.7.4 — loading a WAV onto the tape. The tape's contents are a medium
    /// a movie does not carry, so it is refused while one owns the timeline.
    TapeLoad,
}

impl TimelineAction {
    /// The action's name as the status line shows it ("Reset disabled ...").
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Reset => "Reset",
            Self::PowerCycle => "Power Cycle",
            Self::DiskSwap => "Disk swap",
            Self::BarcodeScan => "Barcode scan",
            Self::InsertCoin => "Coin insert",
            Self::LoadState => "Load state",
            Self::TapeTransport => "Tape control",
            Self::TapeLoad => "Tape load",
        }
    }
}

/// Who owns the timeline right now. Each flag is read by the caller from the
/// live session (`EmuCore::movie`, the netplay driver, the RA session).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)] // independent owners read from the live session
pub struct SessionOwners {
    /// A movie is recording.
    pub recording: bool,
    /// v3.5.0 — a movie is playing back. (Until v3.5.0 one `movie` flag held
    /// both; a recording now allows the inputs it records.)
    pub playing: bool,
    /// A netplay session (player, not spectator) is active.
    pub netplay: bool,
    /// `RetroAchievements` hardcore mode is enforcing its restrictions.
    pub hardcore: bool,
}

/// Why an action was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// RA hardcore forbids it.
    Hardcore,
    /// A movie is recording or playing back.
    Movie,
    /// A netplay session is active.
    Netplay,
}

impl Refusal {
    /// The status-line text for refusing `action` for this reason. The load
    /// texts are the ones the menu and hotkey have shown since v2.7.0, so a
    /// player sees the same words whichever route they took.
    #[must_use]
    pub fn message(self, action: TimelineAction) -> String {
        let what = action.label();
        match self {
            Self::Hardcore => format!("{what} disabled (hardcore)"),
            Self::Movie => format!("{what} disabled during movie"),
            Self::Netplay => format!("{what} disabled during netplay"),
        }
    }
}

/// Whether `action` must be refused under `owners`, and why. `None` means the
/// action may run. See the module docs for the table this implements.
#[must_use]
pub const fn refusal(action: TimelineAction, owners: SessionOwners) -> Option<Refusal> {
    if owners.hardcore && matches!(action, TimelineAction::LoadState) {
        return Some(Refusal::Hardcore);
    }
    if owners.playing || (owners.recording && !recorded(action)) {
        return Some(Refusal::Movie);
    }
    if owners.netplay {
        return Some(Refusal::Netplay);
    }
    None
}

/// v3.5.0 — whether a recording carries `action` in its input stream
/// (`rustynes_core::ExtraInput`), so it may run while a movie records.
#[must_use]
pub const fn recorded(action: TimelineAction) -> bool {
    matches!(
        action,
        TimelineAction::DiskSwap
            | TimelineAction::BarcodeScan
            | TimelineAction::InsertCoin
            | TimelineAction::TapeTransport
    )
}

/// What the console does once a browser netplay connection or session has failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AfterFailure {
    /// The single-player game runs on, saving as before.
    PlayOn,
    /// The console is the session's, with everyone's empty save RAM: it stands
    /// until the player leaves, which loads their own game again.
    WaitForLeave,
}

/// v3.8.0 — [`AfterFailure`], by whether the session had cleared the save RAM.
///
/// A connection to an address that does not answer, or to a player with
/// another ROM, fails before that; the game used to stand still all the same
/// until Leave, and nothing said so.
#[must_use]
pub const fn netplay_failed(cleared_ram: bool) -> AfterFailure {
    if cleared_ram {
        AfterFailure::WaitForLeave
    } else {
        AfterFailure::PlayOn
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [TimelineAction; 8] = [
        TimelineAction::Reset,
        TimelineAction::PowerCycle,
        TimelineAction::DiskSwap,
        TimelineAction::BarcodeScan,
        TimelineAction::InsertCoin,
        TimelineAction::LoadState,
        TimelineAction::TapeTransport,
        TimelineAction::TapeLoad,
    ];

    #[test]
    fn nothing_is_refused_with_no_owner() {
        for a in ALL {
            assert_eq!(refusal(a, SessionOwners::default()), None, "{a:?}");
        }
    }

    #[test]
    fn playback_or_netplay_refuses_every_action() {
        for a in ALL {
            let playing = SessionOwners {
                playing: true,
                ..SessionOwners::default()
            };
            let netplay = SessionOwners {
                netplay: true,
                ..SessionOwners::default()
            };
            assert_eq!(refusal(a, playing), Some(Refusal::Movie), "{a:?}");
            assert_eq!(refusal(a, netplay), Some(Refusal::Netplay), "{a:?}");
        }
    }

    /// v3.5.0 — a recording allows exactly the actions it records (the disk,
    /// a scan, a coin) and still refuses the rest.
    #[test]
    fn a_recording_allows_what_it_records_and_refuses_the_rest() {
        let recording = SessionOwners {
            recording: true,
            ..SessionOwners::default()
        };
        for a in ALL {
            let want = if recorded(a) {
                None
            } else {
                Some(Refusal::Movie)
            };
            assert_eq!(refusal(a, recording), want, "{a:?}");
        }
        assert!(recorded(TimelineAction::DiskSwap));
        assert!(recorded(TimelineAction::BarcodeScan));
        assert!(recorded(TimelineAction::InsertCoin));
        assert!(!recorded(TimelineAction::Reset));
        assert!(!recorded(TimelineAction::PowerCycle));
        assert!(!recorded(TimelineAction::LoadState));
        // v3.7.4: the tape transport is in the movie, the tape's contents
        // are not.
        assert!(recorded(TimelineAction::TapeTransport));
        assert!(!recorded(TimelineAction::TapeLoad));
    }

    #[test]
    fn a_failed_connection_stops_the_game_only_if_it_had_taken_it() {
        assert_eq!(netplay_failed(false), AfterFailure::PlayOn);
        assert_eq!(netplay_failed(true), AfterFailure::WaitForLeave);
    }

    #[test]
    fn hardcore_refuses_a_load_only() {
        let hc = SessionOwners {
            hardcore: true,
            ..SessionOwners::default()
        };
        assert_eq!(
            refusal(TimelineAction::LoadState, hc),
            Some(Refusal::Hardcore)
        );
        for a in [
            TimelineAction::Reset,
            TimelineAction::PowerCycle,
            TimelineAction::DiskSwap,
            TimelineAction::BarcodeScan,
        ] {
            assert_eq!(refusal(a, hc), None, "{a:?}");
        }
    }

    #[test]
    fn hardcore_is_reported_before_the_movie_and_the_movie_before_netplay() {
        let all = SessionOwners {
            recording: false,
            playing: true,
            netplay: true,
            hardcore: true,
        };
        assert_eq!(
            refusal(TimelineAction::LoadState, all),
            Some(Refusal::Hardcore)
        );
        assert_eq!(refusal(TimelineAction::Reset, all), Some(Refusal::Movie));
    }

    /// The visible reason a Datach scan is refused (v3.2.0).
    #[test]
    fn a_barcode_scan_names_itself_when_refused() {
        assert_eq!(
            Refusal::Movie.message(TimelineAction::BarcodeScan),
            "Barcode scan disabled during movie"
        );
        assert_eq!(
            Refusal::Netplay.message(TimelineAction::BarcodeScan),
            "Barcode scan disabled during netplay"
        );
    }

    #[test]
    fn the_load_messages_keep_their_pre_v2_9_9_wording() {
        assert_eq!(
            Refusal::Hardcore.message(TimelineAction::LoadState),
            "Load state disabled (hardcore)"
        );
        assert_eq!(
            Refusal::Movie.message(TimelineAction::LoadState),
            "Load state disabled during movie"
        );
    }
}
