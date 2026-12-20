// SPDX-License-Identifier: GPL-3.0-or-later
//
// Provenance: attributed on uncertainty to BizHawk (MIT, the licence its top-level LICENSE gives the BizHawk team's own C# work): the commands of the `tastudio.*` surface (`TAStudioLuaLibrary.cs`) and the types of the script IPC, which ADR 0016 calls "modelled on" `CommLuaLibrary.cs` (maintainer's decision, 2026-12-19, ADR 0055). See docs/originality-and-provenance.md (Section 1)
// and NOTICE for the derivation record.

//! Backend-agnostic host-facing types shared by every VM backend.
//!
//! These are the types the **host** (the frontend) sees and drains, regardless
//! of which Lua VM is compiled in.
//!
//! They carry no VM-specific data, so the mlua (native) and piccolo
//! (experimental wasm) backends both produce + consume the exact same
//! `ControlCmd` / `DrawCmd` / `ScriptError` surface. Keeping them in one place
//! is what lets `app.rs` use `rustynes_script::DrawCmd` etc. with no `#[cfg]`
//! on the backend.

use std::sync::Arc;

use rustynes_core::FrameInput;

/// Default per-frame VM-instruction budget (a runaway-loop backstop).
///
/// A callback that exceeds this is aborted — surfaced as [`ScriptError::Budget`]
/// on the piccolo backend and [`ScriptError::Lua`] on the mlua backend (an mlua
/// runtime error).
///
/// The host pumps the engine while holding the emulator lock (callbacks need
/// live `Nes` access), so this budget also bounds how long a runaway script can
/// stall emulation. 1M VM instructions is ~10 ms worst case — well above any
/// legitimate per-frame script (real HUD/watch logic is well under 10k
/// instructions/frame), but tight enough that a runaway is cut off within a
/// frame or two rather than freezing the emulator.
pub const DEFAULT_INSTRUCTION_BUDGET: u64 = 1_000_000;

/// Max control / draw commands queued per frame (drained by the host). A script
/// can't grow host memory without bound; excess commands in one frame are
/// dropped.
pub const MAX_QUEUED_CMDS: usize = 8192;

/// Most runs one `tastudio:diffbranches` call returns. Each is a Lua table, and
/// two long timelines can differ in every other frame. The call also returns
/// the frame to go on from.
pub const MAX_DIFF_RUNS: usize = 4096;

/// Longest `emu.log` / `print` line kept, in bytes; longer lines are cut on a
/// character boundary and marked. The log queue lives in HOST memory, outside
/// the script heap limit, so without this one call per iteration of a large
/// string grew the host without bound (review on #551). Together with the
/// [`MAX_QUEUED_CMDS`] line cap it bounds a frame's log at 32 MiB.
pub const MAX_LOG_LINE_BYTES: usize = 4096;

// v2.9.0 re-audit NF-03 — the host-memory budget.
//
// SEC-02 capped the Lua heap at 64 MiB, but a string a script hands to the
// host is COPIED out of that heap into host memory, where the limit does not
// reach: one 8 MiB Lua string passed 128 times held 1 GiB of host memory. So
// every copy out of Lua is bounded here, in one of three ways, chosen by how
// long the host keeps the copy:
//
// - Short strings that the host drains every frame (overlay text, `client.*`
//   and `tastudio.*` names and labels, cell decorations) are clipped to
//   `MAX_HOST_TEXT_BYTES`, the log-line precedent. With the per-frame count
//   cap that bounds each queue at 8,192 x 4 KiB = 32 MiB per frame, the same
//   bound the log has had since #551. Each queue is bounded on its own rather
//   than sharing one pool, because hosts drain different queues (mobile drains
//   only the log): a shared pool would let an undrained queue starve the rest.
// - `comm.*` payloads are legitimately large (an HTTP body), so a request over
//   `MAX_COMM_PAYLOAD_BYTES` is refused with an error, and the outbound queue
//   is charged its bytes against `MAX_COMM_QUEUE_BYTES`, refunded when the host
//   drains it.
// - `userdata.*` is persistent (it outlives the frame and is written to disk),
//   so it has a standing budget: per-key and per-value caps, a total, and a key
//   count, all refused with an error so a script learns its data was not kept.
//
// The caps sit far above any legitimate script (a HUD string is tens of
// bytes; a userdata value a few KiB) and far below any host's memory.

