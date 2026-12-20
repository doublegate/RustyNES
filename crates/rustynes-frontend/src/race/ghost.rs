// SPDX-License-Identifier: GPL-3.0-or-later
//! The ghost: a second console replaying a recorded run in lockstep, and the
//! cut-out of its player sprites (`T-GHOST-RACE`, ADR 0053).
//!
//! # It cannot touch the player's run
//!
//! The ghost owns its [`Nes`]. The only things that cross between the two
//! consoles are RAM bytes read from the player's through the side-effect-free
//! peek, and pixels written to a copy of the player's picture after the frame
//! is finished, sampled for the speakers and folded into the recording's
//! attestation. `race::tests::the_players_run_is_identical_with_and_without_a_ghost`
//! holds that to account.
//!
//! # Never a wrong ghost
//!
//! A run from another emulation epoch may not play back. When the run has a
//! [`RunRecord`] the ghost runs [`INTERVAL`](super::record::INTERVAL) frames ahead of the race and holds
//! each frame back until the next checkpoint has matched, so every frame drawn
//! was confirmed by a checkpoint after it. At the first mismatch the frames
//! since the last good checkpoint are dropped unseen, the ghost stops, and
//! [`Ghost::diverged`] reports it. A run with no record is replayed as it comes.
//!
//! # Why the sprites are cut from the ghost's picture
//!
//! The obvious way to draw a ghost is to read its OAM and pattern tables and
//! render the sprites again. That would be a second, worse PPU: wrong for
//! every game that switches CHR banks or palettes during the frame. The ghost
//! has already been drawn by the real one, so [`Overlay::cut`] copies the
//! finished pixels, using the PPU's per-pixel provenance (which layer won each
//! pixel, from which tile and palette) to keep the ones that came from the
//! player's slots and nothing else. A ghost behind a pillar is hidden by its
//! own pillar.

use std::collections::VecDeque;
use std::sync::Arc;

use rustynes_core::rustynes_ppu::PixelLayer;
use rustynes_core::{Movie, Nes};

use super::map::{GhostMap, RamSample, RamSampler};
use super::record::{RunRecord, interval, state_hash};

const WIDTH: i32 = 256;
const HEIGHT: i32 = 240;

/// The player's pixels of one ghost frame, at the ghost's screen positions.
#[derive(Clone, Debug, Default)]
pub(super) struct Overlay {
    pixels: Vec<(u8, u8, [u8; 3])>,
}

impl Overlay {
    /// Collect the visible pixels of OAM `slots` from the frame `nes` just
    /// ran. `oam` is the sprite table as the frame began, and `tall` the sprite
    /// height, which is what the frame drew: a game replaces them in the
    /// vertical blank that ends the frame.
    fn cut(&mut self, nes: &Nes, oam: &[u8; 256], tall: bool, slots: u64) {
        let Some(prov) = nes.pixel_provenance() else {
            return;
        };
        let fb = nes.framebuffer();
        let height = if tall { 16 } else { 8 };
        for slot in (0..64).filter(|s| slots >> s & 1 == 1) {
            let &[y, tile, attr, x] = &oam[slot * 4..slot * 4 + 4] else {
                continue;
            };
            // OAM holds the line above the sprite; 239 and up is off-screen.
            let top = usize::from(y) + 1;
            for py in top..(top + height).min(HEIGHT as usize) {
                for px in usize::from(x)..(usize::from(x) + 8).min(WIDTH as usize) {
                    let Some(p) = prov.get(px, py) else { continue };
                    if p.layer != PixelLayer::Sprite || p.spr_pal != attr & 3 {
                        continue;
                    }
                    if is_tile(p.pattern_addr, tile, tall) {
                        let i = (py * WIDTH as usize + px) * 4;
                        self.pixels
                            .push((px as u8, py as u8, [fb[i], fb[i + 1], fb[i + 2]]));
                    }
                }
            }
        }
        // Overlapping sprites of the same look name one pixel twice, which
        // would blend it twice.
        self.pixels.sort_unstable_by_key(|&(x, y, _)| (y, x));
        self.pixels.dedup_by_key(|&mut (x, y, _)| (y, x));
    }

