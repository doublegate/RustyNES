// SPDX-License-Identifier: GPL-3.0-or-later
//! A Lua script as a second DAP thread (v3.7.4 `DB-4`, the `lua` feature).
//!
//! A `launch` request may name a Lua script (`"script": "<path>.lua"`) beside
//! the ROM. The script runs as it runs in the frontend: its top level once,
//! then its per-frame callbacks after every emulated frame, against the same
//! machine the 6502 thread debugs. The client sees it as thread 2, `Lua`,
//! next to thread 1, `6502`, and debugs it in the script's own source: line
//! breakpoints, `next` / `stepIn` / `stepOut`, the call stack, each frame's
//! locals and upvalues (tables expand), and `evaluate` of a name or a dotted
//! path. The mechanism (the budget hook widened to line events in the
//! debuggable engine, served while a breakpoint, step or pause is armed) is
//! `rustynes_script::lua_debug`.
//!
//! # A Lua stop is served from inside the script
//!
//! The script's frame exists only while the script runs, so a Lua stop is
//! served where it happens: [`LuaServe`] reads the client's requests from the
//! same inbox the server reads, answers them through the same output channel,
//! and returns when the client resumes. While it waits, the emulated machine
//! is between two frames (or before the first one), stopped like every other
//! thread (`allThreadsStopped`). The 6502 thread then shows one frame, the
//! machine's registers as the script's frame began; its source view, memory
//! reads and breakpoint changes wait for the Lua thread to resume (the
//! breakpoint requests are queued and answered then, in order).
//!
//! # What the client still cannot do
//!
//! A client cannot write the script's variables any more than the machine's:
//! there is no `setVariable`, and `evaluate` resolves names and raw table
//! fields only, so no client request runs script code. The script's own
//! `emu.write` runs as it would in the frontend: it is the program being
//! debugged.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};

use rustynes_core::Nes;
use rustynes_script::{
    LuaDebugger, LuaResume, LuaStop, LuaStopHandler, LuaStopReason, ScriptEngine,
};
use serde_json::{Map, Value, json};

use crate::dap::{
    Incoming, Out, REF_REGISTERS, SharedInbox, THREAD, arg, lock, read_bounded, registers, response,
};
use crate::engine::Engine;

/// The Lua thread's id.
pub const LUA_THREAD: i64 = 2;
/// The largest script accepted.
pub const MAX_SCRIPT_BYTES: u64 = 1024 * 1024;
/// Lua frame `n`'s id is `FRAME_BASE + n` (6502 frame ids are small indexes).
const FRAME_BASE: i64 = 1_000_000;
/// The 6502 thread's one frame while the Lua thread is stopped.
const HOST_FRAME: i64 = 999_999;
/// Lua frame `n`'s Locals are `REF_SCOPE_BASE + 2n`, its Upvalues `+ 1`.
const REF_SCOPE_BASE: i64 = 2_000_000;
/// A table handle `h` is `REF_TABLE_BASE + h`.
const REF_TABLE_BASE: i64 = 3_000_000;

/// The 6502's registers as the script's frame began.
#[derive(Clone, Copy, Debug, Default)]
pub struct Regs {
    a: u8,
    x: u8,
    y: u8,
    p: u8,
    s: u8,
    pc: u16,
}

impl Regs {
    const fn of(nes: &Nes) -> Self {
        let c = nes.cpu();
        Self {
            a: c.a,
            x: c.x,
            y: c.y,
            p: c.p.bits(),
            s: c.s,
            pc: c.pc,
        }
    }
}

/// The launched script, before and after it starts.
pub struct LuaSide {
    debugger: LuaDebugger,
    path: PathBuf,
    chunk: String,
    source: String,
    engine: Option<ScriptEngine>,
    regs: Arc<Mutex<Regs>>,
    alive: Arc<AtomicBool>,
    /// The script's line count: a breakpoint past it can never stop.
    line_count: u32,
    /// Raised when the client resumes from a Lua stop
    /// ([`Engine::supersede_flag`], filled in by [`LuaSide::start`]).
    resumed: Arc<Mutex<Option<Arc<AtomicBool>>>>,
}

