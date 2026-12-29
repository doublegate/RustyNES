// SPDX-License-Identifier: GPL-3.0-or-later
//! The **run record**: a run's time, and the checkpoints that say whether it
//! still plays back (`T-GHOST-RACE`, ADR 0053).
//!
//! # Why it exists
//!
//! The emulation epoch rises whenever a frame, a sample or a bus cycle changes
//! (ADR 0045), often for the sound alone. Movie playback refuses a recording
//! from another epoch, because it cannot tell whether the run would still come
//! out. If ghosts followed that rule every personal best would stop working at
//! every update. A ghost can do better: it runs on a console of its own, so
//! going wrong costs the player nothing, provided it is *noticed*.
//!
//! So a run kept for racing carries a hash of the state that decides it every
//! [`INTERVAL`] frames and at its end. The ghost compares them as it plays
//! (`super::ghost`, "Never a wrong ghost").
//!
//! # What is hashed
//!
//! Work RAM and cartridge RAM: what a game's own code can read back and act
//! on. Not sound and not the picture, which change between versions without
//! changing a run. The part of the stack page below the stack pointer is left
//! out: it holds leftovers no correct program reads, and an earlier epoch is
//! known to have changed exactly those.
//!
//! # A record is untrusted input
//!
//! It is a small TOML file beside the `.rnm` (whose format does not change),
//! with a version number of its own. It is bounded and validated, and it names
//! the movie it belongs to by hash, so a record copied beside another movie is
//! ignored rather than believed.

use rustynes_core::{EMULATION_EPOCH, Movie, Nes};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::challenge::valid_id;
use super::map::{check_goal, check_limit, later_format};

/// Frames between checkpoints: half a second, which is also how far ahead a
/// checked ghost runs.
pub const INTERVAL: usize = 30;

/// [`INTERVAL`]; in tests a shorter one, so that a run of a few frames has several
/// checkpoints.
#[cfg(not(test))]
pub(super) const fn interval() -> usize {
    INTERVAL
}

#[cfg(test)]
thread_local! {
    static TEST_INTERVAL: std::cell::Cell<usize> = const { std::cell::Cell::new(5) };
}

#[cfg(test)]
pub(super) fn interval() -> usize {
    TEST_INTERVAL.get()
}

/// Give this test, which has a thread of its own, the interval that is shipped.
#[cfg(test)]
pub(super) fn shipped_interval() {
    TEST_INTERVAL.set(INTERVAL);
}

/// Give a thread this test has started the test's interval.
#[cfg(test)]
pub(super) fn set_interval(frames: usize) {
    TEST_INTERVAL.set(frames);
}

/// The largest record read. An hour-long run needs about 200 KiB.
pub const MAX_RECORD_BYTES: u64 = 1024 * 1024;
/// The newest format read. A record that names a challenge with a machine's print is of
/// format 3 (v3.8.3), one that names another challenge of format 2 (v3.8.2), and any other
/// is written as format 1, which every version reads.
const RECORD_FORMAT: u32 = 3;

/// The challenge a run was made in, as far as its recording does not say: that has the
/// start itself, and the record the goal.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunOf {
    /// `Challenge::id`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// `Challenge::epoch`.
    pub epoch: u32,
    /// `Challenge::limit_frames`.
    pub limit_frames: u32,
    /// `Challenge::closes_at`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub closes_at: Option<u64>,
    /// `Challenge::print`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub print: Option<String>,
}

/// A run's time and checkpoints.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunRecord {
    /// The run's length in frames: its time, when it has a goal.
    pub frames: u32,
    /// The goal it reached, if it had one.
    pub goal: Option<String>,
    /// The emulation epoch it was made under.
    pub epoch: u32,
    /// The `RustyNES` version it was made with.
    pub version: String,
    /// SHA-256 of the `.rnm` it describes. `None` for a run that has just ended and is in
    /// no file yet: it is with its recording, and hashing that, which can be an hour
    /// long, is not for the frame the race ends in ([`Self::of_file`]).
    movie_sha256: Option<[u8; 32]>,
    /// The state hash after frames `INTERVAL`, `2 * INTERVAL`, ... and after
    /// the last frame.
    checkpoints: Vec<u64>,
    /// The challenge it was a run of. Not in a record from before v3.8.2; and those
    /// versions take no record that has it, so only the run of a challenge does.
    pub challenge: Option<RunOf>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawRecord {
    format: u32,
    frames: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    goal: Option<String>,
    epoch: u32,
    version: String,
    movie_sha256: String,
    interval: usize,
    checkpoints: Vec<String>,
    /// Last, as TOML wants a table.
    #[serde(skip_serializing_if = "Option::is_none")]
    challenge: Option<RunOf>,
}

