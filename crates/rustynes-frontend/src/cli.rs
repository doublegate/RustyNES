//! v1.4.0 "Fidelity" Workstream H — native CLI / terminal help & argument UX.
//!
//! Replaces the hand-rolled argv parser (`main.rs`, "no clap in v0") with a
//! clap 4 derive `Command` that preserves the historical contract:
//!
//! - `rustynes <ROM>` loads + runs the ROM (positional).
//! - `rustynes` with no ROM opens the window on the always-on egui shell with
//!   no cartridge loaded (v3.7.2, the "bare launch"; [`Cli::windowed_launch`]),
//!   from which the File menu, F12 or drag-and-drop load one. Until v3.7.2 it
//!   printed the long help and exited 2, so a desktop launcher's
//!   `Exec=rustynes %f` started without a file failed outright.
//! - a bad argument exits with code 2 (clap's default usage-error code).
//!
//! It adds `rustynes help [<topic>]` (and `--interactive`), shell completions
//! (`rustynes completions <shell>`), `-V`/`--version`, and a styled `--help`.
//!
//! **Native-only.** The wasm entry point is an empty shim (a browser tab has no
//! terminal); the clap / ratatui / crossterm dep cluster is gated out of the
//! wasm target in `Cargo.toml`. This whole module is therefore declared under
//! `#[cfg(not(target_arch = "wasm32"))]` in `lib.rs`. Zero determinism surface:
//! everything here runs before any emulation.

use std::path::PathBuf;

use clap::builder::styling::{AnsiColor, Effects, Styles};
use clap::{ColorChoice, CommandFactory, Parser, Subcommand, ValueEnum};

/// Build the clap colour palette for the help / usage output.
///
/// Separated out so the clap `Command` carries it and so a test can
/// assert the styled help renders. clap + anstream honour `NO_COLOR` and the
/// `--color` choice automatically.
#[must_use]
pub fn cli_styles() -> Styles {
    Styles::styled()
        .header(AnsiColor::Green.on_default() | Effects::BOLD)
        .usage(AnsiColor::Green.on_default() | Effects::BOLD)
        .literal(AnsiColor::Cyan.on_default() | Effects::BOLD)
        .placeholder(AnsiColor::Cyan.on_default())
        .valid(AnsiColor::Green.on_default())
        .invalid(AnsiColor::Yellow.on_default())
        .error(AnsiColor::Red.on_default() | Effects::BOLD)
}

/// The colored "Examples" + "Keyboard" footer shown under `--help`.
///
/// `color-print`'s `cstr!` expands the HTML-like tags into ANSI at compile time;
/// clap renders the `&'static str` as a `StyledStr`
/// and strips the colour when output is not a TTY / `NO_COLOR` is set.
const AFTER_HELP: &str = color_print::cstr!(
    "<bold><underline>Examples:</underline></bold>
  <cyan>rustynes</cyan> <cyan!>game.nes</cyan!>            Load and run a ROM
  <cyan>rustynes</cyan>                     Open with no ROM (File menu / F12 to load one)
  <cyan>rustynes</cyan> <cyan!>help mappers</cyan!>        Show the supported-mapper reference
  <cyan>rustynes</cyan> <cyan!>help</cyan!>                Browse all help topics (interactive on a TTY)
  <cyan>rustynes</cyan> <cyan!>completions fish</cyan!>    Print a shell-completion script

<bold><underline>Keyboard (P1):</underline></bold>
  <cyan!>Arrows</cyan!> D-pad   <cyan!>Z</cyan!> A   <cyan!>X</cyan!> B   <cyan!>Enter</cyan!> Start   <cyan!>RShift</cyan!> Select
  <cyan!>F1</cyan!> save state   <cyan!>F4</cyan!> load state   <cyan!>F12</cyan!> open ROM   <cyan!>Esc</cyan!> quit
  Run <cyan>rustynes help hotkeys</cyan> for the full table.

See <cyan>rustynes help &lt;topic&gt;</cyan> for: controls, hotkeys, gamepad, features, mappers, config, scripting, netplay, about."
);

/// `RustyNES` — a cycle-accurate Nintendo Entertainment System emulator.
#[derive(Debug, Parser)]
#[command(
    name = "rustynes",
    bin_name = "rustynes",
    version,
    author,
    about = "RustyNES — a cycle-accurate NES / Famicom emulator (winit + wgpu + cpal + egui).",
    long_about = "RustyNES — a cycle-accurate Nintendo Entertainment System emulator written in \
                  pure Rust.\n\nPass a ROM path to load and run it, or none to open the window \
                  with no ROM loaded. Either way you can load ROMs from the File menu, \
                  with F12, or by drag-and-drop.",
    after_help = AFTER_HELP,
    styles = cli_styles(),
    disable_help_subcommand = true,
)]
pub struct Cli {
    /// Path to the `.nes` / `.fds` / `.zip` / `.nsf` ROM to load and run.
    ///
    /// Optional: without it the window opens with no ROM loaded. Load ROMs
    /// from the File menu, with F12, or by drag-and-drop.
    #[arg(value_name = "ROM", value_hint = clap::ValueHint::FilePath)]
    pub rom: Option<PathBuf>,

    /// Control when colored output is used (also honours `NO_COLOR`).
    #[arg(long, value_name = "WHEN", value_enum, default_value_t = ColorWhen::Auto, global = true)]
    pub color: ColorWhen,

    /// Time the session against a speedrun splits file (RAM predicates in
    /// the `RetroAchievements` condition grammar; see
    /// `docs/memory-export-interface.md`).
    #[arg(long, value_name = "FILE", value_hint = clap::ValueHint::FilePath)]
    pub splits: Option<PathBuf>,

    /// Write a finished run's result (JSON) here.
    #[arg(long, value_name = "FILE", value_hint = clap::ValueHint::FilePath, requires = "splits")]
    pub splits_json: Option<PathBuf>,

