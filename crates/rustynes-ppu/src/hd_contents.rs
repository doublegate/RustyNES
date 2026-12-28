//! The tiles an HD pack names by what is in them (v3.8.3, `T-HDPACK-CONTENT-AT-FETCH`).
//!
//! A pack names a tile of CHR-ROM by its number and any other by its 16 bytes. Those have to
//! be read when the PPU fetches the tile: read after the frame, through the banks mapped by
//! then, a game that switches banks inside a frame, or writes a tile after it was drawn, was
//! matched by another tile. So each fetch looks at the whole tile once, by a peek that
//! changes nothing, and the pixel's record says which of the tiles kept here it was.
//!
//! The list goes on from frame to frame, since a pixel can be of a tile fetched before the
//! frame ended and most tiles are in every frame. [`HdContents::is_full`] says when it is
//! time to drop those no pixel shows any more.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

/// The bytes of one 8x8 tile.
pub type HdTileBytes = [u8; 16];

/// The tiles fetched lately, each once.
#[derive(Clone, Debug)]
pub struct HdContents {
    tiles: Vec<HdTileBytes>,
    known: BTreeMap<HdTileBytes, u16>,
    /// For each of the 512 tile addresses, the CHR-ROM tile last fetched there
    /// (`HD_CHR_RAM` for RAM, whose bytes say nothing until they are read) and its place.
    last: [(u32, u16); 512],
}

impl HdContents {
    /// Past this many the list is due to be gone through: far more than one frame's 41
    /// fetches a line, and far enough from what a `u16` counts for the next frame's.
    const DUE: usize = 40_000;

    pub const fn new() -> Self {
        Self {
            tiles: Vec::new(),
            known: BTreeMap::new(),
            last: [(crate::ppu::HD_CHR_RAM, 0); 512],
        }
    }

    pub fn tiles(&self) -> &[HdTileBytes] {
        &self.tiles
    }

    /// The place of the tile just fetched at `base` (`$0000` to `$1FF0`), CHR-ROM tile
    /// `index` or `HD_CHR_RAM`. `read` is asked only for what is not known already.
    pub fn place(&mut self, base: u16, index: u32, read: impl FnOnce() -> HdTileBytes) -> u16 {
        let at = usize::from((base >> 4) & 0x1FF);
        let (last_index, last_place) = self.last[at];
        if index != crate::ppu::HD_CHR_RAM && index == last_index {
            return last_place;
        }
        let bytes = read();
        let place = if self.tiles.get(usize::from(last_place)) == Some(&bytes) {
            last_place
        } else {
            self.keep(bytes)
        };
        self.last[at] = (index, place);
        place
    }

    fn keep(&mut self, bytes: HdTileBytes) -> u16 {
        *self.known.entry(bytes).or_insert_with(|| {
            // It cannot reach this many: `is_full` is heeded every frame.
            let place = u16::try_from(self.tiles.len()).unwrap_or(u16::MAX);
            self.tiles.push(bytes);
            place
        })
    }

    pub const fn is_full(&self) -> bool {
        self.tiles.len() > Self::DUE
    }

    /// Keep only the places in `used`, and put the new ones in their stead.
    pub fn compact<'a>(&mut self, used: impl Iterator<Item = &'a mut u16>) {
        let old = core::mem::replace(self, Self::new());
        for place in used {
            *place = old
                .tiles
                .get(usize::from(*place))
                .map_or(0, |bytes| self.keep(*bytes));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ppu::HD_CHR_RAM;

    #[test]
    fn each_tile_is_kept_once_and_rom_is_read_once() {
        let mut c = HdContents::new();
        let a = c.place(0x0010, HD_CHR_RAM, || [1; 16]);
        let b = c.place(0x0010, HD_CHR_RAM, || [2; 16]);
        assert_ne!(a, b, "the same address, written in between");
        assert_eq!(c.place(0x1FF0, HD_CHR_RAM, || [1; 16]), a);
        assert_eq!(c.tiles(), [[1; 16], [2; 16]]);
        let rom = c.place(0x0020, 7, || [3; 16]);
        assert_eq!(c.place(0x0020, 7, || unreachable!("known")), rom);
        assert_ne!(c.place(0x0020, 8, || [4; 16]), rom, "another bank");
    }

    #[test]
    fn a_long_game_keeps_what_is_shown() {
        let mut c = HdContents::new();
        for i in 0..=u16::try_from(HdContents::DUE).unwrap() {
            let mut bytes = [0; 16];
            bytes[..2].copy_from_slice(&i.to_le_bytes());
            c.place(0, HD_CHR_RAM, || bytes);
        }
        assert!(c.is_full());
        let mut shown = [40_000u16, 3, 40_000];
        c.compact(shown.iter_mut());
        assert!(!c.is_full());
        assert_eq!(shown, [0, 1, 0]);
        assert_eq!(c.tiles()[0][..2], 40_000u16.to_le_bytes());
        assert_eq!(c.tiles()[1][..2], 3u16.to_le_bytes());
    }
}
