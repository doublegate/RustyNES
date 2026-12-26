// SPDX-License-Identifier: GPL-3.0-or-later
//! The v3.7.4 `DB-4` gate: a scripted DAP client drives the real
//! `rustynes-dap` binary with a Lua script launched beside the cc65 fixture
//! ROM, and debugs the script as thread 2: a line breakpoint stops it with
//! its stack, locals and upvalues; `next`, `stepIn` and `stepOut` move
//! through it; the script keeps running frame by frame between stops; and
//! the 6502 thread is still there (its breakpoint requests made during a Lua
//! stop are answered when the script resumes).
#![cfg(feature = "lua")]

mod common;

use std::io::BufReader;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use common::CC65;
use rustynes_dap::dap::{read_message, write_message};
use serde_json::{Value, json};

const TIMEOUT: Duration = Duration::from_secs(60);

/// The script under test. Each line's number is in its trailing comment.
const SCRIPT: &str = "\
local frames = 20                 -- 1
local function tick(n)            -- 2
  local doubled = n * 2           -- 3
  frames = frames + 1             -- 4
  return doubled                  -- 5
end                               -- 6
emu.onFrame(function()            -- 7
  local got = tick(frames)        -- 8
  print('got ' .. got)            -- 9
end)                              -- 10
";

struct Client {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Value>,
    seq: i64,
    events: Vec<Value>,
    script: PathBuf,
}

impl Client {
    /// Start the adapter, launch the fixture ROM with the script (written to
    /// `name` in the test's own target directory) and with `lines` as the
    /// script's breakpoints, and finish configuration.
    fn launch(name: &str, lines: &[u32]) -> Self {
        Self::launch_script(name, SCRIPT, lines, false)
    }

    /// [`Self::launch`] with a script text and `stopOnEntry`.
    fn launch_script(name: &str, text: &str, lines: &[u32], stop_on_entry: bool) -> Self {
        Self::launch_with(name, text, lines, stop_on_entry, true)
    }

    /// The launch, optionally without debug information: the ROM is copied
    /// beside the script, where no `.dbg` / `.elf` is found, so no function
    /// hooks split the frames.
    fn launch_with(
        name: &str,
        text: &str,
        lines: &[u32],
        stop_on_entry: bool,
        debug_info: bool,
    ) -> Self {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("lua_e2e");
        std::fs::create_dir_all(&dir).expect("script dir");
        let script = dir.join(name);
        std::fs::write(&script, text).expect("write script");
        let mut c = Self::start(script);
        c.ok("initialize", json!({"adapterID": "rustynes"}));
        c.ok(
            "launch",
            if debug_info {
                json!({"program": CC65.rom_path(), "debugInfo": CC65.debug_path(), "script": c.script, "stopOnEntry": stop_on_entry})
            } else {
                let rom = dir.join(format!("{name}.nes"));
                std::fs::copy(CC65.rom_path(), &rom).expect("copy rom");
                json!({"program": rom, "script": c.script, "stopOnEntry": stop_on_entry})
            },
        );
        c.event("initialized");
        let bps: Vec<Value> = lines.iter().map(|l| json!({"line": l})).collect();
        let body = c.ok(
            "setBreakpoints",
            json!({"source": {"path": c.script}, "breakpoints": bps}),
        );
        for b in body["breakpoints"].as_array().expect("breakpoints") {
            assert_eq!(b["verified"], true, "{b}");
        }
        c.ok("configurationDone", json!({}));
        c
    }

