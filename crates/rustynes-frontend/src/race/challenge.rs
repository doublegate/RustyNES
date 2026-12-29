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
//! the start (below). The hash leaves out the file's header, and the header decides
//! the board and the region; so since v3.8.2 a challenge made here also says which
//! machine it is for ([`Challenge::machine`]), and a player whose copy makes another
//! one is told so before anything starts. The start is one of:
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
//! # What a machine in a file may be
//!
//! A challenge file is a stranger's. Its [`Challenge::machine`] is there so that two
//! players run the same console, and it is applied to theirs, so it may say which
//! console that is and may not bring anybody help. A challenge of the online service has
//! none: everybody who checks a run of it does so on the stock machine, so a file that
//! has an id and a machine has been changed, and is refused
//! ([`Challenge::from_toml`]; `online::board_of` refuses it again). Which copy of the game
//! it is for the service's say by [`Challenge::print`] (v3.8.3), which can be compared
//! with the machine of one's own copy and holds nothing that could be applied.
//!
//! Of the options (`not_for_a_challenge` holds to this, and a test has a line for each
//! field, so that a new one is decided on):
//!
//! | Option | | Why |
//! |---|---|---|
//! | `genie_codes` | refused | they change the game |
//! | `cpu_overclock`, `extra_scanlines` | refused | more time in a frame than the console has |
//! | `console_model`, `ppu_revision`, `cpu_2a03_revision`, `mmc3_revision`, `mmc5_revision`, `vs_ppu_type` | taken | which hardware it is; the game can tell some of them apart |
//! | `oam_decay`, `open_bus_decay_cycles`, `dmc_unexpected_reload`, `zapper_temporal_light` | taken | how closely that hardware is modelled; each can change a frame or a read |
//! | `power_up_palette` | taken | what the console holds when it is switched on |
//! | `power_on_ram` | taken | the same; a seed start puts its seed there |
//! | `four_score`, `vs_dip` | taken | what is plugged in, and the cabinet's switches: the game reads both |
//! | `mirroring_override` | taken | how the board is wired where a header has it wrong; both see the same |
//! | `sprite_limit_disabled`, `coherent_midline_copy` | taken | only the picture; two starts are compared whole, so they have to be alike |
//!
//! The region and every field of the board (mapper, submapper, mirroring, console type,
//! `DualSystem`, PRG-RAM, CHR-RAM, battery, trainer, both ROM sizes, nametable wiring,
//! and since v3.8.3 the header's format)
//! are never applied. They are compared with what the player's own copy makes, and any
//! difference refuses the start. Of the rest of the movie it is written as: no frames, no
//! attestation and no re-records, started from power-on; the ROM has to be the
//! challenge's; its epoch says nothing.
//!
//! The same three options keep a recording from becoming a start
//! ([`Here::challenge`]) and a kept run from being taken for one of a challenge
//! ([`Challenge::from_run`]). A lead-in of a file made by v3.8.0 or v3.8.1 may have
//! codes or a CPU overclock, which its entrants all get; such a file still opens.
//!
//! # What a check proves
//!
//! [`verify_run`] replays a run's input from the challenge's start and confirms
//! that the goal is first met on exactly its last frame. That proves the input
//! reaches the goal in that many frames. It does **not** prove a person played
//! it: a tool-assisted run passes too. It also needs the run to be from this
//! version's emulation epoch, as online results do.

use std::sync::Arc;