    /// Publish the speedrun memory-export block (shared memory) every frame.
    /// Needs a `memif` build.
    #[arg(long)]
    pub memif: bool,

    /// The memory-export block's name (default `rustynes-memif`; 1-21
    /// characters of A-Z a-z 0-9 _ . -), for example to run two instances.
    #[arg(
        long,
        value_name = "NAME",
        default_value = "rustynes-memif",
        requires = "memif"
    )]
    pub memif_name: String,

    /// Subcommands: `help [<topic>]`, `completions <shell>`.
    #[command(subcommand)]
    pub command: Option<CliCommand>,
}

/// `--color` choices, mapped onto clap's `ColorChoice`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Default)]
pub enum ColorWhen {
    /// Colour when stdout is a terminal (the default).
    #[default]
    Auto,
    /// Always emit ANSI colour.
    Always,
    /// Never emit colour.
    Never,
}

impl From<ColorWhen> for ColorChoice {
    fn from(w: ColorWhen) -> Self {
        match w {
            ColorWhen::Auto => Self::Auto,
            ColorWhen::Always => Self::Always,
            ColorWhen::Never => Self::Never,
        }
    }
}

/// Top-level subcommands.
#[derive(Debug, Subcommand)]
pub enum CliCommand {
    /// Show help for a topic, or browse all topics interactively on a TTY.
    Help {
        /// Topic to print (controls, hotkeys, gamepad, features, mappers,
        /// config, scripting, netplay, about). Omit to browse everything.
        #[arg(value_name = "TOPIC")]
        topic: Option<String>,

        /// Force the interactive TUI browser even on a non-default stream.
        #[arg(long)]
        interactive: bool,
    },

    /// Print a shell-completion script to stdout.
    Completions {
        /// Target shell.
        #[arg(value_name = "SHELL", value_enum)]
        shell: clap_complete::Shell,
    },

    /// Replay an attested `.rnm` movie and check it reproduces its recorded run.
    ///
    /// v2.3.2 "Lucid". Headless: no window, no audio, no host input — just the
    /// deterministic core replaying the movie's inputs and re-deriving the
    /// rolling hash of its video output. Anyone with the ROM and the `.rnm` can
    /// run this and get the same answer, which is what makes an attestation
    /// evidence rather than a claim.
    ///
    /// Exit codes: 0 verified, 1 mismatch or error, 3 the movie carries no
    /// attestation (a distinct outcome from "it failed").
    Verify {
        /// The `.rnm` movie to verify.
        #[arg(value_name = "MOVIE", value_hint = clap::ValueHint::FilePath)]
        movie: PathBuf,

        /// The ROM the movie was recorded against. Its SHA-256 must match the
        /// hash stored in the movie.
        #[arg(long, value_name = "ROM", value_hint = clap::ValueHint::FilePath)]
        rom: PathBuf,
    },

    /// Time a movie (or N input-free frames) against a speedrun splits file.
    ///
    /// v3.5.0 (`T-SPEEDRUN-MEMIF`). Headless like `verify`: the times are
    /// master-clock cycles of the deterministic core, so the same movie gives
    /// the same splits on every machine. Prints each event and a JSON result.
    /// See `docs/memory-export-interface.md`.
    ///
    /// Exit codes: 0 the run finished, 5 the input ended first, 1 an error
    /// (2 stays clap's usage error).
    Speedrun {
        /// The ROM.
        #[arg(long, value_name = "ROM", value_hint = clap::ValueHint::FilePath)]
        rom: PathBuf,

        /// The splits definition.
        #[arg(long, value_name = "FILE", value_hint = clap::ValueHint::FilePath)]
        splits: PathBuf,

        /// The `.rnm` movie to replay.
        #[arg(long, value_name = "MOVIE", value_hint = clap::ValueHint::FilePath, conflicts_with = "frames")]
        movie: Option<PathBuf>,

        /// Without a movie: how many input-free frames to run (default 216000).
        #[arg(long, value_name = "N")]
        frames: Option<u64>,

        /// Also write the JSON result here.
        #[arg(long, value_name = "FILE", value_hint = clap::ValueHint::FilePath)]
        json: Option<PathBuf>,

        /// Publish the memory-export block while it runs (a `memif` build).
        #[arg(long)]
        memif: bool,

        /// The block's name.
        #[arg(long, value_name = "NAME", default_value = "rustynes-memif")]
        memif_name: String,

        /// Keep the block published this many milliseconds after the run.
        #[arg(long, value_name = "MS", default_value_t = 0)]
        memif_hold_ms: u64,
    },

    /// Check a ROM dump: hashes, a No-Intro DAT, the NES 2.0 database,
    /// overdumps, and the header against the board's behaviour.
    ///
    /// v3.5.0 (`T-PRESERVE-DUMP-VERIFY`). Headless. The DAT and the database
    /// are files you supply; `RustyNES` ships neither. Without a DAT the dump is
    /// reported as unverified, whatever else passes.
    ///
    /// Exit codes: 0 nothing found, 4 findings reported, 1 error (a file could
    /// not be read, or a DAT / database did not parse).
    DumpCheck {
        /// The ROM image to check.
        #[arg(value_name = "ROM", value_hint = clap::ValueHint::FilePath)]
        rom: PathBuf,

        /// A No-Intro DAT (Logiqx XML, as DAT-o-MATIC exports it).
        #[arg(long, value_name = "DAT", value_hint = clap::ValueHint::FilePath)]
        dat: Option<PathBuf>,

        /// The NES 2.0 database (`nes20db.xml`) to check the header against.
        #[arg(long, value_name = "XML", value_hint = clap::ValueHint::FilePath)]
        nes20db: Option<PathBuf>,

        /// Frames to run for the behaviour check (0 skips it).
        #[arg(long, value_name = "N", default_value_t = crate::dump_check::DEFAULT_FRAMES)]
        frames: u32,
    },

