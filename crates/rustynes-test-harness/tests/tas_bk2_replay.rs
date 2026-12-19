//! TI-2: console-verified TAS replay gate through the `.bk2` importer.
//!
//! Each movie here is a TASVideos publication marked console-verified: the
//! same input stream was replayed on a real NES and reached the game's end.
//! That makes the movie an external oracle for the whole machine. If the
//! emulator executes the input stream frame for frame and reaches the
//! recorded end state, every CPU, PPU, APU and mapper behaviour the run
//! depends on (lag frames, RNG seeded by frame timing, sprite-zero and IRQ
//! timing, glitch routes) matched the console's for the run's whole length.
//!
//! # What the gate asserts, and what it does not
//!
//! - The movie is imported with [`rustynes_core::bk2_interop::import_bk2`],
//!   the path the frontend uses, and replayed from the importer's canonical
//!   power-on start (`Movie::seek_to_start`).
//! - **The ROM must be the movie's ROM.** A `.bk2` names its ROM by a SHA-1
//!   (`SHA1` header). For every movie here it is the SHA-1 of the whole iNES
//!   file, header included; the gate also accepts the headerless image's. It
//!   checks the local dump first. A movie never replayed (`NotYetReplayed`)
//!   is SKIPPED on another dump, with a note: replaying a movie on the wrong
//!   revision says nothing about the emulator. A movie with a recorded
//!   outcome FAILS on another dump, since its fixture is then misconfigured.
//! - Each movie has a recorded [`Outcome`]. A movie that reaches its end
//!   state is asserted with a predicate written from the end screen. A movie
//!   that **desyncs** is recorded as such, here and in
//!   `docs/accuracy-ledger.md` ("TI-2"), with the framebuffer hash of where
//!   our replay ends. The gate fails if that hash changes, so any emulation
//!   change that alters the replay is noticed and the movie re-examined (it
//!   may now sync, which would be a promotion, not a regression).
//! - **Nothing here tunes emulation to a movie.** A desync is recorded, never
//!   chased with a per-game adjustment (the TI-2 rule in the v3.7.4 plan).
//!
//! # Local files (never committed)
//!
//! The ROMs are commercial dumps. The movies are TASVideos user submissions;
//! the site licenses its content CC BY 2.0, but the movie pages ask not to be
//! hot-linked, so the files stay local beside the ROMs. Stage them as
//! `tests/roms/external/tas/<id>M.bk2` (the file exactly as TASVideos serves
//! it, a ZIP holding the `.bk2`, which is itself a ZIP) and
//! `tests/roms/external/tas/rom/<id>M.nes`. The ROMs sit one level down on
//! purpose: `external_coverage` walks every first-level directory under
//! `external/` and would otherwise take them for corpus ROMs with no snapshot.
//! A missing file skips that movie with a note, like the rest of the
//! `commercial-roms` corpus.
//!
//! ```bash
//! cargo test --release -p rustynes-test-harness --features commercial-roms --test tas_bk2_replay
//! # The long QuickNES-recorded Adventure Island run (about 15 minutes):
//! cargo test --release ... --test tas_bk2_replay -- --ignored
//! # PNG of each movie's end screen, to re-check a recorded outcome:
//! RUSTYNES_TAS_DUMP=/some/dir cargo test --release ... --test tas_bk2_replay -- --nocapture
//! ```
// Proper names (TASVideos, BizHawk, NesHawk, QuickNES) read as identifiers to
// this lint; the sibling commercial-ROM suites allow it for the same reason.
// Before the `cfg`, so it also covers the module docs in a default build.
#![allow(clippy::doc_markdown)]
#![cfg(feature = "commercial-roms")]

use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use rustynes_core::bk2_interop::{BK2_HEADER_MEMBER, BK2_INPUT_LOG_MEMBER, import_bk2};
use rustynes_core::{Buttons, MoviePlayer, Nes};
use sha1::{Digest, Sha1};

/// Idle frames run after the last input, so an ending that animates in
/// after the final press (a fade, a text crawl) has time to arrive.
const IDLE_TAIL: u32 = 300;

