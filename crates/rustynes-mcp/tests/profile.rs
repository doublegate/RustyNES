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
