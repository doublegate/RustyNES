//! Save memory that belongs to no one cartridge (v3.8.3, `T-DATACH-SHARED-MAIN-UNIT`).
//!
//! The Datach is an adapter with an EEPROM of its own, and every Datach game plugs into
//! it: `INES_Mapper_157` asks that its 256 bytes be kept in a file of their own, shared by
//! those games as the hardware shares them. A board says how much of its save data that is
//! ([`crate::Nes::shared_save_len`]); it is always the start of it.
//!
//! Until v3.8.3 each game kept a copy, so a player can have several that differ. The rule
//! here loses none of them:
//!
//! 1. A game's own file goes on holding the whole save, the shared part included. An older
//!    version and another emulator read it as before.
//! 2. The first game opened whose copy was ever used founds the shared file. A copy that
//!    never was does not: a game that has saved only to its own cartridge would otherwise
//!    put erased memory in the place of what the next game brings.
//! 3. From then on the shared file is what every game gets. What a game's own file holds
//!    instead is an old version of it, or something that was never shared: a v3.8.2 save,
//!    a file the player put there, the progress of a session that could not share. The
//!    host keeps the shared bytes a game last had beside its save to tell the two apart,
//!    and in the second case sets the whole file aside before it is replaced. Without
//!    that record it sets one copy too many aside, and never one too few.
//! 4. A file that cannot be read, or has a length nobody takes, is not written over. The
//!    whole table is in `docs/mappers.md`.
//!
//! The host does the reading and writing; [`join`] and [`place_for`] are the decisions.

use alloc::vec::Vec;

/// The name a host files the Datach main unit's memory under.
pub const DATACH_MAIN_UNIT: &str = "datach-main-unit";

/// How many different saves of one game are set aside at the most.
pub const COPIES: usize = 9;

/// What becomes of a game's save when it is opened beside the shared one ([`join`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Joined {
    /// The save to load, or `None` for a game that starts with none.
    pub image: Option<Vec<u8>>,
    /// The game's own copy of the shared part is replaced and is not known to be an old
    /// version of it: keep its file as it was ([`place_for`]).
    pub set_aside: bool,
    /// Nothing is shared yet, or nothing that was ever used, and this game's copy is what
    /// will be: store it.
    pub found: bool,
}

/// Whether an adapter's memory was ever written: an EEPROM leaves the factory all ones, and a file may
/// have been made of zeros.
#[must_use]
pub fn is_used(bytes: &[u8]) -> bool {
    bytes.iter().any(|&b| b != 0xFF) && bytes.iter().any(|&b| b != 0)
}

/// Put a game's own save and the shared memory, `len` bytes, together. `had` is the shared
/// memory as this game last had it, if that is known.
///
/// Only files that are right get here: the host refuses an own save of a length the board
/// does not take, and a shared record that is not `len` bytes, and changes neither.
#[must_use]
pub fn join(own: Option<&[u8]>, shared: Option<&[u8]>, had: Option<&[u8]>, len: usize) -> Joined {
    let mine = own.and_then(|own| own.get(..len));
    // A copy that is not an old version of the shared memory. Such a version may be used
    // where the shared one is not: another game has erased it since.
    let brings = mine.is_some_and(|mine| is_used(mine) && Some(mine) != had);
    let founds = brings && !shared.is_some_and(is_used);
    let Some(shared) = shared.filter(|_| !founds) else {
        return Joined {
            image: own.map(<[u8]>::to_vec),
            set_aside: false,
            // Also an old version, if the file is gone.
            found: mine.is_some_and(is_used),
        };
    };
    let mut image = shared.to_vec();
    image.extend_from_slice(own.and_then(|own| own.get(len..)).unwrap_or(&[]));
    Joined {
        image: Some(image),
        set_aside: brings && mine != Some(shared),
        found: false,
    }
}

/// One of the [`COPIES`] names a save can be set aside under.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Copy {
    /// Nothing has it.
    Free,
    /// A save set aside before.
    Of(Vec<u8>),
    /// Something that cannot be read: not to be written over.
    Unknown,
}

