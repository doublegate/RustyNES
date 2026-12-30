// SPDX-License-Identifier: GPL-3.0-or-later
//! v3.7.4 `DB-4`: the per-frame exec and access logs (what the Lua
//! `onExec` / `onRead` / `onWrite` callbacks replay) cover the whole frame
//! however a debugger splits it. A `run_frame` stopped at a breakpoint and
//! resumed, or a frame run instruction by instruction, logs exactly what one
//! uninterrupted `run_frame` logs.
#![cfg(feature = "debug-hooks")]

use rustynes_core::Nes;

/// An NROM image whose program is `LDA $0010; STA $0011; NOP; JMP $C000`.
fn rom() -> Vec<u8> {
    let mut bytes = vec![b'N', b'E', b'S', 0x1A, 1, 1, 0, 0];
    bytes.resize(16, 0);
    let mut prg = vec![0xEAu8; 16 * 1024];
    let code = [0xAD, 0x10, 0x00, 0x8D, 0x11, 0x00, 0xEA, 0x4C, 0x00, 0xC0];
    prg[..code.len()].copy_from_slice(&code);
    let len = prg.len();
    prg[len - 4] = 0x00; // reset vector $C000
    prg[len - 3] = 0xC0;
    bytes.extend_from_slice(&prg);
    bytes.resize(16 + 16 * 1024 + 8 * 1024, 0);
    bytes
}

/// A machine one frame in (the power-on frame ends at once), with the
/// logs on.
fn machine() -> Nes {
    let mut nes = Nes::from_rom(&rom()).expect("rom");
    nes.run_frame();
    nes.run_frame();
    nes.set_exec_logging(true);
    nes.set_access_logging(true);
    nes
}

/// The access log as ordered `(write, addr, value)` records, so a
/// comparison catches a reordered, duplicated or substituted access and not
/// only a different count.
fn accesses(nes: &Nes) -> Vec<(bool, u16, u8)> {
    nes.accesses()
        .iter()
        .map(|a| (a.write, a.addr, a.value))
        .collect()
}

/// One uninterrupted frame's logs (the reference).
fn reference() -> (Vec<u16>, Vec<(bool, u16, u8)>) {
    let mut nes = machine();
    nes.run_frame();
    (nes.exec_log().to_vec(), accesses(&nes))
}

#[test]
fn a_frame_split_by_a_breakpoint_logs_the_whole_frame() {
    let (exec, expected) = reference();
    assert!(exec.len() > 100, "a real frame: {}", exec.len());
    let mut nes = machine();
    nes.add_breakpoint(0xC003);
    nes.run_frame();
    assert_eq!(nes.take_break_hit(), Some(0xC003), "stopped mid-frame");
    nes.clear_breakpoints();
    nes.run_frame();
    assert_eq!(nes.exec_log(), exec.as_slice());
    assert_eq!(accesses(&nes), expected);
    // The next frame starts a fresh log.
    nes.run_frame();
    assert!(
        nes.exec_log().len() <= exec.len() + 8,
        "{}",
        nes.exec_log().len()
    );
}

#[test]
fn a_frame_run_by_single_steps_logs_every_instruction() {
    let (exec, expected) = reference();
    let mut nes = machine();
    let start = nes.frame();
    let mut steps = 0;
    while nes.frame() == start {
        nes.step_instruction();
        steps += 1;
        assert!(steps < 100_000, "the frame never completed");
    }
    assert_eq!(nes.exec_log(), exec.as_slice());
    assert_eq!(accesses(&nes), expected);
    // A step into the next frame starts that frame's log.
    nes.step_instruction();
    assert_eq!(nes.exec_log().len(), 1);
}

#[test]
fn a_run_after_a_step_completed_the_frame_keeps_the_next_frames_steps() {
    // Step to the frame boundary, step once into the next frame, then let
    // `run_frame` finish that frame. The first call after the boundary runs
    // nothing (the step left the frame-complete latch set); it must not
    // close the open frame, so the stepped PC stays in the frame's log.
    // `a` runs frames X, X + 1 and X + 2 whole; `b` runs X, steps through
    // X + 1, and steps into X + 2 before `run_frame` finishes it.
    let mut a = machine();
    a.run_frame();
    a.run_frame();
    a.run_frame();
    let next = a.exec_log().to_vec();
    let next_accesses = accesses(&a);
    let mut b = machine();
    b.run_frame();
    let start = b.frame();
    while b.frame() == start {
        b.step_instruction();
    }
    b.step_instruction();
    let open = b.frame();
    let mut calls = 0;
    while b.frame() == open {
        b.run_frame();
        calls += 1;
        assert!(calls < 5, "the frame never completed");
    }
    assert_eq!(b.exec_log(), next.as_slice());
    assert_eq!(accesses(&b), next_accesses);
}

