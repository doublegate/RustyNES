// SPDX-License-Identifier: GPL-3.0-or-later
//! Same-seed challenges: a start two people can both begin from, the file they
//! exchange it in, and the check that a run really was one (`T-GHOST-RACE`).
//!
//! # What "the same start" means
//!
//! The console is deterministic, so on one version of `RustyNES` two runs start
//! equal when the ROM, the hardware options and the start point are equal. A
//! [`Challenge`] fixes all three: the ROM by hash, the options to the stock ones
//! for that ROM (nobody's Game Genie codes, overclock or console model), and
//! the start, which is one of:
//!
//! - **a seed**: power-on, with work RAM filled from 64 bits. It can be rebuilt
//!   by every version;
//! - **inputs**: power-on and a recorded lead-in, for a start in the middle of
//!   a game. It is rebuilt by playing the lead-in, and a hash of the state it
//!   should arrive at says whether this version got there;
//! - **a state**: an embedded save state, for a game whose way here was not
//!   recorded. Another version may be unable to load it, so it is the last
//!   resort, and refused with the reason when it cannot be.
//!
//! The start is expressed as a [`Movie`] with no frames
//! ([`Challenge::start_movie`]), because `Movie::seek_to_start` is already the
//! one path that puts a console at a recorded start and refuses the wrong ROM,
//! region or board.
//!
//! # What a check proves
//!
//! [`verify_run`] replays a run's input from the challenge's start and confirms
//! that the goal is first met on exactly its last frame. That proves the input
//! reaches the goal in that many frames. It does **not** prove a person played
//! it: a tool-assisted run passes too. It also needs the run to be from this
//! version's emulation epoch, as online results do.

use rustynes_core::speedrun::{Trigger, ra_flat_to_cpu};
use rustynes_core::{
    BoardDescription, EMULATION_EPOCH, HardwareOptions, Movie, Nes, PowerOnRam, StartPoint,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::map::{check_goal, check_goal_reads, check_limit, parse_sha256};
use super::record::state_hash;

/// The longest run when a challenge does not say: ten minutes at 60 Hz.
pub const DEFAULT_LIMIT_FRAMES: u32 = 36_000;
/// The largest challenge file read. A seed challenge is a few hundred bytes; a
/// save state in hex is the bulk of the other kind.
pub const MAX_CHALLENGE_BYTES: u64 = 16 * 1024 * 1024;
const CHALLENGE_FORMAT: u32 = 1;

/// The longest lead-in replayed: ten minutes at 60 Hz.
const MAX_LEAD_IN: usize = 36_000;

/// Where a challenge starts; see the module docs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChallengeStart {
    /// A power-on with work RAM filled from this seed.
    Seed(u64),
    /// Where a recorded run from power-on ends.
    Inputs {
        /// The run.
        lead_in: Vec<u8>,
        /// The state hash it ends on.
        check: u64,
    },
    /// A save state (a `.rns` blob).
    State(Vec<u8>),
}

/// A same-seed challenge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Challenge {
    /// The service's id, when it came from there (`d-20261218`, `r-…`).
    pub id: Option<String>,
    /// The ROM ([`Nes::rom_sha256`]).
    pub rom_sha256: [u8; 32],
    /// The emulation epoch it was made under. A result board is for one epoch;
    /// a challenge swapped by hand can be run under another.
    pub epoch: u32,
    /// The start.
    pub start: ChallengeStart,
    /// The finish condition; `None` for a challenge the runners time by hand.
    pub goal: Option<String>,
    /// The longest run, in frames.
    pub limit_frames: u32,
    /// When the service stops taking results (Unix seconds).
    pub closes_at: Option<u64>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawChallenge {
    format: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    rom_sha256: String,
    epoch: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    seed: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    goal: Option<String>,
    limit_frames: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    closes_at: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_check: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    inputs: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    state: Option<String>,
}

/// A service id, as the service makes them: `d-` and 8 digits, or `r-` and 8
/// of `[A-Z2-9]`. (The client's own check is in `rustynes_netplay::challenge`,
/// which an offline build does not have.)
#[must_use]
pub fn valid_id(id: &str) -> bool {
    let all = |s: &str, f: fn(u8) -> bool| s.len() == 8 && s.bytes().all(f);
    id.strip_prefix("d-")
        .is_some_and(|d| all(d, |b| b.is_ascii_digit()))
        || id
            .strip_prefix("r-")
            .is_some_and(|r| all(r, |b| b.is_ascii_uppercase() || (b'2'..=b'9').contains(&b)))
}

