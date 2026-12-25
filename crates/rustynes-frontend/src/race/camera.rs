// SPDX-License-Identifier: GPL-3.0-or-later
//! The **camera** of a game whose ghost map names none (v3.8.2, S2.3).
//!
//! A ghost is drawn where the player's camera would see it, so a race has to know how
//! far apart the two cameras are. A map can name the RAM bytes that hold the camera;
//! a map `RustyNES` made for itself does not know them. What it does know is the
//! scroll the PPU really drew each line with
//! ([`LineScroll`]), on both consoles.
//!
//! # From scroll to camera
//!
//! [`camera_of`] is the scroll most of the lines agree on: the playfield's. A status
//! bar has a scroll of its own and fewer lines, so it does not count. A picture no
//! scroll has a good part of (a title that waves, a screen switched off) has no
//! camera, and shows no ghost.
//!
//! # What a scroll does not say
//!
//! The PPU scrolls over two screens each way and then starts again, so its scroll is
//! a place only up to a multiple of 512 pixels across and 480 down, and says nothing
//! about which room it is in. Two things settle that (`shift`):
//!
//! - **The way there.** `Eye` adds up how far the camera has gone since the race
//!   began. Both runs begin at one point, so while neither has cut to somewhere else
//!   more often than the other, 512 apart is told from 0 apart.
//! - **The background.** Where the two pictures overlap they must show the same
//!   tiles. Two rooms do not, and neither do two places of one level that only happen
//!   to be a whole turn of the scroll apart.
//!
//! No match, no ghost. A ghost that is really there may be hidden by this for a
//! moment, when one run has changed much of the background; a ghost in a place it
//! never was is not drawn.

use std::collections::BTreeMap;

use rustynes_core::Nes;
use rustynes_core::rustynes_ppu::{LineScroll, SpriteOwnerFrame};

use super::player::wrap;

/// The PPU's scroll starts again after this many pixels, across and down.
const TURN: (i32, i32) = (512, 480);
/// The most a camera moves in one frame without being a cut to another place.
const FASTEST: i32 = 32;
/// Frames with no camera that are a flicker and not a change of scene.
const FLICKER: u32 = 8;
/// Of the 116 lines asked, how many must agree on a scroll.
const ENOUGH_LINES: usize = 40;
/// Tiles a screen can show part of, across and down.
const COLS: usize = 33;
const ROWS: usize = 31;
/// The fewest tiles that can tell two backgrounds apart.
const ENOUGH_TILES: usize = 24;

/// The place in two screens by two that the top left of the picture would be at, by
/// the scroll of line `y`.
fn line_camera(y: usize, line: LineScroll) -> Option<(i32, i32)> {
    if !(0x2000..0x3000).contains(&line.nt_addr) {
        return None;
    }
    let v = i32::from(line.nt_addr & 0xFFF);
    let x = (v >> 10 & 1) * 256 + (v & 31) * 8 + i32::from(line.fine_x);
    let down = (v >> 11 & 1) * 240 + (v >> 5 & 31) * 8 + i32::from(line.fine_y);
    Some((
        (x - i32::from(LineScroll::X)).rem_euclid(TURN.0),
        (down - y as i32).rem_euclid(TURN.1),
    ))
}

/// The scroll the playfield was drawn with, as the place of the picture's top left in
/// two screens by two (0 to 511, 0 to 479).
#[must_use]
pub fn camera_of(lines: &[LineScroll]) -> Option<(i32, i32)> {
    let mut votes: BTreeMap<(i32, i32), usize> = BTreeMap::new();
    // Every other line, without the few at the edges a television hides.
    for y in (4..236).step_by(2) {
        let line = lines.get(y).copied().unwrap_or_default();
        if let Some(c) = line_camera(y, line) {
            *votes.entry(c).or_default() += 1;
        }
    }
    let (camera, n) = votes.into_iter().max_by_key(|&(_, n)| n)?;
    (n >= ENOUGH_LINES).then_some(camera)
}

