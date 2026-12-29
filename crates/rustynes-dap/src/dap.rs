// SPDX-License-Identifier: GPL-3.0-or-later
//! The Debug Adapter Protocol server.
//!
//! Written from the Debug Adapter Protocol specification
//! (microsoft.github.io/debug-adapter-protocol): base protocol framing
//! (`Content-Length` header, blank line, JSON body), the request / response /
//! event message shapes, and the requests below. An editor launches the
//! adapter as a child process and speaks to it on stdin / stdout, so there is
//! no listener to secure; stderr carries diagnostics.
//!
//! | request | what it does here |
//! | --- | --- |
//! | `initialize` | capabilities (configuration done, function / instruction breakpoints, read memory, hover evaluation, instruction stepping) |
//! | `launch` | `program` (an iNES / NES 2.0 image), `debugInfo` (a cc65 `.dbg` or an llvm-mos ELF; default: `<program>.elf`, then `<stem>.dbg`), `sourceRoot`, `stopOnEntry`, `script` (a Lua script, the `lua` feature; `lua` module); then the `initialized` event |
//! | `setBreakpoints` / `setFunctionBreakpoints` / `setInstructionBreakpoints` | arm the core's exec breakpoints at a line's statement starts / a function's entry / an address |
//! | `configurationDone` | start running (or stop at entry) |
//! | `threads`, `stackTrace`, `scopes`, `variables` | the 6502 (thread 1) and, with a script, Lua (thread 2); the shadow call stack; Locals, Globals, Registers (with an expandable `DMC` entry: shift register, bits remaining, sample buffer, current address, bytes remaining, DMA pending) (Lua: Locals, Upvalues) |
//! | `continue`, `next`, `stepIn`, `stepOut`, `pause` | run, line steps (instruction steps with `granularity: "instruction"`), pause |
//! | `evaluate` | a variable name, a register name, or `$XXXX` / `0xXXXX` (one byte) |
//! | `readMemory` | side-effect-free CPU-bus bytes, base64 |
//! | `profile` (custom; `guest-profiler` feature) | the guest 6502 profiler: `action` `start` / `stop` / `report`, `top`; inclusive and exclusive cycles per `JSR` target and interrupt handler, and the last frame's totals |
//! | `disconnect` / `terminate` | end the session |
//!
//! While the machine runs, the server keeps reading: the engine's run loop
//! polls the request channel once per emulated frame (and per hook), so
//! `pause`, `setBreakpoints` and `disconnect` take effect within a frame.
//! A request that needs a stopped machine (`stackTrace`, `variables`, ...)
//! is answered with an error while it runs, as the specification allows.
//!
//! Nothing a client sends can write emulated memory or registers: there is
//! no `setVariable`, `setExpression`, `writeMemory` or `restart`. That keeps
//! a debugging session a pure observer of the program, on the determinism
//! contract (ADR 0049).

use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use base64::Engine as _;
use rustynes_core::Nes;
use serde_json::{Map, Value, json};

use crate::debuginfo::{DebugInfo, MAX_DEBUG_FILE_BYTES};
use crate::engine::{Engine, FrameView, StepKind, Stop};

/// The largest DAP message body accepted.
pub const MAX_MESSAGE_BYTES: usize = 1024 * 1024;
/// The largest ROM accepted.
pub const MAX_ROM_BYTES: u64 = 16 * 1024 * 1024;
/// The 6502 thread's id (the Lua thread is `lua::LUA_THREAD`).
pub(crate) const THREAD: i64 = 1;
/// `variablesReference` of the Globals scope.
const REF_GLOBALS: i64 = 1;
/// `variablesReference` of the Registers scope.
pub(crate) const REF_REGISTERS: i64 = 2;
/// `variablesReference` of the DMC entry inside Registers (v3.7.4 DB-1): the
/// channel's shift register, sample buffer, memory reader and DMA request.
const REF_DMC: i64 = 3;
/// `variablesReference` of frame `n`'s Locals is `REF_LOCALS + n`.
const REF_LOCALS: i64 = 1000;

/// Read one DAP message: headers up to a blank line, then exactly
/// `Content-Length` bytes of JSON. `Ok(None)` at a clean end of input.
///
/// # Errors
///
/// An I/O error, a missing or oversized `Content-Length`, or a body that is
/// not JSON.
pub fn read_message(r: &mut impl BufRead) -> io::Result<Option<Value>> {
    let mut len: Option<usize> = None;
    let mut saw_header = false;
    loop {
        let mut line = String::new();
        let mut limited = r.by_ref().take(1024);
        if limited.read_line(&mut line)? == 0 {
            return if saw_header {
                Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "end of input inside a header",
                ))
            } else {
                Ok(None)
            };
        }
        saw_header = true;
        // A line that filled the 1,024-byte window without its newline is
        // refused: read on, its remainder would be parsed as a header of its
        // own, so an overlong line could smuggle in a `Content-Length` or a
        // blank line and desynchronise the stream (Antigravity on #631).
        if !line.ends_with('\n') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "header line longer than 1,024 bytes, or cut off by the end of input",
            ));
        }
        let line = line.trim_end_matches(['\r', '\n']);
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            len =
                Some(v.trim().parse().map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidData, "bad Content-Length")
                })?);
        }
    }
    let len = len.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no Content-Length"))?;
    if len > MAX_MESSAGE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("message of {len} bytes exceeds {MAX_MESSAGE_BYTES}"),
        ));
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body)?;
    serde_json::from_slice(&body)
        .map(Some)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// Write one DAP message.
///
/// # Errors
///
/// An I/O error.
pub fn write_message(w: &mut impl Write, msg: &Value) -> io::Result<()> {
    let body = msg.to_string();
    write!(w, "Content-Length: {}\r\n\r\n{body}", body.len())?;
    w.flush()
}

/// Defaults the command line supplies for `launch` (a client's own
/// `launch` arguments override them).
#[derive(Clone, Debug, Default)]
pub struct Defaults {
    /// `--rom`.
    pub program: Option<PathBuf>,
    /// `--debug-info`.
    pub debug_info: Option<PathBuf>,
}

/// One thing read from the client.
pub(crate) enum Incoming {
    Message(Value),
    Bad(String),
    Eof,
}

/// The client's requests: the reader thread's channel, plus requests set
/// aside to be handled later (a Lua stop defers what needs the engine, which
/// is busy under it, and queues the end of the session when a client ends it
/// there). Shared between the server and the Lua stop handler, which never
/// read at the same time: the handler runs on the server's thread, inside an
/// engine call.
pub(crate) struct Inbox {
    rx: Receiver<Incoming>,
    deferred: VecDeque<Incoming>,
}

impl Inbox {
    /// The next request, blocking.
    pub(crate) fn recv(&mut self) -> Incoming {
        self.deferred
            .pop_front()
            .unwrap_or_else(|| self.rx.recv().unwrap_or(Incoming::Eof))
    }

    /// Whether a Lua stop set requests aside.
    const fn has_deferred(&self) -> bool {
        !self.deferred.is_empty()
    }

