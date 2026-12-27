// SPDX-License-Identifier: GPL-3.0-or-later
//! The **ghost map**: which of a game's sprites are the player, and where the
//! camera is (`T-GHOST-RACE`, ADR 0053).
//!
//! A ghost is drawn by cutting the player's sprites out of a second console's
//! picture. Nothing in the hardware says which of the 64 sprites are the
//! player, so a small per-game TOML file does. `docs/ghost-racing.md` is the
//! user documentation of the format; this module is its parser.
//!
//! # A map is untrusted input
//!
//! Maps are meant to be shared, so a map is validated completely before any of
//! it is used: an unknown key, a RAM address outside work RAM or cartridge
//! RAM, a sprite slot past 63 and a goal that does not parse are each refused
//! with the reason. A map can only select what is READ; nothing in it can write
//! to a console.
//!
//! # Two formats
//!
//! Format 1 (v3.8.0) names the player's OAM slots. Format 2 (v3.8.2, ADR 0058) can
//! say instead what the player looks like and where RAM holds its place
//! ([`super::player`]), and in it a map with no `[camera]` has its camera taken from
//! the scroll the PPU used ([`super::camera`]). A map of format 1 means exactly what
//! it did. A version that knows only format 1 refuses a map of format 2, and says why.

use rustynes_core::Nes;
use rustynes_core::speedrun::{Trigger, ra_flat_to_cpu};
use serde::Deserialize;

use super::player::{self, MAX_PARTS, Part};

/// The largest map file read, in bytes. A real map is under 1 KiB.
pub const MAX_MAP_BYTES: u64 = 16 * 1024;
/// The newest format this build reads, and the one it writes.
const MAP_FORMAT: u32 = 2;
/// At most this many `scene` bytes.
const MAX_SCENE: usize = 8;
/// The longest goal condition, in bytes (the Worker's limit too).
pub const MAX_GOAL_BYTES: usize = 256;
/// The name of a map `RustyNES` made.
const FOUND_NAME: &str = "Your character";
/// The longest `name`.
const MAX_NAME_CHARS: usize = 64;
/// The longest run a goal may be given: an hour at 60 Hz.
pub const MAX_LIMIT_FRAMES: u32 = 216_000;

/// Which OAM slots hold the player.
#[derive(Clone, Debug, PartialEq, Eq)]
enum SpriteRule {
    /// None: nothing says which they are (the fallback with no map, ADR 0057).
    Unknown,
    /// Every slot ([`GhostMap::whole_screen`]).
    All,
    /// A fixed set, as a bit per slot.
    Fixed(u64),
    /// `count` slots from the one RAM names, wrapping at 64: for a game that
    /// rotates its sprites through OAM to share flicker.
    Moving {
        /// The RAM byte holding the first slot.
        addr: u16,
        /// Whether that byte is an OAM byte offset (slot * 4).
        offset: bool,
        /// How many slots; at most, where RAM says how many.
        count: u8,
        /// The RAM byte that says how many.
        count_at: Option<u16>,
    },
    /// The sprites that look like the player and are where RAM says it is.
    Player(Vec<Part>),
}

/// A camera coordinate in RAM: low byte, and high byte if it has one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Coord {
    lo: u16,
    hi: Option<u16>,
    /// What one of the high byte counts: 256, or 240 for a game that counts its world by
    /// screens of 240 lines.
    page: i32,
    /// Where the coordinate starts again at 0, if it does.
    wrap: Option<i32>,
}

impl Coord {
    fn read(self, nes: &mut Nes) -> i32 {
        let hi = self.hi.map_or(0, |a| nes.peek(a));
        i32::from(hi) * self.page + i32::from(nes.peek(self.lo))
    }

    /// `a - b`; the shorter way round where the coordinate starts again.
    fn between(coord: Option<Self>, a: i32, b: i32) -> i32 {
        let far = a - b;
        coord.and_then(|c| c.wrap).map_or(far, |wrap| {
            let ahead = far.rem_euclid(wrap);
            if ahead > wrap / 2 {
                ahead - wrap
            } else {
                ahead
            }
        })
    }
}

/// How many frames before the shown frame the RAM that describes it is read (0 or 1),
/// for each of the three things it describes; see [`RamSampler`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Delay {
    sprites: u8,
    camera: u8,
    scene: u8,
}

impl Delay {
    /// `one` for all three, where `each` does not say otherwise.
    fn parse(one: u8, each: Option<RawDelay>) -> Result<Self, String> {
        let of = |each: Option<u8>| each.unwrap_or(one);
        let (sprites, camera, scene) =
            each.map_or((None, None, None), |d| (d.sprites, d.camera, d.scene));
        let delay = Self {
            sprites: of(sprites),
            camera: of(camera),
            scene: of(scene),
        };
        if [one, delay.sprites, delay.camera, delay.scene]
            .iter()
            .any(|&d| d > 1)
        {
            return Err("ram_delay, and each delay, is 0 or 1".to_string());
        }
        Ok(delay)
    }
}

