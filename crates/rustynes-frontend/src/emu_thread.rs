//! v2.8.0 Phase 5 increment 3 — the dedicated emulation thread (native).
//!
//! When the default-ON `emu-thread` feature is built, single-player frame
//! production moves OFF the winit event-loop thread onto a dedicated thread
//! that owns the pacer + run-ahead + the `Send` [`AudioProducer`]
//! ([`crate::audio::AudioProducer`]). The winit thread is then free to
//! service window events, egui, and the wgpu submit/present without ever
//! stalling emulation cadence — the last of the v2.8.0 root causes (the
//! shared-thread head-of-line blocking).
//!
//! The thread reads its inputs from a lock-free [`SharedInput`] (published
//! by the winit thread on every input event + gamepad pump) and its
//! regime/lifecycle from [`EmuControl`] (written by the winit thread's
//! `resolve_pacing` / ROM-load / exit paths). After each produced frame it
//! pings the winit loop with [`crate::app::AppEvent::EmuFrame`] so the UI
//! thread does the housekeeping (perf/HUD pushes, FDS flush, perf logging)
//! and requests a redraw.
//!
//! Concurrency model:
//! - The [`crate::emu::EmuHandle`] mutex is the one synchronization point.
//!   The emu thread holds it only for the brief latch+produce region; the
//!   winit thread holds it briefly for input commands, the
//!   debugger-hidden present's framebuffer copy, and (on the RA build) the
//!   per-frame RA drive. Neither ever blocks the other on I/O or present.
//! - **Netplay always runs synchronously on the winit thread** (it owns the
//!   `UdpSocket`); while a session is active the emu thread is *paused*
//!   (`EmuControl`'s netplay-paused flag) so the two never both drive the core.
//! - **`RetroAchievements` stays on the winit thread** (`rc_client` is
//!   single-threaded C): the emu thread produces with `ra: None`, and the
//!   winit thread drives RA per published frame.
//!
//! When the feature is OFF, none of this is compiled and `App` drives
//! production synchronously exactly as in Phases 0-4 (the A/B fallback,
//! collapsed in a later release once the threaded path is proven).

// The emu-lock guard in the drive functions deliberately spans the
// latch+produce region (and the under-lock netplay-pause re-check); the
// nursery drop-tightening lint would split it without changing behavior.
#![allow(clippy::significant_drop_tightening)]

use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use web_time::Instant;
use winit::event_loop::EventLoopProxy;

use crate::app::AppEvent;
use crate::audio::AudioProducer;
use crate::config::ExpansionDevice;
use crate::emu::{BreakStop, EmuHandle, FrameInputs, FrameSinks, ProduceFx};

/// Native-only precise-pacing spin margin (see [`block_until_native`]).
/// Mirrors `App`'s wall-clock pacer constant: sleep until ~2 ms before the
/// target, then busy-spin to the exact instant to remove OS-timer jitter.
const SPIN_MARGIN: Duration = Duration::from_millis(2);

/// Maximum length of any single sleep inside [`block_until_native`], so one
/// OS oversleep can overshoot by at most this before the loop re-measures.
const SLEEP_CHUNK: Duration = Duration::from_millis(2);

/// Display-regime occlusion watchdog: if no present-driven tick arrives for
/// this long (minimized / fully occluded window), the thread produces due
/// frames wall-clock so emulation + audio keep running.
const DISPLAY_TICK_TIMEOUT: Duration = Duration::from_millis(25);

/// Park interval while the thread is idle (no ROM, or netplay-paused). Short
/// enough that a resume is near-immediate, long enough to not spin a core.
const IDLE_PARK: Duration = Duration::from_millis(8);

/// A [`Duration`] as `u64` nanoseconds, saturating (a frame duration is
/// always far below `u64::MAX` ns ≈ 584 years, so this never clamps).
fn dur_nanos(d: Duration) -> u64 {
    u64::try_from(d.as_nanos()).unwrap_or(u64::MAX)
}

/// The active pacing regime, encoded for `EmuControl`'s regime field.
pub mod regime {
    /// Wall-clock pacer + configured present mode (Mailbox default).
    pub const WALLCLOCK: u8 = 0;
    /// Fifo vsync is the clock: one emulated frame per display refresh.
    pub const DISPLAY: u8 = 1;
    /// VRR: Fifo + the wall-clock pacer at the exact console rate.
    pub const VRR: u8 = 2;
}

/// Lock-free input snapshot, winit thread (writer) to emu thread (reader).
///
/// Published once per input event / gamepad pump and read once per produced
/// frame. Every field is the flattened form of one [`FrameInputs`] field;
/// [`Self::publish`] / [`Self::load`] are the single round-trip (so the
/// `FrameInputs` shape stays the one source of truth for the mapping).
#[derive(Debug, Default)]
pub struct SharedInput {
    buttons: [AtomicU8; 4],
    four_score: AtomicBool,
    /// v2.2.0 "Capstone" — Famicom microphone held (`$4016` bit 2).
    microphone: AtomicBool,
    rewind_held: AtomicBool,
    hardcore_blocked: AtomicBool,
    run_ahead: AtomicU8,
    /// `ExpansionDevice` as `u8` (0 None / 1 Zapper / 2 Vaus / 3 Power Pad /
    /// 4 SNES mouse / 5 Family BASIC keyboard / 6 Family Trainer / 7 Subor
    /// keyboard / 8 Konami Hyper Shot / 9 Bandai Hyper Shot).
    expansion: AtomicU8,
    /// `(x as u16) << 16 | (y as u16)` NES-screen coords (`u16::MAX` = off).
    mouse: AtomicU32,
    mouse_pressed: AtomicBool,
    /// v1.1.0 beta.1 (T-110-B2) — turbo/autofire mask (`Buttons` bits) + period.
    turbo_mask: AtomicU8,
    turbo_period: AtomicU32,
    /// v1.1.0 beta.1 (T-110-B1) — Power Pad mat button mask.
    power_pad: AtomicU16,
    /// v1.2.0 Workstream D — SNES-mouse motion `(dx as u16) << 16 | (dy as u16)`.
    mouse_delta: AtomicU32,
    /// v1.2.0 Workstream D — SNES-mouse right button (left reuses `mouse_pressed`).
    mouse_right: AtomicBool,
    /// v1.5.0 "Lens" Workstream D4 — SNES-mouse reported sensitivity (0/1/2).
    mouse_sensitivity: AtomicU8,
    /// v1.2.0 Workstream D — Family BASIC keyboard matrix bitmap: rows 0..=7
    /// packed little-endian into a u64, row 8 in `family_keyboard_hi`.
    family_keyboard_lo: AtomicU64,
    family_keyboard_hi: AtomicU8,
    /// v1.3.0 Workstream F1 — Konami Hyper Shot button mask.
    konami_hyper_shot: AtomicU8,
    /// v1.3.0 Workstream F1 — Bandai Hyper Shot sensor mask.
    bandai_hyper_shot: AtomicU8,
    /// v3.7.4 (IN-4) — Network Controller extra keys.
    network_keys: AtomicU16,
}

impl SharedInput {
    /// Publish the winit thread's latest input snapshot (Relaxed: the emu
    /// thread tolerates reading a one-frame-stale field; there is no
    /// cross-field invariant to order).
    pub fn publish(&self, inputs: &FrameInputs) {
        for (slot, b) in self.buttons.iter().zip(inputs.buttons.iter()) {
            slot.store(b.bits(), Ordering::Relaxed);
        }
        self.four_score.store(inputs.four_score, Ordering::Relaxed);
        self.microphone.store(inputs.microphone, Ordering::Relaxed);
        self.rewind_held
            .store(inputs.rewind_held, Ordering::Relaxed);
        self.hardcore_blocked
            .store(inputs.hardcore_blocked, Ordering::Relaxed);
        #[allow(clippy::cast_possible_truncation)]
        self.run_ahead.store(
            inputs.run_ahead.min(u32::from(u8::MAX)) as u8,
            Ordering::Relaxed,
        );
        self.expansion.store(
            match inputs.expansion {
                ExpansionDevice::None => 0,
                ExpansionDevice::Zapper => 1,
                ExpansionDevice::Vaus => 2,
                ExpansionDevice::PowerPad => 3,
                ExpansionDevice::SnesMouse => 4,
                ExpansionDevice::FamilyKeyboard => 5,
                ExpansionDevice::FamilyTrainer => 6,
                ExpansionDevice::SuborKeyboard => 7,
                ExpansionDevice::KonamiHyperShot => 8,
                ExpansionDevice::BandaiHyperShot => 9,
                ExpansionDevice::HoriTrack => 10,
                ExpansionDevice::NetworkController => 11,
            },
            Ordering::Relaxed,
        );
        let (mx, my) = inputs.mouse_nes;
        self.mouse
            .store((u32::from(mx) << 16) | u32::from(my), Ordering::Relaxed);
        self.mouse_pressed
            .store(inputs.mouse_pressed, Ordering::Relaxed);
        self.turbo_mask
            .store(inputs.turbo_mask.bits(), Ordering::Relaxed);
        self.turbo_period
            .store(inputs.turbo_period, Ordering::Relaxed);
        self.power_pad.store(inputs.power_pad, Ordering::Relaxed);
        // v1.2.0 Workstream D — SNES mouse + Family BASIC keyboard.
        let (dx, dy) = inputs.mouse_delta;
        // Reinterpret the signed deltas as their two's-complement u16 bits
        // (round-tripped back to i16 on load); not a value-narrowing cast.
        #[allow(clippy::cast_sign_loss)]
        let packed = (u32::from(dx as u16) << 16) | u32::from(dy as u16);
        self.mouse_delta.store(packed, Ordering::Relaxed);
        self.mouse_right
            .store(inputs.mouse_right, Ordering::Relaxed);
        self.mouse_sensitivity
            .store(inputs.mouse_sensitivity, Ordering::Relaxed);
        let kb = inputs.family_keyboard;
        let lo = u64::from_le_bytes([kb[0], kb[1], kb[2], kb[3], kb[4], kb[5], kb[6], kb[7]]);
        self.family_keyboard_lo.store(lo, Ordering::Relaxed);
        self.family_keyboard_hi.store(kb[8], Ordering::Relaxed);
        self.konami_hyper_shot
            .store(inputs.konami_hyper_shot, Ordering::Relaxed);
        self.bandai_hyper_shot
            .store(inputs.bandai_hyper_shot, Ordering::Relaxed);
        self.network_keys
            .store(inputs.network_keys, Ordering::Relaxed);
    }

