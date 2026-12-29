// SPDX-License-Identifier: GPL-3.0-or-later
//! What ghost racing keeps in the data directory (`T-GHOST-RACE`).
//!
//! ```text
//! <data>/races/.lock                    empty: one copy of the program at a time
//! <data>/races/<rom sha-256>/
//!     pb-<start>-<goal>-e<epoch>-<frames>.rnm   the best runs of a start and goal
//!     run-<start>-e<epoch>-<sequence>.rnm       runs kept with no goal to time
//!     <either>.race.toml                        its run record (`super::record`)
//!     challenge-<id>-<goal>[-<print>].toml  challenges from the online service
//! <data>/ghost-maps/<rom sha-256>.toml  the game's ghost map: the player's own, or
//!                                       the answer "Find my character" kept
//! ```
//!
//! `<start>` is [`super::challenge::start_key`]: two runs share it exactly when
//! they begin from the same ROM, options and start point, so a best time is only
//! ever compared with one it is comparable to.
//!
//! # What is never touched
//!
//! A text file written here begins with a line that names it and holds a digest
//! of the rest (`mark`). Only a file that still has its own line is this store's:
//! one the player wrote, copied here or changed does not, whatever it is called.
//!
//! Only the store's own files are written over or deleted: a challenge whose terms
//! changed, a found ghost map the player adds to or takes back, and what is past a
//! cap. That is a run slower than [`KEEP_RUNS`] others
//! of the same start, goal and emulation epoch (with no goal, older than them), and
//! the oldest downloaded challenges. A recording goes by the record beside it, and
//! one without its record stays. A run is never deleted because it is from an older
//! version. Any other file, in this folder or elsewhere, is the player's own.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rustynes_core::Movie;
use sha2::{Digest, Sha256};

use super::challenge::{Challenge, MAX_CHALLENGE_BYTES, start_key, valid_id};
use super::map::{GhostMap, MAX_MAP_BYTES};
use super::record::{MAX_RECORD_BYTES, RunRecord};
use super::{GhostRun, RaceEnd, RaceResult};

/// Runs kept for one start, goal and emulation epoch: the best this many, or for
/// runs without a goal the most recent.
pub const KEEP_RUNS: usize = 5;
/// Different starts and goals kept for one ROM and emulation epoch. Past it a new one is refused
/// rather than an old one deleted.
pub const KEEP_STARTS: usize = 64;
/// Downloaded challenges kept for one ROM.
pub const KEEP_CHALLENGES: usize = 30;

/// The store under one data directory.
#[derive(Clone, Debug)]
pub struct RaceStore {
    root: PathBuf,
}

/// What keeping a run did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kept {
    /// It is the best run of its start and goal, by any version.
    Best,
    /// It was kept, but is not the best.
    Kept,
    /// It was not kept: [`KEEP_RUNS`] runs at least as fast already are.
    Slower,
}

/// The greatest number a [`RunName`] holds: ten digits.
const LAST_NUMBER: u64 = 9_999_999_999;

/// A run file's name, taken apart.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RunName {
    /// `pb-<start>-<goal>` or `run-<start>`.
    group: String,
    /// The emulation epoch the run was made under.
    epoch: u32,
    /// Frames, or the sequence number.
    number: u64,
}

impl RunName {
    /// Only a name this module writes parses; anything else is not ours.
    fn parse(name: &str) -> Option<Self> {
        let digits = |s: &str, n| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
        let (rest, number) = name.strip_suffix(".rnm")?.rsplit_once('-')?;
        let (group, epoch) = rest.rsplit_once("-e")?;
        let ours = group
            .strip_prefix("pb-")
            .and_then(|r| r.split_once('-'))
            .is_some_and(|(s, g)| is_hex(s, 16) && is_hex(g, 8))
            || group.strip_prefix("run-").is_some_and(|s| is_hex(s, 16));
        (ours && digits(number, 10) && digits(epoch, 5)).then(|| Self {
            group: group.to_string(),
            epoch: epoch.parse().unwrap_or_default(),
            number: number.parse().unwrap_or_default(),
        })
    }

    fn file(&self) -> String {
        format!("{}-e{:05}-{:010}.rnm", self.group, self.epoch, self.number)
    }

    /// This name, or the first after it that nothing of the player's is at: a
    /// sequence number says nothing, so it may be passed over.
    ///
    /// # Errors
    ///
    /// None is left that [`Self::parse`] would read back.
    fn next_free(mut self, dir: &Path) -> Result<Self, String> {
        let is_there = |p: &Path| std::fs::symlink_metadata(p).ok();
        loop {
            if self.number > LAST_NUMBER {
                return Err(format!("no name is left for a run in {}", dir.display()));
            }
            let path = dir.join(self.file());
            let beside = record_path(&path);
            // What is there, and not merely unreadable, which the next name would
            // be too.
            let taken = is_there(&path).is_some_and(|m| !m.is_file() || m.len() > 0)
                || is_there(&beside).is_some() && clear_way(&beside, MAX_RECORD_BYTES).is_err();
            if !taken {
                return Ok(self);
            }
            self.number += 1;
        }
    }

    fn is_timed(&self) -> bool {
        self.group.starts_with("pb-")
    }
}

/// A kept run, as listed: readable even when its recording no longer is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeptRun {
    /// Its file name, which also identifies it.
    pub file: String,
    /// Its time in frames (its length, for a run with no goal).
    pub frames: Option<u32>,
    /// The goal it reached.
    pub goal: Option<String>,
    /// The version that made it, from its record.
    pub version: Option<String>,
    /// The emulation epoch it was made under.
    pub epoch: u32,
    name: RunName,
    pub(super) path: PathBuf,
}

impl KeptRun {
    /// Whether it was run from the start and for the goal `group` names
    /// ([`group_of`], which reads the whole start: work it out once, not per run).
    #[must_use]
    pub fn is_in(&self, group: &str) -> bool {
        self.name.group == group
    }

    /// Read the recording and its checkpoints.
    ///
    /// # Errors
    ///
    /// The recording cannot be read by this version, with the reason. Its time
    /// stays on record.
    pub fn load(&self) -> Result<GhostRun, String> {
        load_run(&self.path)
    }

    /// [`Self::load`], for a race: also refused if the recording is not all it takes to
    /// play the run again ([`super::replayable`]).
    ///
    /// # Errors
    ///
    /// The reason it cannot be raced. Its time stays on record.
    pub fn load_to_race(&self) -> Result<GhostRun, String> {
        let run = self.load()?;
        super::replayable(&run.movie).map(|()| run)
    }
}

