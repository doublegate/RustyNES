// SPDX-License-Identifier: GPL-3.0-or-later
//! v3.7.4 DB-2: the 6502 SYNC (opcode-fetch) bit is observation only.
//!
//! SYNC is high on the cycle that fetches an opcode: an instruction's first
//! cycle, and the discarded fetch that opens a hardware-interrupt sequence
//! (Visual6502 wiki, "6502 Timing States" and "Interrupt Recognition Stages
//! and Tolerances", vendored under `nesdev_wiki/`). The 2A03 brings no SYNC pin
//! out, so the oracle recovers it from the instruction boundary and carries it
//! only when asked (`take_irq_artifacts_with_sync`, `nes_golden_export --sync`).
//!
//! What this pins, on nestest:
//!
//! - the SYNC projection changes NOTHING but flag bit 4: the same run with and
//!   without it gives the same observable stream once bit 4 is masked, and the
//!   same first 23 CSV columns, so the default artifacts the `MiSTer` sibling
//!   consumes cannot move;
//! - every SYNC cycle is a CPU read (never a DMA cycle);
//! - the PC column only ever changes on a SYNC cycle, so each instruction
//!   boundary has its opcode fetch marked;
//! - an instruction's SYNC cycle reads its own PC, and the only SYNC cycles
//!   that do not are interrupt fetches, each followed 7 cycles later by the
//!   handler's first fetch.
//!
//! The release evidence ran the same checks over the sibling's whole nestest
//! window (170 frames, 5,062,680 cycles); this test keeps a 12-frame window so
//! the suite stays fast while still crossing NMIs.

use rustynes_cosim::Oracle;
use rustynes_cosim::checkpoint::{ENCODED_LEN, Observable};

const FRAMES: u64 = 12;
const CAPACITY: usize = 400_000;

fn rom() -> Vec<u8> {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/roms/nestest/nestest.nes");
    std::fs::read(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
}

fn run(sync: bool) -> rustynes_cosim::IrqArtifacts {
    let mut o = Oracle::new(&rom(), 0).expect("parse rom");
    o.enable_irq_trace(CAPACITY);
    o.advance_frames(FRAMES);
    let a = if sync {
        o.take_irq_artifacts_with_sync(4096)
    } else {
        o.take_irq_artifacts(4096)
    }
    .expect("the trace was armed");
    assert!(
        a.checkpoints.is_ok(),
        "the trace overflowed; raise CAPACITY"
    );
    a
}

#[test]
fn sync_moves_nothing_but_flag_bit_four() {
    let plain = run(false);
    let with = run(true);
    assert_eq!(plain.observables.len(), with.observables.len());
    assert!(
        plain.observables.len() > 300_000,
        "the window is {} cycles, short of 12 frames",
        plain.observables.len()
    );
    for (p, w) in plain.observables.iter().zip(&with.observables) {
        let mut masked: [u8; ENCODED_LEN] = w.encode();
        masked[14] &= !0x10;
        assert_eq!(masked, p.encode(), "cycle {} moved", p.cpu_cycle);
        assert!(!p.sync, "the default projection carries SYNC");
    }
    let (pl, wl): (Vec<&str>, Vec<&str>) =
        (plain.csv.lines().collect(), with.csv.lines().collect());
    assert_eq!(pl.len(), wl.len());
    assert!(wl[0].ends_with(",sync"), "{}", wl[0]);
    for (p, w) in pl.iter().zip(&wl) {
        assert_eq!(w.rsplit_once(',').map(|(head, _)| head), Some(*p));
    }
    assert_ne!(
        plain.checkpoints.expect("ok"),
        with.checkpoints.expect("ok"),
        "the SYNC hashes must include the bit"
    );
}

#[test]
fn sync_marks_every_opcode_fetch_and_nothing_else() {
    let with = run(true);
    let obs: &[Observable] = &with.observables;
    let sync: Vec<usize> = (0..obs.len()).filter(|&i| obs[i].sync).collect();
    assert!(sync.len() > 100_000, "{} SYNC cycles", sync.len());
    let mut interrupt_fetches = 0;
    for (k, &i) in sync.iter().enumerate() {
        let o = obs[i];
        assert_eq!(
            o.bus_access, 1,
            "SYNC on a non-read at cycle {}",
            o.cpu_cycle
        );
        if o.bus_addr != o.pc {
            // An interrupt fetch: the record still carries the interrupted
            // instruction's PC, and the handler's fetch follows the 7-cycle
            // sequence.
            interrupt_fetches += 1;
            let next = sync.get(k + 1).map(|&j| obs[j].cpu_cycle);
            assert_eq!(
                next,
                Some(o.cpu_cycle + 7),
                "interrupt at cycle {}",
                o.cpu_cycle
            );
        }
    }
    assert!(interrupt_fetches > 0, "the window crossed no NMI");
    for w in obs.windows(2) {
        if w[1].pc != w[0].pc {
            assert!(
                w[1].sync,
                "PC changed off a SYNC cycle at {}",
                w[1].cpu_cycle
            );
        }
    }
}
