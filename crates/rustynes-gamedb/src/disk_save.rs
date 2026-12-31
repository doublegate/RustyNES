// SPDX-License-Identifier: GPL-3.0-or-later
//! Whether a disk's save file is whole (v3.8.4).
//!
//! The save of a disk game is its whole disk as the game last left it. The parser of the
//! core takes a file of any length and rounds the number of sides down, as dumps ask for: a
//! save that lost its end started as a disk without its last side, and the next write made
//! that the save. So a host compares the length first, and treats a file of another one as
//! damaged: it keeps a copy, and starts from the original disk.

/// Check the length of a save against `disk`, the length of what the console with the
/// original disk would save now (`Nes::disk_image_bytes`).
///
/// # Errors
///
/// The two lengths, for the player.
pub fn check_len(saved: usize, disk: usize) -> Result<(), String> {
    if saved == disk {
        Ok(())
    } else {
        Err(format!(
            "it is {saved} bytes long, and a save of this disk is {disk}"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::check_len;

    #[test]
    fn only_a_whole_save_is_one() {
        assert!(check_len(131_000, 131_000).is_ok());
        for saved in [0, 65_500, 130_999, 131_001, 196_500] {
            let why = check_len(saved, 131_000).unwrap_err();
            assert!(why.contains(&saved.to_string()) && why.contains("131000"));
        }
    }
}