    /// The next request from the client, if one is waiting.
    fn try_recv(&self) -> Option<Incoming> {
        match self.rx.try_recv() {
            Ok(m) => Some(m),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Incoming::Eof),
        }
    }

    /// The next request from the client, blocking, leaving the set-aside
    /// ones for the server (a Lua stop reads with this: what it defers must
    /// not come straight back to it).
    #[cfg(feature = "lua")]
    pub(crate) fn recv_fresh(&self) -> Incoming {
        self.rx.recv().unwrap_or(Incoming::Eof)
    }

    /// Drop every request set aside (the session is ending from a Lua stop:
    /// nothing may be answered after `terminated`).
    #[cfg(feature = "lua")]
    pub(crate) fn clear_deferred(&mut self) {
        self.deferred.clear();
    }

    /// Take every request set aside, in order.
    #[cfg(feature = "lua")]
    pub(crate) fn take_deferred(&mut self) -> Vec<Incoming> {
        self.deferred.drain(..).collect()
    }

    /// Set a request aside for the server.
    #[cfg(feature = "lua")]
    pub(crate) fn defer(&mut self, m: Incoming) {
        self.deferred.push_back(m);
    }
}

/// The outbound message channel. Bounded: when a client stops reading,
/// senders wait (as the synchronous writes before v3.7.4 did) rather than
/// queueing script output without limit.
pub(crate) type Out = SyncSender<Value>;

/// Messages the writer may hold before a sender waits.
const OUT_QUEUE: usize = 1024;

/// The shared [`Inbox`].
pub(crate) type SharedInbox = Arc<Mutex<Inbox>>;

/// Lock, ignoring poisoning (a panicked holder left plain data).
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the machine is doing between requests.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Mode {
    Stopped,
    Continue,
    Line(StepKind),
    Instruction,
}

/// Serve one debug session on `input` / `output` until the client
/// disconnects or the input ends.
///
/// The calling thread writes: every message goes through one bounded channel
/// to it, numbered (`seq`) in the order it was sent, while the session itself
/// (the server, the engine and a Lua script) runs on a scoped thread. Both the
/// server and a Lua stop handler send (see the `lua` module), and a Lua stop
/// blocks the session thread, so the writing cannot happen there. Keeping
/// the writer on the caller's thread leaves `output` free of a `Send` bound.
///
/// # Errors
///
/// An I/O error writing to `output` (reported first), else one from the
/// session.
pub fn serve<R: Read + Send + 'static>(
    input: R,
    output: &mut impl Write,
    defaults: Defaults,
) -> io::Result<()> {
    let (tx, rx) = mpsc::channel();
    let numbering = Arc::new(Numbering::default());
    let reader_numbering = numbering.clone();
    // The writer wakes the server (and a Lua stop) with this if the output
    // fails, so neither waits on a client it can no longer answer.
    let wake = tx.clone();
    std::thread::Builder::new()
        .name("dap-reader".into())
        .spawn(move || {
            let mut r = BufReader::new(input);
            loop {
                match read_message(&mut r) {
                    Ok(Some(mut v)) => {
                        reader_numbering.incoming(&mut v);
                        if tx.send(Incoming::Message(v)).is_err() {
                            return;
                        }
                    }
                    Ok(None) => {
                        let _ = tx.send(Incoming::Eof);
                        return;
                    }
                    Err(e) => {
                        let fatal = e.kind() != io::ErrorKind::InvalidData;
                        let _ = tx.send(if fatal {
                            Incoming::Eof
                        } else {
                            Incoming::Bad(e.to_string())
                        });
                        if fatal {
                            return;
                        }
                    }
                }
            }
        })?;
    let (otx, orx) = mpsc::sync_channel::<Value>(OUT_QUEUE);
    std::thread::scope(|scope| {
        let session = std::thread::Builder::new()
            .name("dap-session".into())
            .spawn_scoped(scope, move || -> io::Result<()> {
                let mut s = Server {
                    out: otx.clone(),
                    inbox: Arc::new(Mutex::new(Inbox {
                        rx,
                        deferred: VecDeque::new(),
                    })),
                    engine: None,
                    mode: Mode::Stopped,
                    at_stop: false,
                    stop_on_entry: false,
                    defaults,
                    bp_ids: Arc::new(AtomicI64::new(0)),
                    stack: Vec::new(),
                    #[cfg(feature = "lua")]
                    lua: None,
                };
                let result = s.run();
                // The engine (and the script it holds) goes before the
                // marker, so nothing it still sends is cut off. `Null` ends
                // the writer even if a sender clone outlived the server.
                drop(s);
                let _ = otx.send(Value::Null);
                result
            })?;
        // A panicking `output` unwinds out of this closure, and the scope
        // then joins the session before re-raising the panic. Wake the
        // session on the way out (as a failed write does below) so the join
        // cannot wait for good on a client that will never be answered.
        let _wake_on_unwind = WakeOnUnwind(&wake);
        let mut seq: i64 = 0;
        let mut written = Ok(());
        for mut msg in &orx {
            if msg.is_null() {
                break;
            }
            seq += 1;
            msg["seq"] = json!(seq);
            numbering.outgoing(&mut msg);
            if let Err(e) = write_message(output, &msg) {
                // Wake the session (the server's or a Lua stop's read) so it
                // ends instead of waiting on a client it cannot answer.
                let _ = wake.send(Incoming::Eof);
                written = Err(e);
                break;
            }
        }
        // Dropped before the join: a session blocked on a full queue sees the
        // channel close and ends.
        drop(orx);
        let result = session
            .join()
            .unwrap_or_else(|_| Err(io::Error::other("the DAP session thread panicked")));
        written.and(result)
    })
}

/// How the client numbers lines and columns (`initialize`'s `linesStartAt1` and
/// `columnsStartAt1`, both true unless it says otherwise).
///
/// Everything inside the adapter counts from 1, as the debug information and
/// Lua do. The conversion sits at the two ends of the connection, the reader
/// and the writer, so no request handler has to know about it. The reader
/// applies `initialize` before it reads the next message, and the client sends
/// nothing with a line in it before that.
#[derive(Default)]
struct Numbering {
    lines_from_0: AtomicBool,
    columns_from_0: AtomicBool,
}

impl Numbering {
    fn incoming(&self, msg: &mut Value) {
        let command = msg.get("command").and_then(Value::as_str);
        if command == Some("initialize") {
            let from_0 = |key: &str| {
                msg.get("arguments")
                    .and_then(|a| a.get(key))
                    .and_then(Value::as_bool)
                    == Some(false)
            };
            self.lines_from_0
                .store(from_0("linesStartAt1"), Ordering::Release);
            self.columns_from_0
                .store(from_0("columnsStartAt1"), Ordering::Release);
        } else if msg.get("type").and_then(Value::as_str) == Some("request")
            && command == Some("setBreakpoints")
            && self.lines_from_0.load(Ordering::Acquire)
        {
            let up = |v: &mut Value| {
                if let Some(n) = v.as_u64().and_then(|n| n.checked_add(1)) {
                    *v = json!(n);
                }
            };
            let Some(args) = msg.get_mut("arguments") else {
                return;
            };
            if let Some(list) = args.get_mut("breakpoints").and_then(Value::as_array_mut) {
                list.iter_mut()
                    .filter_map(|b| b.get_mut("line"))
                    .for_each(up);
            }
            if let Some(list) = args.get_mut("lines").and_then(Value::as_array_mut) {
                list.iter_mut().for_each(up);
            }
        }
    }

