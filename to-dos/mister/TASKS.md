# RustyNES MiSTer core — task board

Legend: `[ ]` open · `[~]` in progress (built on a sibling branch, gates
passing, not released) · `[x]` done

> **Summary (v3.8.3).** Rungs 0 to 5 are closed, rung 7's banking
> half is green, and rung 6 (hardware) is open: **no board has run any
> bitstream** (ADR 0043). Phase F4c is released (sibling v3.8.0); v3.8.1 to v3.8.3,
> below, fix the defects review found in it and before it, and v3.8.3 adds three boards and NSFe. What is next: v3.8.4, then the v3.9.0 freeze (M29) and
> the board session (M16). Sprint
> order: [`SPRINT_PLAN.md`](SPRINT_PLAN.md).

The verification ladder, rung by rung, is drawn in
[`IMPLEMENTATION_PLAN.md`](IMPLEMENTATION_PLAN.md#the-verification-ladder-at-v380).

## v2.5.1 — the interrupt sweep (rung 2 completes)

- [x] Implement ADR 0038's injection API behind `cosim-interrupt-inject`
- [x] **Precondition A:** structural, not benchmarked — `inject_` appears **0**
      times in the expanded default core and **17** with the feature on, measured
      with a live control. When the default build emits none of it there is no
      hot-path quantity left to measure.
- [x] **Precondition B:** AccuracyCoin **141/141** (RAM decoder) and nestest
      0-diff, verified rather than asserted, because `rustynes-core` changed.
- [x] Sweep: NMI, IRQ **and both together** at every offset across 20
      instructions — **60 injection points, 0 divergences**.
- [x] Rung-2 interrupt findings recorded in the sibling's `docs/rung1-6502.md`,
      with its cannot-verify section. (Kept there rather than in a new
      `rung2-interrupts.md`: the sweep is rung 2's interrupt half and its
      findings are inseparable from the rung-1 ROMs they were found against.)
- [x] Neither precondition failed, so the fallback to option B (waiting for rung
      4's `cpu_interrupts_v2`) was not needed.

## v2.5.2 – v2.5.8 — rung 3, the 2C02

- [x] v2.5.2 register file `$2000-$2007`, VRAM/palette bus, mirroring — **12,840 records, 0 divergences**, 8 mutations all caught; also the post-reset masking window, which the plan did not anticipate
- [x] v2.5.3 `v`/`t`/`x`/`w` and the `$2005`/`$2006` sequence — **19,813 records, 0 divergences**; bus gate 49,993/49,993; and a 3-dot delay on toggling rendering that the plan did not anticipate, adjudicated by the wiki because both implementations were self-consistent
- [x] v2.5.4 background fetch pipeline (NT/AT/pattern) — **6,247 background fetches, 0 divergences**, 8 mutations all caught. Gated on the ADDRESS BUS, not the latches. Found that the testbench presented every CPU access two dots early (a 6502 commits at phi2) — invisible to all five existing gates, which sample once per CPU cycle. nestest's window went **27,388 → 59,554 cycles**. Shift registers and fine-X are NOT here: they are diagnostic, and the pixel they feed is v2.5.5's gate
- [x] v2.5.5 background rendering into `index_framebuffer` — **all 61,440 pixels match**, 15 mutations all caught. The oracle needed NO change (the golden has existed since v2.4.1). Five NOT CAUGHT mutations indicted the STIMULUS, one of them three times over
- [x] v2.5.6 **sprite evaluation FSM** — 59,993/59,993 cycles, 9/9 behavioural mutants caught
- [x] v2.5.7 sprite rendering, priority, sprite-0 hit, overflow — every rung gate exact (zero divergences), all ten catalog mutations CAUGHT, `PPU_LEAD=2` phase fix + odd-frame skip + `cpu_ce`
- [x] v2.5.8 VBlank/NMI timing, `$2002` race, the skip's write-boundary edge — **RUNG 3 CLOSED**: four ROMs, 12/12 mutations CAUGHT, nestest 5,002,992 cycles, two structures deleted
- [x] Write the rung-3 gate/diagnostic partition **before** the rung — landed as
      the sibling's `docs/rung3-ppu.md`, not `docs/mister-ppu-rung.md` as planned
      here (it belongs beside the RTL it constrains). v2.5.3 is the proof it
      works: `ppu-state-trace` located the bug and never became a gate
- [x] On rung 3 close: re-run nestest **unbounded** and the 5 M-cycle window,
      **— the 5 M half LANDED at v2.6.7/v2.6.8** and this box stayed `[~]` for
      thirteen releases. The gate now compares **5,062,680** cycles with the
      window DERIVED from the manifest rather than written down
      (`RustyNES_MiSTer/docs/rung3-ppu.md:2414`,
      `docs/rung6-integration.md:1351`). Original note follows:
      which v2.5.0 could not reach. **Partly done at v2.5.4**: the window was
      never a CPU wall, only a missing `$2002` answer, so it moved 27,388 →
      59,554 cycles the moment the register file existed. It is now bounded by
      the two-frame golden's length — an artifact budget — so "unbounded" means
      exporting more frames, not finding a new failure

## v2.5.9 – v2.6.2 — rung 4, the 2A03

- [x] v2.5.9 **APU pulse channels + frame counter** — rung 4 OPEN: two ROMs, 9/10 mutations CAUGHT, one characterised 1-tick residual carried to v2.6.0
- [x] v2.6.0 **triangle + noise** (plus the sweep unit) — and an audit of how much
      of the APU was fitted to the oracle rather than derived from documentation
- [x] v2.6.1 **DMC, and its DMA stealing back into the CPU** — cycle-exact on the bus
- [x] v2.6.2 **frame-counter IRQ edges; blargg APU battery — rung 4 CLOSES.**
      Battery **11/11 exact**, **48 gates green, 0 failed**, catalog 56 entries, **56/56 mutations CAUGHT**.
      Six root causes (ledger 8.3-8.9), the largest being that the frame
      sequencer counted APU cycles where the documentation's step positions are
      CPU cycles — which forced every constant to be calibrated per step.
      Two of the six rules are absent from the nesdev wiki and stated in
      blargg's own `readme.txt`: the length-halt delay and the reload drop.
- [x] Run `cpu_interrupts_v2` — the independent interrupt oracle **(v2.6.15;
      ticked v2.6.19)**. All five are verdict gates in `tb/regress.sh` and all
      five pass, `blargg verdict $00` on each:

      ```
      PASS  cpuint:1-cli_latency        PASS: blargg verdict $00 (pass)
      PASS  cpuint:2-nmi_and_brk        PASS: blargg verdict $00 (pass)
      PASS  cpuint:3-nmi_and_irq        PASS: blargg verdict $00 (pass)
      PASS  cpuint:4-irq_and_dma        PASS: blargg verdict $00 (pass)
      PASS  cpuint:5-branch_delays_irq  PASS: blargg verdict $00 (pass)
      ```

      **THE TICK IS THREE RELEASES LATE, AND THAT IS THE FINDING.** This item
      read `[ ] DEFERRED — specified at v2.6.14, not started` while
      `docs/mister.md` had said since v2.6.15 that the five "are now verdict
      gates", so the two documents disagreed and each read as authoritative on
      its own. It was settled the way v2.6.19 settles this class: by RUNNING
      the ladder rather than by reading either document. That is v2.6.14's own
      lesson recurring — an unticked box cannot be told apart from work
      outstanding, work blocked elsewhere, and **work already done and never
      ticked**, and the third case is what this was, for the sixth recorded
      time in this programme.

      The specification below is kept rather than deleted, because it is the
      record of what the v2.6.14 audit established and every clause of it held:


      - The corpus is five **independent** single-purpose ROMs in
        `tests/roms/nes-test-roms/cpu_interrupts_v2/rom_singles/` —
        `1-cli_latency`, `2-nmi_and_brk`, `3-nmi_and_irq`, `4-irq_and_dma`,
        `5-branch_delays_irq` — not one combined ROM.
      - They are **mapper 0**, 32 KiB PRG + 8 KiB CHR. The combined
        `cpu_interrupts.nes` is mapper 1; the singles are not, which removes
        MMC1 as a variable and puts them on the DUT's most-verified cartridge.
      - **The oracle passes all five** (`cpu_interrupts_v2.rs`, 5/5 in 8.1 s at
        a 1500-frame budget), so a DUT gate can adjudicate — the
        `subtest_verdict.py` precedent, where an oracle that fails its own
        sub-test cannot.
      - They report through `$6000`, so they need `PRG_RAM=1` exactly as the
        blargg batteries in `regress.sh` do.

      It WAS "the sharpest open technical item in the programme"; that sentence
      is retired with the tick above. The sharpest open item is now the one
      below it -- the power-up `$4017` rewrite, which the oracle models, the
      DUT does not, and no ROM in the battery isolates.
- [x] **Carried from v2.6.2:** the power-up `$4017` rewrite (blargg's readme:
      the APU acts as if `$4017` were written with `$00` 9-12 clocks before the
      first instruction). **CLOSED at v2.6.2 and never ticked here** — ledger
      8.10 in `RustyNES_MiSTer/docs/rung4-apu.md:514` records it, and so does
      `docs/apu-oracle-vs-documentation.md:110`: `apupower041` is the only ROM
      in the set that never writes `$4017`, which is why it had been invisible
      *by construction rather than by measurement*, and `fc_count` now starts
      at 1. Found by a v2.6.21 audit, three months and eighteen releases after
      the fact. An unticked box with no reason cannot be told apart from work
      outstanding, work blocked elsewhere, and work already done — this was the
      third case, which is v2.6.14's finding in a different document.

## v2.6.3 – v2.6.4 — rung 5, NROM + AccuracyCoin

- [x] v2.6.3 NROM cartridge; the master-clock divider; first end-to-end AccuracyCoin run
  - [x] `rtl/cart/cart_nrom.sv` — written from `nesdev_wiki/NROM.xhtml`
        (public source: <https://www.nesdev.org/wiki/NROM>),
        instantiated beneath the existing gates and cross-checked per access
        rather than trusted. Runtime write port, not `$readmemh`: on MiSTer the
        image arrives from `hps_io` at runtime, so the port that ships is the
        port that is tested
  - [x] `rtl/wram.sv` — 2 KiB and the `$0000-$1FFF` decode. **50 gates green**,
        5 mutations CAUGHT. Its mirroring was invisible to the entire prior
        corpus: all 48 ROMs stay inside `$0000-$07FF`, so three mirror-only
        mutations came back **NOT CAUGHT** against `blargg03`'s 893,410 cycles
        and CAUGHT against the new `wrammirror044`. A stimulus NOT CAUGHT — the
        fourth distinct meaning that verdict has had here
  - [x] The harness's own memory model was wrong first: it wrote `mem[addr]`
        unmirrored, so a correctly-mirrored RAM would have been reported as the
        defect. Fixed before the RTL was trusted
  - [x] `rtl/cpu_bus.sv` — the address decode, read mux and open-bus latch.
        **The flat 64 KiB array no longer answers the CPU**; the RTL bus does,
        and the harness's array survives only as a model scoped to the windows
        it can independently speak for. The testbench's hardcoded `$40` for a
        `$4016` read is now DERIVED from the latch
  - [x] `rtl/controller.sv` — the standard pad's shift register. `cpu_bus`
        first returned a bare 0 in D0, which is not a model of "no controller"
        but a model of nothing, and diverged from the oracle on the NINTH read
  - [x] **Found the ORACLE wrong, not the DUT** — NROM provides PRG-RAM at
        `$6000-$7FFF` where the board has none. Recorded in
        `docs/accuracy-ledger.md` with the wiki citation and the games the wiki
        names as breaking on it. First time the ladder has caught the oracle;
        risk 6 in the v2.5.0 plan
  - [x] `rtl/dma.sv` — the documented four-phase DMC sequence, load-bearing.
        The byte comes off `cpu_bus` at the DMA's own address, so a DMC fetch is
        a real bus cycle by a **second requester**. Two ordering defects found
        by side-by-side comparison, in opposite directions: the load delay one
        cycle late (non-blocking assignment), then one cycle early (a `$4015`
        write landing on an APU phase edge must be armed AND decremented by it)
  - [x] `rtl/controller.sv` — and the address mux placed at the CONSOLE level,
        not inside the read mux, so the memories see the DMA's address
  - [x] **Prediction recorded as WRONG.** The previous step predicted in writing
        that two inert open-bus mutations would flip to CAUGHT once DMA drove
        the bus. They did not, and a third joined them. The cause is stimulus:
        no ROM in the corpus both runs DMC fetches and reads open bus
  - [x] **The decoder closes at 256 of 256** with the five `SH`-group stores
        (`SHA` `$93`/`$9F`, `TAS` `$9B`, `SHY` `$9C`, `SHX` `$9E`). Address
        mangling in the store path, not arithmetic: `reg & (base_high + 1)`
        stored, and on a page cross the address's high byte becomes
        `addr_high & reg`
  - [x] **blargg's `instr_test-v5` battery is a standing gate — rung 1's first
        INDEPENDENT oracle.** Sixteen third-party ROMs, ~2.68 M cycles each,
        **16 of 16 exact**; the suite goes 50 → **66 gates**. Three defects the
        self-written corpus had missed, none of them in the opcodes the battery
        was run to validate: `RRA`'s ADC stage taking the pre-instruction carry
        (bus trace IDENTICAL — only the accumulator differed, by one, nine
        cycles later), the indirect RMW forms addressing the indexed target
        during their pointer fetch, and the PPU I/O-bus latch never decaying
  - [x] **PPU open-bus decay**, and the constant disclosed as fitted. Mechanism
        and grouping are documented facts; the deadline is not. **Swept
        against the full suite**: 30 ms (the documented bound) fails 9 gates,
        100 ms fails 3, 300 ms fails 1, and 558.7 ms is the first that fails
        none. The binding constraint is `10-branches`'s longest inter-refresh
        gap, 2,810,091 dots — predicted and then tested at 2,809,000 (52
        divergences) vs 2,811,000 (exact). **Documentation and corpus are
        incompatible by ~17x**, with no independent oracle to adjudicate: risk 6
        arriving as a measurement. The constant stays the oracle's, labelled
        fitted, in a `localparam`
        **Superseded in v3.7.4 (AM-3, sibling #87):** both cores moved the
        decay to the maintainer's MD-3 default, about 21.46 ms (38,400 CPU
        cycles, the cold 2C02G `ppudecay` reading), so the fitted 558.7 ms
        and its circular "at least 523 ms" rationale are retired; the
        oracle exposes the value as a hardware option (#715). The 32 stems
        the shorter decay moved were re-exported at the wave 4 pin.
  - [x] A purpose-built decay stimulus, to close the three mutations that are
        inert **on this ROM** (which timer gates which bits, and where the
        deadline sits inside a 1.27 s gap). Named as a step, not a silence — and
        note it would confirm this core matches 600 ms, not what hardware does.
        **Done at v2.9.5, ticked at v3.1.0 (RTL-5):** `ppudecay075` (mkrom
        program 75) catches all three mutations, 22,829 / 22,829 / 71,428
        cycles (sibling `docs/rung3-ppu.md`, "v2.9.5: the purpose-built ROM
        exists"). The box stayed open for four releases after its work landed,
        which is why v3.1.0 planned it again
  - [x] **`rtl/nes_top.sv` assembles the console** and carries **not one
        observation port** — everything the gates read is reached
        hierarchically from the co-simulation wrapper, which is legal in
        simulation and impossible in synthesis (ADR 0037). It lints clean
        standalone, which is the unit Quartus compiles; the wrapper is never in
        `files.qip`
  - [x] **The clock divider lands — `nes_top` takes ONE 21.477272 MHz master
        clock** and derives `ce`, `ppu_ce` and `ppu_access` itself. Built in the
        oracle's v2.0.0 "Timebase" shape: two independent accumulators in
        master-clock units, never reset to one another, because a modulo-`CPU_DIV`
        phase counter looks right on NTSC and **cannot express PAL at all**
        (16/5 = 3.2 dots per CPU cycle). Retargeting is a parameter change.
        `ACCESS_MC` and `PPU_OFFSET` are derived from the oracle's read/write
        split, not swept; `LEAD_CPU_CYCLES` is measured. Five testbench phase
        knobs retired — they existed to FIND this phase and the answer is now
        compiled into the core
  - [x] **Four enables that were never enabling.** The old testbench tied `ce`
        high and pulsed `clk` once per CPU cycle, so the clock did the gating
        the enable was for and **any ungated `always_ff` was correct only by
        accident**. Under a real master clock each fires twelve times: the PPU
        register block (found v2.5.7), the open-bus decay reload, the DMC's DMA
        acknowledge (`dmc_cur_addr` advanced by TWELVE per sample — 324,182 of
        357,360 cycles diverged), and the frame-counter IRQ set points
        (`fc_irq_line` rose 11 master clocks early, so the IRQ was taken one
        instruction sooner; `blargg08` caught it). **66 of 66 green**
  - [x] A compensating fix was found AND REJECTED: delaying `apu_irq_n` by one
        `ce` also gave 66 of 66, and is indistinguishable from the real fix by
        gate result. `cpu6502.sv` already implements the oracle's
        second-to-last-cycle recognition, correctly gated, so a second delay
        would have cancelled an APU-side error. Looking for the cause after the
        fix worked is what separated them
  - [x] First end-to-end AccuracyCoin run — **it completes**, the full
        17,868,316 cycles, where it previously halted early. Reaching it cost
        **two false passes before a real one**: the first reported RAM 2048/2048
        and pixels 0/61440 identical, both true and worthless, because
        AccuracyCoin idles on its title screen until START is pressed.
        `fb_diff.py` REFUSED the framebuffer half ("2 distinct values, need 8");
        the RAM half had no such guard. With START pressed, 208 of 2048 bytes
        change, and the golden manifest now records `press_start` so the two
        runs can never again be described identically
  - [x] The status vector exists and is comparable. `accuracycoin_status`
        (oracle side) decodes a work-RAM dump against the 146-entry catalog and
        diffs two of them **entry for entry**, including `Skipped` and
        `NotRun`, naming disagreements by test rather than by address. It
        refuses an all-`NotRun` vector — the case that looks like success to a
        naive comparison. **First measurement: 137 of 146 agree, 9 differ**. The
        reading that six of those "shared one failure code" and so shared a
        cause is **retracted** (v2.6.4): `TEST_Fail` reports
        `(ErrorCode << 2) | 2` and the runner sets `ErrorCode` to 1 before every
        routine, so a code is an index WITHIN one routine and two entries
        sharing it share nothing. Producing the vector is v2.6.3; matching it is
        v2.6.4
- [x] status vector identical **entry-for-entry**, including `Skipped` and
      `NotRun` — **rung 5 CLOSES at v2.6.5**. State a floor, not a target
  - [x] All four remaining disagreements closed (`Dummy write cycles`,
        `Open Bus`, `Interrupt flag latency`, `NMI Overlap BRK`). Every rule that
        closed the last three is stated by AccuracyCoin's own source and two of
        them by no nesdev page. Three sub-test ROMs are standing **verdict**
        gates; suite 69 → **72 green, 0 failed**
  - [x] **The acceptance wording needed one more clause.** It was met with **58
        of 146 entries `NotRun` on BOTH sides** — the 600-frame window reaches
        the CPU catalog and asks nothing about the APU, PPU, sprite-evaluation
        or PPU-misc suites. Measured: **4500 frames executes all 146**
        (134,012,761 cycles). `accuracycoin_status` now prints coverage on every
        comparison and **refuses** when any entry is unrun on both sides
  - [x] The wide-window comparison itself. Its first run found a real RTL defect
        at cycle 20,636,325 (`ppu_sel` following the halted CPU on a cycle the
        DMA owned — ledger 3.12), fixed; the full-catalog agreement is the
        measurement that decides whether the rung closes
  - [x] **v2.6.5 closes it.** `146 of 146 entries executed on both sides`, none
        `NotRun`, vector **IDENTICAL entry for entry**. Five PPU defects closed
        the last six entries (ledger 3.37-3.43): the reload and shift clock
        needing SEPARATE gates, the sprite X counters not gated on rendering,
        the octal latch holding across the read dot, the `$2006` second-write
        `v <- t` copy being DELAYED as the wiki states, and the pre-render line
        CLEARING secondary OAM. Suite 72 → **87 green, 0 failed**. A two-dot
        CPU/PPU alignment diagnosis is **retracted** — at the committed
        alignment the consoles run identical pc/addr/access for 1,695,131
        cycles, and a two-dot shift takes the differing share 5.13% → 66.80%

## v2.6.6 – v2.6.7 — rung 6, MiSTer integration and hardware

> **Re-scoped, and recorded rather than done silently.** This block was
> v2.6.5 – v2.6.6. Rung 5 did not close at v2.6.4, so under the ladder rule —
> a rung may not start until the one below is green — v2.6.5 was spent closing
> it and rung 6 moved down one slot. Rung 5 closed at v2.6.5; rung 6 opens at
> v2.6.6.

- [x] v2.6.6 `sys/` verbatim; `emu` module; `hps_io`; `CE_PIXEL` video; `CONF_STR`
      OSD; `VIDEO_ARX/ARY` at **8:7, set deliberately**; `files.qip`, `.sdc`,
      `clean.bat`; **Quartus timing closure**; first `.rbf` — **all delivered at
      v2.6.6**: `sys/` 57 files with 0 content differences at `3ea1134c`, 0
      errors, timing closed, warnings 111 -> 3. **Ticked at v2.6.14**, having sat
      unticked for eight releases while its own release notes described it as
      done.
- [ ] hardware bring-up: DE10-Nano + SDRAM add-on, SuperStation One, **one
      `.rbf` boots both**; on-device AccuracyCoin — **rung 6 closes**.
      **BLOCKED — no board**, confirmed each release by checking the USB bus,
      serial devices, removable block devices and mounts rather than assumed.
      **The version number is struck**: this said "v2.6.7", and v2.6.7 shipped
      "Detent" instead. Seven releases have now passed the slot, so naming one
      is a prediction rather than a plan. **Unblocks on hardware.**
- [ ] **The `$2006` copy delay, measured on a board** (v3.1.0, sibling ledger
      3.50). Since v3.1.0 the core delays the `v <- t` copy 3 dots when the
      second write lands in a rendering line's background-fetch window and 1
      dot elsewhere, because the oracle does; NESdev documents a constant "1 to
      1.5 dots". On the board: run the sibling's `ppu2006pipe080` stimulus (mkrom
      program 80) and compare the picture, or a logic-analyser capture of the
      PPU address pins, against the core's fetch trace. If they differ, fix the
      oracle first and move the pin. **BLOCKED — no board**, with the bring-up
      above.

## Rung 7 — memory and mappers

**The banking is DONE (v2.6.9). The earlier note in this section said rung 7 had
slipped because rung 6 is blocked on absent hardware, and that was HALF WRONG —
corrected here rather than quietly rewritten.**

Rung 7 has two parts and only one of them ever depended on a board:

| part | needs hardware? | why |
|---|---|---|
| the mapper logic | **no** | pure logic, verifiable against the oracle exactly as rungs 1-5 were |
| the SDRAM controller | **yes** | its acceptance is read/write timing against a real part |

Treating them as one item deferred five boards' worth of verifiable work behind
a blocker that never applied to it. The lesson generalises: **before recording
something as blocked, check the blocker applies to the WHOLE item.**

- [x] **UxROM (2), CNROM (3), AxROM (7), MMC1 (1), MMC3 (4)** — one runtime-
      selected `rtl/cart/cart.sv`, written from the vendored wiki; all five
      match the oracle on every cycle and every checkpoint. See
      `RustyNES_MiSTer/docs/rung7-mappers.md`
- [x] SDRAM controller from spec (ADR first) — **delivered at v2.6.13**
      (ADR 0039 first, as required): controller, behavioural part model,
      four-port arbiter and console bridge, written from the AS4C32M16SB-7
      datasheet revision 1.4 with no third-party controller read.

      **Its stated precondition was not followed, and that is the finding.**
      This line said *"after a board exists"*, and the table above justifies it:
      the SDRAM controller "needs hardware" because "its acceptance is read/write
      timing against a real part". v2.6.13 accepted it against a **behavioural
      model written from the same datasheet**, checking tRCD, tRP, tRAS, tRC,
      tRFC, tRRD, tMRD and tWR and refusing a clock period the part cannot meet
      — then ran the whole console against it, 142 of 142 gates. That is a
      weaker claim than silicon and a real one, and the table did not anticipate
      it.

      **This is the lesson two paragraphs above, repeating one row below where
      it is written**: before recording something as blocked, check the blocker
      applies to the whole item. It applied to *hardware acceptance*, not to
      building the controller or to verifying it against a documented part.
- [x] **DONE v3.0.1 — and it found a DUT defect first.** The sibling's
      `mapper4mmc3oddskip080` (`tb/roms/mkmapper.py mmc3oddskip`) turns
      rendering off at vblank and on near the pre-render line's end with a
      latch-0 IRQ armed; the oracle's trace counts 3 of 100 frames that reach
      the exception. Before it could gate the exception it showed the rule
      itself was gated on the live `rendering` at dots 1-2, so a `$2001` write
      taking effect at dot 2 got the rule; fixed to "was dot 1 rendering"
      (sibling ledger 3.49). The exception's mutant is CAUGHT on the new
      `IRQ_RISE` surface (`tb/irq_rise_diff.py`): the bus alone cannot see a
      one-cycle /IRQ shift. Two predictions below were wrong: the window is
      dots 333-336, not 337-339 (rendering takes effect a few dots after the
      write, and a write in 337-339 usually lands too late for the skip), and
      the bitstream DOES change, because the rule's fix is RTL. The original
      item follows.
- [x] **Does a `$2006` `v <- t` copy on a `v_pipeline` load dot match the
      oracle?** Yes since v3.1.0: a generated ROM lands the copy on every dot of a
      rendering line, and all 331,838 background fetches agree (RTL-1). As it was (raised by agy on sibling #28, left UNSURE by the v3.0.1
      sweep). The ordering is confirmed: the copy commits before the pipeline
      in the same dot, so the pipeline's value wins on a load dot, and that
      precedence predates `v_pipeline`. Whether it diverges from the oracle is
      unmeasured; settling it needs a stimulus that lands the copy on dot 257
      or on an increment dot, compared per cycle (fetch or bus gate).
- [x] **A stimulus for the odd-frame exception to the dot-0 A12 rule**
      (T-MMC3-BG-A12; raised by Copilot on sibling #53, 2026-10-06). The
      RTL's exception for scanline 0 after an odd frame's skip is
      **stimulus-blind**, not inert. blargg's `4-scanline_timing`
      synchronises to an even frame, so mutating the exception is NOT CAUGHT.
      On this core it can change an MMC3 clock only when rendering is
      switched on during dots 337-339 of the pre-render line: otherwise the
      second prefetched tile holds A12 high through dot 336, leaving four low
      dots, where the filter needs three M2 edges (the derivation is the
      comment above `mmc3_a12` in `rtl/ppu2c02.sv`). The gate: a cycle-timed
      `$2001` write landing in those dots on an odd frame with the background
      at `$1000` and the MMC3 IRQ armed, compared per cycle against the
      oracle, with the exception's mutant CAUGHT. No effect on the shipped
      bitstream; the exception follows the documented tick.
- [ ] The remaining ~185 mapper families (191 in the emulator at v3.0.0, six in the core), as needed
      *(2026-12-20: 265 families in the emulator at v3.8.0; 36 iNES mapper
      numbers plus the FDS in the released v3.7.5 core, the sibling README's
      table. Phases F1-F4 widened the core past the six; parity is M30.)*
      **DEFERRED — out of the approved scope**, which is the top six families
      and is now complete. Not a backlog item; a decision recorded in the
      programme plan.

## v2.6.21 — the AccuracyCoin corpus re-sync, DONE (and it was half-done for a day)

- [x] Re-sync the vendored AccuracyCoin corpus from `9bc42d1e` to upstream
      `46199ae4` (2026-09-18). **LANDED in oracle PR #528**, one release after
      this entry deferred it.

      **And the re-sync WAS half-done, in exactly the way this entry warned
      about — found at v2.6.22 by a gate that did not exist when it landed.**
      #528 moved the vendored ROM and rebuilt the two recorded sub-test ROMs,
      and it did **not** re-export the sibling's goldens. Three of them —
      `AccuracyCoin`, `advanced-sprite-eval-misaligned-oam2-address`,
      `advanced-sprite-eval-frozen-oam2-increment` — went on recording a
      `rom_sha256` for a ROM no longer in the tree, and for the first the source
      path they named (`~/.cache/rustynes-cosim/oracle-v2.6.18/...`) had been
      deleted outright.

      **Every gate stayed green throughout, correctly.** The prediction below
      that it "changes no verdict" holds, and v2.6.22 measured it rather than
      quoting it: at 4500 frames the new ROM's vector is identical entry for
      entry to the old golden's, and the RAM difference is **three bytes per
      golden, all outside the catalog** — zero-page scratch and stack, `+2`
      each, consistent with upstream's two-byte `INC <ErrorCode` insertion. In
      `frozen-oam2-increment` one of the three is `$0010`, which the assembly
      calls `ErrorCode`, going `$03 -> $04`: the fix itself.

      So the goldens were not wrong. They were **unattributable** — a later
      difference could not have been told apart from the corpus change. That is
      the quieter failure, and nothing in the repository could see it, because
      `rom_sha256` was written into every manifest and compared to nothing.
      `tb/check_golden_provenance.py` (rung 0 of `regress.sh`) now compares it
      and fails closed. All three goldens are re-exported and their gates re-run.

      **The lesson is the one this entry already contained and could not
      enforce.** "All or nothing" was the right call; what was missing was an
      instrument that could tell which of the two had happened.

      Original reasoning, kept because every clause of it held:
      **DEFERRED — it is a release, not an item, and a HALF-done re-sync is
      worse than none.** The upstream commit is the `INC <ErrorCode` fix this
      project reported as issue #66, accepted and closed six seconds after the
      push. It changes **165 bytes** of the ROM, so every one of the 33 sub-test
      ROMs rebuilds, every sibling AccuracyCoin golden re-exports, and both
      sides re-verify. A corpus with some ROMs at `9bc42d1e` and some at
      `46199ae4` is precisely the mixed-provenance state this project treats as
      evidence-destroying, so it is all or nothing.
      **It changes no verdict**: the fix affects only the failure-code decoding
      of `TEST_FrozenOAM2Inc`, a routine both consoles pass, so the value is
      hygiene and a current corpus to cite at submission — not accuracy.

      **What v2.6.21 DID land, because it is the part that was dangerous:**
      `scripts/accuracycoin-build/derive_indices.py`, which reads `TableTable`
      and each suite's own `table` lines out of the assembly and validates
      itself against two independently recorded answers before reporting any
      others. It exists because `build_sub_test_rom.py`'s hand-written suite map
      was **wrong from index 14 onward** — it listed twenty suites with
      `PowerOnState` at 14, and upstream has twenty-two with `CPUBehavior2` at
      14 and `PPUMisc` at 19. A rebuild driven by that map enters the wrong
      suite and writes a plausible byte for a test nobody asked for, which looks
      exactly like a result. Of its four recorded targets three were right and
      `Implied Dummy Reads: suite=19` was not (it is suite **14**; 19/1 is
      `Address $2004 behavior`). Also measured: the upstream toolchain
      reproduces upstream's committed `.nes` **byte-identically** under
      `wine nesasm.exe`, which is the control that makes any future rebuild
      trustworthy, and 18 of the 33 sub-tests now resolve to a validated
      (suite, test) pair from the sibling's own registration list. The other 15
      are unregistered in `regress.sh` and therefore have no recorded address to
      resolve through — named here rather than guessed.

## v3.x — the contribution package

*Was v2.7.0; re-targeted to v3.0.0 by [ADR 0041](../../docs/adr/0041-hardware-release-is-v3.0.0.md) on 2026-09-22, then to v3.x, the hardware-verification release, by [ADR 0043](../../docs/adr/0043-v3-is-the-api-major-and-a-release-candidate-core.md) on 2026-09-29. v3.0.0 (2026-10-06) shipped a release-candidate core, not a hardware-verified one.*

- [ ] Requirements checklist green (`contribution-checklist.md`)
      **BLOCKED — on the submission itself; the HARDWARE blocker has cleared.**
      A SuperStation One is in hand as of v2.6.21, so box 19 is actionable for
      the first time. **The tally quoted here was stale by two**: it said 19
      ticked / 11 unticked from the v2.6.14 audit, and the live list is
      **21 ticked / 11 unticked** — `.srf` ticked at v2.6.19 and the release
      artifact at v2.6.15. Re-measure it rather than quoting this line; every
      unticked box carries a named verdict and a gate
      (`contribution_checklist_audit.rs`) keeps it that way.
- [x] A release `.rbf` — **since v2.6.7**, produced by `scripts/release-rbf.sh`,
      which refuses a compile with errors or negative slack at any corner.
      **Since v2.6.15 it carries two names:** `releases/RustyNES_YYYYMMDD.rbf`
      is committed to the sibling's `releases/` (the date form is the only one
      `Distribution_MiSTer`'s builder and the `Main_MiSTer` core menu accept,
      measured against `Main_MiSTer/file_io.cpp` rather than the wiki's
      paraphrase), and both repositories' GitHub releases carry the same bytes
      version-named, `RustyNES_MiSTer-vX.Y.Z.rbf` (plus `-lite.rbf` from
      v3.4.0). From v2.6.15 to v3.4.0 the releases carried both names; on
      2026-10-18 the maintainer had the duplicates deleted and then every
      remaining datecoded asset renamed to the version form, with the release
      notes rewritten to match. Through v2.6.14 the version-named file was
      the one committed, a divergence from MiSTer's date convention that
      v2.6.15 closed (the sibling's `docs/bitstream-release.md`).
- [x] Unique Home folder chosen — **since v2.6.7**, resolved against
      `Main_MiSTer`'s own parser rather than an example: `CONF_STR`'s opening
      `"RustyNES;;"` gives `/media/fat/games/RustyNES`, and it is unique because
      the incumbent core's internal name is `NES`.
- [ ] Email `newcores@misterfpga.org`
      **BLOCKED — the submission is the v3.x hardware-verification release by definition**, and sending it
      before the quality bar closes is what the checklist exists to prevent.
- [ ] **Decide deliberately** whether to transfer the repository to MiSTer-devel —
      acceptance means the repo moves, and that is one-way
      **BLOCKED — on being accepted**, and then a maintainer decision rather
      than a task.

## v3.4.2 — carried from the v3.4.1 reviews

- [x] **`T-MISTER-SS-ABANDON-STATES`: make the save engine's cartridge-change
      comment true, and abandon before the first save word.** `rtl/savestate.sv`'s
      abandonment block says it abandons "in any state that is not waiting on
      the DDR mover", but the condition lists only `E_FREEZE`, `E_CHAIN_OUT`,
      `E_MEM_OUT`, `E_CHAIN_IN`, `E_MEM_IN` and `E_SETTLE` (Antigravity on
      sibling PR #67). Read against the RTL, the four states left out are not a
      shipping defect: a load in `E_HDR_RD` / `E_GET` reaches a listed state, a
      header refusal or its end within a few cycles, and `E_IDLE` empties the
      rewind ring for as long as `cart_change` is high (the whole download);
      `E_HDR_WR` completes a save whose every word was read before the change;
      and `E_PUT` sends word 0, after which the slot really is damaged and the
      `zap` that follows is right. Two changes remain worth making: correct the
      comment to name the states and why the rest are safe, and add `E_PUT`
      with `widx == 0` (straight after `E_FREEZE`) to the list, so a change that
      arrives before any word is sent keeps the slot's previous state instead
      of emptying it. Not done in v3.4.1: any `rtl/` edit, a comment included,
      makes `release-rbf.sh` refuse the already-compiled bitstreams. Gate:
      `ss-engine-gate` gains a case 9d (cart change on the first `E_PUT`: the
      slot's previous state still loads), with its mutant caught.
      **DONE v3.5.0** (sibling `0605802`): the comment names the listed
      states and why each other one is safe; `E_PUT` with `widx == 0` now
      withdraws that edge's write start and word and ends as an `E_FREEZE`
      abandonment does. Case 9d failed against the v3.4.1 engine first
      ("a save abandoned before word 0 wrote to the DDR") and passes now;
      its first version missed mutant R10b (the gate stopped logging the DDR
      at `done`, before the mover wrote the armed word), so 9d logs until
      the next request and R10 / R10b are both CAUGHT.
- [x] **`T-MISTER-RTL-MUTANT-RUNS`: run the RTL mutation table as targets.**
      Every row of the mutation table in the sibling's `docs/ddr3-savestates.md`
      (R1 onward; v3.4.1 added R8 and R9) is an RTL edit applied by hand, its
      result recorded in prose. Only `--break-rotate`, a testbench-side
      mutation, has a Makefile run (CodeRabbit on sibling PR #67). Build each
      mutant from a patched copy of the RTL in a scratch directory, run the
      gate it names, and fail when the mutant survives, so the table is
      re-measured rather than remembered. Gate: `make -C tb mutants` runs every
      row and prints exactly one result per row, naming the mutant (CAUGHT,
      NOT CAUGHT or BUILD-FAILED); it exits non-zero on any NOT CAUGHT and on
      any patch, build or gate-execution error, reporting BUILD-FAILED (a
      mutant that does not compile proves nothing) apart from the others.
      **DONE v3.5.0** (sibling `0605802`): `tb/run_mutants.py` over
      `tb/ss_mutations.json` (a fresh copy of the tree per mutant, the
      `find` text required exactly once, a build-only step so a mutant that
      does not build is BUILD-FAILED, every gate first PASS unmutated).
      Measured: 13 rows, R1 to R10 with R1a, R9d and R10b, all CAUGHT on
      their expected lines.

## v3.8.3 "Straightedge" — saves again, and the features that had no release

The plan is the oracle's `to-dos/plans/v3.8.3-plan.md`, sprint S3; the audit's findings, one row
each, are in the sibling's `docs/audit-v3.8.3.md`. No board has run it.

- [x] **S3.1 to S3.3** (sibling #112): saves that could be lost, loads that meet a save, every
      memory clear for a new game; `T-MISTER-FDS-MENU-SIDES`, `T-MISTER-OSD-REFUSAL-MESSAGES`,
      `T-MISTER-DIVIDERS`.
- [x] **The gates that measured nothing** (sibling #114).
- [x] **S3.4, S3.5 in part** (sibling #115): NSFe and NSF2 (`T-MISTER-NSFE-NSF2`), mappers 67,
      75 and 151 (`T-MISTER-VS-BOARDS`).
- [x] **The oracle's epoch 16** (sibling #115): two `$2007` accesses in a row, `$4083` bit 7, and
      two board rules.
- [x] **S3.6**, the re-pin at the oracle's release commit, both ladders (424/0/2 and 531/0/8), the
      seeds (1 off the die, 8 on it) and the pair, each build compiled twice to the same bytes.
- [ ] All 683 mutant rows in one run. For v3.8.3 the new and changed ones were run.
- [ ] Planned for v3.8.4: `T-MISTER-VS-DUAL`, `T-MISTER-VS-GUN`, `T-MISTER-VS-PROTECTION`,
      `T-MISTER-OFFDIE-PD-DMA`, `T-MISTER-MMC5-SAVE`, `T-MISTER-LOAD-FOLLOWUPS`,
      `T-MISTER-BENCH-ZERO-COUNTS`, `T-MISTER-FDS-WRITE-CORNERS` and `T-MISTER-SYNC-COLUMN`.

## v3.8.2 "Fairlead" — saves, resets and loads

The plan is the oracle's `to-dos/plans/v3.8.2-plan.md`, sprints S6, S7 and S8.3; its
"Outcome" table and the tickets' rows in `to-dos/ROADMAP.md` have the detail. No board
has run it.

- [x] **Resets, saves, loads and files that meet** (S6.1 to S6.5, S6.7 to S6.10;
      sibling #106): the Reset waits for the save engine, the console waits for its
      battery save, a short file is refused, the disk save has limits.
- [x] **The carried defects and the test bench** (S6.6, S6.11 to S6.17, S6.19 and
      S8.3; sibling #107): memory cleared at every load, the console's Reset button,
      mapper 1 submapper 7, the older headers' RAM at `$6000`; ladders 406 / 0 / 4 and
      504 / 0 / 9 at its head, 558 mutants in the tables, not all of them run there.
- [x] **The oracle's epoch 15** (on the re-pin's branch): the VRC4's RAM switch, the
      EEPROM saves without a battery bit and the 5B's start state followed; the sprite at
      x = 255 had been right. A mapper 206 game with four screens needs its header bit.
- [x] **S7**, at the oracle's release commit `d26bd97e` (2026-12-28): 345 stems,
      1,613 artifacts by `VERIFY=1`, two moved and six new; ladders 412 / 0 / 2 and
      510 / 0 / 7; 550 mutant rows in 17 tables, all caught; seed 10 on the die and 8 off
      it, each compiled three times to the same bytes. Released, with the pair on both
      repositories' releases and the four downloads checked by hash.
- [ ] **New features** (NSFe and NSF2, the Vs. boards, gun and protection, the EPSM, the
      hazard check through the RTL): moved to a later release (maintainer, 2026-12-26):
      v3.8.3 has NSFe, NSF2 and three boards, v3.8.4 is to have the rest of the Vs. System; the EPSM
      has no release.
- [x] Left from S6.18, and done in v3.8.3: `T-MISTER-FDS-MENU-SIDES`,
      `T-MISTER-OSD-REFUSAL-MESSAGES`, `T-MISTER-DIVIDERS`. `T-MISTER-SYNC-COLUMN` is open.

## v3.8.1 "Whetstone" — the remediation release (2026-12-23)

The plan is the oracle's `to-dos/plans/v3.8.1-plan.md`, sprints S1 to S3; each
ticket's row in `to-dos/ROADMAP.md` names its change. No board has run it.

- [x] **The Disk System drive's three same-cycle races** (sibling #97,
      `T-MISTER-FDS-SAME-CYCLE-RACES`), red first, no stem moved.
- [x] **The other RTL defects of #95's review** (sibling #98): the band-limited
      remainder, the BIOS load during a tune, the MMC5 tune reads, the bank index,
      header byte 0, the PPU's warm-reset hold, the Zapper's line 0 and the Vs.
      System OSD page. The 2C05's open bus was measured and left alone.
- [x] **The test bench** (sibling #101): the NSF call gate, rows N12, N13 and S50,
      the VRC7 pulse check, `cpu_main.cpp` against the RTL, `run_mutants.py`, and
      two documents that contradicted the code.
- [x] **The review gate** (sibling #100, `T-AGY-SIBLING-GATE`): status and merge
      script live, a required check since 2026-12-23. A blocking finding turned it
      red on sibling #107 (2026-12-26).
- [x] **Both bitstreams rebuilt**: seed 1 for both builds, two identical compiles
      of each; ladders 399 / 0 / 4 and 497 / 0 / 9 (13 gates of each run apart),
      456 mutants caught.
- [x] **The sibling's release** (2026-12-23, sibling #105): the pin to the oracle's
      release commit, the tag and the uploads (`T-MISTER-V381-REPIN`).

## v3.8.0 "Slipstream" — Phase F4c (released 2026-12-21)

The plan is the oracle's `to-dos/plans/v3.8.0-plan.md`, and each ticket's row in
`to-dos/ROADMAP.md` has the evidence. "Built" meant on a sibling branch with its
gates passing; everything below marked released shipped in the sibling's v3.8.0
(2026-12-21). None has run on hardware.

- [x] **E1**, room in the FPGA (sibling #93, merged): the nametable RAM in
      M10K, a Fitter seed pin per build, and a seed study that closes both
      builds at six of eight seeds (`T-MISTER-VRAM-M10K`,
      `T-MISTER-FITTER-PRESSURE`).
- [x] **Disk System saves** (sibling PR #94): released in v3.8.0 (`T-MISTER-FDS-SAVE`,
      `T-MISTER-FDS-RAW-STREAM`).
- [x] **Four-screen cartridges** on mappers 4, 119 and 206: released in v3.8.0
      (`T-MISTER-FOUR-SCREEN`).
- [x] **The VRC7's FM sound** (off-die): released in v3.8.0 (`T-MISTER-VRC7-OPLL`).
- [x] **FB-15, the Vs. UniSystem**: released in v3.8.0 (`T-MISTER-VS`).
- [x] **FB-14, NSF playback**: released in v3.8.0 (`T-MISTER-NSF`).
- [x] **FB-17, the band-limited output option**: released in v3.8.0
      (`T-MISTER-BAND-LIMITED`).
- [x] **The power-on frame** (`T-PPU-POWER-ON-PARITY`): released in v3.8.0,
      with the oracle's half.
- [x] **What Reset leaves the PPU**: released in v3.8.0. The CPU and APU half,
      `T-MISTER-WARM-RESET-CPU`, came with v3.8.2.
- [x] **Stale mutation rows**: twelve that tested nothing are aimed at today's
      code and caught, and a stale row now fails. Measured in v3.8.1 (plan S2.8):
      that closes `T-MISTER-REGION-P22` and `T-MISTER-SS-MUTANT-FINDS`, and not
      `T-MISTER-APU-MUTANT-MISSES`, which v3.8.2 closed.
- [x] **`T-MISTER-KI1-WRITEBACK-FINISH`**: closed, would do harm (maintainer,
      2026-12-20); see the next section.
- [x] **Integration**: sibling #95, pin `97e09d90`, goldens, both ladders
      (496/0/9, 398/0/4), the seed sweep and the bitstream pair; released
      2026-12-21 with both files on both releases.

## v3.7.5 "Sideband" — a version sync, no EPSM

The oracle's v3.7.5 adds the EPSM, which the core does not have. No `rtl/`
change and no new bitstreams.

- [x] **Early `VERIFY=1`** against oracle `f38abda0` (every emulator change of
      v3.7.5 that could reach a non-EPSM stem): 305 stems / 1,414 artifacts,
      all identical.
- [x] **Re-pin** to the oracle's v3.7.5 release commit, `VERIFY=1` again, and
      release with v3.7.4's seed-11 pair under v3.7.5 names. The sibling's
      README, CHANGELOG and release notes say it has no EPSM. Done in sibling
      #92 (2026-12-18): 305 stems / 1,414 artifacts, all identical.
- [ ] **`T-MISTER-EPSM`**: the YMF288 in the FPGA. Unscheduled: the fitter
      margin was thin (`T-MISTER-FITTER-PRESSURE`) and the comparable VRC7 FM
      was itself deferred; both have changed for v3.8.0 (above).

## v3.7.4 "Mosaic" — waves 4 and 5 (released 2026-12-14)

The plan is the oracle's `to-dos/archive/plans/v3.7.x/v3.7.4-plan.md` (waves 4 and 5, and
the "Wave 4 integration record" and "Wave 5 integration record" there); the
sibling's `CHANGELOG.md` `[3.7.4]` has the detail.

- [x] **AM-1** the MMC5's M2/7424 audio frame clock and PCM read mode with
      its IRQ (sibling #85; `T-MISTER-MMC5-AUDIO-DIVIDER`).
- [x] **AM-2** the MMC3 `$C001` OR quirk (Sharp mask only) and the VRC2
      `$6000-$6FFF` latch (sibling #86; `T-MISTER-MMC3-C001-OR`). Checked and
      unchanged there: the VRC4 `$9000` decode (so since v3.4.0) and the
      Bandai `$800D` SDA release (since v3.5.0); mapper 185's submapper-0
      rule is not ported.
- [x] **AM-3** the 21 ms open-bus decay and the 2C07's forced OAM refresh
      (sibling #87; `T-MISTER-OPEN-BUS-DECAY`). The page-crossing branch's
      NMI poll needed no RTL change: the core already took it, the oracle
      followed (#715), and `mapper5nmivbl547` is now an ordinary gate
      (`T-MISTER-NMI-VBL-EDGE` closed).
- [x] **AM-4** the FDS DRAM-refresh watchdog (sibling #84;
      `T-MISTER-FDS-WATCHDOG`).
- [x] **KI-1** mitigation (sibling #84,
      `T-MISTER-SAVE-XFER-ACROSS-LOAD`'s simulation half): from the next
      cartridge's mount, `save_ctl` requests no further block of a battery
      transfer, withdraws a request the HPS has not taken, lets a block in
      flight finish, and then loads the new file from block 0. That cuts a
      write-back as well as a load, where the plan's KI-1 row proposed letting
      a write-back finish. **Maintainer decision (2026-12-14):** v3.7.4
      ships this cancel-both behaviour as a known issue, and the fix comes
      with the next sibling RTL change (below: closed 2026-12-20, it would do harm). Confirming the ordering with
      `Main_MiSTer` on a board stays hardware-blocked.
- [x] **Wave 4 integration** (sibling #88): pin `80d0862e`, 303 stems /
      1,404 artifacts, ladders 361 / 0 / 4 and 438 / 0 / 11, seed 4 staged;
      that pair was later superseded.
- [x] **Mapper 180 past 128 KiB** (the oracle's AO-15, #729) and the **wave
      5 integration** (sibling #89): pin `18c240cb`, 305 stems / 1,414
      artifacts, ladders 363 / 0 / 4 on the die and 440 / 0 / 11 off it, seed
      11 at BUILD_DATE 261213, uploaded to the v3.7.4 release by hand after
      the merge. The oracle's FDS CRC-transfer change needed no port
      (sibling ledger 3.141).
- [x] **`T-MISTER-M180-NES2-COMMENT`** (done with the v3.8.0 RTL, sibling #95: the comment says the header is not checked): `cart.sv`'s mapper 180 comment quotes `UxROM`'s "an NES 2.0 header
      must be used" sentence, but `m180_bank` checks only the bank count, so
      an iNES 1.0 image past 128 KiB also gets the whole byte (Antigravity on
      sibling #89). The caveat is in the sibling's `docs/rung7-mappers.md`
      and ledger 3.142 and in its CHANGELOG's Known issues; the comment is
      amended at the next `rtl/` edit, not before, so the v3.7.4 seed-11 pair
      stays built from exactly the RTL in the tree (`5a55660`).
- [x] **`T-MISTER-KI1-WRITEBACK-FINISH`** (closed 2026-12-20, would do harm:
      the framework has switched the host file by the next mount, so the old
      game's write-back would land in the next game's `.sav`; cut-both stays as
      a known limit). It asked to let a battery write-back already
      under way finish at a cartridge swap and cancel only a load, as the
      plan's KI-1 row proposed (v3.7.4 ships cancel-both as known issue
      KI-1). A `save_ctl` / `save-gate` claim red first, a mutant, both
      ladders and new bitstreams; with the next `rtl/` change.
- [x] **`T-MISTER-REGION-P22`** (met, v3.8.1): `region_mutations.json` P22 (a region
      change does not reset the console) is NOT CAUGHT, on the v3.7.3 tree as
      well.
- [x] **`T-MISTER-SS-MUTANT-FINDS`** (met, v3.8.1): `ss_mutations.json` R1 (mutant 0), R5
      (mutant 1) and R10 are PATCH-ERROR, their `find` strings stale since
      v3.7.2 (the v3.5.0 "13 rows, all CAUGHT" above no longer re-measures).
- [x] **`T-MISTER-APU-MUTANT-MISSES`** (met by v3.8.2, as its section above says): the six `apu_mutations.json` rows
      retired as stimulus-blind by sibling #88; each returns with a stimulus
      that reaches its distinguishing case.
- [x] **`T-MISTER-FITTER-PRESSURE`** (met by sibling #93 for v3.8.0): two of
      twelve seeds closed both builds at
      261213, and two off-die misses were on the console clock (`emu|pll`).
      Antigravity's idea on sibling #89, for the next RTL change: latch a 1-bit
      `m180_oversize` flag at load instead of comparing `prg_16k_banks > 8`
      combinationally ahead of the slot mux. Not measured; sibling #89 found
      `cart:u_cart` +21 ALMs and `nes_top:u_nes` +471 between the two fits,
      so the cause is not established.
- [ ] **`T-MISTER-SYNC-COLUMN`**: adopt the oracle's opt-in SYNC column (#730)
      at the maintainer's choice.
