//! Data-driven commercial-ROM boot-coverage harness (auto-discovering).
//!
//! Where [`external_real_games`] and [`external_extended`] hand-write
//! ONE `#[test]` + `check(...)` per ROM (each carrying a curated INPUT
//! script tuned to reach that game's title / menu / gameplay state),
//! this harness takes the opposite tack: it **discovers every staged
//! ROM at runtime** and runs a single default boot/idle capture against
//! a per-ROM `insta` snapshot. New ROMs need NO code change — drop them
//! under `tests/roms/external/mapper-*/` and re-bless.
//!
//! This is the mechanism that lets per-mapper boot screenshots scale to
//! hundreds of ROMs (≥4-5 ROMs across all ~123 mapper families, per the
//! mapper-ROM-coverage policy) without an untenable hand-written test
//! count.
//!
//! ## Two assertions per ROM
//!
//! For every discovered ROM the harness runs the default boot capture
//! once and checks it two ways:
//!
//! 1. **Blank / few-colour health** — the SAME distinct-colour +
//!    dominant-fraction heuristic the `coverage_smoke` bin prints, shared
//!    via `rustynes_test_harness::coverage::frame_health` /
//!    `FrameHealth::looks_blank`. A crashed / hung / never-rendered boot
//!    collapses the frame to the backdrop colour (≤ 4 distinct colours,
//!    or one colour filling ≥ 99 % of the screen); a real title / menu
//!    draws dozens. A blank final frame fails the ROM. This catches a
//!    boot regression even before any baseline exists.
//! 2. **Baseline snapshot** — the `insta` `.snap` comparison (frame +
//!    audio + cycle hashes via [`snapshot_text`]), the regression net for
//!    a ROM that already has a committed baseline.
//!
//! ## Parallel boots (v3.7.1, `T-TEST-COVERAGE-PARALLEL`)
//!
//! The sweep is one `#[test]`, and libtest parallelises between tests, not
//! inside one, so before v3.7.1 it booted every ROM on one core. The boots
//! are independent (each builds its own `Nes`; determinism is per ROM), so
//! `parallel_map_ordered` runs them on `RUSTYNES_COVERAGE_JOBS` threads
//! (default: the available parallelism) and returns the outcomes in corpus
//! order, which the reporting then walks exactly as the serial loop did.
//! `RUSTYNES_COVERAGE_JOBS=1` is the serial sweep, kept for the equality
//! check: both must report the same snapshots and the same failure list.
//!
//! ## Relationship to the curated harnesses (overlap)
//!
//! The two curated harnesses and this one DELIBERATELY overlap on the
//! ROM SET — a ROM staged for `external_real_games` is also discovered
//! here. They do NOT overlap on PURPOSE:
//!
//! - [`external_real_games`] / [`external_extended`]: hand-tuned input
//!   scripts (START taps, double-taps, long-intro waits, multi-stage
//!   menu navigation) so the captured frame lands on a MEANINGFUL,
//!   regression-sensitive screen. Keep these — they carry knowledge no
//!   auto-discovery can reconstruct.
//! - this file: a uniform [`DEFAULT_CAPTURE`] boot capture for EVERY staged
//!   ROM, so adding the 5th-Castlevania-clone to `mapper-002-UxROM/`
//!   gets a regression baseline for free. The snapshot id is derived
//!   purely from the relative path, so two harnesses snapshotting the
//!   same ROM produce DIFFERENT, non-colliding snapshot files (the test
//!   binary name + the derived id both differ).
//!
//! ## Honesty gate (ADR 0011) — reference-only, NOT a pass-gate
//!
//! This harness records boot output for Core / Curated / `BestEffort`
//! mappers ALIKE. It is a regression net + screenshot generator, **not**
//! an accuracy oracle: it never feeds the `AccuracyCoin` pass-gate and a
//! `BestEffort` ROM's baseline is reference-only (it locks in *current*
//! behavior, which for a `BestEffort` mapper may be imperfect by design).
//! `mapper_tier_honesty.rs` stays the authority on what counts as
//! accuracy-tested; this file does not touch that contract.
//!
//! ## Screenshot tier-split
//!
//! PNG dumps (when `RUSTYNES_DUMP_FRAMES=1`) all land flat under
//! `<DUMP_ROOT>/external/` here — this harness does not itself know a
//! mapper's tier. `scripts/screenshots/categorize_screenshots.py` runs
//! AFTERWARD and RELOCATES each `mapper-NNN-*` dir into
//! `screenshots/external/` (Core / Curated) or `screenshots/besteffort/`
//! (`BestEffort`) per the `rustynes-mappers` classifier. So the workflow
//! is: dump → categorize. The committed `.snap` baselines (emulator
//! output, never ROM bytes) are the assertion source of truth; the PNGs
//! are visual-verification aids.
//!
//! ## Feature gating
//!
//! ```text
//! cargo test -p rustynes-test-harness --features commercial-roms,test-roms \
//!     --test external_coverage -- --nocapture
//! ```
//!
//! Like the curated harnesses, `commercial-roms` is off by default so CI
//! never depends on non-distributable assets.
//!
//! ## Green on a fresh checkout (no staged ROMs)
//!
//! `tests/roms/external/` is gitignored, so a clean clone has no ROMs.
//! The discovery walk then finds zero `.nes` files and the single test
//! prints a SKIP line and returns `Ok` — it does NOT fail. The same is
//! true per-mapper: an empty `mapper-NNN-*/` dir contributes nothing.
//!
//! ## Blessing baselines for newly-staged ROMs
//!
//! ```bash
//! # Stage ROMs under tests/roms/external/mapper-NNN-Name/, then use the ONE
//! # lock-guarded bless entry point (NEVER run two blesses at once / nohup it —
//! # they race the Cargo target lock; see the script header for the postmortem):
//! scripts/coverage/bless.sh                 # full sweep, one libtest thread, flock'd
//! # Inspect the PNGs at /tmp/rustynes-baseline-screenshots/external/, then:
//! cargo insta accept
//! python3 scripts/coverage/coverage.py categorize
//! ```
//!
//! In `INSTA_UPDATE=auto` (or `always`) mode every missing / mismatched
//! baseline is written as a `.snap.new` file. insta still *reports* a
//! new/changed snapshot as a failed assertion (the run is non-zero), but
//! because this harness catches each per-ROM assertion panic and
//! aggregates (see below), the walk runs to completion and EVERY
//! `.snap.new` is produced in a single pass — so a bulk re-bless over
//! hundreds of newly-staged ROMs is one command + `cargo insta accept`.
//! In normal mode a mismatch is likewise caught per-ROM and aggregated
//! into one failure report instead of aborting on the first ROM.
//!
//! ## Baselines whose ROM is missing (v3.8.0)
//!
//! The sweep starts from the staged ROMs, so it never sees a baseline whose ROM
//! is gone. Every run over a staged corpus therefore prints, for this file and
//! the two curated ones, "snapshots skipped, ROM missing: N of M". It is a
//! notice and never a failure, because corpora differ between machines. Set
//! `RUSTYNES_COVERAGE_LIST_MISSING=1` to list the files.

#![cfg(feature = "commercial-roms")]
#![allow(clippy::doc_markdown)]
#![allow(clippy::too_many_lines)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::external::{InputScript, run_capture_model, snapshot_text};
use rustynes_core::{Buttons, ConsoleModel};
use rustynes_test_harness::baseline_id::snapshot_id;