    /// Spawn the adapter: a reader thread feeds a channel every wait reads
    /// with a timeout, and `Drop` kills the child, so a hung adapter fails
    /// the test instead of stalling it.
    fn start(script: PathBuf) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_rustynes-dap"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn rustynes-dap");
        let stdin = child.stdin.take().expect("stdin");
        let stdout = child.stdout.take().expect("stdout");
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut r = BufReader::new(stdout);
            while let Ok(Some(m)) = read_message(&mut r) {
                if tx.send(m).is_err() {
                    return;
                }
            }
        });
        Self {
            child,
            stdin,
            rx,
            seq: 0,
            events: Vec::new(),
            script,
        }
    }

    fn send(&mut self, command: &str, arguments: &Value) -> i64 {
        self.seq += 1;
        let msg = json!({"seq": self.seq, "type": "request", "command": command, "arguments": *arguments});
        write_message(&mut self.stdin, &msg).expect("write request");
        self.seq
    }

    fn next(&self) -> Value {
        self.rx
            .recv_timeout(TIMEOUT)
            .expect("the adapter answered within the timeout")
    }

    fn response(&mut self, seq: i64) -> Value {
        if let Some(i) = self
            .events
            .iter()
            .position(|m| m["type"] == "response" && m["request_seq"] == seq)
        {
            return self.events.remove(i);
        }
        loop {
            let m = self.next();
            if m["type"] == "response" && m["request_seq"] == seq {
                return m;
            }
            self.events.push(m);
        }
    }

    // Callers pass `json!` literals; taking them by value reads better.
    #[allow(clippy::needless_pass_by_value)]
    fn ok(&mut self, command: &str, arguments: Value) -> Value {
        let seq = self.send(command, &arguments);
        let r = self.response(seq);
        assert_eq!(r["success"], true, "{command} failed: {r}");
        r["body"].clone()
    }

    fn event(&mut self, name: &str) -> Value {
        if let Some(i) = self
            .events
            .iter()
            .position(|e| e["type"] == "event" && e["event"] == name)
        {
            return self.events.remove(i);
        }
        loop {
            let m = self.next();
            if m["type"] == "event" && m["event"] == name {
                return m;
            }
            self.events.push(m);
        }
    }

    /// Wait for a stop and return `(reason, threadId)`.
    fn stopped(&mut self) -> (String, i64) {
        let e = self.event("stopped");
        (
            e["body"]["reason"].as_str().expect("reason").to_owned(),
            e["body"]["threadId"].as_i64().expect("threadId"),
        )
    }

    fn lua_frames(&mut self) -> Vec<Value> {
        let st = self.ok("stackTrace", json!({"threadId": 2}));
        st["stackFrames"].as_array().expect("frames").clone()
    }

    /// `(name, value)` of a frame's scope (`0` Locals, `1` Upvalues).
    fn scope(&mut self, frame: &Value, which: usize) -> Vec<(String, String)> {
        let scopes = self.ok("scopes", json!({"frameId": frame["id"]}));
        let s = &scopes["scopes"][which];
        assert_eq!(s["name"], ["Locals", "Upvalues"][which]);
        let vars = self.ok(
            "variables",
            json!({"variablesReference": s["variablesReference"]}),
        );
        vars["variables"]
            .as_array()
            .expect("variables")
            .iter()
            .map(|v| {
                (
                    v["name"].as_str().expect("name").to_owned(),
                    v["value"].as_str().expect("value").to_owned(),
                )
            })
            .collect()
    }

    fn finish(mut self) {
        self.ok("disconnect", json!({}));
        let status = common::wait_for_exit(&mut self.child);
        assert!(status.success(), "the adapter exited with {status}");
    }
}

impl Drop for Client {
    /// A failed test must not leave the adapter running (it holds the test
    /// runner's stderr open).
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
}

fn has(vars: &[(String, String)], name: &str, value: &str) -> bool {
    vars.iter().any(|(n, v)| n == name && v == value)
}

#[test]
fn a_lua_breakpoint_shows_the_stack_locals_and_upvalues_frame_by_frame() {
    let mut c = Client::launch("break.lua", &[3]);
    assert_eq!(c.stopped(), ("breakpoint".to_owned(), 2));

    let threads = c.ok("threads", json!({}));
    assert_eq!(
        threads["threads"],
        json!([{"id": 1, "name": "6502"}, {"id": 2, "name": "Lua"}])
    );

    let frames = c.lua_frames();
    assert_eq!(frames[0]["name"], "tick");
    assert_eq!(frames[0]["line"], 3);
    assert_eq!(frames[0]["source"]["name"], "break.lua");
    // The callback that called `tick`, on line 8.
    assert!(frames.iter().any(|f| f["line"] == 8), "{frames:?}");

    let locals = c.scope(&frames[0], 0);
    assert!(has(&locals, "n", "20"), "{locals:?}");
    let upvalues = c.scope(&frames[0], 1);
    assert!(has(&upvalues, "frames", "20"), "{upvalues:?}");

    let e = c.ok(
        "evaluate",
        json!({"expression": "n", "frameId": frames[0]["id"]}),
    );
    assert_eq!(e["result"], "20");

    // The machine shows one frame and its registers while Lua is stopped.
    let st = c.ok("stackTrace", json!({"threadId": 1}));
    let host = &st["stackFrames"][0];
    let scopes = c.ok("scopes", json!({"frameId": host["id"]}));
    assert_eq!(scopes["scopes"][0]["name"], "Registers");
    let regs = c.ok(
        "variables",
        json!({"variablesReference": scopes["scopes"][0]["variablesReference"]}),
    );
    assert!(
        regs["variables"]
            .as_array()
            .expect("registers")
            .iter()
            .any(|v| v["name"] == "PC"),
        "{regs}"
    );

    // Continue: the machine runs a frame, the callback runs again, and the
    // breakpoint stops with the next value.
    c.ok("continue", json!({"threadId": 2}));
    assert_eq!(c.stopped(), ("breakpoint".to_owned(), 2));
    let frames = c.lua_frames();
    let locals = c.scope(&frames[0], 0);
    assert!(has(&locals, "n", "21"), "{locals:?}");
    // The script's `print` arrived as output (after the launch summary on
    // the console category).
    let out = loop {
        let e = c.event("output");
        if e["body"]["category"] == "stdout" {
            break e;
        }
    };
    assert_eq!(out["body"]["output"], "got 40\n");
    c.finish();
}

