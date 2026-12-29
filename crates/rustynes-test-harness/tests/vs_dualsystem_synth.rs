//! Vs. `DualSystem` synthetic protocol verification (v2.0.0 beta.5).
//!
//! The four commercial `DualSystem` titles cannot serve as CI oracles: the
//! circulating 32 KiB "GVS" dumps are the MAME `maincpu` region ONLY (the
//! sub CPU's program ROMs — e.g. `balonfgt`'s `mds-bf4 a-3.6d`/`.6a`,
//! which differ from the main's `1d`/`1a` by CRC — are absent), so their
//! boot handshake provably cannot complete on ANY emulator. These tests
//! instead build a synthetic NES 2.0 `DualSystem` cart (64 KiB PRG = two
//! DIFFERENT hand-assembled 32 KiB programs) that exercises every wire of
//! the cabinet model:
//!
//! - **Detection**: NES 2.0 byte-13 high nibble = 5 (Vs. `DualSystem`) must
//!   route [`Emu::from_rom`] to the dual constructor;
//! - **Sub PRG banking**: the sub console must execute the SECOND PRG
//!   half (the two halves are different programs — if the sub ran the
//!   main's program, its `$4016` bit-7 identity check would fail-mark);
//! - **`$4016` bit-7 identity**: main reads 0, sub reads `$80`;
//! - **Shared WRAM**: a mailbox exchange (`$11` → `$22`) through
//!   `$6000`/`$6001`, each side writing while main's bit 1 gives it the RAM;
//! - **Cross-IRQ**: main asserts the sub's `/IRQ` (bit-1 LOW), the sub's
//!   handler answers through WRAM (`$33`) and pulses the main's `/IRQ`
//!   back (main's handler sets a zero-page flag);
//! - **Access** (v3.8.0): one CPU at a time, to the cycle, by main's bit 1;
//! - **Snapshot round-trip**: the `RVSD` container restores into a fresh
//!   cabinet and both consoles continue cycle-identically.
//!
//! The final protocol state is four marker bytes in the shared WRAM
//! (`$6000..$6003` = `$11 $22 $33 $44`) plus a clean `$6004 == 0`
//! (either console's identity-failure path writes `$EE` there).

use rustynes_core::{Emu, VsDualSystem};

