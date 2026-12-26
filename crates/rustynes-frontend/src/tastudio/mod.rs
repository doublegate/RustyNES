// SPDX-License-Identifier: GPL-3.0-or-later
//
// Provenance: attributed on uncertainty to BizHawk (MIT, the licence its top-level LICENSE gives the BizHawk team's own C# work): the branch type, which its doc names after `TasBranch`; FCEUX is named for a feature only (maintainer's decision, 2026-12-19, ADR 0055). See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the derivation record.

//! `TAStudio` — the piano-roll TAS *editor* (v1.6.0 Workstream A).
//!
//! Where [`crate::movie_ui`] *records* and *plays* a linear `.rnm` movie, the
//! `TAStudio` editor lets you *create* an input file frame-by-frame: edit any
//! frame's input in a grid and the emulator re-seeks to it instantly using a
//! cached save-state history (the [`Greenzone`]). This module is the editor's
//! model + the determinism-critical seek/edit plumbing (Workstream A1); the
//! egui piano-roll grid (A2) and branches/markers/projects (A4) layer on top.
//!
//! The model is the three decoupled structures the reference TAS tools
//! (`BizHawk` `TAStudio`, FCEUX `TASEditor`) use:
//!
//! 1. **Input log** — the movie itself, one [`FrameInput`] per frame.
//! 2. **Greenzone** — the frame-keyed save-state cache ([`Greenzone`]).
//! 3. *(Lag log — per-frame "did the game poll input", surfaced from the core's
//!    `debug-hooks` lag flag; wired in with the grid in A2.)*
//!
//! The load-bearing insight is that **editing input never touches states
//! directly** — it calls [`TasEditor::set_input`], which invalidates the
//! greenzone *after* the edited frame. The greenzone then rebuilds naturally as
//! the user seeks/plays forward (re-emulation). Because the editor drives the
//! exact same deterministic `set_buttons` + `run_frame` path the live emulator
//! uses, a seek re-derives state **bit-identically** to having played there —
//! the determinism contract is unchanged (proven by the seek round-trip test).

mod branches;
mod cost;
mod greenzone;
#[cfg(all(feature = "scripting", not(target_arch = "wasm32")))]
pub mod script;

pub use greenzone::{Greenzone, MAX_FORCED_GREENZONE_FRAMES};

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rustynes_core::{Buttons, FrameInput, Movie, Nes, StartPoint};
use thiserror::Error;

use cost::Cost;

/// Magic prefix of a `.rnmproj` `TAStudio` project file.
pub const RNMPROJ_MAGIC: &[u8; 8] = b"RNMPROJ1";

/// Current `.rnmproj` format version.
///
/// - 1 (v1.6.0): each input log is 3 bytes per frame (P1, P2, expansion).
/// - **2 (v3.5.0, `T-MOVIE-INPUT-STREAM`)**: each input log is
///   `FrameInput::encode_log` as a length-prefixed blob -- the `.rnm` format 7
///   input encoding -- so a project keeps players 3 and 4 and every
///   non-controller input (`FrameInput::extra`: the Zapper, the disk swaps,
///   the Vs. coins ...). Version 1 dropped all of them, so a project saved
///   from a recorded Zapper or FDS movie reloaded into a different run.
///   Version-1 projects still load (players 1 and 2, no extra input):
///   a project is the user's work, and what it holds is still a valid edit.
/// - **3 (v3.8.0, `T-TAS-BRANCH-TREE`)**: each branch also carries its parent
///   and its text, and the project ends with the branch the working timeline
///   descends from (both links are a branch number plus one, `0` for none).
///   Older projects still load: their branches become roots with no text,
///   because nothing in the file says what they were forked from.
pub const RNMPROJ_VERSION: u16 = 3;

/// Errors decoding a `.rnmproj` project file.
#[derive(Debug, Error, PartialEq, Eq)]
#[non_exhaustive]
pub enum RnmProjError {
    /// The blob ran out before a field finished decoding.
    #[error("rnmproj truncated at offset {0}")]
    Truncated(usize),
    /// The magic prefix is not `"RNMPROJ1"`.
    #[error("rnmproj magic mismatch")]
    BadMagic,
    /// The format version is newer than this build understands.
    #[error("rnmproj version {got} not supported (max {max})")]
    UnsupportedVersion {
        /// Version read from the file.
        got: u16,
        /// Highest version this build accepts.
        max: u16,
    },
    /// A UTF-8 marker label was malformed.
    #[error("rnmproj marker label is not valid UTF-8")]
    BadLabel,
    /// v3.5.0 — a version-2 input log failed to decode (its INPUT EVENTS
    /// block, or a truncated record); the message is the core's.
    #[error("rnmproj input log is malformed: {0}")]
    BadInputLog(String),
    /// v3.8.0 (`T-TAS-BRANCH-TREE`) — a branch names a parent that does not
    /// come before it, or the project names a current branch it does not have.
    /// Refused because a parent link that points forward could form a cycle.
    #[error("rnmproj branch link {0} is out of range")]
    BadBranchLink(usize),
    /// v3.8.0 (`T-TAS-BRANCH-TREE`) — a branch's frame is past the end of its
    /// own input. The editor never writes one, and as the cursor it would make
    /// the next recorded frame allocate everything up to it.
    #[error("rnmproj branch {branch} is at frame {frame} of a {length}-frame log")]
    BadBranchFrame {
        /// The branch's number, from 0.
        branch: usize,
        /// The frame it claims.
        frame: usize,
        /// The length of its input log.
        length: usize,
    },
    /// v3.6.1 (`T-TAS-PROJECT-DECODE-BOUND`) — the project's declared frame
    /// and marker counts would decode to more memory than
    /// [`RNMPROJ_DECODE_BUDGET`] allows. Raised from the counts alone, before
    /// the records they describe are decoded.
    #[error("rnmproj would decode to more than {budget} bytes (needs at least {needed})")]
    DecodeBudget {
        /// Bytes the counts read so far would need, decoded.
        needed: u64,
        /// The budget the load was given.
        budget: u64,
    },
}

/// v3.6.1 (`T-TAS-PROJECT-DECODE-BOUND`) — the most memory a `.rnmproj` load
/// may decode into, across the main input log, every branch's input log, every
/// marker and every branch's own struct and state: 1 GiB.
///
/// The file itself is bounded at [`crate::bounded_read::MAX_TAS_PROJECT`]
/// (1 GiB) since v3.5.1, but the file is not what the load allocates. A
/// version-2 frame is a 5-byte record on disk and a whole [`FrameInput`] in
/// memory (players 1-4, the expansion byte and an `Option<ExtraInput>`), and
/// every branch carries its own copy of the log, so a valid file near the
/// bound could decode to several GiB. Every count is charged against this
/// budget BEFORE its records are decoded, so a project whose header claims
/// too much is refused without allocating it ([`rnmproj_decoded_cost_within`],
/// a pre-pass over the whole file). A log's charge includes the decoder's peak:
/// its per-frame `Option<ExtraInput>` vector, live beside the frames, and its
/// event list (`FrameInput::decode_log_cost`).
///
/// At `size_of::<FrameInput>()` per frame the budget holds tens of millions
/// of frames (a 60 fps project of more than a hundred hours, counting every
/// branch), which no real project approaches.
pub const RNMPROJ_DECODE_BUDGET: u64 = 1024 * 1024 * 1024;

// --- `.rnmproj` binary codec helpers ------------------------------------- #

/// Write a length / frame index as a `u32` LE. Frame counts and lengths are far
/// below `u32::MAX` (4 billion frames ≈ years of gameplay) in any real project.
#[allow(clippy::cast_possible_truncation)]
fn write_len(w: &mut Vec<u8>, n: usize) {
    w.extend_from_slice(&(n as u32).to_le_bytes());
}

/// Write a length-prefixed byte blob.
fn write_bytes(w: &mut Vec<u8>, b: &[u8]) {
    write_len(w, b.len());
    w.extend_from_slice(b);
}

/// Write an input log as `.rnmproj` version 2 stores it: the `.rnm` input
/// encoding ([`FrameInput::encode_log`]) as a length-prefixed blob.
fn write_input_log(w: &mut Vec<u8>, log: &[FrameInput]) {
    write_bytes(w, &FrameInput::encode_log(log));
}

/// Write a length-prefixed marker map (`frame` then a length-prefixed label).
fn write_markers(w: &mut Vec<u8>, m: &BTreeMap<usize, String>) {
    write_len(w, m.len());
    for (&frame, label) in m {
        write_len(w, frame);
        write_bytes(w, label.as_bytes());
    }
}

/// Write a branch link: the branch's number plus one, or `0` for none.
fn write_link(w: &mut Vec<u8>, link: Option<usize>) {
    write_len(w, link.map_or(0, |i| i + 1));
}

/// A bounds-checked cursor reader over a `.rnmproj` blob — every read either
/// advances within bounds or returns [`RnmProjError::Truncated`] (never panics).
struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
    /// Decoded bytes the counts read so far commit the load to, and the most
    /// they may ([`RNMPROJ_DECODE_BUDGET`]). Used by the cost pre-pass
    /// (`cost_*`) only; the decoders run after it has passed and charge
    /// nothing.
    cost: Cost,
}