/// Longest overlay / `client.*` / `tastudio.*` string kept, in bytes. Clipped
/// on a character boundary (no marker: these are names and labels, not
/// messages). Equal to [`MAX_LOG_LINE_BYTES`].
pub const MAX_HOST_TEXT_BYTES: usize = MAX_LOG_LINE_BYTES;

/// Largest single `comm.*` request (URL plus body / payload), in bytes. A
/// larger one raises a Lua error.
#[cfg(feature = "script-ipc")]
pub const MAX_COMM_PAYLOAD_BYTES: usize = 1024 * 1024;

/// Most `comm.*` payload bytes the outbound queue may hold between host
/// drains. A request past it is not queued (id verbs return 0).
#[cfg(feature = "script-ipc")]
pub const MAX_COMM_QUEUE_BYTES: usize = 16 * 1024 * 1024;

// The `userdata.*` store exists on the native (mlua) backend only.

/// Longest `userdata.*` key, in bytes.
#[cfg(all(feature = "mlua-backend", not(feature = "script-wasm")))]
pub const MAX_USERDATA_KEY_BYTES: usize = MAX_LOG_LINE_BYTES;

/// Longest `userdata.*` value, in bytes.
#[cfg(all(feature = "mlua-backend", not(feature = "script-wasm")))]
pub const MAX_USERDATA_VALUE_BYTES: usize = 1024 * 1024;

/// Most bytes (keys plus values) the `userdata.*` store may hold.
#[cfg(all(feature = "mlua-backend", not(feature = "script-wasm")))]
pub const MAX_USERDATA_BYTES: usize = 16 * 1024 * 1024;

/// Most keys the `userdata.*` store may hold.
#[cfg(all(feature = "mlua-backend", not(feature = "script-wasm")))]
pub const MAX_USERDATA_KEYS: usize = 65_536;

/// Clip `text` to [`MAX_HOST_TEXT_BYTES`] on a character boundary.
pub fn clip_host_text(mut text: String) -> String {
    if text.len() > MAX_HOST_TEXT_BYTES {
        let mut cut = MAX_HOST_TEXT_BYTES;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
    }
    text
}

/// Clip `line` to [`MAX_LOG_LINE_BYTES`], appending ` [truncated]` when cut.
pub fn clip_log_line(mut line: String) -> String {
    if line.len() > MAX_LOG_LINE_BYTES {
        let mut cut = MAX_LOG_LINE_BYTES;
        while !line.is_char_boundary(cut) {
            cut -= 1;
        }
        line.truncate(cut);
        line.push_str(" [truncated]");
    }
    line
}

/// Errors from loading or running a script.
#[derive(Debug, thiserror::Error)]
pub enum ScriptError {
    /// The Lua chunk failed to load (syntax error), a callback raised, or the
    /// per-frame instruction budget was exceeded (a Lua runtime error). Carries
    /// the VM's message. (Used by the native mlua backend.)
    #[error("lua error: {0}")]
    Lua(String),
    /// The per-frame fuel/instruction budget was exceeded (the experimental
    /// piccolo backend surfaces the runaway-loop guard as its own variant so
    /// the host can distinguish a runaway from a genuine script error).
    #[error("script exceeded the per-frame instruction budget")]
    Budget,
}

#[cfg(feature = "mlua-backend")]
impl From<mlua::Error> for ScriptError {
    fn from(e: mlua::Error) -> Self {
        Self::Lua(e.to_string())
    }
}