    /// Replay a reference movie on a clean ROM and on the same ROM with a BPS
    /// patch applied, and report the first frame after which they differ.
    ///
    /// v3.7.0 (`T-HACK-BPS-RECORDER`). Headless. The movie is the one recorded
    /// on the clean ROM. With `--pins`, the RAM-pin sidecar the live-patch
    /// recorder wrote beside the patch is checked against the patch's
    /// metadata (its name and SHA-256) and applied after every frame on the
    /// patched side. See `docs/live-patch-recorder.md`.
    ///
    /// Exit codes: 0 no divergence, 4 a divergence reported, 1 an error.
    PatchRegress {
        /// The clean ROM image the movie was recorded on.
        #[arg(value_name = "ROM", value_hint = clap::ValueHint::FilePath)]
        rom: PathBuf,

        /// The BPS patch.
        #[arg(value_name = "PATCH", value_hint = clap::ValueHint::FilePath)]
        patch: PathBuf,

        /// The reference movie (`.rnm`).
        #[arg(value_name = "MOVIE", value_hint = clap::ValueHint::FilePath)]
        movie: PathBuf,

        /// The RAM-pin sidecar the patch's metadata names.
        #[arg(long, value_name = "TOML", value_hint = clap::ValueHint::FilePath)]
        pins: Option<PathBuf>,
    },

    /// Write each audio channel as its own WAV: pulse 1 and 2, triangle,
    /// noise, DMC, the cartridge's expansion chip, and the mixer's
    /// interaction term, beside the console's mix.
    ///
    /// v3.6.0 (`T-AUDIO-STEMS`). Headless, one emulation pass. The eight
    /// files are 32-bit float, mono and the same length; the seven tracks sum
    /// to the mix. See `docs/audio-stems.md`.
    ///
    /// Exit codes: 0 written, 4 the re-rendered mix differs from the
    /// console's (written, but not to be trusted), 1 an error.
    Stems {
        /// The ROM, NSF or FDS image.
        #[arg(value_name = "ROM", value_hint = clap::ValueHint::FilePath)]
        rom: PathBuf,

        /// The directory to write the WAVs into (created if missing).
        #[arg(long, value_name = "DIR", default_value = "stems", value_hint = clap::ValueHint::DirPath)]
        out: PathBuf,

        /// A `.rnm` movie to replay instead of running input-free frames.
        #[arg(long, value_name = "MOVIE", value_hint = clap::ValueHint::FilePath, conflicts_with = "frames")]
        movie: Option<PathBuf>,

        /// Input-free frames to run (default 3600, one NTSC minute).
        #[arg(long, value_name = "N")]
        frames: Option<u64>,

        /// Output sample rate in Hz.
        #[arg(long, value_name = "HZ", default_value_t = crate::stems_cli::DEFAULT_RATE)]
        rate: u32,

        /// The analog output filter: nes (front-loader RF), famicom or clean.
        #[arg(long, value_name = "MODEL", default_value = "nes", value_parser = crate::stems_cli::parse_filter)]
        filter: rustynes_core::rustynes_apu::FilterModel,

        /// The FDS BIOS, for a disk image.
        #[arg(long, value_name = "FILE", value_hint = clap::ValueHint::FilePath)]
        bios: Option<PathBuf>,
    },

    /// Find a game's music driver and write it as an NSF.
    ///
    /// v3.6.0 (`T-AUDIO-STEMS`). Traces the run, proposes the driver's init
    /// and play routines with the evidence for each, and with `--out` writes
    /// the NSF, plays it back and checks that its play calls make the game's
    /// APU writes. Boards without PRG banking only (mappers 0 and 3).
    ///
    /// Exit codes: 0 proposed (and, with `--out`, written and verified), 4 no
    /// driver found, a board that cannot be imaged, or a failed check, 1 an
    /// error.
    NsfRip {
        /// The cartridge ROM.
        #[arg(value_name = "ROM", value_hint = clap::ValueHint::FilePath)]
        rom: PathBuf,

        /// Write the NSF here.
        #[arg(long, value_name = "FILE", value_hint = clap::ValueHint::FilePath)]
        out: Option<PathBuf>,

        /// A `.rnm` movie to replay (to reach the music).
        #[arg(long, value_name = "MOVIE", value_hint = clap::ValueHint::FilePath, conflicts_with = "frames")]
        movie: Option<PathBuf>,

        /// Input-free frames to trace (default 3600).
        #[arg(long, value_name = "N")]
        frames: Option<u64>,

        /// The NSF's title (31 bytes at most).
        #[arg(long, value_name = "TEXT", default_value = "")]
        name: String,

        /// The NSF's artist.
        #[arg(long, value_name = "TEXT", default_value = "")]
        artist: String,

        /// The NSF's copyright line.
        #[arg(long, value_name = "TEXT", default_value = "")]
        copyright: String,
    },

