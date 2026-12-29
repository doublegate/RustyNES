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
//! 2. The first game opened whose copy was ever used founds the shared file.
//! 3. From then on the shared file is what every game gets. A game that comes to it with
//!    a used copy of its own that differs has its whole file set aside first, once.
//!
//! The host does the reading and writing; [`join`] is the decision.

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
    /// The game's own copy of the shared part was used and is replaced: keep its file as
    /// it was, unless that has been done before.
    pub set_aside: bool,
    /// Nothing is shared yet, and this game's copy is what will be: store it.
    pub found: bool,
}

/// Whether memory was ever written: an EEPROM leaves the factory all ones, and a file may
/// have been made of zeros.
fn used(bytes: &[u8]) -> bool {
    bytes.iter().any(|&b| b != 0xFF) && bytes.iter().any(|&b| b != 0)
}

/// Put a game's own save and the shared memory, `len` bytes, together. A shared record of
/// another length must not get here: the host refuses it, as it does a save.
#[must_use]
pub fn join(own: Option<&[u8]>, shared: Option<&[u8]>, len: usize) -> Joined {
    let mine = own.and_then(|own| own.get(..len));
    let Some(shared) = shared.filter(|s| s.len() == len) else {
        return Joined {
            image: own.map(<[u8]>::to_vec),
            set_aside: false,
            found: mine.is_some_and(used),
        };
    };
    let mut image = shared.to_vec();
    image.extend_from_slice(own.and_then(|own| own.get(len..)).unwrap_or(&[]));
    Joined {
        image: Some(image),
        set_aside: mine.is_some_and(|mine| mine != shared && used(mine)),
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
        assert_eq!(join(None, None, 2), joined(None, false, false));
        assert_eq!(
            join(Some(&blank), None, 2),
            joined(Some(&blank), false, false)
        );
        assert_eq!(
            join(Some(&[0; 4]), None, 2),
            joined(Some(&[0; 4]), false, false)
        );
        assert_eq!(join(Some(&a), None, 2), joined(Some(&a), false, true));
        // Shared: it wins, and the game's own part behind it stays.
        assert_eq!(
            join(Some(&b), Some(&[1, 2]), 2),
            joined(Some(&[1, 2, 8, 8]), true, false)
        );
        assert_eq!(
            join(Some(&a), Some(&[1, 2]), 2),
            joined(Some(&a), false, false)
        );
        assert_eq!(
            join(Some(&blank), Some(&[1, 2]), 2),
            joined(Some(&[1, 2, 0xFF, 0xFF]), false, false)
        );
        // A game never saved gets the shared part alone, which its board takes.
        assert_eq!(
            join(None, Some(&[1, 2]), 2),
            joined(Some(&[1, 2]), false, false)
        );
        // A record of another size is not one.
        assert_eq!(join(Some(&a), Some(&[1]), 2), joined(Some(&a), false, true));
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