/// Assemble the synthetic `DualSystem` cart: NES 2.0 header (mapper 99,
/// Vs. System console, byte-13 hardware type 5 = `DualSystem`), 64 KiB PRG
/// (main program in the first half, sub program in the second), CHR-RAM.
#[allow(clippy::too_many_lines)] // two programs, one instruction a line
fn build_dual_rom() -> Vec<u8> {
    let mut rom = vec![0u8; 16 + 0x10000];
    // --- NES 2.0 header ---
    rom[0..4].copy_from_slice(b"NES\x1a");
    rom[4] = 0x04; // 4 x 16 KiB PRG = 64 KiB
    rom[5] = 0x00; // CHR-RAM
    rom[6] = 0x30; // mapper 99 low nibble (0x63 & 0x0F = 3) << 4
    rom[7] = 0x69; // mapper high nibble 6 | NES 2.0 id (0x08) | Vs. System (0x01)
    rom[11] = 0x07; // CHR-RAM: 64 << 7 = 8 KiB
    rom[13] = 0x50; // Vs. hardware type 5 (DualSystem) << 4, PPU type 0

    // --- MAIN program (PRG offset 0, CPU $8000) ---
    #[rustfmt::skip]
    let main_prog: &[u8] = &[
        /* 8000 */ 0x78,             // SEI
        /* 8001 */ 0xD8,             // CLD
        /* 8002 */ 0xA2, 0xFF,       // LDX #$FF
        /* 8004 */ 0x9A,             // TXS
        /* 8005 */ 0xAD, 0x16, 0x40, // LDA $4016   (identity: bit 7 must be 0)
        /* 8008 */ 0x30, 0x37,       // BMI $8041   (fail)
        /* 800A */ 0xA9, 0x00,       // LDA #$00
        /* 800C */ 0x85, 0x05,       // STA $05     (IRQ-seen flag)
        /* 800E */ 0xA9, 0x02,       // LDA #$02    (bit1 HIGH: take the RAM)
        /* 8010 */ 0x8D, 0x16, 0x40, // STA $4016
        /* 8013 */ 0xA9, 0x11,       // LDA #$11
        /* 8015 */ 0x8D, 0x00, 0x60, // STA $6000   (mailbox: main -> sub)
        /* 8018 */ 0x58,             // CLI
        /* 8019 */ 0xA9, 0x00,       // LDA #$00    (bit1 LOW: give the RAM,
        /* 801B */ 0x8D, 0x16, 0x40, // STA $4016    and assert the sub's /IRQ)
        /* 801E */ 0xA5, 0x05,       // LDA $05     (wait for our own IRQ)
        /* 8020 */ 0xF0, 0xFC,       // BEQ $801E
        /* 8022 */ 0xA9, 0x02,       // LDA #$02    (take it back, stop the sub's)
        /* 8024 */ 0x8D, 0x16, 0x40, // STA $4016
        /* 8027 */ 0xAD, 0x01, 0x60, // LDA $6001   (the sub's ack)
        /* 802A */ 0xC9, 0x22,       // CMP #$22
        /* 802C */ 0xD0, 0x0C,       // BNE $803A
        /* 802E */ 0xAD, 0x02, 0x60, // LDA $6002   (the sub's answer)
        /* 8031 */ 0xC9, 0x33,       // CMP #$33
        /* 8033 */ 0xD0, 0x05,       // BNE $803A
        /* 8035 */ 0xA9, 0x44,       // LDA #$44
        /* 8037 */ 0x8D, 0x03, 0x60, // STA $6003   (final success marker)
        /* 803A */ 0xEA, 0xEA, 0xEA, 0xEA,
        /* 803E */ 0x4C, 0x3E, 0x80, // JMP $803E   (done)
        /* 8041 */ 0xA9, 0x02,       // LDA #$02    (identity FAIL marker)
        /* 8043 */ 0x8D, 0x16, 0x40, // STA $4016
        /* 8046 */ 0xA9, 0xEE,       // LDA #$EE
        /* 8048 */ 0x8D, 0x04, 0x60, // STA $6004
        /* 804B */ 0x4C, 0x3E, 0x80, // JMP $803E
    ];
    // Main IRQ handler at $8050: set the flag, return.
    #[rustfmt::skip]
    let main_irq: &[u8] = &[
        /* 8050 */ 0x48,             // PHA
        /* 8051 */ 0xA9, 0x01,       // LDA #$01
        /* 8053 */ 0x85, 0x05,       // STA $05
        /* 8055 */ 0x68,             // PLA
        /* 8056 */ 0x40,             // RTI
    ];
    let prg = &mut rom[16..16 + 0x10000];
    prg[0..main_prog.len()].copy_from_slice(main_prog);
    prg[0x0050..0x0050 + main_irq.len()].copy_from_slice(main_irq);
    // Main vectors (PRG offset 0x7FFA): NMI=$803E, RESET=$8000, IRQ=$8050.
    prg[0x7FFA..0x8000].copy_from_slice(&[0x3E, 0x80, 0x00, 0x80, 0x50, 0x80]);

    // --- SUB program (PRG offset 0x8000, CPU $8000 on the sub console) ---
    #[rustfmt::skip]
    let sub_prog: &[u8] = &[
        /* 8000 */ 0x78,             // SEI
        /* 8001 */ 0xD8,             // CLD
        /* 8002 */ 0xA2, 0xFF,       // LDX #$FF
        /* 8004 */ 0x9A,             // TXS
        /* 8005 */ 0xAD, 0x16, 0x40, // LDA $4016   (identity: bit 7 must be 1)
        /* 8008 */ 0x10, 0x24,       // BPL $802E   (fail)
        /* 800A */ 0x58,             // CLI         (IRQ answers from here on)
        /* 800B */ 0xEA, 0xEA, 0xEA, 0xEA,
        /* 800F */ 0xEA, 0xEA, 0xEA, 0xEA,
        /* 8013 */ 0xEA, 0xEA, 0xEA, 0xEA,
        /* 8017 */ 0x4C, 0x17, 0x80, // JMP $8017   (idle)
        /* 801A */ 0xEA, 0xEA, 0xEA, 0xEA,
        /* 801E */ 0xEA, 0xEA, 0xEA, 0xEA,
        /* 8022 */ 0xEA, 0xEA, 0xEA, 0xEA,
        /* 8026 */ 0xEA, 0xEA, 0xEA, 0xEA,
        /* 802A */ 0xEA, 0xEA, 0xEA, 0xEA,
        /* 802E */ 0xA9, 0xEE,       // LDA #$EE    (identity FAIL marker)
        /* 8030 */ 0x8D, 0x04, 0x60, // STA $6004
        /* 8033 */ 0x4C, 0x33, 0x80, // JMP $8033
    ];
    // Sub IRQ handler at $8050, which runs while main leaves the sub the RAM: if
    // the mailbox is filled, answer through it and pulse the main's /IRQ.
    #[rustfmt::skip]
    let sub_irq: &[u8] = &[
        /* 8050 */ 0x48,             // PHA
        /* 8051 */ 0xAD, 0x00, 0x60, // LDA $6000   (the main's mailbox)
        /* 8054 */ 0xC9, 0x11,       // CMP #$11
        /* 8056 */ 0xD0, 0x1C,       // BNE $8074
        /* 8058 */ 0xA9, 0x22,       // LDA #$22
        /* 805A */ 0x8D, 0x01, 0x60, // STA $6001   (ack)
        /* 805D */ 0xA9, 0x33,       // LDA #$33
        /* 805F */ 0x8D, 0x02, 0x60, // STA $6002   (answer)
        /* 8062 */ 0xA9, 0x00,       // LDA #$00
        /* 8064 */ 0x8D, 0x16, 0x40, // STA $4016   (bit1 LOW: assert main /IRQ)
        /* 8067 */ 0xEA, 0xEA, 0xEA, 0xEA, // (hold the pulse a few cycles)
        /* 806B */ 0xEA, 0xEA, 0xEA, 0xEA,
        /* 806F */ 0xA9, 0x02,       // LDA #$02
        /* 8071 */ 0x8D, 0x16, 0x40, // STA $4016   (raise: release main /IRQ)
        /* 8074 */ 0x68,             // PLA
        /* 8075 */ 0x40,             // RTI
    ];
    prg[0x8000..0x8000 + sub_prog.len()].copy_from_slice(sub_prog);
    prg[0x8050..0x8050 + sub_irq.len()].copy_from_slice(sub_irq);
    // Sub vectors (PRG offset 0xFFFA): NMI=$8017, RESET=$8000, IRQ=$8050.
    prg[0xFFFA..0x10000].copy_from_slice(&[0x17, 0x80, 0x00, 0x80, 0x50, 0x80]);
    rom
}

