// SPDX-License-Identifier: GPL-3.0-or-later
//
// Provenance: attributed on uncertainty to Mesen2 (GPL-3.0-or-later): the session timeline, described below from what Mesen2's `HistoryViewer` does (maintainer's decision, 2026-12-19, ADR 0055). See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the derivation record.

//! Scrubbable full-session timeline over the rewind ring, with
//! export-last-N-seconds-as-`.rnm` (v1.7.0 "Forge" Workstream D1).
//!
//! Mesen2's `HistoryViewer` spins a *second* emulator over the rewind ring so
//! the user can scrub the whole session on a timeline and pull a clip out of
//! it. `RustyNES` already has the deterministic substrate this needs — the
//! per-frame rewind ring ([`rustynes_core::RewindRing`], driven by
//! `Nes::rewind_capture`) and the deterministic movie format
//! ([`rustynes_core::Movie`], `.rnm`). This module is the **output-only**
//! bookkeeping layer that ties them together:
//!
//! - It records the per-frame **input stream** (`FrameInput` for both standard
//!   ports) in lock-step with the emulator's frame counter — the *same* inputs
//!   the rewind ring's snapshots were produced under, so a `.rnm` exported from
//!   here replays bit-identically.
//! - It periodically stashes a lightweight **start-anchor save-state** (every
//!   `anchor_period` frames) so an exported clip can begin from a real
//!   state at-or-before the requested window rather than only from power-on.
//! - It exposes a **scrubbable timeline** model (the span of recorded frames +
//!   which frames have a rewind snapshot) for the egui timeline widget to draw,
//!   and **`export_last_seconds`** which assembles a [`Movie`] covering exactly
//!   the trailing N seconds.
//!
//! # Determinism
//!
//! This type never touches the deterministic core's per-frame output: it only
//! *observes* the inputs the frontend already latched and *copies* the
//! save-state blobs the core already produces. It cannot perturb emulation —
//! exactly the property that makes the exported `.rnm` replay deterministically
//! (the movie format embeds the start state + the exact input stream, and
//! [`rustynes_core::MoviePlayer`] re-applies them frame-for-frame).
//!
//! Native + `wasm-winit` (the `.rnm` *bytes* are produced here; the frontend
//! routes them to a file dialog on native / a Blob download on wasm).

use std::collections::VecDeque;

use rustynes_core::{
    BoardDescription, FrameInput, HardwareOptions, Movie, Nes, Region, StartPoint,
};

/// Default frames of input/anchor history to retain — 60 s @ 60 fps.
///
/// The rewind ring's own byte budget bounds how far back snapshots actually
/// reach; this caps the parallel input log so it can't outgrow it unboundedly.
pub const HISTORY_DEFAULT_MAX_FRAMES: usize = 60 * 60;

/// Default anchor period: stash a start-state every 60 frames (~1 s). Small
/// enough that an exported clip starts close to the requested boundary; large
/// enough that the anchor blobs stay cheap.
pub const HISTORY_DEFAULT_ANCHOR_PERIOD: u32 = 60;

/// One recorded frame of input, tagged with the monotonic record index it was
/// captured at and the emulator frame number reported at capture (for display
/// only — the emulator's `frame()` is not strictly monotone-by-1 at boot, so
/// ordering / eviction / export key off `seq`).
#[derive(Clone, Copy, Debug)]
struct InputRec {
    /// Monotonic record index (0, 1, 2, … one per [`HistoryViewer::record_frame`]).
    seq: u64,
    /// The emulator's `frame()` at capture — a timeline label only.
    nes_frame: u64,
    input: FrameInput,
}

/// A periodically-stashed start-state, so an exported clip can begin from a
/// real save-state at-or-before the export window.
#[derive(Clone)]
struct Anchor {
    /// The monotonic record index this state was stashed at (the state *before*
    /// this record's input is applied — seeking here, then replaying the input
    /// stream from this record forward, reconstructs the session).
    seq: u64,
    /// The deterministic save-state blob (`Nes::snapshot`).
    blob: Vec<u8>,
    /// v2.9.8 — the emulation options in force when the state was stashed. A
    /// snapshot does not carry configuration, so an exported clip takes them
    /// from its anchor; captured per anchor because the player may change
    /// them mid-session.
    options: HardwareOptions,
    /// v2.9.8 — the cartridge board, for the exported movie's header check.
    board: BoardDescription,
}