    /// Reconstruct the [`FrameInputs`] the emu thread feeds to the produce
    /// path for the next frame.
    #[must_use]
    pub fn load(&self) -> FrameInputs {
        use rustynes_core::Buttons;
        let buttons = std::array::from_fn(|i| {
            Buttons::from_bits_truncate(self.buttons[i].load(Ordering::Relaxed))
        });
        let mouse = self.mouse.load(Ordering::Relaxed);
        FrameInputs {
            buttons,
            four_score: self.four_score.load(Ordering::Relaxed),
            microphone: self.microphone.load(Ordering::Relaxed),
            rewind_held: self.rewind_held.load(Ordering::Relaxed),
            hardcore_blocked: self.hardcore_blocked.load(Ordering::Relaxed),
            run_ahead: u32::from(self.run_ahead.load(Ordering::Relaxed)),
            expansion: match self.expansion.load(Ordering::Relaxed) {
                1 => ExpansionDevice::Zapper,
                2 => ExpansionDevice::Vaus,
                3 => ExpansionDevice::PowerPad,
                4 => ExpansionDevice::SnesMouse,
                5 => ExpansionDevice::FamilyKeyboard,
                6 => ExpansionDevice::FamilyTrainer,
                7 => ExpansionDevice::SuborKeyboard,
                8 => ExpansionDevice::KonamiHyperShot,
                9 => ExpansionDevice::BandaiHyperShot,
                10 => ExpansionDevice::HoriTrack,
                11 => ExpansionDevice::NetworkController,
                _ => ExpansionDevice::None,
            },
            #[allow(clippy::cast_possible_truncation)]
            mouse_nes: ((mouse >> 16) as u16, mouse as u16),
            mouse_pressed: self.mouse_pressed.load(Ordering::Relaxed),
            turbo_mask: Buttons::from_bits_truncate(self.turbo_mask.load(Ordering::Relaxed)),
            turbo_period: self.turbo_period.load(Ordering::Relaxed),
            power_pad: self.power_pad.load(Ordering::Relaxed),
            mouse_delta: {
                let m = self.mouse_delta.load(Ordering::Relaxed);
                #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
                (((m >> 16) as u16) as i16, (m as u16) as i16)
            },
            mouse_right: self.mouse_right.load(Ordering::Relaxed),
            mouse_sensitivity: self.mouse_sensitivity.load(Ordering::Relaxed),
            family_keyboard: {
                let lo = self
                    .family_keyboard_lo
                    .load(Ordering::Relaxed)
                    .to_le_bytes();
                let hi = self.family_keyboard_hi.load(Ordering::Relaxed);
                [lo[0], lo[1], lo[2], lo[3], lo[4], lo[5], lo[6], lo[7], hi]
            },
            konami_hyper_shot: self.konami_hyper_shot.load(Ordering::Relaxed),
            bandai_hyper_shot: self.bandai_hyper_shot.load(Ordering::Relaxed),
            network_keys: self.network_keys.load(Ordering::Relaxed),
        }
    }
}

/// Lifecycle + regime control shared between the winit thread (writer) and
/// the emulation thread (reader).
#[derive(Debug)]
pub struct EmuControl {
    /// Set on exit; the thread observes it and returns.
    stop: AtomicBool,
    /// Set while a netplay session is active: the emu thread parks so the
    /// winit thread can drive the rollback session unopposed.
    netplay_paused: AtomicBool,
    /// v1.0.0 — set while the user paused emulation from the UX shell (the
    /// Emulation -> Pause menu). Distinct from [`netplay_paused`] so the two
    /// pause sources don't collide: a user pause must not clear a netplay pause
    /// (or vice-versa). The thread idles while either is set.
    user_paused: AtomicBool,
    /// v3.8.3 — set while the window's thread closes the game or opens another one: its
    /// disk is written, and the next console may be built from that very file.
    changing_game: AtomicBool,
    /// `true` once a ROM is loaded (the thread idles until then).
    has_rom: AtomicBool,
    /// The active pacing regime (see [`regime`]).
    regime: AtomicU8,
    /// Per-region frame duration in nanoseconds.
    frame_nanos: AtomicU64,
    /// Set while the fast-forward key is held: the thread produces frames
    /// back-to-back (unthrottled) and mutes audio so the lock-free ring does
    /// not overrun.
    fast_forward: AtomicBool,
    /// Pending frame-advance steps (incremented when the user presses the
    /// frame-advance key while paused). The thread consumes one per loop and
    /// produces exactly one unthrottled frame for each.
    frame_advance: AtomicU32,
    /// v2.7.3 (frontend audit DESK-03) — an `EmuFrame` wakeup is queued and
    /// the winit thread has not handled it yet. Consulted only while
    /// fast-forwarding, when the thread produces hundreds of frames a second
    /// and used to post one wakeup per frame, flooding the event loop and
    /// contending for the emulator lock. See [`Self::should_signal_frame`].
    frame_event_pending: AtomicBool,
    /// Review on #551 — a `RetroAchievements` session is live, so every frame
    /// gets its own wakeup even while fast-forwarding. RA's hit counts and
    /// delta conditions advance once per `do_frame`, and the winit thread runs
    /// one per wakeup; coalescing would change how they count. Set by the
    /// winit thread from [`Self::set_ra_every_frame`].
    ra_every_frame: AtomicBool,
    /// v3.8.2 (S4.1) — a breakpoint stopped the game and the winit thread has not
    /// acted on it yet. Written by the emulation thread under the emulator lock
    /// ([`Self::note_break`]); while it is set that thread runs nothing, so the
    /// stop cannot be overrun while its wakeup waits in the event queue. The
    /// winit thread pauses first and releases it second
    /// ([`Self::release_break_stop`]).
    ///
    /// With the console it happened in ([`crate::emu::EmuCore::installs`]): a game
    /// closed or replaced before the winit thread gets here takes its stop with it.
    break_stop: Mutex<Option<(BreakStop, u32)>>,
    /// v2.3.3 — display-regime tick accounting. Diagnostic only; nothing reads
    /// these to make a decision.
    ///
    /// Under display-sync the producer waits on `tick_rx.recv_timeout`, and the
    /// arm it takes is invisible in every other metric: an `Ok` (a present
    /// drove the frame) and a `Timeout` (no present arrived for
    /// [`DISPLAY_TICK_TIMEOUT`], so the watchdog produced anyway) both end in a
    /// frame and both look identical in `produced`. That matters because
    /// `DISPLAY_TICK_TIMEOUT` is **25 ms** and the shudder under investigation
    /// shows a `produced` p95 of 25-36 ms — so "the watchdog is driving some
    /// frames" is a candidate explanation that could not previously be
    /// confirmed OR ruled out. These counters exist to settle that, and to be
    /// deleted or kept on the evidence.
    tick_ok: AtomicU64,
    /// Watchdog fires: `recv_timeout` returned `Timeout`. See [`Self::tick_ok`].
    tick_timeout: AtomicU64,
    /// v2.3.3 F15 — staging for the two halves of the display trigger,
    /// nanoseconds, written by [`Self::note_tick_timing`] on the emulation
    /// thread and drained into the perf rings by the produce path once it holds
    /// the emulator lock (a ring is not `Sync`, and the timestamps are known
    /// before the lock is taken).
    ///
    /// Two SEPARATE series, each ranked on its own samples — never one derived
    /// from the other by subtraction, which is the F8 mistake:
    ///
    /// * `tick_lat_ns` — send to receipt, i.e. the winit->emu hop: scheduler
    ///   wake-up latency, the last completely unmeasured step in the chain.
    /// * `tick_iv_ns` — the interval between the send stamps of successive
    ///   DELIVERED ticks, i.e. how regularly the winit thread asked for a frame,
    ///   independent of how long the ask took to arrive. It is differenced on
    ///   the receiver, so a tick dropped on the full depth-1 channel
    ///   ([`Self::tick_dropped`]) is never seen and the next interval spans two
    ///   sends. It equals the send cadence only while `tick_dropped` is 0;
    ///   drops were measured at 0 (`run_ahead` 2) and 0-1 (`run_ahead` 0) per
    ///   45 s capture (`docs/performance.md`, "Suspect A"). Until v3.0.1 this
    ///   said "between successive SENDS", which holds only while nothing drops.
    ///
    /// Aimed by measurement, not by guess: produce-interval standard deviation
    /// tracks missed presents at r = 0.937 across eighteen captures, and these
    /// two plus the existing `produce_cost` are the three terms that make up
    /// that interval.
    tick_lat_ns: AtomicU64,
    /// Interval between the send stamps of successive delivered ticks. See
    /// [`Self::tick_lat_ns`].
    tick_iv_ns: AtomicU64,
    /// Previous send stamp, for differencing into [`Self::tick_iv_ns`]. Zero
    /// means "no previous tick", which suppresses the first interval rather
    /// than reporting the whole time since the epoch as one.
    tick_prev_send_ns: AtomicU64,
    /// Ticks discarded by [`EmuThread::notify_present`] because the depth-1
    /// channel was already full.
    ///
    /// Dropping a duplicate is by design — a pending tick is the same signal —
    /// but the rate was never observable, and a *systematically* dropped tick
    /// is indistinguishable from a delivered one at the point it is dropped.
    tick_dropped: AtomicU64,
}

impl EmuControl {
    /// Build the control block in the initial idle state.
    #[must_use]
    pub fn new() -> Self {
        Self {
            stop: AtomicBool::new(false),
            netplay_paused: AtomicBool::new(false),
            user_paused: AtomicBool::new(false),
            changing_game: AtomicBool::new(false),
            has_rom: AtomicBool::new(false),
            regime: AtomicU8::new(regime::WALLCLOCK),
            frame_nanos: AtomicU64::new(dur_nanos(rustynes_core::FRAME_DURATION_NTSC)),
            fast_forward: AtomicBool::new(false),
            frame_advance: AtomicU32::new(0),
            frame_event_pending: AtomicBool::new(false),
            ra_every_frame: AtomicBool::new(false),
            break_stop: Mutex::new(None),
            tick_ok: AtomicU64::new(0),
            tick_timeout: AtomicU64::new(0),
            tick_dropped: AtomicU64::new(0),
            tick_lat_ns: AtomicU64::new(0),
            tick_iv_ns: AtomicU64::new(0),
            tick_prev_send_ns: AtomicU64::new(0),
        }
    }