    fn outgoing(&self, msg: &mut Value) {
        let lines = self.lines_from_0.load(Ordering::Acquire);
        let columns = self.columns_from_0.load(Ordering::Acquire);
        if !(lines || columns) || msg.get("type").and_then(Value::as_str) != Some("response") {
            return;
        }
        let Some(body) = msg.get_mut("body") else {
            return;
        };
        // 0 stands for "no source" here and stays 0.
        let down = |item: &mut Value, key: &str| {
            if let Some(v) = item.get_mut(key)
                && let Some(n) = v.as_u64().and_then(|n| n.checked_sub(1))
            {
                *v = json!(n);
            }
        };
        for list in ["stackFrames", "breakpoints"] {
            let Some(items) = body.get_mut(list).and_then(Value::as_array_mut) else {
                continue;
            };
            for item in items {
                if lines {
                    down(item, "line");
                }
                if columns {
                    down(item, "column");
                }
            }
        }
    }
}

/// Sends [`Incoming::Eof`] when dropped during a panic, so the session
/// thread a panicking writer leaves behind ends and the scope's join returns
/// (and re-raises the panic). An ordinary exit sends nothing: the writer's
/// own error path, or the session's end, already covers it.
struct WakeOnUnwind<'a>(&'a mpsc::Sender<Incoming>);

impl Drop for WakeOnUnwind<'_> {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let _ = self.0.send(Incoming::Eof);
        }
    }
}

impl Server {
    /// Whether a client resumed from a Lua stop since this was last asked.
    fn take_superseded(&self) -> bool {
        self.engine
            .as_ref()
            .is_some_and(|e| e.supersede_flag().swap(false, Ordering::Relaxed))
    }

    /// Whether a client ended the session from a Lua stop.
    #[cfg(feature = "lua")]
    fn lua_aborted(&self) -> bool {
        self.lua.as_ref().is_some_and(crate::lua::LuaSide::aborted)
    }

    /// Without the `lua` feature no Lua stop can end the session.
    #[cfg(not(feature = "lua"))]
    #[allow(clippy::unused_self)] // the same call shape as the `lua` build
    const fn lua_aborted(&self) -> bool {
        false
    }
}

/// Whether a request names the Lua thread (v3.7.4 `DB-4`).
#[cfg(feature = "lua")]
fn is_lua_thread(req: &Value) -> bool {
    req.get("arguments")
        .and_then(|a| a.get("threadId"))
        .and_then(Value::as_i64)
        == Some(crate::lua::LUA_THREAD)
}

/// Whether the 6502 stops, and the client is told, when a run has ended with
/// `stop`. `superseded`: the client resumed every thread from a Lua stop inside
/// the run. `stepping`: the run was a step, and still is one. `pause`: what ended
/// the run is a request to pause the 6502.
///
/// This is the one place that decides it. A request that arrived during the run
/// is handled afterwards either way.
const fn reports_stop(stop: Stop, superseded: bool, stepping: bool, pause: bool) -> bool {
    match stop {
        // Reasons of the machine's or the user's own.
        Stop::Breakpoint | Stop::Jam | Stop::Entry => true,
        // The step's.
        Stop::Step | Stop::StepLimit => !superseded,
        // The engine returned for a request, or a frame hook put a step on another
        // timeline. A `pause` makes its own stop when
        // it is handled. Any other ends a step, and lets a machine that was
        // running freely run on.
        Stop::Pause => stepping && !superseded && !pause,
    }
}

/// Whether the client asks to pause the 6502.
fn is_machine_pause(incoming: &Incoming) -> bool {
    matches!(incoming, Incoming::Message(req)
        if req.get("type").and_then(Value::as_str) == Some("request")
            && req.get("command").and_then(Value::as_str) == Some("pause")
            && !is_lua_thread(req))
}

/// Without the `lua` feature there is no Lua thread.
#[cfg(not(feature = "lua"))]
const fn is_lua_thread(_req: &Value) -> bool {
    false
}

/// The `response` message for `req`.
pub(crate) fn response(req: &Value, result: Result<Value, String>) -> Value {
    let mut msg = json!({
        "type": "response",
        "request_seq": req.get("seq").cloned().unwrap_or_else(|| json!(0)),
        "command": req.get("command").cloned().unwrap_or_else(|| json!("")),
    });
    match result {
        Ok(body) => {
            msg["success"] = json!(true);
            msg["body"] = body;
        }
        Err(message) => {
            msg["success"] = json!(false);
            msg["message"] = json!(message);
        }
    }
    msg
}

