// SPDX-License-Identifier: GPL-3.0-or-later
//! v3.7.4 DB-3 — the guest 6502 profiler (`rustynes_core::profiler`).
//!
//! The programs are hand-assembled NROM images built here (no ROM file, no
//! licence), so every expected cycle count below is derived from the 6502's
//! documented instruction timings (nesdev *6502 cycle times*), not read back
//! from the emulator: `JSR` 6, `RTS` 6, `RTI` 6, `NOP` 2, `JMP abs` 3,
//! `INC zp` 5, and the 7-cycle interrupt sequence.
#![cfg(feature = "guest-profiler")]

use rustynes_core::Nes;
use rustynes_core::profiler::{EntryKind, GuestProfiler};

/// An NROM-128 image: `program` at `$C000`, `nmi` at `$C100`, `irq` at
/// `$C180`, RESET at `$C000`. The rest of PRG is zero.
fn nrom(program: &[u8], nmi: &[u8], irq: &[u8]) -> Vec<u8> {
    let mut prg = vec![0u8; 16 * 1024];
    prg[..program.len()].copy_from_slice(program);
    prg[0x100..0x100 + nmi.len()].copy_from_slice(nmi);
    prg[0x180..0x180 + irq.len()].copy_from_slice(irq);
    prg[0x3FFA..0x3FFC].copy_from_slice(&[0x00, 0xC1]);
    prg[0x3FFC..0x3FFE].copy_from_slice(&[0x00, 0xC0]);
    prg[0x3FFE..0x4000].copy_from_slice(&[0x80, 0xC1]);
    let mut rom = b"NES\x1A".to_vec();
    rom.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    rom.extend_from_slice(&prg);
    rom
}

/// `SEI / CLD / LDX #$FF / TXS`, then wait for two vblanks (the PPU ignores
/// `$2000` until it has warmed up): 15 bytes, ending at `$C00F`.
const PROLOGUE: &[u8] = &[
    0x78, 0xD8, 0xA2, 0xFF, 0x9A, // sei; cld; ldx #$FF; txs
    0x2C, 0x02, 0x20, 0x10, 0xFB, // bit $2002; bpl -5
    0x2C, 0x02, 0x20, 0x10, 0xFB, // bit $2002; bpl -5
];

/// Nested calls, no interrupts:
///
/// ```text
/// C00F loop: JSR $C030      ; root pays 6
/// C012       JMP $C00F      ; root pays 3
/// C030 sub:  JSR $C040      ; sub pays 6
/// C033       NOP            ; 2
/// C034       RTS            ; 6   -> sub exclusive 14 per call
/// C040 sub2: NOP / NOP / RTS ; 2 + 2 + 6 -> 10 per call
/// ```
fn nested_rom() -> Vec<u8> {
    let mut p = PROLOGUE.to_vec();
    p.extend_from_slice(&[0x20, 0x30, 0xC0, 0x4C, 0x0F, 0xC0]);
    p.resize(0x30, 0);
    p.extend_from_slice(&[0x20, 0x40, 0xC0, 0xEA, 0x60]);
    p.resize(0x40, 0);
    p.extend_from_slice(&[0xEA, 0xEA, 0x60]);
    nrom(&p, &[0x40], &[0x40])
}

/// Run `frames` frames, absorbing after each, and check the per-frame gate:
/// every period's attributed cycles equal its CPU cycles, which equal the
/// machine's own cycle delta.
fn run(nes: &mut Nes, p: &mut GuestProfiler, frames: usize) {
    for _ in 0..frames {
        let before = nes.cpu().cycles;
        nes.run_frame();
        let t = p.absorb(nes);
        assert_eq!(t.cycles, nes.cpu().cycles - before, "period = frame");
        assert_eq!(p.last_frame().cycles, t.cycles, "one period, one frame");
        assert_eq!(t.attributed, t.cycles, "every cycle attributed: {t:?}");
        assert_eq!(t.untraced, 0, "the ring covered the frame: {t:?}");
    }
}

