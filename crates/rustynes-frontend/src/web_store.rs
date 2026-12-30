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
//! 4. **What a session was not shown is kept before anything takes its place**
//!    (v3.8.4): a save that an earlier session of the page could not store, beside a
//!    record that session had not read ([`Session::is_apart_from`]); and a copy in
//!    `localStorage` that this session could not read, or did not take ([`Beside`]).
//!
//! The mark of rule 2 stands in the value itself ([`encode_local`]) and not under
//! a key of its own: one `setItem` either happens or does not, so a full store
//! cannot leave a mark beside bytes it is not about. It says when the copy was made
//! (v3.8.4), because the copy is to go once `IndexedDB` has something later, and the
//! browser can refuse that. `IndexedDB` then notes the time ([`Local::unless_over`]):
//! until v3.8.4 the refusal went unnoticed, and the old copy came first at the next
//! visit.

/// Why a stored record was not handed over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreError {
    /// The store did not answer. What it holds is not known.
    Unread(String),
    /// There is a record, and it is not one this program can use.
    Unusable(String),
    /// The page may not use `localStorage` (v3.8.4). It may hold something, and will say so
    /// to nobody: a browser set up like that can still save in `IndexedDB`.
    Shut,
    /// An earlier session of this page has a save that it could not store, and no copy of
    /// that can be kept beside the record (v3.8.4).
    Held(String),
}

impl core::fmt::Display for StoreError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Unread(why) => write!(f, "the browser store could not be read ({why})"),
            Self::Unusable(why) => write!(f, "the stored record cannot be used ({why})"),
            Self::Shut => write!(f, "this page may not use the browser's localStorage"),
            Self::Held(why) => write!(
                f,
                "what was played before is not stored yet, and no copy of it could be kept ({why})"
            ),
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
    /// Set if it was written by a session that had read `IndexedDB`'s record
    /// first, so that it follows from that one: when, in milliseconds since 1970 (0 in a
    /// value of v3.8.3, which did not say).
    pub newer: Option<u64>,
}

impl Local {
    /// This copy, where `IndexedDB` notes that it had something later at `over` while the
    /// copies there were could not be removed. One made after that still counts as newer.
    #[must_use]
    pub fn unless_over(mut self, over: Option<u64>) -> Self {
        self.newer = self.newer.filter(|&at| over.is_none_or(|over| at > over));
        self
    }
}

/// The mark of [`Local::newer`]. `:` is in no base64 text, so neither an older
/// build's value nor this one's can be taken for the other.
const NEWER: &str = "newer:";

/// The text `localStorage` keeps, for base64 text `encoded`.
#[must_use]
pub fn encode_local(encoded: &str, newer: Option<u64>) -> String {
    newer.map_or_else(|| encoded.into(), |at| format!("{NEWER}{at}:{encoded}"))
}

/// Undo [`encode_local`]: the base64 text, and [`Local::newer`].
#[must_use]
pub fn decode_local(value: &str) -> (&str, Option<u64>) {
    let Some(rest) = value.strip_prefix(NEWER) else {
        return (value, None);
    };
    match rest.split_once(':') {
        // A time that is none leaves text that is no base64: the value is damaged.
        Some((at, encoded)) => at.parse().map_or((value, None), |at| (encoded, Some(at))),
        None => (rest, Some(0)),
    }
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

/// What `localStorage` holds that a session does not go on from (v3.8.4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Beside {
    /// Nothing.
    #[default]
    Nothing,
    /// Another save, which stays where it is.
    Another,
    /// It did not say. A save newer than the record may be there.
    Unread,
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
    /// What it holds beside that.
    beside: Beside,
}

/// What a write to `IndexedDB` does about `localStorage`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Copies {
    /// Nothing.
    Leave,
    /// Once stored, remove the copy: this write follows from it.
    Retire,
    /// Look first, since it did not say what it holds. What is found is kept beside the
    /// record before the write, and then removed.
    Find,
}

