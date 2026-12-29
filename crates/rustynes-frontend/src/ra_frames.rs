// SPDX-License-Identifier: GPL-3.0-or-later
//! The frames `RetroAchievements` has still to look at (v3.8.3).
//!
//! `rc_client` lives on the window's thread and the game runs on another. Until v3.8.3
//! the emulation thread posted one wakeup for a turn, and the window's thread then
//! evaluated the achievements once, against whatever was in memory by then. So of three
//! frames caught up in one turn one was counted; a value that stood for a single frame
//! could be missed or, if the window was busy, every queued wakeup read the same later
//! memory; and a rewind step counted as a frame played.
//!
//! Now each frame that was played to its end leaves a copy of the memory achievements
//! read, under the lock it ran with, and the window's thread evaluates them one by one
//! and in order. A rewind step, a frame a breakpoint stopped inside, and a race that
//! waits for its ghost leave none.
//!
//! The copy is the console's 2 KiB of work RAM and what the cartridge shows at
//! `$6000-$7FFF`: 10 KiB, taken only while a game's achievements are loaded. Anything else
//! (registers, `$4020-$5FFF`, program ROM, which a bank switch changes) is kept address by
//! address: what an evaluation has asked for once is in the copies from then on. The first
//! time it is read from the console as it is by then, as all of it was before.

use std::collections::{BTreeSet, VecDeque};

use rustynes_core::Nes;

/// How many frames may wait: ten seconds' worth, about 6 MB. The window's thread takes
/// them at every wakeup; it falls this far behind only while something blocks it, and
/// then the oldest are given up.
const MOST: usize = 600;

const WRAM: usize = 0x800;
const CART: usize = 0x2000;

/// How many addresses outside that are kept. No set of achievements reads as many; past
/// it they are read from the console.
const MOST_ELSEWHERE: usize = 4096;

/// The memory of one finished frame.
struct Memory {
    ram: [u8; WRAM + CART],
    /// Other addresses that are read, in order.
    elsewhere: Vec<(u16, u8)>,
}

/// See the module's description. One belongs to the emulation core, and is used under
/// its lock.
#[derive(Default)]
pub struct RaFrames {
    /// A game's achievements are loaded, on another thread than the game runs on.
    wanted: bool,
    waiting: VecDeque<Box<Memory>>,
    /// Buffers to use again, so that playing allocates nothing.
    spare: Vec<Box<Memory>>,
    /// The addresses outside the copies that this game's achievements have read.
    elsewhere: BTreeSet<u16>,
}

impl RaFrames {
    /// Whether frames are kept from now on. Turned off, those that wait are dropped.
    pub fn want(&mut self, wanted: bool) {
        self.wanted = wanted;
        if !wanted {
            self.clear();
            self.spare = Vec::new();
            self.elsewhere.clear();
        }
    }

    /// Forget the frames that wait: the game was reset, closed or replaced.
    pub fn clear(&mut self) {
        self.spare.extend(self.waiting.drain(..));
    }

    #[cfg(test)]
    pub const fn waiting(&self) -> usize {
        self.waiting.len()
    }

    /// `nes` has just finished a frame of the game.
    pub fn finished(&mut self, nes: &mut Nes) {
        if !self.wanted {
            return;
        }
        let buffer = if self.waiting.len() < MOST {
            self.spare.pop()
        } else {
            self.waiting.pop_front()
        };
        let mut memory = buffer.unwrap_or_else(|| {
            Box::new(Memory {
                ram: [0; WRAM + CART],
                elsewhere: Vec::new(),
            })
        });
        let (wram, cart) = memory.ram.split_at_mut(WRAM);
        wram.copy_from_slice(&nes.wram()[..WRAM]);
        for (at, byte) in (0x6000..).zip(cart) {
            *byte = nes.cpu_bus_peek(at);
        }
        memory.elsewhere.clear();
        let elsewhere = self.elsewhere.iter();
        let read = elsewhere.map(|&at| (at, nes.cpu_bus_peek(at)));
        memory.elsewhere.extend(read);
        self.waiting.push_back(memory);
    }