/// `x` is `per_call * calls`, short by at most one call still in progress.
fn per_call(x: u64, calls: u64, per: u64, what: &str) {
    assert!(
        x <= per * calls && x + per >= per * calls,
        "{what}: {x} cycles over {calls} calls is not {per} per call"
    );
}

#[test]
fn nested_calls_split_into_hand_derived_exclusive_and_inclusive_cycles() {
    let mut nes = Nes::from_rom(&nested_rom()).expect("rom");
    nes.run_frame();
    let mut p = GuestProfiler::start(&mut nes);
    run(&mut nes, &mut p, 30);

    let sub = p.entry_for(EntryKind::Subroutine, 0xC030).expect("sub");
    let sub2 = p.entry_for(EntryKind::Subroutine, 0xC040).expect("sub2");
    let root = p.entry_for(EntryKind::Root, 0).expect("root");
    assert!(sub.calls > 1_000, "{sub:?}");
    assert!(sub2.calls == sub.calls || sub2.calls + 1 == sub.calls);
    per_call(sub2.exclusive, sub2.calls, 10, "sub2 exclusive");
    assert_eq!(sub2.inclusive, sub2.exclusive, "sub2 calls nothing");
    per_call(sub.exclusive, sub.calls, 14, "sub exclusive");
    per_call(sub.inclusive, sub.calls, 24, "sub inclusive");
    // The root owns everything inclusively, and the exclusive times
    // partition the run.
    let total = p.totals();
    assert_eq!(root.inclusive, total.cycles);
    assert_eq!(
        p.report().iter().map(|e| e.exclusive).sum::<u64>(),
        total.cycles
    );
    // Root pays JSR + JMP (9) per iteration, plus the prologue's tail before
    // the first call.
    assert!(root.exclusive >= 9 * (sub.calls - 1), "{root:?}");
    assert!(p.open_frames().len() <= 3, "{:?}", p.open_frames());
}

/// NMI on, and the NMI lands on whatever the main loop is doing -- often just
/// before a `JSR` or `RTS`, which a PC-only tracker reads as that instruction.
///
/// ```text
/// C00F LDA #$80 / STA $2000 ; NMI on
/// C014 loop: JSR $C030 / JMP $C014
/// C030 sub:  NOP / RTS
/// C100 nmi:  INC $00 / RTI  ; 7 + 5 + 6 = 18 per NMI
/// ```
#[test]
fn nmi_handlers_are_counted_even_when_they_land_on_a_call() {
    let mut p = PROLOGUE.to_vec();
    p.extend_from_slice(&[0xA9, 0x80, 0x8D, 0x00, 0x20]);
    p.extend_from_slice(&[0x20, 0x30, 0xC0, 0x4C, 0x14, 0xC0]);
    p.resize(0x30, 0);
    p.extend_from_slice(&[0xEA, 0x60]);
    let mut nes = Nes::from_rom(&nrom(&p, &[0xE6, 0x00, 0x40], &[0x40])).expect("rom");
    nes.run_frame();
    let mut prof = GuestProfiler::start(&mut nes);
    let counter_before = nes.cpu_bus_peek(0x0000);
    run(&mut nes, &mut prof, 120);
    let handled = u64::from(nes.cpu_bus_peek(0x0000).wrapping_sub(counter_before));

    let nmi = prof.entry_for(EntryKind::Nmi, 0xC100).expect("nmi");
    // `INC $00` is the handler's first instruction, so an entered NMI has
    // either counted already or is one instruction short of it.
    assert!(
        nmi.calls == handled || nmi.calls == handled + 1,
        "{} NMIs profiled, {handled} counted by the program",
        nmi.calls
    );
    assert!(nmi.calls >= 100, "{nmi:?}");
    per_call(nmi.exclusive, nmi.calls, 18, "NMI exclusive");
    assert_eq!(nmi.inclusive, nmi.exclusive);
    let sub = prof.entry_for(EntryKind::Subroutine, 0xC030).expect("sub");
    per_call(sub.exclusive, sub.calls, 8, "sub exclusive (NOP + RTS)");
    // Nothing leaks: the stack never grows past root + sub + NMI.
    assert!(prof.open_frames().len() <= 3, "{:?}", prof.open_frames());
    // A handler that interrupted `sub` is part of `sub`'s inclusive time,
    // never its exclusive time.
    assert!(sub.inclusive >= sub.exclusive);
}