/// What a movie's replay is recorded to do.
enum Outcome {
    /// Reaches the movie's end. `last_input_fnv` is the FNV-1a of the frame the
    /// last input produces, looked at before it was recorded.
    Reaches {
        /// What that frame shows.
        end_state: &'static str,
        /// FNV-1a 64 of its RGBA framebuffer.
        last_input_fnv: u64,
    },
    /// Never replayed: no local dump matches the movie. Running it (the right
    /// dump staged) fails until its real outcome is recorded here.
    NotYetReplayed {
        /// Why it has not run.
        why: &'static str,
    },
    /// Desyncs. `end_fnv` is the FNV-1a of our replay's final framebuffer.
    KnownDesync {
        /// Where and how the replay leaves the movie, from its end screen.
        observed: &'static str,
        /// FNV-1a 64 of the RGBA framebuffer after the last input + tail.
        end_fnv: u64,
    },
}

/// One console-verified movie.
struct TasCase {
    /// TASVideos publication id, also the local file stem.
    id: &'static str,
    outcome: Outcome,
}

fn tas_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/roms/external/tas")
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01B3);
    }
    h
}

/// Read the first member of a ZIP held in memory whose name satisfies `pred`.
/// `Ok(None)` when no member matches. A member that is not the one sought is
/// skipped even if it cannot be opened; an error opening or reading the one
/// sought is returned as it is, so a corrupt archive is not reported as a
/// missing member.
fn zip_member(archive: &[u8], pred: impl Fn(&str) -> bool) -> Result<Option<Vec<u8>>, String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(archive)).map_err(|e| e.to_string())?;
    for i in 0..zip.len() {
        // The name comes from the central directory, before the entry is
        // opened, so only the sought member's open and read errors matter.
        let Some(Ok(name)) = zip
            .name_for_index(i)
            .map(|r| r.map(std::borrow::Cow::into_owned))
        else {
            continue;
        };
        if pred(&name) {
            let mut f = zip
                .by_index(i)
                .map_err(|e| format!("opening `{name}`: {e}"))?;
            let mut out = Vec::new();
            f.read_to_end(&mut out)
                .map_err(|e| format!("reading `{name}`: {e}"))?;
            return Ok(Some(out));
        }
    }
    Ok(None)
}

/// Unwrap TASVideos' outer ZIP if present, then read the two text members.
/// A malformed archive is a broken local fixture, so it fails the test with
/// the underlying error rather than being skipped.
fn bk2_text(id: &str, download: &[u8]) -> (String, String) {
    let inner = zip_member(download, |n| n.to_ascii_lowercase().ends_with(".bk2"))
        .unwrap_or_else(|e| panic!("{id}: the download is not a readable ZIP: {e}"))
        .unwrap_or_else(|| download.to_vec());
    let member = |name: &str| {
        let bytes = zip_member(&inner, |n| n == name)
            .unwrap_or_else(|e| panic!("{id}: the .bk2 is not a readable ZIP: {e}"))
            .unwrap_or_else(|| panic!("{id}: the .bk2 has no `{name}` member"));
        String::from_utf8(bytes).unwrap_or_else(|e| panic!("{id}: `{name}` is not UTF-8: {e}"))
    };
    (member(BK2_HEADER_MEMBER), member(BK2_INPUT_LOG_MEMBER))
}

/// The `SHA1` header value, upper-cased, if the movie carries one.
fn header_sha1(header: &str) -> Option<String> {
    header
        .lines()
        .find_map(|l| l.strip_prefix("SHA1 "))
        .map(|v| v.trim().to_ascii_uppercase())
}

fn sha1_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    Sha1::digest(bytes)
        .iter()
        .fold(String::with_capacity(40), |mut out, b| {
            let _ = write!(out, "{b:02X}");
            out
        })
}