/// Run the handshake to completion (well under a frame; a few frames give
/// slack for the power-on alignment) and return the cabinet.
fn run_handshake() -> VsDualSystem {
    let rom = build_dual_rom();
    let emu = Emu::from_rom(&rom).expect("synthetic dual cart must parse");
    let mut dual = match emu {
        Emu::Dual(d) => *d,
        Emu::Single(_) => {
            panic!("NES 2.0 byte-13 hardware type 5 must construct a VsDualSystem")
        }
    };
    for _ in 0..5 {
        dual.run_frame();
    }
    dual
}

/// The five protocol markers in one console's copy of the shared RAM, whoever may
/// read it now.
fn markers(nes: &mut rustynes_core::Nes) -> [u8; 5] {
    let ram = nes.bus_mut().take_vs_dual_wram().expect("the shared RAM");
    let seen = *ram.first_chunk().unwrap();
    nes.bus_mut().set_vs_dual_wram(ram);
    seen
}

#[test]
fn dual_handshake_completes_on_synthetic_cart() {
    let mut dual = run_handshake();
    assert!(!dual.main().is_jammed(), "main CPU jammed");
    assert!(!dual.sub().is_jammed(), "sub CPU jammed");
    // Both consoles must see the fully converged shared WRAM: the main's
    // mailbox, the sub's ack, the sub's IRQ-driven answer, the main's
    // final marker — and NO identity-failure marker (which would flag a
    // bit-7 or PRG-half-banking regression).
    let (main, sub) = dual.split_mut();
    let m = markers(main);
    let s = markers(sub);
    assert_eq!(
        m,
        [0x11, 0x22, 0x33, 0x44, 0x00],
        "main console's view of the protocol markers"
    );
    assert_eq!(
        s,
        [0x11, 0x22, 0x33, 0x44, 0x00],
        "sub console's view of the protocol markers"
    );
}

#[test]
fn dual_consoles_run_different_prg_halves() {
    let dual = run_handshake();
    // The two programs park in DIFFERENT idle loops: main at $803E, sub at
    // $8017. If the sub had banked the main's PRG half, the exchange above
    // could never complete and neither PC would sit in its idle loop.
    let main_pc = dual.main().cpu().pc;
    let sub_pc = dual.sub().cpu().pc;
    assert!(
        (0x803E..=0x8040).contains(&main_pc),
        "main must park in its done loop, got {main_pc:04X}"
    );
    // The sub idles at $8017 but may momentarily sit inside its IRQ
    // handler ($8050..$8075) if the main's release write races the sample.
    assert!(
        (0x8017..=0x8019).contains(&sub_pc) || (0x8050..=0x8076).contains(&sub_pc),
        "sub must park in its idle loop (or IRQ tail), got {sub_pc:04X}"
    );
}

#[test]
fn dual_snapshot_round_trips_on_synthetic_cart() {
    let mut a = run_handshake();
    let snap = a.snapshot();

    let rom = build_dual_rom();
    let mut b = VsDualSystem::from_rom(&rom).expect("fresh cabinet must construct");
    b.restore(&snap).expect("dual snapshot must restore");

    // The restored cabinet must carry the converged WRAM markers...
    let (bm, bs) = b.split_mut();
    assert_eq!(markers(bm), [0x11, 0x22, 0x33, 0x44, 0x00]);
    assert_eq!(markers(bs), [0x11, 0x22, 0x33, 0x44, 0x00]);
    // ...and continue cycle-identically with the original.
    for _ in 0..30 {
        a.run_frame();
        b.run_frame();
    }
    assert_eq!(a.main().cycle(), b.main().cycle(), "main cycle diverged");
    assert_eq!(a.sub().cycle(), b.sub().cycle(), "sub cycle diverged");
    assert_eq!(
        a.main_framebuffer(),
        b.main_framebuffer(),
        "main framebuffers diverged after restore"
    );
    assert_eq!(
        a.sub_framebuffer(),
        b.sub_framebuffer(),
        "sub framebuffers diverged after restore"
    );
}