/// Default boot capture for breadth coverage. A discovered ROM's intro
/// structure is unknown, so a passive idle frequently lands on a black
/// title / publisher splash; instead clear the initial ramp-up, then tap
/// START every `period` frames to press through multi-stage intros
/// (publisher -> story -> title -> menu), then free-run to a settled late
/// frame so the captured screen is gameplay / menu rather than a black
/// boot frame. `RepeatStartTap` is what the curated harnesses use for
/// intro-heavy games (Mega Man, Bandit Kings); here it is the default
/// because the structure is unknown per-ROM. ROMs that still land blank
/// get a hand-tuned entry in `external_real_games` / `external_extended`,
/// or indicate a genuine mapper-decode bug to fix.
/// Staged dumps whose board this emulator deliberately does not run, with the
/// reason. Each is skipped by name, and `unsupported_dumps_are_still_refused`
/// fails if one ever parses, so the skip cannot hide a regression.
///
/// The mapper-111 *Ninja Ryukenden* translation is an MMC1 variant, not GTROM:
/// it carries CHR-ROM, and until v2.9.6 it was run as GTROM and jammed after 26
/// CPU cycles. Its snapshot pinned that jam. `parse` now refuses it by name.
const UNSUPPORTED: &[(&str, &str)] = &[
    (
        "mapper-111-GTROM-Cheapocabra/Ninja Ryukenden (Ch).nes",
        "the Ninja Ryukenden MMC1 variant of mapper 111 (not GTROM); no public register description",
    ),
    // Malformed dumps, refused by `parse` with a typed error. None has ever
    // had a snapshot; they sat in the corpus making every sweep red (v2.9.6).
    (
        "mapper-013-CPROM/Glider Expansion - Mad House (PD).zip",
        "malformed: CPROM is 32 KiB of PRG and this image has 128 KiB",
    ),
    (
        "mapper-013-CPROM/Glider Expansion - Plato's Bath House (PD).zip",
        "malformed: CPROM is 32 KiB of PRG and this image has 16 KiB",
    ),
    (
        "mapper-013-CPROM/Glider Expansion - The House (PD).zip",
        "malformed: CPROM is 32 KiB of PRG and this image has 16 KiB",
    ),
    (
        "mapper-058-Multicart58/Study and Game 32-in-1 (Ch) [!].nes",
        "malformed: mapper 58 carries CHR-ROM and this image has none",
    ),
    (
        "mapper-146-Sachen-NINA/Lucky 777 (Sachen) [!].nes",
        "malformed: mapper 146 PRG is a multiple of 32 KiB and this image has 16 KiB",
    ),
    (
        "mapper-146-Sachen-NINA/Lucky 777 (Sachen) [!].zip",
        "malformed: mapper 146 PRG is a multiple of 32 KiB and this image has 16 KiB",
    ),
    (
        "vs-system/VS Castlevania Hack.nes",
        "not an iNES image (no NES<1A> magic)",
    ),
];

/// Staged dumps that boot to a blank or one-colour frame, as measured at
/// v2.9.6 on a clean `main` and on the branch alike. Every one had the same
/// framebuffer hash before v2.9.5 changed emulation output, so none is a
/// recent regression; they are an old, documented state of this corpus,
/// hacks, demos and conversions among them. Listed so the sweep can be green,
/// and a RATCHET both ways: a blank boot not listed here fails, and a listed
/// ROM that starts rendering fails too, until it is removed. Before v2.9.6
/// these 60 kept the sweep permanently red, which is how v2.9.5's drift went
/// unread. v2.9.8 cut the list to 52: the dirty-tail header rule and the game
/// database's NES 2.0 guard made seven of them render, two Doraemon hacks moved
/// to `UNSUPPORTED` as the mapper 8 images they are, and one documented
/// blank, Famicom Jump II, was added. v3.2.0 cut it to 41: ten of the 52 were booted on
/// the wrong console ([`FAMICOM_WIRED`]), and the Subor cart blanks its own
/// menu at about f375, which the START taps ran past (see `capture_override`).
/// v3.2.0 also implements mapper 8, the FFE Magic Card's GNROM mode, so
/// the two Doraemon World 3 images left `UNSUPPORTED`: they boot to their
/// title and stage-select screens and carry ordinary snapshots.
/// v3.3.0 removed the *TwinBee Yahoo!!* music demo: it is a CHR-RAM VRC4
/// image, and it was blank only because VRC4 wrote CHR-RAM unbanked while
/// reading it banked (`T-VRC4-CHRRAM-BANKING`). It now draws its display.
///
/// An entry is a path, or `sha256:` and the dump's hash as its baseline records
/// it, for a dump whose path would put a title here ([`is_known_blank`]).
const KNOWN_BLANK: &[&str] = &[
    "fds/Akumajou Dracula (Japan) (Rev 2) (Disk Writer).fds",
    // Cause measured at v3.2.0: a mis-headered dump. The payload is the VRC4
    // cartridge's (mapper 25; four bytes of a data table differ, the Virtual
    // Console port's edit), under a mapper-9 header with the Vs. bit set. It
    // draws with the cartridge's header; the real cart is staged under 25.
    "mapper-009-MMC2/Gradius II (J) (VC).zip",
    "mapper-015-Multicart15/Doraemon (J) (PRG0) [hM15].zip",
    "mapper-015-Multicart15/Dragon Ball - Shen Long no Nazo (J) [hM15].zip",
    "mapper-015-Multicart15/Mobile Suit Z Gundam - Hot Scramble (J) [hM15].zip",
    // Open at v3.2.0. A converted Waixing .WXN image, routed to 176/2 like its
    // two siblings in that directory, which boot. It runs the FS005 copy-
    // protection sequence and the decoded stub at $0100 correctly, then crashes
    // into data at $FF40 in frame 4 and halts on a JAM. Re-headered as each 176
    // submapper and ten other Waixing mappers it never draws. A bad or
    // differently-converted dump is the leading explanation; no second dump.
    "mapper-030-UNROM512/Chu Liu Xiang (Ch) (Wxn).nes",
    "mapper-034-BNROM-NINA001/Bio Senshi Dan - Increaser Tono Tatakai (J) [hM34].zip",
    "mapper-034-BNROM-NINA001/Dragon Ball - Shen Long no Nazo (J) [hM34].zip",
    "mapper-035-JYCompany35/Warioland II (Unl).zip",
    "mapper-036-TXC36/Policeman (Spain) (Gluk Video) (Unl).nes",
    "mapper-036-TXC36/Policeman (Spain) (Gluk Video) (Unl).zip",
    "mapper-036-TXC36/Strike Wolf (Asia) (Unl).zip",
    "mapper-036-TXC36/Strike Wolf (MGC-014) (Unl) [!].nes",
    "mapper-040-NTDEC2722/Super Mario Bros 2 (Lost Levels) (Unl).nes",
    "mapper-050-SMB2j-FDS/Super Mario Bros. (Alt Levels) [p1][!].zip",
    "mapper-051-BallGames11in1/11-in-1 Ball Games [p1][!].zip",
    "mapper-058-Multicart58/73-in-1 [p1][!].nes",
    "mapper-060-Multicart60/TN 95-in-1 (6-in-1) [p1].nes",
    "mapper-063-NTDEC0324/255-in-1 (As) [!].nes",
    "mapper-068-Sunsoft4/Nantettatte!! Baseball + Nantettatte!! Baseball - Ko-Game Cassette - '91 Kaimaku Hen (Japan).zip",
    "mapper-068-Sunsoft4/Nantettatte!! Baseball + Nantettatte!! Baseball - Ko-Game Cassette - OB All Star Hen (Japan).zip",
    "mapper-090-JYCompany90/1997 Super HIK 4-in-1 (JY-052) [p1][!].zip",
    "mapper-099-VsSystem/Balloon Fight (VS) [!].nes",
    "mapper-099-VsSystem/Mahjong (VS) [!].nes",
    "mapper-099-VsSystem/Tennis (VS) [!].nes",
    "mapper-099-VsSystem/Wrecking Crew (VS) [!].nes",
    "mapper-112-NTDEC-Asder/Fighting Hero III (Unl) [!].nes",
    "mapper-142-KaiserKS7032/Pipe 5 (Sachen) [!].zip",
    // Added at v2.9.8 (maintainer decision, 2026-10-01). Unlike the rest, this
    // is the game behaving as documented, not a defect: with its battery WRAM
    // zero-filled it waits for a reset before showing anything (NESdev
    // "INES Mapper 153"), and a soft reset runs it. The harness boots every ROM
    // from power-on with zeroed cartridge RAM, so this is its correct frame.
    "mapper-153-BandaiLZ93D50/Famicom Jump II - Saikyou no 7 Nin (Japan).nes",
    "mapper-162-WaixingFS304/Chong Wu Jin Hua Shi (Pet Evolve) (ES-1085) (Ch).nes",
    "mapper-162-WaixingFS304/Shu Ma Bao Bei (Digimon Crystal) (Ch) (Wxn).nes",
    "mapper-177-Hengedianzi/Xing He Zhan Shi (Ch).nes",
    "mapper-178-WaixingEdu/Xing Ji Zheng Ba (Ch).nes",
    "mapper-205-BMC-JC016/4-in-1 (K-3131GS, GN-45) [p1][!].zip",
    // Added at v3.7.2 (maintainer ruling, 2026-12-09): the first real-game run
    // of the BestEffort mapper 216. Both Videopoker Bonza images lay out only a
    // uniform grey backdrop at the final frame, as `docs/mappers.md` records.
    // This list's ratchet requires the best of the checkpoint frames and the
    // final frame (`best_frame_health`) to stay blank; the `.snap`
    // baseline hashes only the f900 and f1100 checkpoints (the same backdrop),
    // not the final frame. As with the Vs. DualSystem titles
    // (`screenshots/README.md`, "Known non-rendering frames").
    "mapper-216-Bonza/Videopoker Bonza (R) (REVA).nes",
    "mapper-216-Bonza/Videopoker Bonza (R) (REVB).nes",
    // Added at v3.7.4: HeeminTV's MMC5 PCM read-mode test, staged for its own
    // probe (`mmc5_pcmread.rs`). It is an audio test with no display: no CHR,
    // and its program only enables rendering to clock the MMC5 scanline IRQ
    // that paces the sample reads, so every frame is the backdrop by design.
    // Its `.snap` still pins the frame and the audio hash.
    "mmc5-pcmread/mmc5_pcmread_test.nes",
    "vs-system/GVS Balloon Fight (Dual).nes",
    "vs-system/GVS Balloon Fight.nes",
    "vs-system/GVS Mahjong.nes",
    "vs-system/GVS Tennis.nes",
    "vs-system/GVS Wrecking Crew (Dual).nes",
    "vs-system/GVS Wrecking Crew.nes",
    // Added at v3.8.0: 935aa436, a mis-headered dump. It is 32 separate NROM
    // programs, 31 of which draw when cut out with their own CHR-ROM; mapper 233
    // has CHR-RAM only and starts page 1's program in page 0. It was not blank
    // before because a wrong 233 ran it into a JAM (`docs/mappers.md`).
    "sha256:87f5111d08640ab2aa4b59a04b733ad2579208e65cd9f34fe5c9f82156729a83",
    // Added at v3.8.0: e7d7b49a, whose code contradicts itself and jams in its
    // first second on every mapper number that loads it (`docs/mappers.md`).
    "sha256:4329d4670b55da7387e6a5037ce4cf5146922865a7cccc6130185e6bc553c316",
];