    /// Blend the pixels into `frame` (256x240 RGBA) at half strength, moved by
    /// `shift`.
    fn blend(&self, frame: &mut [u8], shift: (i32, i32)) {
        for &(x, y, rgb) in &self.pixels {
            let (x, y) = (i32::from(x) + shift.0, i32::from(y) + shift.1);
            if !(0..WIDTH).contains(&x) || !(0..HEIGHT).contains(&y) {
                continue;
            }
            let i = ((y * WIDTH + x) * 4) as usize;
            if let Some(dst) = frame.get_mut(i..i + 3) {
                for (d, s) in dst.iter_mut().zip(rgb) {
                    *d = d.midpoint(s);
                }
            }
        }
    }
}

/// Whether a sprite pixel fetched from `pattern_addr` belongs to a sprite whose
/// OAM tile byte is `tile`. A tall sprite is two tiles, and bit 0 of its byte
/// names the pattern table; short sprites all use the one table.
const fn is_tile(pattern_addr: u16, tile: u8, tall: bool) -> bool {
    let drawn = (pattern_addr >> 4) as u8;
    if tall {
        drawn & 0xFE == tile & 0xFE && pattern_addr >> 12 & 1 == (tile & 1) as u16
    } else {
        drawn == tile
    }
}

/// Ghost frames run per frame of the pause before a race. Two cost no more than
/// a race frame, which runs the player's console and the ghost's, so a machine
/// that can race can do this without missing a frame.
const READY_STEP: usize = 2;

/// A console replaying a recorded run, one frame per frame of the race.
pub(super) struct Ghost {
    nes: Box<Nes>,
    movie: Arc<Movie>,
    record: Option<Arc<RunRecord>>,
    /// Frames the console has run.
    cursor: usize,
    /// Frames shown, or ready to be: the race's own position.
    shown: usize,
    /// Frames of the head start still to run ([`Self::get_ready`]).
    lead: usize,
    /// Frames confirmed by a checkpoint (all of them, with no record).
    good: usize,
    /// The frame of the checkpoint that did not match.
    diverged: Option<usize>,
    /// The CPU has run into an instruction that stops it ([`Nes::is_jammed`]).
    jammed: bool,
    ram: RamSampler,
    /// Frames run and not yet shown, oldest first, with the RAM that goes
    /// with each.
    ahead: VecDeque<(Overlay, RamSample)>,
    /// The frame on show.
    now: Option<(Overlay, RamSample)>,
    audio: Vec<f32>,
}

/// What [`Ghost::step`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Step {
    /// There is a frame to draw.
    Shown,
    /// The recording is over.
    Over,
    /// The next frame could not be confirmed: the run does not play back.
    Diverged,
    /// The ghost's CPU has stopped for good, part-way through the next frame.
    Crashed,
}

impl Ghost {
    /// Build a console from `rom` and put it at `movie`'s start.
    ///
    /// # Errors
    ///
    /// The image does not load, or whatever `Movie::seek_to_start` refuses
    /// other than the epoch: another ROM, region or board, or a start state
    /// this version cannot load.
    pub(super) fn new(
        rom: &[u8],
        movie: Arc<Movie>,
        record: Option<Arc<RunRecord>>,
    ) -> Result<Self, String> {
        let mut nes = Box::new(Nes::from_rom(rom).map_err(|e| e.to_string())?);
        movie
            .seek_to_start_any_epoch(&mut nes)
            .map_err(|e| e.to_string())?;
        nes.set_pixel_provenance(true);
        // With a record, the ghost runs ahead to its first checkpoint before
        // the race begins, so that each race frame then costs one ghost frame.
        let lead = if record.is_some() {
            interval().min(movie.len())
        } else {
            0
        };
        Ok(Self {
            nes,
            movie,
            lead,
            record,
            cursor: 0,
            shown: 0,
            good: 0,
            diverged: None,
            jammed: false,
            ram: RamSampler::default(),
            ahead: VecDeque::new(),
            now: None,
            audio: Vec::new(),
        })
    }

