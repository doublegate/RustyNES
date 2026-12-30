//! Where a host keeps a copy of a player's save before it writes that save in a new form
//! (v3.8.3): under the first of a few names that is free. Which names is the host's to say.

use alloc::vec::Vec;

/// How many names there are for the copies of one save.
pub const COPIES: usize = 9;

/// What one of the names holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Copy {
    /// Nothing has it.
    Free,
    /// An earlier copy.
    Of(Vec<u8>),
    /// Something that cannot be read: not to be written over.
    Unknown,
}

/// Where the copy of `own` goes, from what the names hold, in their order. `Ok(None)`: one
/// of them has it already.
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