/// `n` lower-case hex digits, as this module writes them.
fn is_hex(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn goal_key(goal: &str) -> String {
    hex::encode(&Sha256::digest(goal.as_bytes())[..4])
}

/// The name of what runs may be compared within: the same start (everything in it,
/// a save state included) and the same goal. It is the first part of a kept
/// run's file name.
#[must_use]
pub fn group_of(start: &Movie, goal: Option<&str>) -> String {
    let start = start_key(start);
    goal.map_or_else(
        || format!("run-{start}"),
        |g| format!("pb-{start}-{}", goal_key(g)),
    )
}

impl RaceStore {
    /// The store under `data_dir`. Nothing is created until something is kept.
    #[must_use]
    pub const fn new(data_dir: PathBuf) -> Self {
        Self { root: data_dir }
    }

    fn rom_dir(&self, rom_sha256: &[u8; 32]) -> PathBuf {
        self.root.join("races").join(hex::encode(rom_sha256))
    }

    /// The runs and challenges to this copy of the program alone ([`have_alone`]).
    fn alone(&self) -> Result<Option<std::fs::File>, String> {
        have_alone(&self.root.join("races"))
    }

    /// Our run files for one ROM.
    fn names(dir: &Path) -> Result<Vec<RunName>, String> {
        let names = names(dir)?;
        Ok(names.iter().filter_map(|n| RunName::parse(n)).collect())
    }

    /// Keep a result: by time if it reached a goal, else as the newest run of
    /// its start. A run that ran out of time, or was ended before its goal, is
    /// refused, since it has no time to compare.
    ///
    /// Runs are ranked, and the surplus dropped, only among those of the same
    /// emulation epoch. A best from an older version is never dropped for a
    /// newer one.
    ///
    /// # Errors
    ///
    /// The run cannot be kept, the runs kept before cannot be listed, a file of the
    /// player's is in the way, or the write failed. Nothing kept before is changed.
    pub fn keep(&self, result: &RaceResult) -> Result<Kept, String> {
        let goal = result.setup.goal.as_deref();
        if goal.is_some() && result.end != RaceEnd::Finished {
            return Err("only a run that reaches its goal has a time to keep".to_string());
        }
        // First, for a run that has to wait asks again at every turn, and what follows
        // grows with its length.
        let _alone = self.alone()?;
        // Before anything is written or dropped: what would not read back must
        // not take a place.
        let bytes = result.movie.serialize();
        let record = run_text(result, &bytes)?;
        let dir = self.rom_dir(&result.movie.rom_sha256);
        let group = group_of(&result.movie, goal);
        let epoch = result.movie.epoch;
        let all = Self::names(&dir)?;
        let frames = result.movie.len() as u64;
        let best_ever = !all
            .iter()
            .any(|r| r.group == group && r.epoch != epoch && r.number <= frames);
        let same_epoch: Vec<&RunName> = all.iter().filter(|r| r.epoch == epoch).collect();
        let mut ours: Vec<RunName> = same_epoch
            .iter()
            .filter(|r| r.group == group)
            .map(|r| (*r).clone())
            .collect();
        ours.sort_by_key(|r| r.number);
        if ours.is_empty() {
            let mut groups: Vec<&str> = same_epoch.iter().map(|r| r.group.as_str()).collect();
            groups.sort_unstable();
            groups.dedup();
            if groups.len() >= KEEP_STARTS {
                return Err(format!(
                    "{KEEP_STARTS} different starts are kept for this game already; \
                     remove some from {}",
                    dir.display()
                ));
            }
        }
        // This very run, if it is kept already, and whether its record is missing
        // (a write that failed).
        let is_this = |r: &&RunName| {
            let path = dir.join(r.file());
            crate::bounded_read::read(&path).is_ok_and(|b| b == bytes)
        };
        let same = ours
            .iter()
            .filter(|r| goal.is_none() || r.number == frames)
            .find(is_this);
        if let Some(same) = same {
            let path = dir.join(same.file());
            if load_run(&path).is_ok_and(|r| r.record.is_none()) {
                // Without the mark: the recording may be a copy of the player's.
                let beside = record_path(&path);
                clear_way(&beside, MAX_RECORD_BYTES)?;
                write_new(&beside, &record)?;
            } else if goal.is_some() {
                return Ok(Kept::Slower);
            }
            return Ok(Kept::Kept);
        }
        let (number, kept) = if goal.is_some() {
            if ours.iter().any(|r| r.number == frames) {
                // A tie: the earlier run stands.
                return Ok(Kept::Slower);
            }
            match ours.iter().filter(|r| r.number < frames).count() {
                0 if best_ever => (frames, Kept::Best),
                n if n < KEEP_RUNS => (frames, Kept::Kept),
                _ => return Ok(Kept::Slower),
            }
        } else {
            (ours.last().map_or(1, |r| r.number + 1), Kept::Best)
        };
        let name = RunName {
            group,
            epoch,
            number,
        };
        let name = if goal.is_none() {
            name.next_free(&dir)?
        } else {
            name
        };
        write_run(&dir.join(name.file()), &bytes, &record)?;
        // Written before anything is dropped, so a failed write never costs an
        // older run.
        ours.push(name);
        ours.sort_by_key(|r| r.number);
        if goal.is_none() {
            ours.reverse();
        }
        for old in ours.iter().skip(KEEP_RUNS) {
            drop_run(&dir.join(old.file()), |p| std::fs::remove_file(p));
        }
        drop_lone_records(&dir);
        Ok(kept)
    }

    /// Every run kept for a ROM, whatever version made it: best first, and
    /// runs with no goal after those with one, newest first.
    #[must_use]
    pub fn runs(&self, rom_sha256: &[u8; 32]) -> Vec<KeptRun> {
        let dir = self.rom_dir(rom_sha256);
        let mut found: Vec<KeptRun> = shown(Self::names(&dir))
            .into_iter()
            .map(|name| {
                let path = dir.join(name.file());
                let record = text(&record_path(&path), MAX_RECORD_BYTES)
                    .and_then(|t| RunRecord::from_toml(&t))
                    .ok();
                let timed = name.is_timed().then(|| u32::try_from(name.number).ok());
                KeptRun {
                    file: name.file(),
                    frames: timed
                        .flatten()
                        .or_else(|| record.as_ref().map(|r| r.frames)),
                    goal: record.as_ref().and_then(|r| r.goal.clone()),
                    version: record.map(|r| r.version),
                    epoch: name.epoch,
                    name,
                    path,
                }
            })
            .collect();
        found.sort_by_key(|r| {
            let n = r.name.number;
            let newest = u64::from(u32::MAX - r.epoch);
            if r.name.is_timed() {
                (false, n, newest)
            } else {
                // The number counts within one epoch, and a later version's run
                // is the newer one.
                (true, newest, u64::MAX - n)
            }
        });
        found
    }

    /// The runs kept for `start` and `goal`, best first (with no goal, newest
    /// first), whatever version made them.
    #[must_use]
    pub fn runs_of(&self, start: &Movie, goal: Option<&str>) -> Vec<KeptRun> {
        let group = group_of(start, goal);
        let mut runs = self.runs(&start.rom_sha256);
        runs.retain(|r| r.name.group == group);
        runs
    }

    /// Keep a challenge from the service so it can be run offline, in place of
    /// one kept before for the same id and goal.
    ///
    /// # Errors
    ///
    /// The challenge has no service id, those kept before cannot be listed, or the
    /// write failed.
    pub fn keep_challenge(&self, challenge: &Challenge) -> Result<(), String> {
        let id = challenge
            .id
            .as_deref()
            .filter(|id| valid_id(id))
            .ok_or("only a challenge from the service is kept automatically")?;
        let dir = self.rom_dir(&challenge.rom_sha256);
        let goal = goal_key(challenge.goal.as_deref().unwrap_or_default());
        // v3.8.3: and the machine it is for. The folder is the ROM's, and its hash is the
        // same for copies with different headers, for each of which the day has a challenge.
        let print = challenge
            .print
            .as_deref()
            .and_then(|p| p.get(..8))
            .map_or_else(String::new, |p| format!("-{p}"));
        let path = dir.join(format!("challenge-{id}-{goal}{print}.toml"));
        // The day's id and the goal name the file; the limit can change under them.
        let file = challenge.to_file()?;
        let _alone = self.alone()?;
        let before = challenge_files(&dir)?;
        let marked = marked(&path, &file, MAX_CHALLENGE_BYTES)?;
        // Whoever wrote it, the same challenge needs no writing.
        let there = text(&path, MAX_CHALLENGE_BYTES).is_ok_and(|t| t == marked || t == file);
        if !there {
            clear_way(&path, MAX_CHALLENGE_BYTES)?;
            write_new(&path, &marked)?;
        }
        let mut kept: Vec<(std::time::SystemTime, PathBuf)> = before
            .into_iter()
            .filter(|p| *p != path && is_ours(p, MAX_CHALLENGE_BYTES).unwrap_or(false))
            .map(|p| {
                let at = std::fs::metadata(&p).and_then(|m| m.modified());
                (at.unwrap_or(std::time::UNIX_EPOCH), p)
            })
            .collect();
        kept.sort();
        // v3.8.3: a day's challenge says itself how old it is. Where those stand in the row,
        // the oldest day goes first: file times are the same for all in a copied folder,
        // and wrong after a clock that was.
        let daily = |p: &Path| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("challenge-d-"))
        };
        let mut days: Vec<PathBuf> = kept.iter().map(|(_, p)| p.clone()).collect();
        days.retain(|p| daily(p));
        days.sort();
        let mut days = days.into_iter();
        for (_, p) in kept.iter_mut().filter(|(_, p)| daily(p)) {
            *p = days.next().expect("as many as there are");
        }
        let excess = (kept.len() + 1).saturating_sub(KEEP_CHALLENGES);
        for (_, old) in kept.iter().take(excess) {
            let _ = std::fs::remove_file(old);
        }
        Ok(())
    }

    /// The challenges kept for a ROM that this version can run, newest id
    /// first. Several can have one id (another goal, a copy of the game with another
    /// header): those are in one order on every machine, the general one first.
    #[must_use]
    pub fn challenges(&self, rom_sha256: &[u8; 32]) -> Vec<Arc<Challenge>> {
        let mut found: Vec<Arc<Challenge>> = shown(challenge_files(&self.rom_dir(rom_sha256)))
            .iter()
            .filter_map(|p| load_challenge(p).ok())
            .filter(|c| c.rom_sha256 == *rom_sha256)
            .map(Arc::new)
            .collect();
        found.sort_by(|a, b| {
            let rest = |c: &Challenge| (c.print.clone(), c.goal.clone());
            b.id.cmp(&a.id).then_with(|| rest(a).cmp(&rest(b)))
        });
        found
    }

    /// The ghost map installed for a ROM, if there is one.
    ///
    /// # Errors
    ///
    /// The file exists but was refused, or the system would not say whether it does.
    pub fn map(&self, rom_sha256: &[u8; 32]) -> Result<Option<GhostMap>, String> {
        let path = self.map_path(rom_sha256);
        // A folder that may not be looked into is not a game without a map.
        if !path.try_exists().map_err(|e| e.to_string())? {
            return Ok(None);
        }
        let map = load_map(&path, rom_sha256)?;
        Ok(Some(
            if is_ours(&path, MAX_MAP_BYTES).map_err(|e| e.to_string())? {
                map.into_found()
            } else {
                map
            },
        ))
    }

    /// Keep `map`, made from the player's answer, as the game's ghost map, in place of
    /// `before`, the answer the caller knows to be saved.
    ///
    /// The old file is replaced in one step, and only when the new one has been checked, so
    /// after an error it is there byte for byte. No other copy of the program is at the
    /// store meanwhile (`have_alone`); another program could be.
    ///
    /// Returns a warning when the map is saved but the system would not confirm that it
    /// is on the disk yet.
    ///
    /// # Errors
    ///
    /// The game has a map of the player's own (one they put there, or this one after
    /// they changed it), which stays as it is; what is saved is not `before`, because
    /// another window has answered since; `map` is not one `RustyNES` made, or would not
    /// load again; or the write failed.
    pub fn keep_found_map(
        &self,
        map: &GhostMap,
        before: Option<&GhostMap>,
    ) -> Result<Option<String>, String> {
        let (Some(rom), Some(text)) = (&map.rom_sha256, map.to_toml()) else {
            return Err("only a map RustyNES made is saved".to_string());
        };
        let path = self.map_path(rom);
        clear_way(&path, MAX_MAP_BYTES)?;
        let marked = marked(&path, &text, MAX_MAP_BYTES)?;
        // It is asked for once, so what is written has to be read back, whatever limit a
        // map comes to have.
        let back = GhostMap::parse_for(&marked, rom)
            .map_err(|e| format!("the map would not load again: {e}"))?;
        if back.into_found() != *map {
            return Err("the map would load as another one".to_string());
        }
        // From the look at what is there to the writing: no other copy between them.
        let _alone = self.alone()?;
        clear_way(&path, MAX_MAP_BYTES)?;
        if self.map(rom)?.as_ref() != before {
            return Err(
                "the answer saved for this game has changed since; load the game again".to_string(),
            );
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        }
        write_sure(&path, &marked)
    }

    /// Remove the ghost map [`Self::keep_found_map`] kept for a game. One of the
    /// player's own stays, and so does none.
    ///
    /// `known` is the answer the caller knows to be saved. Another one, which another
    /// window has saved since, stays too (v3.8.3): then this returns false.
    ///
    /// # Errors
    ///
    /// It is still there, or it cannot be read, so that nothing says whose it is.
    pub fn drop_found_map(
        &self,
        rom_sha256: &[u8; 32],
        known: Option<&GhostMap>,
    ) -> Result<bool, String> {
        crate::after_ui::not_in_a_pass("a ghost map was removed");
        let path = self.map_path(rom_sha256);
        if std::fs::symlink_metadata(&path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            return Ok(true);
        }
        let _alone = self.alone()?;
        let say = |what, e: std::io::Error| format!("cannot {what} {}: {e}", path.display());
        match is_ours(&path, MAX_MAP_BYTES) {
            // One that does not load is nobody's newer answer.
            Ok(true)
                if load_map(&path, rom_sha256)
                    .is_ok_and(|now| known != Some(&now.into_found())) =>
            {
                Ok(false)
            }
            Ok(true) => std::fs::remove_file(&path)
                .map(|()| true)
                .map_err(|e| say("remove", e)),
            Ok(false) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(true),
            Err(e) => Err(say("read", e)),
        }
    }

    /// Install `text`, a map the player has loaded, as the game's own: read from now on
    /// whenever the game is. It is the player's file, and nothing of ours writes over it.
    /// Also if it was once an answer in the data folder of another computer, where it had
    /// the same name and so has a mark that would hold here (`mark`).
    ///
    /// Returns a warning when it is installed but the system would not confirm that it is on
    /// the disk yet.
    ///
    /// # Errors
    ///
    /// It is no map for this game, the game has one already, or the write failed.
    pub fn install_map(&self, text: &str, rom_sha256: &[u8; 32]) -> Result<Option<String>, String> {
        GhostMap::parse_for(text, rom_sha256)?;
        let path = self.map_path(rom_sha256);
        let _alone = self.alone()?;
        if std::fs::symlink_metadata(&path).is_ok() {
            return Err(format!("{} is there already", path.display()));
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        }
        let own = text
            .split_once('\n')
            .filter(|(first, body)| *first == mark(&path, body))
            .map_or(text, |(_, body)| body);
        write_sure(&path, own)
    }

    /// Take the player's own map of a game out of use, and return where it is now: beside
    /// its place under another name, for it may be the only copy there is. Nothing is
    /// done about an answer of [`Self::keep_found_map`], nor where there is none.
    ///
    /// `chosen` is the map the player wants gone: one that another window has put in its
    /// place since is not.
    ///
    /// # Errors
    ///
    /// It is still in use, with the reason.
    pub fn set_map_aside(
        &self,
        rom_sha256: &[u8; 32],
        chosen: &GhostMap,
    ) -> Result<Option<PathBuf>, String> {
        let path = self.map_path(rom_sha256);
        // Between finding a free name and taking it, another copy could.
        let _alone = self.alone()?;
        match is_ours(&path, MAX_MAP_BYTES) {
            Ok(false) => {}
            Ok(true) => return Ok(None),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        }
        if load_map(&path, rom_sha256)? != *chosen {
            return Err("another map has been put there since; load the game again".to_string());
        }
        let free = (1..=99)
            .map(|n| path.with_extension(format!("removed-{n}.toml")))
            .find(|p| {
                // A name that cannot be looked at is not a free one.
                std::fs::symlink_metadata(p)
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
            })
            .ok_or("99 maps of this game have been removed before; delete some")?;
        std::fs::rename(&path, &free)
            .map_err(|e| format!("cannot rename {}: {e}", path.display()))?;
        Ok(Some(free))
    }

    fn map_path(&self, rom_sha256: &[u8; 32]) -> PathBuf {
        let name = format!("{}.toml", hex::encode(rom_sha256));
        self.root.join("ghost-maps").join(name)
    }
}

