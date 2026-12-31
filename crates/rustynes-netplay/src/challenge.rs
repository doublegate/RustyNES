//! v3.8.0 (`T-GHOST-RACE`): the client side of the hosted **challenge**
//! service (`services/hosted/src/challenge.ts`).
//!
//! It fetches the daily challenge and shared races, reads and adds to a result
//! board, and downloads a run. Nothing in ghost racing itself depends on this
//! module: a race needs no network, and the desktop calls here only once the
//! player has turned online challenges on.
//!
//! # What an answer is worth
//!
//! Everything the service returns came from strangers. The service cannot
//! replay a run (it has no game), so a listed time is a claim until the caller
//! has downloaded the run and replayed it. Here each answer is bounded
//! ([`crate::hosted::MAX_RESPONSE_BYTES`], [`MAX_RUN_BYTES`]) and every field is validated
//! before it is returned: ids and hashes by shape, names by the same rule the
//! service enforces ([`valid_name`]), so a name is safe to show even from a
//! service that does not enforce it.
//!
//! # When the service is off
//!
//! A refusal ([`ChallengeError::Refused`]) carries the service's code and
//! message. `disabled` is its kill switch; an older deployment without this
//! service answers `not-found`. Both mean "carry on offline".

use std::fmt;
use std::fmt::Write as _;

use crate::hosted::Json;

/// The largest run downloaded or sent, in bytes (the service's limit).
pub const MAX_RUN_BYTES: usize = 256 * 1024;
/// The most console options a run sent to the service may carry.
pub const MAX_OPTIONS_BYTES: usize = 4 * 1024;
/// The most input beyond the controllers a run sent to the service may carry.
pub const MAX_EVENTS_BYTES: usize = 32 * 1024;
/// The longest run a board takes, in frames (the service's limit).
pub const MAX_LIMIT_FRAMES: u32 = 36_000;
/// At most this many results are kept from an answer (the service's limit).
pub const MAX_RESULTS: usize = 50;

/// Today's challenge: the same for everyone, whatever game they play.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Daily {
    /// `d-` and the UTC date.
    pub id: String,
    /// The power-on seed.
    pub seed: u64,
    /// When it stops taking results, Unix seconds.
    pub closes_at: u64,
}

/// What a result board ranks: runs of one ROM to one goal, under one
/// emulation epoch and limit, in one challenge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Board {
    /// The challenge.
    pub id: String,
    /// The ROM's identity hash.
    pub rom: [u8; 32],
    /// The emulation epoch.
    pub epoch: u32,
    /// The goal condition.
    pub goal: String,
    /// The longest run allowed, in frames.
    pub limit: u32,
}

/// A [`Board`] that says which machine its runs are for (v3.8.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineBoard {
    /// The rest of its rules.
    pub board: Board,
    /// The machine it is run on, as the 32 hex digits its maker's program gave. The ROM's
    /// hash leaves the file's header out, and two copies of a game whose headers differ make
    /// two machines. `None` for a race that does not say.
    pub machine: Option<String>,
}

/// What names a result board to the service: a [`Board`], or a [`MachineBoard`].
pub trait BoardRules {
    /// The rules every board has.
    fn board(&self) -> &Board;
    /// The machine, if the board says one.
    fn machine(&self) -> Option<&str> {
        None
    }
}

impl BoardRules for Board {
    fn board(&self) -> &Board {
        self
    }
}

/// What points to a board stands for it, as when these functions took a [`Board`].
macro_rules! board_behind {
    ($($pointer:ty),*) => {$(
        impl<T: BoardRules + ?Sized> BoardRules for $pointer {
            fn board(&self) -> &Board {
                (**self).board()
            }

            fn machine(&self) -> Option<&str> {
                (**self).machine()
            }
        }
    )*};
}
board_behind!(&T, &mut T, Box<T>, std::rc::Rc<T>, std::sync::Arc<T>);

impl BoardRules for MachineBoard {
    fn board(&self) -> &Board {
        &self.board
    }

    fn machine(&self) -> Option<&str> {
        self.machine.as_deref()
    }
}

