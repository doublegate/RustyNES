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
use rustynes_cosim::checkpoint::{ENCODED_LEN, Observable, observables_to_bytes_with_sync};

const FRAMES: u64 = 12;
const CAPACITY: usize = 400_000;

fn rom() -> Vec<u8> {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/roms/nestest/nestest.nes");
    std::fs::read(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
}

/// One run's artifacts, and the SYNC bits beside its observables (all
/// `false` for a default run).
fn run(sync: bool) -> (rustynes_cosim::IrqArtifacts, Vec<bool>) {
    let mut o = Oracle::new(&rom(), 0).expect("parse rom");
    o.enable_irq_trace(CAPACITY);
    o.advance_frames(FRAMES);
    let (a, syncs) = if sync {
        let s = o.take_irq_artifacts_with_sync(4096).expect("armed");
        (s.artifacts, s.syncs)
    } else {
        let a = o.take_irq_artifacts(4096).expect("armed");
        let n = a.observables.len();
        (a, vec![false; n])
    };
    assert!(
        a.checkpoints.is_ok(),
        "the trace overflowed; raise CAPACITY"
    );
    assert_eq!(syncs.len(), a.observables.len());
    (a, syncs)
}

#[test]
fn sync_moves_nothing_but_flag_bit_four() {
    let (plain, _) = run(false);
    let (with, syncs) = run(true);
    assert_eq!(plain.observables.len(), with.observables.len());
    assert!(
        plain.observables.len() > 300_000,
        "the window is {} cycles, short of 12 frames",
        plain.observables.len()
    );
    assert_eq!(plain.observables, with.observables, "the observables moved");
    let bytes = observables_to_bytes_with_sync(&with.observables, &syncs);
    for (i, p) in plain.observables.iter().enumerate() {
        let mut masked = [0u8; ENCODED_LEN];
        masked.copy_from_slice(&bytes[i * ENCODED_LEN..(i + 1) * ENCODED_LEN]);
        assert_eq!(masked[14] & 0x10 != 0, syncs[i], "cycle {}", p.cpu_cycle);
        masked[14] &= !0x10;
        assert_eq!(masked, p.encode(), "cycle {} moved", p.cpu_cycle);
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
    let (with, syncs) = run(true);
    let obs: &[Observable] = &with.observables;
    let sync: Vec<usize> = (0..obs.len()).filter(|&i| syncs[i]).collect();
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
    for (i, w) in obs.windows(2).enumerate() {
        if w[1].pc != w[0].pc {
            assert!(
                syncs[i + 1],
                "PC changed off a SYNC cycle at {}",
                w[1].cpu_cycle
            );
        }
    }
}

/// SYNC beside DMC DMA, which nestest never exercises. A planted NROM program
/// loops a 1-byte sample at the fastest rate, so a DMA steals the bus every
/// 432 CPU cycles, often on an opcode fetch. On the 6502, RDY holds the CPU in
/// the fetch cycle while the DMA runs, and the DMA drives the bus; the oracle
/// stamps SYNC on the CPU's own completed opcode read, never on a halt or
/// transfer cycle (those are DMA accesses in the trace). This pins that
/// choice: every SYNC cycle is a CPU read at the record's PC or an interrupt
/// fetch, no DMA cycle carries SYNC, and a DMA that lands on an opcode fetch
/// is followed by that fetch's SYNC.
#[test]
fn dmc_dma_cycles_never_carry_sync_and_a_stolen_fetch_still_gets_one() {
    let mut prg = vec![0u8; 16 * 1024];
    let program = [
        0xA9, 0x4F, 0x8D, 0x10, 0x40, // lda #$4F; sta $4010 (loop, rate 15)
        0xA9, 0x00, 0x8D, 0x12, 0x40, // lda #$00; sta $4012 ($C000)
        0x8D, 0x13, 0x40, // sta $4013 (1 byte)
        0xA9, 0x10, 0x8D, 0x15, 0x40, // lda #$10; sta $4015
        0xEA, 0xE8, 0xC8, 0x4C, 0x12, 0xC0, // C012: nop; inx; iny; jmp $C012
    ];
    prg[..program.len()].copy_from_slice(&program);
    prg[0x3FFA..0x3FFC].copy_from_slice(&[0x12, 0xC0]);
    prg[0x3FFC..0x3FFE].copy_from_slice(&[0x00, 0xC0]);
    prg[0x3FFE..0x4000].copy_from_slice(&[0x12, 0xC0]);
    let mut rom = b"NES\x1A".to_vec();
    rom.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    rom.extend_from_slice(&prg);

    let mut o = Oracle::new(&rom, 0).expect("rom");
    o.enable_irq_trace(CAPACITY);
    o.advance_frames(4);
    let s = o.take_irq_artifacts_with_sync(4096).expect("armed");
    assert!(s.artifacts.checkpoints.is_ok(), "the trace overflowed");
    let (obs, syncs) = (&s.artifacts.observables, &s.syncs);
    let dma = |x: &Observable| x.bus_access == 3 || x.bus_access == 4;
    let dma_cycles = obs.iter().filter(|x| dma(x)).count();
    assert!(
        dma_cycles > 100,
        "the sample's DMAs ran ({dma_cycles} DMA cycles)"
    );
    let mut stolen_fetches = 0;
    for (i, x) in obs.iter().enumerate() {
        assert!(
            !(syncs[i] && dma(x)),
            "SYNC on a DMA cycle at {}",
            x.cpu_cycle
        );
        if syncs[i] {
            assert_eq!(x.bus_access, 1, "SYNC off a CPU read at {}", x.cpu_cycle);
            assert_eq!(
                x.bus_addr, x.pc,
                "a fetch reads its own PC at {}",
                x.cpu_cycle
            );
            if i > 0 && dma(&obs[i - 1]) {
                stolen_fetches += 1;
            }
        }
    }
    assert!(
        stolen_fetches > 0,
        "no DMA landed on an opcode fetch, so the case is untested"
    );
}
