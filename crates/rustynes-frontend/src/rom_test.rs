//! v3.8.0 (`T-HOMEBREW-HAZARDS`) — `rustynes test-rom`: run a ROM headless and
//! check it, for a homebrew project's CI.
//!
//! Two kinds of check, either or both:
//!
//! - **Lua assertions.** The script runs as it does in the emulator
//!   (`docs/scripting.md`), and any error it raises, `assert` included, fails
//!   the run. It can press buttons (`emu.setInput`) to reach what it checks. A
//!   script that registers no callback is an error: it would check nothing and
//!   pass.
//! - **Goldens.** SHA-256 hashes of the picture after chosen frames and of all
//!   the audio, in a small JSON file that `--bless` writes. They hold for one
//!   [`EMULATION_EPOCH`] only. A release that changes a frame or a sample
//!   raises the epoch, so a golden from another epoch is refused by name rather
//!   than reported as the ROM's failure.
//!
//! The run uses the core's defaults, not the user's settings, so it gives the
//! same result everywhere.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rustynes_core::{EMULATION_EPOCH, Nes};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::output_dir::OutputDir;
use crate::stems_cli::{DEFAULT_RATE, WavWriter, drive, load};

/// Exit status: every check passed (or the goldens were written).
pub const EXIT_PASS: u8 = 0;
/// Exit status: an error (a file, the ROM, the movie, the arguments).
pub const EXIT_ERROR: u8 = 1;
/// Exit status: a check failed.
pub const EXIT_FAIL: u8 = 4;
/// Exit status: this build is another emulation epoch than the one asked for.
pub const EXIT_EPOCH: u8 = 6;

/// Frames run when neither `--frames`, a movie nor a golden says.
pub const DEFAULT_FRAMES: u64 = 600;
/// The most frames a run may ask for: one NTSC hour.
pub const MAX_FRAMES: u64 = 216_000;
/// The most picture checks a golden may hold.
const MAX_CHECKS: usize = 1024;

/// `rustynes test-rom` arguments (parsed by `cli.rs`).
#[derive(Clone, Debug, Default)]
pub struct RomTestArgs {
    /// The ROM.
    pub rom: PathBuf,
    /// Frames to run; the golden's, the movie's or [`DEFAULT_FRAMES`] if not
    /// given.
    pub frames: Option<u64>,
    /// A movie to replay.
    pub movie: Option<PathBuf>,
    /// The Lua script whose assertions must hold.
    pub script: Option<PathBuf>,
    /// The golden file to compare with, or to write with `bless`.
    pub golden: Option<PathBuf>,
    /// Write the golden file instead of comparing.
    pub bless: bool,
    /// When blessing, the frames whose picture to record; the last if empty.
    pub check_at: Vec<u64>,
    /// Write the checked pictures (PNG) and the audio (WAV) here: a directory
    /// that is new or empty, and not a symbolic link.
    pub out: Option<PathBuf>,
    /// Refuse to run unless the build is this emulation epoch.
    pub epoch: Option<u32>,
}

/// The golden file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Golden {
    /// Format version.
    schema: u32,
    /// The [`EMULATION_EPOCH`] the hashes were made under.
    emulation_epoch: u32,
    /// Frames the run lasted.
    frames: u64,
    /// SHA-256 of the 256 x 240 RGBA picture after these many frames.
    frame_sha256: BTreeMap<u64, String>,
    /// SHA-256 of every sample of the run: 48 kHz mono, 32-bit float,
    /// little-endian.
    audio_sha256: String,
}

/// Why a run did not pass.
#[derive(Debug)]
enum Failure {
    /// Something could not be done: [`EXIT_ERROR`].
    Error(String),
    /// A check failed: [`EXIT_FAIL`].
    Check(String),
    /// Another epoch was asked for: [`EXIT_EPOCH`].
    Epoch(String),
}

impl From<String> for Failure {
    fn from(e: String) -> Self {
        Self::Error(e)
    }
}