    /// Find the first read whose result depends on how the console powered on:
    /// uninitialised RAM, open bus, or the CPU/PPU/APU clock alignment.
    ///
    /// v3.8.0 (`T-HOMEBREW-HAZARDS`). Headless. Runs the ROM from several
    /// power-on states and reports, for each cause, the first read at fault:
    /// its address, program counter, frame and cycle. A clean report covers
    /// these frames and this input only. See `docs/hazards.md`.
    ///
    /// Exit codes: 0 nothing found, 4 hazards reported, 6 another emulation
    /// epoch, 1 an error.
    Hazards {
        /// The cartridge ROM.
        #[arg(value_name = "ROM", value_hint = clap::ValueHint::FilePath)]
        rom: PathBuf,

        /// Frames per run (default 300, or the movie's length).
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u64).range(1..=crate::hazards::MAX_FRAMES))]
        frames: Option<u64>,

        /// RAM patterns to compare with zeroed RAM.
        #[arg(long, value_name = "K", default_value_t = crate::hazards::DEFAULT_SEEDS, value_parser = clap::value_parser!(u32).range(1..=i64::from(crate::hazards::MAX_SEEDS)))]
        seeds: u32,

        /// A `.rnm` movie recorded on this ROM from power-on, whose input to
        /// play (to reach more of the program).
        #[arg(long, value_name = "MOVIE", value_hint = clap::ValueHint::FilePath)]
        movie: Option<PathBuf>,

        /// Print the report as JSON.
        #[arg(long)]
        json: bool,

        /// Also write the JSON report to this file, which must not exist yet.
        #[arg(long, value_name = "FILE", value_hint = clap::ValueHint::FilePath)]
        json_out: Option<PathBuf>,

        /// Refuse to run unless this build has this emulation epoch.
        #[arg(long, value_name = "N")]
        epoch: Option<u32>,
    },

    /// Run a ROM headless and check it: Lua assertions, and golden hashes of
    /// the picture and the audio.
    ///
    /// v3.8.0 (`T-HOMEBREW-HAZARDS`). For a homebrew project's CI. Any error
    /// the script raises fails the run. `--bless` writes the golden file;
    /// without it the run is compared with the file. See
    /// `docs/homebrew-ci.md`.
    ///
    /// Exit codes: 0 passed, 4 a check failed, 6 another emulation epoch, 1 an
    /// error.
    TestRom {
        /// The ROM or NSF.
        #[arg(value_name = "ROM", value_hint = clap::ValueHint::FilePath)]
        rom: PathBuf,

        /// Frames to run (default: the golden's, else the movie's, else 600).
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u64).range(1..=crate::rom_test::MAX_FRAMES))]
        frames: Option<u64>,

        /// A `.rnm` movie to replay.
        #[arg(long, value_name = "MOVIE", value_hint = clap::ValueHint::FilePath)]
        movie: Option<PathBuf>,

        /// A Lua script whose assertions must hold (a `scripting` build).
        #[arg(long, value_name = "LUA", value_hint = clap::ValueHint::FilePath)]
        script: Option<PathBuf>,

        /// The golden file.
        #[arg(long, value_name = "JSON", value_hint = clap::ValueHint::FilePath)]
        golden: Option<PathBuf>,

        /// Write the golden file instead of comparing with it.
        #[arg(long, requires = "golden")]
        bless: bool,

        /// When blessing: the frames whose picture to record (default: the
        /// last).
        #[arg(
            long,
            value_name = "N,N,...",
            value_delimiter = ',',
            requires = "bless"
        )]
        check_at: Vec<u64>,

        /// Write the checked pictures (PNG) and the audio (WAV) into this
        /// directory, which must be new or empty.
        #[arg(long, value_name = "DIR", value_hint = clap::ValueHint::DirPath)]
        out: Option<PathBuf>,

        /// Refuse to run unless this build has this emulation epoch.
        #[arg(long, value_name = "N")]
        epoch: Option<u32>,
    },
}

/// What the plain windowed run (no subcommand) should open — the decision
/// [`Cli::windowed_launch`] makes from the parsed arguments (v3.7.2).
///
/// A pure value, separate from the run itself, so the launch policy is
/// unit-testable without a display, a GPU or an audio device: `main.rs` only
/// maps `Rom` onto `app::run_with` and `Empty` onto `app::run_without_rom`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WindowedLaunch {
    /// Open the window and load this ROM (`rustynes game.nes`).
    Rom(PathBuf),
    /// Open the window on the always-on egui shell with NO cartridge: the
    /// bare launch (`rustynes`, or a desktop entry's `Exec=rustynes %f` started
    /// with no file). The same state File > Close ROM returns to; the File
    /// menu, F12 and drag-and-drop load the first ROM.
    Empty,
}

/// Why the plain windowed run refused its arguments: a usage error, reported
/// with exit code 2 like clap's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WindowedLaunchError(&'static str);

impl std::fmt::Display for WindowedLaunchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for WindowedLaunchError {}

impl Cli {
    /// Decide what the windowed run (no subcommand) opens (v3.7.2).
    ///
    /// - A ROM argument: [`WindowedLaunch::Rom`], as before.
    /// - No ROM and no ROM-dependent flag: [`WindowedLaunch::Empty`], the bare
    ///   launch. Until v3.7.2 this printed the long help and exited 2.
    /// - No ROM but `--splits` / `--memif`: an error. Both time or publish a
    ///   RUN from its first frame (the speedrun host is installed on the core
    ///   before the startup ROM's first frame); with no ROM there is no run,
    ///   and silently attaching a timer to whichever game is opened later
    ///   from the menu would time something other than what was asked for.
    ///   (`--splits-json` already `requires = "splits"` at the clap level.)
    ///
    /// The subcommands (`verify`, `speedrun`, `dump-check`, `patch-regress`,
    /// `stems`, `nsf-rip`, `hazards`,
    /// `test-rom`) are not decided here: each declares its ROM as a
    /// REQUIRED clap argument, so clap itself refuses them without one (exit
    /// 2) before this is reached. `cli::tests` pins both halves.
    ///
    /// # Errors
    ///
    /// [`WindowedLaunchError`] when a flag that needs a ROM is given without
    /// one.
    pub fn windowed_launch(&self) -> Result<WindowedLaunch, WindowedLaunchError> {
        match &self.rom {
            Some(rom) => Ok(WindowedLaunch::Rom(rom.clone())),
            // The hint names the flag actually given (`--splits` first when
            // both are).
            None if self.splits.is_some() => Err(WindowedLaunchError(
                "--splits times a run from its first frame, so it needs a ROM: \
                 rustynes <ROM> --splits <FILE>",
            )),
            None if self.memif => Err(WindowedLaunchError(
                "--memif publishes a run's memory from its first frame, so it needs a ROM: \
                 rustynes <ROM> --memif",
            )),
            None => Ok(WindowedLaunch::Empty),
        }
    }
}

