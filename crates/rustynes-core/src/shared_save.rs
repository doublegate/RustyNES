//! Save memory that several games have in common (v3.8.3, `T-DATACH-SHARED-MAIN-UNIT`).
//!
//! The Datach Joint ROM System is an adapter the small game cartridges plug into, and its
//! 256-byte EEPROM is part of the adapter: what one game leaves there, the next one finds. A
//! core that runs one cartridge at a time cannot know the other games, so the rule is here
//! and each host keeps the memory where it keeps saves. Which bytes it is about is the
//! board's to say ([`crate::Nes::shared_save_len`]); it is always the start of the save.
//!
//! Each byte has one home. The adapter's are in one record for all the games, and the
//! cartridge's own in the game's save. A save from before v3.8.3 begins with the adapter's
//! memory as that game knew it; those bytes stay as they are ([`image`]) and are where a
//! game starts from while there is no record. So opening a game writes nothing, and nothing
//! a player had is replaced by it. The rules are in `docs/mappers.md`.

use alloc::vec::Vec;

/// The name of the record, without a suffix, for the hosts that name records.
pub const DATACH_MAIN_UNIT: &str = "datach-main-unit";

/// Whether anything was ever written to this memory: a chip that never was reads `$FF`, and
/// a save made before v3.8.2 may have it full of zeros.
#[must_use]
pub fn is_used(bytes: &[u8]) -> bool {
    bytes.iter().any(|&b| b != 0xFF) && bytes.iter().any(|&b| b != 0)
}

/// Whether `live` has to go to the record, for a session that loaded or last stored `seen`.
///
/// Memory nobody has used yet does not become the record: a game that has a save of its own
/// from before would find that empty record in the place of it.
#[must_use]
pub fn changed(seen: &[u8], live: &[u8]) -> bool {
    live != seen && (is_used(live) || is_used(seen))
}

/// [`changed`], for a host that knows whether there is a record (v3.8.4).
///
/// Where there is one, every change goes to it, also from one blank to the other: a game that
/// writes `$FF` over a memory full of zeros has erased it, and the next game was given the
/// zeros. Without one, blank memory still makes none.
#[must_use]
pub fn changed_since(recorded: bool, seen: &[u8], live: &[u8]) -> bool {
    if recorded {
        live != seen
    } else {
        changed(seen, live)
    }
}

/// What a game's own save is to hold: the live save `ram`, with the shared part at its start
/// left as the save has it (`head`). Empty for a game that shares nothing, which leaves
/// `ram`.
#[must_use]
pub fn image(head: &[u8], ram: &[u8]) -> Vec<u8> {
    let mut image = head.to_vec();
    image.extend_from_slice(ram.get(head.len()..).unwrap_or_default());
    image
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shared_part_of_a_games_own_save_stays_as_it_was() {
        assert_eq!(image(&[1, 2], &[8, 9, 3, 4]), [1, 2, 3, 4]);
        assert_eq!(image(&[], &[8, 9]), [8, 9]);
        assert_eq!(image(&[1, 2], &[8, 9]), [1, 2], "nothing of its own");
    }

    #[test]
    fn only_a_change_goes_to_the_record() {
        assert!(changed(&[0xFF, 0xFF], &[1, 0xFF]), "the first use");
        assert!(changed(&[1, 2], &[1, 3]));
        assert!(changed(&[1, 2], &[0xFF, 0xFF]), "erased by the game");
        assert!(!changed(&[1, 2], &[1, 2]));
        assert!(!changed(&[0xFF, 0xFF], &[0xFF, 0xFF]));
        assert!(!changed(&[0, 0], &[0xFF, 0xFF]), "cleared, and never used");
        assert!(!changed_since(false, &[0, 0], &[0xFF, 0xFF]));
        assert!(changed_since(true, &[0, 0], &[0xFF, 0xFF]), "erased");
        assert!(!changed_since(true, &[0, 0], &[0, 0]));
    }
}