/// `BRK` enters the IRQ vector as a `BRK` entry, and its 7 cycles are the
/// handler's.
///
/// ```text
/// C00F loop: BRK / (pad) / JMP $C00F    ; BRK resumes at $C011
/// C180 irq:  INC $01 / RTI              ; 7 + 5 + 6 = 18 per BRK
/// ```
#[test]
fn brk_is_profiled_as_its_own_handler_kind() {
    let mut p = PROLOGUE.to_vec();
    p.extend_from_slice(&[0x00, 0xEA, 0x4C, 0x0F, 0xC0]);
    let mut nes = Nes::from_rom(&nrom(&p, &[0x40], &[0xE6, 0x01, 0x40])).expect("rom");
    nes.run_frame();
    let mut prof = GuestProfiler::start(&mut nes);
    run(&mut nes, &mut prof, 10);
    let brk = prof.entry_for(EntryKind::Brk, 0xC180).expect("brk");
    assert!(brk.calls > 1_000, "{brk:?}");
    per_call(brk.exclusive, brk.calls, 18, "BRK handler");
    assert!(
        prof.entry_for(EntryKind::Irq, 0xC180).is_none(),
        "BRK read as IRQ"
    );
}

/// A handler that never returns but resets the stack (`LDX #$FF / TXS`, then
/// `JMP` back to the start) closes every frame it abandoned.
///
/// ```text
/// C014 main: JSR $C030       ; a 10-deep chain of JSRs
/// C030..   : JSR next ...    ; the tenth spins at JMP *
/// C100 nmi : LDX #$FF / TXS / JMP $C014
/// ```
///
/// Each frame climbs 10 deep and each NMI throws the whole chain away, so
/// the open stack stays at most root + 10 (+ the NMI while it runs). A
/// profiler that only closed frames on `RTS` / `RTI` would add 11 frames per
/// NMI and pass 200 within 20 frames.
#[test]
fn a_stack_reset_closes_abandoned_frames() {
    let mut p = PROLOGUE.to_vec();
    p.extend_from_slice(&[0xA9, 0x80, 0x8D, 0x00, 0x20]); // NMI on
    p.extend_from_slice(&[0x20, 0x30, 0xC0]); // C014: jsr $C030
    p.resize(0x30, 0);
    for k in 0..9u8 {
        // C030 + 3k: jsr C033 + 3k
        let next = 0x33 + 3 * k;
        p.extend_from_slice(&[0x20, next, 0xC0]);
    }
    let spin = u8::try_from(p.len()).expect("fits");
    p.extend_from_slice(&[0x4C, spin, 0xC0]); // the tenth: jmp *
    let nmi = [0xA2, 0xFF, 0x9A, 0x4C, 0x14, 0xC0];
    let mut nes = Nes::from_rom(&nrom(&p, &nmi, &[0x40])).expect("rom");
    nes.run_frame();
    let mut prof = GuestProfiler::start(&mut nes);
    let mut deepest = 0;
    for _ in 0..20 {
        run(&mut nes, &mut prof, 1);
        deepest = deepest.max(prof.open_frames().len());
    }
    assert!(deepest >= 11, "the chain was entered ({deepest} frames)");
    assert!(deepest <= 12, "abandoned frames stayed open ({deepest})");
    let first = prof
        .entry_for(EntryKind::Subroutine, 0xC030)
        .expect("chain");
    let nmi = prof.entry_for(EntryKind::Nmi, 0xC100).expect("nmi");
    assert!(nmi.calls >= 15, "{nmi:?}");
    // One trip down the chain per NMI (plus the first).
    assert!(
        first.calls == nmi.calls || first.calls == nmi.calls + 1,
        "{first:?} {nmi:?}"
    );
}

