// SPDX-License-Identifier: GPL-3.0-or-later
//! The save of an MMC5 game whose iNES 1.0 header cannot say how much RAM there is (v3.8.4).
//!
//! Such a game is saved with 8 KiB, unless the save it came with has all 64 KiB, which is what
//! this project's `MiSTer` core writes ([`rustynes_core::Nes::accepts_save_len`]). A frontend
//! does not say how long the `.srm` is that it found. It asks how much room there is and copies
//! that much of the file, so with 8 KiB of room a longer file lost seven banks, in the console
//! and then on the disk.
//!
//! So the room is 64 KiB, in a buffer of the core's own ([`Shown`]), until the console first
//! runs or first takes a state. By then the frontend has filled it, as far as the file goes, and
//! what it did not fill still holds the marks that were put there: bytes that follow no rule a
//! game has, so that where they begin is where the file ended. A file of whole banks arrives to
//! the byte. (One that ends inside a bank, which no battery RAM does, loses what its last bytes
//! have in common with the marks, or keeps up to 15 marks before the bank's end.) From then on the size is the
//! save's: 8 KiB, or 64. A frontend that goes by the first answer all the same writes 64 KiB with
//! the marks behind the save, and that file is read here as one of 8 KiB again. One that clears
//! the buffer before it copies takes the marks away, and the save is 64 KiB with zeros behind it
//! from then on, which loses nothing. The interface has no other way to learn the length: neither
//! the memory calls nor an environment call names the file or its size.

use rustynes_core::Nes;

/// All of the RAM of an MMC5 board.
const ROOM: usize = 0x1_0000;
/// What a save has without a longer one before it, and one bank of the RAM.
const STATED: usize = 0x2000;

/// How many marks there have to be before the end of a bank for them to be what nobody has
/// filled. Fewer are chance, and the file's: one byte in 256 is the same as the mark in its
/// place.
const SURE: usize = 16;

/// The byte at `at` of a buffer that nobody has filled, a hash of its place. (Not a pattern like
/// the one memory comes up with, `$00` and `$FF` by turns: a save may end with that.)
fn mark(at: usize) -> u8 {
    let x = u32::try_from(at).unwrap_or(0).wrapping_mul(0x9E37_79B1);
    let x = (x ^ x >> 15).wrapping_mul(0x85EB_CA77);
    (x ^ x >> 13).to_be_bytes()[0]
}

/// What the frontend is shown of such a board.
pub struct Shown {
    /// The save from the start on, and marks behind it if it is not as long.
    bytes: Box<[u8]>,
    /// The same as the core left it. When `bytes` is different, the frontend has written.
    left: Box<[u8]>,
    /// The frontend may still be loading the save.
    waits: bool,
    /// The save was all of the RAM when it was shown last.
    long: bool,
}

impl Shown {
    /// Before the frontend loads a `.srm`: `None` for every other board.
    pub fn new(nes: &Nes) -> Option<Self> {
        let either = nes.save_data().len() == STATED && nes.accepts_save_len(ROOM);
        if !nes.has_battery() || !either {
            return None;
        }
        let bytes: Box<[u8]> = (0..ROOM).map(mark).collect();
        let mut shown = Self {
            left: bytes.clone(),
            bytes,
            waits: true,
            long: false,
        };
        shown.show(nes);
        Some(shown)
    }

    /// How much there is to load or to store. See the module's text.
    pub fn len(&self, nes: &Nes) -> usize {
        if self.waits {
            ROOM
        } else {
            nes.save_data().len()
        }
    }

    /// The buffer. It stays in its place, and as large, for as long as the game is loaded.
    pub fn bytes_mut(&mut self) -> &mut [u8] {
        &mut self.bytes
    }

    /// Before the console runs, or gives or takes a state: what the frontend has written is
    /// the save, as long as it has written.
    pub fn take(&mut self, nes: &mut Nes) {
        self.waits = false;
        if self.bytes == self.left {
            return;
        }
        if nes.save_data().len() == STATED {
            // The marks at the end are what nobody has filled.
            let marked = |&at: &usize| self.bytes[at] == mark(at);
            let unfilled = (STATED..ROOM).rev().take_while(marked).count();
            let end = ROOM - unfilled;
            // The file ended there or, if its own last bytes are by chance the same, a little
            // later. Battery RAM comes in whole banks, so a few bytes before the end of one are
            // the file's.
            let bank_end = end.next_multiple_of(STATED);
            let filled = if bank_end - end < SURE { bank_end } else { end };
            if filled == STATED {
                let taken = nes.load_save_data(&self.bytes[..STATED]);
                debug_assert!(taken, "8 KiB is a length the board takes");
                self.show(nes);
                return;
            }
            // Another program's file may end in between. There is nothing behind it.
            self.bytes[filled..].fill(0);
        }
        let taken = nes.load_save_data(&self.bytes);
        debug_assert!(taken, "and so is all of its RAM");
        self.show(nes);
    }

