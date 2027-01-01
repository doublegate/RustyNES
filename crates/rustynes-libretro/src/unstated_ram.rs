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
//! what it did not fill still holds the marks that were put there. From then on the size is the
//! save's: 8 KiB, or 64. A frontend that goes by the first answer all the same writes 64 KiB with
//! the marks behind the save, and that file is read here as one of 8 KiB again.

use rustynes_core::Nes;

/// All of the RAM of an MMC5 board.
const ROOM: usize = 0x1_0000;
/// What a save has without a longer one before it, and one bank of the RAM.
const STATED: usize = 0x2000;

/// The byte at `at` of a buffer that nobody has filled: 64 bytes of `$00` and 64 of `$FF` by
/// turns, as memory often comes up. A frontend may write it to the disk, so it is nothing a
/// chip could not hold; and no game leaves seven banks of exactly this.
const fn mark(at: usize) -> u8 {
    if at & 0x40 == 0 { 0x00 } else { 0xFF }
}

/// What the frontend is shown of such a board.
pub struct Shown {
    /// The save from the start on, and marks behind it if it is not as long.
    bytes: Box<[u8]>,
    /// The same as the core left it. When `bytes` is different, the frontend has written.
    left: Box<[u8]>,
    /// The frontend may still be loading the save.
    waits: bool,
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
            // Whole banks of marks at the end are what nobody has filled. A bank that only ends
            // like one is the file's.
            let marked = |bank: &usize| {
                let at = bank * STATED;
                (at..at + STATED).all(|at| self.bytes[at] == mark(at))
            };
            let unfilled = (1..ROOM / STATED).rev().take_while(marked).count();
            let filled = ROOM - unfilled * STATED;
            if filled == STATED {
                nes.load_save_data(&self.bytes[..STATED]);
                self.show(nes);
                return;
            }
            // Another program's file may end in between. There is nothing behind it.
            self.bytes[filled..].fill(0);
        }
        nes.load_save_data(&self.bytes);
        self.show(nes);
    }

    /// After the console ran or took a state.
    pub fn show(&mut self, nes: &Nes) {
        let save = nes.save_data();
        self.bytes[..save.len()].copy_from_slice(save);
        self.left[..save.len()].copy_from_slice(save);
    }
}