/// A validated ghost map.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhostMap {
    /// A label for the panel; may be empty.
    pub name: String,
    /// The ROM this map is for ([`Nes::rom_sha256`]), `None` for the fallback.
    pub rom_sha256: Option<[u8; 32]>,
    sprites: SpriteRule,
    camera_x: Option<Coord>,
    camera_y: Option<Coord>,
    /// The camera is the scroll the PPU used ([`super::camera`]).
    seen_camera: bool,
    /// `RustyNES` made this map from an answer of the player's, who can take it back.
    found: bool,
    scene: Vec<u16>,
    delay: Delay,
    /// Where on the player's screen a ghost may be drawn: left, top, and the right and
    /// bottom it does not reach. A status bar is outside.
    pub(super) playfield: Option<[u16; 4]>,
    /// While this holds in the ghost's game there is no player to draw.
    pub(super) hidden_when: Option<String>,
    /// The finish condition, in the speedrun timer's grammar.
    pub goal: Option<String>,
    /// The longest run, in frames.
    pub limit_frames: Option<u32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMap {
    format: u32,
    rom_sha256: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    ram_delay: u8,
    delay: Option<RawDelay>,
    playfield: Option<[u16; 4]>,
    hidden_when: Option<String>,
    #[serde(default)]
    scene: Vec<u16>,
    sprites: Option<RawSprites>,
    player: Option<Vec<player::RawPart>>,
    camera: Option<RawCamera>,
    run: Option<RawRun>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDelay {
    sprites: Option<u8>,
    camera: Option<u8>,
    scene: Option<u8>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSprites {
    slots: Option<Vec<u8>>,
    first_slot: Option<u16>,
    first_offset: Option<u16>,
    count: Option<u8>,
    count_at: Option<u16>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCamera {
    x: Option<Vec<u16>>,
    y: Option<Vec<u16>>,
    page_x: Option<u16>,
    page_y: Option<u16>,
    wrap_x: Option<u16>,
    wrap_y: Option<u16>,
}

impl RawCamera {
    /// Whether it says anything that format 1 has no word for.
    const fn is_new(&self) -> bool {
        self.page_x.is_some()
            || self.page_y.is_some()
            || self.wrap_x.is_some()
            || self.wrap_y.is_some()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRun {
    goal: Option<String>,
    limit_frames: Option<u32>,
}

/// Decode a 64-digit hex SHA-256.
///
/// # Errors
///
/// A string that is not exactly 64 hex digits.
pub fn parse_sha256(text: &str) -> Result<[u8; 32], String> {
    let mut out = [0u8; 32];
    hex::decode_to_slice(text.trim(), &mut out)
        .map_err(|_| "rom_sha256 must be 64 hex digits".to_string())?;
    Ok(out)
}

/// Check a goal condition: its length, its characters and its grammar.
///
/// # Errors
///
/// The reason it cannot be used.
pub fn check_goal(goal: &str) -> Result<(), String> {
    if goal.len() > MAX_GOAL_BYTES {
        return Err(format!("the goal is longer than {MAX_GOAL_BYTES} bytes"));
    }
    if !goal.bytes().all(|b| b.is_ascii_graphic()) {
        return Err("the goal must be printable ASCII without spaces".to_string());
    }
    Trigger::parse(goal)
        .map(|_| ())
        .map_err(|e| format!("the goal does not parse: {e}"))
}

/// Check that `goal` reads only what the console has.
///
/// The grammar takes any address of `RetroAchievements`' flat map, and the console
/// answers up to `0xFFFF`. What is above reads as 0, so a goal that compares it with 0
/// was reached on the first frame. Apart from [`check_goal`], because a file made
/// before v3.8.2 may hold such a goal and still loads: the race is what is refused.
///
/// # Errors
///
/// The address, or that the goal does not parse.
pub fn check_goal_reads(goal: &str) -> Result<(), String> {
    check_goal(goal)?;
    let mut trigger = Trigger::parse(goal).map_err(|e| e.to_string())?;
    let mut outside = None;
    // Every operand is read at every evaluation, whatever the others came to.
    trigger.evaluate(true, &mut |at| {
        if ra_flat_to_cpu(at).is_none() {
            outside.get_or_insert(at);
        }
        0
    });
    outside.map_or(Ok(()), |at| {
        Err(format!(
            "the goal reads address {at:#x}, and the console has none above 0xffff"
        ))
    })
}

/// A goal the player has typed: [`clean_goal`] and [`check_goal_reads`].
///
/// # Errors
///
/// The reason it cannot be used.
pub fn typed_goal(goal: &str) -> Result<String, String> {
    let goal = clean_goal(goal)?;
    check_goal_reads(&goal).map(|()| goal)
}

/// A goal as a player writes it, checked.
///
/// The condition grammar lets a 16-bit
/// operand have a space for its size (`0x 0015`); a goal is stored and sent
/// without spaces, so it becomes the other spelling of the same, `0x0015`.
///
/// # Errors
///
/// The reason it cannot be used.
pub fn clean_goal(goal: &str) -> Result<String, String> {
    let goal = goal.trim().replace("0x ", "0x").replace("0X ", "0X");
    check_goal(&goal).map(|()| goal)
}

/// Check a run limit.
///
/// # Errors
///
/// A limit of zero or above [`MAX_LIMIT_FRAMES`].
pub fn check_limit(limit: u32) -> Result<(), String> {
    if (1..=MAX_LIMIT_FRAMES).contains(&limit) {
        Ok(())
    } else {
        Err(format!("limit_frames must be 1 to {MAX_LIMIT_FRAMES}"))
    }
}

/// `addr` is work RAM or cartridge RAM: the only places a map may read. A
/// peek has no side effect anywhere, but a map naming a register or ROM is a
/// mistake worth reporting.
pub(super) fn check_addr(addr: u16) -> Result<u16, String> {
    match addr {
        0x0000..=0x07FF | 0x6000..=0x7FFF => Ok(addr),
        _ => Err(format!(
            "address {addr:#06x} is not RAM (0x0000-0x07ff or 0x6000-0x7fff)"
        )),
    }
}

/// The number of a file that did not read, if it is of a later format than `known`: a
/// later one may have keys this version does not know, and its number says more than
/// their names.
pub(super) fn later_format(text: &str, known: u32) -> Option<i64> {
    let table = text.parse::<toml::Table>().ok()?;
    let format = table.get("format")?.as_integer()?;
    (!(1..=i64::from(known)).contains(&format)).then_some(format)
}

fn coord(
    raw: Option<Vec<u16>>,
    axis: &str,
    page: Option<u16>,
    wrap: Option<u16>,
) -> Result<Option<Coord>, String> {
    let Some(v) = raw else {
        return if page.or(wrap).is_some() {
            Err(format!(
                "camera.page_{axis} and wrap_{axis} need camera.{axis}"
            ))
        } else {
            Ok(None)
        };
    };
    let (lo, hi) = match v.as_slice() {
        [lo] => (check_addr(*lo)?, None),
        [lo, hi] => (check_addr(*lo)?, Some(check_addr(*hi)?)),
        _ => return Err(format!("camera.{axis} is [low] or [low, high]")),
    };
    if page.is_some_and(|p| !(1..=256).contains(&p) || hi.is_none()) {
        return Err(format!("camera.page_{axis} is 1 to 256, with a high byte"));
    }
    if wrap.is_some_and(|w| w < 2) {
        return Err(format!("camera.wrap_{axis} is 2 or more"));
    }
    Ok(Some(Coord {
        lo,
        hi,
        page: page.map_or(256, i32::from),
        wrap: wrap.map(i32::from),
    }))
}

impl GhostMap {
    /// The map used when a game has none and the player asked for the ghost's
    /// whole screen: every sprite of it, enemies too, at its own screen position.
    /// Right only for a game that does not scroll.
    #[must_use]
    pub const fn whole_screen() -> Self {
        Self::with(SpriteRule::All)
    }

    /// The map used when a game has none: the ghost is not drawn, because nothing
    /// says which of its sprites are the player (ADR 0057).
    #[must_use]
    pub const fn fallback() -> Self {
        Self::with(SpriteRule::Unknown)
    }

    const fn with(sprites: SpriteRule) -> Self {
        Self {
            name: String::new(),
            rom_sha256: None,
            sprites,
            camera_x: None,
            camera_y: None,
            seen_camera: false,
            found: false,
            scene: Vec::new(),
            delay: Delay {
                sprites: 0,
                camera: 0,
                scene: 0,
            },
            playfield: None,
            hidden_when: None,
            goal: None,
            limit_frames: None,
        }
    }

    /// Parse and validate a map.
    ///
    /// # Errors
    ///
    /// The reason the map was refused, naming the key.
    pub fn parse(text: &str) -> Result<Self, String> {
        if text.len() as u64 > MAX_MAP_BYTES {
            return Err(format!("a ghost map is at most {MAX_MAP_BYTES} bytes"));
        }
        // The format first (`later_format` says why).
        if let Some(format) = later_format(text, MAP_FORMAT) {
            return Err(format!(
                "ghost map format {format} is not supported (this version reads 1 to {MAP_FORMAT})"
            ));
        }
        let raw: RawMap = toml::from_str(text).map_err(|e| e.message().to_string())?;
        if raw.name.chars().count() > MAX_NAME_CHARS || raw.name.chars().any(char::is_control) {
            return Err(format!(
                "name must be at most {MAX_NAME_CHARS} printable characters"
            ));
        }
        let new = raw.delay.is_some()
            || raw.playfield.is_some()
            || raw.hidden_when.is_some()
            || raw.camera.as_ref().is_some_and(RawCamera::is_new)
            || raw.sprites.as_ref().is_some_and(|s| s.count_at.is_some());
        if new && raw.format == 1 {
            return Err(
                "delay, playfield, hidden_when, camera.page_*, camera.wrap_* and \
                 sprites.count_at need format = 2"
                    .to_string(),
            );
        }
        let delay = Delay::parse(raw.ram_delay, raw.delay)?;
        if raw
            .playfield
            .is_some_and(|[l, t, r, b]| l >= r || t >= b || r > 256 || b > 240)
        {
            return Err("playfield is [left, top, right, bottom] within 256 by 240".to_string());
        }
        let hidden_when = raw
            .hidden_when
            .map(|when| {
                typed_goal(&when)
                    .map_err(|e| format!("hidden_when: {}", e.replace("goal", "condition")))
            })
            .transpose()?;
        if raw.scene.len() > MAX_SCENE {
            return Err(format!("scene lists at most {MAX_SCENE} addresses"));
        }
        for &a in &raw.scene {
            check_addr(a)?;
        }
        let sprites = match (raw.sprites, raw.player) {
            (Some(s), None) => Self::slot_rule(s)?,
            (None, Some(_)) if raw.format == 1 => {
                return Err("[[player]] needs format = 2".to_string());
            }
            (None, Some(parts)) => SpriteRule::Player(player::parse(&parts)?),
            _ => return Err("a map needs either [sprites] or [[player]]".to_string()),
        };
        let seen_camera = raw.format > 1 && raw.camera.is_none();
        let (camera_x, camera_y) = match raw.camera {
            None => (None, None),
            Some(c) => (
                coord(c.x, "x", c.page_x, c.wrap_x)?,
                coord(c.y, "y", c.page_y, c.wrap_y)?,
            ),
        };
        let (goal, limit_frames) = match raw.run {
            None => (None, None),
            Some(r) => {
                let goal = r.goal.as_deref().map(clean_goal).transpose()?;
                if let Some(l) = r.limit_frames {
                    check_limit(l)?;
                }
                (goal, r.limit_frames)
            }
        };
        Ok(Self {
            name: raw.name,
            rom_sha256: Some(parse_sha256(&raw.rom_sha256)?),
            sprites,
            camera_x,
            camera_y,
            seen_camera,
            found: false,
            scene: raw.scene,
            delay,
            playfield: raw.playfield,
            hidden_when,
            goal,
            limit_frames,
        })
    }

    /// The rule of a `[sprites]` table.
    fn slot_rule(s: RawSprites) -> Result<SpriteRule, String> {
        Ok(match (s.slots, s.first_slot, s.first_offset, s.count) {
            (Some(slots), None, None, None) if s.count_at.is_none() => {
                if slots.is_empty() {
                    return Err("sprites.slots is empty".to_string());
                }
                let mut bits = 0u64;
                for slot in slots {
                    if slot > 63 {
                        return Err(format!("sprite slot {slot} is past 63"));
                    }
                    bits |= 1 << slot;
                }
                SpriteRule::Fixed(bits)
            }
            (None, first, offset, Some(count)) if first.is_some() != offset.is_some() => {
                if !(1..=64).contains(&count) {
                    return Err("sprites.count is 1 to 64".to_string());
                }
                SpriteRule::Moving {
                    addr: check_addr(first.or(offset).unwrap_or_default())?,
                    offset: offset.is_some(),
                    count,
                    count_at: s.count_at.map(check_addr).transpose()?,
                }
            }
            _ => {
                return Err(
                    "sprites needs either `slots`, or `count` with one of `first_slot` \
                     and `first_offset`"
                        .to_string(),
                );
            }
        })
    }

    /// The map of a game whose player `RustyNES` found and the player confirmed: 1 to
    /// [`MAX_PARTS`] `parts`, as [`player::add`] keeps them. The store keeps no other,
    /// and of more than that a race would look at the first ones only.
    #[must_use]
    pub fn of_player(rom_sha256: [u8; 32], parts: Vec<Part>) -> Self {
        let mut map = Self::fallback();
        map.rom_sha256 = Some(rom_sha256);
        map.name = FOUND_NAME.to_string();
        map.sprites = SpriteRule::Player(parts);
        map.seen_camera = true;
        map.found = true;
        map
    }

    /// A map of [`Self::of_player`] as a file. `None` for any other: those are their
    /// author's, and `RustyNES` never writes one.
    #[must_use]
    pub fn to_toml(&self) -> Option<String> {
        let (Some(rom), SpriteRule::Player(parts), true) =
            (&self.rom_sha256, &self.sprites, self.found)
        else {
            return None;
        };
        if !(1..=MAX_PARTS).contains(&parts.len()) {
            // It would not load again.
            return None;
        }
        let mut out = format!(
            "format = {MAP_FORMAT}\nrom_sha256 = \"{}\"\nname = {}\n",
            hex::encode(rom),
            toml::Value::from(self.name.as_str())
        );
        player::write(parts, &mut out);
        Some(out)
    }

    /// This map as one `RustyNES` made, which the store knows by its mark.
    pub(super) const fn into_found(mut self) -> Self {
        self.found = matches!(self.sprites, SpriteRule::Player(_));
        self
    }

    /// Whether `RustyNES` made it from an answer of the player's, who can take it back.
    #[must_use]
    pub const fn is_found(&self) -> bool {
        self.found
    }

    /// Whether the two consoles' cameras are found by looking ([`super::camera`]).
    pub(super) const fn has_seen_camera(&self) -> bool {
        self.seen_camera
    }

    /// The parts of a player rule; none for a map that names slots.
    #[must_use]
    pub fn parts(&self) -> &[Part] {
        match &self.sprites {
            SpriteRule::Player(parts) => parts,
            _ => &[],
        }
    }

    /// [`Self::parse`], also refusing a map for another game.
    ///
    /// # Errors
    ///
    /// As [`Self::parse`], or that the map is for a different ROM.
    pub fn parse_for(text: &str, rom_sha256: &[u8; 32]) -> Result<Self, String> {
        let map = Self::parse(text)?;
        if map.rom_sha256.as_ref() != Some(rom_sha256) {
            return Err("this ghost map is for a different ROM".to_string());
        }
        Ok(map)
    }

    /// Whether a ghost with this map can be seen at all.
    #[must_use]
    pub const fn draws(&self) -> bool {
        !matches!(self.sprites, SpriteRule::Unknown)
    }

    /// Whether this is the no-map fallback.
    #[must_use]
    pub const fn is_fallback(&self) -> bool {
        self.rom_sha256.is_none()
    }

    /// The player's OAM slots, as a bit per slot, under `ram`, of a map that names
    /// them.
    pub(super) fn slots(&self, ram: &RamSample) -> u64 {
        match self.sprites {
            // A player rule needs the sprites too (`super::player::Follower`).
            SpriteRule::Unknown | SpriteRule::Player(_) => 0,
            SpriteRule::All => u64::MAX,
            SpriteRule::Fixed(bits) => bits,
            SpriteRule::Moving {
                offset,
                count,
                count_at,
                ..
            } => {
                let first = if offset { ram.first / 4 } else { ram.first };
                let count = count_at.map_or(count, |_| ram.count.min(count));
                (0..count).fold(0, |bits, i| bits | 1 << (first.wrapping_add(i) & 63))
            }
        }
    }
}

/// The RAM a map reads, at one frame boundary.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct RamSample {
    first: u8,
    count: u8,
    pub(super) camera: (i32, i32),
    scene: [u8; MAX_SCENE],
    /// What each part of a player rule reads.
    pub(super) player: [[u8; 2]; MAX_PARTS],
}

impl RamSample {
    /// Read `map`'s bytes from `nes`, without side effects.
    fn read(map: &GhostMap, nes: &mut Nes) -> Self {
        let mut axis = |c: Option<Coord>| c.map_or(0, |c| c.read(nes));
        let camera = (axis(map.camera_x), axis(map.camera_y));
        let mut scene = [0u8; MAX_SCENE];
        for (out, &a) in scene.iter_mut().zip(&map.scene) {
            *out = nes.peek(a);
        }
        let (first, count) = match map.sprites {
            SpriteRule::Moving { addr, count_at, .. } => {
                (nes.peek(addr), count_at.map_or(0, |at| nes.peek(at)))
            }
            _ => (0, 0),
        };
        let mut player = [[0; 2]; MAX_PARTS];
        for (out, part) in player.iter_mut().zip(map.parts()) {
            *out = part.read(|at| nes.peek(at));
        }
        Self {
            first,
            count,
            camera,
            scene,
            player,
        }
    }

    /// How far to move a ghost sprite so it sits in `player`'s view of the
    /// world `map` tells of, or `None` when the two are in different scenes.
    pub(super) fn shift_to(&self, player: &Self, map: &GhostMap) -> Option<(i32, i32)> {
        (self.scene == player.scene).then(|| {
            (
                Coord::between(map.camera_x, self.camera.0, player.camera.0),
                Coord::between(map.camera_y, self.camera.1, player.camera.1),
            )
        })
    }
}

/// Reads a map's RAM once a frame, and hands back the sample that describes
/// the frame on screen.
///
/// `Nes::run_frame` begins at scanline 0, just after vertical blank. The
/// sprites and scroll a frame shows were committed in that vertical blank, from
/// RAM as it stood when the blank began. A game whose logic runs on past the
/// blank still holds those values at scanline 0 (`ram_delay = 0`); one that
/// finishes its logic inside the blank has already moved on to the next
/// frame's, and the matching values are those of one frame boundary earlier
/// (`ram_delay = 1`). A game may do some of it before the blank and some in it, so since
/// v3.8.2 the sprites, the camera and the scene can each have their own (`[delay]`).
#[derive(Clone, Debug, Default)]
pub(super) struct RamSampler {
    now: Option<RamSample>,
    before: Option<RamSample>,
}

impl RamSampler {
    /// Sample `nes` as a frame is about to run.
    pub(super) fn sample(&mut self, map: &GhostMap, nes: &mut Nes) {
        self.before = self.now;
        self.now = Some(RamSample::read(map, nes));
    }

    /// The sample describing the frame that just ran, if there is one yet.
    pub(super) fn shown(&self, map: &GhostMap) -> Option<RamSample> {
        let of = |delay| if delay == 0 { self.now } else { self.before };
        let sprites = of(map.delay.sprites)?;
        Some(RamSample {
            camera: of(map.delay.camera)?.camera,
            scene: of(map.delay.scene)?.scene,
            ..sprites
        })
    }

    /// Whether the sprites of `map` are of the frame before the last one sampled.
    pub(super) const fn sprites_lag(map: &GhostMap) -> bool {
        map.delay.sprites != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    fn map(body: &str) -> Result<GhostMap, String> {
        GhostMap::parse(&format!("format = 1\nrom_sha256 = \"{HASH}\"\n{body}"))
    }

    /// A limit is of use to a run that is ended by hand too.
    #[test]
    fn both_maps_for_a_game_without_one_say_so_and_only_one_draws() {
        let (none, whole) = (GhostMap::fallback(), GhostMap::whole_screen());
        assert!(none.is_fallback() && whole.is_fallback());
        assert!(!none.draws() && whole.draws());
    }

    #[test]
    fn a_limit_needs_no_goal() {
        let m = map("[sprites]\nslots = [4]\n[run]\nlimit_frames = 900\n").expect("valid");
        assert_eq!((m.goal.as_deref(), m.limit_frames), (None, Some(900)));
    }

    /// `0x 0015` and `0x0015` are one 16-bit operand, and a goal has no spaces.
    #[test]
    fn a_goal_may_spell_out_a_sixteen_bit_operand() {
        assert_eq!(clean_goal("0x 0015=1"), Ok("0x0015=1".to_string()));
        assert_eq!(clean_goal(" 0xH0015=1 "), Ok("0xH0015=1".to_string()));
        assert!(clean_goal("0xH0015 = 1").is_err());
        let m = map("[sprites]\nslots = [4]\n[run]\ngoal = \"0x 0015=1_d0x 0015!=1\"\n")
            .expect("valid");
        assert_eq!(m.goal.as_deref(), Some("0x0015=1_d0x0015!=1"));
    }

    /// Every operand is looked at, on both sides, in every group and to its last byte.
    #[test]
    fn a_goal_may_read_only_what_the_console_has() {
        for good in [
            "0xH0015=1",
            "0xHffff=0",
            "0xfffe=0",
            "5=5",
            "d0xH0010=3S0xH07ff=1",
        ] {
            assert_eq!(check_goal_reads(good), Ok(()), "{good}");
        }
        for (bad, at) in [
            ("0xH10000=0", "0x10000"),
            ("0=0xH10000", "0x10000"),
            ("0xH0015=1_0xH20000=0", "0x20000"),
            ("0xH0015=1S0xH0016=1Sp0xH30000=0", "0x30000"),
            ("0xffff=0", "0x10000"),
        ] {
            assert_eq!(check_goal(bad), Ok(()), "{bad}: an old file with it loads");
            let why = check_goal_reads(bad).expect_err(bad);
            assert!(why.contains(at), "{bad}: {why}");
            assert!(typed_goal(bad).is_err());
        }
        assert!(check_goal_reads("junk").is_err());
    }

    /// The keys of v3.8.2 are format 2's: in format 1 they are refused with that word,
    /// since a version that knows only format 1 does not know them.
    #[test]
    fn the_new_keys_need_the_new_format() {
        for (top, sprites, camera) in [
            ("playfield = [0, 32, 256, 240]\n", "slots = [4]", ""),
            ("hidden_when = \"0xH0010=0\"\n", "slots = [4]", ""),
            ("delay = { camera = 1 }\n", "slots = [4]", ""),
            ("", "first_slot = 1\ncount = 4\ncount_at = 2", ""),
            ("", "slots = [4]", "page_y = 240\n"),
            ("", "slots = [4]", "wrap_x = 512\n"),
        ] {
            let body =
                format!("{top}[sprites]\n{sprites}\n[camera]\nx = [1]\ny = [2, 3]\n{camera}");
            let e = map(&body).expect_err("format 1");
            assert!(e.contains("format = 2"), "{e}");
            map2(&body).expect("format 2");
        }
        for (bad, why) in [
            (
                "playfield = [0, 32, 257, 240]\n[sprites]\nslots = [4]\n",
                "playfield",
            ),
            (
                "playfield = [9, 0, 9, 240]\n[sprites]\nslots = [4]\n",
                "playfield",
            ),
            ("delay = { scene = 2 }\n[sprites]\nslots = [4]\n", "0 or 1"),
            (
                "hidden_when = \"0xH10000=0\"\n[sprites]\nslots = [4]\n",
                "0x10000",
            ),
            ("[sprites]\nslots = [4]\ncount_at = 3\n", "needs either"),
            (
                "[sprites]\nfirst_slot = 1\ncount = 4\ncount_at = 0x2002\n",
                "not RAM",
            ),
            (
                "[sprites]\nslots = [4]\n[camera]\nx = [1]\npage_x = 240\n",
                "high byte",
            ),
            (
                "[sprites]\nslots = [4]\n[camera]\nx = [1]\nwrap_x = 1\n",
                "2 or more",
            ),
            (
                "[sprites]\nslots = [4]\n[camera]\nx = [1]\nwrap_y = 256\n",
                "need camera.y",
            ),
        ] {
            let e = map2(bad).expect_err(bad);
            assert!(e.contains(why), "{bad}: {e}");
        }
    }

    /// Two frames of RAM: which of them is read for what.
    #[test]
    fn sprites_camera_and_scene_have_their_own_delay() {
        let mut nes = Nes::from_rom(&super::super::tests::rom()).expect("loads");
        let body = "[sprites]\nfirst_slot = 0x700\ncount = 4\n[camera]\nx = [0x701]\n";
        let sampled = |nes: &mut Nes, delay: &str| {
            let map = map2(&format!("scene = [0x702]\n{delay}\n{body}")).expect("valid");
            let mut ram = RamSampler::default();
            for n in [10, 20] {
                (0x700..0x703).for_each(|at| nes.poke_ram(at, n));
                ram.sample(&map, nes);
            }
            let s = ram.shown(&map).expect("two frames");
            (s.first, s.camera.0, s.scene[0])
        };
        assert_eq!(sampled(&mut nes, ""), (20, 20, 20));
        assert_eq!(sampled(&mut nes, "ram_delay = 1"), (10, 10, 10));
        assert_eq!(sampled(&mut nes, "delay = { camera = 1 }"), (20, 10, 20));
        let mixed = "ram_delay = 1\ndelay = { sprites = 0 }";
        assert_eq!(sampled(&mut nes, mixed), (20, 10, 10));
        let mixed = "delay = { scene = 1 }";
        assert_eq!(sampled(&mut nes, mixed), (20, 20, 10));
    }

    /// A camera that starts again at 512, and one counted by screens of 240 lines.
    #[test]
    fn a_camera_may_wrap_and_count_by_other_screens() {
        let mut nes = Nes::from_rom(&super::super::tests::rom()).expect("loads");
        let mut at = |map: &GhostMap, [xl, xh, yl, yh]: [u8; 4]| {
            for (at, v) in (0x700..).zip([xl, xh, yl, yh]) {
                nes.poke_ram(at, v);
            }
            RamSample::read(map, &mut nes)
        };
        let axes = "x = [0x700, 0x701]\ny = [0x702, 0x703]\n";
        let plain = map2(&format!("[sprites]\nslots = [4]\n[camera]\n{axes}")).expect("valid");
        let new = map2(&format!(
            "[sprites]\nslots = [4]\n[camera]\n{axes}wrap_x = 512\npage_y = 240\n"
        ))
        .expect("valid");
        // X 506 and 4: ten apart over the end. Y 239 of one screen and 2 of the next.
        let (ghost, player) = ([4, 0, 2, 1], [250, 1, 239, 0]);
        let shift = |ghost: RamSample, player: RamSample, map| ghost.shift_to(&player, map);
        let old = shift(at(&plain, ghost), at(&plain, player), &plain);
        assert_eq!(old, Some((-502, 19)), "as before");
        let now = shift(at(&new, ghost), at(&new, player), &new);
        assert_eq!(now, Some((10, 3)));
        let back = shift(at(&new, player), at(&new, ghost), &new);
        assert_eq!(back, Some((-10, -3)));
    }

    /// RAM says how many sprites there are, and the map how many there can be.
    #[test]
    fn the_number_of_sprites_may_be_in_ram() {
        let mut nes = Nes::from_rom(&super::super::tests::rom()).expect("loads");
        let map = map2("[sprites]\nfirst_slot = 0x700\ncount = 8\ncount_at = 0x701\n");
        let map = map.expect("valid");
        nes.poke_ram(0x700, 62);
        for (n, want) in [(0, 0), (1, 1), (4, 4), (8, 8), (200, 8)] {
            nes.poke_ram(0x701, n);
            let ram = RamSample::read(&map, &mut nes);
            assert_eq!(map.slots(&ram).count_ones(), want, "{n}");
        }
    }

    #[test]
    fn a_full_map_parses() {
        let m = map(
            "name = \"Demo\"\nram_delay = 1\nscene = [0x16]\n[sprites]\nslots = [4, 5, 63]\n\
             [camera]\nx = [0x13, 0x14]\ny = [0x6000]\n\
             [run]\ngoal = \"0xH0015=1\"\nlimit_frames = 3600\n",
        )
        .expect("valid");
        assert_eq!(m.slots(&RamSample::default()), 1 << 4 | 1 << 5 | 1 << 63);
        assert_eq!(m.goal.as_deref(), Some("0xH0015=1"));
        assert_eq!(m.limit_frames, Some(3600));
        assert_eq!(m.rom_sha256.expect("set")[1], 0x11);
    }

    #[test]
    fn a_camera_coordinate_takes_both_its_bytes() {
        // NROM whose reset vector points at a loop: RAM is what the test pokes.
        let mut rom = vec![0u8; 16 + 0x4000 + 0x2000];
        rom[..8].copy_from_slice(b"NES\x1A\x01\x01\x00\x00");
        rom[16..19].copy_from_slice(&[0x4C, 0x00, 0xC0]);
        rom[16 + 0x3FFD] = 0xC0;
        let mut nes = Nes::from_rom(&rom).expect("loads");
        let m =
            map("[sprites]\nslots = [1]\n[camera]\nx = [0x20, 0x21]\ny = [0x22]\n").expect("valid");
        for (at, v) in [(0x20, 0x34), (0x21, 0x12), (0x22, 0x56), (0x23, 0x78)] {
            nes.poke_ram(at, v);
        }
        assert_eq!(RamSample::read(&m, &mut nes).camera, (0x1234, 0x56));
    }

    #[test]
    fn a_moving_rule_follows_ram_and_wraps() {
        let m = map("[sprites]\nfirst_offset = 0x20\ncount = 3\n").expect("valid");
        let ram = RamSample {
            first: 62 * 4,
            ..RamSample::default()
        };
        assert_eq!(m.slots(&ram), 1 << 62 | 1 << 63 | 1);
        let m = map("[sprites]\nfirst_slot = 0x20\ncount = 2\n").expect("valid");
        let ram = RamSample {
            first: 7,
            ..RamSample::default()
        };
        assert_eq!(m.slots(&ram), 1 << 7 | 1 << 8);
    }

    #[test]
    fn a_bad_map_is_refused_with_its_reason() {
        for (body, why) in [
            ("[sprites]\nslots = []\n", "empty"),
            ("[sprites]\nslots = [64]\n", "past 63"),
            ("[sprites]\ncount = 2\n", "needs either"),
            (
                "[sprites]\nfirst_slot = 1\nfirst_offset = 2\ncount = 2\n",
                "needs either",
            ),
            ("[sprites]\nslots = [1]\ncount = 2\n", "needs either"),
            ("[sprites]\nfirst_slot = 0x2002\ncount = 2\n", "not RAM"),
            ("[sprites]\nfirst_slot = 0\ncount = 0\n", "1 to 64"),
            ("scene = [0x8000]\n[sprites]\nslots = [1]\n", "not RAM"),
            (
                "scene = [0,1,2,3,4,5,6,7,8]\n[sprites]\nslots = [1]\n",
                "at most 8",
            ),
            ("ram_delay = 2\n[sprites]\nslots = [1]\n", "0 or 1"),
            ("write = 1\n[sprites]\nslots = [1]\n", "unknown field"),
            ("name = \"a\\u0007\"\n[sprites]\nslots = [1]\n", "printable"),
            (
                "[sprites]\nslots = [1]\n[camera]\nx = [1, 2, 3]\n",
                "[low, high]",
            ),
            (
                "[sprites]\nslots = [1]\n[run]\ngoal = \"nonsense\"\n",
                "does not parse",
            ),
            (
                "[sprites]\nslots = [1]\n[run]\ngoal = \"0xH0000=1\"\nlimit_frames = 0\n",
                "limit_frames",
            ),
        ] {
            let e = map(body).expect_err(body);
            assert!(e.contains(why), "{body:?}: {e}");
        }
        // A later format, whatever else is in it that this version does not know.
        for (n, more) in [(3, "[later]\nkey = 1\n"), (0, "")] {
            let text = format!("format = {n}\nrom_sha256 = \"\"\n{more}[sprites]\nslots = [1]\n");
            let e = GhostMap::parse(&text).expect_err("format");
            assert!(e.contains(&format!("format {n} is not supported")), "{e}");
        }
        assert!(GhostMap::parse(&" ".repeat(20_000)).is_err());
    }

    fn map2(body: &str) -> Result<GhostMap, String> {
        GhostMap::parse(&format!("format = 2\nrom_sha256 = \"{HASH}\"\n{body}"))
    }

    /// Format 1 is read as it was: no camera is no camera, and it has no player rule.
    #[test]
    fn a_map_of_the_first_format_means_what_it_did() {
        let old = map("[sprites]\nslots = [4]\n").expect("valid");
        assert!(!old.has_seen_camera() && !old.is_found() && old.parts().is_empty());
        let new = map2("[sprites]\nslots = [4]\n").expect("valid");
        assert!(new.has_seen_camera());
        assert_eq!(new.slots(&RamSample::default()), 1 << 4);
        let named = map2("[sprites]\nslots = [4]\n[camera]\nx = [1]\n").expect("valid");
        assert!(!named.has_seen_camera());
        // An empty table names none and turns the seen one off too: as in format 1.
        let off = map2("[sprites]\nslots = [4]\n[camera]\n").expect("valid");
        assert!(!off.has_seen_camera());
        assert_eq!((&off.camera_x, &off.camera_y), (&None, &None));
        let e = map("[[player]]\nx = { ram = [1] }\ny = {}\ncertain = [[1, 0]]\n");
        assert!(e.expect_err("old format").contains("format = 2"));
    }

    /// A character that is always at one place of the screen, the world going by behind it:
    /// neither coordinate is read anywhere.
    #[test]
    fn a_character_may_stand_still_on_the_screen() {
        let body = "[[player]]\nx = { offset = 120 }\ny = { offset = 90 }\ncertain = [[1, 0]]\n";
        let map = map2(body).expect("valid");
        let place = |f: fn(&Part) -> player::Axis| f(&map.parts()[0]).offset;
        assert_eq!((place(|p| p.x), place(|p| p.y)), (120, 90));
        let again = GhostMap::parse(&map.clone().into_found().to_toml().expect("ours"));
        assert_eq!(again.expect("valid").parts(), map.parts());
    }

    /// What is written is what is read back, whatever is in it.
    #[test]
    fn a_found_map_is_written_and_read_back() {
        use player::{Axis, Kind, Mark, Source};
        let axis = |source, world, offset| Axis {
            source,
            world,
            offset,
        };
        let word = Source::Word {
            lo: 0x301,
            hi: 0x300,
            shift: 5,
        };
        let kind = |tile, palette| Kind { tile, palette };
        let parts = vec![
            Part {
                x: axis(Source::Byte(0x86), true, 248),
                y: axis(word, false, 0),
                kinds: [
                    (kind(0, 3), Mark::Certain),
                    (kind(255, 0), Mark::Certain),
                    (kind(7, 1), Mark::Steered),
                    (kind(8, 2), Mark::Pose),
                ]
                .into(),
            },
            Part {
                x: axis(Source::Fixed, false, 120),
                y: axis(Source::Byte(0x7FF), true, 1),
                kinds: [(kind(1, 0), Mark::Certain)].into(),
            },
        ];
        let sha = parse_sha256(HASH).expect("hex");
        let made = GhostMap::of_player(sha, parts);
        assert!(made.draws() && !made.is_fallback() && made.is_found());
        assert_eq!(GhostMap::of_player(sha, vec![]).to_toml(), None, "nobody");
        for (n, is_kept) in [(MAX_PARTS, true), (MAX_PARTS + 1, false)] {
            let many = GhostMap::of_player(sha, vec![made.parts()[0].clone(); n]);
            assert_eq!(many.to_toml().is_some(), is_kept, "{n} parts");
        }
        let text = made.to_toml().expect("RustyNES's own");
        let read = GhostMap::parse_for(&text, &sha).expect(&text);
        assert!(!read.is_found(), "a file does not say whose it is");
        assert_eq!(read.to_toml(), None, "and is nobody else's to write");
        assert_eq!(read.into_found(), made);
        let mut odd = made;
        odd.name = "a \"b\" \\ 'c' # d".to_string();
        let text = odd.to_toml().expect("RustyNES's own");
        assert_eq!(GhostMap::parse(&text).expect(&text).into_found(), odd);
        let named = map("[sprites]\nslots = [4]\n").expect("valid");
        assert!(
            !named.into_found().is_found(),
            "only a player rule is an answer"
        );
    }

    #[test]
    fn a_bad_player_rule_is_refused_with_its_reason() {
        const XY: &str = "x = { ram = [1] }\ny = { ram = [2] }\n";
        const SURE: &str = "certain = [[1, 0]]\n";
        let part = |xy: &str, kinds: &str| format!("[[player]]\n{xy}{kinds}");
        let good = part(XY, SURE);
        assert_eq!(map2(&good).expect("valid").parts().len(), 1);
        let many = |n: usize| -> String {
            let k: Vec<String> = (0..n)
                .map(|i| format!("[{},{}]", i % 256, i / 256))
                .collect();
            format!("certain = [{}]\n", k.join(","))
        };
        assert!(map2(&part(XY, &many(256))).is_ok());
        for (body, why) in [
            ("player = []\n".to_string(), "1 to 8"),
            (good.repeat(9), "1 to 8"),
            (format!("{good}[sprites]\nslots = [1]\n"), "either"),
            (String::new(), "either"),
            (
                part("x = { ram = [1] }\ny = { world = true }\n", SURE),
                "player.y",
            ),
            (part("x = { ram = [0x2002] }\ny = {}\n", SURE), "not RAM"),
            (
                part("x = { ram = [1, 0x800], shift = 4 }\ny = {}\n", SURE),
                "not RAM",
            ),
            (part("x = { ram = [1, 2] }\ny = {}\n", SURE), "player.x.ram"),
            (
                part("x = { ram = [1], shift = 4 }\ny = {}\n", SURE),
                "player.x.ram",
            ),
            (part("x = { ram = [] }\ny = {}\n", SURE), "player.x.ram"),
            (
                part("x = { ram = [1, 2], shift = 0 }\ny = {}\n", SURE),
                "1 to 8",
            ),
            (
                part("x = { ram = [1, 2], shift = 9 }\ny = {}\n", SURE),
                "1 to 8",
            ),
            (
                part("x = { ram = [1], offset = 256 }\ny = {}\n", SURE),
                "256",
            ),
            (
                part("x = { ram = [1], poke = 1 }\ny = {}\n", SURE),
                "unknown field",
            ),
            (part(XY, ""), "certain"),
            (
                part(XY, "certain = []\nsteered = [[1, 0]]\n"),
                "certain is empty",
            ),
            (part(XY, "certain = [[1, 4]]\n"), "past 3"),
            (part(XY, "certain = [[1, 0]]\nposes = [[1, 0]]\n"), "twice"),
            (part(XY, &many(257)), "at most 256"),
            (
                part(XY, "certain = [[1, 0]]\nenemy = [[1, 0]]\n"),
                "unknown field",
            ),
        ] {
            let e = map2(&body).expect_err(&body);
            assert!(e.contains(why), "{body:?}: {e}");
        }
    }

    #[test]
    fn a_map_for_another_rom_is_refused() {
        let text = format!("format = 1\nrom_sha256 = \"{HASH}\"\n[sprites]\nslots = [1]\n");
        let sha = parse_sha256(HASH).expect("hex");
        assert!(GhostMap::parse_for(&text, &sha).is_ok());
        let e = GhostMap::parse_for(&text, &[0; 32]).expect_err("other ROM");
        assert!(e.contains("different ROM"), "{e}");
    }

    #[test]
    fn a_long_goal_is_refused() {
        let long = vec!["0xH0000=1"; 40].join("_");
        assert!(check_goal(&long).expect_err("long").contains("longer"));
        assert!(check_goal("0xH0000 = 1").is_err());
    }
}
