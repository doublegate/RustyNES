// SPDX-License-Identifier: GPL-3.0-or-later
//! Which of the browser's two stores holds a player's newest bytes (v3.8.3).
//!
//! Save states and battery saves live in `IndexedDB`. Where it cannot be opened
//! they go to `localStorage` instead, so that a browser which refuses the one
//! still saves. That leaves two places a record can be in, and a store that
//! failed a moment ago can work now. Until v3.8.3 each function decided by itself
//! what that meant, and two of them could lose progress: a read that FAILED
//! looked like an empty slot, so an old `localStorage` copy was written over a
//! good `IndexedDB` one; and a session that had begun while `IndexedDB` could not
//! be opened wrote, once it could, over a record it had never seen.
//!
//! The rules are here, without any I/O, so they are tested natively; `wasm_idb`
//! only moves bytes:
//!
//! 1. **A failed read is never "nothing stored".** It is an error, and nothing is
//!    written because of it.
//! 2. **A record is replaced only by something known to be newer.** A copy in
//!    `localStorage` says of itself whether it was made after `IndexedDB` had been
//!    read ([`Local::newer`]). A copy that does not say so never takes the place of
//!    an `IndexedDB` record.
//! 3. **A session that never read `IndexedDB` never writes to it** ([`Session`]).
//!
//! The mark of rule 2 stands in the value itself ([`encode_local`]) and not under
//! a key of its own: one `setItem` either happens or does not, so a full store
//! cannot leave a mark beside bytes it is not about.

/// Why a stored record was not handed over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// The store did not answer. What it holds is not known.
    Unread(String),
    /// There is a record, and it is not one this program can use.
    Unusable(String),
}

impl core::fmt::Display for StoreError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Unread(why) => write!(f, "the browser store could not be read ({why})"),
            Self::Unusable(why) => write!(f, "the stored record cannot be used ({why})"),
        }
    }
}

impl From<&str> for StoreError {
    fn from(why: &str) -> Self {
        Self::Unread(why.into())
    }
}

impl From<String> for StoreError {
    fn from(why: String) -> Self {
        Self::Unread(why)
    }
}

/// What asking `IndexedDB` for a record gave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Indexed {
    /// The browser has no `IndexedDB` for this page.
    Absent,
    /// It has one, and would not open it.
    NotOpened,
    /// It was read: a record, or none.
    Read(Option<Vec<u8>>),
}

impl Indexed {
    /// Whether anything can be stored: `IndexedDB` answered, or the page has
    /// `localStorage`. With neither, "nothing is stored" is not what was found out, and a
    /// session must not look as if it saved.
    ///
    /// # Errors
    ///
    /// There is no store at all.
    pub fn with_a_store(self, local_storage: bool) -> Result<Self, StoreError> {
        if local_storage || matches!(self, Self::Read(_)) {
            Ok(self)
        } else {
            Err("this page may store nothing".into())
        }
    }
}

/// A record in `localStorage`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Local {
    /// The stored bytes.
    pub bytes: Vec<u8>,
    /// Whether it was written by a session that had read `IndexedDB`'s record
    /// first, so that it follows from that one.
    pub newer: bool,
}

/// The mark of [`Local::newer`]. `:` is in no base64 text, so neither an older
/// build's value nor this one's can be taken for the other.
const NEWER: &str = "newer:";

/// The text `localStorage` keeps, for base64 text `encoded`.
#[must_use]
pub fn encode_local(encoded: &str, newer: bool) -> String {
    format!("{}{encoded}", if newer { NEWER } else { "" })
}

/// Undo [`encode_local`]: the base64 text, and [`Local::newer`].
#[must_use]
pub fn decode_local(value: &str) -> (&str, bool) {
    value
        .strip_prefix(NEWER)
        .map_or((value, false), |encoded| (encoded, true))
}

/// Whether a session knows what `IndexedDB` holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Answer {
    /// It answered, so what the game holds follows from its record.
    Read,
    /// It is there and would not open.
    Missed,
    /// The page has none.
    #[default]
    Absent,
}

/// What one game's session knows about the two stores, from its read on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Session {
    /// How `IndexedDB` answered.
    indexed: Answer,
    /// `localStorage` holds an older copy of what this session has. It goes when
    /// `IndexedDB` has stored something later.
    local_is_older: bool,
    /// The copy in `localStorage` that this session began from was marked newer.
    local_was_newer: bool,
}

/// Where a session's next write goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// `IndexedDB`; once stored, remove the `localStorage` copy if `retire_local`.
    Indexed {
        /// This write follows from the copy in `localStorage`.
        retire_local: bool,
    },
    /// `localStorage`, marked with [`Local::newer`].
    Local {
        /// The mark.
        newer: bool,
    },
}

impl Session {
    /// Whether `IndexedDB` may hold a record that this session was not shown.
    #[must_use]
    pub const fn missed(&self) -> bool {
        matches!(self.indexed, Answer::Missed)
    }

