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
        /// How many slots.
        count: u8,
    },
    /// The sprites that look like the player and are where RAM says it is.
    Player(Vec<Part>),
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
    /// The camera is the scroll the PPU used ([`super::camera`]).
    seen_camera: bool,
    /// `RustyNES` made this map from an answer of the player's, who can take it back.
    found: bool,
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
    sprites: Option<RawSprites>,
    player: Option<Vec<player::RawPart>>,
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
        // The format first: a later one may have keys this version does not know, and
        // its number says more than their names.
        let format = text.parse::<toml::Table>().ok();
        let format = format.and_then(|t| t.get("format")?.as_integer());
        if let Some(format) = format.filter(|f| !(1..=i64::from(MAP_FORMAT)).contains(f)) {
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
        if raw.ram_delay > 1 {
            return Err("ram_delay is 0 or 1".to_string());
        }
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
            seen_camera,
            found: false,
            scene: raw.scene,
            ram_delay: raw.ram_delay,
            goal,
            limit_frames,
        })
    }

    /// The rule of a `[sprites]` table.
    fn slot_rule(s: RawSprites) -> Result<SpriteRule, String> {
        Ok(match (s.slots, s.first_slot, s.first_offset, s.count) {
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
    pub(super) camera: (i32, i32),
    scene: [u8; MAX_SCENE],
    /// What each part of a player rule reads.
    pub(super) player: [[u8; 2]; MAX_PARTS],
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
        let mut player = [[0; 2]; MAX_PARTS];
        for (out, part) in player.iter_mut().zip(map.parts()) {
            *out = part.read(|at| nes.peek(at));
        }
        Self {
            first,
            camera,
            scene,
            player,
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
        let e = map("[[player]]\nx = { ram = [1] }\ny = {}\ncertain = [[1, 0]]\n");
        assert!(e.expect_err("old format").contains("format = 2"));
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
            (part("x = {}\ny = {}\n", SURE), "needs `ram`"),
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