/// The names of the files in `dir`, but not of any folder, nor of an empty file,
/// which is a [`claim`] that came to nothing. None when `dir` does not exist.
///
/// # Errors
///
/// `dir` or something in it cannot be read. That is not the same as empty: new
/// runs are numbered, and old ones dropped, by this list.
fn names(dir: &Path) -> Result<Vec<String>, String> {
    let gone = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
    let list = || -> std::io::Result<Vec<String>> {
        let entries = match std::fs::read_dir(dir) {
            Err(e) if gone(&e) => return Ok(Vec::new()),
            entries => entries?,
        };
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry?;
            match std::fs::metadata(entry.path()) {
                Ok(m) if m.is_file() && m.len() > 0 => {
                    names.extend(entry.file_name().into_string().ok());
                }
                Ok(_) => {}
                // Removed since, or a link to nothing.
                Err(e) if gone(&e) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(names)
    };
    list().map_err(|e| format!("cannot read {}: {e}", dir.display()))
}

/// As [`names`], for showing only: what cannot be listed is not shown.
fn shown<T>(listed: Result<Vec<T>, String>) -> Vec<T> {
    listed.unwrap_or_else(|e| {
        eprintln!("rustynes: {e}");
        Vec::new()
    })
}

/// The file two copies of the program keep each other out with. Empty, so that it is
/// nobody's run ([`names`]).
const LOCK: &str = ".lock";

/// What is said when another copy of the program is at the store. It takes a few writes,
/// so a moment later it is not. Whoever asks is the window's thread, and does not wait.
pub const BUSY: &str = "another RustyNES is writing to the race folder; try again";

/// Have the runs and challenges under `dir` to ourselves until what is returned is
/// dropped. Keeping a run lists what is there, chooses a name, writes two files and
/// drops the surplus; a second copy of the program at the same time could choose the
/// same name, and take the file the first has just claimed for one left by a crash.
///
/// The system lets go of the lock when a program ends, however it ends. Where it has
/// no locks (some network folders) there is none, as before v3.8.2.
///
/// # Errors
///
/// `dir` cannot be written to, or [`BUSY`].
fn have_alone(dir: &Path) -> Result<Option<std::fs::File>, String> {
    let say = |e: std::io::Error| format!("cannot write to {}: {e}", dir.display());
    std::fs::create_dir_all(dir).map_err(say)?;
    let path = dir.join(LOCK);
    // A link would have us make, or lock, a file somewhere else. Whoever put it there
    // between this look and the opening has the folder anyway, and no byte is written.
    if std::fs::symlink_metadata(&path).is_ok_and(|m| !m.is_file()) {
        return Err(format!("{} is in the way", path.display()));
    }
    let mut open = std::fs::OpenOptions::new();
    open.write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
    let file = open.open(&path).map_err(say)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::Error(e)) => {
            eprintln!("rustynes: no lock on {}: {e}", dir.display());
            Ok(None)
        }
        Err(std::fs::TryLockError::WouldBlock) => Err(BUSY.to_string()),
    }
}