/// Staged dumps that boot only with Famicom reset wiring (v3.2.0).
///
/// Each writes `$2000`, `$2001`, `$2005` or `$2006` within the first ~29,658
/// CPU cycles after power-on, the window in which a front-loading NES PPU
/// ignores those registers (NESdev "PPU power up state"). The Famicom does
/// not hold its PPU in reset, so on one the writes land and the game draws.
/// These are Famicom-market and Chinese-market carts that were never meant
/// for the NES, so the sweep boots them as a Famicom
/// ([`rustynes_core::ConsoleModel::Famicom`]) instead of listing them blank.
/// Until v3.2.0 all ten sat in [`KNOWN_BLANK`].
///
/// The list is a ratchet as well: each entry is ALSO booted on the default
/// NES model, and that boot must still be blank. A dump that starts drawing on
/// the NES model no longer needs Famicom wiring and fails the sweep until it
/// leaves this list. The frontend does not pick the model from the ROM (the
/// design in `ConsoleModel`'s docs: NES 2.0 cannot say which console a cart is
/// for); the player chooses Famicom in the settings.
const FAMICOM_WIRED: &[&str] = &[
    "mapper-015-Multicart15/Bio Hazard (Unl) [!].nes",
    "mapper-015-Multicart15/Xiao Au Jiang Wu (Ch) [!].nes",
    "mapper-139-Sachen8259C/Final Combat (Sachen-JAP) [!].zip",
    "mapper-162-WaixingFS304/Xi You Ji Hou Zhuan (Ch).nes",
    "mapper-164-WaixingFinalFantasy/Digital Dragon (Ch) [!].zip",
    "mapper-185-CNROM-Lock/Sansuu 1 Nen - Keisan Game (Japan).zip",
    "mapper-185-CNROM-Lock/Sansuu 2 Nen - Keisan Game (Japan).zip",
    "mapper-185-CNROM-Lock/Sansuu 3 Nen - Keisan Game (Japan).zip",
    // Added at v3.8.0: it copies its menu program out of CHR-ROM through
    // `$2006` / `$2007` one vertical blank after power-on.
    "mapper-205-BMC-JC016/0ba540125d6f.nes",
    "mapper-227-BMC-1200in1/Biohazard (China) (Unl) (En) (1.0).nes",
    "mapper-227-BMC-1200in1/Xiao Ao Jiang Wu (Ch) (Wxn).nes",
];

const DEFAULT_CAPTURE: InputScript = InputScript::RepeatStartTap {
    warmup: 240,
    period: 150,
    taps: 5,
    free_run: 300,
    checkpoints: &[900, 1100],
};