/// Parse a seed (or a hash) as 16 hex digits.
///
/// # Errors
///
/// Anything else.
pub fn parse_hex64(text: &str) -> Result<u64, String> {
    let t = text.trim();
    if t.len() == 16 && t.bytes().all(|b| b.is_ascii_hexdigit()) {
        u64::from_str_radix(t, 16).map_err(|e| e.to_string())
    } else {
        Err("a seed or a hash is 16 hex digits".to_string())
    }
}

impl Challenge {
    /// A seed challenge for `rom` under this build's epoch.
    #[must_use]
    pub const fn from_seed(
        rom_sha256: [u8; 32],
        seed: u64,
        goal: Option<String>,
        limit_frames: u32,
    ) -> Self {
        Self {
            id: None,
            rom_sha256,
            epoch: EMULATION_EPOCH,
            start: ChallengeStart::Seed(seed),
            goal,
            limit_frames,
            closes_at: None,
        }
    }

    /// A challenge that starts where the game on `nes` is now. `recording` is
    /// the run that brought it here, if one is being recorded: from power-on it
    /// becomes the lead-in, so any version can try to rebuild the start;
    /// otherwise the state itself is embedded.
    #[must_use]
    pub fn from_here(
        nes: &mut Nes,
        recording: Option<&Movie>,
        goal: Option<String>,
        limit_frames: u32,
    ) -> Self {
        let start = match recording {
            Some(m)
                if m.start == StartPoint::PowerOn
                    && (1..=MAX_LEAD_IN).contains(&m.len())
                    && super::replayable(m).is_ok() =>
            {
                ChallengeStart::Inputs {
                    lead_in: m.serialize(),
                    check: start_hash(nes),
                }
            }
            _ => ChallengeStart::State(nes.snapshot()),
        };
        Self {
            start,
            ..Self::from_seed(*nes.rom_sha256(), 0, goal, limit_frames)
        }
    }

    /// Parse and validate a challenge file.
    ///
    /// # Errors
    ///
    /// The reason it was refused.
    pub fn from_toml(text: &str) -> Result<Self, String> {
        if text.len() as u64 > MAX_CHALLENGE_BYTES {
            return Err("the challenge is too large".to_string());
        }
        let raw: RawChallenge = toml::from_str(text).map_err(|e| e.message().to_string())?;
        if raw.format != CHALLENGE_FORMAT {
            return Err(format!(
                "challenge format {} is not supported (this version reads {CHALLENGE_FORMAT})",
                raw.format
            ));
        }
        if let Some(id) = &raw.id
            && !valid_id(id)
        {
            return Err("the challenge id is malformed".to_string());
        }
        if let Some(goal) = &raw.goal {
            check_goal(goal)?;
        }
        check_limit(raw.limit_frames)?;
        let bytes =
            |text: String| hex::decode(text).map_err(|_| "the start is not valid hex".to_string());
        let start = match (raw.seed, raw.inputs, raw.start_check, raw.state) {
            (Some(seed), None, None, None) => ChallengeStart::Seed(parse_hex64(&seed)?),
            (None, Some(inputs), Some(check), None) => ChallengeStart::Inputs {
                lead_in: bytes(inputs)?,
                check: parse_hex64(&check)?,
            },
            (None, None, None, Some(state)) => ChallengeStart::State(bytes(state)?),
            _ => {
                return Err(
                    "a challenge has one start: a seed, inputs with a start_check, or a state"
                        .to_string(),
                );
            }
        };
        Ok(Self {
            id: raw.id,
            rom_sha256: parse_sha256(&raw.rom_sha256)?,
            epoch: raw.epoch,
            start,
            goal: raw.goal,
            limit_frames: raw.limit_frames,
            closes_at: raw.closes_at,
        })
    }

    /// The text of a challenge file, read back first, so that no file is
    /// written that [`Self::from_toml`] or the size limit would refuse.
    ///
    /// # Errors
    ///
    /// Why it would not read back.
    pub fn to_file(&self) -> Result<String, String> {
        let text = self.to_toml();
        if text.len() as u64 > MAX_CHALLENGE_BYTES {
            return Err("the challenge is too large for a file".to_string());
        }
        Self::from_toml(&text).map(|_| text)
    }

