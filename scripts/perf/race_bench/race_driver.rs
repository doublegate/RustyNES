// SPDX-License-Identifier: GPL-3.0-or-later
//! The driver of `scripts/perf/race_bench.py`: it presses the buttons of a ghost race
//! and reads the program's own counters.
//!
//! NOT part of RustyNES. No branch contains it: the script copies it into a throwaway
//! checkout of each build it compares, as `app/race_ops/race_driver.rs`, and adds the
//! two lines that call it once a redraw. It therefore uses only what v3.8.1 and later
//! versions have in common, and does nothing the window's buttons and a keyboard do
//! not do. Between two phases it only looks at a clock, and five times a second at the
//! race's status, under the lock the redraw takes for the same purpose anyway.
//!
//! `RACE_BENCH_PLAN` lists the phases. Each is warmed up for `WARM_UP`, then measured
//! for `MEASURE`; the script puts load on the machine while a phase ending in `+load`
//! runs. The first is `record`, the second `plain`, which ends it. What is measured goes
//! to stdout, a JSON object a line after the word `RACE_BENCH`.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use winit::event::ElementState;
use winit::keyboard::PhysicalKey;

use super::{App, RaceRequest};
use crate::debugger::ToolPanel;
use crate::race::{GhostState, RaceStatus};
use web_time::Instant;

/// Long enough for the ghost to be ready, a window to open and the load to bite.
const WARM_UP: Duration = Duration::from_secs(3);
/// 600 frames at full speed, which is what the program's percentile window holds.
const MEASURE: Duration = Duration::from_secs(10);
/// The run that is raced against: longer than a phase, so the ghost is never done.
const RECORD: Duration = Duration::from_secs(16);
/// The player walks to and fro, and so never reaches the post that ends a run.
const TURN: Duration = Duration::from_millis(900);

/// Whether the ghost is hidden because it is behind. v3.8.1 knows no such state: it
/// holds the player up instead. The script writes `Some(status.ghost_late)` here where
/// the build has it.
const fn late(status: &RaceStatus) -> Option<bool> {
    let _ = status;
    None // RACE_BENCH_LATE
}

/// One line for the script. JSON has no line breaks of its own, whatever is in it.
fn say(what: &Value) {
    println!("RACE_BENCH {what}");
}

#[derive(Default)]
struct Seen {
    looks: u32,
    /// The race window was as the phase's name says.
    window: u32,
    late: u32,
    /// The ghost was there and had not come to its end or lost its way.
    racing: u32,
}

struct Drive {
    plan: Vec<String>,
    next: usize,
    /// When the phase began.
    begun: Instant,
    /// When its measurement did, with the frames and underruns until then.
    from: Option<(Instant, u64, u64)>,
    looked: Instant,
    seen: Seen,
    turned: Instant,
    left: bool,
    raced: bool,
}

static DRIVE: Mutex<Option<Drive>> = Mutex::new(None);

impl App {
    /// Once a redraw.
    pub(super) fn drive_race(&mut self) {
        if self.should_exit {
            return;
        }
        let mut slot = DRIVE.lock().unwrap_or_else(PoisonError::into_inner);
        let now = Instant::now();
        let drive = match slot.as_mut() {
            Some(drive) => drive,
            None => {
                let Ok(plan) = std::env::var("RACE_BENCH_PLAN") else {
                    return;
                };
                if self.emu.lock().nes.is_none() {
                    return;
                }
                say(&json!({"commit": option_env!("RACE_BENCH_COMMIT")}));
                slot.insert(Drive {
                    plan: plan.split(',').map(str::to_owned).collect(),
                    next: 0,
                    begun: now,
                    from: None,
                    looked: now,
                    seen: Seen::default(),
                    turned: now,
                    left: false,
                    raced: false,
                })
            }
        };
        if now.duration_since(drive.turned) >= TURN {
            drive.turned = now;
            drive.left = !drive.left;
            self.walk(drive.left);
        }
        // `next` is one more than the phase that runs; none does at first.
        let running = drive.next.checked_sub(1).map(|n| drive.plan[n].clone());
        let phase_for = now.duration_since(drive.begun);
        match running.as_deref() {
            None if phase_for < WARM_UP => return,
            Some("record") if phase_for < RECORD => return,
            None | Some("record") => {}
            Some(name) => {
                let Some((since, frames, underruns)) = drive.from else {
                    if phase_for >= WARM_UP {
                        drive.from = Some(self.start_measuring());
                        drive.seen = Seen::default();
                    }
                    return;
                };
                if now.duration_since(drive.looked) >= Duration::from_millis(200) {
                    drive.looked = now;
                    let status = self.emu.lock().race.status();
                    drive.seen.looks += 1;
                    drive.seen.late += u32::from(late(&status) == Some(true));
                    let there = matches!(status.ghost, GhostState::Racing | GhostState::Unchecked);
                    drive.seen.racing += u32::from(there);
                    let wanted = match name.trim_end_matches("+load") {
                        "docked" => (true, false),
                        "popped" => (true, true),
                        _ => (false, false),
                    };
                    drive.seen.window += u32::from(self.race_window() == wanted);
                }
                if now.duration_since(since) < MEASURE {
                    return;
                }
                self.report(name, since, frames, underruns, &drive.seen);
            }
        }
        let Some(name) = drive.plan.get(drive.next).cloned() else {
            say(&json!({"done": true}));
            self.should_exit = true;
            return;
        };
        drive.next += 1;
        drive.from = None;
        self.begin(&name, &mut drive.raced);
        // With what the window would say, such as why there is no race.
        say(&json!({"begin": name, "said": self.race_ui.message}));
        // After what the button did, so that a slow start does not shorten the phase.
        drive.begun = Instant::now();
    }

