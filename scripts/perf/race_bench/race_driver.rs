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
//! to stdout, a JSON object a line.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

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

#[derive(Default)]
struct Seen {
    looks: u32,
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
                println!(
                    "{{\"commit\":\"{}\"}}",
                    option_env!("RACE_BENCH_COMMIT").unwrap_or("?")
                );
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
                        drive.from = Some(self.start_measuring(now));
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
                }
                if now.duration_since(since) < MEASURE {
                    return;
                }
                self.report(name, since, frames, underruns, &drive.seen);
            }
        }
        let Some(name) = drive.plan.get(drive.next).cloned() else {
            println!("{{\"done\":true}}");
            self.should_exit = true;
            return;
        };
        drive.next += 1;
        drive.from = None;
        self.begin(&name, &mut drive.raced);
        // With what the window would say, such as why there is no race.
        let said = self.race_ui.message.replace(['"', '\\'], "'");
        println!("{{\"begin\":\"{name}\",\"said\":\"{said}\"}}");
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

    fn start_measuring(&mut self, now: Instant) -> (Instant, u64, u64) {
        let mut emu = self.emu.lock();
        emu.perf.clear();
        let frames = emu.nes.as_ref().map_or(0, rustynes_core::Nes::frame);
        (now, frames, self.underruns())
    }

    fn underruns(&self) -> u64 {
        self.audio.as_ref().map_or(0, |a| a.queue.underruns())
    }

    fn report(&self, name: &str, since: Instant, frames: u64, underruns: u64, seen: &Seen) {
        let (view, now_at, active) = {
            let emu = self.emu.lock();
            let at = emu.nes.as_ref().map_or(0, rustynes_core::Nes::frame);
            (emu.perf.view(), at, emu.race.is_active())
        };
        let seconds = since.elapsed().as_secs_f64();
        let p = view.produced;
        let knows_late = late(&self.emu.lock().race.status()).is_some();
        println!(
            "{{\"phase\":\"{name}\",\"seconds\":{seconds:.3},\"frames\":{},\
             \"drops\":{},\"bursts\":{},\"underruns\":{},\"audio\":{},\
             \"p50\":{:.3},\"p95\":{:.3},\"p99\":{:.3},\"max\":{:.3},\"samples\":{},\
             \"cost_p50\":{:.3},\"cost_p99\":{:.3},\
             \"race\":{active},\"looks\":{},\"racing\":{},\"late\":{},\
             \"docked\":{},\"popped\":{}}}",
            now_at.saturating_sub(frames),
            view.snap_forwards,
            view.catchup_bursts,
            self.underruns() - underruns,
            self.audio.is_some(),
            p.p50_ms,
            p.p95_ms,
            p.p99_ms,
            p.max_ms,
            p.count,
            view.produce_cost.p50_ms,
            view.produce_cost.p99_ms,
            seen.looks,
            seen.racing,
            if knows_late {
                seen.late.to_string()
            } else {
                "null".to_owned()
            },
            self.debugger.as_ref().is_some_and(crate::debugger::DebuggerOverlay::race_open),
            self.detached.has_panel("ghost_race"),
        );
    }
}