    /// The challenge as a file.
    ///
    /// # Panics
    ///
    /// Never: every field is a plain TOML value.
    #[must_use]
    pub fn to_toml(&self) -> String {
        let (mut seed, mut inputs, mut start_check, mut state) = (None, None, None, None);
        match &self.start {
            ChallengeStart::Seed(s) => seed = Some(format!("{s:016x}")),
            ChallengeStart::Inputs { lead_in, check } => {
                inputs = Some(hex::encode(lead_in));
                start_check = Some(format!("{check:016x}"));
            }
            ChallengeStart::State(b) => state = Some(hex::encode(b)),
        }
        toml::to_string(&RawChallenge {
            format: CHALLENGE_FORMAT,
            id: self.id.clone(),
            rom_sha256: hex::encode(self.rom_sha256),
            epoch: self.epoch,
            seed,
            goal: self.goal.clone(),
            limit_frames: self.limit_frames,
            closes_at: self.closes_at,
            start_check,
            inputs,
            state,
        })
        .expect("plain values serialize")
    }

    /// The start every entrant begins from, as a movie with no frames, for the
    /// cartridge image `rom`.
    ///
    /// The options are those of a console freshly built from the ROM, so they
    /// depend on nothing the player has configured; a lead-in brings the ones
    /// it was recorded with. Rebuilding a lead-in emulates it, so this belongs
    /// on a worker thread.
    ///
    /// # Errors
    ///
    /// The image does not load or is not the challenge's ROM, or the start
    /// cannot be rebuilt on this version, with the reason.
    pub fn start_movie(&self, rom: &[u8]) -> Result<Movie, String> {
        let mut nes = crate::hdpack_off::console(Nes::from_rom(rom)).map_err(|e| e.to_string())?;
        if nes.rom_sha256() != &self.rom_sha256 {
            return Err("the challenge is for a different ROM".to_string());
        }
        let mut options = HardwareOptions::capture(&nes);
        let start = match &self.start {
            ChallengeStart::Seed(seed) => {
                options.power_on_ram = PowerOnRam::Seeded(*seed);
                StartPoint::PowerOn
            }
            ChallengeStart::Inputs { lead_in, check } => {
                options = play_lead_in(&mut nes, lead_in, *check)?;
                StartPoint::SaveState(nes.snapshot())
            }
            ChallengeStart::State(blob) => {
                nes.restore(blob).map_err(|e| {
                    format!(
                        "the challenge starts from a save state this version cannot load ({e}); \
                         ask for one that starts from a seed, or use the version it was made with"
                    )
                })?;
                StartPoint::SaveState(blob.clone())
            }
        };
        Ok(Movie::new(
            nes.region(),
            self.rom_sha256,
            options,
            Some(BoardDescription::capture(&nes)),
            start,
            Vec::new(),
        ))
    }
}

/// Everything the game goes on from, as far as a peek shows it: RAM, the CPU's
/// registers, sprites, video memory and palette, and what the mapper has
/// switched in. A ghost's checkpoints are of RAM alone, which is enough to tell
/// that a run has gone another way; two players must start from the same.
fn start_hash(nes: &mut Nes) -> u64 {
    let oam = nes.oam();
    start_hash_with(nes, &oam)
}

fn start_hash_with(nes: &mut Nes, oam: &[u8; 256]) -> u64 {
    let mut h = Sha256::new();
    h.update(state_hash(nes).to_le_bytes());
    let cpu = nes.cpu();
    h.update([cpu.a, cpu.x, cpu.y, cpu.s, cpu.p.bits()]);
    h.update(cpu.pc.to_le_bytes());
    h.update(oam);
    for addr in (0..0x3000).chain(0x3F00..0x3F20) {
        h.update([nes.ppu_bus_peek(addr)]);
    }
    for addr in 0x8000..=0xFFFF {
        h.update([nes.peek(addr)]);
    }
    let d = h.finalize();
    u64::from_le_bytes([d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]])
}