#[test]
fn a_reset_abandons_a_split_frame() {
    let mut nes = machine();
    // `$C006`: at least one instruction is logged before the stop, wherever
    // in the loop the frame began.
    nes.add_breakpoint(0xC006);
    nes.run_frame();
    assert_eq!(nes.take_break_hit(), Some(0xC006));
    assert_ne!(nes.exec_log(), &[] as &[u16]);
    nes.clear_breakpoints();
    nes.reset();
    nes.run_frame();
    // The log starts at the program's start again, not with the PCs the
    // abandoned frame logged before the breakpoint.
    assert_eq!(&nes.exec_log()[..2], &[0xC000, 0xC003]);
}

#[test]
fn a_restore_abandons_a_split_frame_and_a_refused_one_does_not() {
    // A snapshot taken at a frame boundary, then a frame split at `$C006`.
    let mut nes = machine();
    let snap = nes.snapshot();
    nes.add_breakpoint(0xC006);
    nes.run_frame();
    assert_eq!(nes.take_break_hit(), Some(0xC006));
    let before_break = nes.exec_log().to_vec();
    assert_ne!(before_break, Vec::<u16>::new());

    // A refused restore (garbage) changes nothing: the frame stays open and
    // finishing it keeps the PCs logged before the breakpoint.
    assert!(nes.restore(&[0u8; 16]).is_err());
    nes.clear_breakpoints();
    let mut whole = machine();
    whole.run_frame();
    nes.run_frame();
    assert_eq!(nes.exec_log(), whole.exec_log(), "the split frame, whole");
    assert_eq!(
        accesses(&nes),
        accesses(&whole),
        "the split frame's accesses"
    );

    // A quiet restore (the rewind / run-ahead path) mid-frame starts the
    // next frame's log fresh.
    let mut nes = machine();
    nes.add_breakpoint(0xC006);
    nes.run_frame();
    assert_eq!(nes.take_break_hit(), Some(0xC006));
    nes.clear_breakpoints();
    nes.restore_quiet(&snap).expect("restore");
    nes.run_frame();
    assert_eq!(
        nes.exec_log(),
        whole.exec_log(),
        "no PCs from the abandoned frame"
    );
    assert_eq!(
        accesses(&nes),
        accesses(&whole),
        "no accesses from the abandoned frame"
    );
}

#[test]
fn a_log_switched_on_at_a_breakpoint_holds_no_earlier_frame() {
    let mut nes = machine();
    nes.run_frame(); // logged
    let full = nes.exec_log().len();
    nes.set_exec_logging(false);
    nes.run_frame(); // not logged, and (before the fix) not cleared
    nes.add_breakpoint(0xC006);
    nes.run_frame(); // stops mid-frame with logging off
    assert_eq!(nes.take_break_hit(), Some(0xC006));
    nes.set_exec_logging(true);
    nes.clear_breakpoints();
    nes.run_frame();
    // Only the rest of this frame: never the first frame's records too.
    assert!(
        nes.exec_log().len() < full,
        "{} vs {full}",
        nes.exec_log().len()
    );
}

#[test]
fn steps_on_a_jammed_cpu_log_nothing() {
    // `NOP; KIL`: the KIL jams the CPU.
    let mut bytes = vec![b'N', b'E', b'S', 0x1A, 1, 1, 0, 0];
    bytes.resize(16, 0);
    let mut prg = vec![0xEAu8; 16 * 1024];
    prg[0] = 0xEA;
    prg[1] = 0x02;
    let len = prg.len();
    prg[len - 4] = 0x00;
    prg[len - 3] = 0xC0;
    bytes.extend_from_slice(&prg);
    bytes.resize(16 + 16 * 1024 + 8 * 1024, 0);
    let mut nes = Nes::from_rom(&bytes).expect("rom");
    nes.set_exec_logging(true);
    let mut steps = 0;
    while !nes.cpu().is_jammed() {
        nes.step_instruction();
        steps += 1;
        assert!(steps < 100, "never jammed");
    }
    let logged = nes.exec_log().len();
    for _ in 0..5 {
        nes.step_instruction();
    }
    assert_eq!(nes.exec_log().len(), logged, "no fictitious instructions");
}