/// Where a session's next write goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// `IndexedDB`.
    Indexed {
        /// And the copy in `localStorage`.
        copies: Copies,
    },
    /// `localStorage`, marked with [`Local::newer`].
    Local {
        /// The mark.
        newer: bool,
        /// Something else is there, or may be: it is moved to another name first.
        keep_first: bool,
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

    /// Whether the save that an `earlier` session of the page could not store has nothing to
    /// do with the record that this read found (v3.8.4).
    ///
    /// That session began while `IndexedDB` did not open, so it was not shown the record,
    /// and what was played in it does not follow from it. Both are the player's: the record
    /// is the one the game goes on from, as at a next visit, and the other is kept beside
    /// it. Until v3.8.4 the game went on from the other one, and its next write took the
    /// record's place.
    ///
    /// `found` is whether `IndexedDB` had a record.
    #[must_use]
    pub const fn is_apart_from(&self, earlier: Self, found: bool) -> bool {
        found
            && matches!(self.indexed, Answer::Read)
            && !matches!(earlier.indexed, Answer::Read)
            && !earlier.local_was_newer
    }

    /// Where to write, when `IndexedDB` can be opened now or not.
    #[must_use]
    pub const fn place(&self, can_open: bool) -> Place {
        let read = matches!(self.indexed, Answer::Read);
        if read && can_open {
            return Place::Indexed {
                copies: match self.beside {
                    Beside::Unread => Copies::Find,
                    _ if self.local_is_older => Copies::Retire,
                    _ => Copies::Leave,
                },
            };
        }
        // Where it was not read, what `IndexedDB` holds is not known, even if it opens by now.
        Place::Local {
            newer: read || self.local_was_newer,
            keep_first: !matches!(self.beside, Beside::Nothing),
        }
    }

    /// `place` has been written. `settled`: no copy in `localStorage` can come before this
    /// write at the next visit, because it was removed or `IndexedDB` has noted that it is
    /// over.
    pub const fn stored(&mut self, place: Place, settled: bool) {
        match place {
            Place::Local { .. } => {
                self.local_is_older = true;
                self.beside = Beside::Nothing;
            }
            Place::Indexed { copies } if settled => {
                self.local_is_older = false;
                if matches!(copies, Copies::Find) {
                    // What is over may still be there, and is still somebody's save.
                    self.beside = Beside::Another;
                }
            }
            Place::Indexed { .. } => {}
        }
    }
}