/// Create `path` empty, for a run about to be written to it. Whatever the list
/// said, a run that is there is never written over. An empty file is one left by a
/// crash, for whoever calls this has the store to itself ([`have_alone`]).
pub(super) fn claim(path: &Path) -> Result<(), String> {
    let say = |e: std::io::Error| format!("cannot keep the run in {}: {e}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(say)?;
    }
    let mut new = std::fs::OpenOptions::new();
    new.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut new, 0o600);
    match new.open(path) {
        Ok(_) => Ok(()),
        // Left by a crash between this and the write.
        Err(_) if std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.len() == 0) => {
            Ok(())
        }
        Err(e) => Err(say(e)),
    }
}

/// The first line of a file this store writes at `path`, with `body` after it. The
/// digest is of the name too, so a copy under another name is not the store's.
fn mark(path: &Path, body: &str) -> String {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let digest = Sha256::digest(format!("{name}\n{body}"));
    format!(
        "# Kept by RustyNES: {}. Changed or copied, this file is yours and is left alone.",
        hex::encode(&digest[..16])
    )
}

/// `body` as the store writes it at `path`.
///
/// # Errors
///
/// It would be too large to read back.
fn marked(path: &Path, body: &str, limit: u64) -> Result<String, String> {
    let text = format!("{}\n{body}", mark(path, body));
    if text.len() as u64 > limit {
        return Err(format!("{} would be too large", path.display()));
    }
    Ok(text)
}