    /// Record which arm the display-regime `recv_timeout` took.
    ///
    /// `Relaxed` throughout: these are counters read for diagnosis, never to
    /// order anything or gate a decision, so no synchronisation is implied and
    /// none is needed. Using `Release`/`Acquire` here would imply a
    /// happens-before edge that no reader relies on.
    fn note_tick(&self, delivered: bool) {
        let c = if delivered {
            &self.tick_ok
        } else {
            &self.tick_timeout
        };
        c.fetch_add(1, Ordering::Relaxed);
    }

    /// v2.3.3 F15 — stage the trigger timings for the produce path to drain.
    ///
    /// `sent_ns` is the payload the winit thread stamped at `try_send`;
    /// `recv_ns` is this thread's reading on receipt. Both are `CLOCK_MONOTONIC`
    /// through [`crate::clock`], so the difference is meaningful across the
    /// thread boundary in a way no `Instant` pair would be.
    ///
    /// `saturating_sub` rather than an assert: the two readings come from one
    /// clock, so `recv >= sent` holds in practice, but a zero is a far better
    /// failure mode for a diagnostic than a panic in the produce path.
    fn note_tick_timing(&self, sent_ns: Option<u64>, recv_ns: Option<u64>) {
        let (Some(sent), Some(recv)) = (sent_ns, recv_ns) else {
            return;
        };
        // A zero payload is the sender saying its clock was unavailable, NOT a
        // send at the epoch. Without this the latency would read as the machine's
        // entire uptime and would dominate every percentile in the series.
        if sent == 0 {
            return;
        }
        self.tick_lat_ns
            .store(recv.saturating_sub(sent), Ordering::Relaxed);
        let prev = self.tick_prev_send_ns.swap(sent, Ordering::Relaxed);
        // Zero prev = first tick of the session: there is no interval yet, and
        // reporting `sent - 0` would enter the boot time as one sample.
        self.tick_iv_ns.store(
            if prev == 0 {
                0
            } else {
                sent.saturating_sub(prev)
            },
            Ordering::Relaxed,
        );
    }

    /// Take the staged trigger timings, clearing them so a frame produced
    /// without a tick (the watchdog arm, or the wall-clock regime) does not
    /// re-record the previous frame's numbers as its own.
    fn take_tick_timing(&self) -> (u64, u64) {
        (
            self.tick_lat_ns.swap(0, Ordering::Relaxed),
            self.tick_iv_ns.swap(0, Ordering::Relaxed),
        )
    }

    /// Record a tick discarded because the depth-1 channel was full.
    fn note_tick_dropped(&self) {
        self.tick_dropped.fetch_add(1, Ordering::Relaxed);
    }

    /// `(present-driven, watchdog, dropped)` display-tick totals since launch.
    #[must_use]
    pub fn tick_counts(&self) -> (u64, u64, u64) {
        (
            self.tick_ok.load(Ordering::Relaxed),
            self.tick_timeout.load(Ordering::Relaxed),
            self.tick_dropped.load(Ordering::Relaxed),
        )
    }

    /// Mark a ROM loaded (or cleared) so the thread starts (or idles).
    pub fn set_has_rom(&self, on: bool) {
        self.has_rom.store(on, Ordering::Release);
    }

    /// Whether a ROM is currently loaded, read lock-free.
    ///
    /// v2.3.0 "Datum II" (perf): the winit thread's `pace_frames` needs this on
    /// EVERY `about_to_wait` iteration. Reading it from the emulator mutex meant the
    /// UI thread could block for up to a full produce (~4 ms) whenever the emulation
    /// thread happened to hold the lock — per iteration, in a spin loop. This atomic
    /// is written by `App` at the same points it starts/stops the thread, so it is
    /// the authoritative answer and costs one `Acquire` load, which pairs with the
    /// `Release` store in `set_has_rom`.
    #[must_use]
    pub fn has_rom(&self) -> bool {
        self.has_rom.load(Ordering::Acquire)
    }

    /// Set the active regime + per-region frame duration (from
    /// `App::resolve_pacing`).
    pub fn set_regime(&self, regime: u8, frame: Duration) {
        self.frame_nanos.store(dur_nanos(frame), Ordering::Release);
        self.regime.store(regime, Ordering::Release);
    }

    /// Pause (netplay starting) or resume (netplay left) the emu thread.
    pub fn set_netplay_paused(&self, on: bool) {
        self.netplay_paused.store(on, Ordering::Release);
    }

    /// Whether the emu thread is currently paused for netplay.
    #[must_use]
    pub fn is_netplay_paused(&self) -> bool {
        self.netplay_paused.load(Ordering::Acquire)
    }

    /// v1.0.0 — pause (or resume) emulation from the UX shell. Independent of
    /// [`Self::set_netplay_paused`]; the thread idles while either is set.
    pub fn set_user_paused(&self, on: bool) {
        self.user_paused.store(on, Ordering::Release);
    }

    /// v3.8.3 — hold the thread while the game is closed or replaced, or let it go on.
    /// Independent of the pauses. Lock the emulator once after setting it, to wait for a
    /// frame that has begun.
    pub fn set_changing_game(&self, on: bool) {
        self.changing_game.store(on, Ordering::Release);
    }

    /// Set (or clear) fast-forward. While set the emu thread produces frames
    /// unthrottled (no pacer block / no tick wait) and mutes audio.
    pub fn set_fast_forward(&self, on: bool) {
        self.fast_forward.store(on, Ordering::Release);
    }

    /// Whether fast-forward is currently engaged.
    #[must_use]
    pub fn is_fast_forward(&self) -> bool {
        self.fast_forward.load(Ordering::Acquire)
    }

    /// Request one frame-advance step (consumed by the idle gate to produce
    /// exactly one frame while paused). Increments a pending counter so two
    /// quick presses step two frames.
    pub fn request_frame_advance(&self) {
        self.frame_advance.fetch_add(1, Ordering::AcqRel);
    }

    /// v2.7.3 (DESK-03) — whether the thread should post an `EmuFrame` wakeup
    /// for the frame it just produced.
    ///
    /// At normal speed, always: the winit thread drives `RetroAchievements`
    /// once per wakeup, and RA wants one `do_frame` per emulated frame.
    /// While fast-forwarding, only if no wakeup is already pending, so at
    /// most one sits in the queue, unless a `RetroAchievements` session is
    /// live ([`Self::set_ra_every_frame`]), which keeps one wakeup per frame as
    /// before v2.7.3 (review on #551). Even then the handler reads the core as
    /// it is when the handler runs, not as each frame left it, so RA was never
    /// frame-exact during fast-forward; what is kept is the `do_frame` count.
    ///
    /// v3.8.2 (S4.1) — a frame the debugger stopped always gets its own.
    pub fn should_signal_frame(&self, fast_forward: bool) -> bool {
        let first = !self.frame_event_pending.swap(true, Ordering::AcqRel);
        first
            || !fast_forward
            || self.ra_every_frame.load(Ordering::Acquire)
            || self.break_stop().is_some()
    }

    /// v3.8.2 (S4.1) — hold the thread at the stop `fx` reports, if it reports
    /// one, in the console numbered `installs`. Call it under the emulator lock
    /// the frame ran with.
    fn note_break(&self, fx: &ProduceFx, installs: u32) {
        if let Some(stop) = fx.break_stop() {
            *self.break_slot() = Some((stop, installs));
        }
    }

    /// The debugger stop the winit thread has still to act on, and the console
    /// it happened in.
    #[must_use]
    pub fn break_stop(&self) -> Option<(BreakStop, u32)> {
        *self.break_slot()
    }

    /// The winit thread has acted on the stop: it paused, or could not (a
    /// netplay session, hardcore's pause limit), and then the game goes on, as
    /// it does without this thread.
    pub fn release_break_stop(&self) {
        *self.break_slot() = None;
    }

    /// A stop at `pc`, for the window thread's own test.
    #[cfg(test)]
    pub(crate) fn stop_for_test(&self, pc: u16, installs: u32) {
        let fx = ProduceFx {
            breakpoint_hit: Some(pc),
            ..ProduceFx::default()
        };
        self.note_break(&fx, installs);
    }

    fn break_slot(&self) -> std::sync::MutexGuard<'_, Option<(BreakStop, u32)>> {
        // One `Copy` value is stored whole, so a poisoned lock hides nothing.
        self.break_stop
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether the thread may not run a frame of its own accord: netplay has the
    /// core, the player paused, or the debugger stopped the game. The drives ask
    /// it again under the emulator lock.
    fn held(&self) -> bool {
        self.netplay_paused.load(Ordering::Acquire)
            || self.user_paused.load(Ordering::Acquire)
            || self.changing_game.load(Ordering::Acquire)
            || self.break_stop().is_some()
    }

    /// Review on #551 — whether a `RetroAchievements` session is live; see
    /// [`Self::should_signal_frame`].
    pub fn set_ra_every_frame(&self, on: bool) {
        self.ra_every_frame.store(on, Ordering::Release);
    }

    /// v2.7.3 (DESK-03) — the winit thread has taken the pending wakeup.
    pub fn frame_event_handled(&self) {
        self.frame_event_pending.store(false, Ordering::Release);
    }

    /// Consume one pending frame-advance step. Returns `true` (and decrements)
    /// if one was pending, else `false`. A compare-and-swap loop keeps the
    /// decrement race-free against concurrent `request_frame_advance`.
    pub fn take_frame_advance(&self) -> bool {
        let mut current = self.frame_advance.load(Ordering::Acquire);
        loop {
            if current == 0 {
                return false;
            }
            match self.frame_advance.compare_exchange_weak(
                current,
                current - 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(actual) => current = actual,
            }
        }
    }
}

impl Default for EmuControl {
    fn default() -> Self {
        Self::new()
    }
}

/// Owner handle for the spawned emulation thread, held by `App`.
pub struct EmuThread {
    handle: Option<JoinHandle<()>>,
    control: Arc<EmuControl>,
    shared_input: Arc<SharedInput>,
    /// Display-regime present tick (bounded depth 1; `try_send` from
    /// `App::display_sync_after_present`).
    ///
    /// v2.3.3 F15 — the payload is `CLOCK_MONOTONIC` nanoseconds at the moment
    /// of the send, not `()`. It is what makes the winit->emu hop measurable at
    /// all: the receiver differences it against its own clock reading, and the
    /// SUCCESSIVE payloads give the trigger interval as a series in its own
    /// right. Without a payload both quantities are invisible, and the produce
    /// interval — whose standard deviation tracks missed presents at r = 0.937
    /// — cannot be attributed to the trigger, the hop, or the work.
    tick_tx: SyncSender<u64>,
}