/// v2.9.0 re-audit NC-05 / NL-01b: a dual restore is all-or-nothing across
/// BOTH consoles.
///
/// Each `Nes::restore` rolls itself back on failure, but the cabinet applied
/// main and then sub, so a valid main block followed by a rejected sub block
/// left main on the file's timeline and sub on the running one — a cabinet
/// split across two timelines, sharing a WRAM that is re-converged only on
/// the success path. libretro reaches this through `retro_unserialize` for
/// the four `DualSystem` boards. The sub console's `CPU ` section is the LAST
/// one in the container, so bumping its version byte makes exactly the sub
/// block fail after the main block has been applied.
#[test]
fn a_dual_restore_with_a_rejected_sub_block_changes_neither_console() {
    let mut dual = run_handshake();
    let early = dual.snapshot();
    for _ in 0..10 {
        dual.run_frame();
    }
    let before = dual.snapshot();
    assert!(
        early != before,
        "the fixture must change state between frames"
    );

    let mut bad = early;
    let at = bad
        .windows(4)
        .rposition(|w| w == b"CPU ")
        .expect("the sub console's CPU section");
    bad[at + 4] = bad[at + 4].wrapping_add(1);

    assert!(
        dual.restore(&bad).is_err(),
        "the sub block must be rejected"
    );
    // `assert!` rather than `assert_eq!`: a failure would otherwise print two
    // ~600 KB byte arrays.
    assert!(
        dual.snapshot() == before,
        "a rejected dual restore changed the cabinet (main {} / sub {})",
        dual.main().cycle(),
        dual.sub().cycle()
    );
    // And the pair still runs, with the protocol state intact.
    dual.run_frame();
    let (main, sub) = dual.split_mut();
    assert_eq!(markers(main), [0x11, 0x22, 0x33, 0x44, 0x00]);
    assert_eq!(markers(sub), [0x11, 0x22, 0x33, 0x44, 0x00]);
}

/// v2.9.1 (libretro re-audit NL-09): `snapshot_into`, the thumbnail-free
/// serialize into a reused buffer, restores a fresh cabinet to exactly the
/// state `snapshot` would, and serializing the restored cabinet gives the same
/// bytes back. The libretro core's `retro_serialize` uses it for the four
/// `DualSystem` boards, so a blob it writes is one `RetroArch` hands back.
#[test]
fn snapshot_into_round_trips_into_a_fresh_cabinet() {
    let mut a = run_handshake();
    let mut blob = Vec::new();
    a.snapshot_into(&mut blob);
    assert!(
        blob.len() < a.snapshot().len(),
        "no thumbnails: {} bytes against {}",
        blob.len(),
        a.snapshot().len()
    );

    let mut b = VsDualSystem::from_rom(&build_dual_rom()).expect("fresh cabinet");
    b.restore(&blob).expect("snapshot_into output must restore");
    let mut again = Vec::new();
    b.snapshot_into(&mut again);
    assert!(
        blob == again,
        "re-serializing the restored cabinet changed the bytes"
    );

    let (bm, bs) = b.split_mut();
    assert_eq!(markers(bm), [0x11, 0x22, 0x33, 0x44, 0x00]);
    assert_eq!(markers(bs), [0x11, 0x22, 0x33, 0x44, 0x00]);
    for _ in 0..30 {
        a.run_frame();
        b.run_frame();
    }
    assert_eq!(a.main().cycle(), b.main().cycle(), "main cycle diverged");
    assert_eq!(a.sub().cycle(), b.sub().cycle(), "sub cycle diverged");
    assert!(
        a.main_framebuffer() == b.main_framebuffer(),
        "main framebuffers diverged"
    );
    assert!(
        a.sub_framebuffer() == b.sub_framebuffer(),
        "sub framebuffers diverged"
    );

    // The reused buffer carries nothing from the previous call: serializing a
    // different state into the same buffer gives exactly that state's bytes.
    a.snapshot_into(&mut blob);
    let mut fresh = Vec::new();
    a.snapshot_into(&mut fresh);
    assert!(
        blob == fresh,
        "a reused buffer kept bytes from the last call"
    );
}

/// v2.9.1 (NL-09): a rejected restore, even twice, leaves the cabinet able to
/// take a valid one exactly. Written for a pooled backup buffer that the A/B
/// then rejected; kept because a restore after a rejected restore is the path
/// `RetroArch` takes when a user retries a bad state file.
#[test]
fn a_valid_restore_after_a_rejected_one_still_lands() {
    let mut dual = run_handshake();
    let mut early = Vec::new();
    dual.snapshot_into(&mut early);
    for _ in 0..10 {
        dual.run_frame();
    }
    let mut bad = early.clone();
    let at = bad
        .windows(4)
        .rposition(|w| w == b"CPU ")
        .expect("the sub console's CPU section");
    bad[at + 4] = bad[at + 4].wrapping_add(1);
    for _ in 0..2 {
        assert!(
            dual.restore(&bad).is_err(),
            "the sub block must be rejected"
        );
    }
    dual.restore(&early).expect("the valid blob restores");
    let mut now = Vec::new();
    dual.snapshot_into(&mut now);
    assert!(now == early, "the valid restore did not land exactly");
}

