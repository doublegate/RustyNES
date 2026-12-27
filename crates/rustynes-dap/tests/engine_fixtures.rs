// SPDX-License-Identifier: GPL-3.0-or-later
//! The engine against both fixtures, without a protocol in between: stop at
//! a source breakpoint, read a parameter and a local, step a line, step
//! into and out of a call, and read a global and a caller frame's local.
//!
//! The values are the C program's, so they are an oracle independent of the
//! debugger: `add3(5)` sees `v == 5`, stores `r == 8`, and the loop then
//! calls `add3(8)`.

mod common;

use std::sync::atomic::{AtomicU32, Ordering};

use common::{CC65, Fixture, LLVM_MOS};
use rustynes_core::Nes;
use rustynes_dap::debuginfo::DebugInfo;
use rustynes_dap::engine::{Engine, StepKind, Stop};

fn engine(fx: Fixture) -> Engine {
    let rom = std::fs::read(fx.rom_path()).expect("fixture ROM");
    let dbg = std::fs::read(fx.debug_path()).expect("fixture debug file");
    let info = DebugInfo::load(&dbg, &common::dir()).expect("debug info loads");
    Engine::new(Nes::from_rom(&rom).expect("ROM loads"), Some(info))
}

fn file(e: &Engine) -> usize {
    e.info()
        .and_then(|i| i.file_for_path(&common::source().to_string_lossy()))
        .expect("dapdemo.c is in the debug info")
}

/// The value text of `name` in the innermost frame (or a global).
fn var(e: &mut Engine, frame: usize, name: &str) -> String {
    let stack = e.stack();
    let f = &stack[frame];
    if let Some(v) = e.frame_vars(f).into_iter().find(|v| v.name == name) {
        return e.value(&v, f.base).text;
    }
    let g = e
        .info()
        .and_then(|i| i.global_named(name))
        .cloned()
        .unwrap_or_else(|| panic!("no variable {name}"));
    e.value(&g, None).text
}

fn first_number(text: &str) -> u64 {
    text.split_whitespace()
        .next()
        .and_then(|t| t.parse().ok())
        .unwrap_or_else(|| panic!("not a number: {text}"))
}

fn line_now(e: &mut Engine) -> u32 {
    e.stack()[0].loc.map_or(0, |l| l.line)
}

fn never() -> impl FnMut() -> bool {
    let mut frames = 0u32;
    move || {
        frames += 1;
        assert!(
            frames < 600,
            "ran ten seconds of emulated time without stopping"
        );
        false
    }
}

fn breakpoint_step_and_read(fx: Fixture) {
    let mut e = engine(fx);
    let f = file(&e);
    let body = common::line("add3-body");
    let ret = common::line("add3-return");
    let got = e.set_source_breakpoints(f, &[body]).expect("armed");
    assert_eq!(got, vec![Some(body)], "{}: the body line has code", fx.name);

    assert_eq!(e.resume(&mut never()), Stop::Breakpoint, "{}", fx.name);
    assert_eq!(
        line_now(&mut e),
        body,
        "{}: stopped on the body line",
        fx.name
    );
    let stack = e.stack();
    assert_eq!(stack[0].name, "add3", "{}", fx.name);
    assert_eq!(
        stack[1].name, "main",
        "{}: the caller frame is main",
        fx.name
    );
    assert_eq!(
        stack[1].loc.map(|l| l.line),
        Some(common::line("main-call")),
        "{}: the caller frame is on the call line",
        fx.name
    );
    assert_eq!(
        e.peek(stack[1].pc),
        0x20,
        "{}: the caller's pc is its JSR",
        fx.name
    );
    assert_eq!(first_number(&var(&mut e, 0, "v")), 5, "{}: v", fx.name);
    assert_eq!(
        first_number(&var(&mut e, 1, "local")),
        5,
        "{}: main's local",
        fx.name
    );

    assert_eq!(
        e.step_line(StepKind::Over, &mut never()),
        Stop::Step,
        "{}",
        fx.name
    );
    assert_eq!(
        line_now(&mut e),
        ret,
        "{}: next goes to the return line",
        fx.name
    );
    assert_eq!(
        first_number(&var(&mut e, 0, "r")),
        8,
        "{}: r = v + 3",
        fx.name
    );

    assert_eq!(e.resume(&mut never()), Stop::Breakpoint, "{}", fx.name);
    assert_eq!(
        first_number(&var(&mut e, 0, "v")),
        8,
        "{}: second call",
        fx.name
    );
    assert_eq!(
        first_number(&var(&mut e, 0, "counter")),
        8,
        "{}: the global",
        fx.name
    );
}