impl EmuThread {
    /// The handle without the thread, for a test that takes its turns itself.
    #[cfg(test)]
    pub fn without_thread() -> Self {
        Self {
            handle: None,
            control: Arc::default(),
            shared_input: Arc::default(),
            tick_tx: sync_channel(1).0,
        }
    }

    /// One turn of the thread on `emu`, with what has been published to it.
    #[cfg(test)]
    pub fn turn(&self, emu: &EmuHandle) -> Drove {
        let present = crate::present_buffer::PresentBuffer::new();
        drive_one(emu, None, &self.shared_input, &self.control, &present)
    }

    /// Spawn the emulation thread. `audio` is the `Send` producer half made
    /// from the cpal output (the stream + the consumer callback stay on the
    /// winit thread); `None` when audio init failed. `present` is the H1
    /// lock-free framebuffer handoff the loop publishes each produced frame
    /// into so the winit present path never blocks on the emu mutex.
    #[must_use]
    pub fn spawn(
        emu: EmuHandle,
        audio: Option<AudioProducer>,
        proxy: EventLoopProxy<AppEvent>,
        control: Arc<EmuControl>,
        shared_input: Arc<SharedInput>,
        present: Arc<crate::present_buffer::PresentBuffer>,
    ) -> Self {
        let (tick_tx, tick_rx) = sync_channel::<u64>(1);
        let control_t = Arc::clone(&control);
        let shared_t = Arc::clone(&shared_input);
        let handle = std::thread::Builder::new()
            .name("rustynes-emu".into())
            .spawn(move || {
                run_loop(
                    &emu, audio, &proxy, &control_t, &shared_t, &tick_rx, &present,
                );
            })
            .map_err(|e| eprintln!("rustynes: emu thread spawn failed: {e}"))
            .ok();
        Self {
            handle,
            control,
            shared_input,
            tick_tx,
        }
    }

    /// The shared input the winit thread publishes into each event/pump.
    #[must_use]
    pub const fn shared_input(&self) -> &Arc<SharedInput> {
        &self.shared_input
    }

    /// The control block (regime / ROM / netplay-pause writes). Returns the
    /// `Arc` ref (not a deref-coerced `&EmuControl`) so it stays `const`;
    /// callers auto-deref for method calls.
    #[must_use]
    pub const fn control(&self) -> &Arc<EmuControl> {
        &self.control
    }

    /// Nudge the display-regime loop with a present tick. Bounded depth 1,
    /// non-blocking: a full channel means a tick is already pending, which
    /// is the same signal — drop the duplicate.
    pub fn notify_present(&self) {
        // v2.3.3 — count the drop rather than discard it silently. Dropping a
        // duplicate is still correct (a pending tick carries the same signal),
        // but a HIGH drop rate means presents are arriving faster than the
        // producer consumes them, which is a different situation from the
        // occasional coalesced tick this depth was chosen for — and the two
        // were previously indistinguishable from outside.
        // Match `Full` specifically rather than testing `is_err()`:
        // `TrySendError::Disconnected` is also an error, and would have counted
        // thread teardown as a dropped tick. Harmless for the totals, but this
        // counter exists to answer "are presents outrunning the producer", and
        // an exiting thread is not evidence either way.
        if matches!(
            // Zero when the clock is unavailable; the receiver's
            // `note_tick_timing` treats it as no measurement rather than as an
            // enormous latency, because its own reading is `None` too.
            self.tick_tx
                .try_send(crate::clock::monotonic_now_ns().unwrap_or(0)),
            Err(TrySendError::Full(_))
        ) {
            self.control.note_tick_dropped();
        }
    }

    /// v1.0.0 (BUG-1) — wake the emulation thread out of its idle park. Called
    /// on resume so the just-cleared `user_paused` flag is observed
    /// immediately rather than after the (up to `IDLE_PARK`) park timeout.
    /// `park_timeout` consumes the unpark token, so a stray unpark is harmless.
    pub fn unpark(&self) {
        if let Some(h) = self.handle.as_ref() {
            h.thread().unpark();
        }
    }