#[test]
fn next_steps_over_the_call_and_step_in_out_enter_and_leave_it() {
    let mut c = Client::launch("step.lua", &[8]);
    assert_eq!(c.stopped(), ("breakpoint".to_owned(), 2));
    assert_eq!(c.lua_frames()[0]["line"], 8);

    // `next` runs `tick` without stopping in it.
    c.ok("next", json!({"threadId": 2}));
    assert_eq!(c.stopped(), ("step".to_owned(), 2));
    let frames = c.lua_frames();
    assert_eq!(frames[0]["line"], 9);
    let locals = c.scope(&frames[0], 0);
    assert!(has(&locals, "got", "40"), "{locals:?}");

    // Next frame, line 8 again: step into `tick`, then out of it.
    c.ok("continue", json!({"threadId": 2}));
    assert_eq!(c.stopped(), ("breakpoint".to_owned(), 2));
    c.ok("stepIn", json!({"threadId": 2}));
    assert_eq!(c.stopped(), ("step".to_owned(), 2));
    let frames = c.lua_frames();
    assert_eq!(frames[0]["name"], "tick");
    assert_eq!(frames[0]["line"], 3);
    c.ok("stepOut", json!({"threadId": 2}));
    assert_eq!(c.stopped(), ("step".to_owned(), 2));
    let frames = c.lua_frames();
    assert_ne!(frames[0]["name"], "tick", "{frames:?}");
    assert!(
        matches!(frames[0]["line"].as_u64(), Some(8 | 9)),
        "{frames:?}"
    );
    c.finish();
}

#[test]
fn pause_stops_the_script_and_6502_requests_wait_for_it() {
    let mut c = Client::launch("pause.lua", &[]);
    c.ok("pause", json!({"threadId": 2}));
    assert_eq!(c.stopped(), ("pause".to_owned(), 2));

    // A 6502 breakpoint request made at a Lua stop is answered once the
    // script resumes, after the `continue` that resumed it.
    let bp = c.send(
        "setInstructionBreakpoints",
        &json!({"breakpoints": [{"instructionReference": "0x8000"}]}),
    );
    let cont = c.send("continue", &json!({"threadId": 2}));
    // Read the raw stream: the order the two responses ARRIVE in is the
    // guarantee (a buffered lookup would hide a breakpoint answered first).
    let mut order = Vec::new();
    while order.len() < 2 {
        let m = c.next();
        if m["type"] == "response" && (m["request_seq"] == bp || m["request_seq"] == cont) {
            assert_eq!(m["success"], true, "{m}");
            if m["request_seq"] == bp {
                assert_eq!(m["body"]["breakpoints"][0]["verified"], true);
            }
            order.push(m["request_seq"].as_i64().expect("seq"));
        } else {
            c.events.push(m);
        }
    }
    assert_eq!(
        order,
        [cont, bp],
        "the queued request is answered after the continue"
    );

    // A request that needs the machine is refused, not hung, at a Lua stop.
    c.ok("pause", json!({"threadId": 2}));
    assert_eq!(c.stopped(), ("pause".to_owned(), 2));
    let seq = c.send(
        "readMemory",
        &json!({"memoryReference": "0x0000", "count": 4}),
    );
    let r = c.response(seq);
    assert_eq!(r["success"], false, "{r}");

    // Disconnecting at a Lua stop ends the session cleanly.
    c.finish();
}

#[test]
fn without_a_script_there_is_one_thread() {
    let mut c = Client::start(PathBuf::new());
    c.ok("initialize", json!({}));
    c.ok("launch", json!({"program": CC65.rom_path()}));
    let r = c.ok("threads", json!({}));
    assert_eq!(r["threads"], json!([{"id": 1, "name": "6502"}]));
    c.finish();
}