use rustynes_core::speedrun::{Trigger, ra_flat_to_cpu};
use rustynes_core::{
    BoardDescription, EMULATION_EPOCH, HardwareOptions, Movie, Nes, PowerOnRam, StartPoint,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::map::{check_goal, check_goal_reads, check_limit, later_format, parse_sha256};
use super::record::{RunOf, state_hash};

/// The longest run when a challenge does not say: ten minutes at 60 Hz.
pub const DEFAULT_LIMIT_FRAMES: u32 = 36_000;
/// The largest challenge file read. A seed challenge is a few hundred bytes; a
/// save state in hex is the bulk of the other kind.
pub const MAX_CHALLENGE_BYTES: u64 = 16 * 1024 * 1024;
/// The newest format read. A file with a machine's print is of format 3 (v3.8.3), one that
/// names its machine of format 2 (v3.8.2), and any other is written as format 1, which
/// every version reads.
const CHALLENGE_FORMAT: u32 = 3;

/// What a replay says that the player gave up.
pub const NOT_WANTED: &str = "Cancelled";

/// The longest lead-in replayed: ten minutes at 60 Hz.
const MAX_LEAD_IN: usize = 36_000;

/// The most a `machine` takes in a file, in hex digits. A real one is under 300.
const MAX_MACHINE_DIGITS: usize = 4096;

/// Why `options` may not be those of a challenge, if so; see the module docs.
pub(super) const fn not_for_a_challenge(options: &HardwareOptions) -> Option<&'static str> {
    if !options.genie_codes.is_empty() {
        Some("Game Genie codes")
    } else if options.cpu_overclock != 1 {
        Some("a CPU overclock")
    } else if options.extra_scanlines != 0 {
        Some("extra scanlines")
    } else {
        None
    }
}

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
    /// The machine it was made on, as a movie with no frames: region, board and options.
    /// `None` for one from the service, or from before v3.8.2, which say nothing about
    /// it; and for [`ChallengeStart::Inputs`], whose lead-in does.
    pub machine: Option<Arc<Movie>>,
    /// v3.8.3 — for one from the service, the [`machine_print`] of the machine it is for.
    /// `None` for one from before, which any copy of the game may run.
    pub print: Option<String>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    machine: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    print: Option<String>,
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
            machine: None,
            print: None,
        }
    }

    /// This challenge with the machine its start is on: what `rom` makes of a console
    /// here, at stock options. The ROM's hash leaves the header out, and two copies of a
    /// game whose headers differ are two machines.
    ///
    /// # Errors
    ///
    /// The image does not load.
    pub fn on_this_machine(mut self, rom: &[u8]) -> Result<Self, String> {
        if self.id.is_none() && !matches!(self.start, ChallengeStart::Inputs { .. }) {
            let nes = crate::hdpack_off::console(Nes::from_rom(rom)).map_err(|e| e.to_string())?;
            self.machine = Some(Arc::new(machine_of(&nes, HardwareOptions::capture(&nes))));
        }
        Ok(self)
    }

    /// What the record of a run of this challenge keeps of it.
    #[must_use]
    pub fn of_run(&self) -> RunOf {
        RunOf {
            id: self.id.clone(),
            epoch: self.epoch,
            limit_frames: self.limit_frames,
            closes_at: self.closes_at,
            print: self.print.clone(),
        }
    }

    /// The challenge that `movie`, a run kept with [`Self::of_run`], was made in, so
    /// that a race against it is one more run of it. A start rebuilt from a lead-in
    /// comes back as the state it led to.
    ///
    /// `None` if the start does not come out as the run's: an edited record, or a
    /// service's challenge on a version whose stock console is another. Nor of a run whose
    /// options no challenge may have, for its file would not be read again, or of a run
    /// that names a service's challenge and no goal.
    #[must_use]
    pub fn from_run(rom: &[u8], movie: &Movie, goal: Option<String>, of: &RunOf) -> Option<Self> {
        let start = match &movie.start {
            StartPoint::PowerOn => match movie.options.power_on_ram {
                PowerOnRam::Seeded(seed) => ChallengeStart::Seed(seed),
                _ => return None,
            },
            StartPoint::SaveState(state) => ChallengeStart::State(state.clone()),
        };
        // The service has none without a goal, and none that starts from a state.
        let not_the_services =
            of.id.is_some() && (goal.is_none() || movie.start != StartPoint::PowerOn);
        if not_for_a_challenge(&movie.options).is_some() || not_the_services {
            return None;
        }
        let machine = of.id.is_none().then(|| {
            let mut machine = start_of(movie);
            machine.start = StartPoint::PowerOn;
            // The seed is the start's, not the machine's.
            if let ChallengeStart::Seed(_) = start {
                machine.options.power_on_ram = PowerOnRam::default();
            }
            Arc::new(machine)
        });
        let challenge = Self {
            id: of.id.clone(),
            rom_sha256: movie.rom_sha256,
            epoch: of.epoch,
            start,
            goal,
            limit_frames: of.limit_frames,
            closes_at: of.closes_at,
            machine,
            print: of.print.clone().filter(|_| of.id.is_some()),
        };
        let same = challenge
            .start_movie(rom)
            .is_ok_and(|start| same_start(movie, &start));
        same.then_some(challenge)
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
        let later = |format: i64| {
            format!(
                "challenge format {format} is not supported (this version reads 1 to \
                 {CHALLENGE_FORMAT})"
            )
        };
        // The number is looked for apart only in a file that does not read: a state makes
        // the text millions of digits long.
        let raw: RawChallenge = toml::from_str(text).map_err(|e| {
            later_format(text, CHALLENGE_FORMAT).map_or_else(|| e.message().to_string(), later)
        })?;
        if !(1..=CHALLENGE_FORMAT).contains(&raw.format) {
            return Err(later(raw.format.into()));
        }
        if raw.format == 1 && raw.machine.is_some() {
            return Err("machine needs format = 2".to_string());
        }
        if let Some(print) = &raw.print {
            if raw.format < 3 {
                return Err("print needs format = 3".to_string());
            }
            if raw.id.is_none() || !valid_print(print) {
                return Err("the challenge's print does not belong to it".to_string());
            }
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
        let rom_sha256 = parse_sha256(&raw.rom_sha256)?;
        let machine = raw
            .machine
            .map(|text| {
                if raw.id.is_some() {
                    return Err(
                        "a challenge of the online service runs on the stock machine, and \
                                this file names another: it has been changed"
                            .to_string(),
                    );
                }
                if text.len() > MAX_MACHINE_DIGITS {
                    return Err("the challenge's machine is too large".to_string());
                }
                let machine = bytes(text)?;
                let machine = Movie::deserialize_any_epoch(&machine)
                    .map_err(|e| format!("the challenge's machine is not usable: {e}"))?;
                if let Some(what) = not_for_a_challenge(&machine.options) {
                    return Err(format!("the challenge's machine has {what}"));
                }
                let good = machine.frames.is_empty()
                    && machine.attestation.is_none()
                    && machine.rerecord_count == 0
                    && machine.start == StartPoint::PowerOn
                    && machine.rom_sha256 == rom_sha256
                    && machine.board.is_some()
                    && !matches!(start, ChallengeStart::Inputs { .. });
                if good {
                    Ok(Arc::new(machine))
                } else {
                    Err("the challenge's machine does not belong to it".to_string())
                }
            })
            .transpose()?;
        Ok(Self {
            id: raw.id,
            rom_sha256,
            epoch: raw.epoch,
            start,
            goal: raw.goal,
            limit_frames: raw.limit_frames,
            closes_at: raw.closes_at,
            machine,
            print: raw.print,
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
            format: match (&self.print, &self.machine) {
                (Some(_), _) => 3,
                (None, Some(_)) => 2,
                (None, None) => 1,
            },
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
            machine: self.machine.as_ref().map(|m| hex::encode(m.serialize())),
            print: self.print.clone(),
        })
        .expect("plain values serialize")
    }

    /// The start every entrant begins from, as a movie with no frames, for the
    /// cartridge image `rom`.
    ///
    /// The options are those the challenge was made with, or, where it does not say,
    /// of a console freshly built from the ROM, so they
    /// depend on nothing the player has configured; a lead-in brings the ones
    /// it was recorded with. Rebuilding a lead-in emulates it, so this belongs
    /// on a worker thread.
    ///
    /// # Errors
    ///
    /// The image does not load, is not the challenge's ROM or makes another machine of
    /// it, or the start cannot be rebuilt on this version, with the reason.
    pub fn start_movie(&self, rom: &[u8]) -> Result<Movie, String> {
        self.start_movie_while(rom, &|| true)
    }

    /// [`Self::start_movie`], given up within a frame once `wanted` says no.
    ///
    /// # Errors
    ///
    /// As [`Self::start_movie`], or [`NOT_WANTED`].
    pub fn start_movie_while(
        &self,
        rom: &[u8],
        wanted: &dyn Fn() -> bool,
    ) -> Result<Movie, String> {
        let mut nes = crate::hdpack_off::console(Nes::from_rom(rom)).map_err(|e| e.to_string())?;
        if nes.rom_sha256() != &self.rom_sha256 {
            return Err("the challenge is for a different ROM".to_string());
        }
        let mut options = HardwareOptions::capture(&nes);
        if let Some(print) = &self.print
            && *print != print_of(&nes)
        {
            return Err(
                "the challenge was made with a copy of this game whose header says something \
                 else, so the two would not run on the same machine; both need the same copy"
                    .to_string(),
            );
        }
        if let Some(machine) = &self.machine {
            if let Some(what) = another_machine(machine, &machine_of(&nes, options)) {
                return Err(other_header(what));
            }
            options = machine.options.clone();
        }
        let start = match &self.start {
            ChallengeStart::Seed(seed) => {
                options.power_on_ram = PowerOnRam::Seeded(*seed);
                StartPoint::PowerOn
            }
            ChallengeStart::Inputs { lead_in, check } => {
                options = play_lead_in(&mut nes, lead_in, *check, wanted)?;
                StartPoint::SaveState(nes.snapshot())
            }
            ChallengeStart::State(blob) => {
                nes.restore(blob).map_err(|e| {
                    // The file holds no version, but the epoch the challenge was made
                    // under. That is not the state's: a kept run of an older challenge
                    // has a state made by the version that raced it.
                    let made = if self.epoch == EMULATION_EPOCH {
                        String::new()
                    } else {
                        format!(
                            " The challenge was made under emulation epoch {}; this one is \
                             {EMULATION_EPOCH}.",
                            self.epoch
                        )
                    };
                    format!(
                        "the challenge starts from a save state this version cannot load ({e}).\
                         {made} Ask for one that starts from a seed, or use the version it was \
                         saved with"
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

/// Where a game is, to start a challenge from: only what has to be read off the
/// console, which the emulation thread waits for. The rest is [`Self::challenge`].
#[derive(Clone, Debug)]
pub struct Here {
    recording: Option<Movie>,
    /// The console has stayed on the recording, so that playing it leads here.
    leads: bool,
    state: Vec<u8>,
    check: u64,
}

impl Here {
    /// Where the game on `nes` is now. `recording` is the one under way, if there is
    /// one, and `leads` whether the console has stayed on it
    /// ([`MovieUi::recording_leads_to`](crate::movie_ui::MovieUi::recording_leads_to)).
    #[must_use]
    pub fn of(nes: &mut Nes, recording: Option<Movie>, leads: bool) -> Self {
        Self {
            recording,
            leads,
            state: nes.snapshot(),
            check: start_hash(nes),
        }
    }

    /// The challenge that starts here, and its start as [`Challenge::start_movie`]
    /// makes it, without playing anything: this machine is there already.
    ///
    /// From power-on the recording becomes the lead-in, so any version can try to
    /// rebuild the start; otherwise the state itself is embedded.
    ///
    /// # Errors
    ///
    /// The recording has something no challenge may have (the module docs' table).
    pub fn challenge(
        self,
        rom: &[u8],
        goal: Option<String>,
        limit_frames: u32,
    ) -> Result<(Challenge, Movie), String> {
        let nes = crate::hdpack_off::console(Nes::from_rom(rom)).map_err(|e| e.to_string())?;
        let sha = *nes.rom_sha256();
        // Before anything about it is a reason to take the state instead: that would be of
        // a game which had them, on a console which has not.
        //
        // This asks the recording and not the console, on purpose. A lead-in is replayed
        // under the options of its recording, so what it was made with would come along. A
        // state brings only what is in the machine: its maker races it on the stock console
        // (`stock` below) like everyone else, so codes or an overclock that are on now are
        // off for all, and what they did to the game before is where it starts for all. A
        // recording with them is refused because it says that they were on; with none there
        // is nothing that does.
        if let Some(what) = self
            .recording
            .as_ref()
            .and_then(|m| not_for_a_challenge(&m.options))
        {
            return Err(format!(
                "this recording was made with {what}, which a challenge may not have; end it, \
                 turn that off, and start again"
            ));
        }
        let lead_in = self.recording.filter(|m| {
            self.leads
                && m.start == StartPoint::PowerOn
                && (1..=MAX_LEAD_IN).contains(&m.len())
                && super::replayable(m).is_ok()
        });
        let stock = HardwareOptions::capture(&nes);
        let mut challenge = Challenge::from_seed(sha, 0, goal, limit_frames);
        let options = if let Some(m) = lead_in {
            challenge.start = ChallengeStart::Inputs {
                lead_in: m.serialize(),
                check: self.check,
            };
            m.options
        } else {
            challenge.start = ChallengeStart::State(self.state.clone());
            challenge.machine = Some(Arc::new(machine_of(&nes, stock.clone())));
            stock
        };
        let mut start = machine_of(&nes, options);
        start.start = StartPoint::SaveState(self.state);
        Ok((challenge, start))
    }
}

/// The machine `nes` is, under `options`.
fn machine_of(nes: &Nes, options: HardwareOptions) -> Movie {
    Movie::new(
        nes.region(),
        *nes.rom_sha256(),
        options,
        Some(BoardDescription::capture(nes)),
        StartPoint::PowerOn,
        Vec::new(),
    )
}

/// The [`Challenge::print`] of the machine that `rom` makes here, at stock options.
///
/// # Errors
///
/// The image does not load.
pub fn machine_print(rom: &[u8]) -> Result<String, String> {
    let nes = crate::hdpack_off::console(Nes::from_rom(rom)).map_err(|e| e.to_string())?;
    Ok(print_of(&nes))
}

/// The first half of the SHA-256 of what [`Challenge::machine`] would be, in hex digits.
/// Half is enough: it tells copies of one game apart, and proves nothing.
fn print_of(nes: &Nes) -> String {
    use sha2::{Digest as _, Sha256};
    let machine = machine_of(nes, HardwareOptions::capture(nes)).serialize();
    hex::encode(&Sha256::digest(machine)[..16])
}

/// Whether `text` can be a [`Challenge::print`].
pub(super) fn valid_print(text: &str) -> bool {
    text.len() == 32 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// What the cartridge header made different in `a` and `b`, if anything. The options
/// are no part of it: a start brings its own.
fn another_machine(a: &Movie, b: &Movie) -> Option<&'static str> {
    if a.region != b.region {
        return Some("region");
    }
    a.board
        .zip(b.board)
        .and_then(|(a, b)| a.first_difference(&b))
}

fn other_header(what: &str) -> String {
    format!(
        "the challenge was made with a copy of this game whose header says something else \
         ({what}), so the two would not run on the same machine; both need the same copy"
    )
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
fn play_lead_in(
    nes: &mut Nes,
    lead_in: &[u8],
    check: u64,
    wanted: &dyn Fn() -> bool,
) -> Result<HardwareOptions, String> {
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
        if !wanted() {
            return Err(NOT_WANTED.to_string());
        }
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

/// Whether `movie` starts as `start` does. A movie from before v3.8.3 does not say which
/// header format its board came from ([`BoardDescription::format`]), and is not taken for
/// another start by that.
#[must_use]
pub fn same_start(movie: &Movie, start: &Movie) -> bool {
    let mut own = start_of(movie);
    let mut start = start_of(start);
    if let (Some(a), Some(b)) = (own.board.as_mut(), start.board.as_mut())
        && (a.format.is_none() || b.format.is_none())
    {
        (a.format, b.format) = (None, None);
    }
    own == start
}

/// A short name for a start: equal when two runs start the same.
///
/// It covers the ROM, the options, the board and the start point, and not the
/// epoch, which is kept beside it, nor the movie format: times are filed under
/// this name, so it must stay the same in every later version. An option added
/// to a later format has to be left out here while it is at its default, and the
/// header's format, which v3.8.3 added to the board, always is.
#[must_use]
pub fn start_key(movie: &Movie) -> String {
    let mut start = start_of(movie);
    start.epoch = 0;
    if let Some(board) = start.board.as_mut() {
        board.format = None;
    }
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
    verify_run_while(rom, challenge, movie, &|| true)
}

/// [`verify_run`], given up within a frame once `wanted` says no.
///
/// # Errors
///
/// As [`verify_run`], or [`NOT_WANTED`].
pub fn verify_run_while(
    rom: &[u8],
    challenge: &Challenge,
    movie: &Movie,
    wanted: &dyn Fn() -> bool,
) -> Result<u32, String> {
    let goal = challenge
        .goal
        .as_deref()
        .ok_or("the challenge has no goal to check")?;
    let start = challenge.start_movie_while(rom, wanted)?;
    if !same_start(movie, &start) {
        if let Some(what) = another_machine(movie, &start) {
            return Err(format!(
                "the run was made with a copy of this game whose header says something else \
                 ({what})"
            ));
        }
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
        if !wanted() {
            return Err(NOT_WANTED.to_string());
        }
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
            ("format = 1", "format = 4", "format 4 is not supported"),
            (
                "format = 1",
                "format = 4\nnew = 1",
                "format 4 is not supported",
            ),
            (
                "format = 1",
                "format = 1\nmachine = \"00\"",
                "needs format = 2",
            ),
            ("r-ABCD2345", "../../etc", "id is malformed"),
            ("0000000000001234", "1234", "16 hex"),
            ("0xH0015=1", "junk", "does not parse"),
            ("limit_frames = 600", "limit_frames = 0", "limit_frames"),
            ("abab", "zzzz", "64 hex"),
            ("format = 1", "format = 1\nstate = \"00\"", "one start"),
            ("seed =", "inputs =", "one start"),
            ("format = 1", "format = 1\nextra = 1", "unknown field"),
            (
                "format = 1",
                "format = 2\nmachine = \"00\"",
                "stock machine",
            ),
        ] {
            assert!(good.contains(from), "{from:?} not in {good}");
            let e = Challenge::from_toml(&good.replacen(from, to, 1)).expect_err(to);
            assert!(e.contains(why), "{to:?}: {e}");
        }
    }

    /// A challenge made here, on the machine the demo makes.
    fn on_a_machine() -> (Vec<u8>, Challenge) {
        let rom = super::super::tests::rom().to_vec();
        let sha = *Nes::from_rom(&rom).expect("loads").rom_sha256();
        let c = Challenge::from_seed(sha, 1, Some("0xH0015=1".into()), 600);
        let c = c.on_this_machine(&rom).expect("loads");
        assert_eq!(Challenge::from_toml(&c.to_toml()), Ok(c.clone()));
        (rom, c)
    }

    /// A file says format 2 when it has what format 1 has not, and only then.
    #[test]
    fn a_challenge_has_the_lowest_format_it_can() {
        let (_, c) = on_a_machine();
        assert!(c.to_toml().starts_with("format = 2\n"));
        let mut plain = c;
        plain.machine = None;
        let text = plain.to_toml();
        assert!(text.starts_with("format = 1\n"));
        let newer = text.replacen("format = 1", "format = 2", 1);
        assert_eq!(Challenge::from_toml(&newer), Ok(plain), "it may do without");
    }

    /// The service's challenges are run on the stock machine, and one that names another
    /// has been changed: it is not opened.
    #[test]
    fn a_challenge_of_the_service_names_no_machine() {
        let (_, mut c) = on_a_machine();
        c.id = Some("r-ABCD2345".into());
        let e = Challenge::from_toml(&c.to_toml()).expect_err("refused");
        assert!(e.contains("online service"), "{e}");
    }

    /// v3.8.3: one of the service says which copy of the game it is for by a print. It
    /// comes back from a file, and a file cannot have one that is not the service's.
    #[test]
    fn a_challenge_of_the_service_keeps_its_print() {
        let (rom, mut c) = on_a_machine();
        c.machine = None;
        c.id = Some("r-ABCD2345".into());
        assert!(c.to_toml().starts_with("format = 1\n"), "one from before");
        c.print = Some(machine_print(&rom).expect("loads"));
        let text = c.to_file().expect("good");
        assert!(text.starts_with("format = 3\n"));
        assert_eq!(Challenge::from_toml(&text), Ok(c.clone()));
        assert!(c.start_movie(&rom).is_ok());

        let mut other = rom;
        other[6] ^= 1; // the mirroring, which the ROM's hash leaves out
        let e = c.start_movie(&other).expect_err("another machine");
        assert!(e.contains("the same copy"), "{e}");
        c.print = None;
        assert!(c.start_movie(&other).is_ok(), "one from before cannot tell");

        for (from, to, why) in [
            ("format = 3", "format = 2", "needs format = 3"),
            ("id = \"r-ABCD2345\"\n", "", "does not belong"),
            ("print = \"", "print = \"0", "does not belong"),
        ] {
            assert!(text.contains(from), "{from}");
            let e = Challenge::from_toml(&text.replacen(from, to, 1)).expect_err(why);
            assert!(e.contains(why), "{e}");
        }
    }

    /// A machine in a file is a console, not help: no codes and no overclock of either
    /// kind. The rest is what two players need alike, and is taken.
    #[test]
    fn a_machine_brings_no_help() {
        type Set = fn(&mut HardwareOptions);
        let with = |set: Set| {
            let (_, mut c) = on_a_machine();
            let mut machine = (**c.machine.as_ref().expect("one")).clone();
            set(&mut machine.options);
            c.machine = Some(Arc::new(machine));
            Challenge::from_toml(&c.to_toml())
        };
        let refused: [(&str, Set); 3] = [
            ("Game Genie", |o| o.genie_codes = vec!["SXIOPO".into()]),
            ("overclock", |o| o.cpu_overclock = 2),
            ("scanlines", |o| o.extra_scanlines = 10),
        ];
        for (what, set) in refused {
            let e = with(set).expect_err(what);
            assert!(e.contains(what), "{e}");
        }
        let (_, c) = on_a_machine();
        let hex = hex::encode(c.machine.as_ref().expect("one").serialize());
        let e = Challenge::from_toml(&c.to_toml().replace(&hex, "00")).expect_err("junk");
        assert!(e.contains("machine is not usable"), "{e}");
        assert!(with(|o| o.four_score = true).is_ok());
        assert!(with(|o| o.dmc_unexpected_reload = true).is_ok());
    }

    /// The table in the module docs has a line for every option and every fact of the
    /// board. One that is new is decided on there first, then named here.
    #[test]
    fn every_option_has_been_decided_on() {
        let (_, c) = on_a_machine();
        let machine = c.machine.expect("one");
        let fields = |debug: String| -> Vec<String> {
            let inner = debug.split_once(" {\n").expect("a struct").1.to_string();
            let own = |l: &&str| l.starts_with("    ") && !l.starts_with("     ");
            let name = |l: &str| l.trim().split_once(':').map(|(n, _)| n.to_string());
            inner.lines().filter(own).filter_map(name).collect()
        };
        let docs = include_str!("challenge.rs")
            .split("# What a check proves")
            .next();
        let docs = docs.expect("the table");
        let options = fields(format!("{:#?}", machine.options));
        assert_eq!(options.len(), 20, "{options:?}");
        for name in options {
            let cell = |l: &&str| l.starts_with("//! | `") && l.contains(&format!("`{name}`"));
            assert_eq!(docs.lines().filter(cell).count(), 1, "{name}");
        }
        let board = fields(format!("{:#?}", machine.board.expect("said")));
        assert_eq!(
            board,
            [
                "mapper_id",
                "submapper",
                "mirroring",
                "console_type",
                "vs_dual_system",
                "prg_ram_size",
                "chr_ram_size",
                "has_battery",
                "has_trainer",
                "prg_rom_len",
                "chr_rom_len",
                "nametable_wiring_bits",
                "format"
            ]
        );
    }

    /// Its size is looked at before it is decoded.
    #[test]
    fn a_machine_of_any_size_is_not_decoded() {
        let (_, c) = on_a_machine();
        let good = c.to_toml();
        let at = good.find("machine = \"").expect("there") + "machine = \"".len();
        let mut big = good;
        big.insert_str(at, &"zz".repeat(1 << 20));
        let e = Challenge::from_toml(&big).expect_err("too large");
        assert!(e.contains("too large"), "{e}");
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
