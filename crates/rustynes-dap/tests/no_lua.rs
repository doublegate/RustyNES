// SPDX-License-Identifier: GPL-3.0-or-later
//! v3.7.4 `DB-4`: an adapter built without the `lua` feature refuses a
//! `launch` that names a script, rather than ignoring it. Run by CI with
//! `cargo test -p rustynes-dap --no-default-features --test no_lua`.
#![cfg(not(feature = "lua"))]

mod common;

use std::io::BufReader;
use std::process::{Command, Stdio};

use common::CC65;
use rustynes_dap::dap::{read_message, write_message};
use serde_json::{Value, json};

#[test]
fn a_launch_naming_a_script_is_refused_without_lua() {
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
    let r = call(
        2,
        "launch",
        json!({"program": CC65.rom_path(), "script": "x.lua"}),
    );
    assert_eq!(r["success"], false, "{r}");
    assert!(
        r["message"]
            .as_str()
            .is_some_and(|m| m.contains("without Lua support")),
        "{r}"
    );
    // Without a script the same build launches.
    let r = call(3, "launch", json!({"program": CC65.rom_path()}));
    assert_eq!(r["success"], true, "{r}");
    call(4, "disconnect", json!({}));
    assert!(child.wait().expect("exit").success());
}