/// Run `rustynes test-rom`; returns the exit status.
#[must_use]
pub fn run(args: &RomTestArgs) -> u8 {
    match run_inner(args) {
        Ok(message) => {
            println!("{message}");
            EXIT_PASS
        }
        Err(Failure::Error(e)) => {
            eprintln!("rustynes test-rom: {e}");
            EXIT_ERROR
        }
        Err(Failure::Check(e)) => {
            println!("FAIL: {e}");
            EXIT_FAIL
        }
        Err(Failure::Epoch(e)) => {
            eprintln!("rustynes test-rom: {e}");
            EXIT_EPOCH
        }
    }
}

/// Refuse an epoch that is not this build's.
pub(crate) fn check_epoch(wanted: u32, whose: &str) -> Result<(), String> {
    if wanted == EMULATION_EPOCH {
        return Ok(());
    }
    Err(format!(
        "{whose} is for emulation epoch {wanted}, and this build is epoch {EMULATION_EPOCH}: \
         use a release of that epoch, or write the goldens again with --bless after checking \
         the new output"
    ))
}

fn require_epoch(wanted: u32, whose: &str) -> Result<(), Failure> {
    check_epoch(wanted, whose).map_err(Failure::Epoch)
}

fn read_golden(path: &Path) -> Result<Golden, Failure> {
    let what = path.display();
    let golden: Golden = serde_json::from_slice(&crate::dump_check::read_capped(path)?)
        .map_err(|e| format!("{what} is not a golden file: {e}"))?;
    if golden.schema != 1 {
        return Err(format!("{what} has schema {}, not 1", golden.schema).into());
    }
    require_epoch(golden.emulation_epoch, &what.to_string())?;
    if !(1..=MAX_FRAMES).contains(&golden.frames) {
        return Err(format!("{what} asks for {} frames", golden.frames).into());
    }
    check_points(golden.frame_sha256.keys().copied(), golden.frames)
        .map_err(|e| format!("{what}: {e}"))?;
    Ok(golden)
}

/// The frames whose picture to hash, each within the run.
fn check_points(at: impl Iterator<Item = u64>, frames: u64) -> Result<Vec<u64>, String> {
    let mut points: Vec<u64> = at.collect();
    points.sort_unstable();
    points.dedup();
    if points.len() > MAX_CHECKS {
        return Err(format!("more than {MAX_CHECKS} pictures to check"));
    }
    if let Some(f) = points.iter().find(|f| !(1..=frames).contains(f)) {
        return Err(format!(
            "frame {f} is outside the run (1 to {frames}); pictures are numbered by the frames \
             run so far"
        ));
    }
    Ok(points)
}

/// Encode a 256 x 240 RGBA picture as a PNG.
fn png_of(picture: &[u8]) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, 256, 240);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut w| w.write_image_data(picture))
        .map_err(|e| format!("cannot encode a picture: {e}"))?;
    Ok(bytes)
}

/// What a run collects.
struct Collector<'a> {
    frame: u64,
    points: &'a [u64],
    pictures: BTreeMap<u64, String>,
    audio: Sha256,
    wav: Option<WavWriter>,
    out: Option<OutputDir>,
}

impl Collector<'_> {
    fn after_frame(&mut self, nes: &mut Nes) -> Result<(), String> {
        self.frame += 1;
        let samples = nes.drain_audio();
        for s in &samples {
            self.audio.update(s.to_le_bytes());
        }
        if let Some(wav) = &mut self.wav {
            wav.write(&samples).map_err(|e| format!("audio.wav: {e}"))?;
        }
        if self.points.binary_search(&self.frame).is_ok() {
            let picture = nes.framebuffer();
            let hash = hex::encode(Sha256::digest(picture));
            if let Some(dir) = &self.out {
                dir.write(&format!("frame-{:06}.png", self.frame), &png_of(picture)?)?;
            }
            self.pictures.insert(self.frame, hash);
        }
        Ok(())
    }
}