    /// After the console ran or took a state.
    pub fn show(&mut self, nes: &Nes) {
        let save = nes.save_data();
        if std::mem::replace(&mut self.long, save.len() == ROOM) && save.len() == STATED {
            // Cleared since. What is behind it now is nobody's again.
            for at in STATED..ROOM {
                self.bytes[at] = mark(at);
            }
            self.left.copy_from_slice(&self.bytes);
        }
        self.bytes[..save.len()].copy_from_slice(save);
        self.left[..save.len()].copy_from_slice(save);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn console() -> Nes {
        of_header(0)
    }

    fn of_header(byte_8: u8) -> Nes {
        let mut rom = b"NES\x1A".to_vec();
        rom.extend_from_slice(&[2, 1, 0x52, 0, byte_8]);
        rom.resize(16 + 0x8000 + 0x2000, 0);
        Nes::from_rom(&rom).expect("an MMC5")
    }

    /// What a game gets from a file, as the core finds it in the buffer.
    fn taken(file: &[u8]) -> Vec<u8> {
        let mut nes = console();
        let mut shown = Shown::new(&nes).expect("either length");
        shown.bytes_mut()[..file.len()].copy_from_slice(file);
        shown.take(&mut nes);
        nes.save_data().to_vec()
    }

    /// `len` bytes that are not the marks, but for the last `same`, which are.
    fn ending_like_marks(len: usize, same: usize) -> Vec<u8> {
        (0..len)
            .map(|at| if at + same < len { !mark(at) } else { mark(at) })
            .collect()
    }

    /// A file of whole banks arrives to the byte, though its last ones are by chance what the
    /// core had put there.
    #[test]
    fn a_file_of_whole_banks_keeps_its_last_bytes() {
        for banks in 1..=8 {
            let len = banks * STATED;
            for same in [0, 1, 2, SURE - 1] {
                let file = ending_like_marks(len, same);
                let mut want = file.clone();
                want.resize(if banks == 1 { STATED } else { ROOM }, 0);
                assert!(taken(&file) == want, "{banks} banks, {same}");
            }
            // So many in a row are nobody's. By chance that is one file in 2^128. (The first bank
            // is the board's own RAM until a file fills it, and has no marks.)
            for same in [SURE, SURE + 1] {
                let file = ending_like_marks(len, same);
                let mut want = file[..len - if banks == 1 { 0 } else { same }].to_vec();
                want.resize(if banks == 1 { STATED } else { ROOM }, 0);
                assert!(taken(&file) == want, "{banks} banks, {same}");
            }
        }
    }

    /// A file that ends inside a bank, which no battery RAM does: none of the core's bytes stay
    /// in it but where fewer than [`SURE`] are missing to the bank's end. What is equal to them
    /// at its own end is taken for theirs.
    #[test]
    fn a_file_of_an_odd_length_loses_no_more_than_what_looks_like_marks() {
        for bank in 1..=7 {
            for len in [
                bank * STATED + 1,
                (bank + 1) * STATED - SURE,
                (bank + 1) * STATED - 1,
            ] {
                let file = ending_like_marks(len, 0);
                let got = taken(&file);
                assert_eq!(got.len(), ROOM, "{len}");
                assert!(got[..len] == file, "{len}");
                let end = len.next_multiple_of(STATED);
                let kept = end - len < SURE;
                assert!((len..end).all(|at| got[at] == if kept { mark(at) } else { 0 }));
                assert!(got[end..].iter().all(|&byte| byte == 0), "{len}");
            }
            let len = bank * STATED + 100;
            let got = taken(&ending_like_marks(len, 2));
            assert!(got[..len - 2] == ending_like_marks(len, 2)[..len - 2]);
            assert!(got[len - 2..].iter().all(|&byte| byte == 0));
        }
    }

    /// An iNES 1.0 header's byte 8 is not read: whatever it says, there is the same room.
    #[test]
    fn byte_8_of_the_header_changes_nothing() {
        for byte in [0, 1, 4, 8, 0xFF] {
            let nes = of_header(byte);
            assert_eq!(Shown::new(&nes).map(|shown| shown.len(&nes)), Some(ROOM));
        }
    }

    /// The board's save becomes short again when it is cleared. What the buffer had behind it
    /// does not come back with the frontend's next write.
    #[test]
    fn a_save_that_became_short_stays_short() {
        let mut nes = console();
        let mut shown = Shown::new(&nes).expect("either length");
        shown.bytes_mut().fill(0x64);
        shown.take(&mut nes);
        assert_eq!(nes.save_data(), vec![0x64; ROOM]);
        nes.clear_save_data();
        shown.show(&nes);
        assert_eq!(shown.len(&nes), STATED);
        shown.bytes_mut()[7] = 1;
        shown.take(&mut nes);
        assert_eq!((nes.save_data().len(), nes.save_data()[7]), (STATED, 1));
        assert!(nes.save_data()[8..].iter().all(|&byte| byte == 0));
    }
}
