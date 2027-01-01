// The headless harness has no window and no audio device; a failure to build one
// of its consoles is a broken bench, and panics.
//! v3.8.2 (S3.2): Criterion bench for one TURN of the emulation thread, the
//! call the shipped desktop build makes for every frame:
//! [`EmuCore::latch`] and [`EmuCore::produce_one_frame`].
//!
//! `rustynes-core`'s `full_frame` times the console alone. Everything the
//! frontend adds to a frame was in no benchmark: the speculative frames of
//! run-ahead, the history viewer's anchors, the race's ghost. Four rows, on one
//! ROM and one input (hold Right in the ghost demo), so their differences mean
//! something:
//!
//! * `frontend/turn_plain`: run-ahead off.
//! * `frontend/turn_run_ahead_1`: depth 1, the shipped default.
//! * `frontend/turn_race`: a race with a ghost. The ghost's console runs on a
//!   thread of its own (ADR 0056), so this is what a race costs the emulation
//!   thread: one console, the RAM samples and the drawing. Run-ahead is asked
//!   for and off, as it is in a race.
//! * `frontend/race_ghost_block`: that other thread. From the start of a race
//!   until the ghost's first confirmed block is there: a console built, 30
//!   frames replayed with pixel provenance on, the player cut out of each, one
//!   checkpoint. A worker that gets slower does not show in the row above until
//!   it can no longer keep up, so it has a row.
//!
//! # Each row says what it reached
//!
//! A bench that measures something else than its name says is worse than none
//! (`docs/agents/perf-and-panels.md`). Every row counts the turns in which the
//! thing it is named for happened and prints the count, and a whole segment of turns
//! without it is a panic (a row that a filter leaves out prints zero): the picture shown was the next frame's (run-ahead), or the ghost's frame was
//! there in time and changed the picture (race). A race turn whose ghost was
//! late is not timed as one: at full tilt the player's console can overtake the
//! worker, which a race at 60 frames a second does not.
//!
//! Needs two free processor cores.

use std::hint::black_box;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use criterion::{Criterion, SamplingMode, criterion_group, criterion_main};
use rustynes_core::{Buttons, Nes};
use rustynes_frontend::audio::AudioSink;
use rustynes_frontend::config::ExpansionDevice;
use rustynes_frontend::emu::{EmuCore, FrameInputs, FrameSinks};
use rustynes_frontend::race::map::GhostMap;
use rustynes_frontend::race::{GhostRun, GhostState, RaceSetup};

/// Turns taken before the first timed one: past boot, with a moving picture.
const WARM_TURNS: usize = 20;
/// Turns taken from one prepared core. The ghost runs at twice the player's
/// speed, so for this long it is on the same screen.
const SEGMENT: usize = 100;

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/roms/ghost")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

const fn inputs(p1: Buttons, run_ahead: u32) -> FrameInputs {
    let none = Buttons::empty();
    FrameInputs {
        buttons: [p1, none, none, none],
        four_score: false,
        microphone: false,
        rewind_held: false,
        hardcore_blocked: false,
        run_ahead,
        expansion: ExpansionDevice::None,
        mouse_nes: (u16::MAX, u16::MAX),
        mouse_pressed: false,
        turbo_mask: none,
        turbo_period: 1,
        opposing_directions: false,
        power_pad: 0,
        mouse_delta: (0, 0),
        mouse_right: false,
        mouse_sensitivity: 0,
        family_keyboard: [0; 9],
        konami_hyper_shot: 0,
        bandai_hyper_shot: 0,
        network_keys: 0,
    }
}

/// An audio device that takes every sample and plays none.
struct Silent;

impl AudioSink for Silent {
    fn sample_rate(&self) -> u32 {
        44_100
    }
    fn push_samples(&mut self, samples: &[f32]) {
        black_box(samples.len());
    }
}

fn turn(core: &mut EmuCore, inputs: &FrameInputs) {
    core.latch(inputs);
    core.produce_one_frame(
        inputs,
        &mut FrameSinks {
            audio: Some(&mut Silent),
            #[cfg(feature = "retroachievements")]
            ra: None,
        },
    );
}