fn step_in_and_out(fx: Fixture) {
    let mut e = engine(fx);
    let f = file(&e);
    let call = common::line("main-call");
    let store = common::line("main-store");
    let body = common::line("add3-body");
    e.set_source_breakpoints(f, &[call]).expect("armed");
    assert_eq!(e.resume(&mut never()), Stop::Breakpoint, "{}", fx.name);
    assert_eq!(line_now(&mut e), call, "{}", fx.name);
    e.set_source_breakpoints(f, &[]).expect("cleared");

    assert_eq!(
        e.step_line(StepKind::In, &mut never()),
        Stop::Step,
        "{}",
        fx.name
    );
    assert_eq!(
        line_now(&mut e),
        body,
        "{}: stepIn lands on add3's first body line",
        fx.name
    );
    assert_eq!(
        first_number(&var(&mut e, 0, "v")),
        5,
        "{}: v after stepIn",
        fx.name
    );

    assert_eq!(
        e.step_line(StepKind::Out, &mut never()),
        Stop::Step,
        "{}",
        fx.name
    );
    assert_eq!(
        e.stack()[0].name,
        "main",
        "{}: stepOut returns to main",
        fx.name
    );
    let l = line_now(&mut e);
    assert!(
        l == call || l == store,
        "{}: back in main on line {l}",
        fx.name
    );

    // From the call line, `next` steps over add3 to the store.
    let mut e = engine(fx);
    e.set_source_breakpoints(f, &[call]).expect("armed");
    assert_eq!(e.resume(&mut never()), Stop::Breakpoint, "{}", fx.name);
    e.set_source_breakpoints(f, &[]).expect("cleared");
    assert_eq!(
        e.step_line(StepKind::Over, &mut never()),
        Stop::Step,
        "{}",
        fx.name
    );
    assert_eq!(
        line_now(&mut e),
        store,
        "{}: next steps over the call",
        fx.name
    );
    assert_eq!(
        first_number(&var(&mut e, 0, "local")),
        8,
        "{}: local = add3(5)",
        fx.name
    );
}

#[test]
fn cc65_breakpoint_step_and_read() {
    breakpoint_step_and_read(CC65);
}

#[test]
fn llvm_mos_breakpoint_step_and_read() {
    breakpoint_step_and_read(LLVM_MOS);
}

#[test]
fn cc65_step_in_and_out() {
    step_in_and_out(CC65);
}

#[test]
fn llvm_mos_step_in_and_out() {
    step_in_and_out(LLVM_MOS);
}

/// A frame hook that served a stop of its own raises the supersede flag: the
/// step in progress returns at once. Stepping out of `main`, which never
/// returns, would otherwise run until the poll gives up.
#[test]
fn a_superseded_step_returns_to_the_caller() {
    for fx in [CC65, LLVM_MOS] {
        let mut e = engine(fx);
        let f = file(&e);
        e.set_source_breakpoints(f, &[common::line("main-call")])
            .expect("armed");
        assert_eq!(e.resume(&mut never()), Stop::Breakpoint, "{}", fx.name);
        e.set_source_breakpoints(f, &[]).expect("cleared");
        let flag = e.supersede_flag();
        let raise = flag.clone();
        let frames = std::sync::Arc::new(AtomicU32::new(0));
        let counted = frames.clone();
        e.set_frame_hook(Some(Box::new(move |_| {
            let n = counted.fetch_add(1, Ordering::Relaxed) + 1;
            raise.store(n >= 3, Ordering::Relaxed);
        })));
        // Gives up after 20 frames, for a step that ignores the flag.
        let stop = e.step_line(StepKind::Out, &mut || frames.load(Ordering::Relaxed) > 20);
        assert_eq!(stop, Stop::Pause, "{}", fx.name);
        assert_eq!(frames.load(Ordering::Relaxed), 3, "{}", fx.name);
        assert!(flag.load(Ordering::Relaxed));
    }
}