/// What a console showed of its world in one frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct View {
    camera: (i32, i32),
    /// How far the camera has gone since the last cut, from the scroll it had then.
    gone: (i32, i32),
    /// How often it has cut to another place.
    cuts: u32,
    /// The tile numbers on show, `ROWS` rows of `COLS`, from the tile the top left
    /// pixel is in.
    tiles: Box<[u8]>,
    /// The rows that belong to the playfield, as a bit per row: a status bar's do not.
    rows: u32,
}

/// Follows one console's camera.
#[derive(Clone, Debug, Default)]
pub(super) struct Eye {
    /// The camera it last had, and how far it had gone.
    last: Option<((i32, i32), (i32, i32))>,
    /// Frames since.
    blind: u32,
    cuts: u32,
}

impl Eye {
    /// Take note of the camera of the next frame. Returns how far it has gone.
    const fn follow(&mut self, camera: Option<(i32, i32)>) -> Option<(i32, i32)> {
        let Some(camera) = camera else {
            self.blind += 1;
            return None;
        };
        let gone = match self.last {
            None => camera,
            Some((last, gone)) => {
                let by = (
                    wrap(camera.0 - last.0, TURN.0),
                    wrap(camera.1 - last.1, TURN.1),
                );
                if self.blind > FLICKER || by.0.abs() > FASTEST || by.1.abs() > FASTEST {
                    self.cuts += 1;
                    camera
                } else {
                    (gone.0 + by.0, gone.1 + by.1)
                }
            }
        };
        self.blind = 0;
        self.last = Some((camera, gone));
        Some(gone)
    }

    /// Look at the frame `nes` just ran, with its sprite-owner capture armed. `None`
    /// when it had no playfield.
    pub(super) fn look(&mut self, nes: &mut Nes) -> Option<View> {
        let lines: &[LineScroll] = nes
            .sprite_owner_frame()
            .map_or(&[], SpriteOwnerFrame::lines);
        let camera = camera_of(lines);
        let mut rows = 0u32;
        if let Some(camera) = camera {
            for r in 0..ROWS {
                // The line through the middle of the row, if that is on the screen.
                let y = r as i32 * 8 + 4 - camera.1 % 8;
                let own = usize::try_from(y)
                    .ok()
                    .and_then(|y| line_camera(y, *lines.get(y)?));
                rows |= u32::from(own == Some(camera)) << r;
            }
        }
        let gone = self.follow(camera)?;
        let camera = camera?;
        let mut tiles = Vec::with_capacity(ROWS * COLS);
        for r in 0..ROWS as i32 {
            for c in 0..COLS as i32 {
                let (x, y) = ((camera.0 / 8 + c) % 64, (camera.1 / 8 + r) % 60);
                let screen = (y / 30) << 11 | (x / 32) << 10;
                let at = 0x2000 | screen | ((y % 30) << 5) | (x % 32);
                tiles.push(nes.ppu_bus_peek(at as u16));
            }
        }
        Some(View {
            camera,
            gone,
            cuts: self.cuts,
            tiles: tiles.into(),
            rows,
        })
    }
}

/// How the backgrounds of two views compare where they overlap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Backgrounds {
    Same,
    Differ,
    /// Too little is there to tell: an empty sky, or no overlap.
    Silent,
}

impl View {
    /// The place of the picture's top left ([`camera_of`]).
    pub(super) const fn camera(&self) -> (i32, i32) {
        self.camera
    }

    /// The tile that fills its playfield, which says nothing about where it is.
    fn filler(&self) -> u8 {
        let mut count = [0u32; 256];
        for (r, row) in self.tiles.chunks(COLS).enumerate() {
            if self.rows >> r & 1 == 1 {
                for &t in row {
                    count[usize::from(t)] += 1;
                }
            }
        }
        let most = (0..256).max_by_key(|&t| (count[t], std::cmp::Reverse(t)));
        most.unwrap_or(0) as u8
    }

