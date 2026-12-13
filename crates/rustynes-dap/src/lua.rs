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
//! path. The mechanism (the budget hook widened to line events only while a
//! breakpoint, step or pause is armed) is `rustynes_script::lua_debug`.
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
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use rustynes_core::Nes;
use rustynes_script::{
    LuaDebugger, LuaResume, LuaStop, LuaStopHandler, LuaStopReason, ScriptEngine,
};
use serde_json::{Map, Value, json};

use crate::dap::{
    Incoming, REF_REGISTERS, SharedInbox, THREAD, arg, lock, read_bounded, registers, response,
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
}

impl LuaSide {
    /// Read the script and build its debuggable engine; nothing runs yet.
    ///
    /// # Errors
    ///
    /// The file cannot be read, is too large or is not UTF-8, or the sandbox
    /// fails to build.
    pub fn launch(path: &Path, inbox: SharedInbox, out: Sender<Value>) -> Result<Self, String> {
        let bytes = read_bounded(path, MAX_SCRIPT_BYTES)?;
        let source =
            String::from_utf8(bytes).map_err(|_| format!("{}: not UTF-8 text", path.display()))?;
        let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
        let (engine, debugger) =
            ScriptEngine::new_debuggable().map_err(|e| format!("Lua sandbox: {e}"))?;
        let chunk = format!("@{}", path.display());
        let regs = Arc::new(Mutex::new(Regs::default()));
        debugger.set_handler(Box::new(LuaServe {
            inbox,
            out,
            regs: regs.clone(),
            chunk: chunk.clone(),
            path: path.clone(),
        }));
        Ok(Self {
            debugger,
            path,
            chunk,
            source,
            engine: Some(engine),
            regs,
        })
    }

    /// Whether a `setBreakpoints` source path names this script.
    #[must_use]
    pub fn is_script(&self, path: &str) -> bool {
        let p = Path::new(path);
        p == self.path || p.canonicalize().is_ok_and(|c| c == self.path)
    }

    /// Replace the script's line breakpoints.
    pub fn set_breakpoints(&self, lines: &[u32]) {
        self.debugger.set_breakpoints(&self.chunk, lines);
    }

    /// Stop the script at its next line.
    pub fn pause(&self) {
        self.debugger.request_pause();
    }

    /// Run the script's top level, then hand its per-frame entry to the
    /// engine. Called at `configurationDone`, after the client has set its
    /// breakpoints, so a breakpoint on a top-level line stops.
    pub fn start(&mut self, engine: &mut Engine, out: &Sender<Value>) {
        let Some(mut script) = self.engine.take() else {
            return;
        };
        *lock(&self.regs) = Regs::of(engine.nes());
        if let Err(e) = script.load_chunk(&self.source, &self.chunk) {
            forward_log(&script, out);
            if !self.debugger.aborted() {
                emit(
                    out,
                    "stderr",
                    &format!("rustynes-dap: the Lua script failed: {e}"),
                );
            }
            return;
        }
        forward_log(&script, out);
        let regs = self.regs.clone();
        let out = out.clone();
        let debugger = self.debugger.clone();
        let mut script = Some(script);
        engine.set_frame_hook(Some(Box::new(move |nes: &mut Nes| {
            let Some(s) = script.as_mut() else {
                return;
            };
            *lock(&regs) = Regs::of(nes);
            // The same order the frontend uses: arm the logs a registered
            // callback replays, then run the frame's callbacks.
            nes.set_exec_logging(s.needs_exec_log());
            nes.set_access_logging(s.needs_access_log());
            nes.set_interrupt_logging(s.needs_interrupt_log());
            let r = s.on_frame(nes);
            forward_log(s, &out);
            // The overlay, control and client queues have no consumer here;
            // drain them so they stay bounded.
            drop((s.drain_draws(), s.drain_controls(), s.drain_clients()));
            if let Err(e) = r {
                if !debugger.aborted() {
                    emit(
                        &out,
                        "stderr",
                        &format!("rustynes-dap: the Lua script failed and was stopped: {e}"),
                    );
                }
                nes.set_exec_logging(false);
                nes.set_access_logging(false);
                nes.set_interrupt_logging(false);
                script = None;
            }
        })));
    }
}

fn emit(out: &Sender<Value>, category: &str, text: &str) {
    let _ = out.send(json!({"type": "event", "event": "output", "body": {"category": category, "output": format!("{text}\n")}}));
}

