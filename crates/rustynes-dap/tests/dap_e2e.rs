// SPDX-License-Identifier: GPL-3.0-or-later
//! The `T-DEBUG-DAP` gate: a scripted Debug Adapter Protocol client drives
//! the real `rustynes-dap` binary over stdio, exactly as an editor would,
//! against the cc65 and the llvm-mos fixture. Each session stops at a source
//! breakpoint, steps a line and reads a variable; the values are the C
//! program's own (`add3(5)` sees `v == 5` and computes `r == 8`), so they
//! check the debugger against the program rather than against itself.

mod common;

use std::io::{BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use base64::Engine as _;
use common::{CC65, Fixture, LLVM_MOS};
use rustynes_dap::dap::{read_message, write_message};
use serde_json::{Value, json};

const TIMEOUT: Duration = Duration::from_secs(60);

struct Client {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Value>,
    seq: i64,
    /// Events seen while waiting for responses.
    events: Vec<Value>,
}

impl Client {
    fn start() -> Self {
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

    /// Send a request and return its response (events are queued).
    // Callers pass `json!` literals; taking them by value reads better.
    #[allow(clippy::needless_pass_by_value)]
    fn call(&mut self, command: &str, arguments: Value) -> Value {
        let seq = self.send(command, &arguments);
        loop {
            let m = self.next();
            if m["type"] == "response" && m["request_seq"] == seq {
                assert_eq!(m["command"], command);
                return m;
            }
            self.events.push(m);
        }
    }

    /// A successful response's body.
    // Callers pass `json!` literals; taking them by value reads better.
    #[allow(clippy::needless_pass_by_value)]
    fn ok(&mut self, command: &str, arguments: Value) -> Value {
        let r = self.call(command, arguments);
        assert_eq!(r["success"], true, "{command} failed: {r}");
        r["body"].clone()
    }

    /// Wait for the event `name` (taking any already queued first).
    fn event(&mut self, name: &str) -> Value {
        if let Some(i) = self.events.iter().position(|e| e["event"] == name) {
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

    fn stopped(&mut self) -> String {
        let e = self.event("stopped");
        e["body"]["reason"].as_str().expect("reason").to_owned()
    }

    fn top(&mut self) -> Value {
        let st = self.ok("stackTrace", json!({"threadId": 1}));
        st["stackFrames"].clone()
    }

    fn locals(&mut self, frame: i64) -> Vec<Value> {
        let scopes = self.ok("scopes", json!({"frameId": frame}));
        let r = scopes["scopes"][0]["variablesReference"].clone();
        assert_eq!(scopes["scopes"][0]["name"], "Locals");
        let vars = self.ok("variables", json!({"variablesReference": r}));
        vars["variables"].as_array().expect("variables").clone()
    }
}

fn number(v: &Value) -> u64 {
    v.as_str()
        .and_then(|s| s.split_whitespace().next())
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| panic!("not a number: {v}"))
}

fn local(vars: &[Value], name: &str) -> Value {
    vars.iter()
        .find(|v| v["name"] == name)
        .cloned()
        .unwrap_or_else(|| panic!("no local {name} in {vars:?}"))
}

// One editor session, in the order an editor sends its requests.
#[allow(clippy::too_many_lines)]
fn session(fx: Fixture) {
    let mut c = Client::start();
    let caps = c.ok(
        "initialize",
        json!({"adapterID": "rustynes", "linesStartAt1": true, "columnsStartAt1": true}),
    );
    assert_eq!(caps["supportsConfigurationDoneRequest"], true);
    assert_eq!(caps["supportsReadMemoryRequest"], true);
    c.ok(
        "launch",
        json!({
            "program": fx.rom_path(),
            "debugInfo": fx.debug_path(),
            "sourceRoot": common::source().parent().expect("dir"),
        }),
    );
    c.event("initialized");

    let src = common::source().canonicalize().expect("source path");
    let body = common::line("add3-body");
    let ret = common::line("add3-return");
    let bps = c.ok(
        "setBreakpoints",
        json!({"source": {"path": src}, "breakpoints": [{"line": body}, {"line": 2}]}),
    );
    assert_eq!(
        bps["breakpoints"][0]["verified"], true,
        "{}: {bps}",
        fx.name
    );
    assert_eq!(bps["breakpoints"][0]["line"], body);
    // Line 2 is in the comment header; the next line with code is add3's
    // opening brace (its prologue), so the breakpoint moves there.
    assert_eq!(bps["breakpoints"][1]["verified"], true);
    c.ok("setExceptionBreakpoints", json!({"filters": []}));
    c.ok(
        "setBreakpoints",
        json!({"source": {"path": src}, "breakpoints": [{"line": body}]}),
    );
    c.ok("configurationDone", json!({}));

    // Stop at the source breakpoint.
    assert_eq!(c.stopped(), "breakpoint", "{}", fx.name);
    let threads = c.ok("threads", json!({}));
    assert_eq!(threads["threads"][0]["id"], 1);
    let frames = c.top();
    assert_eq!(frames[0]["name"], "add3", "{}: {frames}", fx.name);
    assert_eq!(frames[0]["line"], body, "{}", fx.name);
    assert!(
        frames[0]["source"]["path"]
            .as_str()
            .is_some_and(|p| p.ends_with("dapdemo.c"))
    );
    assert_eq!(frames[1]["name"], "main", "{}", fx.name);
    assert_eq!(
        frames[1]["line"],
        common::line("main-call"),
        "{}: the caller's line",
        fx.name
    );
    let vars = c.locals(0);
    assert_eq!(number(&local(&vars, "v")["value"]), 5, "{}: v", fx.name);
    let main_vars = c.locals(1);
    assert_eq!(
        number(&local(&main_vars, "local")["value"]),
        5,
        "{}: main's local",
        fx.name
    );

    // Step a line and read the variable it assigned.
    c.ok("next", json!({"threadId": 1}));
    assert_eq!(c.stopped(), "step", "{}", fx.name);
    assert_eq!(
        c.top()[0]["line"],
        ret,
        "{}: next reaches the return line",
        fx.name
    );
    let r = local(&c.locals(0), "r");
    assert_eq!(number(&r["value"]), 8, "{}: r = v + 3", fx.name);

    // The same value through readMemory and evaluate.
    let mem_ref = r["memoryReference"]
        .as_str()
        .expect("memoryReference")
        .to_owned();
    let mem = c.ok(
        "readMemory",
        json!({"memoryReference": mem_ref, "count": 1}),
    );
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(mem["data"].as_str().expect("data"))
        .expect("base64");
    assert_eq!(bytes, vec![8], "{}", fx.name);
    let ev = c.ok(
        "evaluate",
        json!({"expression": "r", "frameId": 0, "context": "hover"}),
    );
    assert_eq!(number(&ev["result"]), 8, "{}", fx.name);

    // Second call: continue to the breakpoint again.
    c.ok("continue", json!({"threadId": 1}));
    assert_eq!(c.stopped(), "breakpoint", "{}", fx.name);
    assert_eq!(
        number(&local(&c.locals(0), "v")["value"]),
        8,
        "{}: second call",
        fx.name
    );
    let g = c.ok(
        "evaluate",
        json!({"expression": "counter", "frameId": 0, "context": "watch"}),
    );
    assert_eq!(number(&g["result"]), 8, "{}: the global", fx.name);
    let regs = c.ok("variables", json!({"variablesReference": 2}));
    assert_eq!(regs["variables"][5]["name"], "PC");
    // v3.7.4 DB-1: the DMC internals hang off Registers as an expandable
    // child. The fixture plays no sample, so the reader is idle.
    assert_eq!(regs["variables"][6]["name"], "DMC", "{}", fx.name);
    let dmc_ref = regs["variables"][6]["variablesReference"].clone();
    assert_ne!(dmc_ref, json!(0), "{}: DMC is expandable", fx.name);
    let dmc = c.ok("variables", json!({"variablesReference": dmc_ref}));
    let names: Vec<&str> = dmc["variables"]
        .as_array()
        .expect("variables")
        .iter()
        .filter_map(|v| v["name"].as_str())
        .collect();
    assert_eq!(
        names,
        [
            "shift_register",
            "bits_remaining",
            "silence",
            "sample_buffer",
            "current_addr",
            "bytes_remaining",
            "dma_pending",
            "dac",
            "irq_enable",
            "loop",
        ],
        "{}",
        fx.name
    );
    assert_eq!(dmc["variables"][5]["value"], "0", "{}", fx.name);
    assert_eq!(dmc["variables"][6]["value"], "false", "{}", fx.name);
    assert!(
        dmc["variables"][4]["value"]
            .as_str()
            .is_some_and(|a| a.len() == 5 && a.starts_with('$')),
        "{}: current_addr {}",
        fx.name,
        dmc["variables"][4]["value"]
    );

    // Pause while running, and refuse a stopped-only request meanwhile.
    c.ok(
        "setBreakpoints",
        json!({"source": {"path": src}, "breakpoints": []}),
    );
    c.ok("continue", json!({"threadId": 1}));
    let refused = c.call("stackTrace", json!({"threadId": 1}));
    assert_eq!(
        refused["success"], false,
        "stackTrace is refused while running"
    );
    c.ok("pause", json!({"threadId": 1}));
    assert_eq!(c.stopped(), "pause", "{}", fx.name);
    assert_ne!(
        c.top().as_array().map(Vec::len),
        Some(0),
        "a stack after the pause"
    );

    c.ok("disconnect", json!({}));
    c.event("terminated");
    drop(c.stdin);
    let status = common::wait_for_exit(&mut c.child);
    assert!(status.success(), "{}: exit {status}", fx.name);
}

#[test]
fn cc65_editor_session() {
    session(CC65);
}

#[test]
fn llvm_mos_editor_session() {
    session(LLVM_MOS);
}

#[test]
fn launch_refuses_what_it_cannot_load() {
    let mut c = Client::start();
    c.ok("initialize", json!({"adapterID": "rustynes"}));
    let r = c.call(
        "launch",
        json!({"program": common::dir().join("no-such.nes")}),
    );
    assert_eq!(r["success"], false);
    let r = c.call("launch", json!({"program": common::source()}));
    assert_eq!(r["success"], false, "a C file is not an iNES image");
    let r = c.call(
        "launch",
        json!({"program": CC65.rom_path(), "debugInfo": common::source()}),
    );
    assert_eq!(r["success"], false, "a C file is not debug information");
    let r = c.call(
        "writeMemory",
        json!({"memoryReference": "0x0000", "data": "AA=="}),
    );
    assert_eq!(r["success"], false, "there is no write path");
    let r = c.call("stackTrace", json!({"threadId": 1}));
    assert_eq!(r["success"], false, "nothing launched");
    c.ok("disconnect", json!({}));
    c.stdin.flush().expect("flush");
    assert!(common::wait_for_exit(&mut c.child).success());
}

/// The reset vector, read from the fixture's last PRG bank.
fn reset_vector(fx: Fixture) -> u16 {
    let rom = std::fs::read(fx.rom_path()).expect("fixture ROM");
    let end = 16 + usize::from(rom[4]) * 0x4000;
    u16::from_le_bytes([rom[end - 4], rom[end - 3]])
}

/// A session started without `stopOnEntry` runs from the reset vector, and a
/// breakpoint there stops it before the first instruction executes. Until
/// v3.6.0's review the first run stepped one instruction before checking, so
/// this breakpoint was missed (Antigravity on #631).
#[test]
fn a_breakpoint_on_the_reset_vector_stops_the_first_run() {
    for fx in [CC65, LLVM_MOS] {
        let reset = reset_vector(fx);
        let mut c = Client::start();
        c.ok("initialize", json!({"adapterID": "rustynes"}));
        c.ok("launch", json!({"program": fx.rom_path()}));
        c.event("initialized");
        let bps = c.ok(
            "setInstructionBreakpoints",
            json!({"breakpoints": [{"instructionReference": format!("0x{reset:04X}")}]}),
        );
        assert_eq!(
            bps["breakpoints"][0]["verified"], true,
            "{}: {bps}",
            fx.name
        );
        c.ok("configurationDone", json!({}));
        assert_eq!(c.stopped(), "breakpoint", "{}", fx.name);
        let frames = c.top();
        assert_eq!(
            frames[0]["instructionPointerReference"],
            format!("0x{reset:04X}"),
            "{}: stopped on the reset vector, nothing executed",
            fx.name
        );
        c.ok("disconnect", json!({}));
        c.event("terminated");
        drop(c.stdin);
        assert!(common::wait_for_exit(&mut c.child).success(), "{}", fx.name);
    }
}

/// A named pipe as the program is refused at once instead of blocking the
/// adapter in `open` (Antigravity on #631; the hang, not a failure, is what
/// the missing check looked like, so the client's timeout is the guard).
#[cfg(unix)]
#[test]
fn launch_refuses_a_fifo_without_blocking() {
    let fifo = std::env::temp_dir().join(format!("rustynes-dap-fifo-{}.nes", std::process::id()));
    let _ = std::fs::remove_file(&fifo);
    let made = Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .expect("mkfifo runs");
    assert!(made.success());
    let mut c = Client::start();
    c.ok("initialize", json!({"adapterID": "rustynes"}));
    let r = c.call("launch", json!({"program": fifo}));
    assert_eq!(r["success"], false, "{r}");
    assert!(
        r["message"]
            .as_str()
            .is_some_and(|m| m.contains("not a regular file")),
        "{r}"
    );
    c.ok("disconnect", json!({}));
    c.stdin.flush().expect("flush");
    assert!(common::wait_for_exit(&mut c.child).success());
    let _ = std::fs::remove_file(&fifo);
}

/// v3.7.4 DB-3 (`guest-profiler`): the custom `profile` request over the
/// wire. Started at the first stop, it reports `add3` and exact totals at
/// the next one; `stop` drops it.
#[cfg(feature = "guest-profiler")]
#[test]
fn the_profile_request_reports_over_the_wire() {
    let fx = CC65;
    let mut c = Client::start();
    c.ok("initialize", json!({"adapterID": "rustynes"}));
    c.ok(
        "launch",
        json!({
            "program": fx.rom_path(),
            "debugInfo": fx.debug_path(),
            "sourceRoot": common::source().parent().expect("dir"),
        }),
    );
    c.event("initialized");
    let src = common::source().canonicalize().expect("source path");
    c.ok(
        "setBreakpoints",
        json!({"source": {"path": src}, "breakpoints": [{"line": common::line("add3-body")}]}),
    );
    c.ok("configurationDone", json!({}));
    assert_eq!(c.stopped(), "breakpoint");
    assert_eq!(c.ok("profile", json!({}))["running"], false);
    c.ok("profile", json!({"action": "start"}));
    c.ok("continue", json!({"threadId": 1}));
    assert_eq!(c.stopped(), "breakpoint");
    let r = c.ok("profile", json!({"action": "report", "top": 8}));
    assert_eq!(r["running"], true, "{r}");
    assert_eq!(r["totals"]["attributed"], r["totals"]["cycles"], "{r}");
    assert!(r["lastPeriod"]["cycles"].is_u64(), "{r}");
    assert!(
        r["entries"]
            .as_array()
            .is_some_and(|e| e.iter().any(|x| x["kind"] == "JSR" && x["calls"] == 1)),
        "add3 entered once since the start: {r}"
    );
    let bad = c.call("profile", json!({"action": "explode"}));
    assert_eq!(bad["success"], false);
    // A present argument of the wrong type is refused, not defaulted.
    for args in [
        json!({"action": 123}),
        json!({"top": -1}),
        json!({"top": "bad"}),
    ] {
        let bad = c.call("profile", args.clone());
        assert_eq!(bad["success"], false, "{args}");
    }
    assert_eq!(c.ok("profile", json!({"action": "stop"}))["running"], false);
    c.ok("disconnect", json!({}));
}