    /// Compare with `other`, whose camera is `shift` pixels to the left of and above
    /// this one's.
    fn compare(&self, other: &Self, shift: (i32, i32)) -> Backgrounds {
        let tiles = |mine: i32, by: i32| mine.div_euclid(8) - (mine - by).div_euclid(8);
        let (dc, dr) = (tiles(self.camera.0, shift.0), tiles(self.camera.1, shift.1));
        // Sky over sky is no news; sky over rock is.
        let filler = Some(self.filler()).filter(|f| *f == other.filler());
        let (mut told, mut same) = (0usize, 0usize);
        for r in 0..ROWS {
            let there = r as i32 + dr;
            if self.rows >> r & 1 == 0
                || !(0..ROWS as i32).contains(&there)
                || other.rows >> there & 1 == 0
            {
                continue;
            }
            for c in 0..COLS {
                let across = c as i32 + dc;
                if !(0..COLS as i32).contains(&across) {
                    continue;
                }
                let a = self.tiles[r * COLS + c];
                let b = other.tiles[there as usize * COLS + across as usize];
                if a != b || Some(a) != filler {
                    told += 1;
                    same += usize::from(a == b);
                }
            }
        }
        if told < ENOUGH_TILES {
            Backgrounds::Silent
        } else if same * 10 >= told * 9 {
            Backgrounds::Same
        } else {
            Backgrounds::Differ
        }
    }
}