/// A call with nothing run since the last one (a report straight after a
/// frame) changes no totals and keeps the last period.
#[test]
fn an_empty_absorb_keeps_the_last_period() {
    let mut nes = Nes::from_rom(&nested_rom()).expect("rom");
    nes.run_frame();
    let mut p = GuestProfiler::start(&mut nes);
    run(&mut nes, &mut p, 3);
    let (period, frame, total) = (p.last_period(), p.last_frame(), p.totals());
    assert!(period.cycles > 0);
    let t = p.absorb(&mut nes);
    assert_eq!(t.cycles, 0);
    assert_eq!(p.last_period(), period);
    assert_eq!(p.last_frame(), frame);
    assert_eq!(p.totals(), total);
}

/// Recursion: a routine's inclusive time counts each cycle once, however
/// many of its own frames are open.
///
/// ```text
/// C00F loop: LDX #5 / JSR $C030 / JMP $C00F
/// C030 rec:  DEX / BEQ done / JSR rec
/// C036 done: RTS
/// ```
///
/// Every cycle inside `rec` is `rec`'s own (it calls nothing else), so its
/// inclusive and exclusive times must be equal; charging inclusive time once
/// per open frame would make inclusive about three times larger.
#[test]
fn recursion_counts_inclusive_cycles_once() {
    let mut p = PROLOGUE.to_vec();
    p.extend_from_slice(&[0xA2, 0x05, 0x20, 0x30, 0xC0, 0x4C, 0x0F, 0xC0]);
    p.resize(0x30, 0);
    p.extend_from_slice(&[0xCA, 0xF0, 0x03, 0x20, 0x30, 0xC0, 0x60]);
    let mut nes = Nes::from_rom(&nrom(&p, &[0x40], &[0x40])).expect("rom");
    nes.run_frame();
    let mut prof = GuestProfiler::start(&mut nes);
    run(&mut nes, &mut prof, 10);
    let rec = prof.entry_for(EntryKind::Subroutine, 0xC030).expect("rec");
    assert!(rec.calls > 1_000, "{rec:?}");
    assert_eq!(rec.inclusive, rec.exclusive, "{rec:?}");
    assert!(prof.open_frames().len() <= 6, "{:?}", prof.open_frames());
}

/// A hardware IRQ (the APU frame counter's, acknowledged by reading `$4015`)
/// is an IRQ entry, not NMI or `BRK`.
///
/// ```text
/// C00F LDA #0 / STA $4017 / CLI   ; 4-step sequence, frame IRQ on
/// C015 loop: JMP $C015
/// C180 irq:  LDA $4015 / INC $01 / RTI   ; 7 + 4 + 5 + 6 = 22 per IRQ
/// ```
#[test]
fn a_hardware_irq_is_an_irq_entry() {
    let mut p = PROLOGUE.to_vec();
    p.extend_from_slice(&[0xA9, 0x00, 0x8D, 0x17, 0x40, 0x58, 0x4C, 0x15, 0xC0]);
    let irq = [0xAD, 0x15, 0x40, 0xE6, 0x01, 0x40];
    let mut nes = Nes::from_rom(&nrom(&p, &[0x40], &irq)).expect("rom");
    nes.run_frame();
    let mut prof = GuestProfiler::start(&mut nes);
    let before = nes.cpu_bus_peek(0x0001);
    run(&mut nes, &mut prof, 30);
    let handled = u64::from(nes.cpu_bus_peek(0x0001).wrapping_sub(before));
    let irq = prof.entry_for(EntryKind::Irq, 0xC180).expect("irq");
    assert!(irq.calls >= 25, "{irq:?}");
    assert!(
        irq.calls == handled || irq.calls == handled + 1,
        "{} IRQs profiled, {handled} counted",
        irq.calls
    );
    per_call(irq.exclusive, irq.calls, 22, "IRQ handler");
    assert!(prof.entry_for(EntryKind::Nmi, 0xC180).is_none());
    assert!(prof.entry_for(EntryKind::Brk, 0xC180).is_none());
}