/// v2.9.8 — a cabinet power cycle is a fresh cabinet.
///
/// Power-cycling each console alone rebuilds its mapper from the ROM, which
/// drops the cabinet wiring the wrapper installed at construction: the sub's
/// second-half PRG banking and both consoles' shared WRAM window. The sub then
/// runs the MAIN program, fails its `$4016` identity check and writes `$EE`,
/// and the handshake never completes. `VsDualSystem::power_cycle` re-wires the
/// pair exactly as construction did, so the cycled cabinet's state equals a
/// freshly built one's and the handshake completes again from scratch.
#[test]
fn a_cabinet_power_cycle_is_a_fresh_cabinet() {
    let mut dual = run_handshake();
    dual.power_cycle();
    let rom = build_dual_rom();
    let fresh = VsDualSystem::from_rom(&rom).expect("fresh cabinet must construct");
    assert!(
        dual.snapshot() == fresh.snapshot(),
        "a power-cycled cabinet must equal a freshly built one"
    );
    for _ in 0..5 {
        dual.run_frame();
    }
    let (main, sub) = dual.split_mut();
    assert_eq!(markers(main), [0x11, 0x22, 0x33, 0x44, 0x00], "main");
    assert_eq!(markers(sub), [0x11, 0x22, 0x33, 0x44, 0x00], "sub");
}

/// A cabinet whose two CPUs run `main` and `sub` from reset, with interrupts off.
/// Both start in the same cycle, so equal programs stay in step.
fn cabinet(main: &[u8], sub: &[u8]) -> VsDualSystem {
    let mut rom = build_dual_rom();
    let prg = &mut rom[16..];
    prg[..0x100].fill(0xEA);
    prg[0x8000..0x8100].fill(0xEA);
    prg[..main.len()].copy_from_slice(main);
    prg[0x8000..0x8000 + sub.len()].copy_from_slice(sub);
    VsDualSystem::from_rom(&rom).unwrap()
}

/// nesdev "Vs. System", `$4016` bit 1: "When 1: the primary CPU has access and the
/// secondary CPU sees open bus. When 0: the secondary CPU has access and the
/// primary CPU sees open bus. The secondary CPU has no direct control over
/// access." Both CPUs write the same byte in one cycle and read it back in one.
#[test]
fn one_cpu_at_a_time_reaches_the_shared_ram() {
    // Until main writes $4016 the sub has it: OUT1 powers on low.
    for (main_out, sub_out) in [
        (None, None),
        (Some(2), Some(2)),
        (Some(2), Some(0)),
        (Some(0), Some(2)),
        (Some(0), Some(0)),
    ] {
        #[rustfmt::skip]
        let program = |id: u8, out: Option<u8>| {
            let mut code = Vec::new();
            if let Some(v) = out {
                code.extend([0xA9, v, 0x8D, 0x16, 0x40]); // LDA #v; STA $4016
            }
            code.extend([
                0xA9, id,         // LDA #id
                0x8D, 0x10, 0x60, // STA $6010
                0xA9, 0x00,       // LDA #0
                0xAD, 0x10, 0x78, // LDA $7810, a mirror
                0x85, 0x06,       // STA $06
                0xD0, 0xFE,       // BNE *
            ]);
            code
        };
        let mut dual = cabinet(&program(0x4D, main_out), &program(0x53, sub_out));
        dual.run_frame();
        dual.run_frame();
        let main_has_it = main_out == Some(2);
        let (main, sub) = dual.split_mut();
        let seen = [main.wram()[6], sub.wram()[6]];
        // Open bus is the last byte fetched, the address's high one.
        let want = if main_has_it {
            [0x4D, 0x78]
        } else {
            [0x78, 0x53]
        };
        assert_eq!(seen, want, "main wrote {main_out:?}, sub {sub_out:?}");
        // The loser's write went nowhere, in either copy.
        let winner = if main_has_it { 0x4D } else { 0x53 };
        for nes in [main, sub] {
            let ram = nes.bus_mut().take_vs_dual_wram().unwrap();
            assert_eq!(ram[0x10], winner);
            nes.bus_mut().set_vs_dual_wram(ram);
        }
    }
}

/// A delay of `n` cycles, which cannot be one: no instruction is that short.
fn wait(n: usize) -> Vec<u8> {
    assert_ne!(n, 1, "no instruction takes one cycle");
    let mut code = Vec::new();
    if n % 2 == 1 {
        code.extend([0x85, 0x07]); // STA $07, 3 cycles
    }
    code.resize(code.len() + (n - 3 * (n % 2)) / 2, 0xEA);
    code
}