/// How many lines Lua numbers in `source`.
///
/// Its lexer (the manual, 3.1) takes a carriage return, a newline, or either
/// followed by the other as one line break; [`str::lines`] does not count a
/// lone carriage return, so a script with such line ends had one line and no
/// breakpoint past it was accepted. Text after the last break is a line; an
/// empty rest is not.
fn lua_line_count(source: &str) -> u32 {
    let mut breaks = 0u32;
    let mut rest = source;
    while let Some(i) = rest.find(['\r', '\n']) {
        breaks = breaks.saturating_add(1);
        let pair = rest[i..].starts_with("\r\n") || rest[i..].starts_with("\n\r");
        rest = &rest[i + 1 + usize::from(pair)..];
    }
    breaks.saturating_add(u32::from(!rest.is_empty()))
}

impl LuaSide {
    /// Read the script and build its debuggable engine; nothing runs yet.
    ///
    /// # Errors
    ///
    /// The file cannot be read, is too large or is not UTF-8, or the sandbox
    /// fails to build.
    pub fn launch(
        path: &Path,
        inbox: SharedInbox,
        out: Out,
        bp_ids: Arc<AtomicI64>,
    ) -> Result<Self, String> {
        let bytes = read_bounded(path, MAX_SCRIPT_BYTES)?;
        let source =
            String::from_utf8(bytes).map_err(|_| format!("{}: not UTF-8 text", path.display()))?;
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let (engine, debugger) =
            ScriptEngine::new_debuggable().map_err(|e| format!("Lua sandbox: {e}"))?;
        let chunk = format!("@{}", path.display());
        let regs = Arc::new(Mutex::new(Regs::default()));
        let line_count = lua_line_count(&source);
        let resumed = Arc::new(Mutex::new(None));
        debugger.set_handler(Box::new(LuaServe {
            line_count,
            inbox,
            out,
            regs: regs.clone(),
            chunk: chunk.clone(),
            path: path.clone(),
            bp_ids,
            resumed: resumed.clone(),
        }));
        Ok(Self {
            debugger,
            path,
            chunk,
            source,
            engine: Some(engine),
            regs,
            alive: Arc::new(AtomicBool::new(true)),
            line_count,
            resumed,
        })
    }

    /// The script's line count.
    #[must_use]
    pub const fn line_count(&self) -> u32 {
        self.line_count
    }

    /// Whether a `setBreakpoints` source path names this script.
    #[must_use]
    pub fn is_script(&self, path: &str) -> bool {
        names_script(&self.path, Path::new(path))
    }

    /// Replace the script's line breakpoints.
    pub fn set_breakpoints(&self, lines: &[u32]) {
        self.debugger.set_breakpoints(&self.chunk, lines);
    }

    /// Stop the script at its next line.
    pub fn pause(&self) {
        self.debugger.request_pause();
    }

    /// Step the script: it stops at its next line with reason `step`.
    pub fn step(&self) {
        self.debugger.request_step();
    }