/// The game a frontend has just loaded.
fn core(rom: &[u8]) -> EmuCore {
    let mut core = EmuCore::new();
    core.set_nes(Nes::from_rom(rom).expect("the demo loads"));
    core
}

/// `core` after [`WARM_TURNS`] turns.
fn warmed(rom: &[u8], inputs: &FrameInputs) -> EmuCore {
    let mut core = core(rom);
    for _ in 0..WARM_TURNS {
        turn(&mut core, inputs);
    }
    core
}

/// A prepared core and the turns it has left. It lives as long as its row and
/// not as long as one sample, because a sample can be a single turn, and a race
/// takes most of a second to prepare.
struct Segment<P, R> {
    /// Makes a core, ready for its first timed turn.
    prepare: P,
    /// Looks at the core after each turn, untimed, with the turn's number in the
    /// segment, and says whether it was one the row is named for.
    reached: R,
    core: Option<EmuCore>,
    taken: usize,
}

impl<P: FnMut() -> EmuCore, R: FnMut(&EmuCore, usize) -> bool> Segment<P, R> {
    const fn new(prepare: P, reached: R) -> Self {
        Self {
            prepare,
            reached,
            core: None,
            taken: 0,
        }
    }

    /// Time `iters` turns of the kind the row is named for. The others are taken
    /// and not counted, and a whole segment of them is a panic.
    fn time(&mut self, iters: u64, inputs: &FrameInputs) -> Duration {
        let mut spent = Duration::ZERO;
        let (mut left, mut missed) = (iters, 0);
        while left > 0 {
            if self.taken == SEGMENT
                && let Some(old) = self.core.take()
            {
                end_race(old);
            }
            let core = self.core.get_or_insert_with(|| {
                self.taken = 0;
                (self.prepare)()
            });
            let start = Instant::now();
            turn(core, inputs);
            let took = start.elapsed();
            let hit = (self.reached)(core, self.taken);
            self.taken += 1;
            if hit {
                spent += took;
                left -= 1;
                missed = 0;
            } else {
                missed += 1;
                assert!(
                    missed < SEGMENT,
                    "none of {SEGMENT} turns was one this row is named for"
                );
            }
        }
        spent
    }
}

fn bench_turns(c: &mut Criterion) {
    let rom: Arc<[u8]> = fixture("ghost_demo.nes").into();
    let mut group = c.benchmark_group("frontend");
    // A flat number of turns a sample: with the default, linear, sampling the
    // last samples hold 100 times the first one's.
    group.sampling_mode(SamplingMode::Flat).sample_size(20);

    let plain = inputs(Buttons::RIGHT, 0);
    let mut turns = 0u64;
    let mut row = Segment::new(
        || warmed(&rom, &plain),
        |_, _| {
            turns += 1;
            true
        },
    );
    group.bench_function("turn_plain", |b| b.iter_custom(|n| row.time(n, &plain)));
    println!("reached: {turns} plain turns");

    // What run-ahead shows is the picture the plain core shows one turn later.
    let ahead = inputs(Buttons::RIGHT, 1);
    let (first, next_pictures): (Vec<u8>, Vec<Vec<u8>>) = {
        let mut core = warmed(&rom, &plain);
        turn(&mut core, &plain);
        let first = core.present_fb.clone();
        let next = (0..SEGMENT)
            .map(|_| {
                turn(&mut core, &plain);
                core.present_fb.clone()
            })
            .collect();
        (first, next)
    };
    let mut speculated = 0u64;
    let mut row = Segment::new(
        || warmed(&rom, &ahead),
        |core, i| {
            let next = core.present_fb == next_pictures[i];
            // The picture a turn without run-ahead would have shown is another one.
            let without = i.checked_sub(1).map_or(&first, |i| &next_pictures[i]);
            let moved = next_pictures[i] != *without;
            speculated += u64::from(next && moved);
            next && moved
        },
    );
    group.bench_function("turn_run_ahead_1", |b| {
        b.iter_custom(|n| row.time(n, &ahead));
    });
    println!("reached: {speculated} run-ahead turns that showed the next frame");

    bench_race(&mut group, &rom);
    group.finish();
}