/// The Registers scope's variables.
// `a` / `x` / `y` / `s` / `p` are the 6502's register names.
#[allow(clippy::many_single_char_names)]
pub(crate) fn registers(a: u8, x: u8, y: u8, p: u8, s: u8, pc: u16) -> Vec<Value> {
    let flags: String = "NV-BDIZC"
        .chars()
        .enumerate()
        .map(|(i, c)| {
            if p & (0x80 >> i) != 0 {
                c
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect();
    [
        ("A", format!("${a:02X}")),
        ("X", format!("${x:02X}")),
        ("Y", format!("${y:02X}")),
        ("P", format!("${p:02X} {flags}")),
        ("S", format!("${s:02X}")),
        ("PC", format!("${pc:04X}")),
    ]
    .into_iter()
    .map(|(name, value)| json!({"name": name, "value": value, "variablesReference": 0}))
    .collect()
}

struct Server {
    out: Out,
    inbox: SharedInbox,
    engine: Option<Engine>,
    mode: Mode,
    /// Whether the machine sits where it last STOPPED, so the next continue
    /// steps off that instruction ([`Engine::resume`]) rather than checking it
    /// for a breakpoint first ([`Engine::proceed`]). Set by every stop, and
    /// cleared by the first run that follows.
    at_stop: bool,
    stop_on_entry: bool,
    defaults: Defaults,
    /// Breakpoint ids, shared with a Lua stop (which answers the script's
    /// `setBreakpoints` itself), so ids never collide.
    bp_ids: Arc<AtomicI64>,
    /// The stack as of the last stop (frame ids index it).
    stack: Vec<FrameView>,
    /// The launched Lua script, if any (v3.7.4 `DB-4`).
    #[cfg(feature = "lua")]
    lua: Option<crate::lua::LuaSide>,
}

/// The outcome of handling one request.
enum Flow {
    Go,
    Quit,
}

pub(crate) fn arg<'a>(args: Option<&'a Map<String, Value>>, key: &str) -> Option<&'a Value> {
    args.and_then(|a| a.get(key))
}

pub(crate) fn read_bounded(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    // A client names these paths; a FIFO would block `open` until a writer
    // appears and a device streams to the bound (Antigravity on #631).
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() {
        return Err(format!("{}: not a regular file", path.display()));
    }
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if bytes.len() as u64 > max {
        return Err(format!("{}: larger than {max} bytes", path.display()));
    }
    Ok(bytes)
}

/// A `Breakpoint` body for an address-armed breakpoint.
fn address_breakpoint(id: i64, addr: Option<u16>, why: &str) -> Value {
    addr.map_or_else(
        || json!({"id": id, "verified": false, "message": why}),
        |a| json!({"id": id, "verified": true, "instructionReference": format!("0x{a:04X}")}),
    )
}

fn parse_addr(s: &str) -> Option<u16> {
    let s = s.trim();
    let hex = s
        .strip_prefix('$')
        .or_else(|| s.strip_prefix("0x"))
        .or_else(|| s.strip_prefix("0X"))?;
    u16::from_str_radix(hex, 16).ok()
}

impl Server {
    fn send(&self, msg: Value) -> io::Result<()> {
        self.out
            .send(msg)
            .map_err(|_| io::Error::new(io::ErrorKind::BrokenPipe, "the DAP output closed"))
    }

    // `body` is moved into the message; clippy cannot see through `json!`.
    #[allow(clippy::needless_pass_by_value)]
    fn event(&self, event: &str, body: Value) -> io::Result<()> {
        self.send(json!({"type": "event", "event": event, "body": body}))
    }

    fn respond(&self, req: &Value, result: Result<Value, String>) -> io::Result<()> {
        self.send(response(req, result))
    }

    fn output(&self, text: &str) -> io::Result<()> {
        self.event(
            "output",
            json!({"category": "console", "output": format!("{text}\n")}),
        )
    }

    fn run(&mut self) -> io::Result<()> {
        loop {
            // Requests a Lua stop set aside all go before the machine runs on.
            #[cfg(feature = "lua")]
            if self.drain_deferred()? {
                return Ok(());
            }
            let incoming = if self.mode == Mode::Stopped || self.engine.is_none() {
                lock(&self.inbox).recv()
            } else {
                // Running: execute until a stop or until a request arrives.
                let mut pending: Option<Incoming> = None;
                let inbox = self.inbox.clone();
                #[cfg(feature = "lua")]
                let (lua, out) = (self.lua.as_ref(), &self.out);
                let mut poll = || {
                    if pending.is_none() {
                        let inbox = lock(&inbox);
                        // Set aside at a Lua stop inside this run: those come
                        // before anything the client sent later, and are taken
                        // together below.
                        if inbox.has_deferred() {
                            return true;
                        }
                        pending = inbox.try_recv();
                        drop(inbox);
                        // A `pause` of the Lua thread is for the script alone:
                        // answered here, it neither stops the machine nor ends
                        // a step of it.
                        #[cfg(feature = "lua")]
                        if let Some(Incoming::Message(req)) = &pending
                            && let Some(lua) = lua.filter(|l| l.alive())
                            && req.get("type").and_then(Value::as_str) == Some("request")
                            && req.get("command").and_then(Value::as_str) == Some("pause")
                            && is_lua_thread(req)
                        {
                            lua.pause();
                            // A closed output ends the session on the next send.
                            let _ = out.send(response(req, Ok(json!({}))));
                            pending = None;
                        }
                    }
                    pending.is_some()
                };
                let engine = self.engine.as_mut().unwrap_or_else(|| unreachable!());
                let from_stop = std::mem::replace(&mut self.at_stop, false);
                let stop = match self.mode {
                    Mode::Continue if from_stop => engine.resume(&mut poll),
                    Mode::Continue => engine.proceed(&mut poll),
                    Mode::Line(kind) => engine.step_line(kind, &mut poll),
                    Mode::Instruction => engine.step_instruction(),
                    Mode::Stopped => unreachable!(),
                };
                // A client that ended the session from a Lua stop inside
                // this run has had its `terminated`: nothing more is sent.
                if self.lua_aborted() {
                    return Ok(());
                }
                // What a Lua stop inside this run set aside is answered before
                // this run's own stop is reported, and before `pending`, which
                // the client sent later.
                #[cfg(feature = "lua")]
                let stop = {
                    let deferred = lock(&self.inbox).has_deferred();
                    if self.drain_deferred()? {
                        return Ok(());
                    }
                    // One of them may have removed the very breakpoint this run
                    // ended on (`T-DAP-DEFERRED-BP-RACE`). The client did that
                    // before it let the machine go on, so it is no stop: the
                    // run ended for the requests, as at any other address.
                    let gone = self.engine.as_ref().is_some_and(|e| !e.on_breakpoint());
                    if deferred && stop == Stop::Breakpoint && gone {
                        Stop::Pause
                    } else {
                        stop
                    }
                };
                // The client resumed every thread from that Lua stop, so a step
                // of the 6502 that was in progress is over and the machine
                // runs.
                let superseded = self.take_superseded();
                if superseded {
                    self.mode = Mode::Continue;
                }
                let stepping = self.mode != Mode::Continue;
                let pause = pending.as_ref().is_some_and(is_machine_pause);
                if reports_stop(stop, superseded, stepping, pause) {
                    self.stopped(stop)?;
                }
                let Some(m) = pending else { continue };
                m
            };
            if matches!(self.handle(incoming)?, Flow::Quit) {
                return Ok(());
            }
        }
    }

    /// Handle one thing read from the client.
    fn handle(&mut self, incoming: Incoming) -> io::Result<Flow> {
        match incoming {
            Incoming::Eof => Ok(Flow::Quit),
            Incoming::Bad(e) => {
                eprintln!("rustynes-dap: ignoring a malformed message: {e}");
                Ok(Flow::Go)
            }
            Incoming::Message(req) => {
                if req.get("type").and_then(Value::as_str) != Some("request") {
                    return Ok(Flow::Go);
                }
                self.request(&req)
            }
        }
    }

    /// Handle every request a Lua stop set aside, in order, before the
    /// machine runs again: requests that changed 6502 breakpoints take effect
    /// before the next instruction, and each is answered before any later
    /// stop. `true` when one of them ends the session.
    #[cfg(feature = "lua")]
    fn drain_deferred(&mut self) -> io::Result<bool> {
        let deferred = lock(&self.inbox).take_deferred();
        for m in deferred {
            if matches!(self.handle(m)?, Flow::Quit) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn stopped(&mut self, stop: Stop) -> io::Result<()> {
        self.mode = Mode::Stopped;
        self.at_stop = true;
        let (reason, description) = match stop {
            Stop::Breakpoint => ("breakpoint", None),
            Stop::Step => ("step", None),
            Stop::Pause => ("pause", None),
            Stop::Entry => ("entry", None),
            Stop::Jam => (
                "exception",
                Some("the CPU executed a JAM opcode and halted"),
            ),
            Stop::StepLimit => (
                "step",
                Some("the line did not finish within the step limit; stopped where it was"),
            ),
        };
        if let Some(e) = self.engine.as_mut() {
            self.stack = e.stack();
        }
        let mut body = json!({"reason": reason, "threadId": THREAD, "allThreadsStopped": true});
        if let Some(d) = description {
            body["description"] = json!(d);
            body["text"] = json!(d);
        }
        self.event("stopped", body)
    }

    // One arm per DAP command reads more plainly than the arms spread across
    // helpers.
    #[allow(clippy::too_many_lines)]
    fn request(&mut self, req: &Value) -> io::Result<Flow> {
        let command = req.get("command").and_then(Value::as_str).unwrap_or("");
        let args = req.get("arguments").and_then(Value::as_object);
        let running = self.mode != Mode::Stopped;
        let needs_stop = matches!(
            command,
            "stackTrace"
                | "scopes"
                | "variables"
                | "evaluate"
                | "readMemory"
                | "next"
                | "stepIn"
                | "stepOut"
                | "continue"
        );
        // v3.7.4 DB-3: `profile` exists only with the feature; without it the
        // request falls through to "not supported", running or not.
        let needs_stop = needs_stop || (cfg!(feature = "guest-profiler") && command == "profile");
        if needs_stop && running {
            self.respond(req, Err("the program is running; pause it first".into()))?;
            return Ok(Flow::Go);
        }
        if needs_stop && self.engine.is_none() {
            self.respond(req, Err("no program launched".into()))?;
            return Ok(Flow::Go);
        }
        match command {
            "initialize" => {
                self.respond(
                    req,
                    Ok(json!({
                        "supportsConfigurationDoneRequest": true,
                        "supportsFunctionBreakpoints": true,
                        "supportsInstructionBreakpoints": true,
                        "supportsReadMemoryRequest": true,
                        "supportsEvaluateForHovers": true,
                        "supportsSteppingGranularity": true,
                        "supportsTerminateRequest": true,
                        "supportsSetVariable": false,
                        "supportsRestartRequest": false,
                    })),
                )?;
            }
            "launch" => {
                let result = self.launch(args);
                let ok = result.is_ok();
                self.respond(req, result.map(|()| json!({})))?;
                if ok {
                    let summary = self.summary();
                    self.output(&summary)?;
                    self.event("initialized", json!({}))?;
                }
            }
            "attach" => {
                self.respond(req, Err("attach is not supported: use launch".into()))?;
            }
            "setBreakpoints" => {
                #[cfg(feature = "lua")]
                if let Some(r) = self.set_lua_breakpoints(args) {
                    self.respond(req, Ok(r))?;
                    return Ok(Flow::Go);
                }
                let r = self.set_breakpoints(args);
                self.respond(req, r)?;
            }
            "setFunctionBreakpoints" => {
                let r = self.set_function_breakpoints(args);
                self.respond(req, r)?;
            }
            "setInstructionBreakpoints" => {
                let r = self.set_instruction_breakpoints(args);
                self.respond(req, r)?;
            }
            "setExceptionBreakpoints" => {
                self.respond(req, Ok(json!({"breakpoints": []})))?;
            }
            "configurationDone" => {
                self.respond(req, Ok(json!({})))?;
                // The script's top level runs now, after the client set its
                // breakpoints; a stop there is served before this returns.
                #[cfg(feature = "lua")]
                if let (Some(lua), Some(engine)) = (self.lua.as_mut(), self.engine.as_mut()) {
                    lua.start(engine, &self.out);
                    // No step was in progress under a top-level stop.
                    engine.supersede_flag().store(false, Ordering::Relaxed);
                    if lua.aborted() {
                        return Ok(Flow::Quit);
                    }
                }
                // Requests a top-level Lua stop set aside (6502 breakpoint
                // changes) are handled now, before the first frame runs, so
                // that frame already has them.
                #[cfg(feature = "lua")]
                if self.drain_deferred()? {
                    return Ok(Flow::Quit);
                }
                if self.engine.is_some() {
                    if self.stop_on_entry {
                        self.stopped(Stop::Entry)?;
                    } else {
                        self.mode = Mode::Continue;
                    }
                }
            }
            "threads" => {
                #[allow(unused_mut)]
                let mut threads = vec![json!({"id": THREAD, "name": "6502"})];
                #[cfg(feature = "lua")]
                if self.lua.as_ref().is_some_and(crate::lua::LuaSide::alive) {
                    threads.push(json!({"id": crate::lua::LUA_THREAD, "name": "Lua"}));
                }
                self.respond(req, Ok(json!({"threads": threads})))?;
            }
            "stackTrace" => {
                // The Lua thread has frames only while it is stopped, and that
                // stop is served inside the script (`lua` module).
                let r = if arg(args, "threadId")
                    .and_then(Value::as_i64)
                    .unwrap_or(THREAD)
                    == THREAD
                {
                    Ok(self.stack_trace(args))
                } else {
                    Ok(json!({"stackFrames": [], "totalFrames": 0}))
                };
                self.respond(req, r)?;
            }
            "scopes" => {
                let frame = arg(args, "frameId").and_then(Value::as_i64).unwrap_or(0);
                let r = if usize::try_from(frame).is_ok_and(|f| f < self.stack.len()) {
                    Ok(json!({"scopes": [
                        {"name": "Locals", "presentationHint": "locals", "variablesReference": REF_LOCALS + frame, "expensive": false},
                        {"name": "Globals", "variablesReference": REF_GLOBALS, "expensive": false},
                        {"name": "Registers", "presentationHint": "registers", "variablesReference": REF_REGISTERS, "expensive": false},
                    ]}))
                } else {
                    Err(format!("no frame {frame}"))
                };
                self.respond(req, r)?;
            }
            "variables" => {
                let r = self.variables(args);
                self.respond(req, r)?;
            }
            "evaluate" => {
                let r = self.evaluate(args);
                self.respond(req, r)?;
            }
            "readMemory" => {
                let r = self.read_memory(args);
                self.respond(req, r)?;
            }
            #[cfg(feature = "guest-profiler")]
            "profile" => {
                let r = self.profile(args);
                self.respond(req, r)?;
            }
            "continue" => {
                self.respond(req, Ok(json!({"allThreadsContinued": true})))?;
                self.mode = Mode::Continue;
            }
            #[cfg(feature = "lua")]
            "next" | "stepIn" | "stepOut"
                if self.lua.is_some()
                    && arg(args, "threadId").and_then(Value::as_i64)
                        == Some(crate::lua::LUA_THREAD) =>
            {
                // A step of the Lua thread while the machine is stopped and the
                // script is not: stop at the script's next line, wherever the
                // machine is when it runs.
                if self.lua.as_ref().is_some_and(crate::lua::LuaSide::alive) {
                    self.respond(req, Ok(json!({})))?;
                    if let Some(lua) = &self.lua {
                        lua.step();
                    }
                    self.mode = Mode::Continue;
                } else {
                    self.respond(req, Err("the Lua thread has exited".into()))?;
                }
            }
            "next" | "stepIn" | "stepOut" => {
                let instruction =
                    arg(args, "granularity").and_then(Value::as_str) == Some("instruction");
                self.respond(req, Ok(json!({})))?;
                self.mode = match (command, instruction) {
                    ("stepOut", _) => Mode::Line(StepKind::Out),
                    (_, true) => Mode::Instruction,
                    ("next", false) => Mode::Line(StepKind::Over),
                    _ => Mode::Line(StepKind::In),
                };
            }
            #[cfg(feature = "lua")]
            "pause"
                if self.lua.is_some()
                    && arg(args, "threadId").and_then(Value::as_i64)
                        == Some(crate::lua::LUA_THREAD) =>
            {
                // Pause the script, not the machine: it stops at its next line.
                if self.lua.as_ref().is_some_and(crate::lua::LuaSide::alive) {
                    self.respond(req, Ok(json!({})))?;
                    if let Some(lua) = &self.lua {
                        lua.pause();
                    }
                } else {
                    self.respond(req, Err("the Lua thread has exited".into()))?;
                }
            }
            "pause" => {
                self.respond(req, Ok(json!({})))?;
                if self.engine.is_some() && running {
                    self.stopped(Stop::Pause)?;
                }
            }
            "disconnect" | "terminate" => {
                self.respond(req, Ok(json!({})))?;
                self.event("terminated", json!({}))?;
                return Ok(Flow::Quit);
            }
            other => {
                self.respond(
                    req,
                    Err(format!("`{other}` is not supported by rustynes-dap")),
                )?;
            }
        }
        Ok(Flow::Go)
    }

    fn summary(&self) -> String {
        self.engine.as_ref().and_then(Engine::info).map_or_else(
            || "rustynes-dap: no debug information; instruction-level debugging only".into(),
            |i| {
                format!(
                    "rustynes-dap: {:?} debug information: {} source files, {} functions, {} globals, {} statement starts",
                    i.format,
                    i.files.len(),
                    i.functions.len(),
                    i.globals.len(),
                    i.stmts.len()
                )
            },
        )
    }

    fn launch(&mut self, args: Option<&Map<String, Value>>) -> Result<(), String> {
        let program = arg(args, "program")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .or_else(|| self.defaults.program.clone())
            .ok_or("launch needs `program` (an .nes file)")?;
        let debug = arg(args, "debugInfo")
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .or_else(|| self.defaults.debug_info.clone())
            .or_else(|| {
                let elf = PathBuf::from(format!("{}.elf", program.display()));
                let dbg = program.with_extension("dbg");
                [elf, dbg].into_iter().find(|p| p.is_file())
            });
        let rom = read_bounded(&program, MAX_ROM_BYTES)?;
        let nes = Nes::from_rom(&rom).map_err(|e| format!("{}: {e}", program.display()))?;
        let info = match &debug {
            Some(path) => {
                let bytes = read_bounded(path, MAX_DEBUG_FILE_BYTES)?;
                let root = arg(args, "sourceRoot")
                    .and_then(Value::as_str)
                    .map(PathBuf::from)
                    .or_else(|| path.parent().map(Path::to_path_buf))
                    .unwrap_or_default();
                Some(
                    DebugInfo::load(&bytes, &root)
                        .map_err(|e| format!("{}: {e}", path.display()))?,
                )
            }
            None => None,
        };
        let script = match arg(args, "script") {
            None | Some(Value::Null) => None,
            Some(Value::String(p)) => Some(PathBuf::from(p)),
            Some(_) => return Err("`script` must be a path (a string)".into()),
        };
        #[cfg(feature = "lua")]
        {
            self.lua = match &script {
                Some(path) => Some(crate::lua::LuaSide::launch(
                    path,
                    self.inbox.clone(),
                    self.out.clone(),
                    self.bp_ids.clone(),
                )?),
                None => None,
            };
        }
        #[cfg(not(feature = "lua"))]
        if script.is_some() {
            return Err(
                "this rustynes-dap was built without Lua support (the `lua` feature)".into(),
            );
        }
        self.stop_on_entry = arg(args, "stopOnEntry")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        self.engine = Some(Engine::new(nes, info));
        self.mode = Mode::Stopped;
        Ok(())
    }

    fn next_bp_id(&self) -> i64 {
        self.bp_ids.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// `setBreakpoints` on the launched script's source: its line
    /// breakpoints. `None` when the source is not the script.
    #[cfg(feature = "lua")]
    fn set_lua_breakpoints(&self, args: Option<&Map<String, Value>>) -> Option<Value> {
        let source = arg(args, "source").cloned().unwrap_or_else(|| json!({}));
        let path = source.get("path").and_then(Value::as_str).unwrap_or("");
        let lua = self.lua.as_ref().filter(|l| l.is_script(path))?;
        let lines = crate::lua::within_script(crate::lua::requested_lines(args), lua.line_count());
        lua.set_breakpoints(&crate::lua::valid_lines(&lines));
        let first = self
            .bp_ids
            .fetch_add(i64::try_from(lines.len()).unwrap_or(0), Ordering::Relaxed);
        Some(crate::lua::lua_breakpoints(
            &lines,
            &source,
            first,
            lua.alive(),
        ))
    }

    fn set_breakpoints(&mut self, args: Option<&Map<String, Value>>) -> Result<Value, String> {
        let source = arg(args, "source").cloned().unwrap_or_else(|| json!({}));
        let path = source.get("path").and_then(Value::as_str).unwrap_or("");
        // `breakpoints[].line` is the current form; `lines` the deprecated one.
        let numbers: Vec<u64> = arg(args, "breakpoints")
            .and_then(Value::as_array)
            .map_or_else(
                || {
                    arg(args, "lines")
                        .and_then(Value::as_array)
                        .map_or_default(|ls| ls.iter().filter_map(Value::as_u64).collect())
                },
                |bps| {
                    bps.iter()
                        .filter_map(|b| b.get("line").and_then(Value::as_u64))
                        .collect()
                },
            );
        let lines: Vec<u32> = numbers
            .into_iter()
            .filter_map(|l| u32::try_from(l).ok())
            .collect();
        let engine = self.engine.as_mut().ok_or("no program launched")?;
        let file = engine.info().and_then(|i| i.file_for_path(path));
        let resolved = match file {
            Some(f) => engine.set_source_breakpoints(f, &lines)?,
            None => vec![None; lines.len()],
        };
        let mut out = Vec::new();
        for (req, got) in lines.iter().zip(resolved) {
            let id = self.next_bp_id();
            let why = if file.is_some() {
                "no code at or after this line"
            } else {
                "this file is not in the program's debug information"
            };
            out.push(got.map_or_else(
                || json!({"id": id, "verified": false, "line": req, "source": source, "message": why}),
                |line| json!({"id": id, "verified": true, "line": line, "source": source}),
            ));
        }
        Ok(json!({"breakpoints": out}))
    }

    fn set_function_breakpoints(
        &mut self,
        args: Option<&Map<String, Value>>,
    ) -> Result<Value, String> {
        let names: Vec<String> = arg(args, "breakpoints")
            .and_then(Value::as_array)
            .map_or_default(|b| {
                b.iter()
                    .filter_map(|x| x.get("name").and_then(Value::as_str).map(str::to_owned))
                    .collect()
            });
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let engine = self.engine.as_mut().ok_or("no program launched")?;
        let found = engine.set_function_breakpoints(&refs)?;
        let mut out = Vec::new();
        for f in found {
            let id = self.next_bp_id();
            out.push(address_breakpoint(id, f, "no such function"));
        }
        Ok(json!({"breakpoints": out}))
    }

    fn set_instruction_breakpoints(
        &mut self,
        args: Option<&Map<String, Value>>,
    ) -> Result<Value, String> {
        let mut addrs = Vec::new();
        let mut verified = Vec::new();
        for b in arg(args, "breakpoints")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let base = b
                .get("instructionReference")
                .and_then(Value::as_str)
                .and_then(parse_addr);
            let off = b.get("offset").and_then(Value::as_i64).unwrap_or(0);
            let addr = base.and_then(|a| u16::try_from(i64::from(a) + off).ok());
            if let Some(a) = addr {
                addrs.push(a);
            }
            verified.push(addr);
        }
        let engine = self.engine.as_mut().ok_or("no program launched")?;
        engine.set_address_breakpoints(&addrs)?;
        let mut out = Vec::new();
        for v in verified {
            let id = self.next_bp_id();
            out.push(address_breakpoint(id, v, "not an address in $0000-$FFFF"));
        }
        Ok(json!({"breakpoints": out}))
    }

    fn stack_trace(&self, args: Option<&Map<String, Value>>) -> Value {
        let start = arg(args, "startFrame").and_then(Value::as_u64).unwrap_or(0);
        let levels = arg(args, "levels")
            .and_then(Value::as_u64)
            .filter(|&l| l > 0)
            .unwrap_or(u64::MAX);
        let info = self.engine.as_ref().and_then(Engine::info);
        let frames: Vec<Value> = self
            .stack
            .iter()
            .enumerate()
            .skip(usize::try_from(start).unwrap_or(usize::MAX))
            .take(usize::try_from(levels).unwrap_or(usize::MAX))
            .map(|(i, f)| {
                let mut v = json!({
                    "id": i,
                    "name": f.name,
                    "line": 0,
                    "column": 0,
                    "instructionPointerReference": format!("0x{:04X}", f.pc),
                });
                if let (Some(loc), Some(info)) = (f.loc, info) {
                    let file = &info.files[loc.file];
                    v["line"] = json!(loc.line);
                    v["column"] = json!(1);
                    v["source"] = json!({
                        "name": Path::new(&file.recorded).file_name().map_or_else(|| file.recorded.clone(), |n| n.to_string_lossy().into_owned()),
                        "path": file.path.to_string_lossy(),
                    });
                } else {
                    v["presentationHint"] = json!("subtle");
                }
                v
            })
            .collect();
        json!({"stackFrames": frames, "totalFrames": self.stack.len()})
    }

    fn variables(&mut self, args: Option<&Map<String, Value>>) -> Result<Value, String> {
        let r = arg(args, "variablesReference")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let engine = self.engine.as_mut().ok_or("no program launched")?;
        let mut out = Vec::new();
        let var_json = |name: &str, value: &crate::engine::Value, ty: &str| {
            let mut v =
                json!({"name": name, "value": value.text, "type": ty, "variablesReference": 0});
            if let Some(a) = value.addr {
                v["memoryReference"] = json!(format!("0x{a:04X}"));
            }
            v
        };
        match r {
            REF_GLOBALS => {
                let globals = engine.info().map_or_default(|i| i.globals.clone());
                for g in &globals {
                    let value = engine.value(g, None);
                    out.push(var_json(&g.name, &value, &g.ty.name));
                }
            }
            REF_REGISTERS => {
                let cpu = engine.nes().cpu();
                out = registers(cpu.a, cpu.x, cpu.y, cpu.p.bits(), cpu.s, cpu.pc);
                // v3.7.4 DB-1: the DMC's internals as an expandable child, so
                // the six CPU registers stay the scope's first lines.
                out.push(json!({
                    "name": "DMC",
                    "value": "APU DMC channel",
                    "variablesReference": REF_DMC,
                }));
            }
            REF_DMC => {
                let d = engine.nes().dmc_snapshot();
                let buffer = d
                    .sample_buffer
                    .map_or_else(|| "empty".to_owned(), |b| format!("${b:02X}"));
                for (name, value) in [
                    ("shift_register", format!("%{:08b}", d.shift_register)),
                    ("bits_remaining", d.bits_remaining.to_string()),
                    ("silence", d.silence.to_string()),
                    ("sample_buffer", buffer),
                    ("current_addr", format!("${:04X}", d.current_addr)),
                    ("bytes_remaining", d.bytes_remaining.to_string()),
                    ("dma_pending", d.dma_pending.to_string()),
                    ("dac", d.dac.to_string()),
                    ("irq_enable", d.irq_enable.to_string()),
                    ("loop", d.loop_flag.to_string()),
                ] {
                    out.push(json!({"name": name, "value": value, "variablesReference": 0}));
                }
            }
            r if r >= REF_LOCALS => {
                let i = usize::try_from(r - REF_LOCALS).map_err(|_| "bad reference")?;
                let frame = self
                    .stack
                    .get(i)
                    .cloned()
                    .ok_or_else(|| format!("no frame {i}"))?;
                let mut vars = engine.frame_vars(&frame);
                vars.sort_by_key(|v| !v.is_param);
                for v in &vars {
                    let value = engine.value(v, frame.base);
                    out.push(var_json(&v.name, &value, &v.ty.name));
                }
            }
            _ => return Err(format!("no variables reference {r}")),
        }
        Ok(json!({"variables": out}))
    }

    /// v3.7.4 DB-3, the `guest-profiler` feature: the custom `profile`
    /// request. `action` is `start` (begin, or restart from zero), `stop`, or
    /// `report` (the default); `top` caps the entries (default 32, 1-512).
    /// Answered only while stopped, like `variables`.
    #[cfg(feature = "guest-profiler")]
    fn profile(&mut self, args: Option<&Map<String, Value>>) -> Result<Value, String> {
        // A present argument of the wrong type is an error, not a default.
        let action = match arg(args, "action") {
            None => "report",
            Some(v) => v.as_str().ok_or("action is a string")?,
        };
        let top = match arg(args, "top") {
            None => 32,
            Some(v) => v.as_u64().ok_or("top is an integer 1-512")?,
        };
        if !(1..=512).contains(&top) {
            return Err("top is 1-512".into());
        }
        let engine = self.engine.as_mut().ok_or("no program launched")?;
        match action {
            "start" => engine.profiler_start(),
            "stop" => {
                engine.profiler_stop();
                return Ok(json!({"running": false}));
            }
            "report" => {}
            other => return Err(format!("unknown profile action `{other}`")),
        }
        let Some(p) = engine.profiler_report() else {
            return Ok(json!({"running": false}));
        };
        let totals = |t: rustynes_core::profiler::PeriodTotals| {
            json!({
                "frame": t.frame, "cycles": t.cycles, "attributed": t.attributed,
                "instructions": t.instructions, "untraced": t.untraced,
            })
        };
        let entries: Vec<Value> = p
            .report()
            .into_iter()
            .take(usize::try_from(top).unwrap_or(32))
            .map(|e| {
                json!({
                    "kind": e.kind.label(),
                    // The root has no address of its own.
                    "target": if e.kind == rustynes_core::profiler::EntryKind::Root {
                        Value::Null
                    } else {
                        json!(format!("${:04X}", e.target))
                    },
                    "calls": e.calls, "inclusive": e.inclusive, "exclusive": e.exclusive,
                })
            })
            .collect();
        Ok(json!({
            "running": true,
            "lastFrame": totals(p.last_frame()),
            "lastPeriod": totals(p.last_period()),
            "totals": totals(p.totals()),
            "entries": entries,
        }))
    }

    fn evaluate(&mut self, args: Option<&Map<String, Value>>) -> Result<Value, String> {
        let expr = arg(args, "expression")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_owned();
        let frame = arg(args, "frameId")
            .and_then(Value::as_u64)
            .and_then(|f| usize::try_from(f).ok())
            .unwrap_or(0);
        let engine = self.engine.as_mut().ok_or("no program launched")?;
        if let Some(addr) = parse_addr(&expr) {
            let b = engine.peek(addr);
            return Ok(
                json!({"result": format!("{b} (0x{b:02X})"), "variablesReference": 0, "memoryReference": format!("0x{addr:04X}")}),
            );
        }
        let cpu = engine.nes().cpu();
        let reg = match expr.to_ascii_uppercase().as_str() {
            "A" => Some(format!("${:02X}", cpu.a)),
            "X" => Some(format!("${:02X}", cpu.x)),
            "Y" => Some(format!("${:02X}", cpu.y)),
            "P" => Some(format!("${:02X}", cpu.p.bits())),
            "S" | "SP" => Some(format!("${:02X}", cpu.s)),
            "PC" => Some(format!("${:04X}", cpu.pc)),
            _ => None,
        };
        if let Some(r) = reg {
            return Ok(json!({"result": r, "variablesReference": 0}));
        }
        if let Some(f) = self.stack.get(frame).cloned()
            && let Some(v) = engine.frame_vars(&f).into_iter().find(|v| v.name == expr)
        {
            let value = engine.value(&v, f.base);
            return Ok(json!({"result": value.text, "type": v.ty.name, "variablesReference": 0}));
        }
        if let Some(g) = engine.info().and_then(|i| i.global_named(&expr)).cloned() {
            let value = engine.value(&g, None);
            return Ok(json!({"result": value.text, "type": g.ty.name, "variablesReference": 0}));
        }
        Err(format!(
            "`{expr}` is not a variable, a register or a $XXXX address"
        ))
    }

    fn read_memory(&mut self, args: Option<&Map<String, Value>>) -> Result<Value, String> {
        let base = arg(args, "memoryReference")
            .and_then(Value::as_str)
            .and_then(parse_addr)
            .ok_or("memoryReference must be 0xXXXX")?;
        let off = arg(args, "offset").and_then(Value::as_i64).unwrap_or(0);
        let count = arg(args, "count")
            .and_then(Value::as_u64)
            .and_then(|c| usize::try_from(c).ok())
            .unwrap_or(0);
        let start = i64::from(base) + off;
        let Ok(start) = u16::try_from(start) else {
            return Ok(
                json!({"address": format!("0x{:X}", start.max(0)), "unreadableBytes": count}),
            );
        };
        let readable = count.min(0x1_0000 - usize::from(start));
        let engine = self.engine.as_mut().ok_or("no program launched")?;
        let bytes = engine.read(start, readable);
        Ok(json!({
            "address": format!("0x{start:04X}"),
            "data": base64::engine::general_purpose::STANDARD.encode(&bytes),
            "unreadableBytes": count - bytes.len(),
        }))
    }
}

#[cfg(test)]
mod stop_tests {
    use super::*;

    /// Every case of [`reports_stop`]: each stop, superseded or not, in a step
    /// or running freely, with a `pause` waiting or not.
    #[test]
    fn which_stops_are_reported() {
        // Bit 2: superseded. Bit 1: stepping. Bit 0: a `pause` waits.
        let table = [
            (Stop::Breakpoint, [true; 8]),
            (Stop::Jam, [true; 8]),
            (Stop::Entry, [true; 8]),
            (
                Stop::Step,
                [true, true, true, true, false, false, false, false],
            ),
            (
                Stop::StepLimit,
                [true, true, true, true, false, false, false, false],
            ),
            (
                Stop::Pause,
                [false, false, true, false, false, false, false, false],
            ),
        ];
        for (stop, want) in table {
            for (i, want) in want.into_iter().enumerate() {
                let (superseded, stepping, pause) = (i & 4 != 0, i & 2 != 0, i & 1 != 0);
                assert_eq!(
                    reports_stop(stop, superseded, stepping, pause),
                    want,
                    "{stop:?}, superseded {superseded}, stepping {stepping}, pause {pause}"
                );
            }
        }
    }

    #[test]
    fn a_machine_pause_is_a_request_to_pause_the_6502() {
        let msg = |m: Value| is_machine_pause(&Incoming::Message(m));
        assert!(msg(json!({"type": "request", "command": "pause"})));
        assert!(msg(
            json!({"type": "request", "command": "pause", "arguments": {"threadId": 1}})
        ));
        assert!(!msg(json!({"type": "event", "command": "pause"})));
        assert!(!msg(json!({"type": "request", "command": "threads"})));
        #[cfg(feature = "lua")]
        assert!(!msg(
            json!({"type": "request", "command": "pause", "arguments": {"threadId": 2}})
        ));
        assert!(!is_machine_pause(&Incoming::Eof));
    }
}

#[cfg(test)]
mod numbering_tests {
    use super::*;

    #[test]
    fn a_client_that_counts_from_0_is_converted_at_both_ends() {
        let n = Numbering::default();
        let request = |line: Value| json!({"type": "request", "command": "setBreakpoints", "arguments": {"breakpoints": [{"line": line}], "lines": [line]}});
        let reply = json!({"type": "response", "command": "stackTrace", "body": {"stackFrames": [{"line": 8, "column": 1}, {"line": 0, "column": 0}], "breakpoints": [{"line": 3}, {}]}});

        // The default, and an explicit 1: nothing changes.
        for init in [
            json!({}),
            json!({"linesStartAt1": true, "columnsStartAt1": true}),
        ] {
            n.incoming(&mut json!({"command": "initialize", "arguments": init}));
            let (mut q, mut r) = (request(json!(7)), reply.clone());
            n.incoming(&mut q);
            n.outgoing(&mut r);
            assert_eq!((q, r), (request(json!(7)), reply.clone()));
        }

        n.incoming(&mut json!({"command": "initialize", "arguments": {"linesStartAt1": false}}));
        let (mut q, mut r) = (request(json!(7)), reply.clone());
        n.incoming(&mut q);
        n.outgoing(&mut r);
        assert_eq!(q, request(json!(8)));
        assert_eq!(
            r["body"],
            json!({"stackFrames": [{"line": 7, "column": 1}, {"line": 0, "column": 0}], "breakpoints": [{"line": 2}, {}]})
        );
        // Not a line at all: left for the handler to refuse.
        for odd in [json!("x"), json!(-1), json!(u64::MAX), Value::Null] {
            let mut q = request(odd.clone());
            n.incoming(&mut q);
            assert_eq!(q, request(odd));
        }

        n.incoming(&mut json!({"command": "initialize", "arguments": {"columnsStartAt1": false}}));
        let mut r = reply;
        n.outgoing(&mut r);
        assert_eq!(r["body"]["stackFrames"][0], json!({"line": 8, "column": 0}));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framing_round_trips_and_bounds_the_body() {
        let mut buf = Vec::new();
        write_message(&mut buf, &json!({"a": 1})).expect("write");
        assert_eq!(buf, b"Content-Length: 7\r\n\r\n{\"a\":1}");
        let mut r = io::Cursor::new(buf);
        assert_eq!(read_message(&mut r).expect("read"), Some(json!({"a": 1})));
        assert_eq!(read_message(&mut r).expect("eof"), None);

        let big = format!("Content-Length: {}\r\n\r\n", MAX_MESSAGE_BYTES + 1);
        let e = read_message(&mut io::Cursor::new(big)).expect_err("too big");
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
        let e = read_message(&mut io::Cursor::new("X-Other: 1\r\n\r\n{}")).expect_err("no length");
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);

        // A header line past the 1,024-byte window is refused, not split: its
        // tail here would otherwise read as a `Content-Length` of its own.
        let long = format!(
            "X-Pad: {}Content-Length: 2\r\n\r\n{{}}",
            "a".repeat(1024 - "X-Pad: ".len())
        );
        let e = read_message(&mut io::Cursor::new(long)).expect_err("overlong line");
        assert_eq!(e.kind(), io::ErrorKind::InvalidData, "{e}");
        let e = read_message(&mut io::Cursor::new("Content-Length: 2\r\n\r\nno"))
            .expect_err("not json");
        assert_eq!(e.kind(), io::ErrorKind::InvalidData);
    }

    /// An `output` whose every write panics.
    struct PanickingWriter;

    impl Write for PanickingWriter {
        fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
            panic!("the test writer panics");
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_panicking_writer_ends_the_session_and_keeps_its_panic() {
        // The input stays open (the test holds its write end), so only the
        // writer's wake can end the session. Before the guard, the scope's
        // join waited on the session for good and this timed out.
        let (input, mut client) = io::pipe().expect("pipe");
        write_message(
            &mut client,
            &json!({"seq": 1, "type": "request", "command": "initialize", "arguments": {}}),
        )
        .expect("request");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                serve(input, &mut PanickingWriter, Defaults::default())
            }));
            let _ = tx.send(r.is_err());
        });
        let panicked = rx
            .recv_timeout(std::time::Duration::from_secs(30))
            .expect("serve returned (the session was woken)");
        assert!(panicked, "the writer's panic reaches the caller");
        drop(client);
    }

    #[test]
    fn addresses_parse() {
        assert_eq!(parse_addr("$6000"), Some(0x6000));
        assert_eq!(parse_addr("0x00ff"), Some(0xFF));
        assert_eq!(parse_addr("6000"), None);
        assert_eq!(parse_addr("$10000"), None);
    }
}