/// A control action a script requested (`emu.pause` / `saveState` / ...).
///
/// Drained by the host after `ScriptEngine::on_frame` and applied to the
/// emulator. Collected (not applied inline) so the host stays the single owner
/// of emulator-control + can gate state-mutating actions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlCmd {
    /// `emu.pause()` — request the host pause emulation.
    Pause,
    /// `emu.saveState(slot)` — save to a numbered slot.
    SaveState(u8),
    /// `emu.loadState(slot)` — load from a numbered slot.
    LoadState(u8),
    /// `emu.setInput(port, buttons)` — override a controller's button bitmask
    /// for the next frame (`port` 0/1; `buttons` is the standard NES bitmask).
    SetInput {
        /// Controller port (0 = P1, 1 = P2).
        port: u8,
        /// Standard NES button bitmask (A,B,Select,Start,Up,Down,Left,Right).
        buttons: u8,
    },
    /// v1.7.0 "Forge" Workstream B (B3) — `emu.takeScreenshot()` — request the
    /// host write the current framebuffer to a PNG (the host owns the `png`
    /// encoder + the screenshot directory; the script crate stays dep-free).
    /// Read-only side effect (a file write), so it is not gated by the
    /// write-lock (a screenshot can't perturb deterministic state).
    Screenshot,
}

/// v1.7.0 "Forge" Workstream B (B1) — a `TAStudio` editor action a script
/// requested via the `tastudio.*` Lua API.
///
/// Drained by the host (the frontend, which owns the live `TasEditor`) after
/// [`crate::ScriptEngine::on_frame`] and applied to the editor. Collected (not
/// applied inline) for the same reason as [`ControlCmd`]: the script crate has
/// no reference to the frontend's `TasEditor`, so the host stays the single
/// owner of the editor and gates every state-mutating action.
///
/// Every variant here is a **mutator** and is gated IDENTICALLY to `emu.write`
/// at the source — under a locked session (netplay / TAS replay / RA-hardcore)
/// the queue is never appended to, so a script can't perturb a deterministic /
/// replayed run. (`BizHawk` `TAStudioLuaLibrary` model.)
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum TasCmd {
    /// `tastudio.setrecording(bool)` / `togglerecording()` — set the editor's
    /// recording mode (`None` toggles it).
    SetRecording(Option<bool>),
    /// `tastudio.setplayback(frame)` — seek the editor cursor to a frame.
    SetPlaybackFrame(usize),
    /// `tastudio.setplayback(markerName)` — seek to a named marker's frame.
    SetPlaybackMarker(String),
    /// `tastudio.setlag(frame, bool)` — override a frame's lag verdict.
    SetLag {
        /// The frame whose lag verdict to set.
        frame: usize,
        /// The new lag verdict.
        lag: bool,
    },
    /// `tastudio.setmarker(frame, text)` — set or rename a marker.
    SetMarker {
        /// The frame to mark.
        frame: usize,
        /// The marker label.
        text: String,
    },
    /// `tastudio.removemarker(frame)` — clear a frame's marker.
    RemoveMarker(usize),
    /// `tastudio.submitinputchange(frame, port, buttons)` /
    /// `applyinputchanges()` — apply one queued atomic input edit. The Lua
    /// `submitinputchange` stages edits engine-side; `applyinputchanges` flushes
    /// them as a batch of these commands so the host re-seeks at most once.
    SetInput {
        /// The frame to edit.
        frame: usize,
        /// Controller port (0 = P1, 1 = P2).
        port: u8,
        /// Standard NES button bitmask for that frame.
        buttons: u8,
    },
    /// `tastudio.loadbranch(index)` — restore a saved branch. Branch numbers
    /// in every command are the script's own: from 1, as `getbranches`
    /// returns them.
    LoadBranch(usize),
    /// v3.8.0 — `tastudio.addbranch([text])`: fork the working timeline into
    /// a new branch, a child of the current one.
    AddBranch {
        /// The new branch's annotation (empty when not given).
        text: String,
    },
    /// v3.8.0 — `tastudio.savebranch(index)`: overwrite a branch with the
    /// working timeline.
    SaveBranch(usize),
    /// v3.8.0 — `tastudio.removebranch(index)`: delete a branch; its children
    /// move up to its parent.
    RemoveBranch(usize),
    /// v3.8.0 — `tastudio.mergebranch(from, into, first, last)`: copy a range
    /// of input frames from one timeline into another. Timeline `0` is the
    /// working one.
    MergeBranch {
        /// The timeline to copy from.
        from: usize,
        /// The timeline to copy into.
        into: usize,
        /// The first frame copied.
        first: usize,
        /// The last frame copied (inclusive).
        last: usize,
    },
    /// `tastudio.setbranchtext(index, text)` — set a branch's annotation.
    SetBranchText {
        /// The branch index.
        index: usize,
        /// The annotation text.
        text: String,
    },
}