/// A run of the demo from power-on to the post, at full speed.
fn ghost_run(setup: &RaceSetup, rom: &[u8]) -> GhostRun {
    let mut core = core(rom);
    core.start_race(setup.clone()).expect("a race starts");
    let fast = inputs(Buttons::RIGHT | Buttons::A, 1);
    for _ in 0..1200 {
        turn(&mut core, &fast);
        if let Some(result) = core.race.take_result() {
            return result.as_ghost();
        }
    }
    panic!("the demo's post was not reached");
}

/// End the race in `core`, if one is on, and wait until its ghost's thread has ended
/// too: it stops
/// within a frame, which is long enough to run beside what is timed next.
fn end_race(core: EmuCore) {
    let ended = core.race.ghost_has_ended();
    drop(core);
    let begun = Instant::now();
    while !ended() {
        assert!(begun.elapsed() < Duration::from_secs(60), "it never ends");
        std::thread::sleep(Duration::from_micros(200));
    }
}

fn bench_race(
    group: &mut criterion::BenchmarkGroup<'_, criterion::measurement::WallTime>,
    rom: &Arc<[u8]>,
) {
    let nes = Nes::from_rom(rom).expect("the demo loads");
    let text = String::from_utf8(fixture("ghost_demo.toml")).expect("the map is text");
    let map = Arc::new(GhostMap::parse_for(&text, nes.rom_sha256()).expect("the map is valid"));
    let setup = RaceSetup::from_console(Arc::clone(rom), &nes, map);
    let run = ghost_run(&setup, rom);
    assert!(
        run.movie.len() > WARM_TURNS + SEGMENT + 30,
        "the ghost outlasts a segment"
    );
    let setup = setup.with_ghost(run).expect("the same start");

    // Start a race and wait for the ghost's first block, and say how long it took.
    let start = |core: &mut EmuCore| {
        let begun = Instant::now();
        core.start_race(setup.clone()).expect("a race starts");
        core.finish_getting_ready();
        begun.elapsed()
    };

    let race = inputs(Buttons::RIGHT, 1);
    let mut drawn = 0u64;
    let mut late = 0u64;
    let mut row = Segment::new(
        || {
            let mut core = core(rom);
            let block = start(&mut core);
            // Let the worker fill its queue, four blocks, as it would have in
            // the first seconds of a race that is paced.
            std::thread::sleep(block * 5);
            for _ in 0..WARM_TURNS {
                turn(&mut core, &race);
            }
            core
        },
        |core, _| {
            let status = core.race.status();
            let nes = core.nes.as_ref().expect("loaded");
            let shown = status.ghost == GhostState::Racing
                && !status.ghost_late
                && core.present_fb != nes.framebuffer();
            drawn += u64::from(shown);
            late += u64::from(status.ghost_late);
            shown
        },
    );
    group.bench_function("turn_race", |b| b.iter_custom(|n| row.time(n, &race)));
    // Its core still has a race on, and with it a ghost's thread, which must not
    // run beside the one the next row times.
    if let Some(core) = row.core.take() {
        end_race(core);
    }
    println!("reached: {drawn} race turns with the ghost drawn ({late} late, not timed)");

    let mut blocks = 0u64;
    group.sample_size(10);
    group.bench_function("race_ghost_block", |b| {
        b.iter_custom(|n| {
            let mut spent = Duration::ZERO;
            for _ in 0..n {
                let mut core = core(rom);
                spent += start(&mut core);
                turn(&mut core, &race);
                let status = core.race.status();
                assert!(
                    status.ghost == GhostState::Racing && !status.ghost_late,
                    "the block was there, and not only the two seconds over"
                );
                blocks += 1;
                end_race(core);
            }
            spent
        });
    });
    println!("reached: {blocks} first blocks of a ghost");
}

criterion_group!(benches, bench_turns);
criterion_main!(benches);