/// The script being run.
#[cfg(feature = "scripting")]
struct Script {
    engine: rustynes_script::ScriptEngine,
    /// Buttons the script asked for, for the next frame only.
    held: [u8; 2],
}

/// Load a script; if it fails, `print` what it logged on the way there first.
#[cfg(feature = "scripting")]
fn load_source(
    engine: &mut rustynes_script::ScriptEngine,
    source: &str,
    print: impl FnMut(String),
) -> Result<(), Failure> {
    engine.load(source).map_err(|e| {
        engine.drain_log().into_iter().for_each(print);
        Failure::Check(format!("the script did not load: {e}"))
    })
}

#[cfg(feature = "scripting")]
impl Script {
    fn load(path: &Path) -> Result<Self, Failure> {
        let what = path.display();
        let source = String::from_utf8(crate::dump_check::read_capped(path)?)
            .map_err(|e| format!("{what} is not UTF-8 text: {e}"))?;
        let mut engine = rustynes_script::ScriptEngine::new().map_err(|e| e.to_string())?;
        load_source(&mut engine, &source, |line| println!("{line}"))?;
        if !engine.has_frame_work() {
            return Err(format!("{what} registers no callback, so it would check nothing").into());
        }
        // What it asked for while loading is for the first frame.
        let mut script = Self {
            engine,
            held: [0; 2],
        };
        script.drain();
        Ok(script)
    }

    /// Before a frame: the logs the script's callbacks read, and its buttons,
    /// unless a movie's input is being played, which is then all there is.
    fn before(&mut self, nes: &mut Nes, movie: bool) {
        nes.set_exec_logging(self.engine.needs_exec_log());
        nes.set_access_logging(self.engine.needs_access_log());
        nes.set_interrupt_logging(self.engine.needs_interrupt_log());
        let held = std::mem::take(&mut self.held);
        if movie {
            return;
        }
        for (port, held) in held.into_iter().enumerate() {
            nes.set_buttons(port, rustynes_core::Buttons::from_bits_truncate(held));
        }
    }

    /// Print what the script logged and take the buttons it asked for.
    fn drain(&mut self) {
        for line in self.engine.drain_log() {
            println!("{line}");
        }
        for control in self.engine.drain_controls() {
            // Pausing, save slots and screenshots are the window's.
            if let rustynes_script::ControlCmd::SetInput { port, buttons } = control
                && let Some(held) = self.held.get_mut(usize::from(port))
            {
                *held = buttons;
            }
        }
        // Nothing here reads these, and they are kept until drained.
        drop(self.engine.drain_draws());
        drop(self.engine.drain_clients());
        drop(self.engine.drain_tas_commands());
        #[cfg(feature = "script-ipc")]
        drop(self.engine.drain_comm());
    }

    /// After a frame: the callbacks, then what they printed and asked for.
    fn after(&mut self, nes: &mut Nes) -> Result<(), String> {
        let result = self.engine.on_frame(nes);
        self.drain();
        result.map_err(|e| e.to_string())
    }
}

/// Create the audio file in the output directory. The writer stages it under a
/// name of its own, created exclusively, and renames it into place.
fn open_audio(out: &OutputDir) -> Result<WavWriter, String> {
    let path = out.path("audio.wav");
    WavWriter::create(&path, DEFAULT_RATE).map_err(|e| format!("{}: {e}", path.display()))
}

/// How many frames a movie has.
fn movie_frames(path: &Path) -> Result<u64, String> {
    let movie = rustynes_core::Movie::deserialize(&crate::dump_check::read_capped(path)?)
        .map_err(|e| format!("{} is not a valid movie: {e}", path.display()))?;
    Ok(movie.len() as u64)
}