/// How far to move a pixel of `ghost`'s picture so that it is where `player`'s camera
/// would see it, or `None` when it would not, or nothing says that it would.
pub(super) fn shift(ghost: &View, player: &View) -> Option<(i32, i32)> {
    let together = ghost.cuts == player.cuts;
    let by = if together {
        (ghost.gone.0 - player.gone.0, ghost.gone.1 - player.gone.1)
    } else {
        // One has been somewhere the other has not. The way there says nothing: the
        // short way round, if the backgrounds agree.
        (
            wrap(ghost.camera.0 - player.camera.0, TURN.0),
            wrap(ghost.camera.1 - player.camera.1, TURN.1),
        )
    };
    if by.0.abs() >= 256 || by.1.abs() >= 240 {
        return None;
    }
    match ghost.compare(player, by) {
        Backgrounds::Same => Some(by),
        Backgrounds::Silent if together => Some(by),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line of a picture whose top left is at `camera`.
    fn line(camera: (i32, i32), y: i32) -> LineScroll {
        let x = (camera.0 + i32::from(LineScroll::X)).rem_euclid(TURN.0);
        let down = (camera.1 + y).rem_euclid(TURN.1);
        let screen = (down / 240) << 11 | (x / 256) << 10;
        LineScroll {
            nt_addr: (0x2000 | screen | ((down % 240 / 8) << 5) | (x % 256 / 8)) as u16,
            fine_x: (x % 8) as u8,
            fine_y: (down % 8) as u8,
        }
    }

    /// A picture at `camera` under a status bar of `bar` lines that does not scroll.
    fn lines(camera: (i32, i32), bar: i32) -> Vec<LineScroll> {
        let at = |y| if y < bar { (0, 0) } else { camera };
        (0..240).map(|y| line(at(y), y)).collect()
    }

    #[test]
    fn the_camera_is_the_scroll_of_the_playfield() {
        for x in (0..512).step_by(7) {
            for y in (0..480).step_by(11) {
                assert_eq!(camera_of(&lines((x, y), 0)), Some((x, y)));
                assert_eq!(camera_of(&lines((x, y), 48)), Some((x, y)), "under a bar");
            }
        }
    }

    #[test]
    fn a_picture_with_no_one_scroll_has_no_camera() {
        assert_eq!(camera_of(&[]), None);
        assert_eq!(camera_of(&vec![LineScroll::default(); 240]), None, "dark");
        let wave: Vec<_> = (0..240).map(|y| line((y / 4, 0), y)).collect();
        assert_eq!(camera_of(&wave), None);
        // Forty of the lines asked are enough, thirty-nine are not.
        for (n, camera) in [(40, Some((9, 0))), (39, None)] {
            let mut l = wave.clone();
            for y in (4..).step_by(2).take(n) {
                l[y as usize] = line((9, 0), y);
            }
            // The wave has a few lines at 9 of its own.
            for (y, l) in l.iter_mut().enumerate().skip(4 + 2 * n) {
                *l = line((y as i32, 0), y as i32);
            }
            assert_eq!(camera_of(&l), camera, "{n}");
        }
    }

    /// How far the camera has gone does not start again with the scroll.
    #[test]
    fn a_walk_across_many_screens_adds_up() {
        let mut eye = Eye::default();
        for x in (0..2000).step_by(8) {
            assert_eq!(eye.follow(Some((x % 512, x % 480))), Some((x, x)));
        }
        assert_eq!(eye.cuts, 0);
    }

    #[test]
    fn a_leap_and_a_long_dark_are_cuts() {
        let after = |by: (i32, i32), dark: u32| {
            let mut eye = Eye::default();
            eye.follow(Some((100, 100)));
            eye.follow(Some((110, 100)));
            for _ in 0..dark {
                assert_eq!(eye.follow(None), None);
            }
            (eye.follow(Some((110 + by.0, 100 + by.1))), eye.cuts)
        };
        assert_eq!(after((32, -32), 0), (Some((142, 68)), 0));
        assert_eq!(after((33, 0), 0), (Some((143, 100)), 1));
        assert_eq!(after((0, -33), 0), (Some((110, 67)), 1));
        assert_eq!(after((4, 0), 8).1, 0, "a flicker");
        assert_eq!(after((4, 0), 9).1, 1, "another scene");
    }

    /// A world of tiles nothing in which repeats within a few screens.
    fn field(x: i32, y: i32) -> u8 {
        let n = (x.rem_euclid(1 << 12) * 31 + y.rem_euclid(1 << 12) * 977) as u32;
        (n.wrapping_mul(0x9E37_79B9) >> 24) as u8
    }

    /// What `eye` saw of `world` from `camera`, a place that does not wrap.
    fn view(
        world: impl Fn(i32, i32) -> u8,
        camera: (i32, i32),
        cuts: u32,
        rows: std::ops::Range<usize>,
    ) -> View {
        let (cols, all) = (COLS as i32, ROWS as i32);
        let at = |i: i32| {
            (
                camera.0.div_euclid(8) + i % cols,
                camera.1.div_euclid(8) + i / cols,
            )
        };
        View {
            camera: (camera.0.rem_euclid(TURN.0), camera.1.rem_euclid(TURN.1)),
            gone: camera,
            cuts,
            tiles: (0..cols * all).map(at).map(|(x, y)| world(x, y)).collect(),
            rows: rows.fold(0, |bits, r| bits | 1 << r),
        }
    }

    /// The gate of S2.3: right across the seam, and nothing a screen or a turn apart.
    #[test]
    fn two_cameras_are_compared_by_where_they_have_been() {
        let see = |x, y, cuts| view(field, (x, y), cuts, 0..30);
        for (g, p, by) in [
            ((500, 0), (530, 0), Some((-30, 0))), // the scroll starts again between them
            ((530, 0), (500, 0), Some((30, 0))),
            ((3, 470), (0, 490), Some((3, -20))),
            ((255, 0), (0, 0), Some((255, 0))),
            ((256, 0), (0, 0), None),
            ((512, 0), (0, 0), None),
            ((530, 0), (0, 0), None),
            ((0, 239), (0, 0), Some((0, 239))),
            ((0, 240), (0, 0), None),
            ((0, 480), (0, 0), None),
        ] {
            // Whichever way they came to be there.
            for cuts in [0, 2] {
                assert_eq!(
                    shift(&see(g.0, g.1, 0), &see(p.0, p.1, cuts)),
                    by,
                    "{g:?} {p:?} {cuts}"
                );
            }
        }
    }

    /// A level that looks the same everywhere: only the way there tells 512 pixels
    /// from none.
    #[test]
    fn a_turn_of_the_scroll_apart_is_not_together() {
        let same = |x: i32, _| (x.rem_euclid(8) + 1) as u8;
        let see = |x, cuts| view(same, (x, 0), cuts, 0..30);
        assert_eq!(shift(&see(40, 0), &see(8, 0)), Some((32, 0)));
        assert_eq!(shift(&see(520, 0), &see(8, 0)), None);
        assert_eq!(shift(&see(1032, 0), &see(8, 0)), None);
    }

    #[test]
    fn two_rooms_with_one_scroll_are_two_places() {
        let other = |x: i32, y: i32| field(x + 700, y);
        for cuts in [0, 1] {
            let (a, b) = (
                view(field, (0, 0), 0, 0..30),
                view(other, (0, 0), cuts, 0..30),
            );
            assert_eq!(shift(&a, &b), None);
            assert_eq!(shift(&a, &view(field, (0, 0), cuts, 0..30)), Some((0, 0)));
        }
    }

    /// One tile in ten may differ, a coin taken or a block broken, and no more.
    #[test]
    fn a_background_may_have_changed_a_little() {
        let seen = view(field, (0, 0), 0, 0..30);
        let changed = |n: usize| {
            let mut v = seen.clone();
            for t in &mut v.tiles[..n] {
                *t = t.wrapping_add(1);
            }
            shift(&seen, &v)
        };
        // 30 rows of 33, less the few that are the filler in both.
        assert_eq!(changed(90), Some((0, 0)));
        assert_eq!(changed(110), None);
    }

    /// An empty sky says nothing. It is believed only of two that have been the same
    /// way.
    #[test]
    fn an_empty_background_leaves_it_to_the_way_there() {
        let sky = |stars: i32| move |x: i32, y: i32| u8::from(y == 5 && (0..stars).contains(&x));
        let see = |stars, x, cuts| view(sky(stars), (x, 0), cuts, 0..30);
        assert_eq!(shift(&see(23, 0, 1), &see(23, 0, 1)), Some((0, 0)));
        assert_eq!(shift(&see(23, 0, 1), &see(23, 0, 2)), None);
        assert_eq!(
            shift(&see(24, 0, 1), &see(24, 0, 2)),
            Some((0, 0)),
            "enough"
        );
        assert_eq!(shift(&see(24, 0, 1), &see(0, 0, 1)), None, "and it differs");
        let plain = |tile: u8| view(move |_, _| tile, (0, 0), 1, 0..30);
        assert_eq!(shift(&plain(1), &plain(1)), Some((0, 0)));
        assert_eq!(shift(&plain(1), &plain(2)), None, "sky and rock");
        // The end of the sky, seen from both sides of it: the player sees mostly rock,
        // so the sky they share does say something.
        let cliff = |x: i32, _| if x < 37 { 1 } else { 2 };
        let (ghost, player) = (
            view(cliff, (0, 0), 1, 0..30),
            view(cliff, (224, 0), 2, 0..30),
        );
        assert_eq!(shift(&ghost, &player), Some((-224, 0)));
    }

    /// A status bar shows two scores, which is not two places.
    #[test]
    fn a_status_bar_is_not_background() {
        let score = |n: u8| move |x: i32, y: i32| if y < 12 { n } else { field(x, y) };
        let (a, b) = (score(1), score(2));
        let bar = |rows| shift(&view(a, (0, 0), 0, rows), &view(b, (0, 0), 0, 0..30));
        assert_eq!(bar(12..30), Some((0, 0)));
        assert_eq!(bar(0..30), None);
    }

    /// On a console: the camera and the tiles of the demo's room.
    #[test]
    fn an_eye_reads_what_the_console_shows() {
        let mut nes = Nes::from_rom(&super::super::tests::rom()).expect("loads");
        let mut eye = Eye::default();
        nes.set_sprite_owner_capture(true);
        for _ in 0..6 {
            nes.run_frame();
        }
        assert_eq!(eye.look(&mut nes).map(|v| v.camera), Some((0, 0)));
        // 270 in the world, in the second screen: the camera is 150 behind.
        nes.poke_ram(0x10, 270u16.to_le_bytes()[0]);
        nes.poke_ram(0x11, 1);
        for _ in 0..3 {
            nes.run_frame();
        }
        let v = eye.look(&mut nes).expect("a playfield");
        assert_eq!((v.camera, v.gone, v.cuts), ((150, 0), (150, 0), 1));
        assert_eq!(v.rows, (1 << 30) - 1);
        // A floor tile every four, and from the 60th column of the room a post.
        for (i, &t) in v.tiles.iter().enumerate().take(30 * COLS) {
            let x = 150 / 8 + i % COLS;
            let want = if x == 60 {
                3
            } else {
                u8::from(x.is_multiple_of(4)) * 2
            };
            assert_eq!(t, want, "column {x}");
        }
    }
}