/// The gate on a real program: nestest, whose NMI, DMA and call mix are not
/// hand-shaped. Every frame's attributed cycles equal its CPU cycles.
#[test]
fn per_frame_totals_equal_the_frames_cpu_cycles_on_nestest() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/roms/nestest/nestest.nes");
    let rom = std::fs::read(&path).expect("nestest");
    let mut nes = Nes::from_rom(&rom).expect("rom");
    nes.run_frame();
    let mut p = GuestProfiler::start(&mut nes);
    run(&mut nes, &mut p, 60);
    let t = p.totals();
    assert!(t.cycles > 59 * 29_000, "{t:?}");
    assert_eq!(t.attributed, t.cycles);
    assert_eq!(
        p.report().iter().map(|e| e.exclusive).sum::<u64>(),
        t.cycles
    );
}

/// A debugger's breakpoints stop `run_frame` part-way; the periods between
/// stops add up to the whole frame.
#[test]
fn breakpoint_split_frames_still_total_the_frames_cpu_cycles() {
    let mut nes = Nes::from_rom(&nested_rom()).expect("rom");
    // Past power-on and the prologue's two vblank waits, into the loop.
    for _ in 0..4 {
        nes.run_frame();
    }
    nes.set_breakpoints_enabled(true);
    nes.add_breakpoint(0xC040);
    let mut p = GuestProfiler::start(&mut nes);
    for _ in 0..5 {
        let frame = nes.frame();
        let start = nes.cpu().cycles;
        let mut stops = 0;
        while nes.frame() == frame {
            nes.run_frame();
            if nes.take_break_hit().is_some() {
                stops += 1;
            }
            let _ = p.absorb(&mut nes);
        }
        let f = p.last_frame();
        assert!(
            stops > 100,
            "the breakpoint split the frame ({stops} stops)"
        );
        assert_eq!(f.cycles, nes.cpu().cycles - start, "{f:?}");
        assert_eq!(f.attributed, f.cycles, "{f:?}");
    }
}

/// A power cycle or an earlier state moves the cycle counter backwards and
/// leaves the ring holding the abandoned timeline's records. Without a restart
/// those records would be attributed again; with it, every later frame is
/// exact again.
#[test]
fn a_timeline_jump_restarts_the_profile() {
    let mut nes = Nes::from_rom(&nested_rom()).expect("rom");
    for _ in 0..4 {
        nes.run_frame();
    }
    let early = nes.snapshot();
    let mut p = GuestProfiler::start(&mut nes);
    run(&mut nes, &mut p, 5);
    assert!(p.totals().cycles > 100_000);

    // Back to an earlier state, with no call to `reset`: `absorb` notices.
    nes.restore(&early).expect("restore");
    nes.run_frame();
    let t = p.absorb(&mut nes);
    assert_eq!(t.cycles, 0, "the jump restarts the profile: {t:?}");
    assert_eq!(p.totals().cycles, 0);
    run(&mut nes, &mut p, 5);
    let t = p.totals();
    assert_eq!(t.attributed, t.cycles, "{t:?}");

    // And a power cycle.
    nes.power_cycle();
    let _ = p.absorb(&mut nes);
    assert_eq!(p.totals().cycles, 0);
    for _ in 0..4 {
        nes.run_frame();
        let _ = p.absorb(&mut nes);
    }
    run(&mut nes, &mut p, 5);
    let t = p.totals();
    assert_eq!(t.attributed, t.cycles, "{t:?}");
    assert_eq!(
        p.report().iter().map(|e| e.exclusive).sum::<u64>(),
        t.cycles
    );
}