/// Play a recorded lead-in on `nes` and confirm where it arrives.
fn play_lead_in(nes: &mut Nes, lead_in: &[u8], check: u64) -> Result<HardwareOptions, String> {
    let movie = Movie::deserialize_any_epoch(lead_in)
        .map_err(|e| format!("the challenge's lead-in is not usable: {e}"))?;
    if movie.start != StartPoint::PowerOn || movie.len() > MAX_LEAD_IN {
        return Err(
            "the challenge's lead-in must be a run from power-on of up to ten minutes".into(),
        );
    }
    super::replayable(&movie)?;
    // As `RaceHost::start` would say after replaying all of it.
    if movie.options.extra_scanlines != 0 {
        return Err("that run was made with extra scanlines, so it cannot be raced".to_string());
    }
    movie
        .seek_to_start_any_epoch(nes)
        .map_err(|e| e.to_string())?;
    let mut sink = Vec::new();
    for input in &movie.frames {
        input.apply_to(nes);
        nes.run_frame();
        super::discard_audio(nes, &mut sink);
    }
    if start_hash(nes) != check {
        return Err(
            "the challenge's start cannot be rebuilt exactly on this version of RustyNES; \
             use the version it was made with, or ask for one that starts from a seed"
                .to_string(),
        );
    }
    Ok(movie.options)
}

/// `movie`'s start as a movie with no frames, under this version's epoch: where
/// a run starts does not depend on which version recorded it.
#[must_use]
pub fn start_of(movie: &Movie) -> Movie {
    Movie::new(
        movie.region,
        movie.rom_sha256,
        movie.options.clone(),
        movie.board,
        movie.start.clone(),
        Vec::new(),
    )
}

/// A short name for a start: equal exactly when two runs start the same.
///
/// It covers the ROM, the options, the board and the start point, and not the
/// epoch, which is kept beside it, nor the movie format: times are filed under
/// this name, so it must stay the same in every later version. An option added
/// to a later format has to be left out here while it is at its default.
#[must_use]
pub fn start_key(movie: &Movie) -> String {
    let mut start = start_of(movie);
    start.epoch = 0;
    let mut bytes = start.serialize();
    // The format version, after the 8-byte magic.
    bytes[8..10].fill(0);
    hex::encode(&Sha256::digest(bytes)[..8])
}

/// Evaluates a goal once per finished frame, the same way in a live race and
/// in a check.
#[derive(Clone, Debug)]
pub(super) struct GoalClock(Trigger);

impl GoalClock {
    pub(super) fn new(goal: &str) -> Result<Self, String> {
        check_goal_reads(goal)?;
        Trigger::parse(goal).map(Self).map_err(|e| e.to_string())
    }

    /// Whether the goal holds at the end of the frame `nes` just ran.
    pub(super) fn reached(&mut self, nes: &mut Nes) -> bool {
        self.0
            .evaluate(true, &mut |a| ra_flat_to_cpu(a).map_or(0, |a| nes.peek(a)))
    }
}