/// Replay one movie. `None` when its files are absent or the dump is not the
/// movie's; otherwise the machine after the last input plus the idle tail, and
/// the FNV-1a of the frame the last input produced.
fn replay(id: &str, strict_identity: bool) -> Option<(Nes, u64)> {
    let dir = tas_dir();
    // Only a file that is not there skips: any other I/O error is a broken
    // local setup and fails the test with its cause.
    let read = |path: PathBuf| match std::fs::read(&path) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => panic!("{id}: cannot read {}: {e}", path.display()),
    };
    let (Some(rom), Some(download)) = (
        read(dir.join("rom").join(format!("{id}.nes"))),
        read(dir.join(format!("{id}.bk2"))),
    ) else {
        eprintln!("[tas] {id}: local ROM or movie not staged; skipped");
        return None;
    };
    let (header, log) = bk2_text(id, &download);
    // The whole file (what BizHawk recorded for every movie here) or the
    // image after the 16-byte iNES header.
    let whole = sha1_hex(&rom);
    // `None` for a file too short to hold a header, so `SHA1("")` is never a
    // candidate.
    let body = rom.get(16..).map(sha1_hex);
    // A movie with a recorded outcome was replayed on its own dump, so a
    // staged ROM that does not match (or a movie that names none) is a
    // misconfigured fixture and fails. Only a movie never replayed skips.
    let Some(theirs) = header_sha1(&header) else {
        assert!(
            !strict_identity,
            "{id}: the movie names no ROM (no SHA1 header)"
        );
        eprintln!("[tas] {id}: the movie names no ROM (no SHA1 header); skipped");
        return None;
    };
    if theirs != whole && body.as_deref() != Some(theirs.as_str()) {
        assert!(
            !strict_identity,
            "{id}: the staged dump (SHA-1 {whole}) is not the movie's ROM ({theirs})"
        );
        eprintln!(
            "[tas] {id}: the local dump (SHA-1 {whole}) is not the movie's ROM ({theirs}); skipped"
        );
        return None;
    }
    let mut nes = Nes::from_rom(&rom).unwrap_or_else(|e| panic!("{id}: ROM does not boot: {e}"));
    let rom_sha256 = *nes.rom_sha256();
    let (movie, meta) = import_bk2(&header, &log, rom_sha256)
        .unwrap_or_else(|e| panic!("{id}: .bk2 import failed: {e}"));
    movie
        .seek_to_start(&mut nes)
        .unwrap_or_else(|e| panic!("{id}: seek to the power-on start failed: {e}"));
    let mut player = MoviePlayer::new(&movie);
    while player.apply_next(&mut nes) {
        nes.run_frame();
    }
    let last_input_fnv = fnv1a64(nes.framebuffer());
    nes.set_buttons(0, Buttons::empty());
    nes.set_buttons(1, Buttons::empty());
    for _ in 0..IDLE_TAIL {
        nes.run_frame();
    }
    eprintln!(
        "[tas] {id} ({}): {} frames + {IDLE_TAIL} idle, rerecords {}, end framebuffer {:#018x}",
        meta.game_name.as_deref().unwrap_or("?"),
        movie.len(),
        meta.rerecord_count,
        fnv1a64(nes.framebuffer()),
    );
    if let Some(out) = std::env::var("RUSTYNES_TAS_DUMP")
        .ok()
        .filter(|s| !s.is_empty())
    {
        let path = Path::new(&out).join(format!("{id}-end.png"));
        std::fs::create_dir_all(&out).unwrap_or_else(|e| panic!("{id}: cannot create {out}: {e}"));
        write_png(&path, nes.framebuffer())
            .unwrap_or_else(|e| panic!("{id}: cannot write {}: {e}", path.display()));
        eprintln!("[tas] {id}: wrote {}", path.display());
    }
    Some((nes, last_input_fnv))
}

fn write_png(path: &Path, rgba: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
    let file = std::fs::File::create(path)?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), 256, 240);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(rgba)?;
    Ok(())
}