/// Per-ROM capture override.
///
/// The `RepeatStartTap` [`DEFAULT_CAPTURE`] is right for intro-heavy games, but
/// for a sizeable class of titles a START tap ADVANCES the title screen into a
/// black transition / blank menu, so the captured frame collapses. Those games
/// render a clean, regression-sensitive title screen with a passive idle (no
/// input) settled at a late frame instead. A handful need a longer idle to
/// clear a slow fade. This map keys the `external/`-relative ROM path to a
/// tailored [`InputScript`]; everything not listed uses [`DEFAULT_CAPTURE`].
///
/// These are accuracy-neutral capture-timing choices (the coverage harness is a
/// screenshot generator + boot-smoke net, not the `AccuracyCoin` oracle). Each
/// entry was verified to land on a meaningful rendered frame via the
/// `coverage_smoke` bin.
fn capture_override(rom_rel: &str) -> Option<InputScript> {
    // Titles that render a title/menu with a passive idle; a START tap would
    // advance past it into a blank transition.
    const IDLE: InputScript = InputScript::IdleOnly { frames: 700 };
    // A few titles need a longer fade to settle on the title screen.
    const IDLE_LONG: InputScript = InputScript::IdleOnly { frames: 1200 };
    // v3.2.0: the Subor keyboard cart draws its menu for 62 frames and then
    // blanks it (with no keyboard attached): f274 to f335 since v3.8.0's frame
    // parity, f316 to f377 before it, so neither the START taps nor a
    // 700-frame idle ends on it. It was first put in FAMICOM_WIRED, whose
    // ratchet refused it: on the NES model it draws the same menu.
    const SUBOR_MENU: InputScript = InputScript::Presses {
        presses: &[],
        frames: 320,
        checkpoints: &[100, 320],
    };
    // v3.2.0: mapper 230 (BestEffort). It powers on in *Contra*; RESET at f700
    // switches to the multicart chip and its menu, two held DOWNs reach entry
    // 5, *Sky Destroyer*, A launches it and START begins a game, in flight by
    // f3500. One run covers both chips, the reset toggle and the multicart
    // register. Moved here from `external_extended`, which may not hold a
    // BestEffort oracle (ADR 0011).
    const RESET_22_IN_1: InputScript = InputScript::Held {
        presses: &[
            (2300, Buttons::DOWN),
            (2400, Buttons::DOWN),
            (2600, Buttons::A),
            (2900, Buttons::START),
        ],
        hold: 10,
        resets: &[700],
        frames: 3500,
    };
    // v3.2.0: titles whose own title screen or attract mode draws only after a
    // long intro (a story crawl, a slow logo), past both IDLE and IDLE_LONG.
    // Each frame count was chosen by looking at the frames around it.
    const IDLE_1500: InputScript = InputScript::IdleOnly { frames: 1500 };
    const IDLE_1800: InputScript = InputScript::IdleOnly { frames: 1800 };
    // v3.2.0: Karnov. The default's five START taps PAUSE it in play (the
    // capture showed "PAUSE"); one tap starts the game, in play by f700.
    const ONE_START: InputScript = InputScript::Presses {
        presses: &[(300, Buttons::START)],
        frames: 1100,
        checkpoints: &[700, 1100],
    };
    let idle = [
        "mapper-000-NROM/Gyromite.nes",
        "mapper-001-MMC1/Dr. Mario.nes",
        "mapper-001-MMC1/Dragon Warrior.nes",
        "mapper-001-MMC1/Metroid.nes",
        "mapper-022-VRC2a/Ganbare Pennant Race! (J) [!].nes",
        "mapper-025-VRC2-VRC4/Ganbare Goemon Gaiden - Kieta Ougon Kiseru (Japan) (En) (0.99c).nes",
        "mapper-048-TaitoTC0690/Bakushou!! Jinsei Gekijou 3 (Japan).nes",
        "mapper-082-TaitoX1-017/Kyuukyoku Harikiri Koushien (Japan).nes",
        "mapper-082-TaitoX1-017/Kyuukyoku Harikiri Stadium III (Japan).nes",
        "mapper-085-VRC7/Lagrange Point (J) [!].nes",
        "mapper-085-VRC7/Lagrange Point (Japan) (En) (1.01).nes",
        "mapper-119-TQROM/High Speed (E) [!].nes",
        "mapper-119-TQROM/Pin Bot (E) [!].nes",
        // v3.2.0: the title (or, for Play Action Football, an intro cutscene)
        // instead of the menu or select screen the START taps reach.
        "mapper-011-ColorDreams/Castle of Deceit (USA) (Unl).nes",
        "mapper-118-TxSROM/Goal! Two.nes",
        "mapper-118-TxSROM/NES Play Action Football.nes",
        "mapper-118-TxSROM/Pro Sport Hockey.nes",
        "mapper-140-Jaleco140/Mississippi Satsujin Jiken (Japan) (Rev A).nes",
        "mapper-206-Namcot118/Family Circuit (Japan) (Namcot Collection).nes",
    ];
    let idle_long = [
        "mapper-001-MMC1/Tecmo Bowl.nes",
        // v3.2.0: DW3's stone title (the START taps reach the save menu) and
        // Babel no Tou's attract-mode play (they reach the floor select).
        "mapper-001-MMC1/Dragon Warrior III.nes",
        "mapper-206-Namcot118/Babel no Tou (Japan) (Namcot Collection).nes",
    ];
    match rom_rel {
        // DW4's title logo finishes drawing at about f1700.
        "mapper-001-MMC1/Dragon Warrior IV.nes" => return Some(IDLE_1800),
        // Armadillo's title follows a story crawl, from about f1400 (the START
        // taps reach a "Battle Box not connected" notice).
        "mapper-118-TxSROM/Armadillo (Japan).nes" => return Some(IDLE_1500),
        "mapper-206-Namcot118/Karnov.nes" => return Some(ONE_START),
        _ => {}
    }
    if rom_rel == "mapper-230-22in1-Reset/22-in-1 (Reset Based) [p1].zip" {
        return Some(RESET_22_IN_1);
    }
    if rom_rel == "mapper-015-Multicart15/Subor V1.0 (R).nes" {
        Some(SUBOR_MENU)
    } else if idle.contains(&rom_rel) {
        Some(IDLE)
    } else if idle_long.contains(&rom_rel) {
        Some(IDLE_LONG)
    } else {
        None
    }
}

/// Walk `tests/roms/external/` and return every staged `.nes` ROM as a
/// path RELATIVE to that `external/` root (e.g.
/// `mapper-000-NROM/Donkey Kong.nes`), sorted for deterministic test
/// ordering + stable PNG-dump / snapshot iteration.
///
/// Only `mapper-*` (plus the special `fds` / `pc10` / `vs-system`)
/// sub-directories are walked, one level deep — the ROM corpus layout is
/// always `external/<dir>/<rom>.<ext>`. Every loadable form the frontend
/// accepts is discovered (T-PS-059): iNES (`.nes`), UNIF (`.unf` / `.unif`),
/// FDS disk images (`.fds`), and `.zip` / `.7z` archives (the No-Intro
/// distribution form) — `run_capture_opt` (via `common::external::load_nes`)
/// mirrors the frontend's load dispatch, unwrapping an archive to its first
/// NES/FDS/UNIF entry and routing an FDS disk through `Nes::from_disk` with a
/// resolved BIOS. So a ROM left zipped, or an `.fds` disk, gets a boot
/// screenshot just like a loose `.nes`.
fn discover_external_roms_raw() -> Vec<String> {
    let root = external_root();
    let mut out: Vec<String> = Vec::new();
    let Ok(entries) = fs::read_dir(&root) else {
        // No external/ tree at all (fresh checkout) — return empty so
        // the caller skips cleanly.
        return out;
    };
    let mut subdirs: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    subdirs.sort();
    for dir in subdirs {
        let Ok(files) = fs::read_dir(&dir) else {
            continue;
        };
        let dir_name = dir
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_string();
        let mut roms: Vec<String> = files
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.is_file()
                    && p.extension().is_some_and(|e| {
                        // v1.6.0 (E2): UNIF (.unf/.unif) dumps are boot-captured
                        // alongside iNES (.nes) ones. T-PS-059: also FDS disk
                        // images (.fds) and .zip / .7z archives, so a ROM left
                        // in any loadable form gets a boot screenshot. load_nes
                        // unwraps the archive / routes the FDS disk.
                        e.eq_ignore_ascii_case("nes")
                            || e.eq_ignore_ascii_case("unf")
                            || e.eq_ignore_ascii_case("unif")
                            || e.eq_ignore_ascii_case("fds")
                            || e.eq_ignore_ascii_case("zip")
                            || e.eq_ignore_ascii_case("7z")
                    })
            })
            .filter_map(|p| {
                p.file_name()
                    .and_then(|s| s.to_str())
                    .map(|name| format!("{dir_name}/{name}"))
            })
            .collect();
        roms.sort();
        out.extend(roms);
    }
    out
}

