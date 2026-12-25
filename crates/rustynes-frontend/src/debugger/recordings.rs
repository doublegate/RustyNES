//! v3.8.2 (S3.5): a recording stops when the window it is for is closed.
//!
//! Several debugger windows switch on a recording in the core: every pixel's
//! origin, every APU register write, every bus access, every instruction. All of
//! it is off until asked for, and all of it costs time on every frame. Until
//! v3.8.2 closing the window did not switch it off again, so a window opened once
//! went on costing for the rest of the session with nothing on screen to say so.
//!
//! What was true, window by window (the v3.8.2 audits disagreed about it):
//!
//! | Window | Records | On closing, before |
//! | --- | --- | --- |
//! | Pixel Provenance | pixel provenance, write attribution | stayed on |
//! | Audio Provenance | register attribution, the mix of every CPU cycle | stayed on |
//! | Event Viewer, PPU (Scanline) | the frame's register accesses | stayed on |
//! | Trace Logger | every instruction | stayed on |
//! | CPU (call stack) | the execution and interrupt logs | meant to stop; the pump could only ever switch them on, so they stayed on |
//! | CPU (profiler) | the trace ring, and a pass over it each frame | stayed on |
//! | Memory (heatmap, access counters) | every bus access, the execution log | stayed on |
//! | Watch | the execution and access logs, and a pass over both each frame | stayed on |
//! | Performance | a log written to a file | goes on, and should: the file is the point |
//! | HD Pixel, Input Display, RAM Atlas, Latency Oracle, Divergence Lens | nothing between redraws | nothing to stop |
//!
//! A CPU breakpoint is not a recording: it stops the game, whatever is open.
//!
//! # How
//!
//! The overlay compares which windows are open with what it settled last
//! ([`Recordings::owed`], no emulator needed), and when they differ the next
//! holder of the core settles it ([`Recordings::settle`]): the egui pass that
//! closed the window, or the pump after the next produced frame. A paused game
//! records nothing, so waiting for a frame costs nothing.
//!
//! What a window has gathered stays, and so do its settings: opened again, a ticked
//! heatmap or watch list goes on from there. The core's four own recordings start
//! again only when asked, as they did after a ROM load.

use rustynes_core::Nes;

use super::callstack::CallstackTracker;

/// Which windows that own a recording are open.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // one flag a window
pub(super) struct Open {
    /// The CPU window: the call stack and the profiler.
    pub cpu: bool,
    /// The Event Viewer or the PPU window, whose Scanline tab shares its log.
    pub events: bool,
    /// The Trace Logger.
    pub trace: bool,
    /// The Memory window: the heatmap and the access counters.
    pub memory: bool,
    /// The Watch window.
    pub watch: bool,
    /// Pixel Provenance.
    pub provenance: bool,
    /// Audio Provenance.
    pub audio_provenance: bool,
}

/// The windows that were open when the recordings were last settled.
#[derive(Debug, Default)]
pub(super) struct Recordings {
    seen: Open,
}

impl Recordings {
    /// Whether a window has been opened or closed since [`Self::settle`].
    pub(super) fn owed(&self, now: Open) -> bool {
        self.seen != now
    }

    /// Stop what belongs to each window closed since the last call. A recording
    /// two windows share stops with the second one.
    pub(super) fn settle(&mut self, now: Open, nes: &mut Nes, callstack: &mut CallstackTracker) {
        let was = core::mem::replace(&mut self.seen, now);
        // Before the profile stops, which gives the trace ring back to this window.
        if now.trace && !was.trace {
            callstack.trace_window_opened();
        }
        // Before the trace window closes, for the same reason.
        if was.cpu && !now.cpu {
            callstack.stop_profile(nes);
        }
        if was.trace && !now.trace {
            callstack.trace_window_closed(nes);
        }
        if was.events && !now.events {
            nes.set_event_logging(false);
        }
        if was.provenance && !now.provenance {
            nes.set_pixel_provenance(false);
            nes.set_write_attribution(false);
        }
        if was.audio_provenance && !now.audio_provenance {
            nes.set_audio_provenance(false);
        }
    }
}

/// The core's per-frame logs a reader wants: the debugger's windows, or a script.
///
/// The logs are one set of switches with two owners. Each used to write them for
/// itself: a running script switched off what the Watch window had asked for, and
/// the debugger, not knowing what the script wanted, never dared switch the
/// execution log off. Now each writes both needs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LogNeeds {
    /// `Nes::set_exec_logging`.
    pub exec: bool,
    /// `Nes::set_access_logging`.
    pub access: bool,
    /// `Nes::set_interrupt_logging`.
    pub interrupt: bool,
}