impl<'a> Reader<'a> {
    const fn new(b: &'a [u8], budget: u64) -> Self {
        Self {
            b,
            pos: 0,
            cost: Cost::new(budget),
        }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], RnmProjError> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|&e| e <= self.b.len())
            .ok_or(RnmProjError::Truncated(self.pos))?;
        let s = &self.b[self.pos..end];
        self.pos = end;
        Ok(s)
    }

    fn u16(&mut self) -> Result<u16, RnmProjError> {
        let s = self.take(2)?;
        Ok(u16::from_le_bytes([s[0], s[1]]))
    }

    fn len(&mut self) -> Result<usize, RnmProjError> {
        let s = self.take(4)?;
        Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize)
    }

    fn bytes(&mut self) -> Result<Vec<u8>, RnmProjError> {
        let n = self.len()?;
        Ok(self.take(n)?.to_vec())
    }

    /// Read a branch link ([`write_link`]), refusing one that does not name a
    /// branch below `limit`.
    fn link(&mut self, limit: usize) -> Result<Option<usize>, RnmProjError> {
        match self.len()?.checked_sub(1) {
            Some(i) if i >= limit => Err(RnmProjError::BadBranchLink(i)),
            link => Ok(link),
        }
    }

    /// Bytes not yet consumed. Used to bound `with_capacity` against an
    /// untrusted length field: each list element consumes at least one byte, so
    /// capacity can never usefully exceed this — preventing an OOM/DoS from a
    /// corrupt or hand-edited `.rnmproj`.
    const fn remaining(&self) -> usize {
        self.b.len() - self.pos
    }

    /// Read an input log in the file's `version` encoding. Its cost was
    /// charged by [`Self::cost_input_log`] in the pre-pass; a version-2 log is
    /// decoded from the borrowed slice, never copied first.
    fn input_log(&mut self, version: u16) -> Result<Vec<FrameInput>, RnmProjError> {
        if version >= 2 {
            let n = self.len()?;
            let blob = self.take(n)?;
            return FrameInput::decode_log(blob)
                .map_err(|e| RnmProjError::BadInputLog(e.to_string()));
        }
        let n = self.len()?;
        // Each frame is 3 bytes; never pre-allocate beyond what the blob holds.
        let mut v = Vec::with_capacity(n.min(self.remaining() / 3));
        for _ in 0..n {
            let s = self.take(3)?;
            // Version 1 kept its own 3-byte, two-player record; `FrameInput`
            // is `#[non_exhaustive]` since v2.9.8, so it is built, then
            // edited. Such a frame carries no extra input (`extra: None`).
            let mut f = FrameInput::new(
                Buttons::from_bits_truncate(s[0]),
                Buttons::from_bits_truncate(s[1]),
            );
            f.expansion = s[2];
            v.push(f);
        }
        Ok(v)
    }

    fn markers(&mut self) -> Result<BTreeMap<usize, String>, RnmProjError> {
        let n = self.len()?;
        let mut m = BTreeMap::new();
        for _ in 0..n {
            let frame = self.len()?;
            let label = String::from_utf8(self.bytes()?).map_err(|_| RnmProjError::BadLabel)?;
            m.insert(frame, label);
        }
        Ok(m)
    }

    // --- The cost pre-pass (v3.6.1, `T-TAS-PROJECT-DECODE-BOUND`). These walk
    // the same layout as the decoders above, charging what each piece will
    // need decoded and allocating nothing, so a refusal costs no memory. --- #

    /// Charge one input log: a version-2 log's own counts through the core's
    /// [`FrameInput::decode_log_cost`] (its frames, the decoder's per-frame
    /// `Option<ExtraInput>` vector, its event list), a version-1 log's frames.
    fn cost_input_log(&mut self, version: u16) -> Result<(), RnmProjError> {
        let n = self.len()?;
        if version >= 2 {
            let blob = self.take(n)?;
            return self.cost.charge(FrameInput::decode_log_cost(blob), 1);
        }
        self.cost.charge(n as u64, size_of::<FrameInput>() as u64)?;
        let records = n.checked_mul(3).ok_or(RnmProjError::Truncated(self.pos))?;
        self.take(records).map(|_| ())
    }

    /// Charge one marker map: each entry's map key and `String`, then its
    /// label's bytes.
    fn cost_markers(&mut self) -> Result<(), RnmProjError> {
        let n = self.len()?;
        self.cost.markers(n)?;
        for _ in 0..n {
            let _frame = self.len()?;
            let len = self.len()?;
            // Charged before the slice, so an oversized declared label is
            // refused for the budget rather than as truncated.
            self.cost.bytes(len)?;
            self.take(len)?;
        }
        Ok(())
    }

    /// Walk a whole `.rnmproj` and return what it decodes to: every input log,
    /// every marker map, each branch's own struct and its state bytes.
    fn cost_project(&mut self) -> Result<u64, RnmProjError> {
        if self.take(8)? != RNMPROJ_MAGIC {
            return Err(RnmProjError::BadMagic);
        }
        let version = self.u16()?;
        if version > RNMPROJ_VERSION {
            return Err(RnmProjError::UnsupportedVersion {
                got: version,
                max: RNMPROJ_VERSION,
            });
        }
        self.cost_input_log(version)?;
        self.cost_markers()?;
        let branches = self.len()?;
        self.cost.branches(branches)?;
        for _ in 0..branches {
            let _frame = self.len()?;
            self.cost_input_log(version)?;
            self.cost_markers()?;
            let state = self.len()?;
            self.cost.bytes(state)?;
            self.take(state)?;
            if version >= 3 {
                let _parent = self.len()?;
                let text = self.len()?;
                self.cost.bytes(text)?;
                self.take(text)?;
            }
        }
        if version >= 3 {
            let _current = self.link(branches)?;
        }
        Ok(self.cost.charged())
    }
}

/// v3.6.1 (`T-TAS-PROJECT-DECODE-BOUND`) — what loading `bytes` would decode
/// to, refused once it passes `budget`.
///
/// Computed from the declared counts and lengths alone (nothing is decoded or
/// allocated). The load runs it before
/// decoding anything, and the desktop app runs it on a project before saving
/// it, so a project the loader would refuse is never written.
///
/// # Errors
///
/// [`RnmProjError::DecodeBudget`] past `budget`; the structural errors
/// ([`RnmProjError::BadMagic`], a too-new version, `Truncated`) where the
/// walk cannot continue.
pub fn rnmproj_decoded_cost_within(bytes: &[u8], budget: u64) -> Result<u64, RnmProjError> {
    Reader::new(bytes, budget).cost_project()
}

/// A value no editor of this process has had: see
/// [`TasEditor::branch_numbering`]. Never part of a project or of any state.
fn next_numbering() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Default greenzone byte budget (256 MiB) — generous for desktop TAS work
/// while bounded. Tunable by the frontend; the eviction policy keeps the
/// cursor neighbourhood dense within whatever budget is set.
pub const DEFAULT_GREENZONE_BUDGET: usize = 256 * 1024 * 1024;

/// Default keyframe spacing while seeking/playing: store a save-state every N
/// frames so any later seek only re-emulates at most N-1 frames forward.
pub const DEFAULT_CAPTURE_INTERVAL: usize = 60;

/// A forkable timeline (`BizHawk` `TasBranch` / FCEUX "Bookmark").
///
/// A complete snapshot of the project at the moment it was forked — the input
/// log, the markers, the cursor frame, and the emulator save-state there.
/// Loading a branch restores all of them. (A framebuffer thumbnail is a
/// frontend concern, added when the grid lands.)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    /// The frame the branch was forked at (the cursor at save time).
    pub frame: usize,
    /// The full input log at fork time. Shared, so forking, loading and
    /// showing a branch to a script copy a pointer rather than the log.
    pub input_log: Arc<Vec<FrameInput>>,
    /// The markers at fork time.
    pub markers: BTreeMap<usize, String>,
    /// The emulator save-state at [`Self::frame`], or empty when it has to be
    /// re-derived: a merge into this branch changed the input before that
    /// frame, so loading the branch replays to it
    /// ([`TasEditor::merge_timelines`]).
    pub state: Vec<u8>,
    /// The branch this one was forked from, or `None` for a root. Always a
    /// lower number than this branch's own: a branch is appended after its
    /// parent and deletion keeps the order, so the links cannot form a cycle.
    pub parent: Option<usize>,
    /// The branch's annotation.
    pub text: String,
}

/// v3.8.2 (`T-LUA-TAS-EVENTS`) — what a script's `tastudio` event callbacks are
/// told, whoever caused it: an edit in the piano roll, a merge, a script.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct TasEvents {
    /// The frame after the earliest edit since the first that made a cached state
    /// stale: from there on, states are run again.
    pub invalidated: Option<usize>,
    /// The branches loaded, in order, by the numbers they have now: one deleted since is
    /// not among them.
    pub loaded: Vec<usize>,
}

/// The `TAStudio` editor model: an editable input log over a frame-keyed
/// save-state greenzone, with deterministic seek + edit-invalidation.
pub struct TasEditor {
    /// What happened since [`Self::take_events`] was last asked; nothing while nobody
    /// listens ([`Self::listen`]).
    events: TasEvents,
    /// The script that is there to be told: a number of its own for each that was loaded.
    listener: Option<u32>,
    /// The editable movie — one input per frame, index = frame number. Shared
    /// with the branches and the script snapshot; an edit copies it only while
    /// one of those still holds it ([`Self::log_mut`]).
    input_log: Arc<Vec<FrameInput>>,
    /// Frame-keyed save-state cache enabling instant seeking.
    greenzone: Greenzone,
    /// Current edit/playback position (frame index, `0..=len`).
    cursor: usize,
    /// Keyframe spacing captured while seeking/stepping forward.
    capture_interval: usize,
    /// The lag log — the third `TAStudio` structure. `lag_log[f] == true` means
    /// frame `f` was a *lag frame*: the running program polled no controller
    /// port that frame (derived from the core's `debug-hooks` poll flag, which
    /// the frontend always has on). Re-derived on re-emulation; truncated past
    /// an edit, exactly like the greenzone. Sparse: only frames actually played
    /// have an entry, so `lag_at` returns `None` for not-yet-emulated frames.
    lag_log: Vec<bool>,
    /// Named frame labels (the piano-roll's marker rows), keyed by frame. Each
    /// marked frame is also pinned as a greenzone anchor so jumping to it is
    /// instant. Markers shift with their frames on insert / delete.
    markers: BTreeMap<usize, String>,
    /// Saved forkable timelines (A4). Each is a full project snapshot the user
    /// can branch off and return to.
    branches: Vec<Branch>,
    /// The branch the working timeline descends from: the last one created,
    /// saved or loaded. It becomes the next branch's parent.
    current_branch: Option<usize>,
    /// Different whenever a branch number may have come to name another branch:
    /// see [`Self::branch_numbering`].
    branch_numbering: u64,
    /// Monotonic edit counter bumped on every mutation that changes a field a
    /// [`crate::app`]-built `TasSnapshot` reads (input log, lag log, greenzone,
    /// cursor, markers, branches). The script-host snapshot push reads it via
    /// [`Self::revision`] to skip the per-frame clone of the whole editor when
    /// nothing changed (an idle `TAStudio` costs no allocation).
    revision: u64,
    /// TAS re-record tally — bumped once per *input-log* edit (set / insert /
    /// delete a frame's input), the value `.fm2` / `.bk2` exports surface as the
    /// `rerecordCount` header (via [`Self::to_movie`]). Distinct from `revision`,
    /// which also bumps on lag-log / cursor / marker / branch churn. Saturates at
    /// `u32::MAX` (4 billion re-records is not a real session).
    rerecord_count: u32,
    /// v2.9.8 — the emulation options the frame-0 state was built under,
    /// captured with it. Every cached state descends from frame 0, so these
    /// (not the console's options at export time, which the player may have
    /// changed since) are what [`Self::to_movie`] records.
    ///
    /// v2.9.9 (NF-14): and what every re-emulated frame runs under
    /// ([`Self::hold_start_options`]), as movie playback holds a movie's. A
    /// save state carries no configuration, so before this a cheat or a
    /// Settings change made while the editor was open reached every later
    /// seek: the greenzone showed one run and the export replayed another.
    start_options: rustynes_core::HardwareOptions,
}

impl TasEditor {
    /// Create an editor over an empty input log. `nes` must already be at the
    /// project's start state (typically a fresh [`Nes::power_cycle`]); its
    /// snapshot is pinned as the frame-0 anchor so seeks always have a base.
    #[must_use]
    pub fn new(nes: &Nes, budget_bytes: usize, capture_interval: usize) -> Self {
        let mut greenzone = Greenzone::new(budget_bytes);
        greenzone.add_anchor(0);
        greenzone.store(0, nes.snapshot(), 0);
        Self {
            events: TasEvents::default(),
            listener: None,
            input_log: Arc::default(),
            greenzone,
            cursor: 0,
            capture_interval: capture_interval.max(1),
            lag_log: Vec::new(),
            markers: BTreeMap::new(),
            branches: Vec::new(),
            current_branch: None,
            branch_numbering: next_numbering(),
            revision: 0,
            rerecord_count: 0,
            start_options: rustynes_core::HardwareOptions::capture(nes),
        }
    }

