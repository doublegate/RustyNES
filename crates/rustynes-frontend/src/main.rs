//! `RustyNES` frontend binary (native).
//!
//! v1.3.0 Sprint 1.2 — a thin shim over `lib.rs`, which owns the module tree.
//! The wasm32 entry point lives at `lib.rs::wasm::start` (gated
//! `#[cfg(target_arch = "wasm32")]`).
//!
//! v1.4.0 Workstream H — the hand-rolled argv parser was replaced with a clap 4
//! CLI (`cli.rs`), a `help [<topic>]` subcommand backed by a structured topic
//! registry, shell completions, and an interactive ratatui help browser
//! (`help_tui.rs`, default-on `help-tui` feature). All native-only; the clap /
//! ratatui / crossterm deps are gated out of the wasm target in `Cargo.toml`.
//!
//! See `docs/frontend.md` for the architecture.

// v1.3.0 Sprint 1.4 — this `[[bin]]` is the NATIVE desktop binary.
// The wasm32 frontend is the `cdylib` (`lib.rs` + `wasm.rs`), so when
// cargo builds this bin for the wasm32 target (it tries to build all
// targets) we compile an empty `main` instead — the real entry point
// is `wasm::start`.
#[cfg(target_arch = "wasm32")]
fn main() {}

#[cfg(not(target_arch = "wasm32"))]
use std::io::Write;
#[cfg(not(target_arch = "wasm32"))]
use std::process::ExitCode;

#[cfg(not(target_arch = "wasm32"))]
use clap::{ColorChoice, CommandFactory, Parser};

#[cfg(not(target_arch = "wasm32"))]
use rustynes_frontend::app;
#[cfg(not(target_arch = "wasm32"))]
use rustynes_frontend::cli::{self, Cli, CliCommand};

#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_lines)] // one arm per subcommand
fn main() -> ExitCode {
    // v3.7.2 — the launcher's startup-notification token is read and cleared
    // here; this MUST stay the first statement of `main`.
    // SAFETY: `capture_launch_activation_from_env` requires that no other
    // thread exists; at the first statement of `main` none does (the Rust
    // runtime starts none before it, and nothing above runs).
    #[allow(unsafe_code)]
    let () =
        unsafe { rustynes_frontend::desktop_integration::capture_launch_activation_from_env() };
    // clap parses argv, auto-handles `-h`/`--help`/`-V`/`--version` (exit 0),
    // and exits with code 2 on a usage error — preserving the historical
    // "bad arg -> exit 2" contract.
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) => {
            // clap prints help/version to stdout (exit 0) and errors to stderr
            // (exit 2); `print()` + `exit_code()` reproduce that.
            let _ = e.print();
            return ExitCode::from(u8::try_from(e.exit_code()).unwrap_or(2));
        }
    };

    match cli.command {
        Some(CliCommand::Help { topic, interactive }) => {
            run_help(topic.as_deref(), interactive, cli.color.into())
        }
        Some(CliCommand::Completions { shell }) => {
            print_completions(shell);
            ExitCode::SUCCESS
        }
        Some(CliCommand::Verify { movie, rom }) => run_verify(&movie, &rom),
        // v3.5.0 (`T-SPEEDRUN-MEMIF`) — headless speedrun timing.
        Some(CliCommand::Speedrun {
            rom,
            splits,
            movie,
            frames,
            json,
            memif,
            memif_name,
            memif_hold_ms,
        }) => ExitCode::from(rustynes_frontend::speedrun_cli::run(
            &rustynes_frontend::speedrun_cli::SpeedrunArgs {
                rom,
                splits,
                movie,
                frames,
                json,
                memif: memif.then_some(memif_name),
                memif_hold_ms,
            },
        )),
        Some(CliCommand::DumpCheck {
            rom,
            dat,
            nes20db,
            frames,
        }) => run_dump_check(&rom, dat.as_deref(), nes20db.as_deref(), frames),
        Some(CliCommand::PatchRegress {
            rom,
            patch,
            movie,
            pins,
        }) => run_patch_regress(&rom, &patch, &movie, pins.as_deref()),
        Some(CliCommand::Stems {
            rom,
            out,
            movie,
            frames,
            rate,
            filter,
            bios,
        }) => ExitCode::from(rustynes_frontend::stems_cli::run_stems(
            &rustynes_frontend::stems_cli::StemsArgs {
                rom,
                bios,
                out,
                movie,
                frames: frames.unwrap_or(rustynes_frontend::stems_cli::DEFAULT_FRAMES),
                rate,
                filter,
            },
        )),
        Some(CliCommand::NsfRip {
            rom,
            out,
            movie,
            frames,
            name,
            artist,
            copyright,
        }) => ExitCode::from(rustynes_frontend::stems_cli::run_rip(
            &rustynes_frontend::stems_cli::RipArgs {
                rom,
                movie,
                frames: frames.unwrap_or(rustynes_frontend::stems_cli::DEFAULT_FRAMES),
                out,
                info: rustynes_core::nsf_rip::NsfInfo {
                    name,
                    artist,
                    copyright,
                },
            },
        )),
        // v3.8.0 (`T-HOMEBREW-HAZARDS`) — what a program leaves to chance.
        Some(CliCommand::Hazards {
            rom,
            frames,
            seeds,
            movie,
            json,
            json_out,
            epoch,
        }) => ExitCode::from(rustynes_frontend::hazards::run(
            &rustynes_frontend::hazards::HazardArgs {
                rom,
                frames,
                seeds,
                movie,
                json,
                json_out,
                epoch,
            },
        )),
        Some(CliCommand::TestRom {
            rom,
            frames,
            movie,
            script,
            golden,
            bless,
            check_at,
            out,
            epoch,
        }) => ExitCode::from(rustynes_frontend::rom_test::run(
            &rustynes_frontend::rom_test::RomTestArgs {
                rom,
                frames,
                movie,
                script,
                golden,
                bless,
                check_at,
                out,
                epoch,
            },
        )),
        None => run_emulator(
            cli.windowed_launch(),
            &rustynes_frontend::speedrun_host::SpeedrunOptions {
                splits: cli.splits,
                splits_json: cli.splits_json,
                memif: cli.memif.then_some(cli.memif_name),
            },
        ),
    }
}