/// v1.7.0 "Forge" Workstream B (B1/B2) — a read-only `TAStudio` editor snapshot.
///
/// Pushed into the engine each frame so the `tastudio.*` query API (`engaged`,
/// `getseekframe`, `islag`, `hasstate`, `getbranches`, ...) resolves against
/// current editor state without the script crate ever referencing the
/// frontend's `TasEditor`.
///
/// The same host-push pattern as [`crate::ScriptEngine::set_symbols`]: read-only
/// on the script side, never deterministic emulator state. When the editor is
/// closed the host pushes the default ([`TasSnapshot::engaged`] is `false`), and
/// every query returns its empty / `nil` form.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TasSnapshot {
    /// `true` when the `TAStudio` editor is open (`tastudio.engaged()`).
    pub engaged: bool,
    /// Whether the editor is in recording mode (`tastudio.getrecording()`).
    pub recording: bool,
    /// The editor cursor / seek frame (`tastudio.getseekframe()`).
    pub seek_frame: usize,
    /// The current piano-roll selection as `(first, last)` inclusive frame
    /// range, or `None` when nothing is selected (`tastudio.getselection()`).
    pub selection: Option<(usize, usize)>,
    /// Per-frame lag verdicts for the played prefix, one `bool` per emulated
    /// frame: `lag[f] == true` is a lag frame, `false` otherwise. The Lua
    /// `tastudio.islag(f)` accessor maps this to `Some(true)` / `Some(false)`
    /// for an in-range frame and `nil` for an index past the end (the `.get(f)`
    /// miss), so the Lua-visible verdict is tri-state while this field is a
    /// dense `bool` vector over the played prefix.
    pub lag: Vec<bool>,
    /// Frames that currently hold a greenzone save-state (`tastudio.hasstate`).
    pub state_frames: Vec<usize>,
    /// `(frame, label)` markers in ascending frame order
    /// (`tastudio.getmarker`).
    pub markers: Vec<(usize, String)>,
    /// Per-branch `(frame, text)` metadata (`tastudio.getbranches` /
    /// `getbranchtext`).
    pub branches: Vec<TasBranchInfo>,
    /// v3.8.0 — the branch the working timeline descends from, counted from 0
    /// (`tastudio.getcurrentbranch`, which counts from 1).
    pub current_branch: Option<usize>,
    /// v3.8.0 — the working timeline's input (timeline `0` of
    /// `tastudio.diffbranches`). Shared with the editor, not copied.
    pub input: Arc<Vec<FrameInput>>,
    /// The input log length, so `getbranchinput` / cursor math can bound-check.
    pub input_len: usize,
}

/// v1.7.0 "Forge" Workstream B (B1) — per-branch metadata in a [`TasSnapshot`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TasBranchInfo {
    /// The frame the branch was forked at.
    pub frame: usize,
    /// The branch's annotation text (`tastudio.getbranchtext`).
    pub text: String,
    /// v3.8.0 — the branch this one was forked from, counted from 0, or
    /// `None` for a root.
    pub parent: Option<usize>,
    /// The branch's input log, so `tastudio.getbranchinput(index, frame)` and
    /// `diffbranches` resolve without a re-push. Shared with the editor, not
    /// copied. Whole frames since v3.8.0 (it was the two controllers), so a
    /// diff sees the input `getbranchinput` does not return.
    pub input: Arc<Vec<FrameInput>>,
}

/// v1.7.0 "Forge" Workstream B (B2) — what a `tastudio.onqueryitem*` callback
/// returned for one piano-roll cell, drained by the host to paint the grid.
///
/// Pure overlay: the host renders these over the piano-roll `TableBuilder`; no
/// callback here can mutate emulator or editor state (the analysis-canvas
/// contract).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TasCellDecor {
    /// Background colour `0xRRGGBBAA` (`onqueryitembg`), or `None` to keep the
    /// default row colour.
    pub bg: Option<u32>,
    /// Replacement cell text (`onqueryitemtext`), or `None` for the default.
    pub text: Option<String>,
    /// An icon key (`onqueryitemicon`) the host's icon cache resolves, or
    /// `None`.
    pub icon: Option<String>,
}