impl LogNeeds {
    /// What either wants.
    #[must_use]
    pub const fn or(self, other: Self) -> Self {
        Self {
            exec: self.exec || other.exec,
            access: self.access || other.access,
            interrupt: self.interrupt || other.interrupt,
        }
    }

    /// Set the core's switches to exactly this. Only through [`LogSwitches`], which
    /// remembers it.
    const fn apply(self, nes: &mut Nes) {
        nes.set_exec_logging(self.exec);
        nes.set_access_logging(self.access);
        nes.set_interrupt_logging(self.interrupt);
    }
}

/// The switches as they were last set, by whichever of the two owners.
#[derive(Debug, Default)]
pub(super) struct LogSwitches(LogNeeds);

impl LogSwitches {
    /// Switch the core's logs to `needs`.
    pub(super) const fn set(&mut self, needs: LogNeeds, nes: &mut Nes) {
        self.0 = needs;
        needs.apply(nes);
    }

    /// Whether they are not what is needed now, so that somebody has to set them.
    pub(super) fn owed(&self, needs: LogNeeds) -> bool {
        self.0 != needs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nes() -> Nes {
        // An NROM image that loops: the recordings are about switches, not games.
        let mut rom = b"NES\x1A\x01\x01\0\0\0\0\0\0\0\0\0\0".to_vec();
        let mut prg = vec![0xEAu8; 0x4000];
        prg[0x3FFC..0x3FFE].copy_from_slice(&[0x00, 0xC0]);
        prg[0x3FF0..0x3FF3].copy_from_slice(&[0x4C, 0x00, 0xC0]);
        rom.extend(prg);
        rom.extend([0u8; 0x2000]);
        Nes::from_rom(&rom).expect("loads")
    }

    /// Every recording switch the core has, by name.
    fn armed(nes: &Nes) -> Vec<&'static str> {
        [
            ("exec log", nes.exec_logging()),
            ("access log", nes.access_logging()),
            ("interrupt log", nes.interrupt_logging()),
            ("event log", nes.event_logging()),
            ("trace", nes.trace_enabled()),
            ("pixel provenance", nes.pixel_provenance().is_some()),
            ("write attribution", nes.write_attribution().is_some()),
            ("audio provenance", nes.audio_provenance_armed()),
        ]
        .into_iter()
        .filter_map(|(name, on)| on.then_some(name))
        .collect()
    }

    const ALL: Open = Open {
        cpu: true,
        events: true,
        trace: true,
        memory: true,
        watch: true,
        provenance: true,
        audio_provenance: true,
    };

    /// The acceptance of S3.5: what the core records after the windows are closed
    /// is what it recorded before they were opened.
    #[test]
    fn closing_a_window_leaves_the_core_as_it_was_before_it_was_opened() {
        type Arm = fn(&mut Nes);
        let windows: [(&str, Open, Arm, usize); 4] = [
            (
                "events",
                Open {
                    events: true,
                    ..Open::default()
                },
                |n| n.set_event_logging(true),
                1,
            ),
            (
                "trace",
                Open {
                    trace: true,
                    ..Open::default()
                },
                |n| n.set_trace_enabled(true),
                1,
            ),
            (
                "provenance",
                Open {
                    provenance: true,
                    ..Open::default()
                },
                |n| {
                    n.set_pixel_provenance(true);
                    n.set_write_attribution(true);
                },
                2,
            ),
            (
                "audio provenance",
                Open {
                    audio_provenance: true,
                    ..Open::default()
                },
                |n| n.set_audio_provenance(true),
                1,
            ),
        ];
        for (name, open, arm, on) in windows {
            let (mut nes, mut r) = (nes(), Recordings::default());
            let mut stack = CallstackTracker::default();
            assert_eq!(armed(&nes), [""; 0]);
            assert!(r.owed(open));
            r.settle(open, &mut nes, &mut stack);
            assert!(!r.owed(open));
            arm(&mut nes);
            nes.run_frame();
            // Settling again with the window open changes nothing.
            r.settle(open, &mut nes, &mut stack);
            assert_eq!(armed(&nes).len(), on, "{name}");
            assert!(r.owed(Open::default()));
            r.settle(Open::default(), &mut nes, &mut stack);
            assert_eq!(armed(&nes), [""; 0], "{name} is still recording");
        }
    }