/// Compare a run with its golden, naming every part that differs.
fn compare(golden: &Golden, now: &Golden) -> Result<(), Failure> {
    let mut differs: Vec<String> = golden
        .frame_sha256
        .iter()
        .filter(|(frame, hash)| now.frame_sha256.get(frame) != Some(hash))
        .map(|(frame, _)| format!("the picture after frame {frame}"))
        .collect();
    if golden.audio_sha256 != now.audio_sha256 {
        differs.push("the audio".to_owned());
    }
    if differs.is_empty() {
        return Ok(());
    }
    Err(Failure::Check(format!(
        "{} differ(s) from the golden",
        differs.join(", ")
    )))
}

fn run_inner(args: &RomTestArgs) -> Result<String, Failure> {
    if let Some(epoch) = args.epoch {
        require_epoch(epoch, "--epoch")?;
    }
    if args.golden.is_none() && args.script.is_none() {
        return Err("nothing to check: give --script, --golden or both"
            .to_owned()
            .into());
    }
    let golden = match &args.golden {
        Some(path) if !args.bless => Some(read_golden(path)?),
        _ => None,
    };
    if let (Some(golden), Some(frames)) = (&golden, args.frames)
        && golden.frames != frames
    {
        return Err(format!("the golden is of {} frames, not {frames}", golden.frames).into());
    }
    let frames = match (args.frames, &golden, &args.movie) {
        (Some(frames), _, _) => frames,
        (None, Some(golden), _) => golden.frames,
        (None, None, Some(movie)) => movie_frames(movie)?.clamp(1, MAX_FRAMES),
        (None, None, None) => DEFAULT_FRAMES,
    };
    let points = match &golden {
        Some(g) => g.frame_sha256.keys().copied().collect(),
        None if args.check_at.is_empty() => vec![frames],
        None => check_points(args.check_at.iter().copied(), frames)?,
    };
    #[cfg(feature = "scripting")]
    let mut script = args.script.as_deref().map(Script::load).transpose()?;
    #[cfg(not(feature = "scripting"))]
    if args.script.is_some() {
        let why = "this build has no Lua: --script needs the `scripting` feature";
        return Err(why.to_owned().into());
    }
    let mut nes = load(&args.rom, None, DEFAULT_RATE)?;
    #[cfg_attr(not(feature = "scripting"), allow(unused_mut))]
    let mut broke: Option<String> = None;
    let (ran, seen) = drive(
        &mut nes,
        args.movie.as_deref(),
        frames,
        // Once a movie is known to play on this ROM, and not before: a run that
        // cannot start leaves nothing behind.
        |_| {
            let out = args.out.as_deref().map(OutputDir::claim).transpose()?;
            let wav = out.as_ref().map(open_audio).transpose()?;
            Ok(Collector {
                frame: 0,
                points: &points,
                pictures: BTreeMap::new(),
                audio: Sha256::new(),
                wav,
                out,
            })
        },
        |nes, seen| {
            #[cfg(feature = "scripting")]
            if let Some(script) = &mut script {
                script.before(nes, args.movie.is_some());
            }
            nes.run_frame();
            seen.after_frame(nes)?;
            #[cfg(feature = "scripting")]
            if let Some(script) = &mut script
                && let Err(e) = script.after(nes)
            {
                broke = Some(format!("frame {}: {e}", seen.frame));
                return Ok(false);
            }
            // A movie may be longer than the run asked for.
            Ok(seen.frame < frames)
        },
    )?;
    if let Some(wav) = seen.wav {
        wav.finish().map_err(|e| format!("audio.wav: {e}"))?;
    }
    if let Some(e) = broke {
        return Err(Failure::Check(e));
    }
    if ran < frames {
        return Err(format!("the movie ended after {ran} of {frames} frames").into());
    }
    let now = Golden {
        schema: 1,
        emulation_epoch: EMULATION_EPOCH,
        frames,
        frame_sha256: seen.pictures,
        audio_sha256: hex::encode(seen.audio.finalize()),
    };
    if let (Some(path), true) = (&args.golden, args.bless) {
        let mut text = serde_json::to_string_pretty(&now).map_err(|e| e.to_string())?;
        text.push('\n');
        crate::atomic_write::write_atomic(path, text.as_bytes())
            .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        return Ok(format!("wrote {} ({frames} frames)", path.display()));
    }
    if let Some(golden) = golden {
        compare(&golden, &now)?;
    }
    Ok(format!("PASS: {frames} frames"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The clean hazard ROM: it counts frames at `$11` and shows the count as
    /// the backdrop colour, and adds one to `$0302` while A is held.
    fn clean_rom() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/roms/hazards/clean.nes")
    }

    fn inner(args: &RomTestArgs) -> (u8, String) {
        match run_inner(args) {
            Ok(m) => (EXIT_PASS, m),
            Err(Failure::Error(m)) => (EXIT_ERROR, m),
            Err(Failure::Check(m)) => (EXIT_FAIL, m),
            Err(Failure::Epoch(m)) => (EXIT_EPOCH, m),
        }
    }

    /// A golden written by `--bless` passes, and each of its parts is checked:
    /// spoiling one hash fails the run and names the part.
    #[test]
    fn a_golden_passes_and_each_part_of_it_is_checked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("golden.json");
        let args = RomTestArgs {
            rom: clean_rom(),
            golden: Some(path.clone()),
            ..RomTestArgs::default()
        };
        let bless = RomTestArgs {
            bless: true,
            frames: Some(30),
            check_at: vec![20, 10, 30],
            out: Some(dir.path().join("out")),
            ..args.clone()
        };
        assert_eq!(inner(&bless).0, EXIT_PASS);
        assert_eq!(inner(&args), (EXIT_PASS, "PASS: 30 frames".to_owned()));
        for name in ["frame-000010.png", "frame-000030.png", "audio.wav"] {
            assert!(dir.path().join("out").join(name).is_file(), "{name}");
        }

        let good: Golden = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let hashes: std::collections::BTreeSet<_> = good.frame_sha256.values().collect();
        assert_eq!(hashes.len(), 3, "the three pictures differ");
        let write = |g: &Golden| std::fs::write(&path, serde_json::to_vec(g).unwrap()).unwrap();
        let mut bad = good.clone();
        bad.frame_sha256.insert(20, good.frame_sha256[&10].clone());
        write(&bad);
        let (code, message) = inner(&args);
        assert_eq!(code, EXIT_FAIL);
        assert!(message.contains("after frame 20") && !message.contains("frame 10"));
        let mut bad = good.clone();
        bad.audio_sha256 = "0".repeat(64);
        write(&bad);
        let (code, message) = inner(&args);
        assert_eq!(code, EXIT_FAIL);
        assert!(message.starts_with("the audio"), "{message}");

        // Another epoch is refused by name, not reported as a difference.
        let mut other = good;
        other.emulation_epoch += 1;
        other.audio_sha256 = "0".repeat(64);
        write(&other);
        assert_eq!(inner(&args).0, EXIT_EPOCH);
    }

    #[test]
    fn arguments_that_would_check_nothing_are_refused() {
        let args = RomTestArgs {
            rom: clean_rom(),
            frames: Some(5),
            ..RomTestArgs::default()
        };
        assert!(inner(&args).1.contains("nothing to check"));
        let dir = tempfile::tempdir().unwrap();
        let bless = RomTestArgs {
            golden: Some(dir.path().join("g.json")),
            bless: true,
            check_at: vec![6],
            ..args.clone()
        };
        assert!(inner(&bless).1.contains("outside the run"));
        let epoch = RomTestArgs {
            epoch: Some(EMULATION_EPOCH + 1),
            ..bless
        };
        assert_eq!(inner(&epoch).0, EXIT_EPOCH);
        std::fs::write(dir.path().join("g.json"), "{\"schema\":1}").unwrap();
        let broken = RomTestArgs {
            golden: Some(dir.path().join("g.json")),
            ..args
        };
        assert_eq!(inner(&broken).0, EXIT_ERROR);
    }

    /// `--out` goes through [`OutputDir`], whose tests cover the links a pull
    /// request could plant: nothing may be written into a directory that already
    /// holds something.
    #[cfg(unix)]
    #[test]
    fn output_goes_only_into_a_directory_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("victim");
        std::fs::write(&victim, "untouched").unwrap();
        for name in ["frame-000005.png", "audio.wav"] {
            let out = dir.path().join(format!("out-{name}"));
            std::fs::create_dir(&out).unwrap();
            std::os::unix::fs::symlink(&victim, out.join(name)).unwrap();
            let (code, message) = inner(&RomTestArgs {
                rom: clean_rom(),
                golden: Some(dir.path().join("g.json")),
                bless: true,
                frames: Some(5),
                out: Some(out),
                ..RomTestArgs::default()
            });
            assert_eq!(std::fs::read(&victim).unwrap(), b"untouched", "{name}");
            assert_eq!(code, EXIT_ERROR, "{name}: {message}");
            assert!(message.contains("is not empty"), "{message}");
        }
    }

    #[cfg(not(feature = "scripting"))]
    #[test]
    fn a_script_needs_a_build_with_lua() {
        let args = RomTestArgs {
            rom: clean_rom(),
            script: Some(PathBuf::from("x.lua")),
            ..RomTestArgs::default()
        };
        let (code, message) = inner(&args);
        assert_eq!(code, EXIT_ERROR);
        assert!(message.contains("no Lua"), "{message}");
    }

    #[cfg(feature = "scripting")]
    fn with_script(source: &str) -> (u8, String) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("check.lua");
        std::fs::write(&path, source).unwrap();
        inner(&RomTestArgs {
            rom: clean_rom(),
            frames: Some(30),
            script: Some(path),
            ..RomTestArgs::default()
        })
    }

    #[cfg(feature = "scripting")]
    #[test]
    fn a_failed_lua_assertion_fails_the_run() {
        let holds = "emu.onFrame(function() assert(emu.read(0x11) < 200, 'count') end)";
        assert_eq!(with_script(holds).0, EXIT_PASS);
        let fails = "emu.onFrame(function() assert(emu.read(0x11) < 5, 'count too high') end)";
        let (code, message) = with_script(fails);
        assert_eq!(code, EXIT_FAIL);
        assert!(message.contains("count too high"), "{message}");
        assert!(message.starts_with("frame "), "{message}");
        assert_eq!(with_script("this is not Lua").0, EXIT_FAIL);
        let (code, message) = with_script("local x = 1");
        assert_eq!(code, EXIT_ERROR);
        assert!(message.contains("registers no callback"), "{message}");
    }

    /// A run whose movie cannot be played creates no output.
    #[test]
    fn a_movie_that_cannot_play_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let (movie, out) = (dir.path().join("m.rnm"), dir.path().join("out"));
        std::fs::write(&movie, "not a movie").unwrap();
        let (code, message) = inner(&RomTestArgs {
            rom: clean_rom(),
            movie: Some(movie),
            golden: Some(dir.path().join("g.json")),
            bless: true,
            frames: Some(5),
            out: Some(out.clone()),
            ..RomTestArgs::default()
        });
        assert_eq!(code, EXIT_ERROR);
        assert!(message.contains("not a valid movie"), "{message}");
        assert!(!out.exists());
    }

    /// What a script printed before it failed to load is how its author finds
    /// out why.
    #[cfg(feature = "scripting")]
    #[test]
    fn a_script_that_fails_to_load_is_heard() {
        let mut engine = rustynes_script::ScriptEngine::new().unwrap();
        let mut heard = Vec::new();
        let source = "emu.log('got this far') error('no further')";
        let failed = load_source(&mut engine, source, |line| heard.push(line));
        assert!(matches!(failed, Err(Failure::Check(_))));
        assert_eq!(heard, ["got this far"]);
    }

    /// A movie of `frames` frames of no input on the clean ROM, in `dir`.
    fn idle_movie(dir: &Path, frames: usize) -> PathBuf {
        let mut nes = Nes::from_rom(&std::fs::read(clean_rom()).unwrap()).unwrap();
        let mut editor = crate::tastudio::TasEditor::new_from_power_on(&mut nes, 1 << 20, 60);
        editor.set_input(frames - 1, rustynes_core::FrameInput::default());
        let path = dir.join("idle.rnm");
        std::fs::write(&path, editor.to_movie(&nes).serialize()).unwrap();
        path
    }

    /// With nothing else saying how long to run, the movie does, shorter or
    /// longer than the default.
    #[test]
    fn a_movie_sets_the_length_of_the_run() {
        let dir = tempfile::tempdir().unwrap();
        let golden = dir.path().join("g.json");
        let args = |movie| RomTestArgs {
            rom: clean_rom(),
            movie: Some(movie),
            golden: Some(golden.clone()),
            bless: true,
            ..RomTestArgs::default()
        };
        for frames in [30, 620] {
            let (code, message) = inner(&args(idle_movie(dir.path(), frames)));
            assert_eq!(code, EXIT_PASS, "{message}");
            assert_eq!(read_golden(&golden).unwrap().frames, frames as u64);
        }
    }

    /// A movie's input is the run's: the script may watch, not press.
    #[cfg(feature = "scripting")]
    #[test]
    fn a_movies_input_wins_over_the_scripts() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("press.lua");
        let source = "emu.onFrame(function() emu.setInput(0, 1); \
                      assert(emu.read(0x0302) == 0, 'the press was seen') end)";
        std::fs::write(&script, source).unwrap();
        let (code, message) = inner(&RomTestArgs {
            rom: clean_rom(),
            movie: Some(idle_movie(dir.path(), 30)),
            script: Some(script),
            ..RomTestArgs::default()
        });
        assert_eq!((code, message.as_str()), (EXIT_PASS, "PASS: 30 frames"));
    }

    /// Every way a script can be called on each frame counts as a check.
    #[cfg(feature = "scripting")]
    #[test]
    fn every_kind_of_callback_is_a_callback() {
        for register in [
            "emu.run(function() while true do emu.frameadvance() assert(false, 'ran') end end)",
            "emu.addEventCallback(function() assert(false, 'ran') end, 'startFrame')",
            "emu.addEventCallback(function() assert(false, 'ran') end, 'endFrame')",
            "emu.addEventCallback(function() assert(false, 'ran') end, 'inputPolled')",
            "emu.onRead(0x4016, function() assert(false, 'ran') end)",
        ] {
            let (code, message) = with_script(register);
            assert_eq!(code, EXIT_FAIL, "{register}: {message}");
            assert!(message.contains("ran"), "{register}: {message}");
        }
    }

    /// A press asked for while the script loads is held for the first frame.
    #[cfg(feature = "scripting")]
    #[test]
    fn a_press_at_load_is_held_for_the_first_frame() {
        let (code, message) = with_script(
            "emu.setInput(0, 0x81)
             local n = 0
             emu.onFrame(function() n = n + 1
               if n == 1 then assert(joypad:get(0) == 0x81, 'held ' .. joypad:get(0)) end
               if n == 2 then assert(joypad:get(0) == 0, 'still held') end end)",
        );
        assert_eq!(code, EXIT_PASS, "{message}");
    }

    /// `emu.setInput` holds its buttons for one frame, as in the window.
    #[cfg(feature = "scripting")]
    #[test]
    fn a_script_can_press_buttons() {
        let (code, message) = with_script(
            "local n, seen = 0, 0
             emu.onFrame(function()
               n = n + 1
               if n == 10 then emu.setInput(0, 0x01) end
               if n > 10 and emu.read(0x0302) ~= 0 and seen == 0 then seen = n end
               if n == 30 then
                 assert(seen > 0, 'never pressed')
                 assert(emu.read(0x0302) == 1, 'held for ' .. emu.read(0x0302))
               end
             end)",
        );
        assert_eq!(code, EXIT_PASS, "{message}");
    }
}