/// A rebuilt `.dbg` differs from the committed one only where the program or
/// the toolchain did: `build.py` removes cl65's process id and the modification
/// times, which changed the file on every build.
#[test]
fn the_cc65_debug_file_records_no_build_residue() {
    let text = std::fs::read_to_string(CC65.debug_path()).expect("the debug file");
    let files: Vec<&str> = text.lines().filter(|l| l.starts_with("file\t")).collect();
    assert!(files.len() > 10, "{} file records", files.len());
    assert!(files.iter().any(|l| l.contains("name=\"dapdemo.c.s\"")));
    for l in files {
        assert!(l.contains("mtime=0x00000000"), "{l}");
    }
    for l in text.lines() {
        if let Some((_, rest)) = l.split_once("name=\"dapdemo.c.") {
            assert!(rest.starts_with("s\"") || rest.starts_with("o\""), "{l}");
        }
    }
}

#[test]
fn a_breakpoint_on_a_line_without_code_moves_forward() {
    for fx in [CC65, LLVM_MOS] {
        let mut e = engine(fx);
        let f = file(&e);
        // The line before the body is the declaration `unsigned char r;`.
        let decl = common::line("add3-body") - 1;
        let got = e.set_source_breakpoints(f, &[decl]).expect("armed");
        assert_eq!(got, vec![Some(common::line("add3-body"))], "{}", fx.name);
    }
}

#[test]
fn the_stop_does_not_perturb_the_machine() {
    // Run to the second hit of the body line through the engine (source
    // breakpoints, every frame hook, the step off the first stop) and through
    // the bare core with one exec breakpoint and nothing else: the two
    // machines must agree byte for byte. The hooks and the bookkeeping add no
    // cycle and change no state.
    for fx in [CC65, LLVM_MOS] {
        let mut e = engine(fx);
        let f = file(&e);
        e.set_source_breakpoints(f, &[common::line("add3-body")])
            .expect("armed");
        let addr = *e.user_breakpoints().iter().next().expect("one address");
        assert_eq!(e.resume(&mut never()), Stop::Breakpoint);
        assert_eq!(e.resume(&mut never()), Stop::Breakpoint);
        // Everything a client can look at, including the PPU and APU
        // registers (a real `$2002` read would clear VBlank): reads are
        // side-effect free.
        let _ = e.read(0x0000, 0x1_0000);
        let stack = e.stack();
        for f in &stack {
            for v in e.frame_vars(f) {
                let _ = e.value(&v, f.base);
            }
        }

        let rom = std::fs::read(fx.rom_path()).expect("ROM");
        let mut plain = Nes::from_rom(&rom).expect("ROM loads");
        plain.add_breakpoint(addr);
        let mut hits = 0;
        for _ in 0..600 {
            plain.run_frame();
            if plain.take_break_hit().is_some() {
                hits += 1;
                if hits == 2 {
                    break;
                }
            }
        }
        assert_eq!(hits, 2, "{}: the bare core hits twice", fx.name);
        assert_eq!(
            plain.cpu().cycles,
            e.nes().cpu().cycles,
            "{}: same cycle",
            fx.name
        );
        assert!(
            plain.snapshot() == e.nes().snapshot(),
            "{}: identical state",
            fx.name
        );
    }
}

