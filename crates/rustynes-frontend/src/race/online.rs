// SPDX-License-Identifier: GPL-3.0-or-later
//! Online challenges: the daily challenge, shared races and their result
//! boards (`T-GHOST-RACE`, the `race-online` feature).
//!
//! Every function here blocks on the network or replays a run, so the app calls
//! them on a worker thread, and only after the player has turned online
//! challenges on. What they return is an ordinary [`Challenge`] or
//! [`GhostRun`]; from there the race is the local one.
//!
//! # A listed time is a claim
//!
//! The service has no copy of any game, so it lists what it is sent.
//! [`checked_run`] is the check: download the run, replay it on the player's
//! own ROM, and compare the time. [`submit`] makes the same check before it
//! sends, so an honest client never sends a run others will reject. Both need
//! the run, the challenge and this version to share one emulation epoch.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rustynes_core::{EMULATION_EPOCH, Movie};
use rustynes_netplay::challenge::{self as service, Board, Entry, MachineBoard};

use super::challenge::{Challenge, ChallengeStart, verify_run_while};
use super::map::{check_goal, check_limit};
use super::{GhostRun, RaceEnd, RaceResult};

/// How long one request may take.
const TIMEOUT: Duration = Duration::from_secs(15);

fn from_service(
    MachineBoard { board, machine }: MachineBoard,
    seed: u64,
    closes_at: u64,
    rom_sha256: &[u8; 32],
) -> Result<Challenge, String> {
    if board.rom != *rom_sha256 {
        return Err("that race is for a different ROM".to_string());
    }
    if board.epoch != EMULATION_EPOCH {
        return Err(
            "that race was made by a version of RustyNES that emulates differently; \
             its board takes results from that version only"
                .to_string(),
        );
    }
    check_goal(&board.goal)?;
    check_limit(board.limit)?;
    Ok(Challenge {
        id: Some(board.id),
        rom_sha256: board.rom,
        epoch: board.epoch,
        start: ChallengeStart::Seed(seed),
        goal: Some(board.goal),
        limit_frames: board.limit,
        closes_at: Some(closes_at),
        machine: None,
        print: machine,
    })
}

/// The board a challenge's results belong to.
fn board_of(c: &Challenge) -> Result<MachineBoard, String> {
    // Everybody else checks a run on the stock machine.
    if c.machine.is_some() {
        return Err("this challenge has a machine of its own, so it has no board".to_string());
    }
    let (Some(id), Some(goal), ChallengeStart::Seed(_)) = (&c.id, &c.goal, &c.start) else {
        return Err("this challenge did not come from the service, so it has no board".to_string());
    };
    if c.epoch != EMULATION_EPOCH {
        return Err(
            "this challenge's board takes results only from the version of RustyNES it was \
             made with; you can still race it"
                .to_string(),
        );
    }
    Ok(MachineBoard {
        board: Board {
            id: id.clone(),
            rom: c.rom_sha256,
            epoch: c.epoch,
            goal: goal.clone(),
            limit: c.limit_frames,
        },
        machine: c.print.clone(),
    })
}

/// What a job says that the player ended by turning the service off.
pub const TURNED_OFF: &str = "Online challenges were turned off";

/// Whether `generation` still is what it is now. The app raises it each time the
/// player turns the service off, so turning it on again revives nothing.
pub fn while_unchanged(generation: &Arc<AtomicU64>) -> impl Fn() -> bool + Send + 'static {
    let generation = Arc::clone(generation);
    let began = generation.load(Ordering::Acquire);
    move || generation.load(Ordering::Acquire) == began
}

/// Today's challenge, for the loaded game and `goal`, on the machine of `print`
/// ([`super::challenge::machine_print`]): the daily has a board for each.
///
/// # Errors
///
/// The reason, in words.
pub fn daily(
    base: &str,
    rom: &[u8; 32],
    print: String,
    goal: &str,
    limit: u32,
) -> Result<Challenge, String> {
    let limit = limit.min(service::MAX_LIMIT_FRAMES);
    check_goal(goal)?;
    check_limit(limit)?;
    let d = service::fetch_daily(base, TIMEOUT).map_err(|e| e.to_string())?;
    let board = Board {
        id: d.id,
        rom: *rom,
        epoch: EMULATION_EPOCH,
        goal: goal.to_string(),
        limit,
    };
    let board = MachineBoard {
        board,
        machine: Some(print),
    };
    from_service(board, d.seed, d.closes_at, rom)
}

