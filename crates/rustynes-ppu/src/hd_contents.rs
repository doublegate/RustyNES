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
//!
//! It is fed from inside `Ppu::tick`, so nothing here allocates once [`HdContents::ready`]
//! has: the room is reserved when the telemetry is turned on, and freed with it.

use alloc::vec::Vec;

/// The bytes of one 8x8 tile.
pub type HdTileBytes = [u8; 16];

/// A place that is no tile's: an empty cell, or a tile there was no room for.
pub const NONE: u16 = u16::MAX;

/// The tiles fetched lately, each once.
#[derive(Clone, Debug)]
pub struct HdContents {
    tiles: Vec<HdTileBytes>,
    /// Where each tile is, found by its hash and then the cells after it. `NONE` where
    /// there is none. A power of two long.
    cells: Vec<u16>,
    /// For [`Self::compact`]: the new place of each old one.
    moved: Vec<u16>,
    /// For each of the 512 tile addresses, the CHR-ROM tile last fetched there
    /// (`HD_CHR_RAM` for RAM, whose bytes say nothing until they are read) and its place.
    last: [(u32, u16); 512],
}

impl HdContents {
    /// Past this many the list is due to be gone through. A picture shows fewer: 241
    /// lines of at most 34 background tiles and 64 sprites fetch 23,618.
    const DUE: usize = 24_576;
    /// So a frame that starts with that many still has room.
    const ROOM: usize = 2 * Self::DUE;
    const CELLS: usize = 1 << 17;

    pub const fn new() -> Self {
        Self {
            tiles: Vec::new(),
            cells: Vec::new(),
            moved: Vec::new(),
            last: [(crate::ppu::HD_CHR_RAM, NONE); 512],
        }
    }

    /// [`Self::new`], with all the memory it will ever have.
    pub fn ready() -> Self {
        Self {
            tiles: Vec::with_capacity(Self::ROOM),
            cells: alloc::vec![NONE; Self::CELLS],
            moved: alloc::vec![NONE; Self::ROOM],
            ..Self::new()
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

    /// The same number no longer means the same bytes.
    pub const fn forget_last(&mut self) {
        self.last = [(crate::ppu::HD_CHR_RAM, NONE); 512];
    }

    /// Where to start looking for `bytes`.
    const fn hash(bytes: HdTileBytes) -> usize {
        // Both halves through an odd multiplier each, the top bits of their sum.
        let v = u128::from_le_bytes(bytes);
        let mix = (v as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ ((v >> 64) as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
        (mix.wrapping_mul(0xFF51_AFD7_ED55_8CCD) >> (64 - Self::CELLS.trailing_zeros())) as usize
    }

    /// The place of `bytes`, a new one if it has none. `NONE` with no room left, which a
    /// host could only bring about by loading states without ever running a frame; whoever
    /// asks for its bytes finds none.
    fn keep(&mut self, bytes: HdTileBytes) -> u16 {
        if self.cells.is_empty() {
            return NONE;
        }
        let mut cell = Self::hash(bytes);
        // It ends: there are more cells than places.
        while let Some(tile) = self.tiles.get(usize::from(self.cells[cell])) {
            if *tile == bytes {
                return self.cells[cell];
            }
            cell = (cell + 1) % Self::CELLS;
        }
        if self.tiles.len() == Self::ROOM {
            return NONE;
        }
        let place = self.tiles.len() as u16;
        self.tiles.push(bytes);
        self.cells[cell] = place;
        place
    }

    pub const fn is_full(&self) -> bool {
        self.tiles.len() > Self::DUE
    }

    /// Keep only the places that `each` hands over, and put the new ones in their stead.
    /// It is called twice: once to see them, once to change them.
    pub fn compact(&mut self, mut each: impl FnMut(&mut dyn FnMut(&mut u16))) {
        const USED: u16 = 0;
        self.moved.fill(NONE);
        each(&mut |place| {
            if let Some(used) = self.moved.get_mut(usize::from(*place)) {
                *used = USED;
            }
        });
        let mut kept = 0;
        for old in 0..self.tiles.len() {
            if self.moved[old] == USED {
                self.moved[old] = kept as u16;
                self.tiles[kept] = self.tiles[old];
                kept += 1;
            }
        }
        each(&mut |place| {
            *place = self.moved.get(usize::from(*place)).copied().unwrap_or(NONE);
        });
        self.tiles.truncate(kept);
        self.cells.fill(NONE);
        for place in 0..kept {
            let mut cell = Self::hash(self.tiles[place]);
            while self.cells[cell] != NONE {
                cell = (cell + 1) % Self::CELLS;
            }
            self.cells[cell] = place as u16;
        }
        self.last.fill((crate::ppu::HD_CHR_RAM, NONE));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ppu::HD_CHR_RAM;

    #[test]
    fn each_tile_is_kept_once_and_rom_is_read_once() {
        let mut c = HdContents::ready();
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
        let mut c = HdContents::ready();
        let memory = |c: &HdContents| (c.tiles.as_ptr(), c.tiles.capacity(), c.cells.as_ptr());
        let before = memory(&c);
        for i in 0..=u16::try_from(HdContents::DUE).unwrap() {
            let mut bytes = [0; 16];
            bytes[..2].copy_from_slice(&i.to_le_bytes());
            c.place(0, HD_CHR_RAM, || bytes);
        }
        assert!(c.is_full());
        let mut shown = [24_000u16, 3, 24_000, NONE];
        c.compact(|f| shown.iter_mut().for_each(f));
        assert!(!c.is_full());
        assert_eq!(shown, [1, 0, 1, NONE]);
        let tile = |i: u16| {
            let mut bytes = [0; 16];
            bytes[..2].copy_from_slice(&i.to_le_bytes());
            bytes
        };
        assert_eq!(c.tiles(), [tile(3), tile(24_000)]);
        assert_eq!(c.place(0, HD_CHR_RAM, || tile(24_000)), 1, "found again");
        assert_eq!(c.place(0, HD_CHR_RAM, || tile(4)), 2, "and this one is new");
        // Full to the last place, and past it.
        for i in 0..u16::MAX {
            c.place(0, HD_CHR_RAM, || tile(i));
        }
        assert_eq!(c.tiles().len(), HdContents::ROOM);
        assert_eq!(c.place(0, HD_CHR_RAM, || [9; 16]), NONE);
        assert_eq!(c.place(0, HD_CHR_RAM, || tile(3)), 0);
        assert_eq!(memory(&c), before, "not one allocation");
    }
}