/// `proceed` checks the current PC before executing anything, where `resume`
/// steps off it first: the difference between continuing from a stop and
/// continuing from a point that was not one (Antigravity on #631).
#[test]
fn proceed_stops_on_a_breakpoint_at_the_current_pc() {
    for fx in [CC65, LLVM_MOS] {
        let mut e = engine(fx);
        let pc = e.nes().cpu().pc;
        let cycles = e.nes().cpu().cycles;
        e.set_address_breakpoints(&[pc]).expect("armed");
        assert_eq!(e.proceed(&mut never()), Stop::Breakpoint, "{}", fx.name);
        assert_eq!(e.nes().cpu().pc, pc, "{}: still on it", fx.name);
        assert_eq!(
            e.nes().cpu().cycles,
            cycles,
            "{}: nothing executed",
            fx.name
        );
    }
}

/// Continuing between successive calls at the same depth keeps the stack to
/// the frames that are live: each `add3` call replaces the last one rather
/// than stacking up beneath it (Codex on #631: the returned frames were
/// shown as callers, with stale locals).
#[test]
fn repeated_calls_at_one_depth_do_not_accumulate_frames() {
    for fx in [CC65, LLVM_MOS] {
        let mut e = engine(fx);
        let f = file(&e);
        e.set_source_breakpoints(f, &[common::line("add3-body")])
            .expect("armed");
        for hit in 1..=4 {
            assert_eq!(e.resume(&mut never()), Stop::Breakpoint, "{}", fx.name);
            let names: Vec<_> = e.stack().into_iter().map(|f| f.name).collect();
            assert_eq!(
                names,
                vec!["add3".to_string(), "main".to_string()],
                "{}: stack at hit {hit}",
                fx.name
            );
        }
    }
}

/// v3.7.4 DB-3 (`guest-profiler`): the profiler runs under the engine's
/// hooks and breakpoints. The engine stops `run_frame` at every function
/// entry hook, so a frame arrives in many partial periods, and their totals
/// must still be exact; `add3`'s entry is a `JSR` target the profiler counts
/// once per call.
#[cfg(feature = "guest-profiler")]
#[test]
fn the_profiler_counts_add3_and_attributes_every_cycle() {
    use rustynes_core::profiler::EntryKind;
    for fx in [CC65, LLVM_MOS] {
        let mut e = engine(fx);
        let add3 = e
            .info()
            .and_then(|i| i.function_named("add3"))
            .map(|f| f.low)
            .expect("add3");
        e.profiler_start();
        let f = file(&e);
        e.set_source_breakpoints(f, &[common::line("add3-body")])
            .expect("armed");
        for _ in 0..3 {
            assert_eq!(e.resume(&mut never()), Stop::Breakpoint, "{}", fx.name);
        }
        let p = e.profiler_report().expect("running");
        let t = p.totals();
        assert!(t.cycles > 0, "{}: {t:?}", fx.name);
        assert_eq!(t.attributed, t.cycles, "{}: {t:?}", fx.name);
        let entry = p
            .entry_for(EntryKind::Subroutine, add3)
            .unwrap_or_else(|| panic!("{}: add3 ${add3:04X} not profiled", fx.name));
        assert_eq!(entry.calls, 3, "{}: {entry:?}", fx.name);
        assert!(entry.inclusive >= entry.exclusive, "{}", fx.name);
        e.profiler_stop();
        assert!(e.profiler_report().is_none());
    }
}