#[test]
fn disconnect_at_a_top_level_stop_sends_nothing_after_terminated() {
    // A breakpoint on the script's first line stops during
    // `configurationDone`; with `stopOnEntry` the server would otherwise go on
    // to report an entry stop. A 6502 request queued at the stop is dropped.
    let mut c = Client::launch_script("toplevel.lua", SCRIPT, &[1], true);
    assert_eq!(c.stopped(), ("breakpoint".to_owned(), 2));
    let _queued = c.send(
        "setInstructionBreakpoints",
        &json!({"breakpoints": [{"instructionReference": "0x8000"}]}),
    );
    let d = c.send("disconnect", &json!({}));
    let r = c.response(d);
    assert_eq!(r["success"], true, "{r}");
    c.event("terminated");
    let status = common::wait_for_exit(&mut c.child);
    assert!(status.success(), "{status}");
    // The adapter exited; read until the reader thread reaches the end of
    // its output (the channel disconnects), so a late message cannot slip
    // past the check. Nothing may follow `terminated`.
    let deadline = std::time::Instant::now() + TIMEOUT;
    let mut after = Vec::new();
    loop {
        match c.rx.recv_timeout(Duration::from_millis(200)) {
            Ok(m) => after.push(m),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                assert!(
                    std::time::Instant::now() < deadline,
                    "the reader never ended"
                );
            }
        }
    }
    assert!(after.is_empty(), "sent after terminated: {after:?}");
}

#[test]
fn a_failed_script_exits_its_thread() {
    let mut c = Client::launch_script(
        "fails.lua",
        "emu.onFrame(function() error('boom') end)\n",
        &[],
        false,
    );
    let e = c.event("thread");
    assert_eq!(e["body"], json!({"reason": "exited", "threadId": 2}));
    let threads = c.ok("threads", json!({}));
    assert_eq!(threads["threads"], json!([{"id": 1, "name": "6502"}]));
    let seq = c.send("pause", &json!({"threadId": 2}));
    let r = c.response(seq);
    assert_eq!(r["success"], false, "{r}");
    c.finish();
}

#[test]
fn a_stop_pages_its_stack_evaluates_only_lua_frames_and_prints_first() {
    let mut c = Client::launch("paging.lua", &[3]);
    // Frame 1's `print` runs after the stop; on the next frame's stop the
    // output arrives BEFORE the stopped event.
    assert_eq!(c.stopped(), ("breakpoint".to_owned(), 2));
    c.ok("continue", json!({"threadId": 2}));
    loop {
        let m = c.next();
        if m["type"] == "event" && m["event"] == "output" && m["body"]["category"] == "stdout" {
            assert_eq!(m["body"]["output"], "got 40\n");
            break;
        }
        assert!(
            !(m["type"] == "event" && m["event"] == "stopped"),
            "stopped before the script's output: {m}"
        );
    }
    assert_eq!(c.stopped(), ("breakpoint".to_owned(), 2));
    let all = c.lua_frames();
    assert!(all.len() >= 2, "{all:?}");
    let page = c.ok(
        "stackTrace",
        json!({"threadId": 2, "startFrame": 1, "levels": 1}),
    );
    assert_eq!(page["stackFrames"].as_array().expect("frames").len(), 1);
    assert_eq!(page["stackFrames"][0]["id"], all[1]["id"]);
    assert_eq!(page["totalFrames"], all.len());
    // The 6502's one frame pages too: a page past it is empty.
    let past = c.ok("stackTrace", json!({"threadId": 1, "startFrame": 1}));
    assert_eq!(past["stackFrames"], json!([]));
    assert_eq!(past["totalFrames"], 1);
    // The 6502's frame under a Lua stop is not a Lua frame.
    let host = c.ok("stackTrace", json!({"threadId": 1}));
    let seq = c.send(
        "evaluate",
        &json!({"expression": "n", "frameId": host["stackFrames"][0]["id"]}),
    );
    let r = c.response(seq);
    assert_eq!(r["success"], false, "{r}");
    // An absurd frame id is refused, not wrapped.
    let seq = c.send("evaluate", &json!({"expression": "n", "frameId": i64::MIN}));
    let r = c.response(seq);
    assert_eq!(r["success"], false, "{r}");
    // A `frameId` that is not a number is refused, not taken as frame 0.
    let seq = c.send("evaluate", &json!({"expression": "n", "frameId": "bad"}));
    let r = c.response(seq);
    assert_eq!(r["success"], false, "{r}");
    // A breakpoint past the script's last line is answered unverified, in
    // its own slot.
    let body = c.ok(
        "setBreakpoints",
        json!({"source": {"path": c.script}, "breakpoints": [{"line": 3}, {"line": 100}]}),
    );
    assert_eq!(body["breakpoints"][0]["verified"], true, "{body}");
    assert_eq!(body["breakpoints"][1]["verified"], false, "{body}");
    let e = c.ok("evaluate", json!({"expression": "n"}));
    assert_eq!(
        e,
        json!({"result": "21", "type": "integer", "variablesReference": 0})
    );
    c.finish();
}

