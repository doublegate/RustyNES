//! Taken-branch NMI dispatch delay (v3.7.4 AO-7).
//!
//! `CPU_interrupts.xhtml` (nesdev wiki): "Interrupts are always polled before
//! the second CPU cycle (the operand fetch), but NOT before the third CPU
//! cycle on a taken branch." The rule says *interrupts*, so it covers NMI as
//! well as IRQ. Since v2.6.7 the CPU models it for NMI by freezing the
//! dispatch copy `mc_prev_need_nmi` while a taken branch runs
//! (`Cpu::handle_interrupts`); the edge latch `mc_need_nmi` keeps running, so
//! the edge is never lost, only recognised one instruction later.
//!
//! Until this file nothing pinned the NMI half of that rule in isolation: the
//! ROM suites exercise it, but a change that dropped the NMI arm would have to
//! be caught by a whole-ROM diff. These tests drive the /NMI line from a flat
//! RAM bus at an exact CPU cycle and record which instruction the 7-cycle NMI
//! sequence follows.
//!
//! The distinguishing case is an /NMI edge that lands during C2 (the operand
//! fetch) of a 3-cycle instruction:
//!
//! - a non-branch 3-cycle instruction (`LDA zp`) polls at the end of its
//!   second-to-last cycle (C2), sees the edge, and the NMI follows it
//!   directly;
//! - a taken branch (`BCC`, no page cross) does not poll before C3, so the
//!   NMI waits for the end of the NEXT instruction.
//!
//! An edge during C1 is seen by both (the poll before C2 still happens), and
//! an edge during C3 is late for both; those rows pin that the delay is
//! confined to the window the wiki names.

use rustynes_cpu::{Bus, Cpu};

/// NMI vector target used by every test (`$FFFA/$FFFB` -> `$9000`).
const NMI_HANDLER: u16 = 0x9000;

/// Flat 64 KiB RAM bus whose /NMI line rises at a fixed CPU cycle.
///
/// `on_cpu_cycle` runs at the START of each CPU cycle and the CPU samples
/// `nmi_level` at the END of the same cycle (`Cpu::end_cycle` ->
/// `handle_interrupts`), so `nmi_at = k` makes the line visible to the
/// end-of-cycle sampler of CPU cycle `k` (1-based) and every cycle after it.
struct NmiBus {
    ram: Vec<u8>,
    cycles: u64,
    nmi_at: u64,
}

impl Bus for NmiBus {
    fn cpu_read(&mut self, addr: u16) -> u8 {
        self.ram[addr as usize]
    }
    fn cpu_write(&mut self, addr: u16, value: u8) {
        self.ram[addr as usize] = value;
    }
    fn on_cpu_cycle(&mut self) {
        self.cycles += 1;
    }
    fn nmi_level(&self) -> bool {
        self.cycles >= self.nmi_at
    }
}

/// Run `prog` at `$8000` (the rest of memory is `NOP`) with /NMI rising at
/// cycle `nmi_at`, and return how many instructions completed before the NMI
/// sequence was dispatched.
fn instructions_before_nmi(prog: &[u8], nmi_at: u64) -> usize {
    let mut ram = vec![0xEA_u8; 0x1_0000];
    ram[0x8000..0x8000 + prog.len()].copy_from_slice(prog);
    let [lo, hi] = NMI_HANDLER.to_le_bytes();
    ram[0xFFFA] = lo;
    ram[0xFFFB] = hi;
    let mut bus = NmiBus {
        ram,
        cycles: 0,
        nmi_at,
    };
    let mut cpu = Cpu::new();
    cpu.set_pc(0x8000);
    for completed in 0..16 {
        let cycles = cpu.step(&mut bus);
        if cycles == 7 && cpu.pc == NMI_HANDLER {
            return completed;
        }
    }
    panic!("NMI rising at cycle {nmi_at} was never dispatched");
}

/// `BCC +0` with C clear after power-on: taken, no page cross, 3 cycles.
const BCC_TAKEN: [u8; 2] = [0x90, 0x00];
/// `LDA $00`: a non-branch 3-cycle instruction, the control.
const LDA_ZP: [u8; 2] = [0xA5, 0x00];

#[test]
fn nmi_edge_during_taken_branch_c2_dispatches_one_instruction_later() {
    // Edge visible at the end of C2. The control polls there and takes the
    // NMI straight after itself; the taken branch does not poll before C3,
    // so the NOP after it runs first.
    assert_eq!(instructions_before_nmi(&LDA_ZP, 2), 1, "LDA zp control");
    assert_eq!(
        instructions_before_nmi(&BCC_TAKEN, 2),
        2,
        "a taken branch must defer an NMI that rose before its third cycle \
         to the end of the following instruction"
    );
}

#[test]
fn nmi_edge_during_branch_c1_is_not_delayed() {
    // The poll before C2 still happens on a taken branch, so an edge that
    // is already visible at the end of C1 is dispatched right after the
    // branch, exactly like the control.
    assert_eq!(instructions_before_nmi(&LDA_ZP, 1), 1);
    assert_eq!(instructions_before_nmi(&BCC_TAKEN, 1), 1);
}

#[test]
fn nmi_edge_during_branch_c3_matches_the_control() {
    // An edge in the last cycle is late for every instruction: both take the
    // NMI after the following NOP. The branch delay adds nothing here.
    assert_eq!(instructions_before_nmi(&LDA_ZP, 3), 2);
    assert_eq!(instructions_before_nmi(&BCC_TAKEN, 3), 2);
}

#[test]
fn untaken_branch_polls_like_a_two_cycle_instruction() {
    // `BCS +0` with C clear: not taken, 2 cycles. An edge at the end of C1
    // is seen by its normal second-to-last-cycle poll, so no delay applies.
    assert_eq!(instructions_before_nmi(&[0xB0, 0x00], 1), 1);
}