    /// v2.9.0 NF-10 — bring `nes` to the power-on state every
    /// [`StartPoint::PowerOn`] movie starts from
    /// ([`rustynes_core::power_on_for_movie`]) and anchor a new editor on it.
    ///
    /// What the app opens `TAStudio` with. [`Self::new`] anchors on whatever
    /// state it is handed, and [`Self::to_movie`] always exports a power-on
    /// movie, so anchoring on a game in progress -- which the app did until
    /// v2.9.0 -- exported a movie that could not replay what was edited. The
    /// cost is that opening the panel restarts the game (maintainer decision,
    /// 2026-09-26).
    #[must_use]
    pub fn new_from_power_on(nes: &mut Nes, budget_bytes: usize, capture_interval: usize) -> Self {
        rustynes_core::power_on_for_movie(nes);
        Self::new(nes, budget_bytes, capture_interval)
    }

    /// v2.9.9 (NF-14) — put the frame-0 options back on `nes` before it
    /// re-emulates: the knobs the app or the Cheats panel may have changed
    /// since the editor opened (Game Genie codes, mirroring override, Vs.
    /// settings, console model, ...). `apply_live` sets only what differs and
    /// never writes RAM, so a clean console costs a handful of comparisons.
    /// The codes were valid when captured from this machine, so it cannot fail.
    fn hold_start_options(&self, nes: &mut Nes) {
        let held = self.start_options.apply_live(nes);
        debug_assert!(held.is_ok(), "frame-0 options re-apply");
    }

    /// Bump the TAS re-record tally (saturating). Called by each input-log edit.
    const fn bump_rerecord(&mut self) {
        self.rerecord_count = self.rerecord_count.saturating_add(1);
    }

    /// The current TAS re-record count (input edits so far). Surfaced in the
    /// `.fm2` / `.bk2` `rerecordCount` header via [`Self::to_movie`].
    #[must_use]
    pub const fn rerecord_count(&self) -> u32 {
        self.rerecord_count
    }

    /// Seed the re-record tally from a loaded movie (so editing an imported
    /// `.fm2` / `.bk2` / `.rnm` continues counting from its recorded value).
    pub const fn set_rerecord_count(&mut self, count: u32) {
        self.rerecord_count = count;
    }

    /// Bump the snapshot-relevant edit counter (see [`Self::revision`]). Called
    /// by every mutation a host-built `TasSnapshot` would observe.
    const fn bump(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    /// The current edit revision — a monotonic counter the host compares
    /// frame-to-frame to decide whether to rebuild the (cloned) script snapshot.
    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Record frame `f`'s lag verdict from the core's poll flag (called right
    /// after `nes.run_frame()`). The frontend always builds the core with
    /// `debug-hooks`, so the flag is available unconditionally.
    fn record_lag(&mut self, f: usize, nes: &Nes) {
        if f >= self.lag_log.len() {
            self.lag_log.resize(f + 1, false);
        }
        self.lag_log[f] = !nes.was_input_polled_this_frame();
        self.bump();
    }

    /// Create an editor seeded from an existing input log (e.g. a loaded `.rnm`
    /// / imported `.fm2`). `nes` must be at the start state (frame 0).
    #[must_use]
    pub fn from_inputs(
        nes: &Nes,
        inputs: Vec<FrameInput>,
        budget_bytes: usize,
        capture_interval: usize,
    ) -> Self {
        let mut editor = Self::new(nes, budget_bytes, capture_interval);
        editor.input_log = Arc::new(inputs);
        editor.bump();
        editor
    }

    /// Number of frames in the input log.
    #[must_use]
    pub fn len(&self) -> usize {
        self.input_log.len()
    }

    /// The input log for editing, copied first if a branch or the script
    /// snapshot still shares it.
    fn log_mut(&mut self) -> &mut Vec<FrameInput> {
        Arc::make_mut(&mut self.input_log)
    }

    /// `true` if the input log is empty.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.input_log.is_empty()
    }

    /// The current edit/playback frame position.
    #[must_use]
    pub const fn cursor(&self) -> usize {
        self.cursor
    }

    /// The input recorded at `frame`, or `None` past the end of the log.
    #[must_use]
    pub fn input_at(&self, frame: usize) -> Option<FrameInput> {
        self.input_log.get(frame).copied()
    }

    /// v1.8.9 — extract a `len`-frame input macro starting at `from` (frames past
    /// the end of the log read as empty), for the input-macro / pattern bank.
    #[must_use]
    pub fn extract_macro(&self, from: usize, len: usize) -> Vec<FrameInput> {
        (0..len)
            .map(|i| self.input_at(from.saturating_add(i)).unwrap_or_default())
            .collect()
    }

    /// v1.8.9 — stamp an input-macro pattern into the log starting at `start`
    /// (one [`Self::set_input`] per frame; each changed frame counts as a
    /// re-record). Returns the number of frames written.
    ///
    /// v3.5.0 — a macro frame that carries no non-controller input (every
    /// macro the bank stores: it keeps buttons only) keeps the target frame's
    /// [`FrameInput::extra`], so stamping a button pattern over a recorded
    /// Zapper or FDS run does not drop its aim or its disk swaps.
    pub fn stamp_macro(&mut self, start: usize, frames: &[FrameInput]) -> usize {
        for (i, f) in frames.iter().enumerate() {
            let at = start.saturating_add(i);
            let mut f = *f;
            if f.extra.is_none() {
                f.extra = self.input_at(at).and_then(|t| t.extra);
            }
            self.set_input(at, f);
        }
        frames.len()
    }

    /// Borrow the full input log (for export / the piano-roll grid).
    #[must_use]
    pub fn input_log(&self) -> &[FrameInput] {
        &self.input_log
    }

    /// Build a portable [`Movie`] from the current input log, carrying the TAS
    /// [`Self::rerecord_count`] into the movie (and thus the `.fm2` / `.bk2`
    /// `rerecordCount` header on export). `TAStudio` projects always replay from
    /// power-on; the region, ROM identity and cartridge board come from the
    /// running console `nes`, and the emulation options from the frame-0
    /// state the editor was built on (v2.9.8; see `start_options`).
    #[must_use]
    pub fn to_movie(&self, nes: &Nes) -> Movie {
        // No attestation (`Movie::new` leaves it `None`): a TAStudio export is
        // an EDITED input stream, so there is no single continuous run whose
        // output an attestation could honestly describe. Attesting an edited
        // movie would be the one thing this feature must not do.
        let mut movie = Movie::new(
            nes.region(),
            *nes.rom_sha256(),
            self.start_options.clone(),
            Some(rustynes_core::BoardDescription::capture(nes)),
            StartPoint::PowerOn,
            self.input_log.to_vec(),
        );
        movie.rerecord_count = self.rerecord_count;
        movie
    }

    /// The greenzone (for the piano-roll's row colouring / diagnostics).
    #[must_use]
    pub const fn greenzone(&self) -> &Greenzone {
        &self.greenzone
    }

    /// Whether frame `f` was a lag frame (the program polled no controller that
    /// frame), or `None` if `f` has not been emulated yet. The piano-roll uses
    /// this to shade lag rows.
    #[must_use]
    pub fn lag_at(&self, f: usize) -> Option<bool> {
        self.lag_log.get(f).copied()
    }

    /// Number of lag frames recorded so far (the classic TAS lag count).
    #[must_use]
    pub fn lag_count(&self) -> usize {
        self.lag_log.iter().filter(|&&l| l).count()
    }

    /// Set (or rename) a named marker at `frame`, pinning it as a greenzone
    /// anchor so navigating back to it stays instant.
    pub fn set_marker(&mut self, frame: usize, label: impl Into<String>) {
        self.markers.insert(frame, label.into());
        self.greenzone.add_anchor(frame);
        self.bump();
    }

    /// Remove the marker at `frame` (dropping its greenzone anchor unless it is
    /// frame 0, which is always anchored). No-op if `frame` is unmarked.
    pub fn remove_marker(&mut self, frame: usize) {
        if self.markers.remove(&frame).is_some() {
            self.greenzone.remove_anchor(frame);
            self.bump();
        }
    }

    /// The marker label at `frame`, if any.
    #[must_use]
    pub fn marker_at(&self, frame: usize) -> Option<&str> {
        self.markers.get(&frame).map(String::as_str)
    }

    /// All markers in ascending frame order, as `(frame, label)`.
    pub fn markers(&self) -> impl Iterator<Item = (usize, &str)> + '_ {
        self.markers.iter().map(|(&f, l)| (f, l.as_str()))
    }

    /// The nearest marked frame strictly after `from` ("next marker" nav).
    #[must_use]
    pub fn next_marker(&self, from: usize) -> Option<usize> {
        self.markers
            .range(from.saturating_add(1)..)
            .next()
            .map(|(&f, _)| f)
    }

    /// The nearest marked frame strictly before `from` ("prev marker" nav).
    #[must_use]
    pub fn prev_marker(&self, from: usize) -> Option<usize> {
        self.markers.range(..from).next_back().map(|(&f, _)| f)
    }

    /// Rebuild the marker map after a frame insert / delete at `at`: every
    /// marker at-or-after the edit shifts by `delta` (+1 insert, -1 delete) and
    /// re-pins its greenzone anchor. A delete removes the marker landing on the
    /// deleted frame. Stale anchors past the edit are harmless (the greenzone is
    /// invalidated from the edit point anyway).
    fn shift_markers(&mut self, at: usize, delta: isize) {
        let old = std::mem::take(&mut self.markers);
        // Rebuild the anchor set from scratch so the shifted-away frames' stale
        // anchors don't accumulate in the greenzone.
        self.greenzone.clear_non_default_anchors();
        for (frame, label) in old {
            let new_frame = if frame < at {
                frame
            } else if delta < 0 && frame == at {
                continue; // marker on the deleted frame is dropped
            } else {
                frame.wrapping_add_signed(delta)
            };
            self.markers.insert(new_frame, label);
            self.greenzone.add_anchor(new_frame);
        }
    }

    /// Fork a new branch from the current state: snapshot the input log,
    /// markers, cursor, and `nes`'s save-state into a stored [`Branch`].
    /// Returns the new branch's index.
    ///
    /// The console is brought to the cursor first. It may be elsewhere: paused
    /// frame advance moves it and not the cursor, and a batch of edits leaves it
    /// to be re-derived. A state saved from anywhere else would be another
    /// frame's under this one's number.
    ///
    /// v3.8.0: the new branch is a child of the current one, and becomes the
    /// current one.
    pub fn create_branch(&mut self, nes: &mut Nes) -> usize {
        let state = self.state_at_cursor(nes);
        self.fork_at_cursor(state)
    }

    /// Bring `nes` to the cursor, pending edits included, and take its state.
    fn state_at_cursor(&mut self, nes: &mut Nes) -> Vec<u8> {
        self.seek(nes, self.cursor);
        nes.snapshot()
    }

    /// [`Self::create_branch`] with the state [`Self::state_at_cursor`] took.
    fn fork_at_cursor(&mut self, state: Vec<u8>) -> usize {
        self.branches.push(Branch {
            frame: self.cursor,
            input_log: Arc::clone(&self.input_log),
            markers: self.markers.clone(),
            state,
            parent: self.current_branch,
            text: String::new(),
        });
        self.current_branch = Some(self.branches.len() - 1);
        self.bump();
        self.branches.len() - 1
    }