/// The record to use, and what the session then knows.
///
/// `local` is `localStorage`'s copy, or why there is one that cannot be used. It
/// counts only where it is the one that would be handed over; that one was there and was not
/// shown is remembered in the session ([`Beside`]).
///
/// # Errors
///
/// The copy in `localStorage` would be the one, and cannot be used. A page that may not use
/// `localStorage` at all ([`StoreError::Shut`]) is no such case: it could never save.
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
    let session = |local: Option<&Local>, beside| Session {
        indexed: answer,
        local_is_older: local.is_some(),
        local_was_newer: local.is_some_and(|l| l.newer.is_some()),
        beside,
    };
    match (indexed, local) {
        (Some(_) | None, Ok(Some(local))) if local.newer.is_some() => {
            let s = session(Some(&local), Beside::Nothing);
            Ok((Some(local.bytes), s))
        }
        (Some(record), local) => {
            let beside = match local {
                Ok(None) => Beside::Nothing,
                Ok(Some(_)) | Err(StoreError::Unusable(_)) => Beside::Another,
                Err(_) => Beside::Unread,
            };
            Ok((Some(record), session(None, beside)))
        }
        (None, Ok(Some(local))) => {
            let s = session(Some(&local), Beside::Nothing);
            Ok((Some(local.bytes), s))
        }
        (None, Err(StoreError::Shut)) => Ok((None, session(None, Beside::Unread))),
        (None, Err(why)) => Err(why),
        (None, Ok(None)) => Ok((None, session(None, Beside::Nothing))),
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
            newer: newer.then_some(5),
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

    const fn indexed(copies: Copies) -> Place {
        Place::Indexed { copies }
    }
    const fn kept(newer: bool, keep_first: bool) -> Place {
        Place::Local { newer, keep_first }
    }
    const INDEXED: Place = indexed(Copies::Leave);
    const RETIRE: Place = indexed(Copies::Retire);
    const NEWER: Place = kept(true, false);
    const PLAIN: Place = kept(false, false);
    /// Another save is in `localStorage`: it is moved away before one is put there.
    const NEWER_BESIDE: Place = kept(true, true);

    /// The ordinary browser, and the copy an old build left in `localStorage`: it
    /// fills an empty slot and never replaces a record.
    #[test]
    fn an_unmarked_copy_never_takes_the_place_of_a_record() {
        let one = || Indexed::Read(Some(vec![1]));
        let none = || Indexed::Read(None);
        assert_eq!(outcome(one(), Ok(None)), (Some(1), INDEXED, NEWER));
        let beside = (Some(1), INDEXED, NEWER_BESIDE);
        assert_eq!(outcome(one(), local(2, false)), beside);
        assert_eq!(outcome(none(), local(2, false)), (Some(2), RETIRE, NEWER));
        assert_eq!(outcome(none(), Ok(None)), (None, INDEXED, NEWER));
        // A copy that cannot be read does not matter beside a good record.
        let bad = || Err(StoreError::Unusable("x".into()));
        assert_eq!(outcome(one(), bad()), beside);
        assert!(pick(none(), bad()).is_err());
    }

    /// v3.8.4: `localStorage` did not say what it holds, which is not "nothing". What it
    /// holds may be the newer save, so it is looked for again and never written over.
    #[test]
    fn a_store_that_did_not_answer_is_asked_again_before_a_write() {
        let one = || Indexed::Read(Some(vec![1]));
        let find = indexed(Copies::Find);
        for why in [StoreError::Unread("x".into()), StoreError::Shut] {
            let got = outcome(one(), Err(why.clone()));
            assert_eq!(got, (Some(1), find, NEWER_BESIDE), "{why}");
        }
        // It would be the only one. A page that may never use the store can still save.
        assert!(pick(Indexed::Read(None), Err("x".into())).is_err());
        let got = outcome(Indexed::Read(None), Err(StoreError::Shut));
        assert_eq!(got, (None, find, NEWER_BESIDE));
        // Until the browser has said that nothing old can come first, it is asked each time.
        let (_, mut s) = pick(one(), Err(StoreError::Shut)).unwrap();
        s.stored(find, false);
        assert_eq!(s.place(true), find);
        s.stored(find, true);
        assert_eq!((s.place(true), s.place(false)), (INDEXED, NEWER_BESIDE));
        // Now it holds this session's own.
        s.stored(NEWER_BESIDE, true);
        assert_eq!((s.place(true), s.place(false)), (RETIRE, NEWER));
    }

    /// v3.8.4: the copy that a later save replaced could not be removed.
    #[test]
    fn a_copy_that_could_not_be_removed_does_not_come_back() {
        let (_, mut s) = pick(Indexed::Read(Some(vec![1])), local(2, true)).unwrap();
        s.stored(RETIRE, false);
        assert_eq!(s.place(true), RETIRE, "it is tried again");
        s.stored(RETIRE, true);
        assert_eq!(s.place(true), INDEXED);
        // The next visit finds it. IndexedDB says that it was over at 5, at 4, or never.
        for (over, first) in [(Some(5), 1), (Some(4), 2), (None, 2)] {
            let left = local(2, true).map(|l| l.map(|l| l.unless_over(over)));
            let got = outcome(Indexed::Read(Some(vec![1])), left);
            assert_eq!(got.0, Some(first), "{over:?}");
        }
        // A value of v3.8.3 does not say when it was made, so any note is about it too.
        let old = Local {
            bytes: vec![2],
            newer: decode_local("newer:QUJD").1,
        };
        assert_eq!(old.clone().unless_over(None).newer, Some(0));
        assert_eq!(old.unless_over(Some(1)).newer, None);
    }

    /// v3.8.4: what was played while `IndexedDB` did not open, and could not be stored
    /// either, does not take the place of the record that is found when it opens again.
    #[test]
    fn what_does_not_follow_from_the_record_is_kept_beside_it() {
        let picked = |i, l| pick(i, l).unwrap().1;
        let read = picked(Indexed::Read(Some(vec![1])), Ok(None));
        for blind in [Indexed::NotOpened, Indexed::Absent] {
            let blind = |l| picked(blind.clone(), l);
            assert!(read.is_apart_from(blind(Ok(None)), true));
            assert!(read.is_apart_from(blind(local(2, false)), true));
            assert!(!read.is_apart_from(blind(Ok(None)), false), "no record");
            // It began from a copy that itself followed from the record.
            assert!(!read.is_apart_from(blind(local(2, true)), true));
            assert!(!blind(Ok(None)).is_apart_from(blind(Ok(None)), true));
        }
        assert!(!read.is_apart_from(read, true));
    }

    /// `IndexedDB` went away after it had been read, and came back.
    #[test]
    fn a_copy_that_follows_from_the_record_is_found_again() {
        let (_, mut s) = pick(Indexed::Read(Some(vec![1])), Ok(None)).unwrap();
        let place = s.place(false);
        assert_eq!(place, NEWER);
        s.stored(place, true);
        assert_eq!(s.place(true), RETIRE, "the same session, opened again");
        s.stored(RETIRE, true);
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
        for newer in [None, Some(0), Some(1_800_000_000_000)] {
            let value = encode_local("QUJD", newer);
            assert_eq!(decode_local(&value), ("QUJD", newer));
        }
        assert_eq!(
            encode_local("QUJD", None),
            "QUJD",
            "as every build wrote it"
        );
        assert_eq!(decode_local("newer:QUJD"), ("QUJD", Some(0)), "v3.8.3");
        assert_eq!(decode_local("newer:x:QUJD").1, None, "damaged");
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