    /// Closing one window does not stop what another one still shows.
    #[test]
    fn closing_one_window_leaves_the_others_recording() {
        let (mut nes, mut r) = (nes(), Recordings::default());
        let mut stack = CallstackTracker::default();
        r.settle(ALL, &mut nes, &mut stack);
        nes.set_event_logging(true);
        nes.set_trace_enabled(true);
        nes.set_pixel_provenance(true);
        nes.set_write_attribution(true);
        nes.set_audio_provenance(true);
        let mut open = ALL;
        for (close, gone) in [
            (
                (|o| o.provenance = false) as fn(&mut Open),
                &["pixel provenance", "write attribution"][..],
            ),
            (|o| o.trace = false, &["trace"]),
            (|o| o.audio_provenance = false, &["audio provenance"]),
            (|o| o.events = false, &["event log"]),
        ] {
            let mut left = armed(&nes);
            close(&mut open);
            r.settle(open, &mut nes, &mut stack);
            left.retain(|name| !gone.contains(name));
            assert_eq!(armed(&nes), left);
        }
        assert_eq!(armed(&nes), [""; 0]);
    }

    /// A script switches a log on and is unloaded before the debugger's next pass: a
    /// pass is owed, and it switches the log off.
    #[test]
    fn a_log_a_script_left_on_is_switched_off() {
        let (mut nes, mut switches) = (nes(), LogSwitches::default());
        assert!(!switches.owed(LogNeeds::default()));
        let script = LogNeeds {
            exec: true,
            ..LogNeeds::default()
        };
        switches.set(script, &mut nes);
        assert_eq!(armed(&nes), ["exec log"]);
        assert!(!switches.owed(script) && switches.owed(LogNeeds::default()));
        switches.set(LogNeeds::default(), &mut nes);
        assert_eq!(armed(&nes), [""; 0]);
    }

    /// Trace closed and opened again while a profile runs: the window shows a log that
    /// is being recorded, and it still is when the profile ends.
    #[cfg(feature = "guest-profiler")]
    #[test]
    fn a_trace_window_opened_during_a_profile_keeps_the_ring() {
        for together in [false, true] {
            let (mut nes, mut r) = (nes(), Recordings::default());
            let mut stack = CallstackTracker::default();
            let mut open = Open {
                cpu: true,
                trace: true,
                ..Open::default()
            };
            r.settle(open, &mut nes, &mut stack);
            nes.set_trace_enabled(true);
            stack.start_profile(&mut nes);
            open.trace = false;
            r.settle(open, &mut nes, &mut stack);
            open.trace = true;
            if !together {
                r.settle(open, &mut nes, &mut stack);
            }
            open.cpu = false;
            r.settle(open, &mut nes, &mut stack);
            assert!(!stack.profiling() && nes.trace_enabled(), "{together}");
            open.trace = false;
            r.settle(open, &mut nes, &mut stack);
            assert_eq!(armed(&nes), [""; 0]);
        }
    }

    /// The profiler borrows the trace ring. Whichever of the two windows closes
    /// first, the ring is off once both are, and on while one of them needs it.
    #[cfg(feature = "guest-profiler")]
    #[test]
    fn the_profiler_and_the_trace_window_share_the_ring() {
        for trace_first in [true, false] {
            let (mut nes, mut r) = (nes(), Recordings::default());
            let mut stack = CallstackTracker::default();
            let mut open = Open {
                cpu: true,
                trace: true,
                ..Open::default()
            };
            r.settle(open, &mut nes, &mut stack);
            nes.set_trace_enabled(true);
            stack.start_profile(&mut nes);
            if trace_first {
                open.trace = false;
                r.settle(open, &mut nes, &mut stack);
                assert!(stack.profiling() && nes.trace_enabled(), "a profile runs");
                open.cpu = false;
            } else {
                open.cpu = false;
                r.settle(open, &mut nes, &mut stack);
                assert!(!stack.profiling() && nes.trace_enabled(), "the log runs");
                open.trace = false;
            }
            r.settle(open, &mut nes, &mut stack);
            assert!(!stack.profiling());
            assert_eq!(armed(&nes), [""; 0], "trace first: {trace_first}");
        }
    }

    #[test]
    fn the_logs_are_switched_to_what_either_owner_wants_and_off_again() {
        let mut nes = nes();
        let script = LogNeeds {
            access: true,
            ..LogNeeds::default()
        };
        let debugger = LogNeeds {
            exec: true,
            interrupt: true,
            ..LogNeeds::default()
        };
        debugger.or(script).apply(&mut nes);
        assert_eq!(armed(&nes), ["exec log", "access log", "interrupt log"]);
        LogNeeds::default().or(script).apply(&mut nes);
        assert_eq!(armed(&nes), ["access log"]);
        LogNeeds::default().apply(&mut nes);
        assert_eq!(armed(&nes), [""; 0]);
    }
}