    /// Hand each waiting frame to `look`, oldest first, as a way to read its memory. It
    /// says whether the console was reset on account of it; then the rest are dropped.
    /// Returns whether there was one.
    pub fn each(
        &mut self,
        nes: &mut Nes,
        mut look: impl FnMut(&mut Nes, &dyn Fn(&mut Nes, u16) -> u8) -> bool,
    ) -> bool {
        let mut any = false;
        let elsewhere = std::cell::RefCell::new(&mut self.elsewhere);
        while let Some(memory) = self.waiting.pop_front() {
            any = true;
            let read = |nes: &mut Nes, at: u16| match at {
                0x0000..=0x1FFF => memory.ram[usize::from(at) % WRAM],
                0x6000..=0x7FFF => memory.ram[WRAM + usize::from(at - 0x6000)],
                _ => {
                    let kept = &memory.elsewhere;
                    if let Ok(i) = kept.binary_search_by_key(&at, |&(a, _)| a) {
                        return kept[i].1;
                    }
                    let mut elsewhere = elsewhere.borrow_mut();
                    if elsewhere.len() < MOST_ELSEWHERE {
                        elsewhere.insert(at);
                    }
                    nes.cpu_bus_peek(at)
                }
            };
            let reset = look(nes, &read);
            self.spare.push(memory);
            if reset {
                self.spare.extend(self.waiting.drain(..));
            }
        }
        any
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// NROM that counts frames of its main loop in `$10`: `INC $10 / JMP $C000`.
    fn nes() -> Nes {
        let mut rom = b"NES\x1A\x01\x01\0\0\0\0\0\0\0\0\0\0".to_vec();
        let mut prg = vec![0xEAu8; 0x4000];
        prg[..5].copy_from_slice(&[0xE6, 0x10, 0x4C, 0x00, 0xC0]);
        prg[0x3FFC..0x3FFE].copy_from_slice(&[0x00, 0xC0]);
        rom.extend_from_slice(&prg);
        rom.resize(rom.len() + 0x2000, 0);
        Nes::from_rom(&rom).unwrap()
    }

    fn seen(frames: &mut RaFrames, nes: &mut Nes, at: u16) -> Vec<u8> {
        let mut out = Vec::new();
        frames.each(nes, |nes, read| {
            out.push(read(nes, at));
            false
        });
        out
    }

    #[test]
    fn each_frame_is_seen_once_as_it_was() {
        let (mut frames, mut nes) = (RaFrames::default(), nes());
        frames.finished(&mut nes);
        assert!(seen(&mut frames, &mut nes, 0).is_empty(), "not asked for");
        frames.want(true);
        for value in 1..=3 {
            nes.wram_mut()[0x123] = value;
            nes.sram_mut()[0x45] = value + 10;
            frames.finished(&mut nes);
        }
        nes.wram_mut()[0x123] = 99;
        // The mirror too.
        assert_eq!(seen(&mut frames, &mut nes, 0x0923), [1, 2, 3]);
        assert!(seen(&mut frames, &mut nes, 0x0123).is_empty(), "once");
        nes.sram_mut()[0x45] = 20;
        frames.finished(&mut nes);
        nes.sram_mut()[0x45] = 21;
        frames.finished(&mut nes);
        assert_eq!(seen(&mut frames, &mut nes, 0x6045), [20, 21]);
    }

    /// What is read elsewhere is of the frame as well, from the second time an address is
    /// read: a condition over RAM and a bank of ROM held between two frames, where neither
    /// had it.
    #[cfg(feature = "debug-hooks")]
    #[test]
    fn what_achievements_read_elsewhere_is_of_the_frame() {
        let set = |nes: &mut Nes, value| {
            nes.debug_poke_rom(rustynes_core::RomSpace::Prg, 0, value)
                .unwrap();
        };
        let (mut frames, mut nes) = (RaFrames::default(), nes());
        frames.want(true);
        frames.finished(&mut nes);
        assert_eq!(seen(&mut frames, &mut nes, 0x8000), [0xE6], "learnt");
        for value in 1..=3 {
            // As a bank switched in would.
            set(&mut nes, value);
            frames.finished(&mut nes);
        }
        set(&mut nes, 9);
        assert_eq!(seen(&mut frames, &mut nes, 0x8000), [1, 2, 3]);
    }

    /// After a reset the frames before it are no business of the game's.
    #[test]
    fn a_reset_ends_it_and_the_oldest_give_way() {
        let (mut frames, mut nes) = (RaFrames::default(), nes());
        frames.want(true);
        for value in 0..5 {
            nes.wram_mut()[0] = value;
            frames.finished(&mut nes);
        }
        let mut looked = 0;
        assert!(frames.each(&mut nes, |nes, read| {
            looked += 1;
            read(nes, 0) == 1
        }));
        assert_eq!(looked, 2);
        for value in 0..MOST + 2 {
            nes.wram_mut()[0] = u8::try_from(value % 256).unwrap();
            frames.finished(&mut nes);
        }
        let left = seen(&mut frames, &mut nes, 0);
        assert_eq!((left.len(), left[0]), (MOST, 2));
    }
}