#[test]
fn output_printed_before_a_stop_arrives_before_the_stopped_event() {
    let mut c = Client::launch_script(
        "printfirst.lua",
        "print('before the stop')\nlocal x = 1\n",
        &[2],
        false,
    );
    loop {
        let m = c.next();
        if m["type"] == "event" && m["event"] == "output" && m["body"]["category"] == "stdout" {
            assert_eq!(m["body"]["output"], "before the stop\n");
            break;
        }
        assert!(
            !(m["type"] == "event" && m["event"] == "stopped"),
            "stopped before the script's output: {m}"
        );
    }
    assert_eq!(c.stopped(), ("breakpoint".to_owned(), 2));
    c.finish();
}

/// The reset vector of the fixture ROM (the 6502's first instruction).
fn reset_vector() -> u16 {
    let rom = std::fs::read(CC65.rom_path()).expect("rom");
    let prg = usize::from(rom[4]) * 16 * 1024;
    let at = 16 + prg - 4;
    u16::from_le_bytes([rom[at], rom[at + 1]])
}

#[test]
fn a_6502_breakpoint_set_at_a_top_level_lua_stop_holds_from_the_first_instruction() {
    // Without `stopOnEntry` the machine starts at the reset vector right
    // after `configurationDone`; a breakpoint there, sent while the script's
    // top level is stopped, must already be armed when it starts.
    let mut c = Client::launch_script("reset.lua", SCRIPT, &[1], false);
    assert_eq!(c.stopped(), ("breakpoint".to_owned(), 2));
    let pc = reset_vector();
    let bp = c.send(
        "setInstructionBreakpoints",
        &json!({"breakpoints": [{"instructionReference": format!("0x{pc:04X}")}]}),
    );
    c.ok("continue", json!({"threadId": 2}));
    let r = c.response(bp);
    assert_eq!(r["body"]["breakpoints"][0]["verified"], true, "{r}");
    assert_eq!(c.stopped(), ("breakpoint".to_owned(), 1));
    let regs_pc = c.ok("evaluate", json!({"expression": "PC"}));
    assert_eq!(regs_pc["result"], format!("${pc:04X}"));
    c.finish();
}

#[test]
fn stepping_the_lua_thread_from_a_6502_stop_reports_a_step() {
    let mut c = Client::launch_script("stepfrom6502.lua", SCRIPT, &[], true);
    assert_eq!(c.stopped(), ("entry".to_owned(), 1));
    c.ok("next", json!({"threadId": 2}));
    assert_eq!(c.stopped(), ("step".to_owned(), 2));
    c.finish();
}

#[test]
fn a_script_argument_that_is_not_a_path_is_refused() {
    let mut c = Client::start(PathBuf::new());
    c.ok("initialize", json!({}));
    let seq = c.send(
        "launch",
        &json!({"program": CC65.rom_path(), "script": ["a.lua"]}),
    );
    let r = c.response(seq);
    assert_eq!(r["success"], false, "{r}");
    c.finish();
}

#[test]
fn every_request_deferred_at_a_lua_stop_is_answered_before_the_next_stop() {
    // A breakpoint every frame: two 6502 requests sent at one stop must both
    // be answered (and armed) before the next frame's stop.
    // Without debug information no function hook returns mid-frame, so the
    // only poll before the next stop is the one right after this one.
    let mut c = Client::launch_with("twodeferred.lua", SCRIPT, &[3], false, false);
    assert_eq!(c.stopped(), ("breakpoint".to_owned(), 2));
    let a = c.send(
        "setInstructionBreakpoints",
        &json!({"breakpoints": [{"instructionReference": "0xFFF0"}]}),
    );
    let b = c.send("setFunctionBreakpoints", &json!({"breakpoints": []}));
    c.ok("continue", json!({"threadId": 2}));
    let mut answered = Vec::new();
    loop {
        let m = c.next();
        if m["type"] == "response" && (m["request_seq"] == a || m["request_seq"] == b) {
            assert_eq!(m["success"], true, "{m}");
            answered.push(m["request_seq"].as_i64().expect("seq"));
        } else if m["type"] == "event" && m["event"] == "stopped" {
            assert_eq!(answered, [a, b], "both answered before the next stop");
            break;
        }
    }
    c.finish();
}