/// Cycles the ring did not record (here, `step_instruction`, which does not
/// trace) are still attributed, and reported as untraced.
#[test]
fn untraced_cycles_are_attributed_and_reported() {
    let mut nes = Nes::from_rom(&nested_rom()).expect("rom");
    nes.run_frame();
    let mut p = GuestProfiler::start(&mut nes);
    let before = nes.cpu().cycles;
    for _ in 0..50 {
        nes.step_instruction();
    }
    let t = p.absorb(&mut nes);
    assert_eq!(t.cycles, nes.cpu().cycles - before);
    assert_eq!(t.untraced, t.cycles);
    assert_eq!(t.attributed, t.cycles);
}

/// A routine that returns during an untraced stretch (instruction steps over
/// its `RTS`) is closed before the first traced instruction after the
/// stretch is charged, so that instruction goes to the caller.
///
/// From the loop's `JSR` (`$C00F`, `S` = `$FF`): traced, `JSR sub` / `JSR
/// sub2` / `NOP` / `NOP`, stopping before sub2's `RTS` (`$C042`); untraced,
/// sub2's `RTS`, sub's `NOP`, sub's `RTS` (14 cycles); traced again, `JMP`
/// / `JSR sub` / `JSR sub2`, stopping at sub2's entry. sub2's first call
/// owns its two `NOP`s (4) and the untraced stretch charged to it as the
/// innermost frame (14): 18. The `JMP` (3) is the root's; a profiler that
/// charged it before closing the returned frames would give sub2 21.
#[test]
fn a_return_inside_an_untraced_gap_closes_the_frame_first() {
    let mut nes = Nes::from_rom(&nested_rom()).expect("rom");
    for _ in 0..4 {
        nes.run_frame();
    }
    nes.set_breakpoints_enabled(true);
    nes.add_breakpoint(0xC00F);
    while nes.take_break_hit() != Some(0xC00F) {
        nes.run_frame();
    }
    nes.remove_breakpoint(0xC00F);
    let mut p = GuestProfiler::start(&mut nes);

    nes.add_breakpoint(0xC042);
    nes.run_frame();
    assert_eq!(nes.take_break_hit(), Some(0xC042));
    let _ = p.absorb(&mut nes);
    assert_eq!(p.open_frames().len(), 3, "root, sub, sub2");
    nes.remove_breakpoint(0xC042);
    let mut stepped = 0u64;
    for _ in 0..3 {
        stepped += u64::from(nes.step_instruction());
    }
    assert_eq!(nes.cpu().pc, 0xC012, "back at the loop's JMP");
    assert_eq!(stepped, 14);

    nes.add_breakpoint(0xC040);
    nes.run_frame();
    assert_eq!(nes.take_break_hit(), Some(0xC040));
    let t = p.absorb(&mut nes);
    assert_eq!(t.untraced, 14, "{t:?}");
    let sub2 = p.entry_for(EntryKind::Subroutine, 0xC040).expect("sub2");
    assert_eq!(sub2.calls, 2);
    assert_eq!(sub2.exclusive, 4 + 14, "{sub2:?}");
    let totals = p.totals();
    assert_eq!(totals.attributed, totals.cycles);
}