/// The same for stepping into a function, whose target is its first body line.
/// A frame has to end inside the prologue, so this steps in again and again
/// until one does, and then puts the machine on the target as a hook may.
#[test]
fn a_superseded_step_in_stops_on_a_breakpoint_at_its_target() {
    for fx in [CC65, LLVM_MOS] {
        let mut e = engine(fx);
        let f = file(&e);
        let call = common::line("main-call");
        let body = common::line("add3-body");
        e.set_source_breakpoints(f, &[call, body]).expect("armed");
        let target = {
            let info = e.info().expect("debug info");
            info.function_named("add3").expect("add3").frame_hook
        };
        e.set_address_breakpoints(&[target]).expect("armed");
        let flag = e.supersede_flag();
        let raise = flag.clone();
        let stepping = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let armed = stepping.clone();
        e.set_frame_hook(Some(Box::new(move |nes: &mut Nes| {
            if armed.load(Ordering::Relaxed) {
                let cpu = nes.cpu();
                let (sp, flags) = (cpu.s, cpu.p.bits());
                nes.debug_set_cpu_state(0, 0, 0, sp, flags, target);
                raise.store(true, Ordering::Relaxed);
            }
        })));
        let mut met = false;
        for _ in 0..200_000 {
            assert_eq!(e.resume(&mut never()), Stop::Breakpoint, "{}", fx.name);
            if line_now(&mut e) != call {
                continue;
            }
            stepping.store(true, Ordering::Relaxed);
            let stop = e.step_line(StepKind::In, &mut never());
            stepping.store(false, Ordering::Relaxed);
            if flag.load(Ordering::Relaxed) {
                assert_eq!(e.nes().cpu().pc, target, "{}", fx.name);
                assert_eq!(stop, Stop::Breakpoint, "{}", fx.name);
                met = true;
                break;
            }
        }
        assert!(met, "{}: no frame ended inside a step", fx.name);
    }
}

/// A frame hook that loads a state ends a line step: the line and the depth it
/// started from are of the timeline that was left. The supersede flag stays down,
/// since no stop of the hook's own was resumed from. The step after it is a step
/// like any other. A frame has to end inside the step, so this steps until one does.
#[test]
fn a_line_step_ends_where_the_frame_hook_loads_a_state() {
    for fx in [CC65, LLVM_MOS] {
        let mut e = engine(fx);
        let f = file(&e);
        let body = common::line("add3-body");
        e.set_source_breakpoints(f, &[body]).expect("armed");
        assert_eq!(e.resume(&mut never()), Stop::Breakpoint, "{}", fx.name);
        // One instruction into the line, where no line and no breakpoint is.
        e.step_instruction();
        let at = e.nes().cpu().pc;
        let state = e.nes().snapshot();
        let stepping = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let loaded = stepping.clone();
        let armed = stepping.clone();
        e.set_frame_hook(Some(Box::new(move |nes: &mut Nes| {
            if armed.swap(false, Ordering::Relaxed) {
                nes.restore(&state).expect("restore");
            }
        })));
        let mut met = false;
        for _ in 0..200_000 {
            assert_eq!(e.resume(&mut never()), Stop::Breakpoint, "{}", fx.name);
            stepping.store(true, Ordering::Relaxed);
            let stop = e.step_line(StepKind::In, &mut never());
            if !loaded.swap(false, Ordering::Relaxed) {
                assert_eq!((stop, e.nes().cpu().pc), (Stop::Pause, at), "{}", fx.name);
                met = true;
                break;
            }
        }
        assert!(met, "{}: no frame ended inside a step", fx.name);
        assert!(!e.supersede_flag().load(Ordering::Relaxed));
        assert_eq!(
            e.step_line(StepKind::Over, &mut never()),
            Stop::Step,
            "{}: the next step",
            fx.name
        );
    }
}

/// A step into a function that is superseded by the `JSR` itself runs nothing of
/// the callee. A frame has to end on that instruction, so this steps in until
/// one does.
#[test]
fn a_step_in_superseded_on_the_call_runs_nothing_more() {
    let mut e = engine(CC65);
    let f = file(&e);
    e.set_source_breakpoints(f, &[common::line("main-call")])
        .expect("armed");
    let entry = {
        let info = e.info().expect("debug info");
        info.function_named("add3").expect("add3").low
    };
    let flag = e.supersede_flag();
    let raise = flag.clone();
    e.set_frame_hook(Some(Box::new(move |nes: &mut Nes| {
        raise.store(nes.cpu().pc == entry, Ordering::Relaxed);
    })));
    for _ in 0..200_000 {
        assert_eq!(e.resume(&mut never()), Stop::Breakpoint);
        flag.store(false, Ordering::Relaxed);
        let stop = e.step_line(StepKind::In, &mut never());
        if flag.load(Ordering::Relaxed) {
            assert_eq!((stop, e.nes().cpu().pc), (Stop::Pause, entry));
            return;
        }
    }
    panic!("no frame ended on the call");
}