/// Parse `std::env::args`, returning the typed [`Cli`].
///
/// Mirrors clap's `Parser::parse` but lets callers (and tests) inject argv.
#[must_use]
pub fn parse_from<I, T>(args: I) -> Cli
where
    I: IntoIterator<Item = T>,
    T: Into<std::ffi::OsString> + Clone,
{
    Cli::parse_from(args)
}

/// The clap `Command`, for `debug_assert`, completions, and help.
#[must_use]
pub fn command() -> clap::Command {
    Cli::command()
}

// ===========================================================================
// Help-topic registry — the SINGLE content source shared by the static
// `rustynes help <topic>` page (H2) and the interactive ratatui browser (H3).
// Kept in sync with `docs/frontend.md`, the README, and the in-app
// "Keyboard Shortcuts" window (`ui_shell::shortcuts_grid`).
// ===========================================================================

/// One help topic: a stable id (the CLI arg + completion candidate), a short
/// title for the TUI tab/list, and the rendered body.
#[derive(Debug, Clone, Copy)]
pub struct HelpTopic {
    /// CLI argument / lookup key (e.g. `"mappers"`). Lowercase, stable.
    pub id: &'static str,
    /// Human title for the TUI tab row / topic list.
    pub title: &'static str,
    /// The topic body (plain text; the TUI colours headings heuristically).
    pub body: &'static str,
}

/// All help topics, in display order. The first entry is the landing topic.
pub const HELP_TOPICS: &[HelpTopic] = &[
    HelpTopic {
        id: "controls",
        title: "Controls",
        body: CONTROLS_BODY,
    },
    HelpTopic {
        id: "hotkeys",
        title: "Hotkeys",
        body: HOTKEYS_BODY,
    },
    HelpTopic {
        id: "gamepad",
        title: "Gamepad",
        body: GAMEPAD_BODY,
    },
    HelpTopic {
        id: "features",
        title: "Features",
        body: FEATURES_BODY,
    },
    HelpTopic {
        id: "mappers",
        title: "Mappers",
        body: MAPPERS_BODY,
    },
    HelpTopic {
        id: "config",
        title: "Config",
        body: CONFIG_BODY,
    },
    HelpTopic {
        id: "scripting",
        title: "Scripting",
        body: SCRIPTING_BODY,
    },
    HelpTopic {
        id: "netplay",
        title: "Netplay",
        body: NETPLAY_BODY,
    },
    HelpTopic {
        id: "about",
        title: "About",
        body: ABOUT_BODY,
    },
];

/// Look up a topic by its `id` (case-insensitive).
#[must_use]
pub fn topic(id: &str) -> Option<&'static HelpTopic> {
    let id = id.trim().to_ascii_lowercase();
    HELP_TOPICS.iter().find(|t| t.id == id)
}

/// Comma-separated list of valid topic ids (for error messages).
#[must_use]
pub fn topic_ids() -> String {
    HELP_TOPICS
        .iter()
        .map(|t| t.id)
        .collect::<Vec<_>>()
        .join(", ")
}

const CONTROLS_BODY: &str = "\
Default keyboard controls
=========================

Player 1
  D-pad ............. Arrow keys
  A ................. Z
  B ................. X
  Start ............. Enter
  Select ............ Right Shift

Player 2
  D-pad ............. W A S D
  A ................. Q
  B ................. E
  Start ............. P
  Select ............ L

All keys are remappable in Settings -> Input (persisted to config.toml).
Run `rustynes help hotkeys` for the system / emulation hotkeys, or
`rustynes help gamepad` for controller bindings.";