/// Replay `movie` on `rom` and confirm it is a run of `challenge` that first
/// meets its goal on its last frame. Returns the run's length in frames.
///
/// This emulates the whole run, up to the challenge's frame limit, so it
/// belongs on a worker thread.
///
/// # Errors
///
/// The reason the run does not count.
pub fn verify_run(rom: &[u8], challenge: &Challenge, movie: &Movie) -> Result<u32, String> {
    let goal = challenge
        .goal
        .as_deref()
        .ok_or("the challenge has no goal to check")?;
    let start = challenge.start_movie(rom)?;
    if start_of(movie) != start {
        return Err("the run does not start from this challenge's start".to_string());
    }
    let frames = u32::try_from(movie.len()).unwrap_or(u32::MAX);
    if frames == 0 || frames > challenge.limit_frames {
        return Err("the run is empty or longer than the limit".to_string());
    }
    super::replayable(movie)?;
    let mut nes = crate::hdpack_off::console(Nes::from_rom(rom)).map_err(|e| e.to_string())?;
    movie.seek_to_start(&mut nes).map_err(|e| e.to_string())?;
    let mut clock = GoalClock::new(goal)?;
    let mut sink = Vec::new();
    for (i, input) in movie.frames.iter().enumerate() {
        input.apply_to(&mut nes);
        nes.run_frame();
        if nes.is_jammed() {
            // It came back early: this is not a whole frame to reach a goal in.
            return Err(format!("the game crashes on frame {} of the run", i + 1));
        }
        super::discard_audio(&mut nes, &mut sink);
        if clock.reached(&mut nes) {
            return if i + 1 == movie.len() {
                Ok(frames)
            } else {
                Err(format!("the goal was met earlier, on frame {}", i + 1))
            };
        }
    }
    Err("the run does not reach the goal".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seed_challenge() -> Challenge {
        let mut c = Challenge::from_seed([0xAB; 32], 0x1234, Some("0xH0015=1".into()), 600);
        c.id = Some("r-ABCD2345".into());
        c.closes_at = Some(1_800_000_000);
        c
    }

    /// The same RAM is not the same start: anything the game goes on from tells
    /// two starts apart.
    #[test]
    fn a_start_is_more_than_its_ram() {
        let rom = super::super::tests::rom();
        let mut nes = Nes::from_rom(&rom).expect("loads");
        for _ in 0..8 {
            nes.run_frame();
        }
        let (ram, start) = (state_hash(&nes), start_hash(&mut nes));
        assert_eq!(start_hash(&mut nes), start, "looking changes nothing");
        let mut oam = nes.oam();
        oam[17] ^= 1;
        assert_ne!(start_hash_with(&mut nes, &oam), start, "sprites");
        for addr in [0x2123, 0x3F05] {
            let was = nes.ppu_bus_peek(addr);
            nes.debug_poke_ppu(addr, was ^ 1);
            assert_ne!(start_hash(&mut nes), start, "{addr:#06x}");
            nes.debug_poke_ppu(addr, was);
            assert_eq!(start_hash(&mut nes), start);
        }
        let cpu = nes.cpu().clone();
        nes.debug_set_cpu_state(cpu.a ^ 1, cpu.x, cpu.y, cpu.s, cpu.p.bits(), cpu.pc);
        assert_ne!(start_hash(&mut nes), start, "registers");
        assert_eq!(state_hash(&nes), ram, "and the RAM is the same throughout");
    }

    #[test]
    fn a_challenge_round_trips_through_its_file() {
        let seed = seed_challenge();
        assert_eq!(Challenge::from_toml(&seed.to_toml()), Ok(seed.clone()));
        // Whatever time a service sends, the file can be written and read.
        let mut late = seed.clone();
        late.closes_at = Some(u64::MAX);
        let text = late.to_file().expect("written");
        assert_eq!(Challenge::from_toml(&text), Ok(late));
        let mut bad = seed.clone();
        bad.goal = Some("junk".to_string());
        assert!(bad.to_file().is_err(), "never a file the reader refuses");
        let state = Challenge {
            id: None,
            start: ChallengeStart::State(vec![0, 1, 0xFE, 0xFF]),
            goal: None,
            closes_at: None,
            ..seed
        };
        assert_eq!(Challenge::from_toml(&state.to_toml()), Ok(state.clone()));
        let inputs = Challenge {
            epoch: 1,
            start: ChallengeStart::Inputs {
                lead_in: vec![1, 2, 3],
                check: 0xFEED,
            },
            ..state
        };
        assert_eq!(Challenge::from_toml(&inputs.to_toml()), Ok(inputs));
    }

    #[test]
    fn a_bad_challenge_file_is_refused_with_its_reason() {
        let good = seed_challenge().to_toml();
        for (from, to, why) in [
            ("format = 1", "format = 9", "format 9"),
            ("r-ABCD2345", "../../etc", "id is malformed"),
            ("0000000000001234", "1234", "16 hex"),
            ("0xH0015=1", "junk", "does not parse"),
            ("limit_frames = 600", "limit_frames = 0", "limit_frames"),
            ("abab", "zzzz", "64 hex"),
            ("format = 1", "format = 1\nstate = \"00\"", "one start"),
            ("seed =", "inputs =", "one start"),
            ("format = 1", "format = 1\nextra = 1", "unknown field"),
        ] {
            assert!(good.contains(from), "{from:?} not in {good}");
            let e = Challenge::from_toml(&good.replacen(from, to, 1)).expect_err(to);
            assert!(e.contains(why), "{to:?}: {e}");
        }
    }

    #[test]
    fn ids_are_exactly_the_service_shape() {
        for ok in ["d-20261218", "r-ABCD2345"] {
            assert!(valid_id(ok), "{ok}");
        }
        for bad in [
            "",
            "d-",
            "x-20261218",
            "r-abcd2345",
            "r-ABCD23456",
            "r-AB/D2345",
        ] {
            assert!(!valid_id(bad), "{bad}");
        }
    }
}