/// Stop the 6502 in `main` with the Lua thread running and nothing armed.
fn stopped_in_main(name: &str) -> Client {
    let mut c = Client::launch_script(name, SCRIPT, &[], true);
    assert_eq!(c.stopped(), ("entry".to_owned(), 1));
    c.ok(
        "setBreakpoints",
        json!({"source": {"path": common::source()}, "breakpoints": [{"line": common::line("main-call")}]}),
    );
    c.ok("continue", json!({"threadId": 1}));
    assert_eq!(c.stopped(), ("breakpoint".to_owned(), 1));
    c.ok(
        "setBreakpoints",
        json!({"source": {"path": common::source()}, "breakpoints": []}),
    );
    c
}

/// A `pause` of the Lua thread while the 6502 is stepping is the script's
/// alone. Stepping out of `main` runs for good, so the first stop must be the
/// script's; the step used to end with a stop of the 6502.
#[test]
fn pausing_the_lua_thread_leaves_a_6502_step_running() {
    let mut c = stopped_in_main("pause_step.lua");
    c.ok("stepOut", json!({"threadId": 1}));
    c.ok("pause", json!({"threadId": 2}));
    assert_eq!(c.stopped(), ("pause".to_owned(), 2));
    c.finish();
}

/// Continuing from a Lua stop met in the middle of a 6502 step resumes every
/// thread: the step is over and does not stop later. What was set aside at the
/// Lua stop is answered before anything else stops.
#[test]
fn continuing_from_a_lua_stop_ends_a_6502_step_after_the_deferred_answers() {
    let mut c = stopped_in_main("supersede.lua");
    c.ok(
        "setBreakpoints",
        json!({"source": {"path": c.script}, "breakpoints": [{"line": 8}]}),
    );
    // A frame is some hundreds of these steps; one of them contains its end.
    let mut steps = 0;
    while {
        c.ok("next", json!({"threadId": 1}));
        c.stopped() == ("step".to_owned(), 1)
    } {
        steps += 1;
        assert!(steps < 20_000, "no frame ever ended");
    }
    let deferred = c.send("setFunctionBreakpoints", &json!({"breakpoints": []}));
    c.ok("continue", json!({"threadId": 2}));
    assert_eq!(
        c.stopped(),
        ("breakpoint".to_owned(), 2),
        "the next stop is the script's, a frame later"
    );
    assert!(
        c.events
            .iter()
            .any(|m| m["type"] == "response" && m["request_seq"] == deferred),
        "the deferred request was answered before the stop"
    );
    c.finish();
}

/// A script that registers nothing to run has finished with its top level: its
/// thread exits and is listed no more. One whose only driver returns exits
/// then.
#[test]
fn a_script_with_nothing_left_to_run_exits_its_thread() {
    for (name, text) in [
        ("top_only.lua", "print('done')\n"),
        (
            "driver_ends.lua",
            "emu.run(function()\n  emu.frameadvance()\nend)\n",
        ),
    ] {
        // The first has exited before the machine runs at all.
        let at_once = name == "top_only.lua";
        let mut c = Client::launch_script(name, text, &[], at_once);
        if at_once {
            assert_eq!(c.stopped(), ("entry".to_owned(), 1));
            let threads = c.ok("threads", json!({}));
            assert_eq!(threads["threads"], json!([{"id": 1, "name": "6502"}]));
        }
        let e = c.event("thread");
        assert_eq!(e["body"], json!({"reason": "exited", "threadId": 2}));
        let threads = c.ok("threads", json!({}));
        assert_eq!(threads["threads"], json!([{"id": 1, "name": "6502"}]));
        c.finish();
    }
}

/// `linesStartAt1: false`: the breakpoint the client calls line 2 is line 3,
/// and the stop on it is reported as line 2.
#[test]
fn a_client_that_numbers_lines_from_0_sees_its_own_numbers() {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("lua_e2e");
    std::fs::create_dir_all(&dir).expect("script dir");
    let script = dir.join("zero.lua");
    std::fs::write(&script, SCRIPT).expect("write script");
    let mut c = Client::start(script);
    c.ok(
        "initialize",
        json!({"linesStartAt1": false, "columnsStartAt1": false}),
    );
    c.ok(
        "launch",
        json!({"program": CC65.rom_path(), "debugInfo": CC65.debug_path(), "script": c.script}),
    );
    c.event("initialized");
    let body = c.ok(
        "setBreakpoints",
        json!({"source": {"path": c.script}, "breakpoints": [{"line": 2}]}),
    );
    assert_eq!(body["breakpoints"][0]["line"], 2);
    c.ok("configurationDone", json!({}));
    assert_eq!(c.stopped(), ("breakpoint".to_owned(), 2));
    let frame = c.lua_frames()[0].clone();
    assert_eq!(frame["name"], "tick");
    assert_eq!((&frame["line"], &frame["column"]), (&json!(2), &json!(0)));
    c.finish();
}