/// One overlay draw command (`emu.drawText` / `drawRect` / `drawPixel`).
///
/// Drained by the host each frame and rendered through the egui pass. Pixel
/// coordinates are in NES framebuffer space (256x240). `color` is `0xRRGGBBAA`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DrawCmd {
    /// Text at `(x, y)`.
    Text {
        /// X (px).
        x: i32,
        /// Y (px).
        y: i32,
        /// `0xRRGGBBAA`.
        color: u32,
        /// The string.
        text: String,
    },
    /// Filled rectangle.
    Rect {
        /// X (px).
        x: i32,
        /// Y (px).
        y: i32,
        /// Width (px).
        w: i32,
        /// Height (px).
        h: i32,
        /// `0xRRGGBBAA`.
        color: u32,
    },
    /// A single pixel.
    Pixel {
        /// X (px).
        x: i32,
        /// Y (px).
        y: i32,
        /// `0xRRGGBBAA`.
        color: u32,
    },
    /// v2.1.10 "Creator Tools" (B9) — a straight line segment from `(x1, y1)` to
    /// `(x2, y2)`. The fourth HUD primitive (`emu.drawLine`) alongside text /
    /// rect / pixel: the natural building block for graph overlays, watch-value
    /// plots, and hitbox visualisers a TAS/analysis script wants to draw over
    /// the framebuffer. Pure overlay, so — like every other [`DrawCmd`] — it is
    /// NOT gated by the write-lock (drawing can never perturb deterministic
    /// emulator state; it only decorates the presented frame).
    Line {
        /// Start X (px).
        x1: i32,
        /// Start Y (px).
        y1: i32,
        /// End X (px).
        x2: i32,
        /// End Y (px).
        y2: i32,
        /// `0xRRGGBBAA`.
        color: u32,
    },
}

/// v1.7.0 "Forge" Workstream E1 — a host-mediated IPC request a script issued
/// via the `comm.*` table.
///
/// The defining property: **the script never gets a raw socket.** It issues one
/// of these high-level, fully-marshalled requests, the **host** (the frontend's
/// [`crate`]-external `script_host`) owns the actual TCP / HTTP / WebSocket /
/// memory-mapped-file connection, performs the I/O off the emulator lock, and
/// feeds the marshalled bytes/strings back via [`CommResult`]. This preserves
/// the Lua sandbox guarantee (no `io` / `os` / `package` / net) — the VM only
/// ever sees plain Lua values.
///
/// `comm.*` is a NEW non-deterministic input/output source, so every variant is
/// gated like `emu.write`: when the host sets
/// [`crate::ScriptEngine::set_writes_locked`] (netplay / TAS replay / record /
/// RA-hardcore) the command is dropped at the source and never queued. The core
/// synthesis never sees a `CommCmd`.
///
/// Only present when the crate's `script-ipc` feature is enabled; with the
/// feature off the `comm` table is not installed and this type is unused.
#[cfg(feature = "script-ipc")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommCmd {
    /// `comm.socketServerSend(data)` — send a string over the host's configured
    /// outbound TCP socket. Fire-and-forget (no per-call result).
    SocketSend(Vec<u8>),
    /// `comm.httpGet(url)` — issue an HTTP GET. The host fulfils it and pushes a
    /// [`CommResult::Http`] tagged with `id`.
    HttpGet {
        /// Correlation id the host echoes back in the [`CommResult`].
        id: u64,
        /// Target URL (host-validated; the script never opens a connection).
        url: String,
    },
    /// `comm.httpPost(url, body)` — issue an HTTP POST with `body`.
    HttpPost {
        /// Correlation id the host echoes back in the [`CommResult`].
        id: u64,
        /// Target URL (host-validated).
        url: String,
        /// Request body.
        body: String,
    },
    /// `comm.ws_open(url)` — open a WebSocket. The host owns the connection and
    /// reports readiness via [`CommResult::WsState`].
    WsOpen {
        /// Correlation id the host echoes back.
        id: u64,
        /// WebSocket URL.
        url: String,
    },
    /// `comm.ws_send(text)` — send a text frame over the open WebSocket.
    WsSend(String),
    /// `comm.ws_close()` — close the open WebSocket.
    WsClose,
    /// `comm.mmfWrite(name, data)` — write `data` into the named memory-mapped
    /// file the host owns.
    MmfWrite {
        /// Host-side memory-mapped-file identifier.
        name: String,
        /// Bytes to write.
        data: Vec<u8>,
    },
    /// `comm.mmfRead(name, len)` — request up to `len` bytes from the named MMF;
    /// the host pushes a [`CommResult::Mmf`] tagged with `id`.
    MmfRead {
        /// Correlation id the host echoes back.
        id: u64,
        /// Host-side memory-mapped-file identifier.
        name: String,
        /// Max bytes to read.
        len: u32,
    },
}

