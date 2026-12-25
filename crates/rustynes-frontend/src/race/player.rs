// SPDX-License-Identifier: GPL-3.0-or-later
//! The **player rule**: how a ghost map says which sprites are the player in a
//! game that does not keep them in fixed OAM slots (ADR 0058).
//!
//! A game holds its player's place in two RAM bytes, and draws the player as a few
//! sprites at a constant distance from that place. A [`Part`] is that sentence made
//! exact: which bytes, how they are read, the distance, and what the sprites look
//! like ([`Kind`]: tile and palette). [`Follower`] applies it, one frame at a time.
//!
//! # It draws only where it holds
//!
//! A frame shows nothing unless the rule finds, near the place, sprites of the
//! player's kinds, and does not find as many of them somewhere else. Three marks
//! say how much a kind is worth ([`Mark`]). Only a **certain** kind, one the buttons
//! were seen to move, can start: the rest may go on from a frame where it was
//! there, for as long as the place moves on without a jump. So the knocked-down
//! poses of a player are drawn after the player, and a word on the screen that looks
//! like nothing the buttons ever moved is not.
//!
//! # It uses no later frame
//!
//! [`Follower::step`] knows the frame it is given and those before it. The search
//! that finds a rule ([`super::search`]) may look both ways, but what it shows the
//! player to confirm comes from here, so it is what a race will draw.
//!
//! # Untrusted
//!
//! A rule comes out of a file someone may have been sent. `parse` bounds
//! and checks everything in it, and a rule can only choose what is read.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use serde::Deserialize;

use super::map::check_addr;

/// At most this many parts: a player on foot, in a vehicle, on a map screen, and
/// the same again for a second character.
pub const MAX_PARTS: usize = 8;
/// At most this many kinds of sprite in a part.
pub const MAX_KINDS: usize = 256;
/// How far from the place a sprite of the player's may be, across and down, from
/// the middle of a small sprite.
const REACH: (i32, i32) = (22, 34);
/// Frames without the player that are a blink and not an end.
const BLINK: usize = 6;
/// How far a place may move in one frame, in pixels, without having jumped.
const STRIDE: i32 = 8;

/// The difference `d` of two positions that wrap at `m`: the short way round.
pub(super) const fn wrap(d: i32, m: i32) -> i32 {
    (d + m / 2).rem_euclid(m) - m / 2
}

/// The PPU's scroll starts again after this many pixels, across and down.
pub(super) const TURN: (i32, i32) = (512, 480);
/// The most a camera moves in one frame without being a cut to another place.
const FASTEST: i32 = 32;
/// Frames with no camera that are a flicker and not a change of scene.
const FLICKER: u32 = 8;

/// The way of one console's camera, frame by frame.
///
/// The PPU's scroll starts again after two screens ([`TURN`]). Across that is 512
/// pixels, twice what a byte counts, so a byte of the game's memory starts again with
/// it. Down it is 480, and a byte that counts pixels has 224 then, not 0. The camera is
/// therefore followed over that seam: going down past 479 it is at 480, going up past 0
/// at -1. A cut to another place starts from the scroll as it is there.
#[derive(Clone, Debug, Default)]
pub(super) struct Way {
    /// The scroll it last had, and where that was on the way.
    last: Option<((i32, i32), (i32, i32))>,
    /// Frames since.
    blind: u32,
    cuts: u32,
}

impl Way {
    /// Take note of the scroll of the next frame. Returns where that is on the way.
    pub(super) const fn follow(&mut self, camera: Option<(i32, i32)>) -> Option<(i32, i32)> {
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

    /// How many cuts there were.
    pub(super) const fn cuts(&self) -> u32 {
        self.cuts
    }
}

/// One sprite of the picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Sprite {
    /// Screen X of its left edge.
    pub x: u8,
    /// Screen Y of its top line.
    pub y: u8,
    /// Its tile byte.
    pub tile: u8,
    /// Its attribute byte.
    pub attr: u8,
    /// Its OAM slot.
    pub slot: u8,
}