/// Every staged ROM, with snapshot-id collisions resolved. This is what the
/// sweep runs; [`discover_external_roms_raw`] is what it found before
/// [`dedupe_colliding_ids`] had a say, and the two are kept separate so a test
/// can assert something about the raw corpus that deduplication would otherwise
/// have made true by construction.
fn discover_external_roms() -> Vec<String> {
    dedupe_colliding_ids(discover_external_roms_raw())
}

/// Collapse ROMs that share a [`snapshot_id`], or fail loudly if they cannot be.
///
/// Two staged files can normalise to one id even after the extension is folded
/// in, because the id sanitiser maps every non-alphanumeric run to a single `_`:
/// `Magic Dragon (Unl).nes` and `Magic Dragon _Unl_.nes` are distinct files with
/// the same id. Left alone that is *permanent* -- both write the same snapshot
/// with a different `rom=` line, so exactly one of the pair mismatches on every
/// run and blessing one breaks the other. That is the same failure the extension
/// suffix was added to fix, arriving by a second route, and it is invisible in
/// the output because a mismatch looks like ordinary baseline drift.
///
/// When the colliding files are **byte-identical** -- which is what a sanitised
/// duplicate of an existing dump is -- one baseline is the correct answer for
/// both, so the lexicographically-first path is kept and the rest are dropped
/// with a note. When they **differ**, no single baseline can be right and the
/// sweep aborts naming the paths, because that needs a human to rename or
/// remove one, not a silent choice made here.
fn dedupe_colliding_ids(roms: Vec<String>) -> Vec<String> {
    dedupe_colliding_ids_in(&external_root(), roms)
}

/// [`dedupe_colliding_ids`] against an explicit corpus root, so the collision
/// handling is testable without staging colliding ROMs in the real corpus. The
/// staged corpus is currently 1:1 (691 files, 691 ids), which is exactly why
/// this needs its own test: a safety net nothing exercises is decoration.
fn dedupe_colliding_ids_in(root: &Path, roms: Vec<String>) -> Vec<String> {
    use std::collections::BTreeMap;

    let mut by_id: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for rom in roms {
        by_id.entry(snapshot_id(&rom)).or_default().push(rom);
    }

    let mut kept = Vec::new();
    let mut conflicts = Vec::new();
    for (id, mut group) in by_id {
        if group.len() > 1 {
            group.sort();
            let digests: Vec<Option<[u8; 32]>> =
                group.iter().map(|r| file_digest(&root.join(r))).collect();
            let all_same = digests.windows(2).all(|w| w[0].is_some() && w[0] == w[1]);
            if all_same {
                eprintln!(
                    "[external_coverage] snapshot id `{id}` is shared by {} byte-identical \
                     staged files; keeping `{}` and skipping the rest: {:?}",
                    group.len(),
                    group[0],
                    &group[1..]
                );
            } else {
                conflicts.push(format!("  id `{id}` <- {group:?}"));
                continue;
            }
        }
        kept.push(group.swap_remove(0));
    }

    assert!(
        conflicts.is_empty(),
        "external_coverage: {} snapshot id(s) are shared by staged ROMs whose CONTENTS differ, \
         so no single baseline can be correct for them and each run would report a spurious \
         mismatch. Rename or remove one of each set:\n{}",
        conflicts.len(),
        conflicts.join("\n")
    );

    kept.sort();
    kept
}

/// SHA-256 of a file, or `None` if it cannot be read.
fn file_digest(path: &Path) -> Option<[u8; 32]> {
    use sha2::{Digest, Sha256};
    let bytes = std::fs::read(path).ok()?;
    Some(Sha256::digest(bytes).into())
}

/// Resolve `<workspace>/tests/roms/external/`.
fn external_root() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .join("tests")
        .join("roms")
        .join("external")
}

/// Single auto-discovering coverage test.
///
/// v2.3.4 — narrow the sweep to the ROMs whose paths contain any of the
/// comma-separated needles in `RUSTYNES_COVERAGE_FILTER` (case-insensitive).
///
/// The full sweep is **699 ROMs x ~1,290 boot frames == ~900k emulated frames,
/// about 70 minutes single-threaded** (108 minutes in the v3.7.0 release
/// suite, on 819 staged ROMs; v3.7.1 runs the boots in parallel, see
/// `RUSTYNES_COVERAGE_JOBS`). That is the right cost for a release
/// gate and the wrong cost for the loop you actually work in — diagnosing one
/// drifted baseline should not require re-booting the entire corpus, and
/// before this the only way to re-check one ROM was to run all of them.
///
/// Matching is a plain substring over the ROM's path relative to
/// `tests/roms/external/`, so the useful granularities all fall out of one
/// mechanism: a family (`mapper-250`), a directory (`pc10`), a specific title
/// (`Power Blade`), or several at once (`pc10,mapper-250`).
///
/// ```text
/// RUSTYNES_COVERAGE_FILTER=pc10 cargo test -p rustynes-test-harness \
///     --features test-roms,commercial-roms --test external_coverage
/// ```
///
/// Unset (the default) runs everything, so the gate is unchanged. An
/// unmatched filter is a hard failure rather than a silent pass: a typo that
/// quietly ran zero ROMs and reported green is exactly the "the suite is fine"
/// answer that hides a red net.
fn apply_filter(all: Vec<String>) -> Vec<String> {
    let Ok(raw) = std::env::var("RUSTYNES_COVERAGE_FILTER") else {
        return all;
    };
    let needles: Vec<String> = raw
        .split(',')
        .map(|n| n.trim().to_ascii_lowercase())
        .filter(|n| !n.is_empty())
        .collect();
    if needles.is_empty() {
        return all;
    }
    let total = all.len();
    let kept: Vec<String> = all
        .into_iter()
        .filter(|rom| {
            let hay = rom.to_ascii_lowercase();
            needles.iter().any(|n| hay.contains(n.as_str()))
        })
        .collect();
    assert!(
        !kept.is_empty(),
        "RUSTYNES_COVERAGE_FILTER={raw:?} matched none of the {total} staged ROMs. \
         Refusing to report a green run over an empty set — check the spelling, or \
         unset the variable to sweep everything."
    );
    eprintln!(
        "[external_coverage] filter {raw:?} -> {} of {total} staged ROM(s)",
        kept.len()
    );
    kept
}

