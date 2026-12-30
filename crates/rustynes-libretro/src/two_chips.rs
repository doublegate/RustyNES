//! The save of an MMC1 board with two RAM chips, one of which has the battery (v3.8.3,
//! `T-MMC1-SOROM-NVRAM-BANK`).
//!
//! What is saved there is 8 KiB, the second chip. The frontend goes on seeing 16 KiB, as up
//! to v3.8.2, because it loads a `.srm` by copying its start: with 8 KiB asked for, a file
//! of 16 would put the first chip's bytes into the second. So the `.srm` keeps its size and
//! an older core reads it.
//!
//! The 16 KiB are a buffer of the core's own ([`Shown`]) and not the board's memory, for the
//! sake of the first half, which has nothing of the first chip. An SZROM's file from before v3.8.3 has its
//! save there, and nothing behind it. The first chip's scratch bytes in that place made
//! today's file look the same while the game had saved nothing, and the next start took
//! them for the save (review on #863).
//!
//! The frontend fills the buffer after `retro_load_game` and does not say with how much. The
//! second half is therefore marked beforehand, and when the console first runs, or first
//! takes a state, [`Shown::take`] sees what came.

use rustynes_core::Nes;

/// What the second half holds until the frontend has filled it: an erased chip.
///
/// A frontend that leaves before the first frame writes it into the `.srm`, and does not say so
/// before; so it has to be something a save may hold (it was a text; review on #863). It is
/// taken for "nothing came" at the next start, like a file of 8 KiB, and then the first half
/// is the save. So a save that is all this has it in both halves ([`Shown::show`]). The one
/// file misread is a v3.8.2 one with such a save: its first chip's bytes are then the save.
const MARK: u8 = 0xFF;

/// What the frontend is shown of such a board.
pub struct Shown {
    /// Nothing, and then the save.
    bytes: Box<[u8]>,
    /// The second half as the core left it. When it is another one, the frontend has written.
    left: Box<[u8]>,
    /// The frontend may still be loading the save.
    waits: bool,
}

impl Shown {
    /// Before the frontend loads a `.srm`: `None` for every board that shows what it saves.
    pub fn new(nes: &Nes) -> Option<Self> {
        let len = nes.save_data().len();
        if !nes.has_battery() || len == 0 || nes.longer_save_len() != Some(2 * len) {
            return None;
        }
        let mut bytes = vec![0; 2 * len];
        bytes[len..].fill(MARK);
        Some(Self {
            bytes: bytes.into(),
            left: vec![MARK; len].into(),
            waits: true,
        })
    }

    /// How long the buffer is.
    pub const fn len(&self) -> usize {
        self.bytes.len()
    }

    /// The buffer. It stays in its place for as long as the game is loaded.
    pub fn bytes_mut(&mut self) -> &mut [u8] {
        &mut self.bytes
    }

    /// Before the console runs, or gives or takes a state: what the frontend has written is
    /// the save.
    ///
    /// The first time that is a file. One with both halves is the board's to read. One of
    /// 8 KiB, another program's, ends before the second half and is the save. Later it is the
    /// second half alone, which a frontend may set in netplay.
    pub fn take(&mut self, nes: &mut Nes) {
        let (first, second) = self.bytes.split_at(self.left.len());
        let written = second != &*self.left;
        if std::mem::take(&mut self.waits) {
            nes.load_save_data(if written { &self.bytes } else { first });
        } else if written {
            nes.load_save_data(second);
        } else {
            return;
        }
        self.show(nes);
    }

    /// After the console ran or took a state.
    pub fn show(&mut self, nes: &Nes) {
        let (first, second) = self.bytes.split_at_mut(self.left.len());
        second.copy_from_slice(nes.save_data());
        let erased = second.iter().all(|&b| b == MARK);
        first.fill(if erased { MARK } else { 0 });
        self.left.copy_from_slice(second);
    }
}