impl Sprite {
    /// The sprites of `oam` that are on the screen. A Y of 0 is left out as well as
    /// one past the bottom: games park sprites at both ends.
    #[must_use]
    pub fn table(oam: &[u8; 256]) -> Vec<Self> {
        let entries = (0..64u8).zip(oam.as_chunks::<4>().0);
        entries
            .filter(|(_, o)| (1..236).contains(&o[0]))
            .map(|(slot, &[y, tile, attr, x])| Self {
                x,
                // OAM holds the line above the sprite.
                y: y + 1,
                tile,
                attr,
                slot,
            })
            .collect()
    }

    /// What it looks like.
    #[must_use]
    pub const fn kind(self) -> Kind {
        Kind {
            tile: self.tile,
            palette: self.attr & 3,
        }
    }

    pub(super) fn at(self) -> (i32, i32) {
        (i32::from(self.x), i32::from(self.y))
    }

    /// Whether it is where the sprites of a player at `place` are.
    pub(super) fn is_near(self, place: (i32, i32)) -> bool {
        let (x, y) = self.at();
        wrap(x - place.0 - 4, 256).abs() <= REACH.0 && wrap(y - place.1 - 4, 256).abs() <= REACH.1
    }
}

/// What a sprite looks like: its tile and its palette. Flips and priority are left
/// out, because a player turns round and walks behind things.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Kind {
    /// The tile byte.
    pub tile: u8,
    /// The palette, 0 to 3.
    pub palette: u8,
}

/// What is known of a kind of sprite, least first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Mark {
    /// Seen at the player's place and hardly anywhere else, and never while a
    /// button was tried: a pose the buttons do nothing in.
    Pose,
    /// Seen at the place while the place was being steered.
    Steered,
    /// That, and the buttons were seen to move it.
    Certain,
}

/// Where one coordinate is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// Nowhere: it does not change.
    Fixed,
    /// One byte.
    Byte(u16),
    /// Eight bits of a 16-bit position with a fraction, from bit `shift` up.
    Word {
        /// The low byte.
        lo: u16,
        /// The high byte.
        hi: u16,
        /// How many bits are the fraction, 1 to 8.
        shift: u8,
    },
}

/// One coordinate of the player's place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Axis {
    /// Where it is read.
    pub source: Source,
    /// Whether that is a place in the world, from which the camera is taken off to
    /// get one on the screen.
    pub world: bool,
    /// What to add for the place the sprites are around.
    pub offset: u8,
}

impl Axis {
    /// The eight bits the game holds, through `peek`.
    pub fn read(self, mut peek: impl FnMut(u16) -> u8) -> u8 {
        match self.source {
            Source::Fixed => 0,
            Source::Byte(at) => peek(at),
            Source::Word { lo, hi, shift } => {
                let word = u16::from_le_bytes([peek(lo), peek(hi)]);
                (word >> u32::from(shift).min(15)) as u8
            }
        }
    }

    /// The place on the screen (0 to 255) that `value` means with the camera at
    /// `camera`, which was followed over the seams of the scroll ([`Way`]).
    ///
    /// A place in the world is the low byte of a count of pixels that starts again at
    /// 256 and nowhere else. A game that counts its world by screens of 240 lines goes
    /// from 239 to 0, and is 16 pixels out after each screen the camera has gone.
    pub(super) fn place(self, value: u8, camera: i32) -> i32 {
        let camera = if self.world { camera } else { 0 };
        (i32::from(value) - camera + i32::from(self.offset)) & 255
    }
}

/// One way the player is on the screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    /// Across.
    pub x: Axis,
    /// Down.
    pub y: Axis,
    /// The player's kinds of sprite. At least one is [`Mark::Certain`], or it would
    /// never be drawn.
    pub kinds: BTreeMap<Kind, Mark>,
}

impl Part {
    /// Whether it reads the same place as `other`.
    #[must_use]
    pub fn is_at(&self, other: &Self) -> bool {
        self.x == other.x && self.y == other.y
    }

    /// The two bytes it reads.
    pub(super) fn read(&self, mut peek: impl FnMut(u16) -> u8) -> [u8; 2] {
        [self.x.read(&mut peek), self.y.read(&mut peek)]
    }

    fn mark(&self, sprite: Sprite) -> Option<Mark> {
        self.kinds.get(&sprite.kind()).copied()
    }
}