    /// Number of saved branches.
    #[must_use]
    pub const fn branch_count(&self) -> usize {
        self.branches.len()
    }

    /// Borrow branch `idx`, if it exists.
    #[must_use]
    pub fn branch(&self, idx: usize) -> Option<&Branch> {
        self.branches.get(idx)
    }

    /// Delete branch `idx` (later branches shift down by one). No-op if absent.
    ///
    /// v3.8.0: its children move up to its own parent, so deleting a branch
    /// never deletes another.
    pub fn delete_branch(&mut self, idx: usize) {
        if idx >= self.branches.len() {
            return;
        }
        let gone = self.branches.remove(idx);
        // The deleted branch's parent is a lower number, so it has not moved.
        let relink = |link: Option<usize>| match link {
            Some(i) if i == idx => gone.parent,
            Some(i) if i > idx => Some(i - 1),
            link => link,
        };
        for b in &mut self.branches {
            b.parent = relink(b.parent);
        }
        self.current_branch = relink(self.current_branch);
        self.events.loaded.retain(|&i| i != idx);
        for i in &mut self.events.loaded {
            *i -= usize::from(*i > idx);
        }
        self.branch_numbering = next_numbering();
        self.bump();
    }

    /// Load branch `idx`: restore its input log, markers, cursor, and emulator
    /// save-state. The greenzone is reset to the durable frame-0 anchor (the
    /// power-on state is input-independent) plus the branch's own state pinned
    /// at its frame, so seeking within the branch stays cheap; the lag log is
    /// dropped past the branch frame (re-derived on replay). Returns `false`
    /// (leaving `nes` untouched) if `idx` is out of range or the state is
    /// malformed. A branch whose state a merge dropped is replayed from frame 0
    /// to its frame instead.
    pub fn load_branch(&mut self, idx: usize, nes: &mut Nes) -> bool {
        let Some(b) = self.branches.get(idx).cloned() else {
            return false;
        };
        let replay = b.state.is_empty();
        if !replay && nes.restore(&b.state).is_err() {
            return false;
        }
        if self.listener.is_some() {
            self.events.loaded.push(idx);
        }
        self.current_branch = Some(idx);
        self.input_log = b.input_log;
        self.markers = b.markers;
        self.cursor = b.frame;
        // Keep frame 0 (power-on, input-independent), drop the rest + every
        // stale marker anchor, then pin the branch state at its frame.
        self.greenzone.clear_non_default_anchors();
        self.invalidate_after(0);
        if !replay {
            self.greenzone.store(b.frame, b.state, b.frame);
        }
        self.lag_log.truncate(b.frame.min(self.lag_log.len()));
        // Re-anchor the branch's markers (collect first to avoid borrowing self
        // across the mutable greenzone call).
        let marker_frames: Vec<usize> = self.markers.keys().copied().collect();
        for f in marker_frames {
            self.greenzone.add_anchor(f);
        }
        if replay {
            self.seek(nes, b.frame);
        }
        self.bump();
        true
    }

    /// Serialize the project — input log + markers + branches — to a `.rnmproj`
    /// byte blob. Deterministic (identical project ⇒ identical bytes). The
    /// greenzone and lag log are NOT serialized; they re-derive on load + seek.
    #[must_use]
    pub fn to_rnmproj(&self) -> Vec<u8> {
        let mut w = Vec::new();
        w.extend_from_slice(RNMPROJ_MAGIC);
        w.extend_from_slice(&RNMPROJ_VERSION.to_le_bytes());
        write_input_log(&mut w, &self.input_log);
        write_markers(&mut w, &self.markers);
        write_len(&mut w, self.branches.len());
        for b in &self.branches {
            write_len(&mut w, b.frame);
            write_input_log(&mut w, &b.input_log);
            write_markers(&mut w, &b.markers);
            write_bytes(&mut w, &b.state);
            write_link(&mut w, b.parent);
            write_bytes(&mut w, b.text.as_bytes());
        }
        write_link(&mut w, self.current_branch);
        w
    }

    /// Load a `.rnmproj` blob: replace the input log / markers / branches, reset
    /// the greenzone to the durable frame-0 anchor (the power-on state set at
    /// construction stays valid — it is ROM-derived) + re-anchor the loaded
    /// markers, clear the lag log, and reset the cursor. The caller seeks to
    /// re-warm. On a malformed blob returns `Err` WITHOUT mutating the editor.
    ///
    /// # Errors
    /// [`RnmProjError`] for a bad magic, a too-new version, a truncated blob,
    /// a non-UTF-8 marker label, or (v3.6.1) counts that would decode past
    /// [`RNMPROJ_DECODE_BUDGET`] ([`RnmProjError::DecodeBudget`]).
    pub fn load_rnmproj(&mut self, bytes: &[u8]) -> Result<(), RnmProjError> {
        self.load_rnmproj_within(bytes, RNMPROJ_DECODE_BUDGET)
    }

    /// [`Self::load_rnmproj`] against an explicit decode budget (the tests use
    /// a small one to reach the refusal without gigabyte fixtures).
    fn load_rnmproj_within(&mut self, bytes: &[u8], budget: u64) -> Result<(), RnmProjError> {
        // The cost pre-pass first: a project past the budget is refused
        // before anything is decoded or reserved.
        rnmproj_decoded_cost_within(bytes, budget)?;
        let mut r = Reader::new(bytes, budget);
        if r.take(8)? != RNMPROJ_MAGIC {
            return Err(RnmProjError::BadMagic);
        }
        let version = r.u16()?;
        if version > RNMPROJ_VERSION {
            return Err(RnmProjError::UnsupportedVersion {
                got: version,
                max: RNMPROJ_VERSION,
            });
        }
        let input_log = r.input_log(version)?;
        let markers = r.markers()?;
        let branch_count = r.len()?;
        // Bound the pre-allocation against the blob size (each branch needs at
        // least 4 length/frame u32s = 16 bytes); guards against an OOM from a
        // corrupt/hand-edited branch count.
        let mut branches = Vec::with_capacity(branch_count.min(r.remaining() / 16));
        for idx in 0..branch_count {
            let frame = r.len()?;
            let b_input = r.input_log(version)?;
            if frame > b_input.len() {
                return Err(RnmProjError::BadBranchFrame {
                    branch: idx,
                    frame,
                    length: b_input.len(),
                });
            }
            let b_markers = r.markers()?;
            let state = r.bytes()?;
            let (parent, text) = if version >= 3 {
                let parent = r.link(idx)?;
                let text = String::from_utf8(r.bytes()?).map_err(|_| RnmProjError::BadLabel)?;
                (parent, text)
            } else {
                (None, String::new())
            };
            branches.push(Branch {
                frame,
                input_log: Arc::new(b_input),
                markers: b_markers,
                state,
                parent,
                text,
            });
        }
        let current_branch = if version >= 3 {
            r.link(branches.len())?
        } else {
            None
        };
        // Commit only after a fully-successful parse (no partial mutation).
        self.input_log = Arc::new(input_log);
        self.markers = markers;
        self.branches = branches;
        self.current_branch = current_branch;
        // Those were the other project's.
        self.events.loaded.clear();
        self.branch_numbering = next_numbering();
        // Drop stale marker anchors before re-pinning the loaded set.
        self.greenzone.clear_non_default_anchors();
        self.invalidate_after(0);
        let marker_frames: Vec<usize> = self.markers.keys().copied().collect();
        for f in marker_frames {
            self.greenzone.add_anchor(f);
        }
        self.lag_log.clear();
        self.cursor = 0;
        self.bump();
        Ok(())
    }

    /// Drop the cached states after `frame`, noting it if there were any. An edit
    /// before one already noted counts although nothing is left for it to drop, or the
    /// frame told would depend on the order of the edits.
    fn invalidate_after(&mut self, frame: usize) {
        let cached = self.greenzone.len();
        self.greenzone.invalidate_after(frame);
        let noted = &mut self.events.invalidated;
        if self.listener.is_some() && (self.greenzone.len() < cached || noted.is_some()) {
            let first = frame.saturating_add(1);
            *noted = Some(noted.map_or(first, |known| known.min(first)));
        }
    }

    /// Say which script is there to be told what happens, if one is. While none is, nothing
    /// is kept, and what was kept for another is dropped: a script is not told of what was
    /// before it.
    pub fn listen(&mut self, listener: Option<u32>) {
        if self.listener != listener {
            self.listener = listener;
            self.events = TasEvents::default();
        }
    }

    /// What happened since the last call.
    pub fn take_events(&mut self) -> TasEvents {
        core::mem::take(&mut self.events)
    }

    /// Set the input at `frame`, growing the log with default (no-button)
    /// frames if the edit is past the current end. Invalidates the greenzone
    /// after `frame` — every cached state downstream of the edit is now stale
    /// and will be rebuilt on the next seek. Returns `true` if the stored input
    /// actually changed (so the caller can skip a redundant re-seek).
    pub fn set_input(&mut self, frame: usize, input: FrameInput) -> bool {
        // A frame the log did not have is a change even when it is blank: the
        // log is longer.
        if self.input_log.get(frame) == Some(&input) {
            return false;
        }
        if frame >= self.input_log.len() {
            self.log_mut().resize(frame + 1, FrameInput::default());
        }
        self.log_mut()[frame] = input;
        // The state *before* `frame` is unaffected; the state after applying
        // `frame`'s input (keyframe `frame+1` onward) is stale. Frame `frame`'s
        // own lag verdict can change (different input -> different execution),
        // so drop the lag log from `frame` onward too.
        self.invalidate_after(frame);
        self.lag_log.truncate(frame);
        self.bump();
        self.bump_rerecord();
        true
    }

    /// Insert a blank frame at `frame`, shifting later inputs down by one.
    /// Invalidates the greenzone from the insertion point.
    pub fn insert_frame(&mut self, frame: usize) {
        let at = frame.min(self.input_log.len());
        self.log_mut().insert(at, FrameInput::default());
        self.invalidate_after(at.saturating_sub(1));
        self.lag_log.truncate(at);
        self.shift_markers(at, 1);
        self.bump();
        self.bump_rerecord();
    }

    /// Delete the frame at `frame`, shifting later inputs up by one. No-op past
    /// the end. Invalidates the greenzone from the deletion point.
    pub fn delete_frame(&mut self, frame: usize) {
        if frame < self.input_log.len() {
            self.log_mut().remove(frame);
            self.invalidate_after(frame.saturating_sub(1));
            self.lag_log.truncate(frame);
            self.shift_markers(frame, -1);
            self.cursor = self.cursor.min(self.input_log.len());
            self.bump();
            self.bump_rerecord();
        }
    }