/// v1.7.0 "Forge" Workstream E1 — a result the **host** injects back into the
/// engine in response to an asynchronous [`CommCmd`].
///
/// The host performs the I/O off the emulator lock, then calls
/// [`crate::ScriptEngine::push_comm_result`] to deliver the marshalled value. On
/// the next pump the engine surfaces it to the script (e.g. via a polled
/// `comm.receive()` queue). The script only ever sees these plain values, never
/// a connection handle.
#[cfg(feature = "script-ipc")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommResult {
    /// Response to an [`CommCmd::HttpGet`] / [`CommCmd::HttpPost`].
    Http {
        /// The correlation id from the request.
        id: u64,
        /// HTTP status code (0 = host-side transport error).
        status: u16,
        /// Response body (empty on error).
        body: String,
    },
    /// A WebSocket lifecycle / inbound-message event.
    WsState {
        /// The correlation id from [`CommCmd::WsOpen`].
        id: u64,
        /// `true` once the socket is open, `false` on close/error.
        open: bool,
        /// An inbound text frame, if this event carries one.
        message: Option<String>,
    },
    /// Response to a [`CommCmd::MmfRead`].
    Mmf {
        /// The correlation id from the request.
        id: u64,
        /// The bytes read (empty on error).
        data: Vec<u8>,
    },
}

/// v1.7.0 "Forge" Workstream E2 — a host-automation verb a script issued via the
/// `client.*` table.
///
/// Like [`ControlCmd`], these are **collected, never applied inline** — the host
/// stays the single owner of window / tool / capture / cheat state and drains
/// them after [`crate::ScriptEngine::on_frame`]. State-changing verbs
/// (`RebootCore`, `AddCheat`, `RemoveCheat`) are gated like `emu.write`:
/// dropped at the source under a locked session. The observational verbs
/// (`Screenshot`, `SetWindowSize`, `SpeedMode`, `FrameSkip`, `PauseAv` …) are
/// host-presentation only and never perturb the deterministic core.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientCmd {
    /// `client.opentool(name)` — open a named tool window (debugger, cheats,
    /// tastudio, …). The host maps the name; an unknown name is a no-op.
    OpenTool(String),
    /// `client.screenshot()` — capture the current framebuffer to a file.
    Screenshot,
    /// `client.screenshottoclipboard()` — capture to the system clipboard.
    ScreenshotToClipboard,
    /// `client.setwindowsize(scale)` — set the integer window scale.
    SetWindowSize(u32),
    /// `client.speedmode(pct)` — set the emulation speed as a percentage
    /// (`100` = realtime). Presentation-only; never alters per-frame output.
    SpeedMode(u32),
    /// `client.frameskip(n)` — a render frame-skip request. The desktop host
    /// accepts it and deliberately ignores it (v2.9.7): every frame is
    /// rendered for accuracy, and presentation already shows only the latest
    /// frame, so there is nothing to skip. See `docs/scripting.md`.
    FrameSkip(u32),
    /// `client.reboot_core()` — power-cycle the running ROM. Gated like
    /// `emu.write` (it perturbs the run).
    RebootCore,
    /// `client.pause_av()` — pause A/V recording.
    PauseAv,
    /// `client.unpause_av()` — resume A/V recording.
    UnpauseAv,
    /// `client.addcheat(code)` — add a Game Genie code. Gated like `emu.write`.
    AddCheat(String),
    /// `client.removecheat(code)` — remove a Game Genie code. Gated like
    /// `emu.write`.
    RemoveCheat(String),
}