/// `rustynes verify <MOVIE> --rom <ROM>` — replay an attested movie and report
/// whether it reproduces its recorded run.
///
/// v2.3.2 "Lucid". Entirely headless: it constructs a bare `Nes`, replays the
/// movie's input stream, and re-derives the rolling hash of the video output. No
/// window, no audio device, no host input — so the answer depends only on the
/// ROM, the movie, and the deterministic core, which is the whole point.
///
/// Exit codes are distinct on purpose: 0 verified, 1 mismatch or I/O error, 3
/// "no attestation recorded". A movie that makes no claim has not failed, and
/// collapsing the two would make a script unable to tell them apart.
/// `rustynes patch-regress <ROM> <PATCH> <MOVIE> [--pins TOML]` (v3.7.0,
/// `T-HACK-BPS-RECORDER`): apply the BPS, check the sidecar against its
/// metadata, replay the movie on both images
/// ([`rustynes_frontend::patch_recorder::replay_regression`]).
///
/// Exit codes: 0 no divergence, 4 a divergence, 1 an error.
#[cfg(not(target_arch = "wasm32"))]
fn run_patch_regress(
    rom_path: &std::path::Path,
    patch_path: &std::path::Path,
    movie_path: &std::path::Path,
    pins_path: Option<&std::path::Path>,
) -> ExitCode {
    use rustynes_frontend::{dump_check::read_capped, patch, patch_recorder};

    let run = || -> Result<patch_recorder::RegressionReport, String> {
        let clean = read_capped(rom_path)?;
        let bps = read_capped(patch_path)?;
        let patched = patch::apply_bps(&clean, &bps).map_err(|e| e.to_string())?;
        let movie = rustynes_core::Movie::deserialize(&read_capped(movie_path)?)
            .map_err(|e| format!("{}: {e}", movie_path.display()))?;
        let pins = pins_path.map_or_else(
            || {
                let meta = patch::bps_metadata(&bps).map(String::from_utf8_lossy);
                patch_recorder::pins_without_sidecar(meta.as_deref()).map_err(|e| e.to_string())
            },
            |p| -> Result<_, String> {
                let text = String::from_utf8(read_capped(p)?)
                    .map_err(|e| format!("{} is not UTF-8 text: {e}", p.display()))?;
                let meta = patch::bps_metadata(&bps)
                    .ok_or("the patch carries no metadata naming a sidecar")?;
                let name = p.file_name().map(|n| n.to_string_lossy().into_owned());
                patch_recorder::verify_sidecar(
                    &String::from_utf8_lossy(meta),
                    name.as_deref().unwrap_or_default(),
                    &text,
                )
                .map_err(|e| e.to_string())
            },
        )?;
        patch_recorder::replay_regression(&clean, &patched, &movie, &pins)
            .map_err(|e| e.to_string())
    };
    match run() {
        Ok(report) => report.regression.map_or_else(
            || {
                println!("no divergence in {} frames", report.frames);
                ExitCode::SUCCESS
            },
            |r| {
                println!("{r}");
                ExitCode::from(4)
            },
        ),
        Err(e) => {
            eprintln!("rustynes: {e}");
            ExitCode::from(1)
        }
    }
}