/// A file itself, not a link to one: the store makes no links.
fn is_file(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}

/// Whether the file at `path` is as this store wrote it. No link, folder, file over
/// `limit` or file that is not text is.
///
/// # Errors
///
/// It is not there, or cannot be read, so that nothing says whose it is.
fn is_ours(path: &Path, limit: u64) -> std::io::Result<bool> {
    let m = std::fs::symlink_metadata(path)?;
    if !m.is_file() || m.len() > limit {
        return Ok(false);
    }
    let bytes = crate::bounded_read::read_limited(path, limit)?;
    Ok(std::str::from_utf8(&bytes)
        .ok()
        .and_then(|t| t.split_once('\n'))
        .is_some_and(|(first, body)| first == mark(path, body)))
}

/// Whether `path` may be written: nothing is there, or the store's own.
///
/// # Errors
///
/// Anything else is there, which may be the player's, or nothing says what is.
fn clear_way(path: &Path, limit: u64) -> Result<(), String> {
    match is_ours(path, limit) {
        Ok(true) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Ok(false) => Err(format!("{} is in the way", path.display())),
        Err(e) => Err(format!("{} cannot be read: {e}", path.display())),
    }
}

/// Write a file to a place that is [`clear_way`].
fn write_new(path: &Path, text: &str) -> Result<(), String> {
    crate::atomic_write::write_atomic(path, text.as_bytes())
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Write a map as [`write_new`]. Returns a warning when it is in its place, but the last step
/// of a write, which confirms that, failed.
fn write_sure(path: &Path, map: &str) -> Result<Option<String>, String> {
    match write_new(path, map) {
        Ok(()) => Ok(None),
        Err(e) if text(path, MAX_MAP_BYTES).is_ok_and(|now| now == map) => Ok(Some(e)),
        Err(e) => Err(e),
    }
}

/// Write a new run and its record to a name of the store's, or neither. The record
/// goes first: should the two be parted half-way, it is the record that is left,
/// which says whose it is, and not a recording that could be the player's.
///
/// # Errors
///
/// Something of the player's is in the way, or a write failed.
fn write_run(path: &Path, movie: &[u8], record: &str) -> Result<(), String> {
    write_run_by(path, movie, record, crate::atomic_write::write_atomic)
}

/// [`write_run`], with `write` for the recording.
fn write_run_by(
    path: &Path,
    movie: &[u8],
    record: &str,
    write: impl Fn(&Path, &[u8]) -> std::io::Result<()>,
) -> Result<(), String> {
    let whole = movie.len() as u64;
    let beside = record_path(path);
    clear_way(&beside, MAX_RECORD_BYTES)?;
    let record = marked(&beside, record, MAX_RECORD_BYTES)?;
    claim(path)?;
    write_new(&beside, &record)
        .and_then(|()| write(path, movie).map_err(|e| format!("cannot save the run: {e}")))
        .or_else(|e| {
            // v3.8.3 — the claim is empty. If this is not, the recording is in its place
            // and only the last step failed, which makes sure of that: it was deleted here.
            if std::fs::symlink_metadata(path)
                .is_ok_and(|m| m.is_file() && whole > 0 && m.len() == whole)
            {
                eprintln!(
                    "rustynes: the run is in {}, but the system did not confirm it: {e}",
                    path.display()
                );
                return Ok(());
            }
            let _ = std::fs::remove_file(path);
            drop_lone_records(path.parent().unwrap_or(path));
            Err(e)
        })
}

/// Delete the store's records whose recording is gone: what a stop half-way
/// through [`write_run`] or [`drop_run`] leaves.
fn drop_lone_records(dir: &Path) {
    for name in shown(names(dir)) {
        let Some(run) = name.strip_suffix(".race.toml") else {
            continue;
        };
        let run = format!("{run}.rnm");
        let gone = std::fs::symlink_metadata(dir.join(&run))
            .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
        let record = dir.join(name);
        if gone
            && RunName::parse(&run).is_some()
            && is_ours(&record, MAX_RECORD_BYTES).unwrap_or(false)
        {
            let _ = std::fs::remove_file(record);
        }
    }
}

/// Delete the run at `path` if it is the store's: the recording first, and its
/// record only once that is gone, since it is what the recording is checked by.
/// What cannot be deleted is tried again when the next run is kept.
pub(super) fn drop_run(path: &Path, remove: impl Fn(&Path) -> std::io::Result<()>) {
    let beside = record_path(path);
    let ours = is_file(path)
        && is_ours(&beside, MAX_RECORD_BYTES).unwrap_or(false)
        && load_run(path).is_ok_and(|run| run.record.is_some());
    if ours && remove(path).is_ok() {
        let _ = remove(&beside);
    }
}

/// Our challenge files in `dir`.
fn challenge_files(dir: &Path) -> Result<Vec<PathBuf>, String> {
    Ok(names(dir)?
        .into_iter()
        .filter(|n| {
            n.strip_prefix("challenge-")
                .and_then(|r| r.strip_suffix(".toml"))
                .and_then(|r| r.rsplit_once('-'))
                .is_some_and(|(id, last)| {
                    let goal = |id, goal| valid_id(id) && is_hex(goal, 8);
                    // `last` is the goal, or the print behind it.
                    goal(id, last)
                        || is_hex(last, 8) && id.rsplit_once('-').is_some_and(|(id, g)| goal(id, g))
                })
        })
        .map(|n| dir.join(n))
        .collect())
}

fn text(path: &Path, limit: u64) -> Result<String, String> {
    let bytes = crate::bounded_read::read_limited(path, limit).map_err(|e| e.to_string())?;
    String::from_utf8(bytes).map_err(|_| "the file is not text".to_string())
}

/// Where the run record of the recording at `path` is: beside it.
/// Only `.rnm` gives way to the new ending, so that a run saved as `v3.7.5` does
/// not share a record with `v3.7.rnm`.
fn record_path(path: &Path) -> PathBuf {
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("rnm"))
    {
        return path.with_extension("race.toml");
    }
    let mut name = path.as_os_str().to_owned();
    name.push(".race.toml");
    name.into()
}

/// Read a run to race against, with its record if there is one beside it.
///
/// Both are untrusted: bounded here, and validated by their parsers. A run from
/// another emulation epoch is accepted (ADR 0053); a record that is malformed,
/// or is of another recording, is ignored.
///
/// # Errors
///
/// The reason the recording cannot be used.
pub fn load_run(path: &Path) -> Result<GhostRun, String> {
    let bytes = crate::bounded_read::read(path).map_err(|e| e.to_string())?;
    let movie = Movie::deserialize_any_epoch(&bytes).map_err(|e| e.to_string())?;
    let record = text(&record_path(path), MAX_RECORD_BYTES)
        .and_then(|t| RunRecord::from_toml(&t))
        .ok()
        .filter(|r| r.is_of(&movie, &bytes));
    Ok(GhostRun {
        movie: Arc::new(movie),
        record: record.map(Arc::new),
    })
}