    /// Deterministically seek `nes` to `target` (clamped to the log length).
    /// Restores the nearest cached state at or before `target`, then replays
    /// the input log forward to `target`, capturing keyframes every
    /// `capture_interval` frames along the way. Post-seek state is
    /// **bit-identical** to having played linearly to `target` (it drives the
    /// same `set_buttons` + `run_frame` path). `target == len` seeks to the end.
    ///
    /// O(distance to the nearest keyframe) frames of emulation — at most
    /// `capture_interval - 1` once the neighbourhood is warm.
    pub fn seek(&mut self, nes: &mut Nes, target: usize) {
        let target = target.min(self.input_log.len());
        let start = if let Some((frame, bytes)) = self.greenzone.nearest_at_or_before(target) {
            // The frame-0 anchor is always present, so this branch is the
            // normal path. A malformed blob would be a logic bug, not user
            // input, so surface it loudly. The greenzone now decompresses the
            // state losslessly (v1.7.0 D2) and hands back an owned blob.
            nes.restore(&bytes)
                .expect("greenzone holds only states this build produced");
            frame
        } else {
            // Defensive: no cached base (shouldn't happen — frame 0 is
            // anchored at construction). Fall back to a power-cycle.
            nes.power_cycle();
            0
        };
        // v2.9.9 (NF-14) — the frames below run under the frame-0 options.
        self.hold_start_options(nes);
        for f in start..target {
            let input = self.input_log.get(f).copied().unwrap_or_default();
            // All four ports, as the exported movie's playback drives them
            // (v2.9.8; it drove players 1 and 2 only).
            input.apply_to(nes);
            crate::emu::without_breakpoints(nes, |nes| {
                nes.run_frame();
            });
            self.record_lag(f, nes);
            let next = f + 1;
            // v2.1.10 "Creator Tools" (B8) — capture on the normal keyframe
            // stride OR at *every* frame inside an active force-greenzone range
            // (`store` then pins the forced frame as a non-evictable anchor), so
            // scrubbing anywhere in the forced range is instant.
            if (next.is_multiple_of(self.capture_interval) || self.greenzone.is_forced(next))
                && !self.greenzone.has(next)
            {
                self.greenzone.store(next, nes.snapshot(), target);
            }
        }
        self.cursor = target;
        self.bump();
    }

    /// Append `input` as the next frame and advance `nes` one frame by it
    /// (the recording / live-drive path). Captures a keyframe per interval.
    pub fn record_frame(&mut self, nes: &mut Nes, input: FrameInput) {
        let frame = self.cursor;
        let log = self.log_mut();
        if frame >= log.len() {
            log.resize(frame + 1, FrameInput::default());
        }
        log[frame] = input;
        // Editing here invalidates any stale downstream cache.
        self.invalidate_after(frame);
        // v2.9.9 (NF-14) — recorded frames run under the frame-0 options too.
        self.hold_start_options(nes);
        input.apply_to(nes);
        crate::emu::without_breakpoints(nes, |nes| {
            nes.run_frame();
        });
        self.record_lag(frame, nes);
        self.cursor = frame + 1;
        // v2.1.10 "Creator Tools" (B8) — same force-greenzone capture rule as in
        // `seek`: keyframe stride OR any frame inside the forced range.
        if (self.cursor.is_multiple_of(self.capture_interval)
            || self.greenzone.is_forced(self.cursor))
            && !self.greenzone.has(self.cursor)
        {
            self.greenzone
                .store(self.cursor, nes.snapshot(), self.cursor);
        }
    }

    /// v2.1.10 "Creator Tools" (B8) — enable / move / disable the force-greenzone
    /// range (guarantee a cached save-state at *every* frame in `range`, so
    /// scrubbing / rewinding inside it is instant). `None` disables it. The span
    /// is normalised + clamped to `MAX_FORCED_GREENZONE_FRAMES`; the
    /// forced frames are (re)captured as the editor seeks / records across them,
    /// and are pinned so the byte-budget's eviction never drops them. Bumps the
    /// snapshot revision so the piano-roll / host snapshot refreshes.
    pub fn set_forced_greenzone_range(&mut self, range: Option<(usize, usize)>) {
        self.greenzone.set_forced_range(range);
        self.bump();
    }

    /// v2.1.10 "Creator Tools" (B8) — the active force-greenzone range, or `None`.
    #[must_use]
    pub const fn forced_greenzone_range(&self) -> Option<(usize, usize)> {
        self.greenzone.forced_range()
    }
}

#[cfg(test)]
mod tests {
    use super::cost::MARKER_DECODED_BYTES;
    use super::*;
    use rustynes_core::Buttons;