/// Walks every staged ROM, runs the default boot capture, and applies
/// the two checks documented at the top of this file: (1) the shared
/// blank / few-colour health verdict, and (2) the derived `insta`
/// snapshot comparison. Per-ROM assertion panics are caught and
/// aggregated so one missing/mismatched baseline (or one blank boot)
/// does not hide the rest — the final panic message lists EVERY failing
/// ROM with its reason.
///
/// v3.7.1: the boots run on `RUSTYNES_COVERAGE_JOBS` worker threads
/// (default: the available parallelism; `1` is the old serial sweep), and
/// the outcomes are reported in corpus order, so the reported SKIP lines,
/// the failure list and the ratchet read the same either way. A line a
/// worker prints itself while booting (`load_nes`'s "FDS disk but no BIOS"
/// SKIP) appears in completion order, and can interleave.
///
/// Skips cleanly (prints a SKIP line, passes) when no ROMs are staged,
/// so a fresh checkout without the gitignored dumps stays green.
#[test]
fn external_coverage_boot_smoke() {
    let all = discover_external_roms();
    let roms = apply_filter(all);
    if roms.is_empty() {
        eprintln!(
            "[external_coverage] SKIP: no ROMs staged under {} — \
             stage commercial dumps per-mapper to populate this coverage net.",
            external_root().display()
        );
        return;
    }

    eprintln!(
        "[external_coverage] discovered {} staged ROM(s); running default \
         boot capture for each.",
        roms.len()
    );

    // v3.7.1 (`T-TEST-COVERAGE-PARALLEL`): the boots run on worker threads.
    // Each builds its own `Nes` and determinism holds per ROM, so the order
    // they run in changes no result; `parallel_map_ordered` hands them out by
    // index and returns the outcomes in the corpus order, so everything below
    // (the SKIP lines this loop prints, the failure list, the ratchet) reads
    // exactly as the serial sweep's did. Lines a worker prints during its own
    // boot (`load_nes`'s missing-BIOS SKIP) come out in completion order.
    // `RUSTYNES_COVERAGE_JOBS=1` runs it serially.
    let jobs = coverage_jobs();
    eprintln!("[external_coverage] {jobs} worker thread(s)");
    let outcomes = parallel_map_ordered(&roms, jobs, |rom_rel| boot_one(rom_rel));

    let mut failures: Vec<String> = Vec::new();
    let mut blank_seen: Vec<&str> = Vec::new();
    for (rom_rel, outcome) in roms.iter().zip(outcomes) {
        let id = snapshot_id(rom_rel);
        match outcome {
            BootOutcome::Unsupported(why) => {
                eprintln!("[external_coverage] SKIP {rom_rel}: {why}.");
            }
            // Snapshot passed AND frame not blank.
            BootOutcome::Pass => {}
            // ROM was an FDS disk with no resolvable BIOS — clean skip.
            BootOutcome::FdsWithoutBios => {
                eprintln!("[external_coverage] SKIP {rom_rel}: FDS disk, no BIOS resolved.");
            }
            // Snapshot passed but the final frame was blank/few-colour.
            BootOutcome::Blank(reason) => {
                if KNOWN_BLANK.iter().any(|k| is_known_blank(k, rom_rel)) {
                    blank_seen.push(rom_rel.as_str());
                } else {
                    failures.push(format!("{rom_rel}  (snapshot id: {id}) — {reason}"));
                }
            }
            // run_capture panicked (read/parse) or insta panicked
            // (baseline mismatch / missing in normal mode).
            BootOutcome::Failed => {
                failures.push(format!(
                    "{rom_rel}  (snapshot id: {id}) — snapshot mismatch or boot panic"
                ));
            }
        }
    }

    // The other half of the ratchet: a listed ROM that was swept and did not
    // come back blank now renders, and the list must say so.
    for known in KNOWN_BLANK {
        if roms.iter().any(|r| is_known_blank(known, r))
            && !blank_seen.iter().any(|r| is_known_blank(known, r))
        {
            failures.push(format!(
                "{known} is in KNOWN_BLANK but no longer boots blank; remove it from the list"
            ));
        }
    }

    assert!(
        failures.is_empty(),
        "external_coverage: {} of {} staged ROM(s) failed their boot coverage \
         check (blank frame and/or baseline mismatch; re-bless baselines with \
         INSTA_UPDATE=auto … --test external_coverage, then `cargo insta \
         accept`):\n  {}",
        failures.len(),
        roms.len(),
        failures.join("\n  "),
    );
}

/// Whether a [`KNOWN_BLANK`] entry names this staged ROM: by its whole path, or
/// by the SHA-256 in its baseline, which the sweep has just compared with the
/// file's own.
fn is_known_blank(entry: &str, rom_rel: &str) -> bool {
    entry
        .strip_prefix("sha256:")
        .map_or(entry == rom_rel, |sha| {
            baseline_text(rom_rel).is_some_and(|text| {
                text.lines()
                    .any(|line| line.strip_prefix("rom_sha256=") == Some(sha))
            })
        })
}

/// The committed baseline of a staged ROM.
fn baseline_text(rom_rel: &str) -> Option<String> {
    let name = format!("external_coverage__{}.snap", snapshot_id(rom_rel));
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots");
    std::fs::read_to_string(dir.join(name)).ok()
}

/// A `sha256:` entry names one dump and no other. Runs without any ROM.
#[test]
fn a_known_blank_hash_names_exactly_one_baseline() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots");
    let roms: Vec<String> = std::fs::read_dir(dir)
        .expect("the snapshots directory")
        .filter_map(|entry| {
            let path = entry.expect("a directory entry").path();
            let name = path.file_name()?.to_str()?;
            if !name.starts_with("external_coverage__") {
                return None;
            }
            let text = std::fs::read_to_string(&path).expect("a readable baseline");
            text.lines()
                .find_map(|l| l.strip_prefix("rom=").map(str::to_owned))
        })
        .collect();
    let hashes: Vec<_> = KNOWN_BLANK
        .iter()
        .filter(|k| k.starts_with("sha256:"))
        .collect();
    for entry in hashes {
        let named = roms.iter().filter(|r| is_known_blank(entry, r)).count();
        assert_eq!(named, 1, "{entry}");
    }
    assert!(is_known_blank("a/b.nes", "a/b.nes"));
    assert!(!is_known_blank("a/b", "a/b.nes"), "no prefix match");
}