/// The state that decides a run, hashed; see the module docs.
///
/// Bytes below the stack pointer are left out, because a push there by an
/// interrupt changes nothing. A game may keep variables there all the same, a
/// map's camera among them. If such a byte decides anything, what it decides is
/// in the bytes that are hashed; if it does not, the worst is a ghost drawn at
/// the wrong place.
pub(super) fn state_hash(nes: &Nes) -> u64 {
    let wram = nes.wram();
    let live_stack = 0x101 + usize::from(nes.cpu().s);
    let mut h = Sha256::new();
    h.update(&wram[..0x100]);
    h.update(&wram[live_stack.min(0x200)..]);
    h.update(nes.sram());
    let d = h.finalize();
    u64::from_le_bytes([d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]])
}

/// Collects a run's checkpoints as it is played.
#[derive(Clone, Debug, Default)]
pub(super) struct Checkpoints(Vec<u64>);

impl Checkpoints {
    /// Call after frame `frames` (counting from 1).
    pub(super) fn frame(&mut self, nes: &Nes, frames: u32) {
        if (frames as usize).is_multiple_of(interval()) {
            self.0.push(state_hash(nes));
        }
    }

    /// The finished run's record. `nes` is as the last frame left it.
    pub(super) fn finish(mut self, nes: &Nes, movie: &Movie, goal: Option<String>) -> RunRecord {
        if !movie.len().is_multiple_of(interval()) {
            self.0.push(state_hash(nes));
        }
        RunRecord {
            frames: u32::try_from(movie.len()).unwrap_or(u32::MAX),
            goal,
            epoch: EMULATION_EPOCH,
            version: env!("CARGO_PKG_VERSION").to_string(),
            movie_sha256: None,
            checkpoints: self.0,
            challenge: None,
        }
    }
}

impl RunRecord {
    /// This record as that of the `.rnm` file `bytes`, which its run is written to.
    pub(super) fn of_file(&self, bytes: &[u8]) -> Self {
        Self {
            movie_sha256: Some(Sha256::digest(bytes).into()),
            ..self.clone()
        }
    }

    /// Whether this record describes the `.rnm` file `bytes`.
    #[must_use]
    pub fn describes(&self, bytes: &[u8]) -> bool {
        self.movie_sha256 == Some(Sha256::digest(bytes).into())
    }

    /// The expected hash after frame `frames`, if there is a checkpoint there.
    pub(super) fn at(&self, frames: usize) -> Option<u64> {
        if frames == 0 || frames > self.frames as usize {
            None
        } else if frames.is_multiple_of(interval()) {
            self.checkpoints.get(frames / interval() - 1).copied()
        } else if frames == self.frames as usize {
            self.checkpoints.last().copied()
        } else {
            None
        }
    }

    /// Parse and validate a record.
    ///
    /// # Errors
    ///
    /// The reason it was refused.
    pub fn from_toml(text: &str) -> Result<Self, String> {
        if text.len() as u64 > MAX_RECORD_BYTES {
            return Err("the run record is too large".to_string());
        }
        let later = |format: i64| {
            format!(
                "run record format {format} is not supported (this version reads 1 to \
                 {RECORD_FORMAT})"
            )
        };
        let raw: RawRecord = toml::from_str(text).map_err(|e| {
            later_format(text, RECORD_FORMAT).map_or_else(|| e.message().to_string(), later)
        })?;
        if !(1..=RECORD_FORMAT).contains(&raw.format) {
            return Err(later(raw.format.into()));
        }
        if raw.format == 1 && raw.challenge.is_some() {
            return Err("[challenge] needs format = 2".to_string());
        }
        if raw.format < 3 && raw.challenge.as_ref().is_some_and(|c| c.print.is_some()) {
            return Err("print needs format = 3".to_string());
        }
        if raw.challenge.as_ref().is_some_and(|c| {
            c.print
                .as_ref()
                .is_some_and(|p| c.id.is_none() || !super::challenge::valid_print(p))
        }) {
            return Err("the challenge's print does not belong to it".to_string());
        }
        if raw.interval != interval() {
            return Err("this run record was written by another version".to_string());
        }
        if raw.version.len() > 32 || !raw.version.bytes().all(|b| b.is_ascii_graphic()) {
            return Err("the version is malformed".to_string());
        }
        if let Some(goal) = &raw.goal {
            check_goal(goal)?;
        }
        if let Some(of) = &raw.challenge {
            check_limit(of.limit_frames)?;
            if of.id.as_deref().is_some_and(|id| !valid_id(id)) {
                return Err("the challenge id is malformed".to_string());
            }
        }
        let want = (raw.frames as usize).div_ceil(interval());
        if raw.frames == 0 || raw.checkpoints.len() != want {
            return Err("the checkpoints do not cover the run".to_string());
        }
        let mut movie_sha256 = [0; 32];
        hex::decode_to_slice(&raw.movie_sha256, &mut movie_sha256)
            .map_err(|_| "movie_sha256 must be 64 hex digits".to_string())?;
        Ok(Self {
            frames: raw.frames,
            goal: raw.goal,
            epoch: raw.epoch,
            version: raw.version,
            movie_sha256: Some(movie_sha256),
            checkpoints: raw
                .checkpoints
                .iter()
                .map(|c| super::challenge::parse_hex64(c))
                .collect::<Result<_, _>>()?,
            challenge: raw.challenge,
        })
    }