    /// This session, where the game goes on from what an `earlier` one of the same page
    /// could not store and handed over in memory. That follows from what the earlier one had
    /// read, so an `IndexedDB` that does not open now takes nothing away from it: without
    /// that, the copy in `localStorage` would not say that it is the newer.
    #[must_use]
    pub const fn going_on_from(self, earlier: Option<Self>) -> Self {
        match earlier {
            Some(e)
                if matches!(e.indexed, Answer::Read) && !matches!(self.indexed, Answer::Read) =>
            {
                e
            }
            _ => self,
        }
    }

    /// Where to write, when `IndexedDB` can be opened now or not.
    #[must_use]
    pub const fn place(&self, can_open: bool) -> Place {
        if !matches!(self.indexed, Answer::Read) {
            // What `IndexedDB` holds is not known, even if it opens by now.
            Place::Local {
                newer: self.local_was_newer,
            }
        } else if can_open {
            Place::Indexed {
                retire_local: self.local_is_older,
            }
        } else {
            Place::Local { newer: true }
        }
    }

    /// `place` has been written.
    pub const fn stored(&mut self, place: Place) {
        self.local_is_older = matches!(place, Place::Local { .. });
    }
}

/// The record to use, and what the session then knows.
///
/// `local` is `localStorage`'s copy, or why there is one that cannot be used. It
/// counts only where it is the one that would be handed over.
///
/// # Errors
///
/// The copy in `localStorage` would be the one, and cannot be used.
///
/// `IndexedDB` that would not open is no error here: a browser that never opens it
/// must still be able to save. [`Session::missed`] says that a record may have
/// been missed, and rule 3 keeps that record safe.
pub fn pick(
    indexed: Indexed,
    local: Result<Option<Local>, StoreError>,
) -> Result<(Option<Vec<u8>>, Session), StoreError> {
    let (answer, indexed) = match indexed {
        Indexed::Read(record) => (Answer::Read, record),
        Indexed::NotOpened => (Answer::Missed, None),
        Indexed::Absent => (Answer::Absent, None),
    };
    let session = |local: Option<&Local>| Session {
        indexed: answer,
        local_is_older: local.is_some(),
        local_was_newer: local.is_some_and(|l| l.newer),
    };
    match (indexed, local) {
        (Some(_) | None, Ok(Some(local))) if local.newer => {
            let s = session(Some(&local));
            Ok((Some(local.bytes), s))
        }
        (Some(record), _) => Ok((Some(record), session(None))),
        (None, Ok(Some(local))) => {
            let s = session(Some(&local));
            Ok((Some(local.bytes), s))
        }
        (None, Err(why)) => Err(why),
        (None, Ok(None)) => Ok((None, session(None))),
    }
}

/// Whose slots the Save States window shows, and which of its scans is the latest.
///
/// A scan takes as long as the browser likes: the player can load another game, or
/// save again, before it is back.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SlotScan {
    game: Option<[u8; 32]>,
    turn: u64,
}

impl SlotScan {
    /// A scan for `game` begins. Hand what this returns to [`Self::takes`].
    pub const fn begin(&mut self, game: Option<[u8; 32]>) -> u64 {
        self.game = game;
        self.turn += 1;
        self.turn
    }

    /// Whether the result of scan `turn` is still wanted.
    #[must_use]
    pub const fn takes(&self, turn: u64) -> bool {
        self.turn == turn
    }