/// Put `part` with `parts`: with the one that reads the same place if there is one
/// (another character there has other sprites), else after them.
///
/// # Errors
///
/// There is no room for it.
pub fn add(parts: &mut Vec<Part>, part: &Part) -> Result<(), String> {
    let full = || Err("this game's ghost map is full; remove it and start again".to_string());
    if part.kinds.len() > MAX_KINDS {
        return full();
    }
    if let Some(same) = parts.iter_mut().find(|p| p.is_at(part)) {
        let mut kinds = same.kinds.clone();
        for (&kind, &mark) in &part.kinds {
            let known = kinds.entry(kind).or_insert(mark);
            *known = mark.max(*known);
        }
        if kinds.len() > MAX_KINDS {
            return full();
        }
        same.kinds = kinds;
        return Ok(());
    }
    if parts.len() >= MAX_PARTS {
        return full();
    }
    parts.push(part.clone());
    Ok(())
}

/// Applies a rule's parts to one frame after another.
#[derive(Clone, Debug, Default)]
pub struct Follower {
    /// For each part, the last frame it held in and the place it had there.
    last: [Option<(usize, (i32, i32))>; MAX_PARTS],
}

impl Follower {
    /// The player's OAM slots in frame number `frame`, as a bit per slot: none when
    /// the rule does not hold. Frames are given in order.
    ///
    /// `read` holds `Part::read` for each part, from the RAM that describes the
    /// frame; `camera` is where the camera was, by the map or else by the scroll the
    /// frame was drawn with; and `sprites` is what it showed.
    pub fn step(
        &mut self,
        parts: &[Part],
        frame: usize,
        read: &[[u8; 2]],
        camera: Option<(i32, i32)>,
        sprites: &[Sprite],
    ) -> u64 {
        // With no one scroll there is no playfield: another screen, or none.
        let Some(camera) = camera else {
            self.last = [None; MAX_PARTS];
            return 0;
        };
        // How long ago a frame was, as far as that is a blink.
        let ago = |f: usize| frame.checked_sub(f).filter(|frames| *frames <= BLINK);
        let mut hits: Vec<u64> = Vec::new();
        for ((part, last), &[x, y]) in parts.iter().zip(&mut self.last).zip(read) {
            let place = (part.x.place(x, camera.0), part.y.place(y, camera.1));
            let (mut mine, mut here, mut away, mut certain) = (0u64, 0, 0, false);
            for s in sprites {
                let Some(mark) = part.mark(*s) else { continue };
                if s.is_near(place) {
                    mine |= 1 << (s.slot & 63);
                    here += 1;
                    certain |= mark == Mark::Certain;
                } else if mark >= Mark::Steered {
                    away += 1;
                }
            }
            // As many of the player's sprites elsewhere: the byte is not the place
            // just now, or somebody else has the same look.
            if here == 0 || away >= here {
                if last.is_some_and(|(f, _)| ago(f).is_none()) {
                    *last = None;
                }
                continue;
            }
            let goes_on = last.is_some_and(|(f, p)| {
                ago(f).is_some_and(|frames| {
                    let far = STRIDE * frames as i32;
                    wrap(place.0 - p.0, 256).abs() <= far && wrap(place.1 - p.1, 256).abs() <= far
                })
            });
            *last = (certain || goes_on).then_some((frame, place));
            if last.is_some() {
                hits.push(mine);
            }
        }
        // Two parts that see somebody at different places: nobody is sure. Any two, not
        // only neighbours: one that sees both would hide it from the others.
        let agree = |(i, a): (usize, &u64)| hits[i + 1..].iter().all(|b| a & b != 0);
        if hits.iter().enumerate().all(agree) {
            // All that any of them sees, whatever order they are in.
            hits.iter().fold(0, |all, mine| all | mine)
        } else {
            0
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RawPart {
    x: RawAxis,
    y: RawAxis,
    certain: Vec<[u8; 2]>,
    #[serde(default)]
    steered: Vec<[u8; 2]>,
    #[serde(default)]
    poses: Vec<[u8; 2]>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAxis {
    ram: Option<Vec<u16>>,
    shift: Option<u8>,
    #[serde(default)]
    world: bool,
    #[serde(default)]
    offset: u8,
}

fn axis(raw: &RawAxis, name: &str) -> Result<Axis, String> {
    let source = match (raw.ram.as_deref(), raw.shift) {
        (None, None) if raw.world => {
            return Err(format!(
                "player.{name}: without `ram` it is a place on the screen, not in the world"
            ));
        }
        (None, None) => Source::Fixed,
        (Some(&[at]), None) => Source::Byte(check_addr(at)?),
        (Some(&[lo, hi]), Some(shift)) => {
            if !(1..=8).contains(&shift) {
                return Err(format!("player.{name}.shift is 1 to 8"));
            }
            Source::Word {
                lo: check_addr(lo)?,
                hi: check_addr(hi)?,
                shift,
            }
        }
        _ => {
            return Err(format!(
                "player.{name}.ram is [address], or [low, high] with a `shift`"
            ));
        }
    };
    Ok(Axis {
        source,
        world: raw.world,
        offset: raw.offset,
    })
}

/// Check the `[[player]]` parts of a map.
///
/// # Errors
///
/// What is wrong, naming the key.
pub(super) fn parse(raw: &[RawPart]) -> Result<Vec<Part>, String> {
    if !(1..=MAX_PARTS).contains(&raw.len()) {
        return Err(format!("a map has 1 to {MAX_PARTS} [[player]] parts"));
    }
    raw.iter()
        .map(|p| {
            let (x, y) = (axis(&p.x, "x")?, axis(&p.y, "y")?);
            if x.source == Source::Fixed && y.source == Source::Fixed {
                return Err("player: x or y needs `ram`".to_string());
            }
            if p.certain.is_empty() {
                return Err("player.certain is empty, so nothing would be drawn".to_string());
            }
            let mut kinds = BTreeMap::new();
            for (list, mark) in [
                (&p.certain, Mark::Certain),
                (&p.steered, Mark::Steered),
                (&p.poses, Mark::Pose),
            ] {
                for &[tile, palette] in list {
                    if palette > 3 {
                        return Err(format!("player: palette {palette} is past 3"));
                    }
                    if kinds.insert(Kind { tile, palette }, mark).is_some() {
                        return Err(format!("player: [{tile}, {palette}] is listed twice"));
                    }
                }
            }
            if kinds.len() > MAX_KINDS {
                return Err(format!(
                    "a [[player]] part has at most {MAX_KINDS} kinds of sprite"
                ));
            }
            Ok(Part { x, y, kinds })
        })
        .collect()
}

/// The `[[player]]` parts as text that [`parse`] reads back.
pub(super) fn write(parts: &[Part], out: &mut String) {
    for part in parts {
        out.push_str("\n[[player]]\n");
        for (name, a) in [("x", part.x), ("y", part.y)] {
            let ram = match a.source {
                Source::Fixed => String::new(),
                Source::Byte(at) => format!("ram = [{at:#06x}], "),
                Source::Word { lo, hi, shift } => {
                    format!("ram = [{lo:#06x}, {hi:#06x}], shift = {shift}, ")
                }
            };
            let world = if a.world { "world = true, " } else { "" };
            let _ = writeln!(out, "{name} = {{ {ram}{world}offset = {} }}", a.offset);
        }
        for (name, mark) in [
            ("certain", Mark::Certain),
            ("steered", Mark::Steered),
            ("poses", Mark::Pose),
        ] {
            let kinds: Vec<String> = part
                .kinds
                .iter()
                .filter(|(_, m)| **m == mark)
                .map(|(k, _)| format!("[{},{}]", k.tile, k.palette))
                .collect();
            if !kinds.is_empty() {
                let _ = writeln!(out, "{name} = [{}]", kinds.join(","));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BODY: Kind = Kind {
        tile: 1,
        palette: 0,
    };
    const ARM: Kind = Kind {
        tile: 2,
        palette: 0,
    };
    const HURT: Kind = Kind {
        tile: 3,
        palette: 1,
    };

    fn byte(at: u16, world: bool, offset: u8) -> Axis {
        Axis {
            source: Source::Byte(at),
            world,
            offset,
        }
    }

    /// A player whose X is in the world and whose Y is on the screen.
    fn part() -> Part {
        Part {
            x: byte(0x10, true, 0),
            y: byte(0x12, false, 0),
            kinds: [
                (BODY, Mark::Certain),
                (ARM, Mark::Steered),
                (HURT, Mark::Pose),
            ]
            .into(),
        }
    }

    /// A part on the screen that knows `kinds`, all certain.
    fn sees(at: u16, kinds: &[Kind]) -> Part {
        Part {
            x: byte(at, false, 0),
            y: byte(0x12, false, 0),
            kinds: kinds.iter().map(|k| (*k, Mark::Certain)).collect(),
        }
    }

    fn sprite(slot: u8, x: u8, y: u8, kind: Kind) -> Sprite {
        Sprite {
            x,
            y,
            tile: kind.tile,
            attr: kind.palette | 0x40,
            slot,
        }
    }

    /// One frame of [`part`] alone, the player's bytes at (x, y).
    fn one(f: &mut Follower, n: usize, at: [u8; 2], camera: i32, sprites: &[Sprite]) -> u64 {
        f.step(&[part()], n, &[at], Some((camera, 0)), sprites)
    }

    #[test]
    fn the_players_sprites_are_those_of_its_kinds_near_its_place() {
        let mut f = Follower::default();
        let sprites = [
            sprite(4, 100, 80, BODY),
            sprite(5, 108, 88, ARM),
            // Its look, but the length of the screen away.
            sprite(6, 200, 80, HURT),
            // Beside the player, and somebody else.
            sprite(
                7,
                104,
                84,
                Kind {
                    tile: 1,
                    palette: 2,
                },
            ),
        ];
        // The byte is 100 in the world; the camera has gone 0, then 256 + 44.
        assert_eq!(one(&mut f, 0, [100, 80], 0, &sprites), 1 << 4 | 1 << 5);
        assert_eq!(one(&mut f, 1, [144, 80], 300, &sprites), 1 << 4 | 1 << 5);
        assert_eq!(one(&mut f, 2, [144, 80], 0, &sprites), 0, "not the place");
    }

    /// The reach is 22 across and 34 down from the middle of a small sprite, and
    /// wraps with the byte.
    #[test]
    fn the_reach_is_measured_the_short_way_round() {
        let at = |dx: i32, dy: i32| sprite(0, (dx & 255) as u8, (100 + dy) as u8, BODY);
        for (dx, dy, near) in [
            (26, 38, true),
            (27, 0, false),
            (0, 39, false),
            (-18, -30, true),
            (-19, 0, false),
            (0, -31, false),
        ] {
            assert_eq!(at(dx, dy).is_near((0, 100)), near, "{dx} {dy}");
        }
    }

    /// As many of the player's sprites elsewhere as here: nobody is drawn. A pose
    /// does not count as somebody elsewhere.
    #[test]
    fn a_double_of_the_player_hides_both() {
        let here = sprite(0, 100, 80, BODY);
        let mut f = Follower::default();
        let two = [here, sprite(1, 200, 80, ARM)];
        assert_eq!(one(&mut f, 0, [100, 80], 0, &two), 0);
        let two = [here, sprite(1, 200, 80, HURT)];
        assert_eq!(one(&mut f, 1, [100, 80], 0, &two), 1);
        let three = [here, sprite(1, 104, 88, ARM), sprite(2, 200, 80, ARM)];
        assert_eq!(one(&mut f, 2, [100, 80], 0, &three), 0b11);
    }

    /// A kind the buttons never moved cannot start, only follow.
    #[test]
    fn an_uncertain_sprite_follows_and_never_leads() {
        let hurt = [sprite(3, 100, 80, HURT)];
        let well = [sprite(3, 100, 80, BODY)];
        let mut f = Follower::default();
        assert_eq!(one(&mut f, 0, [100, 80], 0, &hurt), 0, "leads");
        assert_eq!(one(&mut f, 1, [100, 80], 0, &well), 8);
        assert_eq!(one(&mut f, 2, [100, 80], 0, &hurt), 8, "follows");
        // Six frames of nothing are a blink, seven are not.
        assert_eq!(one(&mut f, 8, [100, 80], 0, &hurt), 8);
        assert_eq!(one(&mut f, 15, [100, 80], 0, &hurt), 0);
        assert_eq!(one(&mut f, 16, [100, 80], 0, &hurt), 0, "and it is over");
    }

    /// Eight pixels a frame is a run; more is another place.
    #[test]
    fn a_jump_of_the_place_ends_it() {
        let at = |x: u8, y: u8, kind| [sprite(0, x, y, kind)];
        for (dx, dy, goes_on) in [(8, 0, true), (9, 0, false), (0, 8, true), (0, 9, false)] {
            let mut f = Follower::default();
            assert_eq!(one(&mut f, 0, [100, 80], 0, &at(100, 80, BODY)), 1);
            let (x, y) = (100 + dx, 80 + dy);
            let seen = one(&mut f, 1, [x, y], 0, &at(x, y, HURT));
            assert_eq!(seen == 1, goes_on, "{dx} {dy}");
        }
        // Two frames later twice as far.
        let mut f = Follower::default();
        one(&mut f, 0, [100, 80], 0, &at(100, 80, BODY));
        assert_eq!(one(&mut f, 2, [116, 80], 0, &at(116, 80, HURT)), 1);
    }

    #[test]
    fn a_picture_with_no_playfield_ends_it_too() {
        let mut f = Follower::default();
        let well = [sprite(0, 100, 80, BODY)];
        let hurt = [sprite(0, 100, 80, HURT)];
        assert_eq!(one(&mut f, 0, [100, 80], 0, &well), 1);
        assert_eq!(f.step(&[part()], 1, &[[100, 80]], None, &well), 0);
        assert_eq!(one(&mut f, 2, [100, 80], 0, &hurt), 0);
    }

    /// Two parts that agree are one player; two that see somebody at different
    /// places are nobody.
    #[test]
    fn parts_that_disagree_draw_nobody() {
        let mut other = part();
        other.x = byte(0x20, false, 0);
        let parts = [part(), other];
        let sprites = [sprite(0, 100, 80, BODY), sprite(1, 108, 80, ARM)];
        let mut f = Follower::default();
        let mut step = |n, second, sprites: &[Sprite]| {
            f.step(&parts, n, &[[100, 80], second], Some((0, 0)), sprites)
        };
        assert_eq!(step(0, [100, 80], &sprites), 0b11);
        // The second sees nothing: the first is enough.
        assert_eq!(step(1, [30, 200], &sprites), 0b11);
        // Two that each see some of the player, and one sprite in common, see all of it.
        let parts = [sees(0x10, &[BODY, ARM]), sees(0x11, &[ARM, HURT])];
        let three = [
            sprite(0, 100, 80, BODY),
            sprite(1, 108, 80, ARM),
            sprite(2, 100, 88, HURT),
        ];
        for order in [[0, 1], [1, 0]] {
            let p = order.map(|i: usize| parts[i].clone());
            let read = [[100, 80]; 2];
            let seen = Follower::default().step(&p, 0, &read, Some((0, 0)), &three);
            assert_eq!(seen, 0b111, "{order:?}");
        }
        let two = [
            sprite(0, 100, 80, BODY),
            sprite(1, 100, 88, BODY),
            sprite(2, 200, 80, BODY),
            sprite(3, 200, 88, BODY),
        ];
        assert_eq!(step(2, [200, 80], &two), 0, "each has as many elsewhere");
        let mut third = part();
        third.y = byte(0x21, false, 0);
        third.kinds = [(HURT, Mark::Certain)].into();
        let parts = [part(), third];
        let two = [sprite(0, 100, 80, BODY), sprite(1, 200, 80, HURT)];
        let read = [[100, 80], [200, 80]];
        let seen = Follower::default().step(&parts, 0, &read, Some((0, 0)), &two);
        assert_eq!(seen, 0, "both are certain, of two sprites");
    }

    /// The answer does not depend on the order of the parts: one that sees both of two
    /// people does not make them one.
    #[test]
    fn a_part_between_two_that_disagree_settles_nothing() {
        let parts = [
            sees(0x10, &[BODY]),
            sees(0x11, &[BODY, ARM]),
            sees(0x13, &[ARM]),
        ];
        let read = [[100, 80], [116, 80], [140, 80]];
        let two = [sprite(0, 100, 80, BODY), sprite(1, 138, 80, ARM)];
        for order in [[0, 1, 2], [1, 0, 2], [0, 2, 1]] {
            let step = |of: &[usize]| {
                let p: Vec<Part> = of.iter().map(|&i| parts[i].clone()).collect();
                let r: Vec<_> = of.iter().map(|&i| read[i]).collect();
                Follower::default().step(&p, 0, &r, Some((0, 0)), &two)
            };
            assert_eq!(step(&order), 0, "{order:?}");
            assert_eq!(step(&[1]), 0b11, "the middle one sees both");
        }
    }

    #[test]
    fn a_coordinate_is_read_as_the_map_says() {
        let peek = |at: u16| match at {
            0x20 => 0x5A,
            0x21 => 0xC3,
            _ => 0,
        };
        let word = |lo, hi, shift| Axis {
            source: Source::Word { lo, hi, shift },
            world: false,
            offset: 0,
        };
        assert_eq!(byte(0x20, false, 9).read(peek), 0x5A);
        assert_eq!(word(0x20, 0x21, 4).read(peek), 0x35);
        assert_eq!(word(0x21, 0x20, 4).read(peek), 0xAC);
        assert_eq!(word(0x20, 0x21, 8).read(peek), 0xC3);
        let fixed = Axis {
            source: Source::Fixed,
            ..byte(0, false, 77)
        };
        assert_eq!((fixed.read(peek), fixed.place(0, 500)), (0, 77));
        assert_eq!(byte(0, true, 250).place(10, 300), (10 - 300 + 250) & 255);
    }

    #[test]
    fn sprites_parked_off_the_screen_are_not_listed() {
        let mut oam = [0xFF; 256];
        oam[..16].copy_from_slice(&[0, 1, 2, 3, 1, 5, 6, 7, 235, 9, 10, 11, 236, 1, 1, 1]);
        let s = Sprite::table(&oam);
        assert_eq!(s.len(), 2);
        assert_eq!(
            s[0],
            Sprite {
                x: 7,
                y: 2,
                tile: 5,
                attr: 6,
                slot: 1
            }
        );
        assert_eq!((s[1].y, s[1].slot), (236, 2));
    }

    /// What cannot be read back is not taken in, whether it joins a part or is a new one.
    #[test]
    fn a_part_with_too_many_kinds_is_refused_either_way() {
        let kinds = |n: usize| {
            let kind = |i: usize| Kind {
                tile: (i % 256) as u8,
                palette: (i / 256) as u8,
            };
            (0..n).map(|i| (kind(i), Mark::Certain)).collect()
        };
        let of = |n| Part {
            kinds: kinds(n),
            ..part()
        };
        let mut parts = Vec::new();
        assert!(add(&mut parts, &of(MAX_KINDS + 1)).is_err());
        assert_eq!(parts, []);
        add(&mut parts, &of(MAX_KINDS)).expect("as many as a map may have");
    }

    /// A frame that is not later than the last one goes on from nothing.
    #[test]
    fn frames_out_of_order_and_far_apart_are_no_link() {
        let hurt = [sprite(3, 100, 80, HURT)];
        let well = [sprite(3, 100, 80, BODY)];
        for next in [4, 5, usize::MAX] {
            let mut f = Follower::default();
            assert_eq!(one(&mut f, 5, [100, 80], 0, &well), 8);
            let seen = one(&mut f, next, [100, 80], 0, &hurt);
            assert_eq!(seen != 0, next == 5, "{next}");
        }
    }

    /// Another character at the same bytes joins the part; one at other bytes is
    /// a part of its own; there is an end to both.
    #[test]
    fn adding_a_character_keeps_the_ones_before() {
        let mut parts = vec![part()];
        let mut second = part();
        second.kinds = [
            (ARM, Mark::Certain),
            (BODY, Mark::Pose),
            (
                Kind {
                    tile: 9,
                    palette: 3,
                },
                Mark::Certain,
            ),
        ]
        .into();
        add(&mut parts, &second).expect("room");
        assert_eq!(parts.len(), 1);
        let marks: Vec<Mark> = parts[0].kinds.values().copied().collect();
        // Body, arm, hurt, the new one: the better mark of each.
        assert_eq!(
            marks,
            [Mark::Certain, Mark::Certain, Mark::Pose, Mark::Certain]
        );
        for n in 1..MAX_PARTS {
            let mut p = part();
            p.x.offset = n as u8;
            add(&mut parts, &p).expect("room");
            assert_eq!(parts.len(), n + 1);
        }
        let mut p = part();
        p.x.offset = 100;
        let before = parts.clone();
        assert!(add(&mut parts, &p).expect_err("full").contains("full"));
        let mut p = part();
        p.kinds = (0..=255)
            .map(|tile| (Kind { tile, palette: 3 }, Mark::Pose))
            .collect();
        assert!(add(&mut parts, &p).is_err(), "too many kinds");
        assert_eq!(parts, before, "and nothing changed");
    }
}