/// Create a race others can join by its id, for the machine of `print`. Somebody whose
/// copy of the game makes another one is told so when they join, before the start.
///
/// # Errors
///
/// The reason, in words.
pub fn create(
    base: &str,
    rom: &[u8; 32],
    print: &str,
    goal: &str,
    limit: u32,
) -> Result<Challenge, String> {
    let limit = limit.min(service::MAX_LIMIT_FRAMES);
    check_goal(goal)?;
    check_limit(limit)?;
    let print = Some(print);
    let r = service::create_machine_race(base, rom, EMULATION_EPOCH, goal, limit, print, TIMEOUT)
        .map_err(|e| e.to_string())?;
    from_service(r.board, r.seed, r.closes_at, rom)
}

/// Join a race by its id.
///
/// # Errors
///
/// The reason, in words.
pub fn join(base: &str, rom: &[u8; 32], id: &str) -> Result<Challenge, String> {
    let r = service::fetch_machine_race(base, id.trim(), TIMEOUT).map_err(|e| e.to_string())?;
    from_service(r.board, r.seed, r.closes_at, rom)
}

/// One line of a board, and what came of checking it.
pub type Row = (Entry, Option<Result<GhostRun, String>>);

/// The results claimed for one board.
///
/// They are shown and used only for a challenge of that same board. Every daily challenge of one day has the same id and seed,
/// so the id alone would show one goal's times, and let its checked runs count,
/// under another.
#[derive(Clone, Debug)]
pub struct Results {
    of: MachineBoard,
    /// Which start the runs were checked from. The service's key leaves it out, for it
    /// has one seed for an id; a challenge file that was changed has another.
    seed: u64,
    rows: Vec<Row>,
}

impl Results {
    /// The lines, or none if `c` is of another board.
    #[must_use]
    pub fn rows(&self, c: Option<&Challenge>) -> &[Row] {
        let same = |c: &Challenge| {
            c.start == ChallengeStart::Seed(self.seed)
                && board_of(c).is_ok_and(|board| board == self.of)
        };
        if c.is_some_and(same) { &self.rows } else { &[] }
    }

    /// Note what came of checking line `row` for `c`; ignored if `c` is of
    /// another board.
    pub fn checked(&mut self, c: &Challenge, row: usize, run: Result<GhostRun, String>) {
        if !self.rows(Some(c)).is_empty()
            && let Some(r) = self.rows.get_mut(row)
        {
            r.1 = Some(run);
        }
    }
}

/// The results claimed for a challenge, fastest first.
///
/// # Errors
///
/// The reason, in words.
pub fn board(base: &str, c: &Challenge) -> Result<Results, String> {
    let of = board_of(c)?;
    let ChallengeStart::Seed(seed) = c.start else {
        return Err("this challenge has no seed, so it has no board".to_string());
    };
    let list = service::fetch_board(base, &of, TIMEOUT).map_err(|e| e.to_string())?;
    Ok(Results {
        of,
        seed,
        rows: list.into_iter().map(|e| (e, None)).collect(),
    })
}

/// Download a result's run and replay it on `rom`.
///
/// `Ok` means the run reaches the goal in exactly the time it claims. `allowed`
/// is asked between the download and the replay, so that a player who turns the
/// service off while the run comes in does not wait for a replay whose result is
/// thrown away.
///
/// # Errors
///
/// The reason it does not count, in words.
pub fn checked_run(
    base: &str,
    rom: &[u8],
    c: &Challenge,
    e: &Entry,
    allowed: &dyn Fn() -> bool,
) -> Result<GhostRun, String> {
    board_of(c)?;
    let bytes = service::fetch_run(base, &e.id, TIMEOUT).map_err(|e| e.to_string())?;
    if !allowed() {
        return Err(TURNED_OFF.to_string());
    }
    let movie = Movie::deserialize(&bytes).map_err(|e| e.to_string())?;
    let frames = verify_run_while(rom, c, &movie, allowed)?;
    if frames != e.frames {
        return Err(format!(
            "the run takes {frames} frames, not the {} it claims",
            e.frames
        ));
    }
    Ok(GhostRun {
        movie: Arc::new(movie),
        record: None,
    })
}