    /// Whether this is the record of `movie`, whose file is `bytes`.
    pub(super) fn is_of(&self, movie: &Movie, bytes: &[u8]) -> bool {
        self.describes(bytes) && self.frames as usize == movie.len() && self.epoch == movie.epoch
    }

    /// The text to write beside `movie`, read back first: nothing
    /// [`Self::from_toml`] or the size limit would refuse is ever written.
    ///
    /// # Errors
    ///
    /// Why it would not read back.
    pub(super) fn to_file(&self, movie: &Movie, bytes: &[u8]) -> Result<String, String> {
        let whole = self.of_file(bytes);
        let text = whole.to_toml();
        if text.len() as u64 > MAX_RECORD_BYTES {
            return Err("the run is too long for its checkpoints".to_string());
        }
        let back = Self::from_toml(&text)?;
        if back == whole && back.is_of(movie, bytes) {
            Ok(text)
        } else {
            Err("its checkpoints are of another run".to_string())
        }
    }

    /// The record as text, for [`Self::to_file`], which has given it the hash of its
    /// recording ([`Self::of_file`]).
    ///
    /// # Panics
    ///
    /// Without that hash: a record of nothing is not to be written.
    fn to_toml(&self) -> String {
        let movie_sha256 = self.movie_sha256.expect("the record of a file");
        toml::to_string(&RawRecord {
            format: self
                .challenge
                .as_ref()
                .map_or(1, |c| if c.print.is_some() { 3 } else { 2 }),
            frames: self.frames,
            goal: self.goal.clone(),
            epoch: self.epoch,
            version: self.version.clone(),
            movie_sha256: hex::encode(movie_sha256),
            interval: interval(),
            checkpoints: self
                .checkpoints
                .iter()
                .map(|c| format!("{c:016x}"))
                .collect(),
            challenge: self.challenge.clone(),
        })
        .expect("plain values serialize")
    }

    /// Pretend another version made this run, for the tests.
    /// A record of `movie` with made-up hashes.
    #[cfg(test)]
    pub(super) fn made_up(movie: &Movie) -> Self {
        let frames = u32::try_from(movie.len()).expect("short");
        Self {
            frames,
            goal: None,
            epoch: movie.epoch,
            version: "3.7.5".to_string(),
            movie_sha256: Some(Sha256::digest(movie.serialize()).into()),
            checkpoints: vec![7; movie.len().div_ceil(interval())],
            challenge: None,
        }
    }

    /// The record of `movie`, made by replaying it.
    #[cfg(test)]
    pub(super) fn replayed(rom: &[u8], movie: &Movie) -> Self {
        let mut nes = crate::hdpack_off::console(Nes::from_rom(rom)).expect("loads");
        movie.seek_to_start(&mut nes).expect("seeks");
        let mut checkpoints = Vec::new();
        for (n, input) in (1..).zip(&movie.frames) {
            input.apply_to(&mut nes);
            nes.run_frame();
            if n % interval() == 0 || n == movie.len() {
                checkpoints.push(state_hash(&nes));
            }
        }
        Self {
            checkpoints,
            ..Self::made_up(movie)
        }
    }

    #[cfg(test)]
    pub(super) fn of_epoch(mut self, epoch: u32, movie: &Movie) -> Self {
        self.epoch = epoch;
        self.version = "3.7.5".to_string();
        self.movie_sha256 = Some(Sha256::digest(movie.serialize()).into());
        self
    }

