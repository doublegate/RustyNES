//! v3.7.4 DB-3 and DB-1 over MCP.
//!
//! - `cpu_state` carries the DMC's internals (DB-1), always.
//! - `profile` exists only with the `guest-profiler` feature (DB-3): its
//!   per-frame totals equal the frame's CPU cycles, it is observation only,
//!   and a reset restarts it.

mod common;

use common::{call, host, ok};
use serde_json::{Value, json};

#[test]
fn cpu_state_carries_the_dmc_internals() {
    let h = host();
    ok(&h, "step_frames", json!({ "frames": 3 }));
    let s = ok(&h, "cpu_state", Value::Null);
    let d = &s["dmc"];
    // The fixture plays no sample, so the reader is idle at power-on's
    // address and the output unit is silent.
    assert_eq!(d["bytes_remaining"], 0, "{s}");
    assert_eq!(d["dma_pending"], false, "{s}");
    assert_eq!(d["sample_buffer"], Value::Null, "{s}");
    assert_eq!(d["current_addr"], 0xC000, "{s}");
    assert_eq!(d["silence"], true, "{s}");
    for key in [
        "shift_register",
        "bits_remaining",
        "dac",
        "irq_enable",
        "loop",
    ] {
        assert!(d.get(key).is_some(), "dmc.{key} missing: {s}");
    }
}

#[cfg(not(feature = "guest-profiler"))]
#[test]
fn profile_is_not_declared_without_the_feature() {
    let h = host();
    assert!(matches!(
        call(&h, "profile", Value::Null),
        Err(rustynes_mcp::ToolError::UnknownTool(_))
    ));
}

#[cfg(feature = "guest-profiler")]
#[test]
fn profile_totals_equal_each_frames_cpu_cycles() {
    let h = host();
    ok(&h, "step_frames", json!({ "frames": 2 }));
    assert_eq!(ok(&h, "profile", Value::Null)["running"], false);
    ok(&h, "profile", json!({ "action": "start" }));
    let before = common::main_snapshot(&h);
    let mut last_cycles = ok(&h, "cpu_state", Value::Null)["cycles"]
        .as_u64()
        .expect("cycles");
    for _ in 0..10 {
        ok(&h, "step_frames", json!({ "frames": 1 }));
        let now = ok(&h, "cpu_state", Value::Null)["cycles"]
            .as_u64()
            .expect("cycles");
        let r = ok(&h, "profile", json!({ "action": "report" }));
        let f = &r["last_frame"];
        assert_eq!(f["cycles"], now - last_cycles, "{r}");
        assert_eq!(f["attributed"], f["cycles"], "{r}");
        assert_eq!(f["untraced"], 0, "{r}");
        last_cycles = now;
    }
    let r = ok(&h, "profile", json!({ "action": "report", "top": 4 }));
    // The fixture has no JSR and no interrupts: the root owns everything.
    let entries = r["entries"].as_array().expect("entries");
    assert_eq!(entries[0]["kind"], "main", "{r}");
    assert_eq!(entries[0]["inclusive"], r["totals"]["cycles"], "{r}");
    assert_eq!(entries[0]["exclusive"], r["totals"]["cycles"], "{r}");
    // Profiling observed and did not steer: the machine's state after the
    // profiled frames matches an unprofiled run of the same frames.
    let h2 = host();
    ok(&h2, "step_frames", json!({ "frames": 12 }));
    assert_ne!(before, common::main_snapshot(&h), "frames ran");
    assert_eq!(common::main_snapshot(&h2), common::main_snapshot(&h));

    // Instruction steps run untraced; a report brings the profile up to the
    // current cycle, so their cycles are attributed (and counted untraced)
    // without waiting for another frame.
    let before = ok(&h, "profile", Value::Null)["totals"].clone();
    ok(&h, "step_instructions", json!({ "count": 50 }));
    let after = ok(&h, "profile", Value::Null)["totals"].clone();
    let grew =
        after["cycles"].as_u64().expect("cycles") - before["cycles"].as_u64().expect("cycles");
    assert!(
        grew >= 100,
        "50 instructions are at least 100 cycles: {grew}"
    );
    assert_eq!(
        after["untraced"].as_u64().expect("untraced")
            - before["untraced"].as_u64().expect("untraced"),
        grew
    );
    assert_eq!(after["attributed"], after["cycles"]);

    // A breakpoint splits a frame across two calls; `last_frame` is the whole
    // frame (both pieces), `last_period` only the second.
    ok(&h, "step_frames", json!({ "frames": 1 }));
    let cycles = |h: &rustynes_mcp::Host| {
        ok(h, "cpu_state", Value::Null)["cycles"]
            .as_u64()
            .expect("cycles")
    };
    let frame_start = cycles(&h);
    ok(&h, "breakpoint_add", json!({ "pc": common::AFTER_READ_PC }));
    ok(&h, "step_frames", json!({ "frames": 1 }));
    assert_eq!(
        ok(&h, "cpu_state", Value::Null)["pc"],
        common::AFTER_READ_PC,
        "stopped at the breakpoint"
    );
    let stop = cycles(&h);
    ok(
        &h,
        "breakpoint_remove",
        json!({ "pc": common::AFTER_READ_PC }),
    );
    ok(&h, "step_frames", json!({ "frames": 1 }));
    let r = ok(&h, "profile", Value::Null);
    let frame = r["last_frame"]["cycles"].as_u64().expect("cycles");
    let end = cycles(&h);
    assert_eq!(frame, end - frame_start, "{r}");
    // The report's own catch-up absorbs nothing (no cycle ran since the
    // frame), so it must leave the last period alone: the second piece.
    assert_eq!(r["last_period"]["cycles"], end - stop, "{r}");
    assert!(end - stop > 0 && end - stop < frame, "{r}");
    assert_eq!(r["last_frame"]["attributed"], r["last_frame"]["cycles"]);

    // Instruction steps that cross a frame boundary: the completed frame is
    // closed at the instruction that ends it, so `last_frame` is one whole
    // frame (29,780 or 29,781 CPU cycles, give or take the instruction it
    // ends on), never a frame plus part of the next.
    ok(&h, "step_frames", json!({ "frames": 1 }));
    ok(&h, "step_instructions", json!({ "count": 25_000 }));
    let r = ok(&h, "profile", Value::Null);
    let f = r["last_frame"]["cycles"].as_u64().expect("cycles");
    assert!((29_770..=29_790).contains(&f), "last_frame {f} cycles: {r}");
    assert_eq!(r["last_frame"]["attributed"], r["last_frame"]["cycles"]);

    // A reset jumps the timeline; the profile restarts with it.
    ok(&h, "reset", json!({ "kind": "power" }));
    let r = ok(&h, "profile", Value::Null);
    assert_eq!(r["totals"]["cycles"], 0, "{r}");
    assert_eq!(
        ok(&h, "profile", json!({ "action": "stop" }))["running"],
        false
    );
    assert!(matches!(
        call(&h, "profile", json!({ "top": 0 })),
        Err(rustynes_mcp::ToolError::InvalidArgs(_))
    ));
}