/// `LDA $4016` once at reset, then `JMP $C003` for ever: the program polls
/// the controller in its first frame only.
fn poll_once_rom() -> Vec<u8> {
    let mut bytes = vec![b'N', b'E', b'S', 0x1A, 1, 1, 0, 0];
    bytes.resize(16, 0);
    let mut prg = vec![0xEAu8; 16 * 1024];
    let code = [0xAD, 0x16, 0x40, 0x4C, 0x03, 0xC0];
    prg[..code.len()].copy_from_slice(&code);
    let len = prg.len();
    prg[len - 4] = 0x00;
    prg[len - 3] = 0xC0;
    bytes.extend_from_slice(&prg);
    bytes.resize(16 + 16 * 1024 + 8 * 1024, 0);
    bytes
}

#[test]
fn input_polled_before_a_breakpoint_counts_for_the_whole_frame() {
    // The frame that polls is split at `$C003`, just after the `$4016`
    // read: resuming it must not forget the poll (the lag log, and DAP's
    // `inputPolled`, would call the frame a lag frame).
    let mut nes = Nes::from_rom(&poll_once_rom()).expect("rom");
    nes.add_breakpoint(0xC003);
    let mut calls = 0;
    while nes.take_break_hit().is_none() {
        nes.run_frame();
        calls += 1;
        assert!(calls < 4, "never reached $C003");
    }
    assert!(nes.was_input_polled_this_frame(), "polled before the stop");
    nes.clear_breakpoints();
    let open = nes.frame();
    nes.run_frame();
    assert_ne!(nes.frame(), open, "the split frame completed");
    assert!(
        nes.was_input_polled_this_frame(),
        "the resumed frame still counts its poll"
    );
    // The next frame polls nothing: a lag frame.
    nes.run_frame();
    assert!(
        !nes.was_input_polled_this_frame(),
        "a new frame starts unpolled"
    );
}

#[test]
fn a_stepped_frame_starts_unpolled() {
    // A frame run by single steps clears the flag when it begins, as a
    // `run_frame` does: the poll in the first frame is not reported for the
    // next, stepped one.
    let mut nes = Nes::from_rom(&poll_once_rom()).expect("rom");
    let mut calls = 0;
    while !nes.was_input_polled_this_frame() {
        nes.run_frame();
        calls += 1;
        assert!(calls < 4, "never polled");
    }
    let start = nes.frame();
    let mut steps = 0;
    while nes.frame() == start {
        nes.step_instruction();
        steps += 1;
        assert!(steps < 100_000, "the frame never completed");
    }
    nes.step_instruction();
    assert!(
        !nes.was_input_polled_this_frame(),
        "the stepped frame polled nothing"
    );
}

type Jump<'a> = (&'a str, &'a dyn Fn(&mut Nes));

/// v3.8.3: "continue" steps past the instruction it stopped on, once. A reset or a
/// loaded state that lands on that very instruction is not a continue.
#[test]
fn a_breakpoint_reached_by_a_reset_or_a_load_stops() {
    let mut nes = machine();
    nes.add_breakpoint(0xC000);
    nes.run_frame();
    assert_eq!(nes.take_break_hit(), Some(0xC000));
    let state = nes.snapshot();
    let jumps: [Jump; 3] = [
        ("a reset", &Nes::reset),
        ("a power cycle", &Nes::power_cycle),
        ("a load", &|nes| nes.restore(&state).unwrap()),
    ];
    for (what, jump) in jumps {
        jump(&mut nes);
        nes.bus_mut().take_frame_complete();
        let cycle = nes.cycle();
        nes.run_frame();
        assert_eq!(nes.take_break_hit(), Some(0xC000), "{what}");
        assert_eq!(nes.cycle(), cycle, "{what}: before anything ran");
    }
    // And a continue still continues.
    nes.run_frame();
    assert!(nes.cycle() > 7);
}