fn forward_log(s: &ScriptEngine, out: &Sender<Value>) {
    for line in s.drain_log() {
        emit(out, "stdout", &line);
    }
}

/// Serves a Lua stop (see the module docs).
struct LuaServe {
    inbox: SharedInbox,
    out: Sender<Value>,
    regs: Arc<Mutex<Regs>>,
    chunk: String,
    path: PathBuf,
}

impl LuaServe {
    fn send(&self, msg: Value) {
        let _ = self.out.send(msg);
    }

    fn respond(&self, req: &Value, result: Result<Value, String>) {
        self.send(response(req, result));
    }

    fn stack_trace(&self, stop: &LuaStop<'_>, args: Option<&Map<String, Value>>) -> Value {
        let thread = arg(args, "threadId")
            .and_then(Value::as_i64)
            .unwrap_or(LUA_THREAD);
        if thread != LUA_THREAD {
            let pc = lock(&self.regs).pc;
            return json!({"stackFrames": [{
                "id": HOST_FRAME,
                "name": format!("${pc:04X} (between frames: the Lua thread is stopped)"),
                "line": 0, "column": 0,
                "instructionPointerReference": format!("0x{pc:04X}"),
                "presentationHint": "subtle",
            }], "totalFrames": 1});
        }
        let file = self.path.file_name().map_or_else(
            || self.path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let frames: Vec<Value> = stop
            .frames()
            .into_iter()
            .enumerate()
            .map(|(i, f)| {
                let id = FRAME_BASE + i64::try_from(i).unwrap_or(0);
                if f.debugged && f.source == self.chunk {
                    json!({
                        "id": id, "name": f.name,
                        "line": f.line.unwrap_or(0), "column": 1,
                        "source": {"name": file, "path": self.path.to_string_lossy()},
                    })
                } else {
                    json!({
                        "id": id,
                        "name": format!("{} [{}]", f.name, if f.source.is_empty() { "host" } else { &f.source }),
                        "line": 0, "column": 0, "presentationHint": "subtle",
                    })
                }
            })
            .collect();
        let total = frames.len();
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
        Ok(json!({"variables": vars.into_iter().map(|v| var_json(&v)).collect::<Vec<_>>()}))
    }
}

fn var_json(v: &rustynes_script::LuaVar) -> Value {
    let r = v
        .children
        .map_or(0, |h| REF_TABLE_BASE + i64::try_from(h).unwrap_or(0));
    json!({"name": v.name, "value": v.value, "type": v.type_name, "variablesReference": r})
}

fn lua_frame(args: Option<&Map<String, Value>>) -> Option<usize> {
    let id = arg(args, "frameId").and_then(Value::as_i64)?;
    usize::try_from(id - FRAME_BASE).ok()
}

impl LuaStopHandler for LuaServe {
    // One arm per DAP command, as in the server.
    #[allow(clippy::too_many_lines)]
    fn on_stop(&mut self, stop: &mut LuaStop<'_>) -> LuaResume {
        let reason = match stop.reason() {
            LuaStopReason::Breakpoint => "breakpoint",
            LuaStopReason::Step => "step",
            LuaStopReason::Pause => "pause",
        };
        self.send(json!({"type": "event", "event": "stopped", "body": {"reason": reason, "threadId": LUA_THREAD, "allThreadsStopped": true}}));
        loop {
            let incoming = lock(&self.inbox).recv_fresh();
            let req = match incoming {
                Incoming::Eof => {
                    // The client went away: end the session from here.
                    lock(&self.inbox).defer(Incoming::Eof);
                    return LuaResume::Abort;
                }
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
                ),
                "stackTrace" => {
                    let body = self.stack_trace(stop, args);
                    self.respond(&req, Ok(body));
                }
                "scopes" => {
                    let id = arg(args, "frameId").and_then(Value::as_i64).unwrap_or(-1);
                    let r = if id == HOST_FRAME {
                        Ok(json!({"scopes": [{"name": "Registers", "presentationHint": "registers", "variablesReference": REF_REGISTERS, "expensive": false}]}))
                    } else if let Some(n) = lua_frame(args).filter(|&n| n < stop.frames().len()) {
                        let base = REF_SCOPE_BASE + 2 * i64::try_from(n).unwrap_or(0);
                        Ok(json!({"scopes": [
                            {"name": "Locals", "presentationHint": "locals", "variablesReference": base, "expensive": false},
                            {"name": "Upvalues", "variablesReference": base + 1, "expensive": false},
                        ]}))
                    } else {
                        Err(format!("no frame {id}"))
                    };
                    self.respond(&req, r);
                }
                "variables" => {
                    let r = arg(args, "variablesReference").and_then(Value::as_i64).unwrap_or(0);
                    let body = self.variables(stop, r);
                    self.respond(&req, body);
                }
                "evaluate" => {
                    let expr = arg(args, "expression").and_then(Value::as_str).unwrap_or("");
                    let frame = lua_frame(args).unwrap_or(0);
                    let r = stop
                        .evaluate(frame, expr)
                        .map(|v| {
                            let mut j = var_json(&v);
                            j["result"] = j["value"].take();
                            j
                        });
                    self.respond(&req, r);
                }
                "setBreakpoints" => {
                    let path = arg(args, "source")
                        .and_then(|s| s.get("path"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let p = Path::new(path);
                    if p == self.path || p.canonicalize().is_ok_and(|c| c == self.path) {
                        let source = arg(args, "source").cloned().unwrap_or_else(|| json!({}));
                        let lines = requested_lines(args);
                        stop.set_breakpoints(&self.chunk, &lines);
                        self.respond(&req, Ok(lua_breakpoints(&lines, &source, 0)));
                    } else {
                        // A 6502 source: the engine is busy under this stop.
                        lock(&self.inbox).defer(Incoming::Message(req));
                    }
                }
                "setFunctionBreakpoints" | "setInstructionBreakpoints" => {
                    lock(&self.inbox).defer(Incoming::Message(req));
                }
                "setExceptionBreakpoints" => {
                    self.respond(&req, Ok(json!({"breakpoints": []})));
                }
                "pause" => self.respond(&req, Ok(json!({}))),
                "continue" => {
                    self.respond(&req, Ok(json!({"allThreadsContinued": true})));
                    return LuaResume::Continue;
                }
                "next" | "stepIn" | "stepOut" => {
                    if thread.is_some_and(|t| t != LUA_THREAD) {
                        self.respond(
                            &req,
                            Err("the Lua thread is stopped inside the script; step or continue it first".into()),
                        );
                        continue;
                    }
                    self.respond(&req, Ok(json!({})));
                    return match command {
                        "next" => LuaResume::StepOver,
                        "stepIn" => LuaResume::StepIn,
                        _ => LuaResume::StepOut,
                    };
                }
                "disconnect" | "terminate" => {
                    self.respond(&req, Ok(json!({})));
                    self.send(json!({"type": "event", "event": "terminated", "body": {}}));
                    lock(&self.inbox).defer(Incoming::Eof);
                    return LuaResume::Abort;
                }
                "readMemory" => self.respond(
                    &req,
                    Err("the machine is between frames under a Lua stop; continue the Lua thread first".into()),
                ),
                other => self.respond(
                    &req,
                    Err(format!("`{other}` is not available while the Lua thread is stopped")),
                ),
            }
        }
    }
}

/// The lines a `setBreakpoints` request names (`breakpoints[].line`, or the
/// deprecated `lines`).
#[must_use]
pub fn requested_lines(args: Option<&Map<String, Value>>) -> Vec<u32> {
    arg(args, "breakpoints")
        .and_then(Value::as_array)
        .map_or_else(
            || {
                arg(args, "lines")
                    .and_then(Value::as_array)
                    .map_or_default(|ls| ls.iter().filter_map(Value::as_u64).collect::<Vec<_>>())
            },
            |bps| {
                bps.iter()
                    .filter_map(|b| b.get("line").and_then(Value::as_u64))
                    .collect()
            },
        )
        .into_iter()
        .filter_map(|l| u32::try_from(l).ok())
        .collect()
}

/// The `setBreakpoints` body for a Lua source.
///
/// A Lua line breakpoint is reported verified as given: the line hook matches lines as Lua reports
/// them, so a breakpoint on a line with no code (a comment, a blank line)
/// simply never stops. Moving it to the next line with code would need every
/// function prototype loaded, and a script's are not when its breakpoints
/// are set.
#[must_use]
pub fn lua_breakpoints(lines: &[u32], source: &Value, first_id: i64) -> Value {
    let bps: Vec<Value> = lines
        .iter()
        .zip(first_id + 1..)
        .map(|(l, id)| json!({"id": id, "verified": true, "line": l, "source": source}))
        .collect();
    json!({"breakpoints": bps})
}