/// The record to write beside `result`, whose recording is `bytes`.
///
/// # Errors
///
/// The run has no frames, or its record would not read back.
fn run_text(result: &RaceResult, bytes: &[u8]) -> Result<String, String> {
    if result.movie.is_empty() {
        return Err("that run has no frames".to_string());
    }
    result
        .record
        .to_file(&result.movie, bytes)
        .map_err(|e| format!("the run cannot be kept: {e}"))
}

/// Save a run to the path the player chose, and its record beside it so it can
/// be given to someone with another version.
///
/// # Errors
///
/// The run has no frames, a write failed, or the file in the record's place is
/// not the record of the recording being replaced.
pub fn save_run(path: &Path, result: &RaceResult) -> Result<(), String> {
    let bytes = result.movie.serialize();
    let record = run_text(result, &bytes)?;
    let beside = record_path(path);
    // The player agreed to replace the run they named, not this file.
    if std::fs::symlink_metadata(&beside).is_ok()
        && load_run(path).map_or(true, |old| old.record.is_none())
    {
        return Err(format!("{} is in the way", beside.display()));
    }
    write_pair(path, &bytes, &record)
}

/// Write a recording and the record beside it: both, or neither. If either write
/// fails, what was at both places before is put back.
///
/// The last step of a write, after the file is in its place, can fail alone
/// ([`crate::atomic_write::write_atomic`]). Then the pair is whole all the same, and
/// the error says that it is saved.
pub(super) fn write_pair(path: &Path, movie: &[u8], record: &str) -> Result<(), String> {
    use crate::atomic_write::write_atomic;
    let say = |e: std::io::Error| format!("cannot save the run: {e}");
    let beside = record_path(path);
    let there = |path: &Path| match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        // One that cannot be read could not be put back.
        _ => crate::bounded_read::read(path).map(Some),
    };
    let new = [(path, movie), (beside.as_path(), record.as_bytes())];
    let all = [there(path).map_err(say)?, there(&beside).map_err(say)?];
    let is = |path: &Path, bytes: &[u8]| matches!(there(path), Ok(Some(b)) if b == bytes);
    let mut unsure = None;
    for ((path, bytes), old) in new.iter().copied().zip(&all) {
        // Nothing to do, and no failure of it to be read as a step that came after.
        if old.as_deref() == Some(bytes) {
            continue;
        }
        let Err(e) = write_atomic(path, bytes) else {
            continue;
        };
        if is(path, bytes) {
            unsure = Some(e);
            continue;
        }
        let mut said = say(e);
        for ((path, _), old) in new.iter().zip(&all) {
            let back = match old {
                Some(old) if is(path, old) => Ok(()),
                Some(old) => write_atomic(path, old),
                None => match std::fs::remove_file(path) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                    _ => Ok(()),
                },
            };
            if let Err(b) = back {
                let _ = write!(said, "; and {} could not be put back: {b}", path.display());
            }
        }
        return Err(said);
    }
    unsure.map_or(Ok(()), |e| {
        Err(format!(
            "The run is saved, but the system would not confirm that it is on the disk: {e}"
        ))
    })
}

/// Read a challenge file.
///
/// # Errors
///
/// The reason it cannot be used.
pub fn load_challenge(path: &Path) -> Result<Challenge, String> {
    Challenge::from_toml(&text(path, MAX_CHALLENGE_BYTES)?)
}

/// Read a ghost map for the ROM `rom_sha256`.
///
/// # Errors
///
/// The reason it cannot be used.
pub fn load_map(path: &Path, rom_sha256: &[u8; 32]) -> Result<GhostMap, String> {
    load_map_text(path, rom_sha256).map(|(map, _)| map)
}

/// [`load_map`], with the text it was read from, for [`RaceStore::install_map`].
///
/// # Errors
///
/// As [`load_map`].
pub fn load_map_text(path: &Path, rom_sha256: &[u8; 32]) -> Result<(GhostMap, String), String> {
    let text = text(path, MAX_MAP_BYTES)?;
    GhostMap::parse_for(&text, rom_sha256).map(|map| (map, text))
}

#[cfg(test)]
mod tests {
    //! The found ghost maps. The runs and challenges are tested with the race itself
    //! (`super::super::tests`).

    use super::super::player::{Axis, Kind, Mark, Part, Source};
    use super::*;

    const ROM: [u8; 32] = [7; 32];

    /// A map of `parts` parts with `kinds` kinds each.
    fn map(parts: usize, kinds: usize) -> GhostMap {
        let part = |n: usize| {
            let axis = |at: usize| Axis {
                source: Source::Word {
                    lo: at as u16,
                    hi: 0x7FF,
                    shift: 4,
                },
                world: true,
                offset: 255,
            };
            let kind = |i: usize| Kind {
                tile: (255 - i % 256) as u8,
                palette: (i / 256) as u8,
            };
            Part {
                x: axis(n),
                y: axis(n + 100),
                kinds: (0..kinds).map(|i| (kind(i), Mark::Certain)).collect(),
            }
        };
        GhostMap::of_player(ROM, (0..parts).map(part).collect())
    }

    /// Keep `map` in place of whatever answer is there.
    fn keep(store: &RaceStore, map: &GhostMap) -> Result<Option<String>, String> {
        let before = store.map(&ROM).expect("readable");
        store.keep_found_map(map, before.as_ref())
    }

    fn store() -> (tempfile::TempDir, RaceStore) {
        let dir = tempfile::tempdir().expect("a folder");
        let store = RaceStore::new(dir.path().to_path_buf());
        (dir, store)
    }

    /// Whatever is saved loads again as it was, over every limit there is: the parts, the
    /// kinds and the size of the file. What would not is refused, and the answer saved
    /// before is left byte for byte.
    #[test]
    fn what_is_saved_loads_again() {
        let (_dir, store) = store();
        let before = map(1, 3);
        keep(&store, &before).expect("small");
        let path = store.map_path(&ROM);
        let bytes = std::fs::read(&path).expect("there");
        let (mut kept, mut refused, mut too_big) = (0, 0, 0);
        for parts in 0..=9 {
            for kinds in [0, 1, 2, 100, 200, 255, 256, 257, 1024] {
                let map = map(parts, kinds);
                match keep(&store, &map) {
                    Ok(warning) => {
                        assert_eq!(warning, None);
                        let loaded = store.map(&ROM).expect("readable").expect("there");
                        assert_eq!(loaded, map, "{parts} parts, {kinds} kinds");
                        keep(&store, &before).expect("small");
                        kept += 1;
                    }
                    Err(why) => {
                        refused += 1;
                        too_big += usize::from(why.contains("too large"));
                    }
                }
                let now = std::fs::read(&path).expect("still there");
                assert_eq!(now, bytes, "{parts} parts, {kinds} kinds");
            }
        }
        assert!(
            kept > 30 && refused > 30 && too_big > 3,
            "{kept} {refused} {too_big}"
        );
    }