fn run_case(case: &TasCase) {
    let strict = !matches!(case.outcome, Outcome::NotYetReplayed { .. });
    let Some((nes, last_input_fnv)) = replay(case.id, strict) else {
        return;
    };
    match &case.outcome {
        Outcome::Reaches {
            end_state,
            last_input_fnv: want,
        } => assert_eq!(
            last_input_fnv, *want,
            "{}: the console-verified movie did not reach its end ({end_state}): a desync. \
             Find what changed; do not tune for the movie",
            case.id
        ),
        Outcome::NotYetReplayed { why } => panic!(
            "{}: this movie now replays ({why}); look at its end screen \
             (RUSTYNES_TAS_DUMP) and record its real outcome here and in the ledger",
            case.id
        ),
        Outcome::KnownDesync { observed, end_fnv } => {
            let got = fnv1a64(nes.framebuffer());
            assert_eq!(
                got, *end_fnv,
                "{}: the replay of this recorded desync ({observed}) now ends on a different \
                 frame. Look at its end screen (RUSTYNES_TAS_DUMP): if it reaches the movie's \
                 ending, promote it to Outcome::Reaches and update the ledger; otherwise \
                 re-record the hash and say what changed",
                case.id
            );
        }
    }
}

/// *Super Mario Bros. 2* (U), "game end glitch", BizHawk 2.11.1 SubNESHawk,
/// 2,427 frames: the digest's starting movie. Its `SHA1` (D3F8CFD7…) matches
/// no local dump, whole or headerless (the GoodNES PRG0 and PRG1 images and
/// the No-Intro Rev 1 image all differ), so it is skipped until the movie's
/// dump is staged.
#[test]
fn tas_7280m_super_mario_bros_2() {
    run_case(&TasCase {
        id: "7280M",
        outcome: Outcome::NotYetReplayed {
            why: "no local dump matched its SHA-1 when this was written",
        },
    });
}

/// *Adventures of Lolo 2* (U) "Pro levels", BizHawk 1.13.0 NesHawk,
/// 7,212 frames; the local GoodNES `[!]` file matches the movie's SHA-1.
///
/// **It syncs.** v3.7.4 recorded a desync because the run ends on the title
/// screen, but that is where the game goes after its last Pro level: the replay
/// enters the password, clears all four levels, and the movie's last input is
/// the step onto the last chest (v3.8.0, `T-TAS-DESYNC-TRIAGE`).
#[test]
fn tas_3421m_adventures_of_lolo_2_pro_levels() {
    run_case(&TasCase {
        id: "3421M",
        outcome: Outcome::Reaches {
            end_state: "Lolo touches the open chest of the fourth and last Pro level",
            last_input_fnv: 0x5d21_faa2_c28f_9cd7,
        },
    });
}

/// *Alfred Chicken* (U), BizHawk 2.9.1 NesHawk, 41,009 frames; the local
/// GoodNES `[!]` file matches the movie's SHA-1.
#[test]
fn tas_5767m_alfred_chicken() {
    run_case(&TasCase {
        id: "5767M",
        outcome: Outcome::KnownDesync {
            observed: "the replay ends on the title screen (Press start, last score 70) instead \
                       of the ending",
            end_fnv: 0x7f70_aea6_8ad6_0a62,
        },
    });
}

/// *10-Yard Fight* (J), BizHawk 2.2.1 QuickNES, 33,723 frames; the local
/// GoodNES `(PRG0) [!]` file matches the movie's SHA-1.
#[test]
fn tas_3650m_10_yard_fight() {
    run_case(&TasCase {
        id: "3650M",
        outcome: Outcome::KnownDesync {
            observed: "the movie taps Start on frames 3, 7, 9 and 11; our replay starts the game \
                       on the first tap and the other three toggle pause, so it sits paused at \
                       the first kickoff (High School, 60:00, 0-0) for the whole run. MesenCE, \
                       given the same input, does exactly the same",
            end_fnv: 0x1551_4eff_854e_39e4,
        },
    });
}

/// *Adventure Island* (U), BizHawk 1.12.1 QuickNES, 128,945 frames; the local
/// GoodNES `[!]` file matches the movie's SHA-1. Ignored by default for its
/// run time (about 15 minutes in release).
#[test]
#[ignore = "long: 128,945 frames, about 15 minutes in release"]
fn tas_3667m_adventure_island() {
    run_case(&TasCase {
        id: "3667M",
        outcome: Outcome::KnownDesync {
            observed: "the replay ends on the title screen (PUSH START) instead of the ending",
            end_fnv: 0x403e_5fb3_6eef_5c36,
        },
    });
}