/// The RAM changes hands in the cycle after main's `$4016` write: the sub's read is
/// placed from 3 cycles before that write to 3 after it, and the read in the same
/// cycle still finds the old owner. `VsRamOwner` names the stretches where the sub
/// runs ahead of main, which this keeps clear of.
#[test]
fn the_shared_ram_changes_hands_to_the_cycle() {
    for gives in [true, false] {
        for phase in 0..8 {
            for read in 0..=6usize {
                let first = if gives { 2 } else { 0 };
                // LDA #first; STA $4016; LDA #$5A; STA $6000; LDA #!first
                let common = |fill: u8| {
                    let mut code = vec![0xA9, first, 0x8D, 0x16, 0x40, 0xA9, fill];
                    code.extend([0x8D, 0x00, 0x60, 0xA9, first ^ 2]);
                    code
                };
                let (mut main, mut sub) = (common(0x5A), common(0x5A));
                main.extend(wait(10 + phase));
                main.extend([0x8D, 0x16, 0x40, 0xEA, 0xA5, 0x00, 0xD0, 0xFE, 0xF0, 0xFE]); // STA $4016
                sub.extend(wait(7 + phase + read));
                sub.extend([0xAD, 0x00, 0x60, 0x85, 0x06, 0xD0, 0xFE]); // LDA $6000; STA $06
                let mut dual = cabinet(&main, &sub);
                dual.run_frame();
                dual.run_frame();
                let has_it = (read > 3) == gives;
                let want = if has_it { 0x5A } else { 0x60 };
                assert_eq!(
                    dual.sub().wram()[6],
                    want,
                    "main {} the RAM, the sub reads in cycle {read} of 0-6, main writes in 3, phase {phase}",
                    if gives { "gives" } else { "takes" }
                );
            }
        }
    }
}

/// `ASL $4016` writes twice, in consecutive cycles: the byte it read, then that byte
/// shifted. With no button held both lower bit 1, so the first one gives the RAM
/// away, and a read in the cycle of the second finds it.
#[test]
fn the_first_write_of_an_rmw_gives_the_ram_away() {
    for phase in 0..8 {
        for read in 0..=6usize {
            // LDA #2; STA $4016; LDA #$5A; STA $6000
            let start = [0xA9, 2, 0x8D, 0x16, 0x40, 0xA9, 0x5A, 0x8D, 0x00, 0x60];
            let (mut main, mut sub) = (start.to_vec(), start.to_vec());
            // The first write is in the fifth cycle of the instruction.
            main.extend(wait(9 + phase));
            main.extend([0x0E, 0x16, 0x40, 0x4C, 0x40, 0x80]); // ASL $4016; JMP $8040
            main.resize(0x40, 0xEA);
            main.extend([0x4C, 0x40, 0x80]);
            sub.extend(wait(7 + phase + read));
            sub.extend([0xAD, 0x00, 0x60, 0x85, 0x06, 0xD0, 0xFE]); // LDA $6000; STA $06
            let mut dual = cabinet(&main, &sub);
            dual.run_frame();
            dual.run_frame();
            let want = if read > 3 { 0x5A } else { 0x60 };
            let seen = dual.sub().wram()[6];
            assert_eq!(seen, want, "read in cycle {read} of 0-6, phase {phase}");
        }
    }
}

/// Reset leaves main's port as it was, so main still has the RAM until it writes
/// `$4016` again, and the cabinet boots. The hosts reset the two consoles in turn.
#[test]
fn a_reset_leaves_the_ram_with_its_owner_and_boots_again() {
    let mut dual = run_handshake();
    let ram = vec![0u8; 0x800].into_boxed_slice();
    for nes in <[_; 2]>::from(dual.split_mut()) {
        nes.bus_mut().set_vs_dual_wram(ram.clone());
        nes.reset();
    }
    let owner =
        <[_; 2]>::from(dual.split_mut()).map(|nes| nes.bus_mut().debug_peek_cpu(0x6000) == 0);
    assert_eq!(
        owner,
        [true, false],
        "0 is the RAM, the sub sees its open bus"
    );
    for _ in 0..5 {
        dual.run_frame();
    }
    let (main, sub) = dual.split_mut();
    assert_eq!(markers(main), [0x11, 0x22, 0x33, 0x44, 0x00]);
    assert_eq!(markers(sub), [0x11, 0x22, 0x33, 0x44, 0x00]);
}

/// The owner is main's port level, which every cabinet state has carried, so a
/// state from v3.7.6 loads with the right one. v3.8.0 adds the last levels with
/// their cycles.
#[test]
fn a_state_without_the_owner_takes_it_from_the_port() {
    #[rustfmt::skip]
    let idle = |out: u8| vec![
        0xA9, out, 0x8D, 0x16, 0x40, // LDA #out; STA $4016
        0xAD, 0x00, 0x60, 0x85, 0x06, // loop: LDA $6000; STA $06
        0x4C, 0x05, 0x80,
    ];
    for out in [0u8, 2] {
        let mut dual = cabinet(&idle(out), &idle(0));
        dual.run_frame();
        for nes in <[_; 2]>::from(dual.split_mut()) {
            let mut ram = nes.bus_mut().take_vs_dual_wram().unwrap();
            ram[0] = 0x5A;
            nes.bus_mut().set_vs_dual_wram(ram);
        }
        let state = dual.snapshot();
        let at = state.windows(4).rposition(|w| w == b"OUT1").unwrap();
        assert_eq!(state.len() - at, 4 + 45);
        // As v3.7.6 wrote it, and as a libretro host pads it.
        let old = state[..at].to_vec();
        let mut padded = old.clone();
        padded.resize(at + 64, 0);
        // Cut short anywhere inside the tail, it is refused, and nothing changes.
        let mut other = cabinet(&idle(out), &idle(0));
        let before = other.snapshot();
        for len in at + 1..state.len() {
            assert!(other.restore(&state[..len]).is_err(), "{} bytes", len - at);
        }
        for (from, garbage) in [(at, &b"OUT\0\0\0"[..]), (at, b"\0\0\x01"), (at, b"OUT2")] {
            let mut bad = state[..from].to_vec();
            bad.extend(garbage);
            assert!(other.restore(&bad).is_err(), "{garbage:?}");
        }
        assert!(other.snapshot() == before);
        for state in [&state, &old, &padded] {
            let mut back = cabinet(&idle(out), &idle(0));
            back.restore(state).unwrap();
            assert_eq!(back.snapshot()[..at], state[..at]);
            back.run_frame();
            let seen = [back.main().wram()[6], back.sub().wram()[6]];
            let want = if out == 2 { [0x5A, 0x60] } else { [0x60, 0x5A] };
            assert_eq!(seen, want, "main's bit 1 is {}", out >> 1);
        }
    }
}