    /// Signal stop and join the thread (called on exit).
    pub fn shutdown(&mut self) {
        self.control.stop.store(true, Ordering::Release);
        // A pending tick or the park timeout wakes the loop within ~25 ms.
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

impl Drop for EmuThread {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// What one turn of the emulation thread did. It goes to the winit thread with the
/// wakeup it caused: by the time that is handled the core may be frames further on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drove {
    /// The core was not touched.
    Nothing,
    /// A picture was made, but no frame of the game was finished: a race waits for
    /// its ghost's head start, or a breakpoint stopped inside the frame.
    Held,
    /// The game ran.
    Frame,
}

impl Drove {
    /// What `core` did just now; call it under the lock the turn was made with.
    const fn by(core: &crate::emu::EmuCore) -> Self {
        if core.race_held_frame || core.stopped_in_a_frame() {
            Self::Held
        } else {
            Self::Frame
        }
    }
}

/// The emulation thread's main loop.
fn run_loop(
    emu: &EmuHandle,
    mut audio: Option<AudioProducer>,
    proxy: &EventLoopProxy<AppEvent>,
    control: &EmuControl,
    shared_input: &SharedInput,
    tick_rx: &Receiver<u64>,
    present: &crate::present_buffer::PresentBuffer,
) {
    elevate_thread_priority();
    loop {
        if control.stop.load(Ordering::Acquire) {
            return;
        }
        emu.let_waiters_in();
        // Idle: no ROM yet, netplay owns the core on the winit thread, or the
        // user paused emulation from the UX shell.
        //
        // `netplay_paused` MUST idle this thread: during netplay the winit
        // thread advances the core through the rollback session, and two
        // threads stepping one core in turn would desync it. A v3.2.0 import
        // dropped this term (to stop the UI thread waiting on the lock); that
        // goal is kept by the netplay tick's `try_lock` instead.
        let idle = !control.has_rom.load(Ordering::Acquire) || control.held();
        if idle {
            // Frame-advance: while user-paused (but with a ROM and not in
            // netplay), a pending step produces EXACTLY ONE unthrottled frame
            // then re-parks. The netplay/no-ROM idle never single-steps.
            if control.has_rom.load(Ordering::Acquire)
                && !control.netplay_paused.load(Ordering::Acquire)
                && control.break_stop().is_none()
                && control.take_frame_advance()
            {
                // `drive_one` would bail under the user-pause re-check (the
                // step happens precisely WHILE user-paused), so use the
                // frame-advance drive, which honors the netplay bail but
                // deliberately steps through the user pause.
                let drove =
                    drive_frame_advance(emu, audio.as_mut(), shared_input, control, present);
                if drove != Drove::Nothing && proxy.send_event(AppEvent::EmuFrame(drove)).is_err() {
                    return;
                }
                continue;
            }
            std::thread::park_timeout(IDLE_PARK);
            continue;
        }

        // Fast-forward: run unthrottled and mute audio (a `None` sink) so the
        // producer doesn't outpace the cpal consumer and overrun the ring.
        let fast_forward = control.fast_forward.load(Ordering::Acquire);
        let regime = control.regime.load(Ordering::Acquire);
        let drove = if fast_forward {
            // Produce back-to-back regardless of regime: no pacer block, and
            // in the DISPLAY regime drain any pending present tick without
            // waiting on it. `drive_fast_forward` rebases `next_frame_time` to
            // `now` after the frame, so when FF is released the wall-clock /
            // display path resumes at the current instant with no catch-up
            // burst. Audio is muted (a `None` sink) so the ring never overruns.
            if regime == regime::DISPLAY {
                // Consume one pending tick if present, but never block on it.
                let _ = tick_rx.try_recv();
            }
            drive_fast_forward(emu, shared_input, control, present)
        } else if regime == regime::DISPLAY {
            // Fifo vsync is the clock: one frame per present tick, with a
            // watchdog that keeps producing if presents stop arriving.
            match tick_rx.recv_timeout(DISPLAY_TICK_TIMEOUT) {
                Ok(sent_ns) => {
                    control.note_tick(true);
                    // F15 — the two halves of the trigger, each recorded as its
                    // own per-sample series so neither is ever derived by
                    // subtracting the other (the F8 lesson).
                    control.note_tick_timing(Some(sent_ns), crate::clock::monotonic_now_ns());
                    drive_one(emu, audio.as_mut(), shared_input, control, present)
                }
                Err(RecvTimeoutError::Timeout) => {
                    // The watchdog, not the display, is driving this frame.
                    // Counted because `DISPLAY_TICK_TIMEOUT` is 25 ms and it is
                    // therefore a candidate source of the 25-36 ms `produced`
                    // p95 under investigation — see `EmuControl::tick_ok`.
                    control.note_tick(false);
                    drive_wallclock(emu, audio.as_mut(), shared_input, control, present)
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            // Wall-clock / VRR: block precisely to the next frame, then
            // produce the due slot(s).
            let next = emu.lock().next_frame_time.unwrap_or_else(Instant::now);
            if Instant::now() < next {
                block_until_native(next);
            }
            drive_wallclock(emu, audio.as_mut(), shared_input, control, present)
        };

        if drove != Drove::Nothing && control.should_signal_frame(fast_forward) {
            // Wake the winit thread for housekeeping + redraw. A dead proxy
            // (event loop gone) means we're shutting down. While
            // fast-forwarding, a wakeup is posted only when none is pending
            // (DESK-03).
            if proxy.send_event(AppEvent::EmuFrame(drove)).is_err() {
                return;
            }
        }
    }
}

/// Build the produce sinks from the thread-owned audio producer (RA stays
/// on the winit thread, so `ra: None`).
#[cfg(feature = "retroachievements")]
fn sinks_for(audio: Option<&mut AudioProducer>) -> FrameSinks<'_> {
    FrameSinks {
        audio: audio.map(|a| a as &mut dyn crate::audio::AudioSink),
        ra: None,
    }
}

/// Build the produce sinks (no RA feature: just the audio producer).
#[cfg(not(feature = "retroachievements"))]
fn sinks_for(audio: Option<&mut AudioProducer>) -> FrameSinks<'_> {
    FrameSinks {
        audio: audio.map(|a| a as &mut dyn crate::audio::AudioSink),
    }
}

/// Display regime: latch + produce exactly one frame, mirroring
/// `App::display_sync_produce` (perf cost/sample + watchdog-base refresh).
/// Returns [`Drove::Nothing`] if it bailed because netplay claimed the core
/// between the loop-top check and acquiring the lock (the TOCTOU close); for
/// anything else the caller pings the winit thread.
fn drive_one(
    emu: &EmuHandle,
    audio: Option<&mut AudioProducer>,
    shared_input: &SharedInput,
    control: &EmuControl,
    present: &crate::present_buffer::PresentBuffer,
) -> Drove {
    let mut sinks = sinks_for(audio);
    let t_wait = Instant::now();
    let mut guard = emu.lock();
    // v2.3.3 — the work clock starts HERE, after the mutex is in hand. Timing
    // from before the acquire billed the winit thread's lock hold to the
    // emulator, which is what made a contention stall read as an expensive
    // frame. The blocking is still measured, just under its own name.
    let t_wait = t_wait.elapsed();
    // F15 — drain the staged trigger timings now that the lock is held. Taken
    // (not peeked) so a frame produced without a tick — the watchdog arm, or a
    // regime change — records nothing rather than re-recording the previous
    // frame's numbers as its own.
    let (tick_lat_ns, tick_iv_ns) = control.take_tick_timing();
    let t0 = Instant::now();
    // Re-check UNDER the lock: the winit thread sets `netplay_paused` then
    // fences on this same lock, so once it holds the lock we observe the
    // flag and never advance the core out from under the rollback session.
    // v1.0.0 (BUG-9) — also honor a just-issued user pause under the lock so
    // the thread cannot produce one extra frame after `set_user_paused(true)`.
    if control.held() {
        return Drove::Nothing;
    }
    let core = &mut *guard;
    // Read under the lock: the UI thread may have reset the game while this
    // waited, and what was held before is not for the game after.
    let inputs = shared_input.load();
    core.latch(&inputs);
    // RA is `None` in `sinks`, so a debugger stop is all `fx` can report.
    // Until v3.8.2 it was discarded and breakpoints never paused the game here.
    let fx = core.produce_one_frame(&inputs, &mut sinks);
    control.note_break(&fx, core.installs());
    core.perf.record_produce_cost(t0.elapsed());
    core.perf.record_produce_wait(t_wait);
    core.perf.record_tick_timing(tick_lat_ns, tick_iv_ns);
    core.perf.record_produced(Instant::now());
    // v1.0.0 — display regime advances by the speed-scaled period.
    core.next_frame_time = Some(Instant::now() + core.effective_frame_duration());
    // v1.5.0 H1 — publish the produced frame into the lock-free handoff while
    // we already hold the lock (no extra acquisition), so the winit present
    // path never blocks on the emu mutex to copy it.
    present.publish(&core.present_fb);
    Drove::by(core)
}

/// Frame-advance: latch + produce exactly one frame UNTHROTTLED while
/// user-paused. Unlike [`drive_one`] it does NOT bail on the user-pause flag
/// (the step happens precisely while paused) — but it DOES honor the netplay
/// pause under the lock (the TOCTOU close), since a netplay session must never
/// be single-stepped from here (the idle gate already excludes netplay, so
/// this is belt-and-braces). Audio passes through (a single stepped frame
/// cannot overrun the ring). Rebases `next_frame_time` to `now`.
fn drive_frame_advance(
    emu: &EmuHandle,
    audio: Option<&mut AudioProducer>,
    shared_input: &SharedInput,
    control: &EmuControl,
    present: &crate::present_buffer::PresentBuffer,
) -> Drove {
    let mut sinks = sinks_for(audio);
    let t_wait = Instant::now();
    let mut guard = emu.lock();
    // v2.3.3 — the work clock starts HERE, after the mutex is in hand. Timing
    // from before the acquire billed the winit thread's lock hold to the
    // emulator, which is what made a contention stall read as an expensive
    // frame. The blocking is still measured, just under its own name.
    let t_wait = t_wait.elapsed();
    let t0 = Instant::now();
    if control.netplay_paused.load(Ordering::Acquire)
        || control.changing_game.load(Ordering::Acquire)
        || control.break_stop().is_some()
    {
        return Drove::Nothing;
    }
    let core = &mut *guard;
    core.finish_getting_ready();
    // Read under the lock: the UI thread may have reset the game while this
    // waited, and what was held before is not for the game after.
    let inputs = shared_input.load();
    core.latch(&inputs);
    let fx = core.produce_one_frame(&inputs, &mut sinks);
    control.note_break(&fx, core.installs());
    core.perf.record_produce_cost(t0.elapsed());
    core.perf.record_produce_wait(t_wait);
    core.perf.record_produced(Instant::now());
    core.next_frame_time = Some(Instant::now());
    present.publish(&core.present_fb);
    Drove::by(core)
}

/// Fast-forward: latch + produce exactly one frame UNTHROTTLED with audio
/// MUTED (a `None` sink, so the lock-free ring never overruns while the
/// producer outpaces the cpal consumer), then rebase `next_frame_time` to
/// `now` so releasing fast-forward resumes paced production without a
/// catch-up burst. Returns [`Drove::Nothing`] on the same netplay/user-pause-claimed
/// bail as [`drive_one`].
fn drive_fast_forward(
    emu: &EmuHandle,
    shared_input: &SharedInput,
    control: &EmuControl,
    present: &crate::present_buffer::PresentBuffer,
) -> Drove {
    let mut sinks = sinks_for(None);
    let t_wait = Instant::now();
    let mut guard = emu.lock();
    // v2.3.3 — the work clock starts HERE, after the mutex is in hand. Timing
    // from before the acquire billed the winit thread's lock hold to the
    // emulator, which is what made a contention stall read as an expensive
    // frame. The blocking is still measured, just under its own name.
    let t_wait = t_wait.elapsed();
    let t0 = Instant::now();
    if control.held() {
        return Drove::Nothing;
    }
    let core = &mut *guard;
    // Read under the lock: the UI thread may have reset the game while this
    // waited, and what was held before is not for the game after.
    let inputs = shared_input.load();
    core.latch(&inputs);
    let fx = core.produce_one_frame(&inputs, &mut sinks);
    control.note_break(&fx, core.installs());
    core.perf.record_produce_cost(t0.elapsed());
    core.perf.record_produce_wait(t_wait);
    core.perf.record_produced(Instant::now());
    // Rebase so leaving FF doesn't burst-catch-up the elapsed (fast) frames.
    core.next_frame_time = Some(Instant::now());
    present.publish(&core.present_fb);
    Drove::by(core)
}

/// Wall-clock / VRR (and the display watchdog): latch + produce the due
/// slot(s), mirroring `App`'s synchronous wall-clock pacer.
/// `produce_due_frames` records perf + advances `next_frame_time` itself.
/// Returns [`Drove::Nothing`] on the same netplay-claimed-the-core bail as
/// [`drive_one`], and when no slot is due.
fn drive_wallclock(
    emu: &EmuHandle,
    audio: Option<&mut AudioProducer>,
    shared_input: &SharedInput,
    control: &EmuControl,
    present: &crate::present_buffer::PresentBuffer,
) -> Drove {
    let mut sinks = sinks_for(audio);
    let now = Instant::now();
    let t_wait = Instant::now();
    let mut guard = emu.lock();
    let t_wait = t_wait.elapsed();
    // v1.0.0 (BUG-9) — see `drive_one`: honor netplay + user pause under the
    // lock so a just-issued pause stops the next produce.
    if control.held() {
        return Drove::Nothing;
    }
    let core = &mut *guard;
    let next = core.next_frame_time.unwrap_or(now);
    if next > now {
        // Moved on while this waited for the lock (a change of speed does that).
        return Drove::Nothing;
    }
    // Read under the lock: the UI thread may have reset the game while this
    // waited, and what was held before is not for the game after.
    let inputs = shared_input.load();
    core.latch(&inputs);
    let fx = core.produce_due_frames(now, next, &inputs, &mut sinks);
    control.note_break(&fx, core.installs());
    core.perf.record_produce_wait(t_wait);
    // v1.5.0 H1 — publish the latest produced frame (after any catch-up
    // burst, `present_fb` holds the most-recent frame) into the lock-free
    // handoff under the lock we already hold.
    present.publish(&core.present_fb);
    Drove::by(core)
}

/// Native hybrid sleep-then-spin wait to a precise `target` (the same
/// strategy as `App::block_until_native`, duplicated here so the emu thread
/// has no dependency on `App`).
fn block_until_native(target: Instant) {
    loop {
        let now = Instant::now();
        if now >= target {
            return;
        }
        let remaining = target - now;
        if remaining > SPIN_MARGIN {
            std::thread::sleep(remaining.saturating_sub(SPIN_MARGIN).min(SLEEP_CHUNK));
        } else {
            std::hint::spin_loop();
        }
    }
}

/// Best-effort emu-thread priority elevation (Linux). Reduces the
/// occasional 10-40 ms OS descheduling that inflates the produce-cost tail
/// and the presented-jitter tail (a live 144 Hz capture showed both).
///
/// Strategy, in order, all per-THREAD (never the process) and degrading
/// SILENTLY when the privilege/rlimit is absent:
/// 1. `SCHED_RR` at a LOW real-time priority — preempts normal
///    (`SCHED_OTHER`) tasks so the emu thread runs on time, while a low
///    priority keeps it BELOW the audio callback thread (so audio always
///    wins) and the ~2 ms-per-frame spin can't monopolize a core on a
///    multi-core host. Needs `RLIMIT_RTPRIO` (the `realtime` group grants
///    it; see `realtime-privileges`).
/// 2. Fall back to a small negative `nice` — needs `RLIMIT_NICE`, also
///    granted by the `realtime` group. Boosts scheduling weight within
///    `SCHED_OTHER` without going real-time (safe with the spin).
/// 3. `PR_SET_TIMERSLACK` to 1 µs (always permitted for one's own thread) —
///    tightens the wall-clock pacer's sleep precision.
///
/// When none of the elevations are permitted (no `realtime` group, no
/// caps) the thread runs at default priority exactly as before — the
/// feature "just works" once the user joins the group and harms nothing
/// otherwise. Windows and macOS have their own variants below (v3.5.0,
/// `FE-08`); every other target keeps the no-op.
///
/// These three functions are the frontend's only `unsafe` outside the
/// `rustynes-cheevos` FFI it links (workspace `unsafe_code = "warn"`): OS
/// scheduler calls on the calling thread, each with a `// SAFETY:`
/// justification.
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
fn elevate_thread_priority() {
    // SAFETY: all three are standard libc thread/scheduler syscalls on the
    // CALLING thread (pid/who 0), with valid arguments; they only ever
    // return an error code we inspect, never write through our pointers
    // beyond the `sched_param` we own here.
    let rr = unsafe {
        let param = libc::sched_param {
            sched_priority: EMU_RT_PRIORITY,
        };
        libc::sched_setscheduler(0, libc::SCHED_RR, &raw const param) == 0
    };
    if rr {
        eprintln!("rustynes: emu thread elevated to SCHED_RR priority 5.");
    } else {
        // SAFETY: see above — `setpriority` on the calling thread.
        let niced = unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, -10) == 0 };
        if niced {
            eprintln!("rustynes: emu thread niced to -10 (no RT rtprio limit).");
        } else {
            eprintln!(
                "rustynes: emu thread at default priority — for lower-latency \
                 scheduling, join the 'realtime' group (install realtime-privileges)."
            );
        }
    }
    // SAFETY: `prctl(PR_SET_TIMERSLACK, ...)` sets this thread's timer slack
    // (always permitted for one's own thread); extra args are ignored.
    unsafe {
        libc::prctl(libc::PR_SET_TIMERSLACK, 1_000_u64, 0, 0, 0);
    }
}