    /// Spoil checkpoint `n`, for the tests.
    #[cfg(test)]
    pub(super) fn spoil(mut self, n: usize) -> Self {
        self.checkpoints[n] ^= 1;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(frames: u32) -> RunRecord {
        RunRecord {
            frames,
            goal: Some("0xH0015=1".into()),
            epoch: 12,
            version: "3.7.5".into(),
            movie_sha256: Some([7; 32]),
            checkpoints: (0..u64::from(frames.div_ceil(30))).collect(),
            challenge: None,
        }
    }

    #[test]
    fn checkpoints_sit_on_the_interval_and_at_the_finish() {
        shipped_interval();
        let r = record(75);
        let at: Vec<_> = (0..=80).filter_map(|f| r.at(f).map(|h| (f, h))).collect();
        assert_eq!(at, [(30, 0), (60, 1), (75, 2)]);
        assert_eq!(r.at(90), None, "past the end there is nothing to compare");
        let r = record(60);
        let at: Vec<_> = (0..=80).filter_map(|f| r.at(f).map(|h| (f, h))).collect();
        assert_eq!(at, [(30, 0), (60, 1)], "an exact multiple has no extra one");
    }

    #[test]
    fn a_record_round_trips_and_a_bad_one_is_refused() {
        shipped_interval();
        let r = record(75);
        let text = r.to_toml();
        assert_eq!(RunRecord::from_toml(&text), Ok(r.clone()));
        assert!(!text.contains("challenge"), "as every version wrote it");
        let mut of = r.clone();
        of.challenge = Some(RunOf {
            id: Some("r-ABCD2345".into()),
            epoch: 12,
            limit_frames: 900,
            closes_at: Some(u64::MAX >> 1),
            print: None,
        });
        assert!(text.contains("format = 1\n"), "as every version reads it");
        let with = of.to_toml();
        assert!(with.contains("format = 2\n"));
        // v3.8.3: with the machine of an online race, and of no other.
        let mut printed = of.clone();
        let run_of = printed.challenge.as_mut().expect("set");
        run_of.print = Some("0f".repeat(16));
        let good = printed.to_toml();
        assert!(good.contains("format = 3\n"));
        assert_eq!(RunRecord::from_toml(&good).as_ref(), Ok(&printed));
        for (from, to) in [
            ("print = \"0f", "print = \"0F"),
            ("id = \"r-ABCD2345\"\n", ""),
        ] {
            assert!(good.contains(from), "{from}");
            let e = RunRecord::from_toml(&good.replacen(from, to, 1)).expect_err(to);
            assert!(e.contains("does not belong"), "{e}");
        }
        let old = with.replacen("format = 2", "format = 1", 1);
        let e = RunRecord::from_toml(&old).expect_err("a key format 1 has not");
        assert!(e.contains("needs format = 2"), "{e}");
        let plain = text.replacen("format = 1", "format = 2", 1);
        assert_eq!(RunRecord::from_toml(&plain), Ok(r), "it may do without");
        assert_eq!(RunRecord::from_toml(&with), Ok(of));
        for (from, to) in [
            ("r-ABCD2345", "../x"),
            ("limit_frames = 900", "limit_frames = 0"),
        ] {
            assert!(
                RunRecord::from_toml(&with.replacen(from, to, 1)).is_err(),
                "{to}"
            );
        }
        for (from, to, why) in [
            ("format = 1", "format = 4", "format 4 is not supported"),
            (
                "format = 1",
                "format = 4\nnew = 1",
                "format 4 is not supported",
            ),
            ("format = 1", "format = 0", "format 0"),
            ("interval = 30", "interval = 1", "another version"),
            ("frames = 75", "frames = 0", "do not cover"),
            ("frames = 75", "frames = 4000000000", "do not cover"),
            ("\"3.7.5\"", "\"3.7.5 \\u202e\"", "version is malformed"),
            ("0xH0015=1", "junk", "does not parse"),
            ("0707", "zz07", "64 hex"),
            ("\"0000000000000001\"", "\"1\"", "16 hex"),
            ("epoch = 12", "epoch = 12\nextra = 1", "unknown field"),
        ] {
            assert!(text.contains(from), "{from:?} not in {text}");
            let e = RunRecord::from_toml(&text.replacen(from, to, 1)).expect_err(to);
            assert!(e.contains(why), "{to:?}: {e}");
        }
    }
}
