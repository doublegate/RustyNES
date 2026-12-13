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

/// One uninterrupted frame's logs (the reference).
fn reference() -> (Vec<u16>, usize) {
    let mut nes = machine();
    nes.run_frame();
    (nes.exec_log().to_vec(), nes.accesses().len())
}

#[test]
fn a_frame_split_by_a_breakpoint_logs_the_whole_frame() {
    let (exec, accesses) = reference();
    assert!(exec.len() > 100, "a real frame: {}", exec.len());
    let mut nes = machine();
    nes.add_breakpoint(0xC003);
    nes.run_frame();
    assert_eq!(nes.take_break_hit(), Some(0xC003), "stopped mid-frame");
    nes.clear_breakpoints();
    nes.run_frame();
    assert_eq!(nes.exec_log(), exec.as_slice());
    assert_eq!(nes.accesses().len(), accesses);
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
    let (exec, accesses) = reference();
    let mut nes = machine();
    let start = nes.frame();
    let mut steps = 0;
    while nes.frame() == start {
        nes.step_instruction();
        steps += 1;
        assert!(steps < 100_000, "the frame never completed");
    }
    assert_eq!(nes.exec_log(), exec.as_slice());
    assert_eq!(nes.accesses().len(), accesses);
    // A step into the next frame starts that frame's log.
    nes.step_instruction();
    assert_eq!(nes.exec_log().len(), 1);
}