/// `rustynes dump-check <ROM> [--dat FILE] [--nes20db FILE] [--frames N]`
/// (v3.5.0, `T-PRESERVE-DUMP-VERIFY`): read the files, run
/// [`rustynes_frontend::dump_check::check`], print its report.
///
/// Exit codes: 0 nothing found (verified or not), 4 at least one finding, 1 an
/// error before a report could be made. 2 stays clap's usage error and 3
/// `verify`'s "no attestation", so a script can tell all of them apart.
#[cfg(not(target_arch = "wasm32"))]
fn run_dump_check(
    rom_path: &std::path::Path,
    dat_path: Option<&std::path::Path>,
    db_path: Option<&std::path::Path>,
    frames: u32,
) -> ExitCode {
    use rustynes_frontend::dump_check::{self, CheckOptions, Dat, Nes20Db};

    let text = |p: &std::path::Path| -> Result<String, String> {
        let bytes = dump_check::read_capped(p)?;
        String::from_utf8(bytes).map_err(|e| format!("{} is not UTF-8 text: {e}", p.display()))
    };
    let run = || -> Result<dump_check::DumpReport, String> {
        let rom = dump_check::read_capped(rom_path)?;
        let dat = dat_path
            .map(|p| Dat::parse(&text(p)?).map_err(|e| format!("{}: {e}", p.display())))
            .transpose()?;
        let db = db_path
            .map(|p| Nes20Db::parse(&text(p)?).map_err(|e| format!("{}: {e}", p.display())))
            .transpose()?;
        Ok(dump_check::check(
            &rom,
            &CheckOptions {
                dat: dat.as_ref(),
                nes20db: db.as_ref(),
                frames,
            },
        ))
    };
    match run() {
        Ok(report) => {
            print!(
                "{}",
                dump_check::render(&rom_path.display().to_string(), &report)
            );
            if report.verdict().is_some() {
                ExitCode::from(4)
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(e) => {
            eprintln!("rustynes: {e}");
            ExitCode::from(1)
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn run_verify(movie_path: &std::path::Path, rom_path: &std::path::Path) -> ExitCode {
    use rustynes_core::{Movie, Nes, VerifyOutcome};

    let movie_bytes = match rustynes_frontend::bounded_read::read(movie_path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("rustynes: cannot read {}: {e}", movie_path.display());
            return ExitCode::from(1);
        }
    };
    let rom_bytes = match rustynes_frontend::bounded_read::read(rom_path) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("rustynes: cannot read {}: {e}", rom_path.display());
            return ExitCode::from(1);
        }
    };
    let movie = match Movie::deserialize(&movie_bytes) {
        Ok(m) => m,
        Err(e) => {
            eprintln!(
                "rustynes: {} is not a valid movie: {e}",
                movie_path.display()
            );
            return ExitCode::from(1);
        }
    };
    let mut nes = match rustynes_frontend::hdpack_off::console(Nes::from_rom(&rom_bytes)) {
        Ok(n) => n,
        Err(e) => {
            eprintln!("rustynes: cannot load {}: {e}", rom_path.display());
            return ExitCode::from(1);
        }
    };

    println!(
        "Verifying {} against {}",
        movie_path.display(),
        rom_path.display()
    );
    println!("  {} frames to replay...", movie.len());
    // v2.9.8: the movie carries its emulation options (Four Score, die
    // revisions, power-on RAM, console model, Game Genie ...) and `verify`
    // applies them, so a non-default recording reproduces here. What the
    // verifier still cannot do is apply a game-database HEADER correction: it
    // loads the ROM file as given, so a movie recorded on a corrected header is
    // refused with the differing board field (or region) named, rather than
    // reported as a mismatch the movie did not cause. (The profile gap was a
    // review finding on PR #356.)
    println!("  (the movie's recorded emulation options are applied; the ROM header");
    println!("   is used as found, so a game-database correction must already be in it)");
    match movie.verify(&mut nes) {
        Ok(VerifyOutcome::Match { frames, hash }) => {
            println!("VERIFIED: {frames} frames reproduced exactly (hash {hash:016x}).");
            ExitCode::SUCCESS
        }
        Ok(VerifyOutcome::Mismatch {
            frames,
            expected,
            got,
            first_bad_checkpoint,
        }) => {
            println!("MISMATCH after {frames} frames.");
            println!("  claimed hash  {expected:016x}");
            println!("  replayed hash {got:016x}");
            match first_bad_checkpoint {
                Some(idx) => {
                    let interval = rustynes_core::ATTESTATION_CHECKPOINT_INTERVAL;
                    let end = (u64::from(idx) + 1) * u64::from(interval) - 1;
                    let start = end.saturating_sub(u64::from(interval) - 1);
                    println!("  first divergence in frames {start}..={end}");
                }
                None => println!("  every checkpoint matched; divergence is after the last one"),
            }
            ExitCode::from(1)
        }
        Ok(VerifyOutcome::NotAttested) => {
            println!("NOT ATTESTED: this movie carries no attestation to verify against.");
            ExitCode::from(3)
        }
        Err(e) => {
            eprintln!("rustynes: {e}");
            ExitCode::from(1)
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn run_emulator(
    launch: Result<cli::WindowedLaunch, cli::WindowedLaunchError>,
    speedrun: &rustynes_frontend::speedrun_host::SpeedrunOptions,
) -> ExitCode {
    // v3.7.2 — the launch policy is decided by the pure, unit-tested
    // `Cli::windowed_launch`; this only maps it onto the run. With no ROM the
    // window opens on the always-on egui shell with no cartridge (the bare
    // launch, `App::new_without_rom`), so a desktop entry's `Exec=rustynes %f`
    // started without a file works. Until v3.7.2 this printed the long help
    // and exited 2. `--splits` / `--memif` without a ROM stay a usage error,
    // and `app::run_without_rom` takes no speedrun options at all.
    let result = match launch {
        Ok(cli::WindowedLaunch::Rom(rom_path)) => {
            if !rom_path.exists() {
                eprintln!("rustynes: ROM file not found: {}", rom_path.display());
                return ExitCode::from(1);
            }
            app::run_with(&rom_path, speedrun)
        }
        Ok(cli::WindowedLaunch::Empty) => app::run_without_rom(),
        Err(e) => {
            eprintln!("rustynes: {e}");
            return ExitCode::from(2);
        }
    };

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("rustynes: {e}");
            ExitCode::from(1)
        }
    }
}

/// `rustynes help [<topic>]` — print a styled topic page, or launch the
/// interactive browser when on a TTY (or `--interactive`).
#[cfg(not(target_arch = "wasm32"))]
fn run_help(topic: Option<&str>, interactive: bool, _color: ColorChoice) -> ExitCode {
    // A named topic that doesn't exist is a usage error (exit 2).
    if let Some(id) = topic
        && cli::topic(id).is_none()
    {
        eprintln!(
            "rustynes: unknown help topic '{id}'.\n  Valid topics: {}",
            cli::topic_ids()
        );
        return ExitCode::from(2);
    }

    // Launch the interactive TUI only when it's built in AND we're on a real
    // terminal (or the user forced it). Otherwise (piped output, CI, no topic
    // or a topic) fall through to the static page so `… | less` never blocks.
    #[cfg(feature = "help-tui")]
    {
        let on_tty = std::io::stdout().is_terminal() && std::io::stdin().is_terminal();
        if (topic.is_none() && on_tty) || interactive {
            return match rustynes_frontend::help_tui::run(topic) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("rustynes: help browser error: {e}");
                    ExitCode::from(1)
                }
            };
        }
    }
    #[cfg(not(feature = "help-tui"))]
    let _ = interactive;

    print_static_help(topic);
    ExitCode::SUCCESS
}

/// Print the static styled help page: one topic, or the index of all topics.
#[cfg(not(target_arch = "wasm32"))]
fn print_static_help(topic: Option<&str>) {
    let stdout = std::io::stdout();
    let mut out = stdout.lock();

    if let Some(id) = topic {
        if let Some(t) = cli::topic(id) {
            let _ = writeln!(out, "{}\n", t.body);
        }
        return;
    }

    // No topic + non-interactive: list every topic, then their bodies.
    let _ = writeln!(out, "RustyNES help topics (use `rustynes help <topic>`):\n");
    for t in cli::HELP_TOPICS {
        let _ = writeln!(out, "  {:<10} {}", t.id, t.title);
    }
    let _ = writeln!(out);
    for t in cli::HELP_TOPICS {
        let _ = writeln!(out, "{}\n", t.body);
    }
}

/// `rustynes completions <shell>` — emit a completion script to stdout.
#[cfg(not(target_arch = "wasm32"))]
fn print_completions(shell: clap_complete::Shell) {
    let mut cmd = Cli::command();
    let bin = cmd.get_name().to_string();
    clap_complete::generate(shell, &mut cmd, bin, &mut std::io::stdout());
}

// `is_terminal` lives on `std::io::IsTerminal` (stable since 1.70).
#[cfg(all(not(target_arch = "wasm32"), feature = "help-tui"))]
use std::io::IsTerminal;