    /// The head start is not finished.
    pub(super) const fn is_getting_ready(&self) -> bool {
        self.lead > 0
    }

    /// Run a part of the head start. All of it at once took 100 to 135 ms in a
    /// release build (docs/ghost-racing.md), which is a visible freeze.
    pub(super) fn get_ready(&mut self, map: &GhostMap) {
        for _ in 0..READY_STEP.min(self.lead) {
            self.run_one(map);
            self.lead -= 1;
        }
        if self.jammed {
            // It gets no further, so there is nothing more to wait for.
            self.lead = 0;
        }
    }

    /// Frames replayed so far.
    pub(super) const fn cursor(&self) -> usize {
        self.cursor
    }

    /// The ghost's console.
    pub(super) const fn nes(&self) -> &Nes {
        &self.nes
    }

    /// The frame of the checkpoint that did not match, once one has not.
    pub(super) const fn diverged(&self) -> Option<usize> {
        self.diverged
    }

    /// Advance to the race's next frame.
    pub(super) fn step(&mut self, map: &GhostMap) -> Step {
        self.run_one(map);
        self.now = None;
        if self.shown == self.movie.len() {
            return Step::Over;
        }
        if self.shown == self.good {
            return if self.jammed {
                Step::Crashed
            } else {
                Step::Diverged
            };
        }
        self.shown += 1;
        self.now = self.ahead.pop_front();
        Step::Shown
    }

    /// Run the console one recorded frame, and check it if it is a checkpoint.
    fn run_one(&mut self, map: &GhostMap) {
        if self.diverged.is_some() || self.jammed {
            return;
        }
        let Some(input) = self.movie.frames.get(self.cursor) else {
            return;
        };
        self.ram.sample(map, &mut self.nes);
        let oam = self.nes.oam();
        let tall = self.nes.ppu_snapshot().sprite_size_16;
        input.apply_to(&mut self.nes);
        self.nes.run_frame();
        if self.nes.is_jammed() {
            // `run_frame` came back early, so there is no frame to count or show.
            self.jammed = true;
            return;
        }
        // Never played; drained so the buffer does not grow.
        super::discard_audio(&mut self.nes, &mut self.audio);
        let mut overlay = Overlay::default();
        // With `ram_delay = 1` the first frame has no RAM to go by: no picture.
        let ram = self.ram.shown(map).copied().unwrap_or_default();
        if self.ram.shown(map).is_some() {
            overlay.cut(&self.nes, &oam, tall, map.slots(&ram));
        }
        self.ahead.push_back((overlay, ram));
        self.cursor += 1;
        match &self.record {
            None => self.good = self.cursor,
            Some(r) => match r.at(self.cursor) {
                Some(want) if want == state_hash(&self.nes) => self.good = self.cursor,
                Some(_) => self.diverged = Some(self.cursor),
                None => {}
            },
        }
    }