/// Check a finished run as others will, then send it.
///
/// # Errors
///
/// The reason it was not sent, in words.
pub fn submit(
    base: &str,
    rom: &[u8],
    name: &str,
    result: &RaceResult,
    allowed: &dyn Fn() -> bool,
) -> Result<(), String> {
    // The check takes a while, and the player can turn the service off meanwhile.
    let still_on = || {
        if allowed() {
            Ok(())
        } else {
            Err(TURNED_OFF.to_string())
        }
    };
    still_on()?;
    if !service::valid_name(name) {
        return Err(
            "choose a display name first: 1 to 16 letters, digits, spaces, _ and -".to_string(),
        );
    }
    let c = result
        .setup
        .challenge
        .as_ref()
        .ok_or("that run was not of a challenge")?;
    if result.end != RaceEnd::Finished {
        return Err("that run did not reach the goal".to_string());
    }
    let board = board_of(c)?;
    let mut movie = (*result.movie).clone();
    // Others check by replaying, so the attestation would only add bytes.
    movie.attestation = None;
    let run = movie.serialize();
    if let Some(why) = service::over_limit(&run) {
        return Err(why);
    }
    let frames = verify_run_while(rom, c, &movie, allowed)?;
    // A challenge file can have been edited. A run from another seed would stand
    // on the board and be rejected by everyone who checks it.
    still_on()?;
    let seed = service::fetch_board_seed(base, &board, TIMEOUT).map_err(|e| e.to_string())?;
    if c.start != ChallengeStart::Seed(seed) {
        return Err(
            "this challenge file starts from a different seed than the service's challenge of \
             that id, so the run was not sent"
                .to_string(),
        );
    }
    still_on()?;
    service::submit_run(base, &board, name, frames, &run, TIMEOUT)
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use std::io::{Read as _, Write as _};
    use std::net::TcpListener;

    use super::super::tests::{challenge_run, rom, run_challenge, sha};
    use super::*;

    /// Answer each of `answers` once, in order, on a local port; the requests'
    /// first lines come back when the thread ends. Nothing leaves the machine.
    fn serve(answers: Vec<(u16, Vec<u8>)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("binds");
        let base = format!("http://{}", listener.local_addr().expect("bound"));
        let server = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for (status, body) in answers {
                let (mut s, _) = listener.accept().expect("a request");
                s.set_read_timeout(Some(Duration::from_secs(5)))
                    .expect("timeout");
                let mut req = Vec::new();
                let mut buf = [0u8; 4096];
                // Head, then the declared body; bounded by the read timeout.
                loop {
                    let n = s.read(&mut buf).expect("reads");
                    req.extend_from_slice(&buf[..n]);
                    let Some(end) = req.windows(4).position(|w| w == b"\r\n\r\n") else {
                        assert!(n > 0, "closed early");
                        continue;
                    };
                    let head = String::from_utf8_lossy(&req[..end]).to_lowercase();
                    let len = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length: "))
                        .map_or(0, |l| l.trim().parse::<usize>().expect("a length"));
                    if req.len() >= end + 4 + len {
                        break;
                    }
                }
                let line = req.split(|&b| b == b'\r').next().unwrap_or_default();
                seen.push(String::from_utf8_lossy(line).into_owned());
                write!(
                    s,
                    "HTTP/1.1 {status} x\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .and_then(|()| s.write_all(&body))
                .expect("writes");
            }
            seen
        });
        (base, server)
    }

    fn print() -> String {
        super::super::challenge::machine_print(&rom()).expect("loads")
    }

    /// `T-RACE-ONLINE-MACHINE`: a race says which copy of the game it is for, and its
    /// board is asked for by that. One from before says nothing and runs as it did.
    #[test]
    fn a_race_is_for_one_machine() {
        let race = |machine: &str| {
            format!(
                r#"{{"id":"r-ABCD2345","seed":"0000000000000007","rom":"{}","epoch":{EMULATION_EPOCH},"goal":"0xH0015=1","limit":600,"closesAt":5{machine}}}"#,
                hex::encode(sha())
            )
            .into_bytes()
        };
        let mine = format!(r#","machine":"{}""#, print());
        let (base, server) = serve(vec![
            (200, race(&mine)),
            (200, race("")),
            (200, br#"{"seed":"0000000000000007","results":[]}"#.to_vec()),
        ]);
        let mut other = rom().to_vec();
        other[6] ^= 1; // the mirroring
        let c = join(&base, &sha(), "r-ABCD2345").expect("read");
        assert!(c.start_movie(&rom()).is_ok());
        let e = c.start_movie(&other).expect_err("another machine");
        assert!(e.contains("the same copy"), "{e}");
        let old = join(&base, &sha(), "r-ABCD2345").expect("read");
        assert!(old.start_movie(&other).is_ok());
        assert_ne!(board_of(&c), board_of(&old));
        board(&base, &c).expect("a board");
        let asked = server.join().expect("served");
        assert!(
            asked[2].contains(&format!("&machine={}", print())),
            "{asked:?}"
        );
    }

    /// What the service would refuse is not sent to it.
    #[test]
    fn a_goal_is_looked_at_before_the_network_is_asked() {
        let nobody = "http://127.0.0.1:1";
        let e = daily(nobody, &[0; 32], print(), "junk", 900).expect_err("no goal");
        assert_eq!(Err(e), check_goal("junk"));
    }

    #[test]
    fn the_daily_challenge_is_playable_like_any_other() {
        let sha = sha();
        let answer = br#"{"id":"d-20261218","seed":"00000000000000ff","closesAt":9}"#;
        let (base, server) = serve(vec![(200, answer.to_vec())]);
        let c = daily(&base, &sha, print(), "0xH0015=1", 999_999).expect("a challenge");
        assert_eq!(c.start, ChallengeStart::Seed(0xFF));
        assert_eq!(c.limit_frames, service::MAX_LIMIT_FRAMES);
        assert!(c.start_movie(&rom()).is_ok());
        assert_eq!(
            server.join().expect("served"),
            ["GET /challenge/daily HTTP/1.1"]
        );
    }

    /// A switched-off service, an older one and an unreachable one each come
    /// back as a sentence for the panel, not a failure.
    #[test]
    fn a_service_that_is_off_or_gone_is_reported_in_words() {
        let off = br#"{"error":"disabled","message":"Online challenges are switched off."}"#;
        let old = br#"{"error":"not-found"}"#;
        let (base, server) = serve(vec![(503, off.to_vec()), (404, old.to_vec())]);
        let ask =
            |base: &str| daily(base, &[0; 32], print(), "0xH0015=1", 600).expect_err("refused");
        assert_eq!(ask(&base), "Online challenges are switched off.");
        assert!(ask(&base).contains("not-found"));
        server.join().expect("served");
        assert!(ask(&base).contains("cannot be reached"));
    }

    #[test]
    fn a_race_for_another_game_or_epoch_is_refused() {
        let race = |epoch: u32| {
            format!(
                r#"{{"id":"r-ABCD2345","seed":"0000000000000001","rom":"{}","epoch":{epoch},"goal":"0xH0015=1","limit":600,"closesAt":5}}"#,
                "ab".repeat(32)
            )
            .into_bytes()
        };
        let (base, server) = serve(vec![
            (200, race(EMULATION_EPOCH)),
            (200, race(EMULATION_EPOCH)),
            (200, race(EMULATION_EPOCH - 1)),
        ]);
        let id = "r-ABCD2345";
        assert!(join(&base, &[0xAB; 32], id).is_ok());
        let e = join(&base, &[0xCD; 32], id).expect_err("another game");
        assert!(e.contains("different ROM"), "{e}");
        let e = join(&base, &[0xAB; 32], id).expect_err("another epoch");
        assert!(e.contains("emulates differently"), "{e}");
        server.join().expect("served");
    }

    /// Creating a race takes one request, so there is no second to be refused
    /// once the race exists.
    #[test]
    fn a_created_race_comes_back_whole() {
        let race = |goal: &str| {
            format!(
                r#"{{"id":"r-ABCD2345","seed":"0000000000000007","rom":"{}","epoch":{EMULATION_EPOCH},"goal":"{goal}","limit":600,"closesAt":5}}"#,
                "ab".repeat(32)
            )
            .into_bytes()
        };
        let (base, server) = serve(vec![(200, race("0xH0015=1")), (200, race("0xH0016=1"))]);
        let c = create(&base, &[0xAB; 32], &print(), "0xH0015=1", 600).expect("created");
        assert_eq!(c.id.as_deref(), Some("r-ABCD2345"));
        assert_eq!(c.start, ChallengeStart::Seed(7));
        let e =
            create(&base, &[0xAB; 32], &print(), "0xH0015=1", 600).expect_err("not what was asked");
        assert!(e.contains("different race"), "{e}");
        let asked = server.join().expect("served");
        assert_eq!(asked, ["POST /challenge/races HTTP/1.1"; 2]);
    }

    #[test]
    fn a_result_counts_only_if_it_replays_to_the_time_it_claims() {
        let r = challenge_run();
        let c = r.setup.challenge.clone().expect("a challenge");
        let run = r.movie.serialize();
        let frames = r.movie.len() as u32;
        let mut other = (*r.movie).clone();
        other.frames.truncate(9);
        let gone = br#"{"error":"unknown","message":"That run has expired."}"#.to_vec();
        let (base, server) = serve(vec![
            (200, run.clone()),
            (200, run),
            (200, other.serialize()),
            (200, b"junk".to_vec()),
            (404, gone),
        ]);
        let claim = |frames| Entry {
            id: "0f".repeat(16),
            name: "Ada".into(),
            frames,
        };
        let check = |n| checked_run(&base, &rom(), &c, &claim(n), &|| true);
        assert_eq!(check(frames).expect("genuine").movie.len(), r.movie.len());
        assert!(check(frames - 1).expect_err("a lie").contains("claims"));
        assert!(check(9).expect_err("no goal").contains("does not reach"));
        assert!(check(frames).expect_err("junk").contains("truncated"));
        assert_eq!(check(frames).expect_err("gone"), "That run has expired.");
        server.join().expect("served");
    }

    const ON: &dyn Fn() -> bool = &|| true;

    /// Turning the service off while a run is being checked, or while its seed is
    /// being asked for, keeps the run here.
    #[test]
    fn a_run_is_not_sent_once_the_service_is_turned_off() {
        let r = challenge_run();
        let listener = TcpListener::bind("127.0.0.1:0").expect("binds");
        let base = format!("http://{}", listener.local_addr().expect("bound"));
        listener.set_nonblocking(true).expect("set");
        let asked = |l: &TcpListener| l.accept().is_ok();
        let e = submit(&base, &rom(), "Ada", &r, &|| false).expect_err("off");
        assert!(e.contains("turned off"), "{e}");
        assert!(!asked(&listener), "not even the seed is asked for");
        // And not after a replay that would have refused it anyway.
        let mut bad = r.clone();
        let mut m = (*r.movie).clone();
        m.frames[9].p1 = rustynes_core::Buttons::empty();
        bad.movie = Arc::new(m);
        let e = submit(&base, &rom(), "Ada", &bad, &|| false).expect_err("off");
        assert!(e.contains("turned off"), "asked before the replay: {e}");

        listener.set_nonblocking(false).expect("set");
        // As the app does it: on again at once makes no difference.
        let generation = Arc::new(AtomicU64::new(0));
        let now = Arc::clone(&generation);
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().expect("a request");
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf).expect("reads");
            now.fetch_add(1, Ordering::AcqRel);
            let seed = r#"{"seed":"000000000000002a","results":[]}"#;
            write!(
                s,
                "HTTP/1.1 200 x\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{seed}",
                seed.len()
            )
            .expect("writes");
            listener
        });
        let allowed = while_unchanged(&generation);
        let e = submit(&base, &rom(), "Ada", &r, &allowed).expect_err("off");
        assert!(e.contains("turned off"), "{e}");
        let listener = server.join().expect("served");
        listener.set_nonblocking(true).expect("set");
        assert!(!asked(&listener), "the run was not sent");
    }

    /// What the service would refuse is said before anything is sent, and so is a
    /// seed that is not the challenge's.
    #[test]
    fn a_run_the_board_cannot_use_is_not_sent() {
        let r = challenge_run();
        let answer = |seed: u64| {
            format!(r#"{{"verified":false,"seed":"{seed:016x}","closesAt":5,"results":[]}}"#)
                .into_bytes()
        };
        let sent = br#"{"id":"0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f0f"}"#.to_vec();
        let (base, server) = serve(vec![(200, answer(43)), (200, answer(42)), (200, sent)]);
        let mut busy = r.clone();
        let mut movie = (*r.movie).clone();
        for f in 0..3000u16 {
            let mut input = movie.frames[0];
            let mut extra = input.extra.expect("recorded");
            extra.devices[1] = rustynes_core::DeviceInput::Zapper {
                x: f % 256,
                y: 100,
                trigger: false,
            };
            input.extra = Some(extra);
            movie.frames.push(input);
        }
        busy.movie = Arc::new(movie);
        let e = submit(&base, &rom(), "Ada", &busy, ON).expect_err("too much input");
        assert!(e.contains("32 KiB"), "{e}");
        let e = submit(&base, &rom(), "Ada", &r, ON).expect_err("another seed");
        assert!(e.contains("different seed"), "{e}");
        submit(&base, &rom(), "Ada", &r, ON).expect("sent");
        let asked = server.join().expect("served");
        assert!(asked[0].starts_with("GET /challenge/results?") && asked[1].starts_with("GET "));
        assert!(asked[2].starts_with("POST /challenge/results?"));
    }

    /// The daily challenges of one day share an id and a seed, whatever the goal
    /// and the limit, so a board is known by all five parts of its key; and what was checked,
    /// by the seed too.
    #[test]
    fn a_board_is_shown_only_for_its_own_challenge() {
        let r = challenge_run();
        let c = (**r.setup.challenge.as_ref().expect("one")).clone();
        let list = format!(
            r#"{{"verified":false,"closesAt":5,"results":[{{"id":"{}","name":"Ada","frames":90}}]}}"#,
            "0f".repeat(16)
        );
        let (base, server) = serve(vec![(200, list.into_bytes())]);
        let mut got = board(&base, &c).expect("listed");
        server.join().expect("served");
        assert_eq!(got.rows(Some(&c)).len(), 1);
        assert_eq!(got.rows(None).len(), 0);
        let with = |f: fn(&mut Challenge)| {
            let mut other = c.clone();
            f(&mut other);
            other
        };
        for (part, other) in [
            ("id", with(|c| c.id = Some("r-ZZZZZZZZ".into()))),
            ("rom", with(|c| c.rom_sha256 = [1; 32])),
            ("epoch", with(|c| c.epoch += 1)),
            ("goal", with(|c| c.goal = Some("0xH0000=1".into()))),
            ("limit", with(|c| c.limit_frames += 1)),
            ("seed", with(|c| c.start = ChallengeStart::Seed(43))),
        ] {
            assert_eq!(got.rows(Some(&other)).len(), 0, "{part}");
            got.checked(&other, 0, Ok(r.as_ghost()));
        }
        assert!(got.rows(Some(&c))[0].1.is_none(), "another board's check");
        got.checked(&c, 0, Err("no".into()));
        assert!(got.rows(Some(&c))[0].1.is_some());
    }

    /// A challenge with a machine of its own has no board: neither its results nor a
    /// check nor a run of it goes over the network, even if one came to have an id.
    #[test]
    fn a_challenge_with_a_machine_has_no_board() {
        let nobody = "http://127.0.0.1:1";
        let mut r = challenge_run();
        let mut c = (**r.setup.challenge.as_ref().expect("one")).clone();
        assert!(board_of(&c).is_ok());
        c.machine = c.clone().on_this_machine(&rom()).expect("loads").machine;
        c.machine = c.machine.or_else(|| {
            let local = Challenge::from_seed(c.rom_sha256, 1, None, 60);
            local.on_this_machine(&rom()).expect("loads").machine
        });
        assert!(c.machine.is_some());
        let said = |e: String| assert!(e.contains("machine of its own"), "{e}");
        said(board(nobody, &c).expect_err("no board"));
        let entry = Entry {
            id: "0f".repeat(16),
            name: "Ada".into(),
            frames: 9,
        };
        said(checked_run(nobody, &rom(), &c, &entry, ON).expect_err("not checked"));
        let mut setup = (*r.setup).clone();
        setup.challenge = Some(Arc::new(c));
        r.setup = Arc::new(setup);
        said(submit(nobody, &rom(), "Ada", &r, ON).expect_err("not sent"));
    }

    /// What this version writes, for the service's own tests to accept
    /// (`services/hosted/test/vectors/run.json`): the two sides must agree on
    /// the movie format, and the service cannot run this code.
    #[test]
    fn the_services_example_run_is_what_this_version_writes() {
        let c = Challenge::from_seed(sha(), 42, None, 40);
        let mut movie = (*run_challenge(Arc::new(c), 0).movie).clone();
        movie.attestation = None;
        // Any epoch will do, and one that stays keeps the file still.
        movie.epoch = 14;
        let json = format!(
            "{{\n  \"rom\": \"{}\",\n  \"epoch\": 14,\n  \"frames\": 40,\n  \"movie\": \"{}\"\n}}\n",
            hex::encode(movie.rom_sha256),
            hex::encode(movie.serialize()),
        );
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../services/hosted/test/vectors/run.json");
        if std::env::var_os("RUSTYNES_CHALLENGE_VECTOR_BLESS").is_some() {
            std::fs::write(&path, &json).expect("write the vector");
        }
        let committed = std::fs::read_to_string(&path).unwrap_or_default();
        assert_eq!(
            committed, json,
            "the movie format changed: raise MOVIE_FORMAT in services/hosted/src/challenge.ts, \
             then re-record with RUSTYNES_CHALLENGE_VECTOR_BLESS=1"
        );
    }

    /// Runs that declare help the service must refuse, and two that declare none, for
    /// the service's own tests (`services/hosted/test/vectors/declared.json`). The
    /// service reads three options at fixed places in the record, so this holds those
    /// places to what `HardwareOptions::write_to` writes.
    #[test]
    fn the_services_declared_runs_are_what_this_version_writes() {
        use std::fmt::Write as _;
        type Change = fn(&mut rustynes_core::HardwareOptions);
        let cases: [(&str, bool, Change); 7] = [
            ("nothing", true, |_| {}),
            ("another console", true, |o| {
                o.console_model = rustynes_core::ConsoleModel::Famicom;
                o.vs_dip = 0xFF;
                o.four_score = true;
            }),
            ("one Game Genie code", false, |o| {
                o.genie_codes = vec!["SXIOPO".into()];
            }),
            ("two Game Genie codes", false, |o| {
                o.genie_codes = vec!["SXIOPO".into(), "AAAAAA".into()];
            }),
            ("a CPU overclock", false, |o| o.cpu_overclock = 2),
            ("one extra scanline", false, |o| o.extra_scanlines = 1),
            ("256 extra scanlines", false, |o| o.extra_scanlines = 256),
        ];
        let c = Challenge::from_seed(sha(), 42, None, 40);
        let mut movie = (*run_challenge(Arc::new(c), 0).movie).clone();
        movie.attestation = None;
        movie.epoch = 14;
        let stock = movie.options.clone();
        let mut json = format!(
            "{{\n  \"rom\": \"{}\",\n  \"epoch\": 14,\n  \"frames\": 40,\n  \"runs\": [",
            hex::encode(movie.rom_sha256)
        );
        for (i, (what, taken, change)) in cases.into_iter().enumerate() {
            movie.options = stock.clone();
            change(&mut movie.options);
            // What RustyNES refuses for its own challenges is what the service refuses.
            assert_eq!(
                super::super::challenge::not_for_a_challenge(&movie.options).is_none(),
                taken,
                "{what}"
            );
            let comma = if i == 0 { "" } else { "," };
            write!(
                json,
                "{comma}\n    {{ \"declares\": \"{what}\", \"taken\": {taken}, \"movie\": \"{}\" }}",
                hex::encode(movie.serialize())
            )
            .expect("a string takes everything");
        }
        json.push_str("\n  ]\n}\n");
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../services/hosted/test/vectors/declared.json");
        if std::env::var_os("RUSTYNES_CHALLENGE_VECTOR_BLESS").is_some() {
            std::fs::write(&path, &json).expect("write the vector");
        }
        let committed = std::fs::read_to_string(&path).unwrap_or_default();
        assert_eq!(
            committed, json,
            "a movie's options moved: correct `declaresHelp` in services/hosted/src/challenge.ts, \
             then re-record with RUSTYNES_CHALLENGE_VECTOR_BLESS=1"
        );
    }

    #[test]
    fn an_error_page_is_not_an_answer() {
        let page = br#"{"id":"d-20261218","seed":"00ff00ff00ff00ff","closesAt":1}"#.to_vec();
        let (base, server) = serve(vec![(502, page)]);
        let e = daily(&base, &[0; 32], print(), "0xH0015=1", 900).expect_err("not a success");
        assert!(e.contains("unexpected"), "{e}");
        server.join().expect("served");
    }

    #[test]
    fn only_a_checked_run_of_this_epoch_is_sent() {
        let r = challenge_run();
        let answer = format!(r#"{{"id":"{}"}}"#, "0f".repeat(16)).into_bytes();
        let seed = br#"{"seed":"000000000000002a","results":[]}"#.to_vec();
        let (base, server) = serve(vec![(200, seed), (200, answer)]);
        submit(&base, &rom(), "Ada", &r, ON).expect("sent");
        let line = &server.join().expect("served")[1];
        assert!(
            line.starts_with("POST /challenge/results?id=r-ABCD2345&"),
            "{line}"
        );
        assert!(
            line.contains(&format!("&frames={} ", r.movie.len())),
            "{line}"
        );

        // None of these reaches the network: the server above is gone.
        let refused = |name: &str, r: &RaceResult, why: &str| {
            let e = submit(&base, &rom(), name, r, ON).expect_err(why);
            assert!(e.contains(why), "{e}");
        };
        refused("", &r, "display name");
        let mut tampered = r.clone();
        let mut m = (*r.movie).clone();
        m.frames[9].p1 = rustynes_core::Buttons::empty();
        tampered.movie = Arc::new(m);
        refused("Ada", &tampered, "does not reach");
        let mut other_epoch = r.clone();
        let mut setup = (*r.setup).clone();
        let mut c = (**setup.challenge.as_ref().expect("one")).clone();
        c.epoch -= 1;
        setup.challenge = Some(Arc::new(c));
        other_epoch.setup = Arc::new(setup);
        refused("Ada", &other_epoch, "only from the version");
        let mut stopped = r;
        stopped.end = RaceEnd::Stopped;
        refused("Ada", &stopped, "did not reach");
    }

    /// The whole path against a running service: `npm run dev` in
    /// `services/hosted`, or a deployment.
    #[test]
    #[ignore = "needs RUSTYNES_CHALLENGE_BASE, a running challenge service"]
    fn a_live_service_takes_a_race_from_creation_to_a_checked_result() {
        let base = std::env::var("RUSTYNES_CHALLENGE_BASE").expect("RUSTYNES_CHALLENGE_BASE");
        let sha = sha();
        let goal = "0xH0015=1";
        let today = daily(&base, &sha, print(), goal, 900).expect("today's");
        assert_eq!(daily(&base, &sha, print(), goal, 900), Ok(today));
        let made = create(&base, &sha, &print(), goal, 900).expect("created");
        let id = made.id.clone().expect("an id");
        let joined = join(&base, &sha, &id).expect("joined");
        assert_eq!(joined, made, "both entrants hold the same challenge");
        let r = run_challenge(Arc::new(joined), 0);
        submit(&base, &rom(), "Live test", &r, ON).expect("sent");
        let list = board(&base, &made).expect("listed");
        let rows = list.rows(Some(&made));
        assert_eq!(rows.len(), 1);
        let ghost = checked_run(&base, &rom(), &made, &rows[0].0, &|| true).expect("checks out");
        assert_eq!(ghost.movie.frames, r.movie.frames);
    }
}