/// Where `own` is to be set aside, from what the names hold, in their order. `Ok(None)`:
/// it is there already.
///
/// # Errors
///
/// Every name is taken. The save must then not be replaced.
pub fn place_for(
    own: &[u8],
    names: impl IntoIterator<Item = Copy>,
) -> Result<Option<usize>, &'static str> {
    let mut free = None;
    for (i, name) in names.into_iter().take(COPIES).enumerate() {
        match name {
            Copy::Of(kept) if kept == own => return Ok(None),
            Copy::Free if free.is_none() => free = Some(i),
            _ => {}
        }
    }
    free.map(Some)
        .ok_or("every name for a copy of the game's own save is taken")
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    #[test]
    fn the_first_used_copy_founds_the_shared_one_and_the_others_are_set_aside() {
        let (a, b, blank) = ([1u8, 2, 9, 9], [3u8, 4, 8, 8], [0xFFu8; 4]);
        let joined = |image: Option<&[u8]>, set_aside, found| Joined {
            image: image.map(<[u8]>::to_vec),
            set_aside,
            found,
        };
        // Nothing shared: the game keeps what it has.
        assert_eq!(join(None, None, None, 2), joined(None, false, false));
        assert_eq!(
            join(Some(&blank), None, None, 2),
            joined(Some(&blank), false, false)
        );
        assert_eq!(
            join(Some(&[0; 4]), None, None, 2),
            joined(Some(&[0; 4]), false, false)
        );
        assert_eq!(join(Some(&a), None, None, 2), joined(Some(&a), false, true));
        // Shared: it wins, and the game's own part behind it stays.
        assert_eq!(
            join(Some(&b), Some(&[1, 2]), None, 2),
            joined(Some(&[1, 2, 8, 8]), true, false)
        );
        assert_eq!(
            join(Some(&a), Some(&[1, 2]), None, 2),
            joined(Some(&a), false, false)
        );
        assert_eq!(
            join(Some(&blank), Some(&[1, 2]), None, 2),
            joined(Some(&[1, 2, 0xFF, 0xFF]), false, false)
        );
        // A game never saved gets the shared part alone, which its board takes.
        assert_eq!(
            join(None, Some(&[1, 2]), None, 2),
            joined(Some(&[1, 2]), false, false)
        );
        // An old version of the shared memory is not worth a copy, whatever is known of
        // it later; anything else is.
        let had = |had: &[u8]| join(Some(&b), Some(&[1, 2]), Some(had), 2).set_aside;
        assert!(!had(&[3, 4]));
        assert!(had(&[1, 2]), "the player's own file, say");
        // A shared one that was never used gives way to a used copy, unless that is the
        // version from before it was erased.
        for unused in [[0xFF; 2], [0; 2]] {
            let join = |had| join(Some(&b), Some(&unused), had, 2);
            assert_eq!(join(None), joined(Some(&b), false, true));
            let erased = [unused[0], unused[1], 8, 8];
            assert_eq!(join(Some(&[3, 4])), joined(Some(&erased), false, false));
        }
        assert!(!join(Some(&blank), Some(&[0xFF; 2]), None, 2).found);
    }

    #[test]
    fn a_copy_is_kept_once_and_never_in_anothers_place() {
        let of = |b: u8| Copy::Of(vec![b]);
        assert_eq!(place_for(&[1], [Copy::Free]), Ok(Some(0)));
        assert_eq!(
            place_for(&[1], [of(2), Copy::Free, Copy::Free]),
            Ok(Some(1))
        );
        assert_eq!(place_for(&[1], [Copy::Free, of(1)]), Ok(None), "there");
        assert_eq!(place_for(&[1], [Copy::Unknown, Copy::Free]), Ok(Some(1)));
        let full = core::iter::repeat_n(of(2), COPIES).chain([Copy::Free]);
        assert!(place_for(&[1], full).is_err());
    }
}