/// `T-VS-RAM-FOLLOWUPS` (1): a damaged list of main's last port levels is refused, and
/// the running cabinet stays as it was. An entry is the cycle of a write and its level,
/// newest first, and the newest is the level main's port holds.
#[test]
fn a_damaged_owner_list_is_refused() {
    let mut dual = run_handshake();
    // Also after a reset of both consoles, which leaves the list as it is.
    for reset in [false, true] {
        if reset {
            let (main, sub) = dual.split_mut();
            main.reset();
            sub.reset();
        }
        for _ in 0..5 {
            dual.run_frame();
        }
        let state = dual.snapshot();
        let at = state.windows(4).rposition(|w| w == b"OUT1").unwrap() + 4;
        let cycle =
            |n: usize| u64::from_le_bytes(state[at + 9 * n..at + 9 * n + 8].try_into().unwrap());
        assert!(cycle(0) > cycle(1), "fixture: main wrote its port twice");
        let now = dual.main().cycle();
        assert!(cycle(0) <= now);
        let mut padded = state.clone();
        padded.resize(state.len() + 64, 0);
        for good in [&state, &padded] {
            dual.restore(good).expect("an undamaged state loads");
            assert!(dual.snapshot() == state);
        }
        let damaged = |what: &str, edit: &dyn Fn(&mut Vec<u8>)| {
            let mut bad = state.clone();
            edit(&mut bad);
            assert!(bad != state, "{what}: fixture");
            (what.to_owned(), bad)
        };
        let cases = [
            damaged("a level that is neither", &|b| b[at + 17] = 2),
            damaged("the newest level is not the port's", &|b| b[at + 8] ^= 1),
            damaged("a cycle later than the one after it", &|b| {
                b[at + 9..at + 17].copy_from_slice(&(cycle(0) + 1).to_le_bytes());
            }),
            damaged("a write that has not happened yet", &|b| {
                b[at..at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
            }),
            damaged("a write in the next cycle", &|b| {
                b[at..at + 8].copy_from_slice(&(now + 1).to_le_bytes());
            }),
            damaged("bytes after the list", &|b| b.extend([0, 0, 1])),
        ];
        for (what, bad) in cases {
            assert!(dual.restore(&bad).is_err(), "{what}");
            assert!(dual.snapshot() == state, "{what}: the cabinet moved");
        }
    }
}

/// A refused state leaves the sound that waits for the host too, which is in no
/// snapshot: when the list names a future write, and when the sub console's block is
/// rejected. Both are found after the main console has been restored.
#[test]
fn a_refused_state_leaves_the_waiting_sound() {
    let mut dual = run_handshake();
    let state = dual.snapshot();
    let at = state.windows(4).rposition(|w| w == b"OUT1").unwrap() + 4;
    let mut future = state.clone();
    future[at..at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
    // The header is 7 bytes; then main's length and block, then the sub's.
    let main_len = u32::from_le_bytes(state[7..11].try_into().unwrap()) as usize;
    let mut sub = state.clone();
    sub[11 + main_len + 4] ^= 0xFF;
    for (what, bad) in [("a future write", future), ("the sub's block", sub)] {
        let mut twin = run_handshake();
        for cabinet in [&mut dual, &mut twin] {
            cabinet.restore(&state).expect("loads");
            cabinet.run_frame();
        }
        assert!(dual.restore(&bad).is_err(), "{what}");
        let heard = dual.split_mut().0.drain_audio();
        assert!(!heard.is_empty(), "{what}: main's sound is gone");
        assert!(heard == twin.split_mut().0.drain_audio(), "{what}");
    }
    // One that loads still throws it away.
    dual.run_frame();
    dual.restore(&state).expect("loads");
    assert_eq!(dual.split_mut().0.drain_audio(), Vec::<f32>::new());
}

/// v3.8.3: each console's own state is sound, but the two stand far apart. The console
/// behind is run until it has caught up, so with a damaged number the next frame never
/// came back. A real cabinet gets there too, when a console that had jammed is reset, so
/// such a state loads, and each frame lets the other console catch up by no more than a
/// few of its own.
#[test]
fn two_consoles_far_apart_come_back_from_every_frame() {
    let mut dual = run_handshake();
    let state = dual.snapshot();
    let bus = state.windows(4).position(|w| w == b"BUS ").unwrap() + 9;
    let ppu = state.windows(4).position(|w| w == b"PPU ").unwrap() + 9;
    let cycle = dual.main().cycle();
    assert_eq!(state[bus..bus + 8], cycle.to_le_bytes(), "fixture");
    let frame = (ppu..state.len() - 8)
        .find(|&at| {
            let mut other = state.clone();
            other[at] ^= 1;
            state[at..at + 8] == dual.main().frame().to_le_bytes()
                && VsDualSystem::from_rom(&build_dual_rom()).is_ok_and(|mut d| {
                    d.restore(&other).is_ok() && d.main().frame() == dual.main().frame() ^ 1
                })
        })
        .expect("main's frame counter");
    for (what, at, value) in [
        ("cycles", bus, cycle * 8),
        ("frames", frame, dual.main().frame() + 1000),
    ] {
        let mut bad = state.clone();
        bad[at..at + 8].copy_from_slice(&value.to_le_bytes());
        dual.restore(&bad).expect(what);
        for _ in 0..3 {
            let before = dual.sub().cycle();
            dual.run_frame();
            let ran = dual.sub().cycle() - before;
            assert!(ran < 150_000 + 600, "{what}: {ran} cycles in one call");
        }
        dual.restore(&state).expect("its own");
    }
}

/// v3.8.3 (`T-DUALSYSTEM-REFUSED-LOAD-HISTORY`): a refused state leaves the timeline's
/// number too, whichever part refused it. One that loads is one jump.
#[test]
fn a_refused_state_is_no_jump_in_time() {
    let mut dual = run_handshake();
    let state = dual.snapshot();
    let mut future = state.clone();
    let at = state.windows(4).rposition(|w| w == b"OUT1").unwrap() + 4;
    future[at..at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
    let mut sub = state.clone();
    let at = state.windows(4).rposition(|w| w == b"CPU ").unwrap() + 4;
    sub[at] ^= 0xFF;
    let mut main = state.clone();
    let at = state.windows(4).position(|w| w == b"CPU ").unwrap() + 4;
    main[at] ^= 0xFF;
    let jumps = |d: &VsDualSystem| {
        (
            d.main().timeline_generation(),
            d.sub().timeline_generation(),
        )
    };
    let before = jumps(&dual);
    for (what, bad) in [("the list", &future), ("sub", &sub), ("main", &main)] {
        assert!(dual.restore(bad).is_err(), "{what}");
        assert_eq!(jumps(&dual), before, "{what}");
    }
    dual.restore_quiet(&state).expect("loads");
    assert_eq!(jumps(&dual), before, "a quiet one is none either");
    dual.restore(&state).expect("loads");
    assert_eq!(jumps(&dual), (before.0 + 1, before.1 + 1));
}

/// v3.8.3: a console that has jammed stands still, so the other gets any distance ahead.
/// That is a state the cabinet makes, and it loads.
#[test]
fn a_cabinet_with_a_jammed_console_loads() {
    for (what, main, sub) in [
        ("sub", &[0x4C, 0x00, 0x80][..], &[0x02][..]),
        ("main", &[0x02], &[0x4C, 0x00, 0x80]),
    ] {
        let mut dual = cabinet(main, sub);
        for _ in 0..10 {
            dual.run_frame();
        }
        assert!(dual.main().is_jammed() || dual.sub().is_jammed(), "{what}");
        let state = dual.snapshot();
        let mut fresh = cabinet(main, sub);
        fresh.restore(&state).expect(what);
        assert!(fresh.snapshot() == state);
        fresh.run_frame();
        // Both are reset, and the state is taken before either has run (review on #859).
        let (a, b) = dual.split_mut();
        a.reset();
        b.reset();
        let state = dual.snapshot();
        fresh.restore(&state).expect(what);
        fresh.run_frame();
    }
}

/// v3.8.3 (review on #859): a loaded cabinet has the pictures that came with the state in
/// both forms, as a single console has.
#[test]
fn a_loaded_cabinet_has_its_pictures_indices() {
    // Two vertical blanks, then colour $01 for the backdrop.
    let mut blue = vec![0x2C, 0x02, 0x20, 0x10, 0xFB, 0x2C, 0x02, 0x20, 0x10, 0xFB];
    for (value, port) in [(0x3F, 6), (0, 6), (0x01, 7), (0, 6), (0, 6)] {
        blue.extend([0xA9, value, 0x8D, port, 0x20]);
    }
    blue.extend([0x4C, 0x23, 0x80]);
    let mut dual = cabinet(&blue, &blue);
    for _ in 0..5 {
        dual.run_frame();
    }
    let state = dual.snapshot();
    let want = [dual.main(), dual.sub()].map(|n| n.index_framebuffer().to_vec());
    assert!(want.iter().all(|w| w[1000] == 0x01), "fixture");
    let mut fresh = cabinet(&blue, &blue);
    fresh.restore(&state).expect("loads");
    assert_eq!(fresh.main().index_framebuffer(), want[0]);
    assert_eq!(fresh.sub().index_framebuffer(), want[1]);
}