    /// Whether the script is still running: `false` once it failed (its
    /// thread then has exited, and the client was told so).
    #[must_use]
    pub fn alive(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    /// Whether a client ended the session from a Lua stop: the server then
    /// ends at once, sending nothing more.
    #[must_use]
    pub fn aborted(&self) -> bool {
        self.debugger.aborted()
    }

    /// Run the script's top level, then hand its per-frame entry to the
    /// engine. Called at `configurationDone`, after the client has set its
    /// breakpoints, so a breakpoint on a top-level line stops.
    pub fn start(&mut self, engine: &mut Engine, out: &Out) {
        let Some(mut script) = self.engine.take() else {
            return;
        };
        *lock(&self.regs) = Regs::of(engine.nes());
        *lock(&self.resumed) = Some(engine.supersede_flag());
        let loaded = script.load_chunk(&self.source, &self.chunk);
        // Nothing is sent once a client ended the session at a stop: its
        // `terminated` has gone out (a script that caught the abort could
        // still have printed).
        if !self.debugger.aborted() {
            forward_log(&script, out);
        }
        if let Err(e) = loaded {
            if !self.debugger.aborted() {
                let _ = emit(
                    out,
                    "stderr",
                    &format!("rustynes-dap: the Lua script failed: {e}"),
                );
                exited(out);
            }
            self.alive.store(false, Ordering::Relaxed);
            return;
        }
        // A client that ended the session at a top-level stop (and a script
        // that swallowed the abort): nothing more is set up.
        if self.debugger.aborted() {
            self.alive.store(false, Ordering::Relaxed);
            return;
        }
        // A script that registered nothing to run has finished: its thread
        // ends rather than stay listed for a session in which it can never
        // run, stop or answer a pause.
        if !script.has_frame_entry() {
            exited(out);
            self.alive.store(false, Ordering::Relaxed);
            return;
        }
        // Arm the logs the top level's callbacks replay before the first
        // frame runs, so `onExec` / `onRead` / `onWrite` / `onNmi` / `onIrq`
        // see frame 1 too.
        arm_logs(engine.nes_mut(), &script);
        let regs = self.regs.clone();
        let out = out.clone();
        let debugger = self.debugger.clone();
        let alive = self.alive.clone();
        let mut script = Some(script);
        engine.set_frame_hook(Some(Box::new(move |nes: &mut Nes| {
            let Some(s) = script.as_mut() else {
                return;
            };
            *lock(&regs) = Regs::of(nes);
            let r = s.on_frame(nes);
            if !debugger.aborted() {
                forward_log(s, &out);
            }
            // The overlay, control and client queues have no consumer here;
            // drain them so they stay bounded.
            drop((s.drain_draws(), s.drain_controls(), s.drain_clients()));
            if let Err(e) = r {
                if !debugger.aborted() {
                    let _ = emit(
                        &out,
                        "stderr",
                        &format!("rustynes-dap: the Lua script failed and was stopped: {e}"),
                    );
                    exited(&out);
                }
                alive.store(false, Ordering::Relaxed);
                nes.set_exec_logging(false);
                nes.set_access_logging(false);
                nes.set_interrupt_logging(false);
                script = None;
            } else if debugger.aborted() {
                // The client ended the session at a stop the script then
                // swallowed: it runs no more.
                alive.store(false, Ordering::Relaxed);
                script = None;
            } else if !s.has_frame_entry() {
                // Its `emu.run` driver returned and there is nothing else.
                exited(&out);
                alive.store(false, Ordering::Relaxed);
                script = None;
            } else {
                // Re-armed after the callbacks, which may have registered
                // more, so the next frame's log is on before it runs.
                arm_logs(nes, s);
            }
        })));
    }
}

/// Whether a client's source path names the script (canonical `script`).
fn names_script(script: &Path, p: &Path) -> bool {
    p == script || p.canonicalize().is_ok_and(|c| c == script)
}

/// Turn on the logs the script's registered event callbacks replay (and
/// off those none needs). Nothing else in the adapter uses these logs.
fn arm_logs(nes: &mut Nes, s: &ScriptEngine) {
    nes.set_exec_logging(s.needs_exec_log());
    nes.set_access_logging(s.needs_access_log());
    nes.set_interrupt_logging(s.needs_interrupt_log());
}

/// Tell the client the Lua thread has exited (the script failed).
fn exited(out: &Out) {
    let _ = out.send(json!({"type": "event", "event": "thread", "body": {"reason": "exited", "threadId": LUA_THREAD}}));
}

/// Send an `output` event; `false` once the output channel is gone.
fn emit(out: &Out, category: &str, text: &str) -> bool {
    out.send(json!({"type": "event", "event": "output", "body": {"category": category, "output": format!("{text}\n")}}))
        .is_ok()
}

fn forward_log(s: &ScriptEngine, out: &Out) {
    for line in s.drain_log() {
        if !emit(out, "stdout", &line) {
            break;
        }
    }
}

/// Serves a Lua stop (see the module docs).
struct LuaServe {
    inbox: SharedInbox,
    out: Out,
    regs: Arc<Mutex<Regs>>,
    chunk: String,
    path: PathBuf,
    /// The breakpoint id counter the server also draws from.
    bp_ids: Arc<AtomicI64>,
    /// The script's line count (see [`within_script`]).
    line_count: u32,
    /// See [`LuaSide`]'s field of the same name.
    resumed: Arc<Mutex<Option<Arc<AtomicBool>>>>,
}

/// The output channel is gone (the writer failed): the stop cannot be
/// served and the session ends.
struct Gone;

impl LuaServe {
    fn send(&self, msg: Value) -> Result<(), Gone> {
        self.out.send(msg).map_err(|_| Gone)
    }