/// A script with lone carriage returns for line ends has the lines Lua gives
/// it: a breakpoint past the first is accepted (`launch` checks) and stops.
#[test]
fn a_breakpoint_in_a_script_with_cr_line_ends_stops() {
    let text = SCRIPT.replace('\n', "\r");
    let mut c = Client::launch_script("cr.lua", &text, &[8], false);
    assert_eq!(c.stopped(), ("breakpoint".to_owned(), 2));
    assert_eq!(c.lua_frames()[0]["line"], 8);
    c.finish();
}

/// A `pause` of the 6502 after a Lua stop in the same run stops the machine,
/// whether it was running freely or stepping when the script stopped. The pause
/// is sent behind the `continue`, so it is waiting when the machine resumes.
#[test]
fn a_6502_pause_after_a_lua_stop_stops_the_machine() {
    for stepping in [false, true] {
        let mut c = stopped_in_main("pause_after.lua");
        c.ok(
            "setBreakpoints",
            json!({"source": {"path": c.script}, "breakpoints": [{"line": 8}]}),
        );
        let run = if stepping { "stepOut" } else { "continue" };
        c.ok(run, json!({"threadId": 1}));
        assert_eq!(c.stopped(), ("breakpoint".to_owned(), 2), "{run}");
        c.ok(
            "setBreakpoints",
            json!({"source": {"path": c.script}, "breakpoints": []}),
        );
        let resumed = c.send("continue", &json!({"threadId": 2}));
        let paused = c.send("pause", &json!({"threadId": 1}));
        assert_eq!(c.response(resumed)["success"], true);
        assert_eq!(c.response(paused)["success"], true);
        assert_eq!(c.stopped(), ("pause".to_owned(), 1), "{run}");
        // Once, and the machine is stopped: its stack can be read.
        let st = c.ok("stackTrace", json!({"threadId": 1}));
        let name = st["stackFrames"][0]["name"].as_str().expect("a name");
        assert!(matches!(name, "main" | "add3"), "{run}: {name}");
        assert!(!c.events.iter().any(|e| e["event"] == "stopped"), "{run}");
        // And again after running freely for a while.
        c.ok("continue", json!({"threadId": 1}));
        std::thread::sleep(Duration::from_millis(50));
        c.ok("pause", json!({"threadId": 1}));
        assert_eq!(c.stopped(), ("pause".to_owned(), 1), "{run}");
        c.finish();
    }
}

/// A step of the 6502 that a Lua stop ends exactly where the step was going,
/// with a breakpoint of the user's there: the stop is the breakpoint's. The
/// script moves the machine to the address to make the two meet.
#[test]
fn a_breakpoint_where_a_superseded_step_was_going_still_stops() {
    // Where `main` returns to, and `S` there: its `JSR`'s return address is on
    // top of the stack while `main` is on a line of its own.
    let mut c = stopped_in_main("meet_probe.lua");
    c.ok("stackTrace", json!({"threadId": 1}));
    let scopes = c.ok("scopes", json!({"frameId": 0}));
    let registers = scopes["scopes"]
        .as_array()
        .expect("scopes")
        .iter()
        .find(|s| s["name"] == "Registers")
        .expect("registers")["variablesReference"]
        .clone();
    let vars = c.ok("variables", json!({"variablesReference": registers}));
    let s = vars["variables"]
        .as_array()
        .expect("variables")
        .iter()
        .find(|v| v["name"] == "S")
        .and_then(|v| v["value"].as_str())
        .and_then(|v| u8::from_str_radix(v.trim_start_matches('$'), 16).ok())
        .expect("S");
    let byte = |c: &mut Client, at: u8| {
        let r = c.ok(
            "evaluate",
            json!({"expression": format!("$01{at:02X}"), "frameId": 0}),
        );
        let text = r["result"].as_str().expect("a value").to_owned();
        let hex = text
            .split("0x")
            .nth(1)
            .or_else(|| text.strip_prefix('$'))
            .expect("hex");
        u8::from_str_radix(&hex[..2], 16).expect("a byte")
    };
    let pushed = [1, 2].map(|n| byte(&mut c, s.wrapping_add(n)));
    let target = u16::from_le_bytes(pushed) + 1;
    c.finish();

    let script = format!(
        "\
local n = 0                              -- 1
emu.onFrame(function()                   -- 2
  n = n + 1                              -- 3
  if n == 60 then                        -- 4
    emu:setState({{ pc = {target}, s = {} }})  -- 5
  end                                    -- 6
end)                                     -- 7
",
        s.wrapping_add(2)
    );
    let mut c = Client::launch_script("meet.lua", &script, &[5], true);
    assert_eq!(c.stopped(), ("entry".to_owned(), 1));
    let lines = |c: &mut Client, bps: Value| {
        c.ok(
            "setBreakpoints",
            json!({"source": {"path": common::source()}, "breakpoints": bps}),
        );
    };
    lines(&mut c, json!([{"line": common::line("main-call")}]));
    c.ok("continue", json!({"threadId": 1}));
    assert_eq!(c.stopped(), ("breakpoint".to_owned(), 1));
    lines(&mut c, json!([]));
    let at = format!("0x{target:04X}");
    c.ok(
        "setInstructionBreakpoints",
        json!({"breakpoints": [{"instructionReference": at}]}),
    );
    c.ok("stepOut", json!({"threadId": 1}));
    assert_eq!(c.stopped(), ("breakpoint".to_owned(), 2));
    c.ok("continue", json!({"threadId": 2}));
    assert_eq!(c.stopped(), ("breakpoint".to_owned(), 1));
    let st = c.ok("stackTrace", json!({"threadId": 1}));
    assert_eq!(st["stackFrames"][0]["instructionPointerReference"], at);
    c.finish();
}