/// Errors from [`HistoryViewer::export_last_seconds`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportError {
    /// No frames have been recorded yet — nothing to export.
    Empty,
    /// No start-anchor exists at or before the requested window, so the clip
    /// cannot be reconstructed. (Power-cycle / clear, then play forward long
    /// enough for an anchor to land.)
    NoAnchor,
}

impl core::fmt::Display for ExportError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::Empty => f.write_str("history viewer: no frames recorded yet"),
            Self::NoAnchor => {
                f.write_str("history viewer: no start-state anchor at or before the clip window")
            }
        }
    }
}

impl std::error::Error for ExportError {}

/// Records the session timeline (input stream + start anchors) alongside the
/// emulator's rewind ring, and exports trailing clips as `.rnm` movies.
#[derive(Debug)]
pub struct HistoryViewer {
    /// Per-frame input log, oldest at the front, in frame order.
    inputs: VecDeque<InputRec>,
    /// Start-state anchors, oldest at the front, in frame order.
    anchors: VecDeque<Anchor>,
    /// Max retained input frames (the anchor count tracks this proportionally).
    max_frames: usize,
    /// Stash an anchor every Nth recorded frame.
    anchor_period: u32,
    /// Recorded frames since the last anchor.
    since_anchor: u32,
    /// Next monotonic record index handed out by [`Self::record_frame`].
    next_seq: u64,
    /// The state of the last anchor evicted, whose memory the next one uses.
    spare: Vec<u8>,
    /// The emulator region + ROM hash, captured on the first record so an
    /// exported movie carries the correct header. `None` until armed.
    region: Option<Region>,
    rom_sha256: Option<[u8; 32]>,
    /// v3.8.2 — `Nes::timeline_generation` of the recorded frames.
    generation: u64,
}

impl Default for HistoryViewer {
    fn default() -> Self {
        Self::new(HISTORY_DEFAULT_MAX_FRAMES, HISTORY_DEFAULT_ANCHOR_PERIOD)
    }
}

impl std::fmt::Debug for Anchor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Anchor")
            .field("seq", &self.seq)
            .field("blob_len", &self.blob.len())
            .field("options", &self.options)
            .field("board", &self.board)
            .finish()
    }
}

impl HistoryViewer {
    /// New, empty history retaining at most `max_frames` of input and stashing
    /// a start-anchor every `anchor_period` frames. `anchor_period` of 0 is
    /// treated as 1.
    #[must_use]
    pub fn new(max_frames: usize, anchor_period: u32) -> Self {
        Self {
            inputs: VecDeque::new(),
            anchors: VecDeque::new(),
            max_frames: max_frames.max(1),
            anchor_period: anchor_period.max(1),
            since_anchor: 0,
            next_seq: 0,
            spare: Vec::new(),
            region: None,
            rom_sha256: None,
            generation: 0,
        }
    }

    /// Record one frame. Call once per *persistent* produced frame, AFTER the
    /// frontend latched its input and BEFORE/at `run_frame` (the same point
    /// [`rustynes_core::MovieRecorder::capture`] would fire) — the captured
    /// input is exactly what the upcoming frame consumes, and matches the input
    /// the rewind snapshot for this frame was produced under.
    ///
    /// Rewind / movie-replay / run-ahead speculative frames must NOT be
    /// recorded here (the caller gates them out, exactly as it gates rewind
    /// capture), so the log stays a faithful forward timeline.
    ///
    /// v3.8.2: whoever moves the console somewhere else (a race, a movie played,
    /// recorded or imported, a state, a reset) begins a new timeline here, whether they
    /// call [`Self::clear`] or not. Each had to, and the movies and races did not, so a
    /// clip over their start joined two games and did not replay.
    pub fn record_frame(&mut self, nes: &Nes) {
        if self.generation != nes.timeline_generation() {
            self.clear();
            self.generation = nes.timeline_generation();
        }
        // Capture header metadata once (cheap; the ROM can't change mid-session
        // without a reload, which clears us).
        if self.region.is_none() {
            self.region = Some(nes.region());
            self.rom_sha256 = Some(*nes.rom_sha256());
        }
        let seq = self.next_seq;
        self.next_seq += 1;
        let nes_frame = nes.frame();
        // All four ports (v2.9.8), as `MovieRecorder::capture` records them.
        let input = FrameInput::held_on(nes);
        // Stash a start-anchor on the cadence (and always on the very first
        // recorded frame, so an early export still has a base). v2.9.8: also
        // on the frame the options change, so an export can end exactly
        // there (`export_from`); a movie carries one set of options. The
        // capture allocates only for Game Genie codes, and only while the
        // viewer records.
        let options = HardwareOptions::capture(nes);
        let options_changed = self.anchors.back().is_some_and(|a| a.options != options);
        if self.anchors.is_empty() || options_changed || self.since_anchor + 1 >= self.anchor_period
        {
            // v3.8.2: taken on every session, because an export asks for time that
            // has passed; so without the thumbnail (nobody sees an anchor) and into
            // the memory of the one evicted last.
            let mut blob = core::mem::take(&mut self.spare);
            nes.snapshot_core_into(&mut blob);
            self.anchors.push_back(Anchor {
                seq,
                blob,
                options,
                board: BoardDescription::capture(nes),
            });
            self.since_anchor = 0;
        } else {
            self.since_anchor += 1;
        }
        self.inputs.push_back(InputRec {
            seq,
            nes_frame,
            input,
        });
        self.evict_to_budget();
    }