/// Win32 `THREAD_PRIORITY_ABOVE_NORMAL` (`processthreadsapi.h`): one step
/// above the normal priority of the process's priority class. Not a
/// real-time level: `THREAD_PRIORITY_TIME_CRITICAL` (15) and the
/// `REALTIME_PRIORITY_CLASS` are deliberately not used, so the emu thread's
/// end-of-frame spin can never starve the WASAPI audio thread, which runs
/// under MMCSS "Pro Audio" well above this level.
#[cfg(windows)]
const THREAD_PRIORITY_ABOVE_NORMAL: i32 = 1;

/// Best-effort emu-thread priority elevation (Windows, v3.5.0 `FE-08`).
///
/// `SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL)`:
/// the calling thread only, never the process. Any user may raise a thread
/// of its own process within its priority class, so this needs no
/// privilege; a failure (which the documentation does not expect for this
/// level) leaves the thread at normal priority, exactly as before, and is
/// reported once on stderr like the Linux variant's outcome.
///
/// The two functions are declared here rather than through `windows-sys`
/// so the frontend takes no new dependency for two `kernel32` symbols whose
/// signatures have been stable since Windows NT 3.1: `GetCurrentThread`
/// returns a pseudo-handle (`HANDLE`, a pointer) that needs no
/// `CloseHandle`, and `SetThreadPriority` returns a nonzero `BOOL` on
/// success.
#[cfg(windows)]
#[allow(unsafe_code)]
fn elevate_thread_priority() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThread() -> *mut core::ffi::c_void;
        fn SetThreadPriority(thread: *mut core::ffi::c_void, priority: i32) -> i32;
    }
    // SAFETY: `GetCurrentThread` takes no arguments and returns the calling
    // thread's pseudo-handle, which is always valid for the caller and is
    // never dereferenced here. `SetThreadPriority` receives that handle and
    // a documented priority constant; it writes through no pointer of ours
    // and only returns a status we inspect. Both declarations match the
    // `kernel32` exports' `extern "system"` (stdcall on x86, the platform
    // ABI elsewhere) signatures.
    let ok = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL) } != 0;
    if ok {
        eprintln!("rustynes: emu thread raised to THREAD_PRIORITY_ABOVE_NORMAL.");
    } else {
        eprintln!("rustynes: emu thread at normal priority (SetThreadPriority refused).");
    }
}

/// Best-effort emu-thread priority elevation (macOS, v3.5.0 `FE-08`).
///
/// macOS schedules by quality-of-service class rather than by a raw
/// priority a process may set for itself: `pthread_set_qos_class_self_np`
/// puts the calling thread in `QOS_CLASS_USER_INTERACTIVE`, the class Apple
/// documents for work the user is watching (animation, frame production),
/// at relative priority 0 within it. That raises its scheduling priority
/// and keeps it off the efficiency cores on Apple silicon, without the
/// Mach real-time time-constraint policy, which is reserved for the audio
/// path (Core Audio's own I/O thread already runs there, so it still wins).
/// No privilege is needed; on failure the thread keeps the default class.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
fn elevate_thread_priority() {
    // SAFETY: `pthread_set_qos_class_self_np` acts on the calling thread
    // only, takes two plain values (an enum member and an int in the
    // documented `QOS_MIN_RELATIVE_PRIORITY..=0` range), touches no memory
    // of ours and returns 0 or an errno we inspect. It must be called on a
    // thread whose scheduling policy was not changed with
    // `pthread_setschedparam`, which is true of this freshly spawned one.
    let rc = unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0)
    };
    if rc == 0 {
        eprintln!("rustynes: emu thread in QoS class USER_INTERACTIVE.");
    } else {
        eprintln!("rustynes: emu thread at the default QoS class (error {rc}).");
    }
}

/// Every other target (the BSDs, ...): a documented no-op. Rust's `std`
/// sleeps already use high-resolution timers, so the pacer is precise
/// regardless.
#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
#[allow(clippy::missing_const_for_fn)]
fn elevate_thread_priority() {}

/// The emulation thread's `SCHED_RR` priority: low, so above all `SCHED_OTHER` and
/// below typical real-time audio.
#[cfg(target_os = "linux")]
const EMU_RT_PRIORITY: libc::c_int = 5;

/// Best-effort priority for the ghost's thread (`race`), one step below what
/// [`elevate_thread_priority`] asks for the emulation thread: the player's console
/// wins wherever the two have to share a core, and other programs do not starve the
/// ghost first. Silent, because a race can be started again every few seconds.
///
/// Returns whether the thread is now real-time. If it is, the caller must sleep every
/// few milliseconds: see `BREATH` in `race/ghost.rs`.
///
/// Only on Linux, where there is a step in between. On Windows and macOS the
/// thread keeps the normal priority, which is the next one below.
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
pub(crate) fn raise_ghost_priority() -> bool {
    // The emulation thread's first, then one below, which is always allowed. Where the
    // first is refused the emulation thread did not get it either, and a real-time
    // ghost would go before the player's console.
    let (emu, ghost) = (
        libc::sched_param {
            sched_priority: EMU_RT_PRIORITY,
        },
        libc::sched_param {
            sched_priority: EMU_RT_PRIORITY - 1,
        },
    );
    // SAFETY: all act on the CALLING thread (pid/who 0) with valid arguments, read a
    // `sched_param` that outlives the call, and return an error code; refused, the
    // thread stays as it was.
    unsafe {
        let mut real_time = libc::sched_setscheduler(0, libc::SCHED_RR, &raw const emu) == 0;
        if real_time && libc::sched_setscheduler(0, libc::SCHED_RR, &raw const ghost) != 0 {
            // Not expected, since a thread may always lower itself. Level with the
            // emulation thread it could go before the player's console, so it goes back
            // to an ordinary one; only if that is refused too is it still real-time.
            let plain = libc::sched_param { sched_priority: 0 };
            real_time = libc::sched_setscheduler(0, libc::SCHED_OTHER, &raw const plain) != 0;
        }
        // The same two steps without it: `elevate_thread_priority` falls back to a nice
        // value of -10. The second only gives something up, which is always allowed.
        if !real_time && libc::setpriority(libc::PRIO_PROCESS, 0, -10) == 0 {
            libc::setpriority(libc::PRIO_PROCESS, 0, -8);
        }
        real_time
    }
}

