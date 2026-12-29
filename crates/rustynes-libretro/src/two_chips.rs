//! The save of an MMC1 board with two RAM chips, one of which has the battery (v3.8.3,
//! `T-MMC1-SOROM-NVRAM-BANK`).
//!
//! What is saved there is 8 KiB, the second chip. The frontend goes on seeing the 16 KiB of
//! both, as up to v3.8.2, because it loads a `.srm` by copying its start: with 8 KiB asked
//! for, a file of 16 would put the first chip's bytes into the second. So the `.srm` keeps
//! its size, an older core reads it, and the first chip's half of it is not used.
//!
//! The frontend fills the buffer after `retro_load_game` and does not say with how much. The
//! second chip is therefore marked beforehand ([`mark`]), and when the console first runs, or
//! first takes a state, [`take`] sees what came.

use rustynes_core::Nes;

/// What the second chip holds until the frontend has filled it.
const MARK: &[u8; 32] = b"RustyNES: no save was loaded yet";

/// The bytes of one chip of nothing but marks.
fn marks(len: usize) -> impl Iterator<Item = u8> {
    MARK.iter().copied().cycle().take(len)
}

/// Whether the frontend is shown more than the board saves.
pub fn is_board(nes: &Nes) -> bool {
    nes.has_battery()
        && nes
            .longer_save_len()
            .is_some_and(|len| len == nes.sram().len())
}

/// Before the frontend loads a `.srm`: mark the save, if this is such a board.
pub fn mark(nes: &mut Nes) -> bool {
    let is_board = is_board(nes);
    if is_board {
        let save = nes.save_data_mut();
        let len = save.len();
        save.iter_mut().zip(marks(len)).for_each(|(b, m)| *b = m);
    }
    is_board
}

/// After it did: give the second chip its save and empty the first, as at power-on.
///
/// A file with both chips is the board's to read. A file of 8 KiB, another program's, ends
/// before the second chip and is that chip's save. With no file there is none.
pub fn take(nes: &mut Nes) {
    let both = nes.sram().to_vec();
    let len = nes.save_data().len();
    let (first, second) = both.split_at(len);
    if second.iter().copied().eq(marks(len)) {
        nes.load_save_data(first);
    } else {
        nes.load_save_data(&both);
    }
    nes.sram_mut()[..len].fill(0);
}