const HOTKEYS_BODY: &str = "\
System & emulation hotkeys
==========================

  F1 ......... Save state (current slot)
  F4 ......... Load state (current slot)
  F5 (hold) .. Rewind
  F2 ......... Reset (warm)
  F3 ......... Power cycle (cold boot)
  F6 ......... TAS movie: record
  F7 ......... TAS movie: play
  F8 ......... TAS movie: branch
  F9 ......... Swap disk side (FDS)
  F10 ........ Insert coin (Vs. System)
  [ .......... Restart the ghost race (during it and right after it)
  ] .......... Turn the ghost off
  F11 ........ Toggle fullscreen
  F12 ........ Open ROM
  M .......... Toggle the menu bar
  ` .......... Toggle the debugger overlay
  Esc ........ Quit / exit fullscreen

You can also drag-and-drop a .nes / .fds / .zip onto the window to load it.
These accelerators are remappable under [input.system] in config.toml.";

const GAMEPAD_BODY: &str = "\
Gamepad support
===============

USB / Bluetooth gamepads auto-bind to Player 1 (Xbox-style layout):

  South (A) ...... NES A
  West (X) ....... NES B
  Start .......... Start
  Back / Select .. Select
  D-pad .......... D-pad

Multiple pads bind to P1..P4 in connection order. Rebind any button in
Settings -> Input. Turbo / autofire is configurable per button.";

const FEATURES_BODY: &str = "\
Feature highlights
==================

Accuracy
  Cycle-accurate one-clock, every-cycle-bus-access scheduler (v2.0.0 Timebase);
  AccuracyCoin 100% (147/147), nestest 0-diff, blargg / kevtris suites green.

Cartridges & platforms
  265 mapper families, Famicom Disk System, Vs. System / PlayChoice-10,
  region timing (NTSC / PAL / Dendy) as data.

Modern features
  Rollback netplay (native UDP + browser WebRTC), RetroAchievements
  (opt-in, native), TAS movies (.rnm), save-states, rewind, run-ahead,
  Game Genie + raw-RAM cheats, Four Score.

Video / audio
  NES_NTSC + composable CRT / scanline shader stack, .pal palette loading,
  5-band EQ, per-channel mixing, NSF / NSFe player.

Tooling
  egui debugger overlay (CPU / PPU / APU / memory / OAM / mapper panels),
  Lua 5.4 scripting engine, an in-app ROM-database editor.

Build the optional features with cargo: --features retroachievements,
scripting, hd-pack (see `rustynes help about`).";

const MAPPERS_BODY: &str = "\
Mapper support
==============

RustyNES implements 265 mapper families across three accuracy tiers
(ADR 0011, CI honesty-gated):

  Core ........ Fully cycle-accurate, oracle-verified (NROM, MMC1, UxROM,
                CNROM, MMC3, MMC5, AxROM, ...).
  Curated ..... Verified against commercial dumps + test ROMs.
  BestEffort .. Register-decode + save-state tested; boots, may have edge
                cases.

Includes expansion-audio mappers (VRC6, VRC7/OPLL, MMC5, Namco 163,
Sunsoft 5B), the Famicom Disk System, and the Vs. System / PlayChoice-10
RGB PPU variants. See docs/mappers.md for the full per-mapper table and the
IRQ-family matrix.";

const CONFIG_BODY: &str = "\
Configuration
=============

Settings live in a TOML file under the platform config directory:

  Linux ...... ~/.config/rustynes/config.toml
  macOS ...... ~/Library/Application Support/rustynes/config.toml
  Windows .... %APPDATA%\\rustynes\\config.toml

Save-state slots, the ROM database, and netplay-deploy assets live under the
matching data directory. Most settings are editable in-app (Settings window,
auto-saved per change); the TOML is the source of truth on next launch. Unknown
keys are preserved. Every save that changes the file keeps the previous one:
config.toml.bak (newest), config.toml.bak.1 and config.toml.bak.2 (oldest).

RUSTYNES_CONFIG_DIR and RUSTYNES_DATA_DIR, when set and non-empty, replace
the config and data directories (a portable or second profile).

Shell completions: `rustynes completions <bash|zsh|fish|powershell>`.";

const SCRIPTING_BODY: &str = "\
Lua scripting
=============

RustyNES embeds a sandboxed Lua 5.4 engine (native, behind the off-by-default
`scripting` cargo feature). Scripts can read CPU / PPU / memory state, draw
overlays, and register callbacks: onFrame, onNmi, onIrq, setInput (the last two
and emu.write are gated). The browser build has an experimental pure-Rust
piccolo backend behind the `script-wasm` feature (NOT byte-parity with native;
ADR 0012).

See docs/scripting.md for the full API. Enable it with:
  cargo run -p rustynes-frontend --features scripting -- game.nes";

// The heading underline is written `=\x3d=====` (it prints as seven `=`):
// a source line that is exactly seven `=` is a git conflict marker to the
// `check-merge-conflict` pre-commit hook, which then refuses every merge
// commit that touches this file.
const NETPLAY_BODY: &str = "\
Netplay
=\x3d=====

GGPO-style rollback netcode for 2-4 players:

  Native ..... UDP transport (host / join from the Netplay menu).
  Browser .... WebRTC data channel (the hosted demo + a signaling server).

Dynamic rate control and run-ahead live in the frontend, so the deterministic
core stays bit-identical across peers. A turn-key host/TURN bundle ships under
deploy/. See docs/netplay-webrtc.md for the browser connectivity matrix.";

const ABOUT_BODY: &str = "\
About RustyNES
==============

A cycle-accurate NES / Famicom emulator written in pure Rust. The frontend is
winit + wgpu + cpal + egui; the chip stack (CPU / PPU / APU / mappers) is
no_std + alloc and fuzzable in isolation.

  License .... GPL-3.0-only
  Author ..... DoubleGate <parobek@gmail.com>
  Repo ....... https://github.com/doublegate/RustyNES
  Web demo ... https://doublegate.github.io/RustyNES/

Optional cargo features: retroachievements (opt-in cheevos), scripting (Lua),
hd-pack (Mesen-style HD packs), help-tui (this interactive help browser; on by
default). Run `rustynes --version` for the build version.";

#[cfg(test)]
mod tests {
    use super::*;
    use clap::error::ErrorKind;

    #[test]
    fn cli_command_is_valid() {
        // clap's own structural self-check (panics on a malformed Command).
        command().debug_assert();
    }

    #[test]
    fn positional_rom_parses() {
        let cli = Cli::try_parse_from(["rustynes", "game.nes"]).unwrap();
        assert_eq!(cli.rom.as_deref(), Some(std::path::Path::new("game.nes")));
        assert!(cli.command.is_none());
    }

    #[test]
    fn no_args_means_no_rom_no_command() {
        let cli = Cli::try_parse_from(["rustynes"]).unwrap();
        assert!(cli.rom.is_none());
        assert!(cli.command.is_none());
    }

    /// v3.7.2 — the bare launch: no ROM and no ROM-dependent flag selects the
    /// windowed empty shell, not a usage error. (Until v3.7.2 `main.rs` printed
    /// the long help and exited 2 here, which broke a desktop entry's
    /// `Exec=rustynes %f` launched without a file.)
    #[test]
    fn no_rom_selects_the_windowed_empty_shell() {
        let cli = Cli::try_parse_from(["rustynes"]).unwrap();
        assert_eq!(cli.windowed_launch(), Ok(WindowedLaunch::Empty));
        // A global flag that needs no ROM does not change that.
        let cli = Cli::try_parse_from(["rustynes", "--color", "never"]).unwrap();
        assert_eq!(cli.windowed_launch(), Ok(WindowedLaunch::Empty));
    }

    #[test]
    fn a_rom_argument_selects_that_rom() {
        let cli = Cli::try_parse_from(["rustynes", "game.nes"]).unwrap();
        assert_eq!(
            cli.windowed_launch(),
            Ok(WindowedLaunch::Rom(std::path::PathBuf::from("game.nes")))
        );
        // The speedrun flags are fine WITH a ROM.
        let cli = Cli::try_parse_from(["rustynes", "game.nes", "--splits", "s.toml"]).unwrap();
        assert!(matches!(cli.windowed_launch(), Ok(WindowedLaunch::Rom(_))));
    }

    /// `--splits` / `--memif` time a run from its first frame; without a ROM
    /// there is no run, so the windowed launch refuses them rather than
    /// opening a shell with a timer attached to nothing. The hint names the
    /// flag that was actually passed.
    #[test]
    fn speedrun_flags_without_a_rom_are_refused() {
        for (argv, flag) in [
            (&["rustynes", "--splits", "s.toml"][..], "--splits"),
            (&["rustynes", "--memif"][..], "--memif"),
            (
                &["rustynes", "--splits", "s.toml", "--splits-json", "o.json"][..],
                "--splits",
            ),
            (
                &["rustynes", "--memif", "--splits", "s.toml"][..],
                "--splits",
            ),
        ] {
            let cli = Cli::try_parse_from(argv).unwrap();
            let err = cli.windowed_launch().unwrap_err().to_string();
            assert!(err.contains("needs a ROM"), "{argv:?}: {err}");
            assert!(err.starts_with(flag), "{argv:?}: {err}");
            assert!(
                err.contains(&format!("rustynes <ROM> {flag}")),
                "{argv:?}: {err}"
            );
        }
        // `--memif` alone must not be told about `--splits`.
        let cli = Cli::try_parse_from(["rustynes", "--memif"]).unwrap();
        let err = cli.windowed_launch().unwrap_err().to_string();
        assert!(!err.contains("--splits"), "{err}");
    }

    /// Every subcommand that reads a cartridge still refuses to run without
    /// one: clap rejects it as a missing required argument (exit 2) before the
    /// windowed-launch decision is ever reached. Only the plain windowed run
    /// gained a no-ROM mode in v3.7.2.
    #[test]
    fn rom_requiring_subcommands_still_error_without_a_rom() {
        for argv in [
            &["rustynes", "verify", "run.rnm"][..],
            &["rustynes", "speedrun", "--splits", "s.toml"][..],
            &["rustynes", "dump-check"][..],
            &["rustynes", "patch-regress"][..],
            &["rustynes", "stems"][..],
            &["rustynes", "nsf-rip"][..],
            &["rustynes", "hazards"][..],
            &["rustynes", "test-rom"][..],
        ] {
            let err = Cli::try_parse_from(argv).unwrap_err();
            assert_eq!(
                err.kind(),
                ErrorKind::MissingRequiredArgument,
                "{argv:?} must still demand its ROM"
            );
            assert_eq!(err.exit_code(), 2, "{argv:?}");
        }
    }

    #[test]
    fn color_flag_parses() {
        let cli = Cli::try_parse_from(["rustynes", "--color", "never", "game.nes"]).unwrap();
        assert_eq!(cli.color, ColorWhen::Never);
        assert_eq!(ColorChoice::from(cli.color), ColorChoice::Never);
    }

    #[test]
    fn help_subcommand_with_topic_parses() {
        let cli = Cli::try_parse_from(["rustynes", "help", "mappers"]).unwrap();
        match cli.command {
            Some(CliCommand::Help {
                topic: Some(t),
                interactive,
            }) => {
                assert_eq!(t, "mappers");
                assert!(!interactive);
            }
            other => panic!("expected help mappers, got {other:?}"),
        }
    }

    #[test]
    fn help_subcommand_bare_parses() {
        let cli = Cli::try_parse_from(["rustynes", "help"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(CliCommand::Help { topic: None, .. })
        ));
    }

    #[test]
    fn completions_subcommand_parses() {
        let cli = Cli::try_parse_from(["rustynes", "completions", "bash"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(CliCommand::Completions {
                shell: clap_complete::Shell::Bash
            })
        ));
    }

    #[test]
    fn patch_regress_subcommand_parses() {
        let cli = Cli::try_parse_from([
            "rustynes",
            "patch-regress",
            "g.nes",
            "g.bps",
            "run.rnm",
            "--pins",
            "g.pins.toml",
        ])
        .unwrap();
        match cli.command {
            Some(CliCommand::PatchRegress {
                rom,
                patch,
                movie,
                pins,
            }) => {
                assert_eq!(rom, PathBuf::from("g.nes"));
                assert_eq!(patch, PathBuf::from("g.bps"));
                assert_eq!(movie, PathBuf::from("run.rnm"));
                assert_eq!(pins, Some(PathBuf::from("g.pins.toml")));
            }
            other => panic!("expected patch-regress, got {other:?}"),
        }
    }

    #[test]
    fn dump_check_subcommand_parses() {
        let cli = Cli::try_parse_from([
            "rustynes",
            "dump-check",
            "g.nes",
            "--dat",
            "n.dat",
            "--frames",
            "5",
        ])
        .unwrap();
        match cli.command {
            Some(CliCommand::DumpCheck {
                rom,
                dat,
                nes20db,
                frames,
            }) => {
                assert_eq!(rom, PathBuf::from("g.nes"));
                assert_eq!(dat, Some(PathBuf::from("n.dat")));
                assert_eq!(nes20db, None);
                assert_eq!(frames, 5);
            }
            other => panic!("expected dump-check, got {other:?}"),
        }
        let cli = Cli::try_parse_from(["rustynes", "dump-check", "g.nes"]).unwrap();
        assert!(matches!(
            cli.command,
            Some(CliCommand::DumpCheck {
                frames: crate::dump_check::DEFAULT_FRAMES,
                ..
            })
        ));
    }

    #[test]
    fn hazards_parses_and_bounds_its_numbers() {
        let cli = Cli::try_parse_from([
            "rustynes", "hazards", "g.nes", "--frames", "60", "--seeds", "2", "--json",
        ])
        .expect("parses");
        match cli.command {
            Some(CliCommand::Hazards {
                rom,
                frames,
                seeds,
                movie,
                json,
                ..
            }) => {
                assert_eq!(rom, PathBuf::from("g.nes"));
                assert_eq!((frames, seeds, movie, json), (Some(60), 2, None, true));
            }
            other => panic!("expected hazards, got {other:?}"),
        }
        for bad in [
            ["--frames", "0"],
            ["--frames", "36001"],
            ["--seeds", "0"],
            ["--seeds", "65"],
        ] {
            let args = ["rustynes", "hazards", "g.nes"].iter().chain(&bad);
            assert!(Cli::try_parse_from(args).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn test_rom_parses() {
        let cli = Cli::try_parse_from([
            "rustynes",
            "test-rom",
            "g.nes",
            "--golden",
            "g.json",
            "--bless",
            "--check-at",
            "60,120",
            "--epoch",
            "12",
        ])
        .expect("parses");
        match cli.command {
            Some(CliCommand::TestRom {
                golden,
                bless,
                check_at,
                epoch,
                ..
            }) => {
                assert_eq!(golden, Some(PathBuf::from("g.json")));
                assert_eq!((bless, check_at, epoch), (true, vec![60, 120], Some(12)));
            }
            other => panic!("expected test-rom, got {other:?}"),
        }
        for bad in [
            &["--bless"][..],
            &["--golden", "g", "--check-at", "1"][..],
            &["--frames", "0"][..],
        ] {
            let args = ["rustynes", "test-rom", "g.nes"].iter().chain(bad);
            assert!(Cli::try_parse_from(args).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn stems_and_nsf_rip_subcommands_parse() {
        let cli = Cli::try_parse_from([
            "rustynes", "stems", "g.nes", "--out", "d", "--frames", "60", "--rate", "44100",
            "--filter", "famicom",
        ])
        .unwrap();
        match cli.command {
            Some(CliCommand::Stems {
                rom,
                out,
                movie,
                frames,
                rate,
                filter,
                bios,
            }) => {
                assert_eq!(rom, PathBuf::from("g.nes"));
                assert_eq!(out, PathBuf::from("d"));
                assert_eq!(movie, None);
                assert_eq!(frames, Some(60));
                assert_eq!(rate, 44_100);
                assert_eq!(filter, rustynes_core::rustynes_apu::FilterModel::Famicom);
                assert_eq!(bios, None);
            }
            other => panic!("expected stems, got {other:?}"),
        }
        assert!(
            Cli::try_parse_from(["rustynes", "stems", "g.nes", "--filter", "loud"]).is_err(),
            "an unknown filter is a usage error"
        );
        assert!(
            Cli::try_parse_from([
                "rustynes", "stems", "g.nes", "--movie", "m.rnm", "--frames", "1"
            ])
            .is_err(),
            "a movie and a frame count conflict"
        );
        let cli = Cli::try_parse_from([
            "rustynes", "nsf-rip", "g.nes", "--out", "g.nsf", "--name", "T",
        ])
        .unwrap();
        match cli.command {
            Some(CliCommand::NsfRip {
                rom,
                out,
                name,
                frames,
                ..
            }) => {
                assert_eq!(rom, PathBuf::from("g.nes"));
                assert_eq!(out, Some(PathBuf::from("g.nsf")));
                assert_eq!(name, "T");
                assert_eq!(frames, None);
            }
            other => panic!("expected nsf-rip, got {other:?}"),
        }
    }

    #[test]
    fn bad_argument_is_usage_error() {
        // An unknown flag must be a usage error → exit code 2 in main().
        let err = Cli::try_parse_from(["rustynes", "--definitely-not-a-flag"]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::UnknownArgument);
        // clap maps usage errors to process exit code 2.
        assert_eq!(err.exit_code(), 2);
    }

    #[test]
    fn bad_completions_shell_is_usage_error() {
        let err = Cli::try_parse_from(["rustynes", "completions", "tcsh"]).unwrap_err();
        assert_eq!(err.exit_code(), 2);
    }

    #[test]
    fn help_topic_registry_is_complete_and_unique() {
        // Every advertised topic resolves, and ids are unique + lowercase.
        let advertised = [
            "controls",
            "hotkeys",
            "gamepad",
            "features",
            "mappers",
            "config",
            "scripting",
            "netplay",
            "about",
        ];
        for id in advertised {
            assert!(topic(id).is_some(), "missing help topic: {id}");
        }
        assert_eq!(
            HELP_TOPICS.len(),
            advertised.len(),
            "HELP_TOPICS drifted from the advertised set"
        );
        let mut seen = std::collections::HashSet::new();
        for t in HELP_TOPICS {
            assert_eq!(
                t.id,
                t.id.to_ascii_lowercase(),
                "topic id must be lowercase"
            );
            assert!(seen.insert(t.id), "duplicate topic id: {}", t.id);
            assert_ne!(t.title, "");
            assert!(!t.body.is_empty(), "empty body for topic {}", t.id);
        }
    }

    #[test]
    fn topic_lookup_is_case_insensitive() {
        assert!(topic("MAPPERS").is_some());
        assert!(topic("  About ").is_some());
        assert!(topic("nope").is_none());
    }

    #[test]
    fn topic_ids_lists_every_topic() {
        let ids = topic_ids();
        for t in HELP_TOPICS {
            assert!(ids.contains(t.id), "{} missing from topic_ids()", t.id);
        }
    }

    /// `NETPLAY_BODY` spells its underline `=\x3d=====` to keep a bare
    /// seven-`=` line out of the source (see the comment on the const); the
    /// rendered heading must still be "Netplay" over seven `=`.
    #[test]
    fn netplay_heading_renders_seven_equals() {
        assert!(NETPLAY_BODY.starts_with("Netplay\n=======\n\n"));
    }
}