    /// A write that fails leaves the answer saved before, byte for byte.
    #[cfg(unix)]
    #[test]
    fn a_failed_write_leaves_the_answer_saved_before() {
        use std::os::unix::fs::PermissionsExt as _;
        let (_dir, store) = store();
        keep(&store, &map(1, 3)).expect("small");
        let path = store.map_path(&ROM);
        let bytes = std::fs::read(&path).expect("there");
        let folder = path.parent().expect("a folder");
        let mode = |m| std::fs::set_permissions(folder, std::fs::Permissions::from_mode(m));
        mode(0o500).expect("made read-only");
        let can_write = std::fs::write(folder.join("probe"), b"").is_ok();
        let said = keep(&store, &map(2, 3));
        mode(0o700).expect("made writable");
        if can_write {
            return; // root: no folder is read-only
        }
        assert!(said.expect_err("no room").contains("cannot write"));
        assert_eq!(std::fs::read(&path).expect("there"), bytes);
        keep(&store, &map(2, 3)).expect("and then it can");
        assert_eq!(store.map(&ROM).expect("reads").expect("there"), map(2, 3));
    }

    #[test]
    fn only_a_found_map_is_kept_and_none_is_no_error_to_drop() {
        let (dir, store) = store();
        for not_ours in [GhostMap::fallback(), GhostMap::whole_screen()] {
            assert!(keep(&store, &not_ours).is_err());
        }
        // One with something in it that is not written would come back without it.
        let more = map(1, 1).to_toml().expect("ours");
        let more = more.replace("\nname", "\nscene = [22]\nname");
        let more = GhostMap::parse(&more).expect("valid").into_found();
        assert!(
            keep(&store, &more)
                .expect_err("less")
                .contains("another one")
        );
        let drop_it = || store.drop_found_map(&ROM, Some(&map(1, 1)));
        assert_eq!(drop_it(), Ok(true), "nothing to do");
        assert_eq!(std::fs::read_dir(dir.path()).expect("there").count(), 0);
        keep(&store, &map(1, 1)).expect("small");
        assert_eq!(drop_it(), Ok(true), "ours");
        assert_eq!(store.map(&ROM), Ok(None));
    }

    /// Only a file as this store wrote it is its own: not one that is no text, nor a link
    /// to one that is. Neither is an error, and both stay.
    #[test]
    fn what_is_no_text_or_a_link_is_the_players() {
        let (dir, store) = store();
        keep(&store, &map(1, 1)).expect("saved");
        let path = store.map_path(&ROM);
        let ours = std::fs::read(&path).expect("there");
        let mut bytes = ours.clone();
        bytes.push(0xFF);
        std::fs::write(&path, &bytes).expect("written");
        store.drop_found_map(&ROM, None).expect("not an error");
        assert_eq!(std::fs::read(&path).expect("it stays"), bytes);
        assert!(clear_way(&path, MAX_MAP_BYTES).is_err());
        #[cfg(unix)]
        {
            let real = dir.path().join("real");
            std::fs::write(&real, &ours).expect("written");
            std::fs::remove_file(&path).expect("removed");
            std::os::unix::fs::symlink(&real, &path).expect("linked");
            store.drop_found_map(&ROM, None).expect("not an error");
            assert_eq!(std::fs::read(&path).expect("it stays"), ours);
            assert!(clear_way(&path, MAX_MAP_BYTES).is_err());
        }
        drop(dir);
    }

    /// Not being able to look is not the same as there being nothing.
    #[test]
    fn a_map_that_cannot_be_looked_for_is_not_a_missing_one() {
        let (_dir, store) = store();
        assert_eq!(store.map(&ROM), Ok(None), "no folder yet");
        let maps = store.map_path(&ROM);
        let maps = maps.parent().expect("in a folder");
        std::fs::create_dir_all(maps.parent().expect("in the store")).expect("made");
        std::fs::write(maps, "a file where the folder goes").expect("written");
        // Windows says that as "not found".
        #[cfg(unix)]
        assert!(store.map(&ROM).is_err());
    }

    /// A map the player installs is theirs: it is read as it was written, never replaced,
    /// and set aside rather than deleted, however often. An answer of ours is neither
    /// replaced by one nor set aside.
    #[test]
    fn a_map_is_installed_once_and_set_aside_whole() {
        let (_dir, store) = store();
        let text = format!(
            "# mine\nformat = 1\nrom_sha256 = \"{}\"\n[sprites]\nslots = [4]\n",
            hex::encode(ROM)
        );
        assert!(store.install_map(&text, &[8; 32]).is_err(), "another game");
        let mine = GhostMap::parse_for(&text, &ROM).expect("valid");
        assert_eq!(store.set_map_aside(&ROM, &mine), Ok(None), "there is none");
        let mut aside = Vec::new();
        for _ in 0..2 {
            store.install_map(&text, &ROM).expect("installed");
            let read = store.map(&ROM).expect("readable").expect("there");
            assert!(!read.is_found());
            let why = store.install_map(&text, &ROM).expect_err("not twice");
            assert!(why.contains("already"), "{why}");
            let why = store.set_map_aside(&ROM, &map(1, 1)).expect_err("another");
            assert!(why.contains("since"), "{why}");
            let at = store
                .set_map_aside(&ROM, &mine)
                .expect("moved")
                .expect("one");
            assert_eq!(std::fs::read_to_string(&at).expect("there"), text);
            assert_eq!(store.map(&ROM), Ok(None));
            aside.push(at);
        }
        assert_ne!(aside[0], aside[1]);
        keep(&store, &map(1, 1)).expect("an answer");
        assert!(store.install_map(&text, &ROM).is_err());
        assert_eq!(store.set_map_aside(&ROM, &mine), Ok(None));
        assert!(store.map(&ROM).expect("readable").is_some(), "it stays");
    }

    /// An answer of "Find my character" from another computer, installed here, is a map the
    /// player brought: it is not taken back, written over or dropped as one of ours.
    #[test]
    fn an_installed_answer_of_somebody_else_is_the_players() {
        let (_theirs, other) = store();
        keep(&other, &map(1, 3)).expect("their answer");
        let text = std::fs::read_to_string(other.map_path(&ROM)).expect("there");
        let (_dir, store) = store();
        store.install_map(&text, &ROM).expect("installed");
        let read = store.map(&ROM).expect("readable").expect("there");
        assert!(!read.is_found());
        assert_eq!(read.parts(), map(1, 3).parts());
        store.drop_found_map(&ROM, None).expect("nothing of ours");
        assert!(store.map(&ROM).expect("readable").is_some(), "it stays");
        assert!(keep(&store, &map(2, 3)).is_err(), "nor is it written over");
    }

