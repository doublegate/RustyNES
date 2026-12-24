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

use rustynes_core::Nes;
use rustynes_core::speedrun::Trigger;
use serde::Deserialize;

/// The largest map file read, in bytes. A real map is under 1 KiB.
pub const MAX_MAP_BYTES: u64 = 16 * 1024;
/// The format this build writes and reads.
const MAP_FORMAT: u32 = 1;
/// At most this many `scene` bytes.
const MAX_SCENE: usize = 8;
/// The longest goal condition, in bytes (the Worker's limit too).
pub const MAX_GOAL_BYTES: usize = 256;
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
        /// How many slots.
        count: u8,
    },
}

/// A 16-bit camera coordinate in RAM: low byte, and high byte if it has one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Coord {
    lo: u16,
    hi: Option<u16>,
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
    scene: Vec<u16>,
    /// How many frames before the shown frame the RAM that describes it is
    /// read (0 or 1); see [`RamSampler`].
    ram_delay: u8,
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
    #[serde(default)]
    scene: Vec<u16>,
    sprites: RawSprites,
    camera: Option<RawCamera>,
    run: Option<RawRun>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawSprites {
    slots: Option<Vec<u8>>,
    first_slot: Option<u16>,
    first_offset: Option<u16>,
    count: Option<u8>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCamera {
    x: Option<Vec<u16>>,
    y: Option<Vec<u16>>,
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
fn check_addr(addr: u16) -> Result<u16, String> {
    match addr {
        0x0000..=0x07FF | 0x6000..=0x7FFF => Ok(addr),
        _ => Err(format!(
            "address {addr:#06x} is not RAM (0x0000-0x07ff or 0x6000-0x7fff)"
        )),
    }
}

fn coord(raw: Option<Vec<u16>>, axis: &str) -> Result<Option<Coord>, String> {
    let Some(v) = raw else { return Ok(None) };
    match v.as_slice() {
        [lo] => Ok(Some(Coord {
            lo: check_addr(*lo)?,
            hi: None,
        })),
        [lo, hi] => Ok(Some(Coord {
            lo: check_addr(*lo)?,
            hi: Some(check_addr(*hi)?),
        })),
        _ => Err(format!("camera.{axis} is [low] or [low, high]")),
    }
}

impl GhostMap {
    /// The map used when a game has none and the player asked for the ghost's
    /// whole screen: every sprite of it, enemies too, at its own screen position.
    /// Right only for a game that does not scroll.
    #[must_use]
    pub const fn whole_screen() -> Self {
        let mut map = Self::fallback();
        map.sprites = SpriteRule::All;
        map
    }

    /// The map used when a game has none: the ghost is not drawn, because nothing
    /// says which of its sprites are the player (ADR 0057).
    #[must_use]
    pub const fn fallback() -> Self {
        Self {
            name: String::new(),
            rom_sha256: None,
            sprites: SpriteRule::Unknown,
            camera_x: None,
            camera_y: None,
            scene: Vec::new(),
            ram_delay: 0,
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
        let raw: RawMap = toml::from_str(text).map_err(|e| e.message().to_string())?;
        if raw.format != MAP_FORMAT {
            return Err(format!(
                "ghost map format {} is not supported (this version reads {MAP_FORMAT})",
                raw.format
            ));
        }
        if raw.name.chars().count() > MAX_NAME_CHARS || raw.name.chars().any(char::is_control) {
            return Err(format!(
                "name must be at most {MAX_NAME_CHARS} printable characters"
            ));
        }
        if raw.ram_delay > 1 {
            return Err("ram_delay is 0 or 1".to_string());
        }
        if raw.scene.len() > MAX_SCENE {
            return Err(format!("scene lists at most {MAX_SCENE} addresses"));
        }
        for &a in &raw.scene {
            check_addr(a)?;
        }
        let s = raw.sprites;
        let sprites = match (s.slots, s.first_slot, s.first_offset, s.count) {
            (Some(slots), None, None, None) => {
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
                }
            }
            _ => {
                return Err(
                    "sprites needs either `slots`, or `count` with one of `first_slot` \
                     and `first_offset`"
                        .to_string(),
                );
            }
        };
        let (camera_x, camera_y) = match raw.camera {
            None => (None, None),
            Some(c) => (coord(c.x, "x")?, coord(c.y, "y")?),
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
            scene: raw.scene,
            ram_delay: raw.ram_delay,
            goal,
            limit_frames,
        })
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

    /// The player's OAM slots, as a bit per slot, under `ram`.
    pub(super) fn slots(&self, ram: &RamSample) -> u64 {
        match self.sprites {
            SpriteRule::Unknown => 0,
            SpriteRule::All => u64::MAX,
            SpriteRule::Fixed(bits) => bits,
            SpriteRule::Moving { offset, count, .. } => {
                let first = if offset { ram.first / 4 } else { ram.first };
                (0..count).fold(0, |bits, i| bits | 1 << (first.wrapping_add(i) & 63))
            }
        }
    }
}

/// The RAM a map reads, at one frame boundary.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct RamSample {
    first: u8,
    camera: (i32, i32),
    scene: [u8; MAX_SCENE],
}

impl RamSample {
    /// Read `map`'s bytes from `nes`, without side effects.
    fn read(map: &GhostMap, nes: &mut Nes) -> Self {
        let mut axis = |c: Option<Coord>| {
            c.map_or(0, |c| {
                let hi = c.hi.map_or(0, |a| nes.peek(a));
                i32::from(u16::from_le_bytes([nes.peek(c.lo), hi]))
            })
        };
        let camera = (axis(map.camera_x), axis(map.camera_y));
        let mut scene = [0u8; MAX_SCENE];
        for (out, &a) in scene.iter_mut().zip(&map.scene) {
            *out = nes.peek(a);
        }
        let first = match map.sprites {
            SpriteRule::Moving { addr, .. } => nes.peek(addr),
            _ => 0,
        };
        Self {
            first,
            camera,
            scene,
        }
    }

    /// How far to move a ghost sprite so it sits in `player`'s view of the
    /// world, or `None` when the two are in different scenes.
    pub(super) fn shift_to(&self, player: &Self) -> Option<(i32, i32)> {
        (self.scene == player.scene).then_some((
            self.camera.0 - player.camera.0,
            self.camera.1 - player.camera.1,
        ))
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
/// (`ram_delay = 1`).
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
    pub(super) const fn shown(&self, map: &GhostMap) -> Option<&RamSample> {
        if map.ram_delay == 0 {
            self.now.as_ref()
        } else {
            self.before.as_ref()
        }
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
        let e = GhostMap::parse("format = 2\nrom_sha256 = \"\"\n[sprites]\nslots = [1]\n")
            .expect_err("format");
        assert!(e.contains("format 2"), "{e}");
        assert!(GhostMap::parse(&" ".repeat(20_000)).is_err());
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