/// Whether `text` can be [`MachineBoard::machine`].
#[must_use]
pub fn valid_machine(text: &str) -> bool {
    valid_run_id(text)
}

/// A race someone made and shared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedRace {
    /// Its rules.
    pub board: Board,
    /// The power-on seed.
    pub seed: u64,
    /// When it stops taking results, Unix seconds.
    pub closes_at: u64,
}

/// A [`SharedRace`] that says which machine it is for (v3.8.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineRace {
    /// Its rules.
    pub board: MachineBoard,
    /// The power-on seed.
    pub seed: u64,
    /// When it stops taking results, Unix seconds.
    pub closes_at: u64,
}

impl From<MachineRace> for SharedRace {
    /// Without the machine, which a [`SharedRace`] cannot say.
    fn from(race: MachineRace) -> Self {
        Self {
            board: race.board.board,
            seed: race.seed,
            closes_at: race.closes_at,
        }
    }
}

/// One line of a board: a claim, not a checked time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// The run's id, for [`run_url`].
    pub id: String,
    /// The name its sender chose.
    pub name: String,
    /// Its claimed length in frames.
    pub frames: u32,
}

/// Why a request gave nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChallengeError {
    /// The service answered and declined.
    Refused {
        /// The machine-readable code.
        code: String,
        /// The service's explanation.
        message: String,
    },
    /// The answer was not what was asked for.
    Malformed(&'static str),
    /// The request did not complete.
    Transport(String),
}

impl fmt::Display for ChallengeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused { code, message } if message.is_empty() => {
                write!(f, "the challenge service refused ({code})")
            }
            Self::Refused { message, .. } => f.write_str(message),
            Self::Malformed(why) => write!(f, "the challenge service's answer is malformed: {why}"),
            Self::Transport(why) => write!(f, "the challenge service cannot be reached: {why}"),
        }
    }
}

impl std::error::Error for ChallengeError {}

/// A display name the service accepts: 1 to 16 of `A-Z a-z 0-9 _ -` and inner
/// spaces.
#[must_use]
pub fn valid_name(name: &str) -> bool {
    (1..=16).contains(&name.len())
        && name.trim() == name
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b' ' | b'_' | b'-'))
}

/// A challenge id the service gives: `d-` and 8 digits, or `r-` and 8 of
/// `A-Z 2-9`.
#[must_use]
pub fn valid_id(id: &str) -> bool {
    let all = |s: &str, f: fn(u8) -> bool| s.len() == 8 && s.bytes().all(f);
    id.strip_prefix("d-")
        .is_some_and(|d| all(d, |b| b.is_ascii_digit()))
        || id
            .strip_prefix("r-")
            .is_some_and(|r| all(r, |b| b.is_ascii_uppercase() || (b'2'..=b'9').contains(&b)))
}

fn valid_run_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// Percent-encode everything but the unreserved characters (RFC 3986).
fn encode(text: &str) -> String {
    text.bytes().fold(String::new(), |mut s, b| {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            s.push(char::from(b));
        } else {
            let _ = write!(s, "%{b:02X}");
        }
        s
    })
}

/// Today's challenge.
#[must_use]
pub fn daily_url(base: &str) -> String {
    format!("{base}/challenge/daily")
}

/// Where a race is created (`POST`), and its body.
#[must_use]
pub fn create_request(
    base: &str,
    rom: &[u8; 32],
    epoch: u32,
    goal: &str,
    limit: u32,
) -> (String, String) {
    create_machine_request(base, rom, epoch, goal, limit, None)
}