/// Run-ahead: a hidden frame runs and is rolled back with a quiet restore,
/// which does not change the timeline generation. Its trace records must not
/// be attributed, and the frames after it must still total exactly.
#[test]
fn a_rolled_back_speculative_frame_is_not_attributed() {
    let mut nes = Nes::from_rom(&nested_rom()).expect("rom");
    for _ in 0..4 {
        nes.run_frame();
    }
    let mut p = GuestProfiler::start(&mut nes);
    for _ in 0..5 {
        let before = nes.cpu().cycles;
        nes.run_frame();
        // The run-ahead shape: save, run a hidden frame, roll back quietly,
        // and only then let the profiler see the machine.
        let snap = nes.snapshot();
        nes.run_frame();
        nes.restore_quiet(&snap).expect("restore");
        let t = p.absorb(&mut nes);
        assert_eq!(t.cycles, nes.cpu().cycles - before, "{t:?}");
        assert_eq!(t.attributed, t.cycles, "speculative cycles charged: {t:?}");
    }
    let t = p.totals();
    assert_eq!(t.attributed, t.cycles);
    assert_eq!(
        p.report().iter().map(|e| e.exclusive).sum::<u64>(),
        t.cycles
    );
}

/// A speculative frame rolled back while the profiler is caught up (`now`
/// equals its cursor): the rolled-back records must leave the ring, or the
/// next real frame's records land below them and both runs get attributed.
#[test]
fn a_quiet_restore_while_caught_up_leaves_no_stale_records() {
    let mut nes = Nes::from_rom(&nested_rom()).expect("rom");
    for _ in 0..4 {
        nes.run_frame();
    }
    let mut p = GuestProfiler::start(&mut nes);
    for _ in 0..4 {
        nes.run_frame();
        let _ = p.absorb(&mut nes);
        let snap = nes.snapshot();
        nes.run_frame(); // speculative
        nes.restore_quiet(&snap).expect("restore");
        // The ring holds nothing from the abandoned future.
        let now = nes.cpu().cycles;
        assert!(nes.trace_records().iter().all(|r| r.cycle < now));
        let t = p.absorb(&mut nes); // now == cursor
        assert_eq!(t.cycles, 0);
        let before = nes.cpu().cycles;
        nes.run_frame();
        let t = p.absorb(&mut nes);
        assert_eq!(t.cycles, nes.cpu().cycles - before, "{t:?}");
        assert_eq!(t.attributed, t.cycles, "{t:?}");
    }
    let t = p.totals();
    assert_eq!(t.attributed, t.cycles);
    assert_eq!(
        p.report().iter().map(|e| e.exclusive).sum::<u64>(),
        t.cycles
    );
}

/// A quiet restore to before the cursor (no generation change) restarts the
/// profile instead of pinning the cursor in a future that no longer exists.
#[test]
fn a_quiet_restore_before_the_cursor_restarts_the_profile() {
    let mut nes = Nes::from_rom(&nested_rom()).expect("rom");
    for _ in 0..4 {
        nes.run_frame();
    }
    let early = nes.snapshot();
    let mut p = GuestProfiler::start(&mut nes);
    run(&mut nes, &mut p, 3);
    nes.restore_quiet(&early).expect("restore");
    let t = p.absorb(&mut nes);
    assert_eq!(t.cycles, 0, "{t:?}");
    assert_eq!(p.totals().cycles, 0, "the profile restarted");
    run(&mut nes, &mut p, 3);
    let t = p.totals();
    assert!(t.cycles > 80_000, "{t:?}");
    assert_eq!(t.attributed, t.cycles);
}

/// Taking a report changes nothing in the machine.
#[test]
fn profiling_is_observation_only() {
    let rom = nested_rom();
    let mut plain = Nes::from_rom(&rom).expect("rom");
    let mut profiled = Nes::from_rom(&rom).expect("rom");
    plain.run_frame();
    profiled.run_frame();
    let mut p = GuestProfiler::start(&mut profiled);
    for _ in 0..10 {
        plain.run_frame();
        profiled.run_frame();
        let _ = p.absorb(&mut profiled);
        let _ = p.report();
    }
    assert_eq!(plain.snapshot(), profiled.snapshot());
    assert_eq!(plain.framebuffer(), profiled.framebuffer());
}
