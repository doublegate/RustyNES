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

use std::io::{BufReader, Write};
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
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("lua_e2e");
        std::fs::create_dir_all(&dir).expect("script dir");
        let script = dir.join(name);
        std::fs::write(&script, SCRIPT).expect("write script");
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
        let mut c = Self {
            child,
            stdin,
            rx,
            seq: 0,
            events: Vec::new(),
            script,
        };
        c.ok("initialize", json!({"adapterID": "rustynes"}));
        c.ok(
            "launch",
            json!({"program": CC65.rom_path(), "debugInfo": CC65.debug_path(), "script": c.script}),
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
        let status = self.child.wait().expect("exit");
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
    let r = c.response(cont);
    assert_eq!(r["success"], true, "{r}");
    let r = c.response(bp);
    assert_eq!(r["success"], true, "{r}");
    assert_eq!(r["body"]["breakpoints"][0]["verified"], true);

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
    let mut child = Command::new(env!("CARGO_BIN_EXE_rustynes-dap"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn rustynes-dap");
    let mut stdin = child.stdin.take().expect("stdin");
    let mut out = BufReader::new(child.stdout.take().expect("stdout"));
    let mut call = |seq: i64, command: &str, arguments: Value| {
        write_message(
            &mut stdin,
            &json!({"seq": seq, "type": "request", "command": command, "arguments": arguments}),
        )
        .expect("write");
        loop {
            let m = read_message(&mut out).expect("read").expect("message");
            if m["type"] == "response" && m["request_seq"] == seq {
                return m;
            }
        }
    };
    call(1, "initialize", json!({}));
    let r = call(2, "launch", json!({"program": CC65.rom_path()}));
    assert_eq!(r["success"], true, "{r}");
    let r = call(3, "threads", json!({}));
    assert_eq!(r["body"]["threads"], json!([{"id": 1, "name": "6502"}]));
    call(4, "disconnect", json!({}));
    stdin.flush().ok();
    assert!(child.wait().expect("exit").success());
}