    /// Draw the ghost into the player's picture, where the player's camera
    /// would see it. Nothing is drawn while the two are in different scenes.
    pub(super) fn draw(&self, player: &RamSample, frame: &mut [u8]) {
        if let Some((overlay, ram)) = &self.now
            && let Some(shift) = ram.shift_to(player)
        {
            overlay.blend(frame, shift);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A frame the CPU stopped in is not one: the ghost ends before it.
    #[test]
    fn a_ghost_whose_game_crashes_stops_there() {
        let mut rom = b"NES\x1A\x01\x01\0\0\0\0\0\0\0\0\0\0".to_vec();
        let mut prg = vec![0xEAu8; 0x4000];
        // Count X and Y down for about eleven frames, then JAM ($02).
        prg[..7].copy_from_slice(&[0xCA, 0xD0, 0xFD, 0x88, 0xD0, 0xFA, 0x02]);
        prg[0x3FFC..0x3FFE].copy_from_slice(&[0x00, 0xC0]);
        rom.extend_from_slice(&prg);
        rom.resize(rom.len() + 0x2000, 0);
        let mut nes = Nes::from_rom(&rom).expect("loads");
        let mut good = 0;
        loop {
            nes.run_frame();
            if nes.is_jammed() {
                break;
            }
            good += 1;
            assert!(good < 60, "it jams");
        }
        let mut movie =
            rustynes_core::MovieRecorder::power_on(&Nes::from_rom(&rom).expect("loads")).finish();
        movie.frames = vec![rustynes_core::FrameInput::default(); 60];
        let mut ghost = Ghost::new(&rom, Arc::new(movie), None).expect("stands");
        let map = GhostMap::fallback();
        for n in 0..good {
            assert_eq!(ghost.step(&map), Step::Shown, "{n} of {good}");
        }
        assert_eq!(ghost.step(&map), Step::Crashed);
        assert_eq!((ghost.cursor(), ghost.diverged()), (good, None));
    }

    #[test]
    fn a_tall_sprite_is_known_by_its_pattern_table_too() {
        assert!(is_tile(0x1040, 0x05, true) && is_tile(0x1057, 0x05, true));
        assert!(is_tile(0x0040, 0x04, true));
        assert!(!is_tile(0x0040, 0x05, true), "the other table");
        assert!(!is_tile(0x1040, 0x04, true), "the other table");
        assert!(is_tile(0x1040, 0x04, false) && is_tile(0x0040, 0x04, false));
        assert!(!is_tile(0x0040, 0x05, false));
    }

    #[test]
    fn blending_is_half_strength_and_clips_at_the_edges() {
        let overlay = Overlay {
            pixels: vec![(0, 0, [200, 100, 0]), (255, 239, [10, 10, 10])],
        };
        let mut frame = vec![100u8; 256 * 240 * 4];
        overlay.blend(&mut frame, (0, 0));
        assert_eq!(frame[..4], [150, 100, 50, 100], "alpha is left alone");
        assert_eq!(frame[(256 * 240 - 1) * 4], 55);
        let mut moved = vec![100u8; 256 * 240 * 4];
        overlay.blend(&mut moved, (-1, 0));
        assert_eq!(moved[..4], [100; 4], "off the left edge, not wrapped");
        assert_eq!(moved[(256 * 240 - 2) * 4], 55);
        let mut below = vec![100u8; 256 * 240 * 4];
        overlay.blend(&mut below, (0, 240));
        assert!(below.iter().all(|&b| b == 100));
    }

    #[test]
    fn a_pixel_claimed_by_two_sprites_is_blended_once() {
        let mut nes = Nes::from_rom(&super::super::tests::rom()).expect("loads");
        nes.set_pixel_provenance(true);
        for _ in 0..8 {
            nes.run_frame();
        }
        let mut oam = nes.oam();
        nes.run_frame();
        let mut once = Overlay::default();
        once.cut(&nes, &oam, false, 1 << 4);
        assert_eq!(once.pixels.len(), 64, "one solid 8x8 sprite");
        oam.copy_within(16..20, 40);
        let mut twice = Overlay::default();
        twice.cut(&nes, &oam, false, 1 << 4 | 1 << 10);
        assert_eq!(twice.pixels, once.pixels);
        // A sprite of another tile in the same place drew none of them.
        oam[40 + 1] = 9;
        let mut other = Overlay::default();
        other.cut(&nes, &oam, false, 1 << 10);
        assert_eq!(other.pixels.len(), 0);
    }
}