/// What one ROM's boot check came to (`boot_one`).
enum BootOutcome {
    /// On the `UNSUPPORTED` list, with the reason.
    Unsupported(&'static str),
    /// Snapshot matched and the boot drew a picture.
    Pass,
    /// An FDS disk on a checkout with no BIOS: a clean skip.
    FdsWithoutBios,
    /// Snapshot matched but the best frame was blank or few-colour.
    Blank(String),
    /// A boot panic or a snapshot mismatch.
    Failed,
}

/// Boot one staged ROM and check it, catching its panics so the sweep runs
/// to the end. The body is the serial sweep's loop body, unchanged; it
/// touches nothing shared but the snapshot files, each its own (the corpus
/// is 1:1, ROM to snapshot id, which the collision tests below guard).
fn boot_one(rom_rel: &str) -> BootOutcome {
    if let Some((_, why)) = UNSUPPORTED.iter().find(|(r, _)| *r == rom_rel) {
        return BootOutcome::Unsupported(why);
    }
    // Catch the per-ROM assertion panic (insta panics on a baseline
    // mismatch in normal mode; in INSTA_UPDATE=auto/always it writes
    // a .snap.new and does NOT panic) so the loop runs to completion
    // and we can report ALL failures at once. A ROM-read / parse
    // panic inside run_capture is caught here too and surfaces as a
    // clear per-ROM failure line.
    let rom = rom_rel.to_string();
    let snap = snapshot_id(rom_rel);
    let capture_script = capture_override(rom_rel).unwrap_or(DEFAULT_CAPTURE);
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
        move || -> Result<Option<()>, String> {
            let famicom = FAMICOM_WIRED.contains(&rom.as_str());
            let model = if famicom {
                ConsoleModel::Famicom
            } else {
                ConsoleModel::Nes
            };
            // The FAMICOM_WIRED ratchet: on the NES model the same boot
            // must still be blank, or the entry is no longer needed. It runs
            // FIRST so the frames `RUSTYNES_DUMP_FRAMES` writes for review
            // are the Famicom boot's, which overwrites them.
            if famicom {
                let nes_boot = run_capture_model(&rom, capture_script, ConsoleModel::Nes)
                    .expect("a FAMICOM_WIRED entry is a cartridge, not an FDS disk");
                if !nes_boot.best_frame_health.looks_blank() {
                    return Err("in FAMICOM_WIRED but also draws on the NES model; \
                         remove it from the list"
                        .to_string());
                }
            }
            // FDS disk on a BIOS-less checkout -> clean skip (Ok(None)).
            let Some(capture) = run_capture_model(&rom, capture_script, model) else {
                return Ok(None);
            };

            // (1) Blank / few-colour health — the shared coverage
            // heuristic. A real boot draws dozens of colours; a
            // crashed / never-rendered one collapses to the backdrop.
            // We do NOT panic on a blank frame (so the snapshot still
            // gets a chance to bless / compare); instead we record it
            // and surface it in the aggregated failure list.
            // v2.3.4 — judge the BEST frame the capture saw, not the one it
            // happened to stop on. The check exists to catch a boot that
            // never rendered; a boot that crashed or hung shows nothing at
            // every checkpoint, while a healthy ROM whose script ends on a
            // dark transition (Solstice: full title at f1100, uniform black
            // at the final frame) is not a failure and was being reported as
            // one.
            let health = capture.best_frame_health;
            let blank = if health.looks_blank() {
                Some(format!(
                    "blank/few-colour boot: {} distinct colour(s), \
                     dominant {:.1}% of frame",
                    health.distinct_colors,
                    health.dominant_fraction * 100.0
                ))
            } else {
                None
            };

            // (2) Baseline snapshot comparison.
            let mut text = snapshot_text(&rom, capture_script, &capture);
            if famicom {
                text.insert_str(0, "console: Famicom (FAMICOM_WIRED)\n");
            }
            insta::assert_snapshot!(snap.as_str(), text);

            // Snapshot passed; report the health verdict (if blank).
            blank.map_or(Ok(Some(())), Err)
        },
    ));
    match result {
        Ok(Ok(Some(()))) => BootOutcome::Pass,
        Ok(Ok(None)) => BootOutcome::FdsWithoutBios,
        Ok(Err(reason)) => BootOutcome::Blank(reason),
        Err(_) => BootOutcome::Failed,
    }
}

/// Worker threads for the sweep: `RUSTYNES_COVERAGE_JOBS` when it is a
/// positive number, else the machine's available parallelism.
fn coverage_jobs() -> usize {
    std::env::var("RUSTYNES_COVERAGE_JOBS")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|&n| n > 0)
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, usize::from))
}

/// `items.iter().map(f).collect()`, on up to `jobs` threads: each takes the
/// next unclaimed index, so a slow item never holds up the rest, and the
/// results come back in `items`' order whatever order they finished in.
/// `jobs == 1` (or one item) runs on the calling thread.
fn parallel_map_ordered<T: Sync, R: Send>(
    items: &[T],
    jobs: usize,
    f: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let jobs = jobs.clamp(1, items.len().max(1));
    if jobs == 1 {
        return items.iter().map(&f).collect();
    }
    let next = AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<R>>> = items.iter().map(|_| Mutex::new(None)).collect();
    std::thread::scope(|scope| {
        for _ in 0..jobs {
            std::thread::Builder::new()
                // The emulator's deepest paths want more than the 2 MiB a
                // spawned thread gets by default; the test threads run them
                // on the same budget, so match what cargo test gives.
                .stack_size(8 << 20)
                .spawn_scoped(scope, || {
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        let Some(item) = items.get(i) else { break };
                        let r = f(item);
                        *slots[i].lock().expect("a slot lock") = Some(r);
                    }
                })
                .expect("spawn a coverage worker");
        }
    });
    slots
        .into_iter()
        .map(|m| {
            m.into_inner()
                .expect("a slot lock")
                .expect("every item ran")
        })
        .collect()
}

/// v3.7.1 (`T-TEST-COVERAGE-PARALLEL`) — the parallel map returns every
/// result in input order for any worker count, however the items' run times
/// differ, and runs each item exactly once. Needs no staged ROM.
#[test]
fn parallel_map_ordered_keeps_input_order_and_runs_each_item_once() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let items: Vec<u64> = (0..50).collect();
    let serial: Vec<u64> = items.iter().map(|i| i * 2).collect();
    for jobs in [1, 2, 3, 16, 200] {
        let calls = AtomicUsize::new(0);
        let got = parallel_map_ordered(&items, jobs, |&i| {
            calls.fetch_add(1, Ordering::Relaxed);
            // Later items finish first, so completion order is reversed.
            std::thread::sleep(std::time::Duration::from_micros(50 * (50 - i)));
            i * 2
        });
        assert_eq!(got, serial, "{jobs} jobs");
        assert_eq!(calls.load(Ordering::Relaxed), items.len(), "{jobs} jobs");
    }
    assert_eq!(
        parallel_map_ordered(&[] as &[u64], 4, |&i| i),
        Vec::<u64>::new()
    );
}

/// The skip list above is honest only while each entry is actually refused.
/// Runs wherever the dump is staged; silent where it is not.
#[test]
fn unsupported_dumps_are_still_refused() {
    for (rel, why) in UNSUPPORTED {
        let path = external_root().join(rel);
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        assert!(
            rustynes_core::Nes::from_rom(&bytes).is_err(),
            "{rel} now parses; remove it from UNSUPPORTED ({why}) and bless its snapshot"
        );
    }
}

// ---------------------------------------------------------------------------
// Snapshot-id collision handling.
//
// These run without any staged ROM, against a temp corpus, because the real
// corpus is deliberately 1:1 (691 files, 691 ids) after the duplicate cleanup --
// so nothing in the sweep exercises this path any more. It is a regression net
// for a failure that has now arrived twice by two different routes (archive
// forms sharing a stem, then sanitized filename copies), and both times it
// presented as ordinary baseline drift rather than as an error.
// ---------------------------------------------------------------------------

/// Build a throwaway corpus root and return its path plus the relative names.
fn stage_tmp_corpus(tag: &str, files: &[(&str, &[u8])]) -> PathBuf {
    let root = std::env::temp_dir().join(format!("rustynes-coverage-collide-{tag}"));
    let _ = std::fs::remove_dir_all(&root);
    for (rel, bytes) in files {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(&path, bytes).expect("write");
    }
    root
}

#[test]
fn byte_identical_files_sharing_a_snapshot_id_collapse_to_one() {
    // `(Unl)` and `_Unl_` normalise to the same id, and both are `.nes`, so the
    // extension suffix cannot separate them. Same bytes => one baseline is the
    // right answer for both.
    let root = stage_tmp_corpus(
        "identical",
        &[
            ("m107/Magic Dragon (Unl).nes", b"ROMBYTES"),
            ("m107/Magic Dragon _Unl_.nes", b"ROMBYTES"),
            ("m107/Other Game.nes", b"DIFFERENT"),
        ],
    );
    let roms = vec![
        "m107/Magic Dragon (Unl).nes".to_string(),
        "m107/Magic Dragon _Unl_.nes".to_string(),
        "m107/Other Game.nes".to_string(),
    ];
    assert_eq!(snapshot_id(&roms[0]), snapshot_id(&roms[1]), "premise");

    let kept = dedupe_colliding_ids_in(&root, roms);
    assert_eq!(
        kept.len(),
        2,
        "the colliding pair must collapse to one entry"
    );
    assert!(
        kept.contains(&"m107/Magic Dragon (Unl).nes".to_string()),
        "the lexicographically-first path is the one kept, so the `rom=` line in \
         an already-blessed baseline stays correct: {kept:?}"
    );
    assert!(kept.contains(&"m107/Other Game.nes".to_string()));
}