    /// Two windows on one data folder: an answer taken back in one is not brought back by
    /// a yes in the other, nor is one given in one lost to the other.
    #[test]
    fn an_answer_that_changed_since_is_not_written_over() {
        let (_dir, store) = store();
        let (first, second) = (map(1, 3), map(2, 3));
        store
            .keep_found_map(&first, None)
            .expect("the first answer");
        let said = store
            .keep_found_map(&second, None)
            .expect_err("not asked about");
        assert!(said.contains("changed since"), "{said}");
        assert_eq!(store.map(&ROM), Ok(Some(first.clone())));
        // Nor is it removed by a "no" to an older one, or where none was known.
        for known in [Some(&second), None] {
            assert_eq!(store.drop_found_map(&ROM, known), Ok(false));
            assert_eq!(store.map(&ROM), Ok(Some(first.clone())));
        }
        let gone = store.drop_found_map(&ROM, Some(&first));
        assert_eq!(gone, Ok(true), "taken back elsewhere");
        assert!(store.keep_found_map(&second, Some(&first)).is_err());
        assert_eq!(store.map(&ROM), Ok(None));
    }

    /// v3.8.3 — a run that is in its place stays there, with its record, though the
    /// system would not confirm that it is on the disk. One that is not leaves nothing.
    #[test]
    fn an_unconfirmed_run_is_kept() {
        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join("run.rnm");
        let fail = || Err(std::io::Error::other("no fsync here"));
        write_run_by(&path, b"a movie", "a record", |at, bytes| {
            std::fs::write(at, bytes)?;
            fail()
        })
        .expect("it is there");
        assert_eq!(std::fs::read(&path).expect("there"), b"a movie");
        assert!(record_path(&path).exists());
        // Nothing of it, or a part of it, is not the run.
        for there in [&b""[..], b"a mo"] {
            let path = dir.path().join("other.rnm");
            write_run_by(&path, b"a movie", "a record", |at, _| {
                std::fs::write(at, there)?;
                fail()
            })
            .expect_err("not there");
            assert!(!path.exists());
        }
    }

    /// Runs `with` while `path` has mode `mode`, unless modes mean nothing here (root).
    #[cfg(unix)]
    fn under_mode(path: &Path, mode: u32, with: impl FnOnce()) {
        use std::os::unix::fs::PermissionsExt as _;
        let old = std::fs::metadata(path).expect("there").permissions();
        let set = |p| std::fs::set_permissions(path, p).expect("allowed");
        set(std::fs::Permissions::from_mode(mode));
        if std::fs::File::open(path).is_err() {
            with();
        }
        set(old);
    }

    /// The two files of a run go together also when the system will not confirm the first
    /// of them, which left the new recording beside the old one's record.
    #[cfg(unix)]
    #[test]
    fn a_run_and_its_record_are_never_of_two_runs() {
        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join("run.rnm");
        write_pair(&path, b"old run", "old record").expect("saves");
        under_mode(dir.path(), 0o300, || {
            let said = write_pair(&path, b"new run", "new record").expect_err("unsure");
            assert!(said.contains("is saved"), "{said}");
            assert_eq!(std::fs::read(&path).expect("there"), b"new run");
            let beside = std::fs::read(record_path(&path)).expect("there");
            assert_eq!(beside, b"new record");
        });
    }

    /// While one copy of the program keeps a run, another is told so at once, and writes
    /// nothing into it. What a crash leaves behind stops nobody.
    #[test]
    fn two_copies_never_keep_runs_at_the_same_time() {
        let dir = tempfile::tempdir().expect("a folder");
        std::fs::write(dir.path().join(LOCK), b"").expect("left by a crash");
        let first = have_alone(dir.path()).expect("free");
        if first.is_none() {
            return; // no locks here
        }
        let said = have_alone(dir.path()).expect_err("taken");
        assert_eq!(said, BUSY);
        drop(first);
        assert!(have_alone(dir.path()).is_ok_and(|lock| lock.is_some()));
        assert_eq!(names(dir.path()), Ok(Vec::new()), "the lock is no run");
    }

    /// The lock is a file of the store's folder, and nothing that points out of it.
    #[test]
    fn the_lock_is_not_taken_through_a_link() {
        let dir = tempfile::tempdir().expect("a folder");
        let lock = dir.path().join(LOCK);
        std::fs::create_dir(&lock).expect("made");
        let said = have_alone(dir.path()).expect_err("a folder");
        assert!(said.contains("in the way"), "{said}");
        std::fs::remove_dir(&lock).expect("removed");
        #[cfg(unix)]
        {
            let away = dir.path().join("away");
            std::os::unix::fs::symlink(&away, &lock).expect("linked");
            let said = have_alone(dir.path()).expect_err("a link");
            assert!(said.contains("in the way"), "{said}");
            assert!(!away.exists(), "nothing was made of it");
            std::fs::remove_file(&lock).expect("removed");
        }
        assert!(have_alone(dir.path()).is_ok(), "and then it can");
    }

    /// A pair that is there already is not written again, so a folder that takes nothing
    /// is no reason to doubt it.
    #[cfg(unix)]
    #[test]
    fn a_pair_that_is_there_is_not_called_unsure() {
        let dir = tempfile::tempdir().expect("a folder");
        let path = dir.path().join("run.rnm");
        write_pair(&path, b"run", "record").expect("saves");
        under_mode_unwritable(dir.path(), || {
            assert_eq!(write_pair(&path, b"run", "record"), Ok(()));
            let said = write_pair(&path, b"run", "another").expect_err("no room");
            assert!(said.contains("cannot save"), "{said}");
        });
        assert_eq!(std::fs::read(record_path(&path)).expect("there"), b"record");
    }

    /// Runs `with` while nothing can be made in `dir`, unless modes mean nothing here.
    #[cfg(unix)]
    fn under_mode_unwritable(dir: &Path, with: impl FnOnce()) {
        use std::os::unix::fs::PermissionsExt as _;
        let set = |mode| {
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(dir, mode).expect("allowed");
        };
        set(0o500);
        let probe = dir.join("probe");
        if std::fs::write(&probe, b"").is_err() {
            with();
        }
        set(0o700);
    }

    /// A folder that can be written and not read lets the file into its place and then
    /// fails: the answer is saved, and that is what is said.
    #[cfg(unix)]
    #[test]
    fn an_answer_in_its_place_is_saved_whatever_came_after() {
        let (_dir, store) = store();
        keep(&store, &map(1, 3)).expect("small");
        let path = store.map_path(&ROM);
        under_mode(path.parent().expect("a folder"), 0o300, || {
            let warning = keep(&store, &map(2, 3)).expect("saved");
            assert!(warning.is_some());
            assert_eq!(store.map(&ROM), Ok(Some(map(2, 3))));
        });
    }

    /// An answer that cannot be read is not said to be gone.
    #[cfg(unix)]
    #[test]
    fn an_answer_that_cannot_be_read_is_not_called_removed() {
        let (_dir, store) = store();
        keep(&store, &map(1, 3)).expect("small");
        let path = store.map_path(&ROM);
        under_mode(&path, 0o000, || {
            assert!(
                store
                    .drop_found_map(&ROM, Some(&map(1, 3)))
                    .expect_err("there")
                    .contains("cannot read")
            );
        });
        assert!(path.exists());
        store
            .drop_found_map(&ROM, Some(&map(1, 3)))
            .expect("and then it can");
        assert!(!path.exists());
    }
}