    /// Hold the pad to one side, through the keyboard's own path.
    fn walk(&mut self, left: bool) {
        let pad = self.config.input.player1.clone();
        for (name, held) in [(pad.left, left), (pad.right, !left)] {
            if let Some(code) = crate::input::parse_keycode(&name) {
                let state = if held {
                    ElementState::Pressed
                } else {
                    ElementState::Released
                };
                let _ = self.input.handle_key(PhysicalKey::Code(code), state);
            }
        }
        #[cfg(feature = "emu-thread")]
        self.publish_shared_input();
    }

    fn begin(&mut self, phase: &str, raced: &mut bool) {
        let what = phase.trim_end_matches("+load");
        match what {
            "record" => self.handle_race_request(RaceRequest::Record),
            "plain" => self.handle_race_request(RaceRequest::End),
            _ => {
                // The recording is the last run until the first race against it ends;
                // `Restart` keeps the ghost.
                self.handle_race_request(if std::mem::replace(raced, true) {
                    RaceRequest::Restart
                } else {
                    RaceRequest::RaceLast
                });
            }
        }
        if let Some(debugger) = self.debugger.as_mut() {
            if matches!(what, "docked" | "popped") {
                debugger.open_panel(ToolPanel::GhostRace);
            }
            if what == "popped" {
                debugger.detached_panels_mut().insert("ghost_race");
            }
        }
    }

    fn start_measuring(&mut self) -> (Instant, u64, u64) {
        let mut emu = self.emu.lock();
        // Once it is ours: the wait for it is in no frame that is counted.
        let now = Instant::now();
        emu.perf.clear();
        let frames = emu.nes.as_ref().map_or(0, rustynes_core::Nes::frame);
        (now, frames, self.underruns())
    }

    fn underruns(&self) -> u64 {
        self.audio.as_ref().map_or(0, |a| a.queue.underruns())
    }

    /// Whether the race window is open, and in a window of its own.
    fn race_window(&self) -> (bool, bool) {
        let open = self.debugger.as_ref();
        let open = open.is_some_and(crate::debugger::DebuggerOverlay::race_open);
        (open, self.detached.has_panel("ghost_race"))
    }

    fn report(&self, name: &str, since: Instant, frames: u64, underruns: u64, seen: &Seen) {
        let (view, at, status, seconds) = {
            let emu = self.emu.lock();
            // With the count of frames, not after what follows.
            let seconds = since.elapsed().as_secs_f64();
            let at = emu.nes.as_ref().map_or(0, rustynes_core::Nes::frame);
            (emu.perf.view(), at, emu.race.status(), seconds)
        };
        let (docked, popped) = self.race_window();
        let gaps = self.underruns();
        let p = view.produced;
        say(&json!({
            "phase": name,
            "seconds": seconds,
            // A console that was started again counts from nothing.
            "frames": at.saturating_sub(frames),
            "underruns": gaps.saturating_sub(underruns),
            "drops": view.snap_forwards,
            "bursts": view.catchup_bursts,
            // So does a sound output, and what it had lost by then is not known.
            "audio": self.audio.is_some() && gaps >= underruns,
            "p50": p.p50_ms,
            "p95": p.p95_ms,
            "p99": p.p99_ms,
            "max": p.max_ms,
            "samples": p.count,
            "cost_p50": view.produce_cost.p50_ms,
            "cost_p99": view.produce_cost.p99_ms,
            "race": status.active,
            "looks": seen.looks,
            "racing": seen.racing,
            "window": seen.window,
            "late": late(&status).map(|_| seen.late),
            "docked": docked,
            "popped": popped,
        }));
    }
}