/// See the Linux variant.
#[cfg(not(target_os = "linux"))]
pub(crate) const fn raise_ghost_priority() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window gets the lock after the frame it finds running, not after the
    /// thousands that fast-forward can run without a pause.
    #[test]
    fn a_waiting_window_gets_the_lock_before_the_next_frames() {
        let emu = EmuHandle::new(crate::race::waiting());
        let (stop, turns) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicU64::new(0)),
        );
        let thread = {
            let (emu, stop, turns) = (emu.clone(), stop.clone(), turns.clone());
            std::thread::spawn(move || {
                let (control, input) = (EmuControl::new(), SharedInput::default());
                let present = crate::present_buffer::PresentBuffer::new();
                let start = Instant::now();
                // As `run_loop` does; and an end, so that a failure is not a hang.
                while !stop.load(Ordering::Acquire) && start.elapsed().as_secs() < 30 {
                    emu.let_waiters_in();
                    drive_fast_forward(&emu, &input, &control, &present);
                    turns.fetch_add(1, Ordering::AcqRel);
                }
            })
        };
        let mut waited: Vec<u64> = (0..60)
            .map(|_| {
                std::thread::sleep(std::time::Duration::from_millis(3));
                let before = turns.load(Ordering::Acquire);
                // Read while the guard is held, so that turns the worker runs after
                // this thread lets go are not counted as waited.
                let guard = emu.lock();
                let waited = turns.load(Ordering::Acquire) - before;
                drop(guard);
                waited
            })
            .collect();
        stop.store(true, Ordering::Release);
        thread.join().expect("ran");
        waited.sort_unstable();
        // One turn is the one it found. The scheduler can hold this thread up
        // between its first reading and asking for the lock, when no one is yet
        // waiting, so the few longest are left out: without the hand-over the
        // median alone runs into the thousands.
        assert!(
            waited[50] <= 2 && waited[55] < 50,
            "turns waited: {waited:?}"
        );
    }

    /// A core stopped by the debugger must stay stopped: `C000: INC $10 / JMP
    /// $C000` with a breakpoint on `$C000`, driven by each of the thread's four
    /// ways of running a frame.
    fn core_at_a_breakpoint() -> crate::emu::EmuCore {
        let mut rom = b"NES\x1A\x01\x01\0\0\0\0\0\0\0\0\0\0".to_vec();
        let mut prg = vec![0xEAu8; 0x4000];
        prg[..5].copy_from_slice(&[0xE6, 0x10, 0x4C, 0x00, 0xC0]);
        prg[0x3FFC..0x3FFE].copy_from_slice(&[0x00, 0xC0]);
        rom.extend_from_slice(&prg);
        rom.resize(rom.len() + 0x2000, 0);
        let mut core = crate::emu::EmuCore::new();
        core.set_nes(rustynes_core::Nes::from_rom(&rom).expect("loads"));
        core
    }

    type Drive = fn(&EmuHandle, &SharedInput, &EmuControl) -> Drove;

    /// The four drives, each as the main loop calls it.
    fn drives() -> [(&'static str, Drive); 4] {
        use crate::present_buffer::PresentBuffer;
        [
            ("display", |e, i, c| {
                drive_one(e, None, i, c, &PresentBuffer::new())
            }),
            ("advance", |e, i, c| {
                drive_frame_advance(e, None, i, c, &PresentBuffer::new())
            }),
            ("fast-forward", |e, i, c| {
                drive_fast_forward(e, i, c, &PresentBuffer::new())
            }),
            ("wall clock", |e, i, c| {
                // Always due.
                e.lock().next_frame_time = Some(Instant::now());
                drive_wallclock(e, None, i, c, &PresentBuffer::new())
            }),
        ]
    }

    fn at(emu: &EmuHandle) -> (u16, u64) {
        let core = emu.lock();
        let nes = core.nes.as_ref().expect("loaded");
        (nes.cpu().pc, nes.cycle())
    }

    /// v3.8.2 (S4.1) — a breakpoint stops the machine on every threaded path:
    /// the turns that follow the hit run nothing.
    #[test]
    fn a_breakpoint_stops_every_threaded_path() {
        for (name, drive) in drives() {
            let emu = EmuHandle::new(core_at_a_breakpoint());
            let (control, input) = (EmuControl::new(), SharedInput::default());
            assert_eq!(drive(&emu, &input, &control), Drove::Frame, "{name}");
            emu.lock()
                .nes
                .as_mut()
                .expect("loaded")
                .add_breakpoint(0xC000);
            // Not a frame yet, for whoever counts them (`RetroAchievements`).
            assert_eq!(drive(&emu, &input, &control), Drove::Held, "{name}");
            let stopped = at(&emu);
            assert_eq!(stopped.0, 0xC000, "{name}: at the breakpoint");
            for _ in 0..5 {
                drive(&emu, &input, &control);
                assert_eq!(at(&emu), stopped, "{name}: it ran past the stop");
            }
            // The stop waits for the window thread, and is posted even with
            // fast-forward's one wakeup already in the queue.
            let (hit, _) = control.break_stop().expect("handed over");
            assert_eq!((hit.pc, hit.event), (Some(0xC000), None), "{name}");
            assert!(control.should_signal_frame(true), "{name}");
            assert!(control.should_signal_frame(true), "{name}");
            // Resumed, it steps off the breakpoint once and stops at it again.
            control.release_break_stop();
            assert_eq!(drive(&emu, &input, &control), Drove::Held, "{name}");
            assert_eq!(at(&emu), (0xC000, stopped.1 + 8), "{name}: one time round");
            assert!(control.break_stop().is_some(), "{name}: stopped again");

            // An event breakpoint ends its frame, and nothing runs after it.
            control.release_break_stop();
            {
                let mut core = emu.lock();
                let nes = core.nes.as_mut().expect("loaded");
                nes.clear_breakpoints();
                nes.set_event_breakpoints(rustynes_core::EventBpKind::MapperRead.bit());
            }
            assert_eq!(drive(&emu, &input, &control), Drove::Frame, "{name}");
            let stopped = at(&emu);
            drive(&emu, &input, &control);
            assert_eq!(at(&emu), stopped, "{name}: it ran past the event");
            let (hit, _) = control.break_stop().expect("handed over");
            assert!(hit.pc.is_none() && hit.event.is_some(), "{name}");
        }
    }

    /// v3.8.2 — a turn that waited for the core runs on the inputs of the moment
    /// it got it. `App` publishes hardcore and then resets the game under the
    /// lock; the frame after the reset must not be one with cheats.
    #[test]
    fn a_turn_that_waited_runs_on_the_latest_inputs() {
        // Made due below, under the lock it is to wait for.
        let wallclock: Drive =
            |e, i, c| drive_wallclock(e, None, i, c, &crate::present_buffer::PresentBuffer::new());
        for (name, drive) in drives() {
            let drive = if name == "wall clock" {
                wallclock
            } else {
                drive
            };
            let emu = EmuHandle::new(core_at_a_breakpoint());
            let (control, input) = (EmuControl::new(), SharedInput::default());
            std::thread::scope(|s| {
                let mut core = emu.lock();
                core.next_frame_time = Some(Instant::now()); // due
                let turn = s.spawn(|| drive(&emu, &input, &control));
                while !emu.is_awaited() {
                    std::thread::yield_now();
                }
                let mut hardcore = input.load();
                hardcore.hardcore_blocked = true;
                input.publish(&hardcore);
                drop(core);
                assert_eq!(turn.join().unwrap(), Drove::Frame, "{name}");
            });
            assert!(emu.lock().hardcore, "{name}");
        }
    }

    /// A wakeup says what its own turn did, though the core has gone on since.
    #[test]
    fn a_wakeup_tells_of_its_own_frame() {
        let emu = EmuHandle::new(crate::race::waiting());
        let (control, input) = (EmuControl::new(), SharedInput::default());
        let present = crate::present_buffer::PresentBuffer::new();
        let turn = || drive_one(&emu, None, &input, &control, &present);
        let mut turns = vec![turn()];
        while turns.last() == Some(&Drove::Held) {
            turns.push(turn());
        }
        assert!(turns.len() > 1, "it waits");
        assert_eq!(turns.last(), Some(&Drove::Frame));
        assert!(turns[..turns.len() - 1].iter().all(|t| *t == Drove::Held));
        assert_eq!(emu.lock().race.status().frames, 1);
        // No frame is due: the speed was changed while it waited for the lock.
        let due = Instant::now() + std::time::Duration::from_secs(60);
        emu.lock().next_frame_time = Some(due);
        let now = drive_wallclock(&emu, None, &input, &control, &present);
        assert_eq!(now, Drove::Nothing);
        assert_eq!(emu.lock().race.status().frames, 1);
        control.set_user_paused(true);
        let now = drive_one(&emu, None, &input, &control, &present);
        assert_eq!(now, Drove::Nothing);
    }

    /// A cartridge that changes its save RAM all the time, its console, its
    /// `.sav`, and the emulation thread's own step running on it without pause.
    struct Game {
        emu: EmuHandle,
        control: Arc<EmuControl>,
        stop: Arc<AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
        data: std::path::PathBuf,
        save: std::path::PathBuf,
        _dir: tempfile::TempDir,
    }

    impl Game {
        fn start() -> Self {
            let mut rom = b"NES\x1A".to_vec();
            rom.extend_from_slice(&[1, 1, 0x02, 0]);
            rom.resize(16, 0);
            let mut prg = vec![0xEAu8; 0x4000];
            // C000: INC $6000, BNE +3, INC $6001, JMP $C000
            prg[..11].copy_from_slice(&[
                0xEE, 0x00, 0x60, 0xD0, 0x03, 0xEE, 0x01, 0x60, 0x4C, 0x00, 0xC0,
            ]);
            prg[0x3FFC..0x3FFE].copy_from_slice(&[0x00, 0xC0]);
            rom.extend_from_slice(&prg);
            rom.resize(rom.len() + 0x2000, 0);
            let dir = tempfile::tempdir().expect("tempdir");
            let data = dir.path().join("data");
            std::fs::create_dir(&data).expect("made");
            let mut core = crate::emu::EmuCore::new();
            core.set_nes(rustynes_core::Nes::from_rom(&rom).expect("loads"));
            assert!(core.attach_battery(Some(&data)).is_none());
            let save = core.battery.as_ref().expect("bound").path().to_path_buf();
            let emu = EmuHandle::new(core);
            let (control, stop) = (
                Arc::new(EmuControl::new()),
                Arc::new(AtomicBool::new(false)),
            );
            let thread = {
                let (emu, control, stop) = (emu.clone(), control.clone(), stop.clone());
                std::thread::spawn(move || {
                    let input = SharedInput::default();
                    let present = crate::present_buffer::PresentBuffer::new();
                    while !stop.load(Ordering::Acquire) {
                        drive_frame_advance(&emu, None, &input, &control, &present);
                        // The lock is not a fair one: without a pause this thread
                        // can take it again for minutes while a test waits for it.
                        std::thread::sleep(std::time::Duration::from_micros(50));
                    }
                })
            };
            let game = Self {
                emu,
                control,
                stop,
                thread: Some(thread),
                data,
                save,
                _dir: dir,
            };
            game.runs_on();
            game
        }

        fn ram(&self) -> Vec<u8> {
            let core = self.emu.lock();
            core.nes.as_ref().expect("loaded").sram().to_vec()
        }

        fn claim(&self) -> Result<rustynes_netplay::SessionIdentity, &'static str> {
            crate::emu::claim_for_netplay(&self.emu, &|on| self.control.set_netplay_paused(on))
        }

        /// The thread is running frames.
        fn runs_on(&self) {
            let (before, start) = (self.ram(), Instant::now());
            while self.ram() == before {
                assert!(start.elapsed().as_secs() < 20, "no frame runs");
                std::thread::yield_now();
            }
        }

        /// Put a file where the save's folder is, or the folder back.
        fn block_saving(&self, on: bool) {
            let away = self.data.with_extension("away");
            if on {
                std::fs::rename(&self.data, &away).expect("moved");
                std::fs::write(&self.data, b"in the way").expect("write");
            } else {
                std::fs::remove_file(&self.data).expect("removed");
                std::fs::rename(&away, &self.data).expect("back");
            }
        }
    }

    impl Drop for Game {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }

    /// The save on disk when a netplay session begins is the game's very last
    /// one: no frame runs between writing it and the session, which clears the
    /// save RAM. Many times over, because what it guards against is a race.
    #[test]
    fn no_frame_comes_between_the_save_and_a_netplay_session() {
        let game = Game::start();
        for round in 0..15 {
            game.claim().expect("claimed");
            let last = game.ram();
            assert_eq!(std::fs::read(&game.save).expect("written"), last, "{round}");
            std::thread::sleep(std::time::Duration::from_millis(2));
            assert_eq!(game.ram(), last, "{round}: the thread ran on");
            game.control.set_netplay_paused(false);
            game.runs_on();
        }
        // And a spectator's, whose RAM is cleared at once.
        game.claim().expect("claimed");
        let last = game.ram();
        assert!(game.emu.lock().start_spectating());
        assert!(game.ram().iter().all(|&b| b == 0), "as the players' began");
        assert!(game.emu.lock().battery.is_none(), "and off the save");
        assert_eq!(std::fs::read(&game.save).expect("written"), last);
    }

    /// A save that cannot be written stops a session at whichever step finds
    /// out, with the game, its save and the thread as they were.
    #[test]
    fn a_save_that_cannot_be_written_stops_a_netplay_session() {
        let game = Game::start();
        game.block_saving(true);
        assert_eq!(game.claim(), Err(crate::emu::SAVE_UNWRITTEN));
        assert!(!game.control.is_netplay_paused());
        assert!(game.emu.lock().battery.is_some(), "still bound");
        game.runs_on();
        game.block_saving(false);

        // Claimed, and then something changes the RAM after all.
        game.claim().expect("claimed");
        game.block_saving(true);
        game.emu.lock().nes.as_mut().expect("loaded").sram_mut()[9] = 0x5A;
        let before = game.ram();
        assert!(!game.emu.lock().start_spectating());
        assert!(
            !game.emu.lock().flush_battery_now(),
            "as a connecting tick asks"
        );
        assert_eq!(game.ram(), before, "nothing was cleared");
        assert!(game.emu.lock().battery.is_some(), "still bound");
        game.block_saving(false);
        game.emu.lock().detach_battery();
        assert_eq!(std::fs::read(&game.save).expect("written"), before);
    }

    /// The same for the sessions that write and replace the RAM in one go.
    #[test]
    fn no_frame_comes_between_the_save_and_any_other_session() {
        for _ in 0..15 {
            let game = Game::start();
            let mut last = Vec::new();
            let began = game.emu.lock().start_sandboxed_session(|core| {
                let nes = core.nes.as_mut().expect("loaded");
                last = nes.sram().to_vec();
                rustynes_core::power_on_for_movie(nes);
                true
            });
            assert!(began);
            game.runs_on();
            assert_eq!(std::fs::read(&game.save).expect("written"), last);
        }
    }

    /// DESK-03 (v2.7.3): while fast-forwarding, at most one `EmuFrame`
    /// wakeup is pending; at normal speed every frame still gets one, since
    /// `RetroAchievements` is driven once per wakeup.
    #[test]
    fn fast_forward_keeps_at_most_one_wakeup_pending() {
        let c = EmuControl::new();
        assert!(c.should_signal_frame(true), "the first frame wakes the UI");
        for _ in 0..1000 {
            assert!(
                !c.should_signal_frame(true),
                "no flood while one is pending"
            );
        }
        c.frame_event_handled();
        assert!(c.should_signal_frame(true), "the next frame wakes it again");

        let n = EmuControl::new();
        for _ in 0..5 {
            assert!(n.should_signal_frame(false), "normal speed: every frame");
        }

        // Review on #551: with a RetroAchievements session live, fast-forward
        // keeps one wakeup per frame, so RA's frame count is unchanged.
        let r = EmuControl::new();
        r.set_ra_every_frame(true);
        for _ in 0..5 {
            assert!(r.should_signal_frame(true), "RA live: every frame");
        }
        r.set_ra_every_frame(false);
        r.frame_event_handled();
        assert!(r.should_signal_frame(true));
        assert!(!r.should_signal_frame(true), "coalesced again without RA");
    }
    use rustynes_core::Buttons;

    // ---- v2.3.3 F15: display-tick timing plumbing -----------------------
    //
    // These test the LOGIC, not the measurement. The instrument's end-to-end
    // behaviour needs a capture with display-sync actually engaged, which needs
    // a window the compositor is presenting (see F16); until then every field
    // reads 0.000 and the series has never carried a real sample. What CAN be
    // pinned now is every way the staging can lie, and each of these
    // corresponds to a specific wrong number it would otherwise report.

    /// A zero payload means "the sender's clock was unavailable", not "the send
    /// happened at the epoch". Without the guard the latency would read as the
    /// machine's entire uptime and would dominate every percentile in the ring.
    #[test]
    fn zero_send_stamp_is_not_a_measurement() {
        let c = EmuControl::new();
        c.note_tick_timing(Some(0), Some(5_000_000));
        assert_eq!(c.take_tick_timing(), (0, 0));
    }

    /// An unavailable clock on EITHER side records nothing rather than half a
    /// measurement.
    #[test]
    fn absent_clock_records_nothing() {
        let c = EmuControl::new();
        c.note_tick_timing(None, Some(5_000_000));
        assert_eq!(c.take_tick_timing(), (0, 0));
        c.note_tick_timing(Some(5_000_000), None);
        assert_eq!(c.take_tick_timing(), (0, 0));
    }

    /// The first tick of a session has no predecessor, so it has no interval.
    /// Reporting `sent - 0` would enter the machine's whole uptime as one
    /// sample; the second tick then measures a real interval.
    #[test]
    fn first_tick_has_no_interval_but_the_second_does() {
        let c = EmuControl::new();
        c.note_tick_timing(Some(1_000_000_000), Some(1_000_500_000));
        let (lat, iv) = c.take_tick_timing();
        assert_eq!(lat, 500_000, "latency is recv - sent");
        assert_eq!(iv, 0, "no previous send, so no interval");
        c.note_tick_timing(Some(1_016_640_000), Some(1_016_700_000));
        let (lat, iv) = c.take_tick_timing();
        assert_eq!(lat, 60_000);
        assert_eq!(iv, 16_640_000, "interval is send-to-send, not recv-to-recv");
    }

    /// Taking CLEARS. A frame produced without a tick — the watchdog arm, or a
    /// regime change — must record nothing, not re-record the previous frame's
    /// numbers as its own and double-count them in the ring.
    #[test]
    fn take_clears_so_an_untriggered_frame_records_nothing() {
        let c = EmuControl::new();
        c.note_tick_timing(Some(1_000_000_000), Some(1_000_500_000));
        assert_eq!(c.take_tick_timing(), (500_000, 0));
        assert_eq!(
            c.take_tick_timing(),
            (0, 0),
            "second take must not repeat the first's sample"
        );
    }

    /// One clock, so `recv >= sent` holds in practice — but a diagnostic must
    /// not panic in the produce path if it ever does not.
    #[test]
    fn reversed_stamps_saturate_rather_than_panic() {
        let c = EmuControl::new();
        c.note_tick_timing(Some(2_000_000_000), Some(1_000_000_000));
        assert_eq!(c.take_tick_timing().0, 0);
    }

    #[test]
    fn shared_input_round_trips() {
        let si = SharedInput::default();
        let inputs = FrameInputs {
            buttons: [
                Buttons::from_bits_truncate(0b1010_0101),
                Buttons::from_bits_truncate(0b0101_1010),
                Buttons::empty(),
                Buttons::all(),
            ],
            four_score: true,
            microphone: false,
            rewind_held: true,
            hardcore_blocked: false,
            run_ahead: 2,
            expansion: ExpansionDevice::Vaus,
            mouse_nes: (123, 200),
            mouse_pressed: true,
            turbo_mask: Buttons::A | Buttons::B,
            turbo_period: 3,
            power_pad: 0b1010_0101_1100,
            mouse_delta: (-9, 42),
            mouse_right: true,
            mouse_sensitivity: 2,
            family_keyboard: [0x01, 0x80, 0x00, 0xFF, 0x10, 0x00, 0x00, 0x00, 0x55],
            konami_hyper_shot: 0b1011,
            bandai_hyper_shot: 0b1100_0011,
            network_keys: 0b1000_0000_0000_0101,
        };
        si.publish(&inputs);
        let got = si.load();
        assert_eq!(got.buttons[0].bits(), inputs.buttons[0].bits());
        assert_eq!(got.buttons[3].bits(), inputs.buttons[3].bits());
        assert!(got.four_score);
        assert!(got.rewind_held);
        assert!(!got.hardcore_blocked);
        assert_eq!(got.run_ahead, 2);
        assert!(matches!(got.expansion, ExpansionDevice::Vaus));
        assert_eq!(got.mouse_nes, (123, 200));
        assert!(got.mouse_pressed);
        assert_eq!(got.turbo_mask, Buttons::A | Buttons::B);
        assert_eq!(got.turbo_period, 3);
        assert_eq!(got.power_pad, 0b1010_0101_1100);
        assert_eq!(got.mouse_delta, (-9, 42));
        assert!(got.mouse_right);
        assert_eq!(got.mouse_sensitivity, 2);
        assert_eq!(
            got.family_keyboard,
            [0x01, 0x80, 0x00, 0xFF, 0x10, 0x00, 0x00, 0x00, 0x55]
        );
        assert_eq!(got.konami_hyper_shot, 0b1011);
        assert_eq!(got.bandai_hyper_shot, 0b1100_0011);
        assert_eq!(got.network_keys, 0b1000_0000_0000_0101);
    }

    #[test]
    fn shared_input_mouse_offscreen_sentinel() {
        let si = SharedInput::default();
        let mut inputs = FrameInputs {
            buttons: [Buttons::empty(); 4],
            four_score: false,
            microphone: false,
            rewind_held: false,
            hardcore_blocked: false,
            run_ahead: 0,
            expansion: ExpansionDevice::None,
            mouse_nes: (u16::MAX, u16::MAX),
            mouse_pressed: false,
            turbo_mask: Buttons::empty(),
            turbo_period: 2,
            power_pad: 0,
            mouse_delta: (0, 0),
            mouse_right: false,
            mouse_sensitivity: 0,
            family_keyboard: [0; 9],
            konami_hyper_shot: 0,
            bandai_hyper_shot: 0,
            network_keys: 0,
        };
        si.publish(&inputs);
        assert_eq!(si.load().mouse_nes, (u16::MAX, u16::MAX));
        inputs.run_ahead = 999; // clamps into u8 then back to u32.
        si.publish(&inputs);
        assert_eq!(si.load().run_ahead, 255);
    }

    #[test]
    fn control_regime_and_lifecycle() {
        let c = EmuControl::new();
        assert!(!c.is_netplay_paused());
        c.set_netplay_paused(true);
        assert!(c.is_netplay_paused());
        c.set_regime(regime::DISPLAY, Duration::from_micros(16_639));
        assert_eq!(c.regime.load(Ordering::Acquire), regime::DISPLAY);
        assert_eq!(c.frame_nanos.load(Ordering::Acquire), 16_639_000);
        c.set_has_rom(true);
        assert!(c.has_rom.load(Ordering::Acquire));
    }

    #[test]
    fn fast_forward_flag_round_trips() {
        let c = EmuControl::new();
        assert!(!c.is_fast_forward());
        c.set_fast_forward(true);
        assert!(c.is_fast_forward());
        c.set_fast_forward(false);
        assert!(!c.is_fast_forward());
    }

    #[test]
    fn frame_advance_take_is_compare_and_decrement() {
        let c = EmuControl::new();
        // Nothing pending yet.
        assert!(!c.take_frame_advance());
        // Two requests => two steps consumed, then empty.
        c.request_frame_advance();
        c.request_frame_advance();
        assert!(c.take_frame_advance());
        assert!(c.take_frame_advance());
        assert!(!c.take_frame_advance());
    }
}