/// `T-DAP-DEFERRED-BP-RACE`: a 6502 breakpoint removed at a Lua stop does not stop
/// the machine any more, not even where the frame the callback ran after ended. The
/// script parks the machine in a loop in RAM, and moves it onto the breakpoint while
/// a step runs an instruction at a time. The control keeps the breakpoint.
#[test]
fn a_breakpoint_removed_at_a_lua_stop_stops_nothing() {
    let script = "\
local n = 0                              -- 1
emu.onFrame(function()                   -- 2
  n = n + 1                              -- 3
  if n == 60 then                        -- 4
    for i, b in ipairs({0x4C, 0x00, 0x07}) do emu.write(0x06FF + i, b) end
    for i, b in ipairs({0x4C, 0x10, 0x07}) do emu.write(0x070F + i, b) end
    emu:setState({ pc = 0x0700 })        -- 7
  elseif n == 63 then                    -- 8
    emu:setState({ pc = 0x0710 })        -- 9
  end                                    -- 10
end)                                     -- 11
";
    for remove in [false, true] {
        let mut c = Client::launch_script("removed.lua", script, &[9], true);
        assert_eq!(c.stopped(), ("entry".to_owned(), 1));
        let both = json!({"breakpoints": [
            {"instructionReference": "0x0700"}, {"instructionReference": "0x0710"}]});
        c.ok("setInstructionBreakpoints", both);
        c.ok("continue", json!({"threadId": 1}));
        assert_eq!(c.stopped(), ("breakpoint".to_owned(), 1));
        c.ok(
            "setInstructionBreakpoints",
            json!({"breakpoints": [{"instructionReference": "0x0710"}]}),
        );
        c.ok("next", json!({"threadId": 1}));
        assert_eq!(c.stopped(), ("breakpoint".to_owned(), 2));
        if remove {
            let gone = c.send("setInstructionBreakpoints", &json!({"breakpoints": []}));
            c.ok("continue", json!({"threadId": 2}));
            assert_eq!(c.response(gone)["success"], true);
            std::thread::sleep(Duration::from_millis(50));
            c.ok("pause", json!({"threadId": 1}));
            assert_eq!(c.stopped(), ("pause".to_owned(), 1));
        } else {
            c.ok("continue", json!({"threadId": 2}));
            assert_eq!(c.stopped(), ("breakpoint".to_owned(), 1));
        }
        let pc = c.ok("evaluate", json!({"expression": "PC"}));
        assert_eq!(pc["result"], "$0710");
        c.finish();
    }
}

/// A `pause` of the 6502 during a step is answered first and stops once, like
/// one sent while the machine runs freely.
#[test]
fn a_pause_during_a_step_is_answered_before_the_stop() {
    for run in ["stepOut", "continue"] {
        let mut c = stopped_in_main("pause_order.lua");
        c.ok(run, json!({"threadId": 1}));
        let paused = c.send("pause", &json!({"threadId": 1}));
        assert_eq!(c.response(paused)["success"], true, "{run}");
        let stops = |c: &Client| c.events.iter().filter(|e| e["event"] == "stopped").count();
        assert_eq!(stops(&c), 0, "{run}: stopped before the answer");
        assert_eq!(c.stopped(), ("pause".to_owned(), 1), "{run}");
        c.ok("threads", json!({}));
        assert_eq!(stops(&c), 0, "{run}: a second stop");
        c.finish();
    }
}