#[test]
#[should_panic(expected = "whose CONTENTS differ")]
fn differing_files_sharing_a_snapshot_id_abort_the_sweep() {
    // Different bytes cannot share a baseline, so this must be loud rather than
    // silently picking one -- picking one is what produced a permanent,
    // un-blessable mismatch on every run the last two times.
    let root = stage_tmp_corpus(
        "differing",
        &[
            ("m107/Magic Dragon (Unl).nes", b"ROM-A"),
            ("m107/Magic Dragon _Unl_.nes", b"ROM-B"),
        ],
    );
    let roms = vec![
        "m107/Magic Dragon (Unl).nes".to_string(),
        "m107/Magic Dragon _Unl_.nes".to_string(),
    ];
    let _ = dedupe_colliding_ids_in(&root, roms);
}

#[test]
fn a_corpus_without_collisions_passes_through_unchanged() {
    let root = stage_tmp_corpus("clean", &[("m000/A.nes", b"A"), ("m000/B.nes", b"B")]);
    let roms = vec!["m000/A.nes".to_string(), "m000/B.nes".to_string()];
    assert_eq!(dedupe_colliding_ids_in(&root, roms.clone()), roms);
}

#[test]
fn the_staged_corpus_has_no_snapshot_id_collisions() {
    // Standing assertion on the real corpus: after the v2.3.4 cleanup it is 1:1,
    // and a future staging mistake should surface here rather than as drift.
    // RAW, deliberately: `discover_external_roms()` runs the deduper, so
    // asserting uniqueness on its output only proves the deduper returned unique
    // ids -- true by construction, and a test that cannot fail.
    let roms = discover_external_roms_raw();
    let mut ids: Vec<String> = roms.iter().map(|r| snapshot_id(r)).collect();
    ids.sort();
    let before = ids.len();
    ids.dedup();
    assert_eq!(
        before,
        ids.len(),
        "{} staged ROM(s) share a snapshot id BEFORE deduplication. The deduper \
             will collapse byte-identical ones, but the corpus is meant to be 1:1 -- \
             a new collision means a duplicate or a near-duplicate filename was staged.",
        before - ids.len()
    );
}

// ---------------------------------------------------------------------------
// v3.8.0: say how many committed baselines had no ROM to check.
//
// Everything above walks the staged ROMs, so a baseline whose ROM is missing is
// never looked at and the run still passes. That is right for a corpus smaller
// than the one the baselines came from, but a ROM that goes missing from a
// corpus that had it looks exactly the same: fourteen games went unchecked that
// way. So the run states the number. It never fails on it.
// ---------------------------------------------------------------------------

/// The three test files whose baselines name a ROM under `external/`.
const CORPUS_SUITES: [&str; 3] = [
    "external_coverage",
    "external_extended",
    "external_real_games",
];

/// One suite's baselines, and the ROMs they name that are not staged.
#[derive(Debug, Default, PartialEq, Eq)]
struct SuiteGap {
    /// Baselines that name a ROM. The few that do not (the mapper 157 card
    /// tests record a decoded card instead) are left out.
    baselines: usize,
    /// The `rom=` path of each baseline whose file is absent, sorted.
    missing: Vec<String>,
}

/// Compare the baselines in `snapshots` with the files under `corpus`, one
/// entry per [`CORPUS_SUITES`] item. `None` when nothing is staged at all (a
/// fresh checkout, or CI), where every baseline is skipped by design.
fn baselines_without_a_rom(snapshots: &Path, corpus: &Path) -> Option<Vec<SuiteGap>> {
    fs::read_dir(corpus).ok()?.next()?.ok()?;
    let mut gaps: Vec<SuiteGap> = CORPUS_SUITES.iter().map(|_| SuiteGap::default()).collect();
    for entry in fs::read_dir(snapshots).ok()?.filter_map(Result::ok) {
        let name = entry.file_name();
        // Not the `.snap.new` files of a run that found a difference.
        let Some((suite, _)) = name
            .to_str()
            .and_then(|n| n.strip_suffix(".snap"))
            .and_then(|n| n.split_once("__"))
        else {
            continue;
        };
        let Some(i) = CORPUS_SUITES.iter().position(|s| *s == suite) else {
            continue;
        };
        let Ok(text) = fs::read_to_string(entry.path()) else {
            continue;
        };
        let Some(rom) = text.lines().find_map(|l| l.strip_prefix("rom=")) else {
            continue;
        };
        gaps[i].baselines += 1;
        if !corpus.join(rom).is_file() {
            gaps[i].missing.push(rom.to_string());
        }
    }
    for gap in &mut gaps {
        gap.missing.sort();
    }
    Some(gaps)
}

/// Print the count for this machine's corpus. `RUSTYNES_COVERAGE_LIST_MISSING=1`
/// adds the paths.
///
/// Written to the stderr handle and not with `eprintln!`, because libtest
/// captures the print macros and shows them only for a test that fails.
#[test]
fn baselines_whose_rom_is_missing_are_reported() {
    use std::io::Write;
    let snapshots = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots");
    let Some(gaps) = baselines_without_a_rom(&snapshots, &external_root()) else {
        return;
    };
    let mut out = std::io::stderr().lock();
    for (suite, gap) in CORPUS_SUITES.iter().zip(&gaps) {
        let _ = writeln!(
            out,
            "[{suite}] snapshots skipped, ROM missing: {} of {}",
            gap.missing.len(),
            gap.baselines
        );
        if std::env::var("RUSTYNES_COVERAGE_LIST_MISSING").is_ok_and(|v| v == "1") {
            for rom in &gap.missing {
                let _ = writeln!(out, "    {rom}");
            }
        }
    }
}

#[test]
fn a_baseline_is_counted_missing_only_when_its_rom_is_absent() {
    let root = stage_tmp_corpus(
        "missing-rom",
        &[
            ("corpus/mapper-000/Here.nes", b"x"),
            (
                "snaps/external_coverage__a.snap",
                b"---\n---\nrom=mapper-000/Here.nes\n",
            ),
            (
                "snaps/external_coverage__b.snap",
                b"---\n---\nrom=mapper-000/Gone.nes\n",
            ),
            (
                "snaps/external_extended__c.snap",
                b"---\n---\nconsole: Famicom\nrom=mapper-001/Gone.nes\n",
            ),
            ("snaps/external_extended__card.snap", b"---\n---\ncard=1\n"),
            (
                "snaps/visual_regression__d.snap",
                b"---\n---\nrom=mapper-000/Other.nes\n",
            ),
        ],
    );
    let gaps = baselines_without_a_rom(&root.join("snaps"), &root.join("corpus"))
        .expect("a staged corpus");
    let gap = |baselines, missing: &[&str]| SuiteGap {
        baselines,
        missing: missing.iter().map(ToString::to_string).collect(),
    };
    assert_eq!(
        gaps,
        [
            gap(2, &["mapper-000/Gone.nes"]),
            gap(1, &["mapper-001/Gone.nes"]),
            gap(0, &[]),
        ]
    );
    assert_eq!(
        baselines_without_a_rom(&root.join("snaps"), &root.join("no-corpus")),
        None,
        "nothing staged: every baseline is skipped by design, so no count"
    );
}