    /// The console was tried on something and is as it was: a state that did not load, a
    /// movie that was refused. The attempt moves `Nes::timeline_generation` too, from
    /// `before` to `now`; the frames recorded so far lead on all the same.
    pub const fn came_back(&mut self, before: u64, now: u64) {
        if self.generation == before {
            self.generation = now;
        }
    }

    /// Drop all recorded history (on ROM load / power-cycle). Header metadata
    /// is cleared too — it is recaptured on the next [`Self::record_frame`].
    ///
    /// v2.9.9 (NF-13): also on every discontinuity the input stream cannot
    /// describe -- a Reset, a state load, a rewind step. The record index
    /// keeps counting across one, so an exported clip paired an anchor from
    /// before it with input from both sides and did not replay.
    pub fn clear(&mut self) {
        self.inputs.clear();
        self.anchors.clear();
        self.since_anchor = 0;
        self.next_seq = 0;
        self.region = None;
        self.rom_sha256 = None;
    }

    /// Number of recorded input frames.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.inputs.len()
    }

    /// `true` if nothing has been recorded.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.inputs.is_empty()
    }

    /// The recorded **record-index** span as `(first, last)`, or `None` if
    /// empty. Eviction / export key off this monotonic index; the scrubbable
    /// timeline draws over this range and labels ticks with
    /// [`Self::nes_frame_span`].
    #[must_use]
    pub fn frame_span(&self) -> Option<(u64, u64)> {
        match (self.inputs.front(), self.inputs.back()) {
            (Some(a), Some(b)) => Some((a.seq, b.seq)),
            _ => None,
        }
    }

    /// The recorded **emulator frame-number** span as `(first, last)` for
    /// timeline labelling, or `None` if empty. (The emulator frame number is
    /// not strictly monotone-by-1 at boot, so this is display-only.)
    #[must_use]
    pub fn nes_frame_span(&self) -> Option<(u64, u64)> {
        match (self.inputs.front(), self.inputs.back()) {
            (Some(a), Some(b)) => Some((a.nes_frame, b.nes_frame)),
            _ => None,
        }
    }

    /// The record indices that currently have a start-anchor save-state
    /// (ascending). The timeline widget marks these as cheap scrub targets.
    pub fn anchor_frames(&self) -> impl Iterator<Item = u64> + '_ {
        self.anchors.iter().map(|a| a.seq)
    }

    /// Number of start-anchors retained.
    #[must_use]
    pub const fn anchor_count(&self) -> usize {
        self.anchors.len()
    }

    /// Export the trailing `seconds` of the session as a [`Movie`], ready to
    /// `serialize()` to `.rnm` bytes. `fps` is the region frame rate (~60 for
    /// NTSC, ~50 for PAL/Dendy) used to convert seconds → frames.
    ///
    /// The clip begins at the nearest start-anchor at-or-before
    /// `last_frame - seconds*fps` (so it covers *at least* the requested
    /// window) and runs through the most recent recorded frame. The movie's
    /// start point is that anchor's save-state, and its input stream is every
    /// recorded `FrameInput` from the anchor frame forward — so it replays
    /// bit-identically through [`rustynes_core::MoviePlayer`].
    ///
    /// # Errors
    ///
    /// [`ExportError::Empty`] if nothing is recorded; [`ExportError::NoAnchor`]
    /// if no anchor exists at-or-before the window (e.g. the history is shorter
    /// than the rewind ring's first anchor).
    pub fn export_last_seconds(&self, seconds: f64, fps: f64) -> Result<Movie, ExportError> {
        let (_first, last) = self.frame_span().ok_or(ExportError::Empty)?;
        // Non-negative, finite, and clamped well within u64 range before the
        // cast (a clip is at most a few hours of frames; 2^53 is astronomical).
        let frames_f = (seconds.max(0.0) * fps.max(1.0)).round().clamp(0.0, 9e15);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        // clamped non-negative finite
        let window_frames = frames_f as u64;
        let want_start = last.saturating_sub(window_frames);
        self.export_from(want_start)
    }

    /// Export from the nearest anchor at-or-before record index `want_start`
    /// through the end.
    ///
    /// # Errors
    ///
    /// As [`Self::export_last_seconds`].
    pub fn export_from(&self, want_start: u64) -> Result<Movie, ExportError> {
        let Some(&InputRec { seq: oldest, .. }) = self.inputs.front() else {
            return Err(ExportError::Empty);
        };
        // Only an anchor the retained input covers can start a clip: eviction
        // keeps one anchor OLDER than the oldest kept input (so a base always
        // exists), and pairing it with the inputs that survived skips the
        // evicted ones, so the clip did not replay (v2.9.9, NF-13). The
        // request is therefore clamped forward to the oldest kept input.
        let want_start = want_start.max(oldest);
        let covered = || self.anchors.iter().filter(|a| a.seq >= oldest);
        // Nearest covered anchor at or before `want_start`, in record order.
        let anchor = covered()
            .rev()
            .find(|a| a.seq <= want_start)
            // Else the first covered anchor after it: the clip then starts a
            // little LATER than requested, never on a state it cannot replay.
            .or_else(|| covered().next())
            .ok_or(ExportError::NoAnchor)?;

        let region = self.region.ok_or(ExportError::NoAnchor)?;
        let rom_sha256 = self.rom_sha256.ok_or(ExportError::NoAnchor)?;

        // The clip ends where the options change: the first later anchor
        // whose options differ (one is placed on the changing frame), since
        // a movie replays every frame under the one set it records.
        let end = self
            .anchors
            .iter()
            .find(|a| a.seq > anchor.seq && a.options != anchor.options)
            .map_or(u64::MAX, |a| a.seq);
        // Input frames from the anchor record forward, in order.
        let frames: Vec<FrameInput> = self
            .inputs
            .iter()
            .filter(|r| r.seq >= anchor.seq && r.seq < end)
            .map(|r| r.input)
            .collect();

        // An exported rewind window is a straight capture, so `Movie::new`'s
        // zero re-records apply. No attestation either: the rewind ring stores
        // state, not the per-frame video output an attestation hashes, so one
        // cannot be reconstructed after the fact. Re-record the run with
        // attestation on to get one.
        Ok(Movie::new(
            region,
            rom_sha256,
            anchor.options.clone(),
            Some(anchor.board),
            StartPoint::SaveState(anchor.blob.clone()),
            frames,
        ))
    }

    /// Trim the input log + anchors back to the frame budget. Anchors are
    /// trimmed to never reference a frame older than the oldest retained input
    /// (so every anchor still has a forward input stream to export from).
    fn evict_to_budget(&mut self) {
        while self.inputs.len() > self.max_frames {
            self.inputs.pop_front();
        }
        // Drop anchors strictly older than the oldest retained input EXCEPT
        // keep at least one (so an export always has a base). The kept-oldest
        // anchor may sit slightly before the input window; `export_from` never
        // starts from it (v2.9.9: it used to, and replayed the wrong frames).
        if let Some(&InputRec { seq: oldest, .. }) = self.inputs.front() {
            while self.anchors.len() > 1 {
                let drop = self
                    .anchors
                    .get(1)
                    .is_some_and(|second| second.seq <= oldest);
                if drop {
                    if let Some(old) = self.anchors.pop_front() {
                        self.spare = old.blob;
                    }
                } else {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::cast_possible_truncation)] // test-only pseudo-input byte casts
mod tests {
    use super::*;
    use rustynes_core::{Buttons, MoviePlayer};
    use std::path::PathBuf;

    fn rom(rel: &str) -> Vec<u8> {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let root = manifest
            .parent()
            .and_then(|p| p.parent())
            .expect("workspace root");
        std::fs::read(root.join("tests").join("roms").join(rel))
            .unwrap_or_else(|e| panic!("read {rel}: {e}"))
    }

    fn buttons_for(frame: u64) -> Buttons {
        Buttons::from_bits_truncate((frame.wrapping_mul(2_654_435_761) >> 24) as u8)
    }

    #[test]
    fn records_span_and_anchors() {
        let bytes = rom("assorted/flowing_palette.nes");
        let mut nes = Nes::from_rom(&bytes).expect("rom parses");
        let mut hv = HistoryViewer::new(1000, 10);
        for f in 0..50u64 {
            nes.set_buttons(0, buttons_for(f));
            hv.record_frame(&nes);
            nes.run_frame();
        }
        assert_eq!(hv.len(), 50);
        // Record indices are monotonic-by-1 (decoupled from the emulator's
        // boot-time frame numbering).
        let (first, last) = hv.frame_span().expect("a span");
        assert_eq!(first, 0);
        assert_eq!(last, 49);
        // Anchor every 10 records -> record indices 0,10,20,30,40 (first forced).
        let anchors: Vec<u64> = hv.anchor_frames().collect();
        assert_eq!(anchors, vec![0, 10, 20, 30, 40]);
    }

    #[test]
    fn budget_evicts_oldest_input_but_keeps_a_base_anchor() {
        let bytes = rom("assorted/flowing_palette.nes");
        let mut nes = Nes::from_rom(&bytes).expect("rom parses");
        let mut hv = HistoryViewer::new(20, 10);
        for f in 0..60u64 {
            nes.set_buttons(0, buttons_for(f));
            hv.record_frame(&nes);
            nes.run_frame();
        }
        assert_eq!(hv.len(), 20, "input log capped at the frame budget");
        // 60 recorded (seq 0..59), budget 20 -> oldest retained record is 40.
        assert!(hv.anchor_count() >= 1);
        assert!(hv.frame_span().unwrap().0 >= 40);
    }

    /// THE D1 EXPORT CONTRACT: an exported clip replays bit-identically. We
    /// record a session, export the last ~0.5 s, then replay the movie on a
    /// fresh emulator and confirm the final framebuffer equals the live one.
    /// v3.8.2 (S3.8) — an anchor is taken every second whether or not anyone ever
    /// exports, so it carries no thumbnail and takes over the memory of the anchor
    /// evicted last.
    #[test]
    fn an_anchor_has_no_thumbnail_and_reuses_an_evicted_ones_memory() {
        let bytes = rom("assorted/flowing_palette.nes");
        let mut nes = Nes::from_rom(&bytes).expect("rom parses");
        let mut h = HistoryViewer::new(10, 5);
        let mut last = core::ptr::null();
        let mut reused = 0;
        for _ in 0..60 {
            let (anchors, spare) = (h.next_seq.div_ceil(5), h.spare.as_ptr());
            let had_spare = !h.spare.is_empty();
            h.record_frame(&nes);
            if h.next_seq.div_ceil(5) > anchors {
                last = h.anchors.back().expect("just taken").blob.as_ptr();
                reused += u32::from(had_spare && last == spare);
            }
            nes.run_frame();
        }
        assert!(!last.is_null());
        assert!(reused >= 8, "{reused} of 12 anchors allocated nothing");
        let blob = &h.anchors.back().expect("there").blob;
        assert!(blob.len() + 60_000 < nes.snapshot().len());
        nes.restore(blob)
            .expect("an anchor is a state to start from");
    }

    #[test]
    fn exported_clip_replays_bit_identically() {
        let bytes = rom("assorted/flowing_palette.nes");
        let mut nes = Nes::from_rom(&bytes).expect("rom parses");
        let mut hv = HistoryViewer::new(10_000, 10);

        // Record 60 forward frames with deterministic pseudo-input.
        for f in 0..60u64 {
            nes.set_buttons(0, buttons_for(f));
            hv.record_frame(&nes);
            nes.run_frame();
        }
        let live_fb = nes.framebuffer().to_vec();
        let live_cycle = nes.cycle();

        // Export the trailing ~0.5 s (30 frames @ 60 fps). The clip starts at
        // the nearest anchor <= frame (60 - 30) = 30, i.e. frame 30.
        let movie = hv.export_last_seconds(0.5, 60.0).expect("export");
        assert!(matches!(movie.start, StartPoint::SaveState(_)));
        // The clip runs from the anchor frame (<= 30) through frame 59.
        assert!(
            movie.len() >= 30,
            "clip covers at least the requested window"
        );

        // Round-trip the bytes too (the `.rnm` an export writes).
        let rnm = movie.serialize();
        let movie = Movie::deserialize(&rnm).expect("rnm round-trips");

        // Replay the clip on a fresh emulator and compare the END state.
        let mut replay = Nes::from_rom(&bytes).expect("rom parses");
        movie.seek_to_start(&mut replay).expect("seek to start");
        let mut player = MoviePlayer::new(&movie);
        while player.apply_next(&mut replay) {
            replay.run_frame();
        }
        assert_eq!(
            replay.cycle(),
            live_cycle,
            "replay end cycle must match live"
        );
        assert_eq!(
            replay.framebuffer(),
            live_fb.as_slice(),
            "replayed clip end framebuffer must be bit-identical to the live session"
        );
    }

    /// v2.9.8 (`CodeRabbit` on the review slice #581) — an export never runs
    /// frames under options other than the ones it records. A movie carries
    /// one set of options; an export that spanned a mid-session change
    /// replayed the frames after it under the anchor's options. The change
    /// now forces an anchor on its own frame, and an export ends there.
    #[test]
    fn an_export_stops_at_an_options_change() {
        let bytes = rom("assorted/flowing_palette.nes");
        let mut nes = Nes::from_rom(&bytes).expect("rom parses");
        // An anchor period far longer than the run: only the change can
        // place the boundary on the right frame.
        let mut hv = HistoryViewer::new(10_000, 1_000);
        for f in 0..40u64 {
            if f == 25 {
                nes.set_four_score(true);
            }
            nes.set_buttons(0, buttons_for(f));
            hv.record_frame(&nes);
            nes.run_frame();
        }
        let before = hv.export_from(0).expect("export from the start");
        assert!(!before.options.four_score, "the start's options");
        assert_eq!(before.frames.len(), 25, "the clip ends at the change");
        let after = hv.export_from(30).expect("export after the change");
        assert!(after.options.four_score, "the later clip's options");
        assert_eq!(after.frames.len(), 15, "it starts at the change");
    }

    #[test]
    fn export_empty_is_an_error() {
        let hv = HistoryViewer::default();
        assert_eq!(hv.export_last_seconds(5.0, 60.0), Err(ExportError::Empty));
    }

    #[test]
    fn clear_resets() {
        let bytes = rom("assorted/flowing_palette.nes");
        let mut nes = Nes::from_rom(&bytes).expect("rom parses");
        let mut hv = HistoryViewer::default();
        nes.run_frame();
        hv.record_frame(&nes);
        assert!(!hv.is_empty());
        hv.clear();
        assert!(hv.is_empty());
        assert_eq!(hv.anchor_count(), 0);
    }

    /// v2.9.9 (NF-13) — an export whose window predates the retained input
    /// never starts from an anchor older than the oldest kept input.
    ///
    /// Eviction keeps one anchor older than the oldest retained input (so a
    /// base always exists); `export_from` then paired that anchor's state with
    /// the inputs that survived, skipping the evicted ones, and the clip did
    /// not replay (the re-audit's probe: anchor 60, inputs 70..=369, 12,531
    /// differing bytes). The export now steps forward to the first anchor the
    /// retained input covers.
    #[test]
    fn an_export_never_starts_from_an_anchor_older_than_the_kept_input() {
        let bytes = rom("assorted/flowing_palette.nes");
        let mut nes = Nes::from_rom(&bytes).expect("rom parses");
        let mut hv = HistoryViewer::new(300, 60);
        for f in 0..370u64 {
            nes.set_buttons(0, buttons_for(f));
            hv.record_frame(&nes);
            nes.run_frame();
        }
        let live = nes.framebuffer().to_vec();
        let live_cycle = nes.cycle();
        assert_eq!(hv.frame_span(), Some((70, 369)), "fixture: inputs 70..=369");
        assert_eq!(
            hv.anchor_frames().next(),
            Some(60),
            "fixture: anchor 60 kept"
        );

        let movie = hv.export_from(70).expect("export");
        let mut replay = Nes::from_rom(&bytes).expect("rom parses");
        movie.seek_to_start(&mut replay).expect("seek");
        let mut player = MoviePlayer::new(&movie);
        while player.apply_next(&mut replay) {
            replay.run_frame();
        }
        // The cycle count catches a clip that ends on the wrong frame even
        // where this palette demo's picture happens to repeat.
        assert_eq!(
            replay.cycle(),
            live_cycle,
            "the clip ends on the live frame"
        );
        assert_eq!(
            replay.framebuffer(),
            live.as_slice(),
            "the clip replays the live session"
        );
    }
}