    /// Minimal NROM that loops forever (same fixture shape as the movie tests).
    fn synth_nrom() -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"NES\x1A");
        bytes.push(1);
        bytes.push(1);
        bytes.push(0);
        bytes.push(0);
        bytes.extend_from_slice(&[0u8; 8]);
        let mut prg = vec![0u8; 16 * 1024];
        prg[0] = 0x4C; // JMP $C000
        prg[1] = 0x00;
        prg[2] = 0xC0;
        let len = prg.len();
        prg[len - 4] = 0x00;
        prg[len - 3] = 0xC0;
        prg[len - 6] = 0x00;
        prg[len - 5] = 0xC0;
        prg[len - 2] = 0x00;
        prg[len - 1] = 0xC0;
        bytes.extend_from_slice(&prg);
        bytes.extend_from_slice(&vec![0u8; 8 * 1024]);
        bytes
    }

    fn varied_inputs(n: usize) -> Vec<FrameInput> {
        (0..n)
            .map(|i| {
                let i = u8::try_from(i % 256).unwrap();
                FrameInput::new(
                    Buttons::from_bits_truncate(i.wrapping_mul(37)),
                    Buttons::from_bits_truncate(i.wrapping_mul(101).rotate_left(3)),
                )
            })
            .collect()
    }

    /// Review finding — the edit `revision` bumps on every snapshot-relevant
    /// mutation and stays put when nothing changed, so the host can skip the
    /// per-frame snapshot rebuild for an idle editor.
    /// v2.9.0 NF-10 (maintainer decision: anchor on power-on). A `TAStudio`
    /// project exports as a `StartPoint::PowerOn` movie (`to_movie`), so its
    /// frame-0 anchor must BE the power-on state -- the state
    /// `Movie::seek_to_start` reconstructs. The app used to anchor on the
    /// running game, so a project opened mid-game exported a movie that
    /// replayed from somewhere else entirely.
    #[test]
    fn the_frame0_anchor_is_the_state_the_exported_movie_starts_from() {
        let rom = synth_nrom();
        let mut nes = Nes::from_rom(&rom).unwrap();
        for _ in 0..30 {
            nes.run_frame(); // a game already in progress
        }
        let ed = TasEditor::new_from_power_on(&mut nes, 1 << 20, 16);
        let (frame, anchor) = ed
            .greenzone
            .nearest_at_or_before(0)
            .expect("frame 0 is anchored");
        assert_eq!(frame, 0);

        let movie = ed.to_movie(&nes);
        let mut replay = Nes::from_rom(&rom).unwrap();
        for _ in 0..7 {
            replay.run_frame(); // a different history, which the seek must erase
        }
        movie.seek_to_start(&mut replay).unwrap();
        assert!(
            anchor == replay.snapshot(),
            "frame 0 is where the movie starts"
        );
    }

    /// Breakpoints stop the game, not the editor's replay of it: with one armed, a
    /// seek or a recorded frame ended in the middle of a frame.
    #[test]
    fn breakpoints_do_not_cut_the_editors_frames() {
        let run = |armed: bool| {
            let mut nes = Nes::from_rom(&synth_nrom()).unwrap();
            let mut ed = TasEditor::new_from_power_on(&mut nes, 1 << 20, 16);
            if armed {
                let pc = nes.cpu().pc;
                nes.add_breakpoint(pc);
            }
            for _ in 0..5 {
                ed.record_frame(&mut nes, FrameInput::default());
            }
            let recorded = nes.cycle();
            ed.seek(&mut nes, 3);
            assert!(!nes.is_mid_frame());
            (recorded, nes.cycle())
        };
        assert_eq!(run(true), run(false));
    }

    #[test]
    fn revision_tracks_snapshot_relevant_mutations() {
        let mut nes = Nes::from_rom(&synth_nrom()).unwrap();
        nes.power_cycle();
        let mut ed = TasEditor::new(&nes, 1 << 20, 16);

        let r0 = ed.revision();
        // A real edit bumps.
        assert!(ed.set_input(0, FrameInput::new(Buttons::A, Buttons::empty())));
        let r1 = ed.revision();
        assert!(r1 > r0, "set_input must bump the revision");

        // A no-op set_input (same value) does NOT bump.
        assert!(!ed.set_input(0, FrameInput::new(Buttons::A, Buttons::empty())));
        assert_eq!(ed.revision(), r1, "an unchanged set_input must not bump");

        // A marker edit bumps; a no-op removemarker does not.
        ed.set_marker(0, "start");
        let r2 = ed.revision();
        assert!(r2 > r1);
        ed.remove_marker(999); // unmarked frame -> no-op
        assert_eq!(ed.revision(), r2, "a no-op removemarker must not bump");

        // A seek bumps (cursor / greenzone / lag can change).
        ed.seek(&mut nes, 1);
        assert!(ed.revision() > r2, "seek must bump the revision");
    }

    #[test]
    fn rerecord_count_tracks_input_edits_only() {
        let nes = {
            let mut n = Nes::from_rom(&synth_nrom()).unwrap();
            n.power_cycle();
            n
        };
        let mut ed = TasEditor::new(&nes, 1 << 20, 16);
        assert_eq!(ed.rerecord_count(), 0);

        // A real input edit bumps the re-record tally.
        assert!(ed.set_input(0, FrameInput::new(Buttons::A, Buttons::empty())));
        assert_eq!(ed.rerecord_count(), 1);

        // A no-op set_input (unchanged value) must NOT bump.
        assert!(!ed.set_input(0, FrameInput::new(Buttons::A, Buttons::empty())));
        assert_eq!(ed.rerecord_count(), 1);

        // A second change, then an insert + a delete: each is one re-record.
        assert!(ed.set_input(0, FrameInput::new(Buttons::B, Buttons::empty())));
        ed.insert_frame(0);
        ed.delete_frame(0);
        assert_eq!(ed.rerecord_count(), 4);

        // A non-input edit (a marker) bumps `revision`, NOT the re-record tally.
        ed.set_marker(0, "x");
        assert_eq!(ed.rerecord_count(), 4);

        // `to_movie` carries the tally into the exported movie (and thus the
        // `.fm2` / `.bk2` rerecordCount header).
        assert_eq!(ed.to_movie(&nes).rerecord_count, 4);

        // Seeding from a loaded movie continues the tally from its value.
        ed.set_rerecord_count(1000);
        assert_eq!(ed.rerecord_count(), 1000);
        assert_eq!(ed.to_movie(&nes).rerecord_count, 1000);
    }

    #[test]
    fn stamp_and_extract_macro_round_trip() {
        let nes = {
            let mut n = Nes::from_rom(&synth_nrom()).unwrap();
            n.power_cycle();
            n
        };
        let mut ed = TasEditor::new(&nes, 1 << 20, 16);
        let pattern = vec![
            FrameInput::new(Buttons::A, Buttons::empty()),
            FrameInput::new(Buttons::empty(), Buttons::empty()),
            FrameInput::new(Buttons::A | Buttons::RIGHT, Buttons::empty()),
        ];
        // Stamp at frame 5; the log grows to fit, earlier frames stay default.
        assert_eq!(ed.stamp_macro(5, &pattern), 3);
        assert_eq!(ed.input_at(5), Some(pattern[0]));
        assert_eq!(ed.input_at(7), Some(pattern[2]));
        assert_eq!(ed.input_at(0), Some(FrameInput::default()));
        // Extracting the same range reproduces the pattern; past the end is empty.
        assert_eq!(ed.extract_macro(5, 3), pattern);
        assert_eq!(ed.extract_macro(100, 2), vec![FrameInput::default(); 2]);
    }

    #[test]
    fn new_editor_anchors_frame_zero() {
        let nes = {
            let mut n = Nes::from_rom(&synth_nrom()).unwrap();
            n.power_cycle();
            n
        };
        let ed = TasEditor::new(&nes, 1 << 20, 16);
        assert!(ed.is_empty());
        assert_eq!(ed.cursor(), 0);
        // Frame 0 is cached so an immediate seek has a base.
        assert!(ed.greenzone().has(0));
    }

    /// The headline determinism guarantee: seeking to frame K via the greenzone
    /// lands on EXACTLY the framebuffer + cycle a linear replay of K frames
    /// produces. Seek re-derives; it never approximates.
    #[test]
    fn seek_is_bit_identical_to_linear_replay() {
        let rom = synth_nrom();
        let inputs = varied_inputs(200);

        // Linear reference: power-on + apply inputs 0..137.
        let mut linear = Nes::from_rom(&rom).unwrap();
        linear.power_cycle();
        for f in &inputs[..137] {
            linear.set_buttons(0, f.p1);
            linear.set_buttons(1, f.p2);
            linear.run_frame();
        }
        let ref_fb = linear.framebuffer().to_vec();
        let ref_cycle = linear.cycle();

        // Editor: seed the log, build a greenzone by seeking to the end, then
        // seek BACK to 137 (forcing a load-nearest-keyframe + short replay).
        let mut nes = Nes::from_rom(&rom).unwrap();
        nes.power_cycle();
        let mut ed = TasEditor::from_inputs(&nes, inputs, 1 << 24, 20);
        ed.seek(&mut nes, 200); // warm the greenzone across the whole movie
        ed.seek(&mut nes, 137); // seek back — uses a cached keyframe <= 137
        assert_eq!(ed.cursor(), 137);
        assert_eq!(
            nes.framebuffer(),
            ref_fb.as_slice(),
            "framebuffer must match"
        );
        assert_eq!(nes.cycle(), ref_cycle, "cycle count must match");
    }

    /// v2.9.8 (`CodeRabbit` on the review slice #581) — the editor drives all
    /// four controller ports, as its exported movie's playback does
    /// (`FrameInput::apply_to`). It drove players 1 and 2 only, so a
    /// four-player log replayed differently in the editor than in its export.
    #[test]
    fn seek_and_record_drive_all_four_ports() {
        let rom = synth_nrom();
        let mut nes = Nes::from_rom(&rom).unwrap();
        nes.power_cycle();
        let four = FrameInput::four_players(Buttons::A, Buttons::B, Buttons::START, Buttons::UP);
        let mut ed = TasEditor::from_inputs(&nes, vec![four; 3], 1 << 20, 10);
        ed.seek(&mut nes, 3);
        assert_eq!(
            (nes.buttons(2), nes.buttons(3)),
            (Buttons::START, Buttons::UP)
        );
        let other = FrameInput::four_players(Buttons::A, Buttons::B, Buttons::LEFT, Buttons::DOWN);
        ed.record_frame(&mut nes, other);
        assert_eq!(
            (nes.buttons(2), nes.buttons(3)),
            (Buttons::LEFT, Buttons::DOWN)
        );
    }

    /// v2.9.8 (`CodeRabbit` on the review slice #581) — an export carries the
    /// options frame 0 was built under, not whatever the console holds at
    /// export time. The editor's cached states all descend from frame 0, so a
    /// setting changed afterwards would export a movie that starts on a
    /// machine the edits never ran on.
    #[test]
    fn an_export_carries_the_frame_zero_options() {
        let rom = synth_nrom();
        let mut nes = Nes::from_rom(&rom).unwrap();
        nes.power_cycle();
        let ed = TasEditor::new(&nes, 1 << 20, 10);
        nes.set_four_score(true);
        assert!(!ed.to_movie(&nes).options.four_score);
    }

    /// v2.1.10 "Creator Tools" (B8) — with a force-greenzone range active, a seek
    /// across it caches a state at EVERY frame in the range (not just the
    /// keyframe stride), and a subsequent seek into the range stays bit-identical
    /// to a linear replay (force-greenzone is a pure caching optimisation — it
    /// never alters the deterministic timeline).
    #[test]
    fn force_greenzone_caches_every_frame_and_stays_bit_identical() {
        let rom = synth_nrom();
        let inputs = varied_inputs(200);

        // Linear reference to frame 155.
        let mut linear = Nes::from_rom(&rom).unwrap();
        linear.power_cycle();
        for f in &inputs[..155] {
            linear.set_buttons(0, f.p1);
            linear.set_buttons(1, f.p2);
            linear.run_frame();
        }
        let ref_fb = linear.framebuffer().to_vec();
        let ref_cycle = linear.cycle();

        let mut nes = Nes::from_rom(&rom).unwrap();
        nes.power_cycle();
        // A coarse keyframe stride (20) so most frames are NOT normally cached.
        let mut ed = TasEditor::from_inputs(&nes, inputs, 1 << 24, 20);
        ed.set_forced_greenzone_range(Some((150, 160)));
        assert_eq!(ed.forced_greenzone_range(), Some((150, 160)));
        ed.seek(&mut nes, 200); // warm the greenzone across the whole movie
        // Every frame in the forced range now holds a state, despite the stride.
        for f in 150..=160 {
            assert!(
                ed.greenzone().has(f),
                "forced frame {f} must be cached after the seek"
            );
        }
        // A frame at neither a stride multiple nor in the range is NOT cached.
        assert!(!ed.greenzone().has(143));
        // Seeking back into the forced range is still bit-identical.
        ed.seek(&mut nes, 155);
        assert_eq!(
            nes.framebuffer(),
            ref_fb.as_slice(),
            "framebuffer must match"
        );
        assert_eq!(nes.cycle(), ref_cycle, "cycle count must match");
    }

    #[test]
    fn editing_input_invalidates_downstream_greenzone() {
        let rom = synth_nrom();
        let mut nes = Nes::from_rom(&rom).unwrap();
        nes.power_cycle();
        let mut ed = TasEditor::from_inputs(&nes, varied_inputs(120), 1 << 24, 20);
        ed.seek(&mut nes, 120); // cache keyframes at 20,40,60,80,100,120
        assert!(ed.greenzone().cached_frames().any(|f| f == 100));
        // Edit frame 50 — everything cached after 50 must be invalidated.
        ed.set_input(50, FrameInput::new(Buttons::A, Buttons::empty()));
        let after: Vec<usize> = ed.greenzone().cached_frames().collect();
        assert!(
            after.iter().all(|&f| f <= 50),
            "no stale state past the edit: {after:?}"
        );
        assert!(after.contains(&0), "frame 0 anchor retained");
    }

    #[test]
    fn set_input_growing_past_end_is_a_change() {
        let nes = {
            let mut n = Nes::from_rom(&synth_nrom()).unwrap();
            n.power_cycle();
            n
        };
        let mut ed = TasEditor::new(&nes, 1 << 20, 16);
        assert!(ed.set_input(10, FrameInput::new(Buttons::A, Buttons::empty())));
        assert_eq!(ed.len(), 11);
        assert_eq!(ed.input_at(10).unwrap().p1, Buttons::A);
        // Setting the identical value again reports "no change".
        assert!(!ed.set_input(10, FrameInput::new(Buttons::A, Buttons::empty())));
    }

    #[test]
    fn record_frame_appends_and_advances() {
        let rom = synth_nrom();
        let mut nes = Nes::from_rom(&rom).unwrap();
        nes.power_cycle();
        let mut ed = TasEditor::new(&nes, 1 << 24, 8);
        for f in &varied_inputs(25) {
            ed.record_frame(&mut nes, *f);
        }
        assert_eq!(ed.len(), 25);
        assert_eq!(ed.cursor(), 25);
        // Keyframes were captured at the interval (8, 16, 24).
        let cached: Vec<usize> = ed.greenzone().cached_frames().collect();
        for k in [8usize, 16, 24] {
            assert!(
                cached.contains(&k),
                "expected a keyframe at {k}: {cached:?}"
            );
        }
    }

    /// NROM whose program reads `$4016` every loop iteration (`LDA $4016; JMP`),
    /// so it polls input every frame — the non-lag counterpart to `synth_nrom`.
    fn synth_polling_nrom() -> Vec<u8> {
        let mut rom = synth_nrom();
        // PRG payload starts 16 bytes in (iNES header). Overwrite $C000 with
        // `LDA $4016` (AD 16 40) then `JMP $C000` (4C 00 C0).
        let prg = &mut rom[16..16 + 6];
        prg.copy_from_slice(&[0xAD, 0x16, 0x40, 0x4C, 0x00, 0xC0]);
        rom
    }

    #[test]
    fn lag_log_marks_frames_with_no_input_poll() {
        // synth_nrom never touches $4016/$4017 -> every frame is a lag frame.
        let rom = synth_nrom();
        let mut nes = Nes::from_rom(&rom).unwrap();
        nes.power_cycle();
        let mut ed = TasEditor::new(&nes, 1 << 24, 8);
        for f in &varied_inputs(12) {
            ed.record_frame(&mut nes, *f);
        }
        for f in 0..12 {
            assert_eq!(ed.lag_at(f), Some(true), "frame {f} polled no input");
        }
        assert_eq!(ed.lag_count(), 12);
        assert_eq!(ed.lag_at(12), None, "unplayed frame has no lag verdict");
    }

    #[test]
    fn polling_rom_records_no_lag_frames() {
        // A program that reads $4016 every loop polls input each frame.
        let rom = synth_polling_nrom();
        let mut nes = Nes::from_rom(&rom).unwrap();
        nes.power_cycle();
        let mut ed = TasEditor::new(&nes, 1 << 24, 20);
        ed.seek(&mut nes, 0); // no-op; build via record
        for _ in 0..10 {
            ed.record_frame(&mut nes, FrameInput::default());
        }
        // Steady state: every frame after the boot/reset frame reaches the poll
        // loop and reads $4016, so none are lag. (Frame 0 — the reset frame,
        // before the program's poll loop is entered — may register as a lag
        // frame, exactly as FCEUX/BizHawk count the power-on frame. The lag log
        // faithfully reports the core's per-frame poll verdict either way.)
        let steady_lags: Vec<usize> = (1..10).filter(|&f| ed.lag_at(f) == Some(true)).collect();
        assert_eq!(
            steady_lags,
            Vec::<usize>::new(),
            "a polling program must not lag in steady state: {steady_lags:?}"
        );
        assert_eq!(ed.lag_at(5), Some(false));
    }

    #[test]
    fn editing_truncates_the_lag_log() {
        let rom = synth_nrom();
        let mut nes = Nes::from_rom(&rom).unwrap();
        nes.power_cycle();
        let mut ed = TasEditor::from_inputs(&nes, varied_inputs(30), 1 << 24, 20);
        ed.seek(&mut nes, 30);
        assert_eq!(ed.lag_at(20), Some(true));
        // Editing frame 10 drops the lag log from frame 10 onward.
        ed.set_input(10, FrameInput::new(Buttons::A, Buttons::empty()));
        assert_eq!(ed.lag_at(9), Some(true), "pre-edit lag retained");
        assert_eq!(ed.lag_at(10), None, "lag from the edit onward is dropped");
        assert_eq!(ed.lag_at(20), None);
    }

    #[test]
    fn markers_set_get_remove_and_navigate() {
        let nes = {
            let mut n = Nes::from_rom(&synth_nrom()).unwrap();
            n.power_cycle();
            n
        };
        let mut ed = TasEditor::new(&nes, 1 << 20, 16);
        ed.set_marker(10, "start of level 1");
        ed.set_marker(50, "boss");
        ed.set_marker(30, "midpoint");
        assert_eq!(ed.marker_at(10), Some("start of level 1"));
        assert_eq!(ed.marker_at(11), None);
        // Ascending order.
        let all: Vec<(usize, &str)> = ed.markers().collect();
        assert_eq!(
            all,
            vec![(10, "start of level 1"), (30, "midpoint"), (50, "boss")]
        );
        // Navigation.
        assert_eq!(ed.next_marker(10), Some(30));
        assert_eq!(ed.next_marker(50), None);
        assert_eq!(ed.prev_marker(50), Some(30));
        assert_eq!(ed.prev_marker(10), None);
        // Marked frames are pinned as greenzone anchors.
        assert!(ed.greenzone().is_anchor(30));
        // Remove.
        ed.remove_marker(30);
        assert_eq!(ed.marker_at(30), None);
        assert_eq!(ed.next_marker(10), Some(50));
    }

    #[test]
    fn markers_shift_with_insert_and_delete() {
        let nes = {
            let mut n = Nes::from_rom(&synth_nrom()).unwrap();
            n.power_cycle();
            n
        };
        let mut ed = TasEditor::from_inputs(&nes, varied_inputs(60), 1 << 20, 16);
        ed.set_marker(5, "a");
        ed.set_marker(20, "b");
        // Insert a frame at 10: markers >= 10 shift +1 (5 stays, 20 -> 21).
        ed.insert_frame(10);
        assert_eq!(ed.marker_at(5), Some("a"));
        assert_eq!(ed.marker_at(21), Some("b"));
        assert_eq!(ed.marker_at(20), None);
        // Delete frame 5 (the marked frame): "a" is dropped, "b" shifts 21 -> 20.
        ed.delete_frame(5);
        assert_eq!(
            ed.marker_at(5),
            None,
            "marker on the deleted frame is dropped"
        );
        assert_eq!(ed.marker_at(20), Some("b"));
    }

    #[test]
    fn branches_fork_and_restore_full_project_state() {
        let rom = synth_nrom();
        let mut nes = Nes::from_rom(&rom).unwrap();
        nes.power_cycle();
        let mut ed = TasEditor::from_inputs(&nes, varied_inputs(40), 1 << 24, 20);
        // Advance to frame 25 and mark it, then fork a branch there.
        ed.seek(&mut nes, 25);
        ed.set_marker(25, "fork point");
        let forked_cycle = nes.cycle();
        let forked_fb = nes.framebuffer().to_vec();
        let idx = ed.create_branch(&mut nes);
        assert_eq!(ed.branch_count(), 1);
        assert_eq!(ed.branch(idx).unwrap().frame, 25);

        // Diverge on "main": change input, drop the marker, extend the log.
        ed.set_input(
            10,
            FrameInput::new(Buttons::A | Buttons::B, Buttons::empty()),
        );
        ed.remove_marker(25);
        ed.set_input(60, FrameInput::new(Buttons::START, Buttons::empty()));
        assert!(ed.marker_at(25).is_none());
        assert_eq!(ed.len(), 61);

        // Load the branch — input log, markers, cursor, and nes state restored.
        assert!(ed.load_branch(idx, &mut nes));
        assert_eq!(ed.cursor(), 25);
        assert_eq!(ed.len(), 40, "branch input log restored");
        assert_eq!(
            ed.marker_at(25),
            Some("fork point"),
            "branch markers restored"
        );
        assert_eq!(nes.cycle(), forked_cycle, "nes restored to the fork state");
        assert_eq!(nes.framebuffer(), forked_fb.as_slice());

        // Seeking forward within the restored branch stays bit-identical to a
        // direct linear replay of the branch's input log.
        ed.seek(&mut nes, 40);
        let (direct_fb, direct_cycle) = {
            let mut n2 = Nes::from_rom(&rom).unwrap();
            n2.power_cycle();
            for f in &varied_inputs(40) {
                n2.set_buttons(0, f.p1);
                n2.set_buttons(1, f.p2);
                n2.run_frame();
            }
            (n2.framebuffer().to_vec(), n2.cycle())
        };
        assert_eq!(
            nes.framebuffer(),
            direct_fb.as_slice(),
            "branch replay bit-identical"
        );
        assert_eq!(nes.cycle(), direct_cycle);
    }

    #[test]
    fn delete_branch_removes_it() {
        let mut nes = {
            let mut n = Nes::from_rom(&synth_nrom()).unwrap();
            n.power_cycle();
            n
        };
        let mut ed = TasEditor::new(&nes, 1 << 20, 16);
        ed.create_branch(&mut nes);
        ed.create_branch(&mut nes);
        assert_eq!(ed.branch_count(), 2);
        ed.delete_branch(0);
        assert_eq!(ed.branch_count(), 1);
        ed.delete_branch(5); // out of range — no-op
        assert_eq!(ed.branch_count(), 1);
    }

    #[test]
    fn rnmproj_round_trips_input_markers_and_branches() {
        let rom = synth_nrom();
        let mut nes = Nes::from_rom(&rom).unwrap();
        nes.power_cycle();
        let mut a = TasEditor::from_inputs(&nes, varied_inputs(30), 1 << 24, 20);
        a.set_marker(5, "alpha");
        a.set_marker(18, "beta");
        a.seek(&mut nes, 12);
        a.create_branch(&mut nes); // branch at 12 with the current input/markers/state
        let bytes = a.to_rnmproj();

        // Load into a fresh editor (same ROM power-on pinned at frame 0).
        let mut fresh = Nes::from_rom(&rom).unwrap();
        fresh.power_cycle();
        let mut b = TasEditor::new(&fresh, 1 << 24, 20);
        b.load_rnmproj(&bytes).expect("round-trip");
        assert_eq!(b.input_log(), a.input_log());
        assert_eq!(b.marker_at(5), Some("alpha"));
        assert_eq!(b.marker_at(18), Some("beta"));
        assert_eq!(b.branch_count(), 1);
        assert_eq!(b.branch(0), a.branch(0), "branch survives round-trip");
        assert_eq!(b.cursor(), 0, "cursor resets on load");
    }

    /// v3.5.0 — `.rnmproj` version 2 keeps the whole frame: players 3 and 4
    /// and the non-controller inputs, in the main log and in a branch.
    #[test]
    fn rnmproj_v2_keeps_players_three_and_four_and_the_extra_input() {
        let rom = synth_nrom();
        let mut nes = Nes::from_rom(&rom).unwrap();
        nes.power_cycle();
        nes.set_zapper(1, 40, 50, true);
        nes.set_microphone(true);
        let mut rich = FrameInput::held_on(&nes);
        rich.p3 = Buttons::A;
        rich.p4 = Buttons::B;
        assert!(rich.extra.is_some());
        let mut log = varied_inputs(6);
        log[2] = rich;
        let mut a = TasEditor::from_inputs(&nes, log, 1 << 24, 20);
        a.create_branch(&mut nes);
        let bytes = a.to_rnmproj();
        assert_eq!(&bytes[8..10], &3u16.to_le_bytes(), "written as version 3");
        let mut b = TasEditor::new(&nes, 1 << 24, 20);
        b.load_rnmproj(&bytes).expect("round-trip");
        assert_eq!(b.input_log(), a.input_log());
        assert_eq!(b.input_at(2), Some(rich));
        assert_eq!(b.branch(0), a.branch(0));
    }

    /// v3.5.0 — a version-1 project (v1.6.0 to v3.4.x) still loads, with
    /// players 1 and 2 and no extra input.
    #[test]
    fn a_version_1_rnmproj_still_loads() {
        let nes = {
            let mut n = Nes::from_rom(&synth_nrom()).unwrap();
            n.power_cycle();
            n
        };
        let mut v1 = RNMPROJ_MAGIC.to_vec();
        v1.extend_from_slice(&1u16.to_le_bytes());
        v1.extend_from_slice(&2u32.to_le_bytes()); // two frames
        v1.extend_from_slice(&[Buttons::A.bits(), Buttons::B.bits(), 0]);
        v1.extend_from_slice(&[0, Buttons::START.bits(), 0]);
        v1.extend_from_slice(&0u32.to_le_bytes()); // no markers
        v1.extend_from_slice(&0u32.to_le_bytes()); // no branches
        let mut ed = TasEditor::new(&nes, 1 << 20, 16);
        ed.load_rnmproj(&v1).expect("a version-1 project loads");
        assert_eq!(
            ed.input_log(),
            [
                FrameInput::new(Buttons::A, Buttons::B),
                FrameInput::new(Buttons::empty(), Buttons::START)
            ]
        );
    }

    /// v3.5.0 — stamping a button macro keeps each target frame's extra
    /// input (a macro stores buttons only).
    #[test]
    fn stamping_a_macro_keeps_the_target_frames_extra_input() {
        let mut nes = Nes::from_rom(&synth_nrom()).unwrap();
        nes.power_cycle();
        nes.set_zapper(1, 7, 8, false);
        let held = FrameInput::held_on(&nes);
        let mut ed = TasEditor::from_inputs(&nes, vec![held; 4], 1 << 20, 16);
        ed.stamp_macro(1, &[FrameInput::new(Buttons::A, Buttons::empty()); 2]);
        for f in 1..3 {
            let got = ed.input_at(f).unwrap();
            assert_eq!(got.p1, Buttons::A);
            assert_eq!(got.extra, held.extra, "frame {f} keeps its extra input");
        }
    }

    #[test]
    fn load_rnmproj_rejects_malformed_blobs_without_mutating() {
        let nes = {
            let mut n = Nes::from_rom(&synth_nrom()).unwrap();
            n.power_cycle();
            n
        };
        let mut ed = TasEditor::from_inputs(&nes, varied_inputs(5), 1 << 20, 16);
        let before = ed.input_log().to_vec();
        assert_eq!(ed.load_rnmproj(b"NOTMAGIC"), Err(RnmProjError::BadMagic));
        assert!(matches!(
            ed.load_rnmproj(&[]),
            Err(RnmProjError::Truncated(_))
        ));
        // A valid-magic-but-truncated body also errors, and the editor is intact.
        let mut short = RNMPROJ_MAGIC.to_vec();
        short.extend_from_slice(&RNMPROJ_VERSION.to_le_bytes());
        // claim 99 input frames but provide none
        short.extend_from_slice(&99u32.to_le_bytes());
        assert!(matches!(
            ed.load_rnmproj(&short),
            Err(RnmProjError::Truncated(_))
        ));
        assert_eq!(
            ed.input_log(),
            before.as_slice(),
            "editor unmutated on error"
        );
    }

    /// v3.6.1 (`T-TAS-PROJECT-DECODE-BOUND`) — a project whose DECLARED counts
    /// exceed the decode budget is refused from the counts, before the
    /// records are decoded.
    ///
    /// The blob claims `u32::MAX` frames in a version-2 log and carries none
    /// of them. Without the budget this reaches `decode_log`, which refuses it
    /// as a truncated log (`BadInputLog`); with it, the refusal is
    /// `DecodeBudget`, which can only be raised from the count, so the
    /// variant itself shows the order. The editor is left as it was.
    #[test]
    fn rnmproj_counts_past_the_decode_budget_are_refused_before_decoding() {
        let nes = {
            let mut n = Nes::from_rom(&synth_nrom()).unwrap();
            n.power_cycle();
            n
        };
        let mut ed = TasEditor::from_inputs(&nes, varied_inputs(5), 1 << 20, 16);
        let before = ed.input_log().to_vec();
        let mut blob = RNMPROJ_MAGIC.to_vec();
        blob.extend_from_slice(&RNMPROJ_VERSION.to_le_bytes());
        // A version-2 input log: its length prefix, then its own frame count.
        blob.extend_from_slice(&4u32.to_le_bytes());
        blob.extend_from_slice(&u32::MAX.to_le_bytes());
        match ed.load_rnmproj(&blob) {
            Err(RnmProjError::DecodeBudget { needed, budget }) => {
                assert_eq!(budget, RNMPROJ_DECODE_BUDGET);
                assert!(needed > budget);
            }
            other => panic!("expected DecodeBudget, got {other:?}"),
        }
        assert_eq!(ed.input_log(), before.as_slice(), "editor unmutated");

        // The same refusal for a marker count no blob could back.
        let mut markers = RNMPROJ_MAGIC.to_vec();
        markers.extend_from_slice(&RNMPROJ_VERSION.to_le_bytes());
        markers.extend_from_slice(&FrameInput::encode_log(&[]).len().to_le_bytes()[..4]);
        markers.extend_from_slice(&FrameInput::encode_log(&[]));
        markers.extend_from_slice(&u32::MAX.to_le_bytes());
        assert!(matches!(
            ed.load_rnmproj(&markers),
            Err(RnmProjError::DecodeBudget { .. })
        ));
    }

    /// v3.6.1 (`T-TAS-PROJECT-DECODE-BOUND`) — the budget is the AGGREGATE,
    /// and the pre-pass's cost is exact: the main log and every branch's log
    /// (each frame's `FrameInput` and the decoder's `Option<ExtraInput>`
    /// beside it), every marker, each branch's own struct and its state bytes.
    /// A project inside the budget still opens, byte for byte.
    #[test]
    fn rnmproj_decode_budget_counts_every_branch() {
        let mut nes = {
            let mut n = Nes::from_rom(&synth_nrom()).unwrap();
            n.power_cycle();
            n
        };
        let mut src = TasEditor::from_inputs(&nes, varied_inputs(1000), 1 << 20, 16);
        src.set_marker(10, "ab");
        for _ in 0..3 {
            let idx = src.create_branch(&mut nes);
            assert!(src.set_branch_text(idx, "route"));
        }
        let blob = src.to_rnmproj();
        let per_frame =
            (size_of::<FrameInput>() + size_of::<Option<rustynes_core::ExtraInput>>()) as u64;
        let states: u64 = (0..3)
            .map(|i| src.branch(i).unwrap().state.len() as u64)
            .sum();
        // Four logs of 1,000 frames (varied_inputs carries no extra input, so
        // no events), one marker in each of the four marker maps, three
        // branch structs, three states, three five-byte branch texts.
        let expected = 4 * 1000 * per_frame
            + 4 * (MARKER_DECODED_BYTES + 2)
            + 3 * size_of::<Branch>() as u64
            + states
            + 3 * 5;
        assert_eq!(rnmproj_decoded_cost_within(&blob, u64::MAX), Ok(expected));

        let mut ed = TasEditor::new(&nes, 1 << 20, 16);
        assert!(matches!(
            ed.load_rnmproj_within(&blob, expected - 1),
            Err(RnmProjError::DecodeBudget { .. })
        ));
        assert_eq!(ed.load_rnmproj_within(&blob, expected), Ok(()));
        assert_eq!(
            ed.to_rnmproj(),
            blob,
            "a project inside the budget loads exactly"
        );

        // A real long project opens under the shipped budget: a million
        // frames is more than four and a half hours at 60 fps.
        let long = TasEditor::from_inputs(&nes, varied_inputs(1_000_000), 1 << 20, 16).to_rnmproj();
        assert_eq!(
            TasEditor::new(&nes, 1 << 20, 16).load_rnmproj(&long),
            Ok(())
        );
    }

    /// v3.6.1 (Copilot on #639) — branches are charged too: a version-1
    /// project of empty branches (no frames, no markers, no state) costs one
    /// `Branch` each, so enough of them are refused before the branch vector
    /// is reserved.
    #[test]
    fn rnmproj_empty_branches_are_charged() {
        let nes = {
            let mut n = Nes::from_rom(&synth_nrom()).unwrap();
            n.power_cycle();
            n
        };
        let mut blob = RNMPROJ_MAGIC.to_vec();
        blob.extend_from_slice(&1u16.to_le_bytes()); // version 1
        blob.extend_from_slice(&0u32.to_le_bytes()); // no frames
        blob.extend_from_slice(&0u32.to_le_bytes()); // no markers
        let n = 1000u32;
        blob.extend_from_slice(&n.to_le_bytes());
        for _ in 0..n {
            // frame, empty log, no markers, empty state
            blob.extend_from_slice(&[0u8; 16]);
        }
        let cost = u64::from(n) * size_of::<Branch>() as u64;
        assert_eq!(rnmproj_decoded_cost_within(&blob, u64::MAX), Ok(cost));
        let mut ed = TasEditor::new(&nes, 1 << 20, 16);
        assert!(matches!(
            ed.load_rnmproj_within(&blob, cost - 1),
            Err(RnmProjError::DecodeBudget { .. })
        ));
        assert_eq!(ed.load_rnmproj_within(&blob, cost), Ok(()));
        assert_eq!(ed.branch_count(), n as usize);
    }

    /// v3.6.1 (Copilot on #639) — a version-2 log's INPUT EVENTS block is
    /// charged from its declared count (bounded by its bytes, as the decoder
    /// bounds its reservation): zero frames and a block declaring `u32::MAX`
    /// events over 50,000 bytes cost the 10,000 events those bytes could hold.
    #[test]
    fn rnmproj_input_events_are_charged() {
        let mut log = 0u32.to_le_bytes().to_vec(); // no frames
        let block_len = 50_000u32;
        log.extend_from_slice(&(block_len + 4).to_le_bytes());
        log.extend_from_slice(&u32::MAX.to_le_bytes()); // declared events
        log.extend(core::iter::repeat_n(0u8, block_len as usize));
        let cost = FrameInput::decode_log_cost(&log);
        assert!(
            cost >= 10_000 * 8,
            "the 10,000 events are charged, at least a word each: {cost}"
        );
        let mut blob = RNMPROJ_MAGIC.to_vec();
        blob.extend_from_slice(&RNMPROJ_VERSION.to_le_bytes());
        blob.extend_from_slice(&u32::try_from(log.len()).unwrap().to_le_bytes());
        blob.extend_from_slice(&log);
        blob.extend_from_slice(&0u32.to_le_bytes()); // markers
        blob.extend_from_slice(&0u32.to_le_bytes()); // branches
        assert!(matches!(
            rnmproj_decoded_cost_within(&blob, cost - 1),
            Err(RnmProjError::DecodeBudget { .. })
        ));
    }

    /// v3.6.1 (Copilot on #639) — the save check is the load's: a project
    /// whose decoded size passes a budget is refused by the same pre-pass
    /// the loader runs, so the app never writes a project it would not reopen.
    #[test]
    fn rnmproj_save_and_load_share_the_budget() {
        let nes = {
            let mut n = Nes::from_rom(&synth_nrom()).unwrap();
            n.power_cycle();
            n
        };
        let ed = TasEditor::from_inputs(&nes, varied_inputs(500), 1 << 20, 16);
        let blob = ed.to_rnmproj();
        let cost = rnmproj_decoded_cost_within(&blob, u64::MAX).unwrap();
        assert!(rnmproj_decoded_cost_within(&blob, cost - 1).is_err());
        let mut other = TasEditor::new(&nes, 1 << 20, 16);
        assert!(other.load_rnmproj_within(&blob, cost - 1).is_err());
        assert_eq!(other.load_rnmproj_within(&blob, cost), Ok(()));
    }

    /// v2.9.9 (NF-14) — a cheat added mid-session does not reach `TAStudio`'s
    /// re-emulation, so the greenzone and the exported movie agree.
    ///
    /// The export records the frame-0 options (`start_options`), but nothing
    /// held them while the editor re-emulated: a Game Genie code added after
    /// the editor opened reached every later seek, so the greenzone showed the
    /// coded run and the exported `.rnm` replayed the uncoded one (the
    /// re-audit's probe: nestest, `UXPGKU` added after 120 frames, 255
    /// differing bytes at frame 120). Seeks and recording now hold the frame-0
    /// options, as movie playback holds a movie's.
    #[test]
    fn a_mid_session_cheat_does_not_reach_the_re_emulation() {
        let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let rom = std::fs::read(manifest.join("../../tests/roms/nestest/nestest.nes"))
            .expect("nestest.nes is committed");
        let mut nes = Nes::from_rom(&rom).unwrap();
        let mut ed = TasEditor::new_from_power_on(&mut nes, 1 << 24, 16);
        for f in 0..120u32 {
            let b = Buttons::from_bits_truncate(f.wrapping_mul(37).to_le_bytes()[0] >> 2);
            ed.record_frame(&mut nes, FrameInput::new(b, Buttons::empty()));
        }
        // The player adds a code; then edits frame 1 and scrubs.
        nes.add_genie_code("UXPGKU").unwrap();
        ed.set_input(1, FrameInput::new(Buttons::START, Buttons::empty()));
        ed.seek(&mut nes, 0);
        ed.seek(&mut nes, 120);
        let editor_fb = nes.framebuffer().to_vec();

        let movie = ed.to_movie(&nes);
        assert!(
            movie.options.genie_codes.is_empty(),
            "export: frame-0 options"
        );
        let mut replay = Nes::from_rom(&rom).unwrap();
        movie.seek_to_start(&mut replay).unwrap();
        let mut player = rustynes_core::MoviePlayer::new(&movie);
        while player.apply_next(&mut replay) {
            replay.run_frame();
        }
        assert_eq!(
            replay.framebuffer(),
            editor_fb.as_slice(),
            "the greenzone and the exported movie disagree"
        );
    }
}