/// [`create_request`] for a race that says its machine ([`MachineBoard::machine`]), as v3.8.3 makes them.
#[must_use]
pub fn create_machine_request(
    base: &str,
    rom: &[u8; 32],
    epoch: u32,
    goal: &str,
    limit: u32,
    machine: Option<&str>,
) -> (String, String) {
    // The caller has checked the goal's grammar; this only keeps the JSON whole
    // whatever it is given.
    let goal = goal.chars().fold(String::new(), |mut s, c| {
        match c {
            '"' | '\\' => s.extend(['\\', c]),
            c if c.is_control() => {
                let _ = write!(s, "\\u{:04x}", u32::from(c));
            }
            c => s.push(c),
        }
        s
    });
    let machine = machine
        .filter(|m| valid_machine(m))
        .map_or_else(String::new, |m| format!(r#","machine":"{m}""#));
    let body = format!(
        r#"{{"rom":"{}","epoch":{epoch},"goal":"{goal}","limit":{limit}{machine}}}"#,
        hex(rom)
    );
    (format!("{base}/challenge/races"), body)
}

/// A shared race, or `None` for a malformed id.
#[must_use]
pub fn race_url(base: &str, id: &str) -> Option<String> {
    valid_id(id).then(|| format!("{base}/challenge/races/{id}"))
}

/// A result board.
#[must_use]
pub fn board_url(base: &str, b: &impl BoardRules) -> String {
    let machine = b.machine().map(encode);
    let b = b.board();
    format!(
        "{base}/challenge/results?id={}&rom={}&epoch={}&limit={}&goal={}{}",
        encode(&b.id),
        hex(&b.rom),
        b.epoch,
        b.limit,
        encode(&b.goal),
        machine.map_or_else(String::new, |m| format!("&machine={m}"))
    )
}

/// Where a run is sent (`POST`, the `.rnm` as the body).
#[must_use]
pub fn submit_url(base: &str, b: &impl BoardRules, name: &str, frames: u32) -> String {
    format!(
        "{}&name={}&frames={frames}",
        board_url(base, b),
        encode(name)
    )
}

/// One result's run, or `None` for a malformed id.
#[must_use]
pub fn run_url(base: &str, id: &str) -> Option<String> {
    valid_run_id(id).then(|| format!("{base}/challenge/movies/{id}"))
}

/// A parsed answer's fields.
struct Fields(Vec<(String, Json)>);

impl Fields {
    fn parse(body: &str) -> Result<Self, ChallengeError> {
        let Some(Json::Obj(fields)) = Json::parse(body) else {
            return Err(ChallengeError::Malformed("not an object"));
        };
        let fields = Self(fields);
        if let Some(code) = fields.text("error") {
            let clean =
                |t: &str, n| -> String { t.chars().filter(|c| !c.is_control()).take(n).collect() };
            return Err(ChallengeError::Refused {
                code: clean(code, 64),
                message: clean(fields.text("message").unwrap_or_default(), 256),
            });
        }
        Ok(fields)
    }

    fn get(&self, key: &str) -> Option<&Json> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    fn text(&self, key: &str) -> Option<&str> {
        match self.get(key) {
            Some(Json::Str(s)) => Some(s),
            _ => None,
        }
    }

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // range-checked
    fn int(&self, key: &str) -> Option<u64> {
        match self.get(key) {
            Some(Json::Num(n)) if *n >= 0.0 && n.fract() == 0.0 && *n < 1e15 => Some(*n as u64),
            _ => None,
        }
    }

    /// The id, of the kind that starts with `prefix`.
    fn id(&self, prefix: &str) -> Result<String, ChallengeError> {
        self.text("id")
            .filter(|id| valid_id(id) && id.starts_with(prefix))
            .map(str::to_string)
            .ok_or(ChallengeError::Malformed("no id"))
    }

    fn seed(&self) -> Result<u64, ChallengeError> {
        self.text("seed")
            .filter(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            .and_then(|s| u64::from_str_radix(s, 16).ok())
            .ok_or(ChallengeError::Malformed("no seed"))
    }

    fn closes_at(&self) -> Result<u64, ChallengeError> {
        self.int("closesAt")
            .ok_or(ChallengeError::Malformed("no closing time"))
    }
}

/// Parse the daily challenge.
///
/// # Errors
///
/// The service's refusal, or a malformed answer.
pub fn parse_daily(body: &str) -> Result<Daily, ChallengeError> {
    let f = Fields::parse(body)?;
    Ok(Daily {
        id: f.id("d-")?,
        seed: f.seed()?,
        closes_at: f.closes_at()?,
    })
}

/// Parse the answer to a sent run: its id.
///
/// # Errors
///
/// The service's refusal, or a malformed answer.
pub fn parse_created(body: &str) -> Result<String, ChallengeError> {
    let f = Fields::parse(body)?;
    f.text("id")
        .filter(|id| valid_run_id(id))
        .map(str::to_string)
        .ok_or(ChallengeError::Malformed("no id"))
}

/// Parse the seed of the challenge a board belongs to, from the same answer as
/// [`parse_board`].
///
/// # Errors
///
/// The service's refusal, or a malformed answer.
pub fn parse_board_seed(body: &str) -> Result<u64, ChallengeError> {
    Fields::parse(body)?.seed()
}

/// Why the service would refuse the recording `run` for its size, if it would.
/// The limits are those of `checkMovie` in `services/hosted/src/challenge.ts`.
#[must_use]
pub fn over_limit(run: &[u8]) -> Option<String> {
    /// The fixed header, up to the first length: "On-wire layout" in `movie.rs`.
    const HEADER: usize = 53;
    let int = |at: usize| -> Option<usize> {
        let b = run.get(at..at.checked_add(4)?)?;
        usize::try_from(u32::from_le_bytes(b.try_into().ok()?)).ok()
    };
    let options = int(HEADER)?;
    let frames = int(48)?;
    let events = int(frames
        .checked_mul(5)?
        .checked_add(options)?
        .checked_add(HEADER + 4)?)?;
    [
        ("console options", options, MAX_OPTIONS_BYTES),
        (
            "input beyond the controllers (a light gun's aim, for one)",
            events,
            MAX_EVENTS_BYTES,
        ),
    ]
    .into_iter()
    .find(|(_, size, limit)| size > limit)
    .map(|(what, size, limit)| {
        format!(
            "the run holds {} KiB of {what}, and online challenges take up to {} KiB; it can \
             still be raced and given to others as a file",
            size.div_ceil(1024),
            limit / 1024
        )
    })
}

/// Parse a shared race. The goal's grammar is the caller's to check.
///
/// # Errors
///
/// The service's refusal, or a malformed answer.
pub fn parse_race(body: &str) -> Result<SharedRace, ChallengeError> {
    parse_machine_race(body).map(Into::into)
}

/// [`parse_race`], with the machine the race is for.
///
/// # Errors
///
/// As there; also a machine that is none.
pub fn parse_machine_race(body: &str) -> Result<MachineRace, ChallengeError> {
    let f = Fields::parse(body)?;
    let mut rom = [0u8; 32];
    let text = f
        .text("rom")
        .filter(|r| r.len() == 64 && r.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or(ChallengeError::Malformed("no ROM"))?;
    for (i, out) in rom.iter_mut().enumerate() {
        *out = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16)
            .map_err(|_| ChallengeError::Malformed("no ROM"))?;
    }
    let small = |key| f.int(key).and_then(|n| u32::try_from(n).ok());
    let board = Board {
        id: f.id("r-")?,
        rom,
        epoch: small("epoch").ok_or(ChallengeError::Malformed("no epoch"))?,
        goal: f
            .text("goal")
            .filter(|g| (1..=256).contains(&g.len()) && g.bytes().all(|b| b.is_ascii_graphic()))
            .ok_or(ChallengeError::Malformed("no goal"))?
            .to_string(),
        limit: small("limit")
            .filter(|l| (1..=MAX_LIMIT_FRAMES).contains(l))
            .ok_or(ChallengeError::Malformed("no limit"))?,
    };
    Ok(MachineRace {
        board: MachineBoard {
            board,
            // One that is there and is none is not left out: the race would then seem
            // to be for any machine.
            machine: match f.get("machine") {
                None => None,
                Some(Json::Str(m)) if valid_machine(m) => Some(m.clone()),
                Some(_) => return Err(ChallengeError::Malformed("no machine")),
            },
        },
        seed: f.seed()?,
        closes_at: f.closes_at()?,
    })
}

/// Parse a result board. A line that is not well formed is dropped.
///
/// # Errors
///
/// The service's refusal, or a malformed answer.
pub fn parse_board(body: &str) -> Result<Vec<Entry>, ChallengeError> {
    let f = Fields::parse(body)?;
    let Some(Json::Arr(list)) = f.get("results") else {
        return Err(ChallengeError::Malformed("no results"));
    };
    Ok(list
        .iter()
        .take(MAX_RESULTS)
        .filter_map(|e| {
            let Json::Obj(fields) = e else { return None };
            let e = Fields(fields.clone());
            Some(Entry {
                id: e.text("id").filter(|i| valid_run_id(i))?.to_string(),
                name: e.text("name").filter(|n| valid_name(n))?.to_string(),
                frames: u32::try_from(e.int("frames")?)
                    .ok()
                    .filter(|f| (1..=MAX_LIMIT_FRAMES).contains(f))?,
            })
        })
        .collect())
}

/// The refusal in `body`, or "unexpected" if there is none.
#[cfg(all(not(target_arch = "wasm32"), feature = "netplay-client"))]
fn refusal(body: &str) -> Result<(), ChallengeError> {
    Fields::parse(body).and(Err(ChallengeError::Malformed("an unexpected answer")))
}

#[cfg(all(not(target_arch = "wasm32"), feature = "netplay-client"))]
mod fetch {
    use std::time::Duration;

    use super::{
        BoardRules, ChallengeError, Daily, Entry, MAX_RUN_BYTES, MachineRace, SharedRace,
        board_url, create_machine_request, daily_url, parse_board, parse_board_seed, parse_created,
        parse_daily, parse_machine_race, race_url, run_url, submit_url,
    };
    use crate::hosted::MAX_RESPONSE_BYTES;

    /// One blocking exchange: the status and up to `limit` bytes of answer.
    fn exchange(
        url: &str,
        post: Option<(&str, &[u8])>,
        timeout: Duration,
        limit: usize,
    ) -> Result<(u16, Vec<u8>), ChallengeError> {
        let transport = |e: ureq::Error| ChallengeError::Transport(e.to_string());
        let agent = crate::hosted::hosted_agent(timeout);
        let mut resp = match post {
            None => agent.get(url).call(),
            Some((kind, body)) => agent.post(url).content_type(kind).send(body),
        }
        .map_err(transport)?;
        let status = resp.status().as_u16();
        let body = resp
            .body_mut()
            .with_config()
            .limit(limit as u64)
            .read_to_vec()
            .map_err(transport)?;
        Ok((status, body))
    }

    fn text(
        url: &str,
        post: Option<(&str, &[u8])>,
        timeout: Duration,
    ) -> Result<String, ChallengeError> {
        let (status, body) = exchange(url, post, timeout, MAX_RESPONSE_BYTES)?;
        let body = String::from_utf8(body).map_err(|_| ChallengeError::Malformed("not text"))?;
        // A refusal says why in the body, which the parsers read. Any other
        // answer that is not a success is not the service's.
        if !(200..300).contains(&status) {
            super::refusal(&body)?;
        }
        Ok(body)
    }

    /// Fetch today's challenge (blocking).
    ///
    /// # Errors
    ///
    /// See [`ChallengeError`].
    pub fn fetch_daily(base: &str, timeout: Duration) -> Result<Daily, ChallengeError> {
        parse_daily(&text(&daily_url(base), None, timeout)?)
    }

    /// Fetch a shared race (blocking).
    ///
    /// # Errors
    ///
    /// See [`ChallengeError`].
    pub fn fetch_race(
        base: &str,
        id: &str,
        timeout: Duration,
    ) -> Result<SharedRace, ChallengeError> {
        fetch_machine_race(base, id, timeout).map(Into::into)
    }

    /// [`fetch_race`], with the machine the race is for.
    ///
    /// # Errors
    ///
    /// See [`ChallengeError`].
    pub fn fetch_machine_race(
        base: &str,
        id: &str,
        timeout: Duration,
    ) -> Result<MachineRace, ChallengeError> {
        let url = race_url(base, id).ok_or(ChallengeError::Malformed("not a race id"))?;
        let race = parse_machine_race(&text(&url, None, timeout)?)?;
        if race.board.board.id == id {
            Ok(race)
        } else {
            Err(ChallengeError::Malformed("a different race"))
        }
    }

    /// Fetch the seed of the challenge a board belongs to (blocking).
    ///
    /// # Errors
    ///
    /// See [`ChallengeError`].
    pub fn fetch_board_seed(
        base: &str,
        board: &impl BoardRules,
        timeout: Duration,
    ) -> Result<u64, ChallengeError> {
        parse_board_seed(&text(&board_url(base, board), None, timeout)?)
    }

    /// Create a race, which comes back with its seed (blocking).
    ///
    /// # Errors
    ///
    /// See [`ChallengeError`].
    pub fn create_race(
        base: &str,
        rom: &[u8; 32],
        epoch: u32,
        goal: &str,
        limit: u32,
        timeout: Duration,
    ) -> Result<SharedRace, ChallengeError> {
        create_machine_race(base, rom, epoch, goal, limit, None, timeout).map(Into::into)
    }

    /// [`create_race`] for a race that says its machine.
    ///
    /// # Errors
    ///
    /// See [`ChallengeError`].
    pub fn create_machine_race(
        base: &str,
        rom: &[u8; 32],
        epoch: u32,
        goal: &str,
        limit: u32,
        machine: Option<&str>,
        timeout: Duration,
    ) -> Result<MachineRace, ChallengeError> {
        let (url, body) = create_machine_request(base, rom, epoch, goal, limit, machine);
        let post = Some(("application/json", body.as_bytes()));
        let race = parse_machine_race(&text(&url, post, timeout)?)?;
        // A service from before v3.8.3 keeps no machine and says none.
        let said = race.board.machine();
        let same = said.is_none() || said == machine;
        let b = &race.board.board;
        if same && (&b.rom, b.epoch, b.goal.as_str(), b.limit) == (rom, epoch, goal, limit) {
            Ok(race)
        } else {
            Err(ChallengeError::Malformed("a different race"))
        }
    }

    /// Fetch a result board (blocking).
    ///
    /// # Errors
    ///
    /// See [`ChallengeError`].
    pub fn fetch_board(
        base: &str,
        board: &impl BoardRules,
        timeout: Duration,
    ) -> Result<Vec<Entry>, ChallengeError> {
        parse_board(&text(&board_url(base, board), None, timeout)?)
    }

    /// Send a run (blocking).
    ///
    /// # Errors
    ///
    /// See [`ChallengeError`].
    pub fn submit_run(
        base: &str,
        board: &impl BoardRules,
        name: &str,
        frames: u32,
        run: &[u8],
        timeout: Duration,
    ) -> Result<String, ChallengeError> {
        let post = Some(("application/octet-stream", run));
        parse_created(&text(
            &submit_url(base, board, name, frames),
            post,
            timeout,
        )?)
    }

    /// Download one result's run, unparsed (blocking).
    ///
    /// # Errors
    ///
    /// See [`ChallengeError`].
    pub fn fetch_run(base: &str, id: &str, timeout: Duration) -> Result<Vec<u8>, ChallengeError> {
        let url = run_url(base, id).ok_or(ChallengeError::Malformed("not a run id"))?;
        let (status, body) = exchange(&url, None, timeout, MAX_RUN_BYTES)?;
        if status == 200 {
            return Ok(body);
        }
        super::refusal(&String::from_utf8_lossy(&body)).map(|()| body)
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "netplay-client"))]
pub use fetch::{
    create_machine_race, create_race, fetch_board, fetch_board_seed, fetch_daily,
    fetch_machine_race, fetch_race, fetch_run, submit_run,
};

#[cfg(test)]
mod tests {
    use super::*;

    fn board() -> Board {
        Board {
            id: "r-ABCD2345".into(),
            rom: [0xAB; 32],
            epoch: 13,
            goal: "0xH0015=1_d0xH0015!=1".into(),
            limit: 3600,
        }
    }

    /// The machine is asked for, sent and read where there is one, and nowhere else: a
    /// race from before v3.8.3 has none.
    #[test]
    fn a_board_says_its_machine() {
        let mut b = MachineBoard {
            board: board(),
            machine: None,
        };
        assert_eq!(board_url("https://h", &b), board_url("https://h", &b.board));
        assert!(!board_url("https://h", &b).contains("machine"));
        // Behind a pointer, as every caller of v3.8.2 may have it.
        let url = board_url("https://h", &b.board);
        assert_eq!(board_url("https://h", &Box::new(board())), url);
        assert_eq!(board_url("https://h", &std::sync::Arc::new(board())), url);
        assert_eq!(board_url("https://h", &&mut board()), url);
        assert_eq!(board_url("https://h", &&board()), url);
        let print = "0f".repeat(16);
        b.machine = Some(print.clone());
        let url = board_url("https://h", &b);
        assert!(url.ends_with(&format!("&machine={print}")));
        assert_eq!(board_url("https://h", &&b), url);
        assert_eq!(board_url("https://h", &Box::new(b.clone())), url);
        assert_eq!(board_url("https://h", &std::rc::Rc::new(b.clone())), url);
        assert_eq!(board_url("https://h", &std::sync::Arc::new(b.clone())), url);
        assert!(submit_url("https://h", &b, "Ada", 9).contains(&format!("&machine={print}&")));
        let body = |m| create_machine_request("https://h", &b.board.rom, 13, "x", 60, m).1;
        let without = create_request("https://h", &b.board.rom, 13, "x", 60).1;
        assert_eq!(without, body(None));
        assert!(body(Some(&print)).ends_with(&format!(r#","machine":"{print}"}}"#)));
        assert!(!body(None).contains("machine"));
        assert!(
            !body(Some("\"")).contains("machine"),
            "nothing but a print goes in"
        );

        let race = |machine: &str| {
            parse_machine_race(&format!(
                r#"{{"id":"r-ABCD2345","seed":"0000000000000007","rom":"{}","epoch":13,"goal":"x","limit":600,"closesAt":5{machine}}}"#,
                "ab".repeat(32)
            ))
        };
        assert_eq!(race("").expect("old").board.machine, None);
        let said = race(&format!(r#","machine":"{print}""#)).expect("new");
        assert_eq!(said.board.machine, Some(print));
        for bad in ["\"\"", "\"0F\"", "7", "null"] {
            assert!(race(&format!(r#","machine":{bad}"#)).is_err(), "{bad}");
        }
    }

    /// The answers `services/hosted/test/challenge.test.ts` pins.
    #[test]
    fn the_services_answers_parse() {
        assert_eq!(
            parse_daily(r#"{"id":"d-20261218","seed":"00ff00ff00ff00ff","closesAt":1797642000}"#),
            Ok(Daily {
                id: "d-20261218".into(),
                seed: 0x00ff_00ff_00ff_00ff,
                closes_at: 1_797_642_000
            })
        );
        let race = format!(
            r#"{{"id":"r-ABCD2345","seed":"0000000000000001","rom":"{}","epoch":13,"goal":"0xH0015=1_d0xH0015!=1","limit":3600,"closesAt":5}}"#,
            "ab".repeat(32)
        );
        assert_eq!(
            parse_race(&race),
            Ok(SharedRace {
                board: board(),
                seed: 1,
                closes_at: 5
            })
        );
        // A sign is not a digit, though `from_str_radix` takes one.
        assert!(parse_race(&race.replacen("abab", "+bab", 1)).is_err());
        let run = "0f".repeat(16);
        let list = format!(
            r#"{{"verified":false,"seed":"0000000000000001","closesAt":5,"results":[{{"id":"{run}","name":"Ada L","frames":90}}]}}"#
        );
        assert_eq!(
            parse_board(&list),
            Ok(vec![Entry {
                id: run.clone(),
                name: "Ada L".into(),
                frames: 90
            }])
        );
        assert_eq!(parse_board_seed(&list), Ok(1));
        assert_eq!(parse_created(&format!(r#"{{"id":"{run}"}}"#)), Ok(run));
    }

    /// The client's limits are the service's, and are found where it looks.
    #[test]
    fn a_run_too_large_for_the_service_is_known_before_it_is_sent() {
        let service = include_str!("../../../services/hosted/src/challenge.ts");
        assert!(service.contains("const MAX_OPTIONS = 4 * 1024;"));
        assert!(service.contains("const MAX_EVENTS = 32 * 1024;"));
        let run = |options: u32, events: u32| {
            let mut b = vec![0u8; 48];
            b.extend(2u32.to_le_bytes());
            b.push(5);
            b.extend(options.to_le_bytes());
            b.resize(b.len() + options as usize + 2 * 5, 0);
            b.extend(events.to_le_bytes());
            b.resize(b.len() + events as usize + 4, 0);
            b
        };
        assert_eq!(over_limit(&run(4096, 32 * 1024)), None);
        assert!(
            over_limit(&run(4097, 0))
                .expect("refused")
                .contains("options")
        );
        let why = over_limit(&run(10, 32 * 1024 + 1)).expect("refused");
        assert!(why.contains("33 KiB") && why.contains("32 KiB"), "{why}");
        // What is not a run is the service's to refuse.
        assert_eq!(over_limit(b"junk"), None);
    }

    #[test]
    fn a_refusal_keeps_its_code_and_says_why() {
        let off = r#"{"error":"disabled","message":"Online challenges are\u0007 switched off."}"#;
        let e = parse_daily(off).expect_err("refused");
        assert_eq!(e.to_string(), "Online challenges are switched off.");
        assert!(matches!(&e, ChallengeError::Refused { code, .. } if code == "disabled"));
        // A deployment from before this service.
        let old = parse_board(r#"{"error":"not-found"}"#).expect_err("refused");
        assert_eq!(old.to_string(), "the challenge service refused (not-found)");
    }

    #[test]
    fn malformed_answers_are_refused_and_bad_lines_dropped() {
        for body in [
            "",
            "[]",
            "<html>",
            r#"{"id":"d-2026121","seed":"00ff00ff00ff00ff","closesAt":1}"#,
            r#"{"id":"d-20261218","seed":"xyz","closesAt":1}"#,
            r#"{"id":"d-20261218","seed":"00ff00ff00ff00ff","closesAt":-1}"#,
            r#"{"id":"d-20261218","seed":"+0ff00ff00ff00ff","closesAt":1}"#,
        ] {
            assert!(
                matches!(parse_daily(body), Err(ChallengeError::Malformed(_))),
                "{body}"
            );
        }
        let id = "0f".repeat(16);
        let list = format!(
            r#"{{"results":[{{"id":"{id}","name":"<b>x</b>","frames":1}},{{"id":"../x","name":"A","frames":1}},{{"id":"{id}","name":"A","frames":1.5}},{{"id":"{id}","name":"A","frames":0}},{{"id":"{id}","name":"A","frames":36001}},7,{{"id":"{id}","name":"Ok","frames":2}}]}}"#
        );
        let names: Vec<String> = parse_board(&list)
            .expect("a list")
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, ["Ok"]);
    }

    #[test]
    fn names_follow_the_services_rule() {
        for ok in ["A", "Ada", "a b", "x_-9", "1234567890123456"] {
            assert!(valid_name(ok), "{ok}");
        }
        for bad in [
            "",
            " a",
            "a ",
            "12345678901234567",
            "<b>",
            "a\nb",
            "a\u{202e}b",
            "é",
        ] {
            assert!(!valid_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn urls_encode_what_they_carry() {
        let b = board();
        let url = submit_url("https://h", &b, "Ada L", 90);
        assert!(url.starts_with("https://h/challenge/results?id=r-ABCD2345&rom=abab"));
        assert!(url.contains("&goal=0xH0015%3D1_d0xH0015%21%3D1&"), "{url}");
        assert!(url.ends_with("&name=Ada%20L&frames=90"), "{url}");
        assert_eq!(race_url("https://h", "r-../../x"), None);
        assert_eq!(run_url("https://h", "nope"), None);
        let (_, body) = create_request("https://h", &b.rom, 13, "a\"b\\", 60);
        assert!(body.contains(r#""goal":"a\"b\\""#), "{body}");
        assert!(Json::parse(&body).is_some());
    }
}