    /// Whether the window is about `game`.
    #[must_use]
    pub fn is_for(&self, game: Option<[u8; 32]>) -> bool {
        self.game == game
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::unnecessary_wraps)] // as `pick` takes it
    fn local(byte: u8, newer: bool) -> Result<Option<Local>, StoreError> {
        Ok(Some(Local {
            bytes: vec![byte],
            newer,
        }))
    }

    /// The bytes of what was picked, and where the next write goes with
    /// `IndexedDB` working and not.
    fn outcome(
        indexed: Indexed,
        local: Result<Option<Local>, StoreError>,
    ) -> (Option<u8>, Place, Place) {
        let (bytes, s) = pick(indexed, local).expect("an answer");
        (bytes.map(|b| b[0]), s.place(true), s.place(false))
    }

    /// A page without any store is not one with nothing in it.
    #[test]
    fn no_store_is_an_error_and_not_an_empty_one() {
        for indexed in [Indexed::Absent, Indexed::NotOpened] {
            assert!(indexed.clone().with_a_store(false).is_err());
            assert_eq!(indexed.clone().with_a_store(true), Ok(indexed));
        }
        let read = Indexed::Read(None);
        assert_eq!(read.clone().with_a_store(false), Ok(read));
    }

    const INDEXED: Place = Place::Indexed {
        retire_local: false,
    };
    const RETIRE: Place = Place::Indexed { retire_local: true };
    const NEWER: Place = Place::Local { newer: true };
    const PLAIN: Place = Place::Local { newer: false };

    /// The ordinary browser, and the copy an old build left in `localStorage`: it
    /// fills an empty slot and never replaces a record.
    #[test]
    fn an_unmarked_copy_never_takes_the_place_of_a_record() {
        let one = || Indexed::Read(Some(vec![1]));
        let none = || Indexed::Read(None);
        assert_eq!(outcome(one(), Ok(None)), (Some(1), INDEXED, NEWER));
        assert_eq!(outcome(one(), local(2, false)), (Some(1), INDEXED, NEWER));
        assert_eq!(outcome(none(), local(2, false)), (Some(2), RETIRE, NEWER));
        assert_eq!(outcome(none(), Ok(None)), (None, INDEXED, NEWER));
        // A copy that cannot be read does not matter beside a good record.
        let bad = || Err(StoreError::Unusable("x".into()));
        assert_eq!(outcome(one(), bad()), (Some(1), INDEXED, NEWER));
        assert!(pick(none(), bad()).is_err());
    }

    /// `IndexedDB` went away after it had been read, and came back.
    #[test]
    fn a_copy_that_follows_from_the_record_is_found_again() {
        let (_, mut s) = pick(Indexed::Read(Some(vec![1])), Ok(None)).unwrap();
        let place = s.place(false);
        assert_eq!(place, NEWER);
        s.stored(place);
        assert_eq!(s.place(true), RETIRE, "the same session, opened again");
        s.stored(RETIRE);
        assert_eq!(s.place(true), INDEXED);
        // Or the page was closed before that.
        let next = outcome(Indexed::Read(Some(vec![1])), local(2, true));
        assert_eq!(next, (Some(2), RETIRE, NEWER));
    }

    /// A save that could not be stored is still in memory when the game is opened again,
    /// and `IndexedDB` does not open that time. It follows from the record all the same.
    #[test]
    fn what_was_handed_over_in_memory_still_follows_from_the_record() {
        let (_, read) = pick(Indexed::Read(Some(vec![1])), Ok(None)).unwrap();
        let (_, missed) = pick(Indexed::NotOpened, Ok(None)).unwrap();
        assert_eq!(missed.place(false), PLAIN);
        assert_eq!(missed.going_on_from(Some(read)).place(false), NEWER);
        assert_eq!(missed.going_on_from(Some(read)).place(true), INDEXED);
        // Nothing is known where neither read it, and a new answer is the better one.
        for earlier in [None, Some(missed)] {
            assert_eq!(missed.going_on_from(earlier).place(true), PLAIN);
        }
        let (_, marked) = pick(Indexed::Read(None), local(2, true)).unwrap();
        assert_eq!(marked.going_on_from(Some(read)).place(true), RETIRE);
    }

    /// `IndexedDB` would not open when the game was loaded: whatever it holds is not
    /// overwritten, neither in this session nor by what this session leaves behind.
    #[test]
    fn a_record_that_was_never_read_is_never_written() {
        let (bytes, s) = pick(Indexed::NotOpened, Ok(None)).unwrap();
        assert!(bytes.is_none() && s.missed(), "and that is said");
        assert_eq!((s.place(true), s.place(false)), (PLAIN, PLAIN));
        let got = outcome(Indexed::NotOpened, local(2, false));
        assert_eq!(got, (Some(2), PLAIN, PLAIN));
        let got = outcome(Indexed::NotOpened, local(2, true));
        assert_eq!(got, (Some(2), NEWER, NEWER), "the mark is kept");
        // A browser that has none has nothing to miss.
        assert!(!pick(Indexed::Absent, Ok(None)).unwrap().1.missed());
        assert_eq!(outcome(Indexed::Absent, Ok(None)), (None, PLAIN, PLAIN));
        assert_eq!(
            outcome(Indexed::Absent, local(2, false)),
            (Some(2), PLAIN, PLAIN)
        );
    }

    #[test]
    fn the_mark_is_part_of_the_value() {
        for newer in [false, true] {
            let value = encode_local("QUJD", newer);
            assert_eq!(decode_local(&value), ("QUJD", newer));
        }
        assert_eq!(
            encode_local("QUJD", false),
            "QUJD",
            "as every build wrote it"
        );
    }

    #[test]
    fn a_late_scan_of_another_game_is_not_shown() {
        let (a, b) = (Some([1; 32]), Some([2; 32]));
        let mut scan = SlotScan::default();
        let first = scan.begin(a);
        assert!(scan.takes(first) && scan.is_for(a) && !scan.is_for(b));
        let second = scan.begin(b);
        assert!(!scan.takes(first) && scan.takes(second));
        let again = scan.begin(b);
        assert!(!scan.takes(second) && scan.takes(again), "saved meanwhile");
    }
}