    fn respond(&self, req: &Value, result: Result<Value, String>) -> Result<(), Gone> {
        self.send(response(req, result))
    }

    /// End the session from inside the stop. Requests set aside earlier in
    /// this stop are dropped, so nothing is answered after `terminated`, and
    /// the server is told to end.
    fn abort(&self) -> LuaResume {
        let mut inbox = lock(&self.inbox);
        inbox.clear_deferred();
        inbox.defer(Incoming::Eof);
        LuaResume::Abort
    }

    fn stack_trace(&self, stop: &LuaStop<'_>, args: Option<&Map<String, Value>>) -> Value {
        let thread = arg(args, "threadId")
            .and_then(Value::as_i64)
            .unwrap_or(LUA_THREAD);
        if thread == THREAD {
            // One frame: a page that starts past it is empty.
            if arg(args, "startFrame").and_then(Value::as_u64).unwrap_or(0) > 0 {
                return json!({"stackFrames": [], "totalFrames": 1});
            }
            let pc = lock(&self.regs).pc;
            return json!({"stackFrames": [{
                "id": HOST_FRAME,
                "name": format!("${pc:04X} (between frames: the Lua thread is stopped)"),
                "line": 0, "column": 0,
                "instructionPointerReference": format!("0x{pc:04X}"),
                "presentationHint": "subtle",
            }], "totalFrames": 1});
        }
        if thread != LUA_THREAD {
            return json!({"stackFrames": [], "totalFrames": 0});
        }
        let start = arg(args, "startFrame")
            .and_then(Value::as_u64)
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(0);
        let levels = arg(args, "levels")
            .and_then(Value::as_u64)
            .filter(|&l| l > 0)
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(usize::MAX);
        let file = self.path.file_name().map_or_else(
            || self.path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let all = stop.frames();
        let total = all.len();
        let frames: Vec<Value> = all
            .into_iter()
            .enumerate()
            .skip(start)
            .take(levels)
            .map(|(i, f)| {
                let id = FRAME_BASE + i64::try_from(i).unwrap_or(0);
                if f.debugged && f.source == self.chunk {
                    json!({
                        "id": id, "name": f.name,
                        "line": f.line.unwrap_or(0), "column": 1,
                        "source": {"name": file, "path": self.path.to_string_lossy()},
                    })
                } else {
                    let origin = if f.source.is_empty() {
                        "host"
                    } else {
                        &f.source
                    };
                    json!({
                        "id": id,
                        "name": format!("{} [{origin}]", f.name),
                        "line": 0, "column": 0, "presentationHint": "subtle",
                    })
                }
            })
            .collect();
        json!({"stackFrames": frames, "totalFrames": total})
    }

    fn variables(&self, stop: &mut LuaStop<'_>, r: i64) -> Result<Value, String> {
        let vars = if r == REF_REGISTERS {
            let g = *lock(&self.regs);
            return Ok(json!({"variables": registers(g.a, g.x, g.y, g.p, g.s, g.pc)}));
        } else if r >= REF_TABLE_BASE {
            let h = usize::try_from(r - REF_TABLE_BASE).map_err(|_| "bad reference")?;
            stop.children(h)?
        } else if r >= REF_SCOPE_BASE {
            let n = usize::try_from(r - REF_SCOPE_BASE).map_err(|_| "bad reference")?;
            if n % 2 == 0 {
                stop.locals(n / 2)?
            } else {
                stop.upvalues(n / 2)?
            }
        } else {
            return Err(format!(
                "no variables reference {r} while the Lua thread is stopped"
            ));
        };
        Ok(json!({"variables": vars.iter().map(var_json).collect::<Vec<_>>()}))
    }

    /// The `setBreakpoints` answer for this script, with ids from the
    /// shared counter.
    fn breakpoints_body(&self, lines: &[Option<u32>], source: &Value) -> Value {
        let n = i64::try_from(lines.len()).unwrap_or(0);
        let first = self.bp_ids.fetch_add(n, Ordering::Relaxed);
        // A stop is served only while the script runs: it is alive here.
        lua_breakpoints(lines, source, first, true)
    }

    // One arm per DAP command, as in the server.
    #[allow(clippy::too_many_lines)]
    fn serve(&self, stop: &mut LuaStop<'_>) -> Result<LuaResume, Gone> {
        let reason = match stop.reason() {
            LuaStopReason::Breakpoint => "breakpoint",
            LuaStopReason::Step => "step",
            LuaStopReason::Pause => "pause",
        };
        // What the script printed before it stopped goes out first, so the
        // client sees it with the stop rather than after the next resume.
        for line in stop.drain_log() {
            self.send(json!({"type": "event", "event": "output", "body": {"category": "stdout", "output": format!("{line}\n")}}))?;
        }
        self.send(json!({"type": "event", "event": "stopped", "body": {"reason": reason, "threadId": LUA_THREAD, "allThreadsStopped": true}}))?;
        loop {
            let incoming = lock(&self.inbox).recv_fresh();
            let req = match incoming {
                // The client went away: end the session from here.
                Incoming::Eof => return Ok(self.abort()),
                Incoming::Bad(e) => {
                    eprintln!("rustynes-dap: ignoring a malformed message: {e}");
                    continue;
                }
                Incoming::Message(m) => m,
            };
            if req.get("type").and_then(Value::as_str) != Some("request") {
                continue;
            }
            let command = req.get("command").and_then(Value::as_str).unwrap_or("");
            let args = req.get("arguments").and_then(Value::as_object);
            let thread = arg(args, "threadId").and_then(Value::as_i64);
            match command {
                "threads" => self.respond(
                    &req,
                    Ok(json!({"threads": [{"id": THREAD, "name": "6502"}, {"id": LUA_THREAD, "name": "Lua"}]})),
                )?,
                "stackTrace" => {
                    let body = self.stack_trace(stop, args);
                    self.respond(&req, Ok(body))?;
                }
                "scopes" => {
                    let id = arg(args, "frameId").and_then(Value::as_i64).unwrap_or(-1);
                    let r = if id == HOST_FRAME {
                        Ok(json!({"scopes": [{"name": "Registers", "presentationHint": "registers", "variablesReference": REF_REGISTERS, "expensive": false}]}))
                    } else if let Some(n) = lua_frame(id).filter(|&n| n < stop.frame_count()) {
                        let base = REF_SCOPE_BASE + 2 * i64::try_from(n).unwrap_or(0);
                        Ok(json!({"scopes": [
                            {"name": "Locals", "presentationHint": "locals", "variablesReference": base, "expensive": false},
                            {"name": "Upvalues", "variablesReference": base + 1, "expensive": false},
                        ]}))
                    } else {
                        Err(format!("no frame {id}"))
                    };
                    self.respond(&req, r)?;
                }
                "variables" => {
                    let r = arg(args, "variablesReference")
                        .and_then(Value::as_i64)
                        .unwrap_or(0);
                    let body = self.variables(stop, r);
                    self.respond(&req, body)?;
                }
                "evaluate" => {
                    let expr = arg(args, "expression")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    // Absent: the innermost frame. Present: it must name one of
                    // the Lua thread's (the 6502's one frame here has no
                    // variables to evaluate; a non-number is refused too).
                    let frame = match arg(args, "frameId") {
                        None | Some(Value::Null) => Ok(0),
                        Some(v) => v.as_i64().and_then(lua_frame).ok_or_else(|| {
                            format!("frame {v} is not a Lua frame; evaluate in the Lua thread")
                        }),
                    };
                    let r = frame.and_then(|f| stop.evaluate(f, expr)).map(|v| {
                        json!({
                            "result": v.value,
                            "type": v.type_name,
                            "variablesReference": table_ref(v.children),
                        })
                    });
                    self.respond(&req, r)?;
                }
                "setBreakpoints" => {
                    let path = arg(args, "source")
                        .and_then(|s| s.get("path"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let p = Path::new(path);
                    if names_script(&self.path, p) {
                        let source = arg(args, "source").cloned().unwrap_or_else(|| json!({}));
                        let lines = within_script(requested_lines(args), self.line_count);
                        stop.set_breakpoints(&self.chunk, &valid_lines(&lines));
                        let body = self.breakpoints_body(&lines, &source);
                        self.respond(&req, Ok(body))?;
                    } else {
                        // A 6502 source: the engine is busy under this stop.
                        lock(&self.inbox).defer(Incoming::Message(req));
                    }
                }
                "setFunctionBreakpoints" | "setInstructionBreakpoints" => {
                    lock(&self.inbox).defer(Incoming::Message(req));
                }
                "setExceptionBreakpoints" => {
                    self.respond(&req, Ok(json!({"breakpoints": []})))?;
                }
                "pause" => self.respond(&req, Ok(json!({})))?,
                "continue" => {
                    self.respond(&req, Ok(json!({"allThreadsContinued": true})))?;
                    return Ok(LuaResume::Continue);
                }
                "next" | "stepIn" | "stepOut" => {
                    if thread.is_some_and(|t| t != LUA_THREAD) {
                        self.respond(
                            &req,
                            Err("the Lua thread is stopped inside the script; step or continue it first".into()),
                        )?;
                        continue;
                    }
                    self.respond(&req, Ok(json!({})))?;
                    return Ok(match command {
                        "next" => LuaResume::StepOver,
                        "stepIn" => LuaResume::StepIn,
                        _ => LuaResume::StepOut,
                    });
                }
                "disconnect" | "terminate" => {
                    self.respond(&req, Ok(json!({})))?;
                    self.send(json!({"type": "event", "event": "terminated", "body": {}}))?;
                    return Ok(self.abort());
                }
                "readMemory" => self.respond(
                    &req,
                    Err("the machine is between frames under a Lua stop; continue the Lua thread first".into()),
                )?,
                other => self.respond(
                    &req,
                    Err(format!("`{other}` is not available while the Lua thread is stopped")),
                )?,
            }
        }
    }
}

/// A table handle's `variablesReference` (0: not expandable).
fn table_ref(handle: Option<usize>) -> i64 {
    handle.map_or(0, |h| REF_TABLE_BASE + i64::try_from(h).unwrap_or(0))
}

fn var_json(v: &rustynes_script::LuaVar) -> Value {
    json!({"name": v.name, "value": v.value, "type": v.type_name, "variablesReference": table_ref(v.children)})
}

/// The Lua frame index a client-supplied `frameId` names, if it is one of
/// the Lua thread's (checked: the id is untrusted input).
fn lua_frame(id: i64) -> Option<usize> {
    id.checked_sub(FRAME_BASE)
        .and_then(|n| usize::try_from(n).ok())
}

impl LuaStopHandler for LuaServe {
    fn on_stop(&mut self, stop: &mut LuaStop<'_>) -> LuaResume {
        // A failed output (the writer ended) cannot serve the stop: end the
        // session rather than wait for a client that cannot be answered.
        let resume = self.serve(stop).unwrap_or_else(|Gone| self.abort());
        // Every thread runs on from here (`allThreadsContinued`), so a step the
        // 6502 was in the middle of is over.
        if resume != LuaResume::Abort
            && let Some(flag) = lock(&self.resumed).as_ref()
        {
            flag.store(true, Ordering::Relaxed);
        }
        resume
    }
}

/// The lines a `setBreakpoints` request names (`breakpoints[].line`, or the
/// deprecated `lines`).
#[must_use]
pub fn requested_lines(args: Option<&Map<String, Value>>) -> Vec<Option<u32>> {
    // One entry per requested breakpoint, in order: the DAP response is
    // positional, so a line that is not a valid number stays as `None` and is
    // answered unverified rather than dropped.
    let to_line = |v: Option<&Value>| {
        v.and_then(Value::as_u64)
            .and_then(|l| u32::try_from(l).ok())
            .filter(|&l| l > 0)
    };
    arg(args, "breakpoints")
        .and_then(Value::as_array)
        .map_or_else(
            || {
                arg(args, "lines")
                    .and_then(Value::as_array)
                    .map_or_default(|ls| ls.iter().map(|l| to_line(Some(l))).collect())
            },
            |bps| bps.iter().map(|b| to_line(b.get("line"))).collect(),
        )
}

/// Lines past the script's end become `None` (answered unverified): no
/// line event can carry them.
#[must_use]
pub fn within_script(lines: Vec<Option<u32>>, line_count: u32) -> Vec<Option<u32>> {
    lines
        .into_iter()
        .map(|l| l.filter(|&l| l <= line_count))
        .collect()
}

/// The valid lines among [`requested_lines`]' entries.
#[must_use]
pub fn valid_lines(lines: &[Option<u32>]) -> Vec<u32> {
    lines.iter().flatten().copied().collect()
}

/// The `setBreakpoints` body for a Lua source.
///
/// A Lua line breakpoint is reported verified as given: the line hook matches lines as Lua reports
/// them, so a breakpoint on a line with no code (a comment, a blank line)
/// simply never stops. Moving it to the next line with code would need every
/// function prototype loaded, and a script's are not when its breakpoints
/// are set.
#[must_use]
pub fn lua_breakpoints(lines: &[Option<u32>], source: &Value, first_id: i64, alive: bool) -> Value {
    let bps: Vec<Value> = lines
        .iter()
        .zip(first_id + 1..)
        .map(|(l, id)| match l {
            _ if !alive => {
                let mut b = json!({"id": id, "verified": false, "source": source, "message": "the Lua thread has exited"});
                if let Some(l) = l {
                    b["line"] = json!(l);
                }
                b
            }
            Some(l) => json!({"id": id, "verified": true, "line": l, "source": source}),
            None => {
                json!({"id": id, "verified": false, "source": source, "message": "not a line of the script (lines run from 1 to its last)"})
            }
        })
        .collect();
    json!({"breakpoints": bps})
}

#[cfg(test)]
mod tests {
    use super::lua_line_count;

    /// Each text's count is the line Lua itself numbers its last token with.
    #[test]
    fn lines_are_counted_as_lua_counts_them() {
        for (text, want) in [
            ("", 0),
            ("a", 1),
            ("a\n", 1),
            ("a\nb", 2),
            ("a\r\nb\r\n", 2),
            ("a\rb\rc", 3),
            ("a\n\rb", 2),
            ("a\n\nb", 3),
            ("a\r\rb", 3),
            ("a\r\n\rb", 3),
        ] {
            assert_eq!(lua_line_count(text), want, "{text:?}");
        }
    }
}
