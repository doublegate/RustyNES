# Emulation digest analysis: findings and recommendations, 2026-12

Synthesis of the three per-period analyses in this directory, written
2026-12-10 by a research agent and saved as written, apart from review
corrections, each marked as one where it sits. Inputs:
[`findings-group-00-2026-07-08-to-08-27.md`](findings-group-00-2026-07-08-to-08-27.md)
**[G0]**, [`findings-group-01-2026-08-31-to-10-19.md`](findings-group-01-2026-08-31-to-10-19.md)
**[G1]** and [`findings-group-02-2026-10-22-to-12-10.md`](findings-group-02-2026-10-22-to-12-10.md)
**[G2]**, which together cover the 45 digests in `docs/digests/` (those raw
digests are gitignored and stay on the maintainer's machine, so a clone has
only this analysis).

> **Status note (2026-12-10, added at review).** The research below describes
> the tree at `41630c23` (v3.7.2) and is kept as written. Since then, v3.7.4
> wave 1 has landed the following:
>
> - #705: AO-7, TI-1, D13, the AO-4 comment, IN-1, IN-6 and AO-8.
> - #706: MP-2 to MP-6. Mapper 132 now reads on `$E100`, mapper 184 forces the
>   upper CHR MSB, Bandai `$800D` honours bit 7, the VRC2 latch is in place,
>   and mapper 185 was re-derived from the wiki.
>
> Two corrections from review:
>
> - RAMBO-1 (D11, MP-1) already models two of the listed rules: the first
>   clock after `$C001` loads the latch unchanged, and R8/R9 keep their K=0
>   writes.
> - AO-1 must also cover the MMC5 NSF path: `Mmc5Exp::frame_event` in
>   `crates/rustynes-mappers/src/nsf_expansion.rs:170-177` clocks NSF envelopes
>   and lengths separately, so the fix needs an NSF-specific gate as well.
>
> `to-dos/archive/plans/v3.7.x/v3.7.4-plan.md` is the live status.

Every RustyNES claim was re-checked against the working tree at `41630c23`
(v3.7.2, `main`) and, where relevant, against the sibling `RustyNES_MiSTer`
working tree. The sibling's own RTL was read only outside `// Provenance:`
regions, and none of the files opened carries that header. The local wiki mirror
is `nesdev_wiki/`, with files dated 2026-05-23. No emulator source, HDL or
TriCNES-derived code was opened. No repository file was edited.

---

## 1. Executive summary

1. **MMC5 audio is wrong in the oracle in two ways, and the sibling already
   departs from it** [G0 2.2, G2 1].
   - Frame clock: the envelope and length counters run off the 2A03
     quarter-frame and half-frame events (`m005_mmc5.rs:1809-1826`). The wiki
     says a fixed ~240 Hz clock (M2/7424 ≈ 241.08 Hz), with the length counter
     twice as fast as the APU's.
   - PCM: `$5011` is 7-bit and a `$00` write is stored (`:1362-1366`); there is
     no `$00` IRQ, no `$5010` read, and read mode silences the channel (`:1355`,
     `:1836-1846`).
   - The sibling's `rtl/cart/mmc5_audio.sv:24-44` deliberately follows the wiki
     on all of these except the independent divider: its length counter runs on
     the quarter frame, its DAC is 8-bit, and it has the PCM IRQ and read mode.
   - So the two cores already diverge, and only the oracle is behind. Effort S,
     documentation only.
2. **RAMBO-1 (mapper 64) has a committable, hardware-verified test suite**
   [G2 3]. `teaguecl/nes_tengen_rambo1_research` holds six ROMs and 65 tests
   (MIT). Most of its findings are not modelled (`m064_rambo1.rs:67-70`; two
   already are, per the status note above). Affected
   games: *Skull & Crossbones*, *Klax*, *Hard Drivin'*, *Shinobi* and *Rolling
   Thunder*.
3. **The FDS DRAM-refresh watchdog (ACC-05) is unblocked** [G0 #14, G2 2]. The
   wiki now documents it and it is hardware-verified. The ROM is already local,
   and `v3.8.0-plan.md:67` is gated on exactly this research. Also,
   `docs/accuracy-ledger.md:46` describes the trigger condition wrongly: the
   counters *reset* while `$4023.D0 = 0`, and the IRQ needs D7 = 1.
4. **The MMC3 `$C001` double-write quirk (Astyanax, SMB3 rev 0) is a likely
   shared defect** [G1 2.1]. A second `$C001` write after exactly one counter
   clock ORs the counter with `$80` (Sharp) or `$FF` (NEC). `m004_mmc3.rs:1095-1100`
   models neither. It matters for TAS sync. The hardware research is incomplete,
   so this would be BestEffort.
5. **PPU open-bus decay: an independent adjudicator exists** [G0 2.1].
   lidnariq's `ppudecay` ROM measured about 4-24 ms on hardware; both cores hold
   558.7 ms (`ppu.rs:2927`, sibling `rtl/ppu2c02.sv:391-470`). The sibling's "at
   least 523 ms" constraint is measured against goldens the oracle exported, so
   it is circular. This needs a maintainer decision on which value to use (decay
   depends on temperature).
6. **A cluster of four confirmed small mapper defects, effort S each** [G0 2.3,
   G2 4]: mapper 132's read decode is `$0103` where the wiki says `$E100`;
   Sunsoft-1 (184) does not force the MSB of the upper CHR bank; Bandai LZ93D50
   `$800D` ignores bit 7, the direction bit; VRC2 always maps 8 KiB of RAM where
   the wiki describes a 1-bit latch.
7. **Cheap hardening with no epoch cost**: a test (plus a mutant) pinning the
   taken-branch NMI delay, which today rests only on an "EXPERIMENT" comment that
   contradicts itself (`cpu.rs:759` against `:787-789`); and a `patch_apply` fuzz
   target, since `fuzz/fuzz_targets/` has none [G2 6, 8].
8. **Four documented mappers are missing: 552, 183, 487 and 595** [G0 2.5,
   G2 7]. Each is effort S, from the wiki, and additive, so no existing golden
   moves.

---

## 2. Accuracy defects, verified

Effort is S, M or L. "Epoch" means `EMULATION_EPOCH` (ADR 0045): it must rise in
the same change as any frame, sample or bus-cycle movement against the last
release.

| # | Item | Verdict | RustyNES files (file:line) | Wiki or source | Affected software | Test ROM (licence) | Effort | Epoch impact | Oracle vs sibling |
|---|---|---|---|---|---|---|---|---|---|
| D1 | PPU open-bus decay 558.7 ms vs hardware 3-30 ms | **CONFIRMED** as a departure from documented hardware; the value to adopt is a maintainer call | `rustynes-ppu/src/ppu.rs:2927` (`OPEN_BUS_DECAY_RELOAD = 1_000_000`); the comment at `:2926` still says "~600 ms", which `docs/ppu-2c02.md:694,859` already corrects | Wiki "3ms to 30ms, faster when warm"; `ppudecay` results ≈4-24 ms (t=24639) | Speedrun and TAS tricks that rely on the PPU data bus holding a byte; NESHawk validation failures | `ppudecay` (forum attachment, licence unstated, local only) | M | Raise if any frame moves; sibling goldens must be re-exported | Both cores hold the same constant by design (`ppu2c02.sv:391-470`); a joint change |
| D2 | MMC5 envelope and length on a fixed ~240 Hz clock | **CONFIRMED**: the oracle clocks envelope on the quarter frame (`:1819`) and length on the half frame (`:1823`) | `m005_mmc5.rs:1809-1826`; `docs/apu-2a03.md:486` documents the current behaviour as intended; the NSF path reuses it (`nsf_expansion.rs`, per `apu-2a03.md:515`) | `nesdev_wiki/MMC5_audio.xhtml` lines 45-46: "no equivalent frame sequencer … fixed to a 240hz update rate"; length "twice as fast" | *Akumajou Densetsu*, *Just Breed*, *Shin 4 Nin Uchi Mahjong*, MMC5 NSFs | None exists; `db_mmc5` covers volume only | S (oracle), S-M (sibling) | Raise (audio samples move) | **Correction to [G2]:** the sibling does *not* share the half-rate length. It clocks both counters on the quarter-frame strobe (`mmc5_audio.sv:24-33, 254-256`) but still follows `$4017` mode and phase, as a recorded departure. A divider model in the oracle would converge the two; the sibling then needs its own divider. |
| D3 | MMC5 PCM: 8-bit `$5011`, a `$00` write ignored plus an IRQ, the `$5010` read/acknowledge, and the read-mode DAC latch | **CONFIRMED** | `m005_mmc5.rs:1355` ("not modelled"); `:1362-1366` (`value & 0x7F`, and `$00` is stored); `:1836-1846` (read mode silences PCM); no `$5010` read arm exists | `MMC5_audio.xhtml` lines 71, 86, 88, 98 | *Shin 4 Nin Uchi Mahjong* (the only commercial `$5011` user) and homebrew | `mmc5_pcmread_test` (HeeminTV; licence unknown, local only) | S | Raise (folded with D2) | The sibling already implements all four (`mmc5_audio.sv:37-44, 316-334`); the oracle lags, and no gate compares the two |
| D4 | MMC3 `$C001` double-write ORs the counter with `$80` (Sharp) or `$FF` (NEC) | **CONFIRMED** absent | `m004_mmc3.rs:1095-1100` (counter forced to 0, `reload_pending`); module doc `:32`; `Mmc3Revision` covers only what a reload to 0 does | Forum t=26832, t=21352; wiki Tricky-to-emulate games | *Astyanax* (NEC carts miss the status-bar IRQ, which desyncs TASes), *SMB3* rev 0 | `mmc3irqtest.nes`, `testaaa.nes` (N·K; no licence, local only) | S-M (oracle), M (RTL) | Raise if any golden moves | Oracle confirmed; the sibling MMC3 RTL was not inspected, so presumed shared |
| D5 | Bandai LZ93D50 `$800D` bit 7 (direction) ignored | **CONFIRMED** in code; the behaviour is **likely**, resting on the I2C open-drain argument plus a MAME commit *subject* | `m016_bandai_fcg.rs:895-908` (SDA = bit 6 whatever bit 7 is; also the mapper-157 external EEPROM at `:905-907`) | `INES_Mapper_016.xhtml` line 274: "Direction bit (1=Enable Read)" | Datach *Battle Rush*, LZ93D50 24C01/24C02 saves | None; build a movie gate | S | Raise only if a snapshot moves (unlikely; EEPROM path) | Oracle. The sibling has `rtl/cart/bandai_fcg.sv`, whose EEPROM handling was not inspected. |
| D6 | Mapper 132 read decode `(addr & 0x0103) == 0x0100` vs wiki read mask `$E100` | **CONFIRMED** | `m132_txc_22211.rs:185-187`. The comment says "cross-referenced against the `GeraNES` reference emulator", which is a provenance flag already on the maintainer's list. | `INES_Mapper_132.xhtml` lines 81-87 (read mask `$E100`, write mask `$E103`) | *Creatom* and other TXC 22211 titles | None; unit test plus a local boot | S | Raise if a golden moves | Oracle; no mapper-132 row found in the sibling's `docs/rung7-mappers.md` |
| D7 | Sunsoft-1 (184) upper CHR bank MSB not forced | **CONFIRMED** | `m184_sunsoft1.rs:134` (`(value >> 4) & 0x07`) | `INES_Mapper_184.xhtml` line 19: "The most significant bit of H is always set in hardware (range 4 to 7)" | Sunsoft-1 titles (*Atlantis no Nazo* and others) | None; unit test | S | Raise if a golden moves | Oracle; no sibling row found |
| D8 | PAL 2C07 forced OAM refresh, scanlines 265-310, OAMADDR +1 every 2 dots | **CONFIRMED** absent: no 265-310 window logic in `rustynes-ppu` (grep) | `ppu.rs:322-324` mentions PAL only to explain why the OAM *decay* model is skipped there | `PPU_OAM.xhtml` line 122 | PAL titles that write `$2003`/`$2004` late in vblank | None known | M | Raise if any PAL frame moves | Oracle; the sibling has PAL clocking, but its OAM refresh was not inspected |
| D9 | Opt-in OAM decay window of 3000 CPU cycles ≈ 26.4 lines; Battletoads reportedly needs ≈37 | Value **CONFIRMED** (`ppu.rs:327`); the defect is **UNVERIFIED**. The wiki says decay lasts "at least ~1.3 ms, but not much longer". 3000 cycles is already 1.68 ms and 37 lines is 2.35 ms, so the wiki does not support 40 lines, contrary to [G0]. The Battletoads figure comes only from a MesenCE changelog line. | `ppu.rs:327`; the region is a declared Mesen2-derived GPL region (`ppu.rs:~308`) | `PPU_OAM.xhtml` lines 117-121 | *Battletoads*, only with the opt-in decay on | None | S | None by default (the feature is off) | Oracle only |
| D10 | Mapper 185 submapper-0 heuristic; disabled CHR reads `$FF` | Code **CONFIRMED** (Mesen2-cited heuristic at `m185_cnrom185.rs:101-112`, `$FF` at `:168-171`); the defect is **UNVERIFIED**. The local mirror (`CNROM.xhtml:113`) says the submapper-0 enable values are "unknown"; the "first two `$2007` reads after reset" rule exists only on the online page. `$FF` already satisfies both J revisions' open-bus tests (`≠$00` at `$0000`, `≠$3C` at `$0001`, `CNROM.xhtml:209-226`), so any freeze would have to come from the enable heuristic. | `m185_cnrom185.rs` | Online INES_Mapper_185; `CNROM.xhtml:179-226` | *Mighty Bomb Jack* (J), PRG0 and PRG1 | None; local boot of both revisions | S | Raise if a golden moves | Both: the sibling has `mapper185heuristic207` (rung 7, v3.2.0) |
| D11 | RAMBO-1: reload kick, IRQ delays, first clock, the A12 16-M2 rule, 5-bit registers, power-on state | **CONFIRMED** not modelled (review correction: two rules already were; see the status note) | `m064_rambo1.rs:67-70` ("documented but not separately modelled") | Forum t=26921; online RAMBO-1 wiki page (edited 11-16; **not in the local mirror**) | *Skull & Crossbones*, *Klax*, *Hard Drivin'*, *Shinobi*, *Rolling Thunder* | teaguecl suite: 6 ROMs, 65 tests (MIT, **committable**) | M | Raise | Oracle. No RAMBO-1 row in the sibling's rung-7 table, so RTL impact arises only if 64 is added there. |
| D12 | Taken-branch NMI delay: implemented but unpinned, and the comment contradicts the code | **CONFIRMED**: `cpu.rs:759-763` applies the taken-branch rule to NMI dispatch ("EXPERIMENT"); `:787-789` says "the quirk is IRQ-only". Only IRQ tests exist (`cpu_interrupts_v2.rs:95`, `irq_trace_fixture.rs:460`). | `rustynes-cpu/src/cpu.rs` | `CPU_interrupts.xhtml` ("Interrupts … not before the third CPU cycle on a taken branch") | Not a behaviour defect; a test and documentation gap | None (`cpu_interrupts_v2` is IRQ-only) | S | None | Oracle only |
| D13 | Ledger row for the FDS watchdog states the condition wrongly | **CONFIRMED** | `docs/accuracy-ledger.md:46` says it raises IRQs "while `$4023.D0=0`" | `User_TakuikaNinja_FDS_Registers.xhtml` lines 99-111, 195-199: counters reset while D0 = 0; IRQ needs D7 = 1 | — | — | S (docs) | None | Docs |
| D14 | VRC2 `$6000-$6FFF` 1-bit latch vs always-present 8 KiB RAM | **CONFIRMED** (code) | `m022_vrc2.rs:171-172, 250` | VRC2_and_VRC4 wiki (per [G0]; not re-read here) | VRC2 boards without RAM (copy-protection latch) | None | S | Raise if a golden moves | Oracle |

Summary: 12 CONFIRMED, 2 UNVERIFIED (D9 and D10), 0 REFUTED. One [G0] claim does
not hold: the wiki's "~1.3 ms, not much longer" does not support a ~40-line OAM
decay window. One [G2] claim is corrected: the sibling does not share the
half-rate MMC5 length counter.

---

## 3. Ranked backlog

Scales: **B**enefit H/M/L; **E**ffort S/M/L; **R**isk H/M/L. Targets:
**v3.7.4** = a patch with no epoch rise, or a fix whose goldens stay
byte-identical; **v3.8.0** = features and epoch-raising accuracy work, batched
under one epoch rise; **Later/MD** = later, or needs a maintainer decision.

### 3.1 Accuracy, oracle

| ID | Item | B | E | R | Provenance | Target | Next step | Gate |
|---|---|---|---|---|---|---|---|---|
| AO-1 | MMC5 audio 240 Hz divider (D2) [G2 1] | H | S | M (the 7424 divider is from die images; the reset phase is undocumented) | Docs only (MMC5_audio) | v3.8.0 | Red unit test: an MMC5 length expires on an M2/7424 divider independent of `$4017` mode. Implement a per-CPU-cycle divider with a seeded deterministic phase; drop the `notify_frame_event` dependency; update `docs/apu-2a03.md:486` and the ledger ("7424 from die images"). | New tests pass; MMC5 audio snapshots re-blessed with the epoch rise; AccuracyCoin 147/147; nestest 0-diff |
| AO-2 | MMC5 PCM read mode, `$00` IRQ, `$5010` read, 8-bit DAC (D3) [G0 2.2] | M | S | L | Docs only | v3.8.0 (same epoch as AO-1) | Unit tests from the wiki pseudocode (lines 98-107); add the IRQ flag to the snapshot (version bump). | Tests green; `mmc5_pcmread_test` run locally and recorded; a co-sim stem on `$5010` agrees with the sibling |
| AO-3 | MMC3 `$C001` double-write (D4) [G1 2.1] | H | S-M | M (research incomplete; Sharp MMC3A, NEC MMC3C and MMC6B untested) | Forum prose only; BestEffort | v3.8.0 | (1) Red test: `$C000=$BF`, `$C001`, one A12 rise, `$C001`; count IRQs per revision. (2) Probe whether palette `$2006`/`$2007` traffic with rendering off produces an A12 rise. (3) Implement OR `$80` (Sharp) / `$FF` (NEC), keyed on submapper 4 and `set_mmc3_revision_override`. (4) `docs/mappers.md` row. | mmc3_test, mmc3_test_2 and mmc3_irq_tests green on both revisions; `mmc3irqtest` v2 (`$C000=00`) locally: no IRQ on NEC, an IRQ every time on Sharp; *Astyanax* round intro under NEC; epoch raised if a golden moves |
| AO-4 | Open-bus decay value (D1) [G0 2.1] | M | M | M | Docs plus forum measurements; maintainer decision MD-3 | v3.8.0 after MD-3 | Run `ppudecay` on today's oracle and record the reading (expect ≈`0x1046B` = 1,000,000/15). Fix the stale "~600 ms" comment at `ppu.rs:2926` now (v3.7.4). After the decision, sweep 4-30 ms. | `ppudecay` reads within `0x200`-`0xB2B`; `ppu_open_bus`, AccuracyCoin 147/147, `cpu_dummy_writes_ppumem` and nestest green; joint epoch rise with the sibling |
| AO-5 | FDS DRAM-refresh watchdog, ACC-05 (merged [G0 #14] and [G2 2]) | M | M | M (FDS frames move) | Docs only (FDS wiki, TakuikaNinja FDS_Registers); do not open MesenCE PR #302 | Ledger fix v3.7.4; model v3.8.0 (already plan row 1) | (1) Correct `accuracy-ledger.md:46` (D13). (2) Red tests: reset values (refresh counter 0, timer 4095), the 3245 reload on refresh-counter overflow, the D7 gate, the three acknowledge paths. (3) Make the `4030d1-addr` probe (`fds_takuikaninja.rs:113-132`) assert that no `XXXX` addresses appear. (4) Do not model the analog decay. | `4030d1-addr` snapshot pinned with real addresses; fdsirqtests v7 shows no regression; FDS *SMB* stable; epoch raised |
| AO-6 | PAL forced OAM refresh (D8) [G0 2.3] | L-M | M | M | Docs only (PPU_OAM line 122) | v3.8.0 | Unit test: on the 2C07, OAMADDR increments every 2 dots across lines 265-310. Implement; update `docs/ppu-2c02.md`. | New test; PAL snapshots re-blessed only with the epoch rise; NTSC/Dendy byte-identical |
| AO-7 | Taken-branch NMI test and comment (D12) [G2 6] | M | S | L | Docs only | v3.7.4 | Unit test (a taken branch with NMI rising before cycle 3 dispatches one instruction later) plus a mutant that removes the NMI arm; fix `cpu.rs:787-789`; document the rule in `docs/cpu-6502.md`. | Test passes and the mutant fails; nestest and `cpu_interrupts_v2` unchanged |
| AO-8 | Run AccuracyCoin (`a4807f1`) under `Cpu2A03Revision::Rp2A03H` [G2 5] | L | S | L | — | v3.7.4 follow-up | Add a parameterised run. Expect **no** divergence: the RP2A03H arm models the double-halt extra read (`lib.rs:187-223`, ADR 0033), whereas AccuracyCoin's new revision dependence is a 3-APU-cycle load-DMA delay. Record the result either way. | 147/147 under H, or each divergence recorded in ADR 0033, not tuned away |
| AO-9 | OAMADDR-write corruption region gate (NTSC/Dendy only) [G0 2.3] | L | S | L | Docs | v3.7.4 (check only) | Read the gate near `ppu.rs:406-412` and `:7743`; add a PAL negative test. | Test green |
| AO-10 | OAM decay window, 26 vs ~37 lines (D9) | L | S | M | Region declared Mesen2-derived (GPL); any edit must keep the attribution | Later/MD | Only with a hardware-sourced figure: boot *Battletoads* with decay on, locally, and record whether it breaks. | A recorded observation before any change |
| AO-11 | PPU variants: palette and OAMDATA unreadable on 2C02E-0 and earlier, 2C03B, 2C05-99 [G2 10] | L | S-M | L | Docs (PPU_variants, edited 11-13) | Later | Check Vs. RGB titles' behaviour against `PpuRevision` (G and H only). | A recorded audit row |
| AO-12 | Optional MMC5A revision (`$5010` bit 0 reads 1; V-split CHR A0-2 counter disabled; `$5207-$520A`) [G2 #9] | L | M | L | Forum die tracing t=17841 | Later | A ROADMAP ticket. | — |
| AO-13 | N163 sound-RAM init ROMs [G0 2.6] | L | S | L | Forum; ROM licence unknown | v3.8.0 (local check) | Run `n163_soundram` and `n163_soundram_init` locally. RustyNES zero-initialises, which matches N8 Pro, PowerPak and Wii U VC. | Recorded result; optionally extend the RAM-init hardware option to N163 |
| AO-14 | 2026-11 wiki-edit audit: mappers 179, 345, 359, 016; the Bandai FCG pinout; MMC5 [G2 #19] | M | S each | L | Docs | v3.8.0 | Refresh the local mirror (it is dated 2026-05-23 and lacks the RAMBO-1 page), then diff each page against code. | One ledger verdict per page |
| AO-15 | Low-priority checks [G0 2.3]: Namco 108 power-on registers, mapper 180 oversize PRG, 16 save size, 168 CHR-NVRAM, BNROM bus conflicts, H/late-G back-to-back DMC-DMA extra joypad clock | L | S each | L | Docs | Later | Check each against the local wiki. | One ledger verdict each |

### 3.2 Accuracy, MiSTer

| ID | Item | B | E | R | Provenance | Target | Next step | Gate |
|---|---|---|---|---|---|---|---|---|
| AM-1 | MMC5 audio convergence after AO-1 and AO-2 | M | S-M | M (fitter pressure; the on-die build is near the ALM ceiling) | Own RTL, from the wiki | v3.8.0 sibling | Replace the quarter-strobe stand-in with the divider (`mmc5_audio.sv:24-33`); re-export the MMC5 stems from the new oracle pin; remove the recorded departures once both agree. | `mmc5-audio-gate` green; `VERIFY=1` identical; ladders green; timing closes |
| AM-2 | MMC3 `$C001` OR quirk in RTL | M | M | M | Forum prose | v3.8.0 sibling | Port the behaviour from the oracle's tests (same document source); add a stem and a mutant. | New stem matches the oracle; mmc3 ladders green |
| AM-3 | Open-bus decay constant | M | S | M | Joint with AO-4 | v3.8.0 after MD-3 | Change the constant in `ppu2c02.sv`; retire the circular "≥523 ms" rationale in the comment block (`:391-470`). | `ppudecay075` stem and its mutants re-run; goldens re-exported |
| AM-4 | FDS watchdog in RTL | M | M | M | Docs | v3.8.0 (plan row 5a) | Follow AO-5. | FDS goldens re-exported; FDS ladder green |
| AM-5 | Comparison against FPGA peers (metalgamesolid AccuracyCoin ranking, 22 systems) [G0 #35] | L | S | L | Web page (failed TLS, unread) | Later | Read it by hand. | — |

### 3.3 Mappers

| ID | Item | B | E | R | Provenance | Target | Next step | Gate |
|---|---|---|---|---|---|---|---|---|
| MP-1 | RAMBO-1 findings plus the teaguecl suite (D11) [G2 3] | H | M | M (recheck the CHANGELOG:3430 reload-on-0 change against g5) | ROMs MIT (committable); docs CC BY 4.0; **never open `hdl/`**; NewRisingSun's thread heuristics were derived from emulators, so do not adopt them | v3.8.0 | Commit the six ROMs to `tests/roms/rambo1/` with a REUSE MIT entry and a `LICENSES.md` line; read `rom/README.md` for result reporting; record the baseline; then one finding per commit, red first. | 65/65; RAMBO-1 coverage rows re-blessed with the epoch rise |
| MP-2 | Mapper 132 read mask `$E100` (D6) | M | S | L | Rewrite the decode from the wiki; remove the GeraNES cross-reference comment only by replacing it with the wiki citation, never silently (MD-7) | v3.7.4 if no golden moves, else v3.8.0 | Unit test: reads of `$4101-$4103` return the register. Boot *Creatom* locally. | Test green; existing 132 snapshots unchanged or re-blessed with the epoch |
| MP-3 | Sunsoft-1 CHR MSB (D7) | M | S | L | Docs | v3.7.4 / v3.8.0 (same rule) | Unit test: `$6000=$00` selects upper bank 4. | Test green; snapshots as above |
| MP-4 | Bandai `$800D` bit 7 (D5) [G2 4] | M | S | L | I2C spec and 24C01/24C02 datasheets; do not open the MAME commit | v3.7.4 | Red unit test (bit 7 = 1, bit 6 = 0 with SCL high must not produce a START or STOP); `sda_effective = bit6 \|\| bit7`; apply to both the 24C02 and the X24C01 (mapper 157). | Test; the EEPROM survives power cycles on *Battle Rush* and one 24C02 title; no other snapshot moves |
| MP-5 | VRC2 `$6000-$6FFF` latch (D14) [G0 2.3] | L | S | L | Docs | v3.8.0 | Implement the 1-bit latch; keep RAM only where the board has it (NES 2.0 PRG-RAM size). | Unit test; VRC2 snapshots unchanged |
| MP-6 | Mapper 185 submapper-0 rule (D10) [G0 2.4] | M | S | M | The current code cites Mesen2 (`:101-102`) without a Provenance header: MD-7. Rewrite from the wiki text only. | v3.8.0 | Boot both *Mighty Bomb Jack* (J) revisions locally first; replace the heuristic only if one freezes. | Both boot; the sibling `mapper185heuristic207` stem is updated in step |
| MP-7 | New mappers 552 (X1-017 PRG order), 183 (VRC4e clone, *Shui Guan Pipe*), 487 (AVE NINA-08), 595 (NES-4MROM-512) [G0 2.5, G2 7] | M | S each | L | Docs only (all four pages are in the local mirror); do not read MesenCE PR #310 | v3.8.0 | 552: a variant flag on `m082_taito_x1_017.rs`. 183: `m021_vrc4.rs` plus an 8 KiB `$6000` window. 487: a combination of `m079` and `m011` with outer `$4180`. 595: new `m595_4mrom.rs` reusing the mapper-30 flash logic. Rows in `docs/mappers.md` and the STATUS family count (217 → 221). | Unit tests per mapper; family count consistent in README, STATUS and `mappers.md` |
| MP-8 | Rainbow, mapper 682 (merged [G0 2.7], [G1 2.3]) | M | L | M (documents disagree on the scanline-IRQ pending flag, `$4151` vs `$4161`; no licence; no test ROMs) | Read only `BrokeStudio/rainbow-net` `NES/mapper-doc.md`, never the firmware or FPGA code | Later/MD-1 | If approved, build in tiers: banking plus both IRQs, then audio, then extended modes; the ESP stays stubbed. | Unit tests per documented IRQ rule; offline boot of *Super Tilt Bro.* |

### 3.4 Input devices

| ID | Item | B | E | R | Provenance | Target | Next step | Gate |
|---|---|---|---|---|---|---|---|---|
| IN-1 | NES 2.0 expansion code `$50`, Hori Track [G1 2.2] | L | S | L | Docs | v3.7.4 | Add `HoriTrack = 0x50` to `rustynes-mappers/src/header.rs` (the table ends at `0x4F`, `:376`); flip the test that pins `from_code(0x50) == Unassigned(0x50)` (`:1228-1229`). | Round-trip test |
| IN-2 | Hori Track device | L | M | M (the wiki gives no port, strobe or ID values) | Docs; BestEffort | Later | A ROADMAP ticket. | Device test from the wiki's report layout |
| IN-3 | Famicom Data Recorder (merged [G0 2.10], [G1 2.10]) | L-M | M | L | Docs (`Family_BASIC_Data_Recorder.xhtml` is in the mirror); do not read the ares v148 code | Later | A 1-bit `$4016` write / `$4017` read stream to and from WAV or TAP, with movie and snapshot support; the lines are currently unused (`input_device.rs:854`). | Family BASIC save/load round trip; snapshot round trip |
| IN-4 | Famicom Network Controller (NES 2.0 `$3B`, Mesen's "NTT Data Keypad") [G1 2.9] | L | M | L | Docs | Later | The code is parsed (`header.rs:336`); add the device. | Device test |
| IN-5 | Power Pad `powerpadgesture` test [G0 #16] | L | S | L | Forum t=24192; licence unknown, local only | v3.8.0 | Run it locally. | Recorded result |
| IN-6 | Save states refuse a mismatched controller type (Stella analogue) [G2 X1] | L | S | L | — | v3.7.4 check | Test that Zapper and Four Score state mismatches fail cleanly. | Test |

### 3.5 Audio

| ID | Item | B | E | R | Provenance | Target | Next step | Gate |
|---|---|---|---|---|---|---|---|---|
| AU-1 | MMC5 audio | — | — | — | — | — | See AO-1, AO-2, AM-1 | — |
| AU-2 | EPSM (YM2608-family, console type `$4`) [G1 2.4] | L-M | L | M | ymfm is BSD-3-Clause; library use is MD-2 | Later/MD-2 | A ROADMAP candidate only. | — |
| AU-3 | Mesen 2.1.1 "rare NSF no audio" [G0 #4] | — | — | — | No cause given | Dropped | Nothing actionable without a repro. | — |

### 3.6 Video and CRT

| ID | Item | B | E | R | Provenance | Target | Next step | Gate |
|---|---|---|---|---|---|---|---|---|
| VC-1 | Board-level composite output stage (motherboard amplifier plus RC) [G1 2.5, G2 #23] | M | M | L (frontend only; determinism untouched) | Published schematics and NTSC_video/PAL_video/PPU_pinout; **never NES_MiSTer PR #468** | Later | Derive a FIR filter from component values as an optional stage after `raw_signal.rs`. | Visual corpus byte-identical with the stage off; frequency-response plot recorded |
| VC-2 | Palette presets from datasheet decoder matrices (for example CXA1870S) [G2 #11, 10] | L | S-M | L | Datasheets; **do not bundle** the Blackstripe `.pal` files (no licence) | Later | Add matrices to `palette_gen.rs` (FCC only today). | Unit tests on matrix output |

### 3.7 Debugger and tooling

| ID | Item | B | E | R | Provenance | Target | Next step | Gate |
|---|---|---|---|---|---|---|---|---|
| DB-1 | DMC internals: shifter, bits remaining, address, bytes remaining, DMA pending [G1 2.8] | M | S | L | — | v3.8.0 | Expose them in the APU panel and the MCP/DAP register views from `dmc.rs`. | Panel test against a snapshot |
| DB-2 | Observation-only SYNC (opcode-fetch) bit [G1 2.6] | L-M | S | L | Pin-out wiki | v3.8.0 | Add the bit to the trace and co-sim columns. | nestest agrees on all 5,062,680 cycles; co-sim hash includes the bit |
| DB-3 | Guest 6502 profiler (inclusive and exclusive cycles per JSR target and IRQ/NMI handler) [G2 9a] | M | M | L | — | v3.8.0 or later | Build it on `callstack.rs`; expose over DAP and MCP behind a feature flag. | Per-frame totals equal the frame's CPU cycles; build without the feature byte-identical |
| DB-4 | Lua debugging as a DAP thread (mlua hooks, native only) [G2 9b] | L-M | M-L | M | — | Later | A ROADMAP ticket. | — |
| DB-5 | Controller strobe and shift-register view [G2 X5, 10] | L | S | L | — | Later | — | Panel test |

### 3.8 Testing infrastructure

| ID | Item | B | E | R | Provenance | Target | Next step | Gate |
|---|---|---|---|---|---|---|---|---|
| TI-1 | `patch_apply` fuzz target (IPS with RLE, BPS, UPS) [G2 8] | M | S | L | — | v3.7.4 | `fuzz/fuzz_targets/` has nine targets and none for patches; `frontend/src/patch.rs:197-220` is bounded but unfuzzed. | 10 minutes of fuzzing, no crash; target added to the fuzz CI list |
| TI-2 | Console-verified TAS replay gate [G0 2.8] | H | M | M (NesHawk RAM init and alignment may not sync; record, don't tune) | TASVideos movies; the ROMs are commercial, so local only | v3.8.0 | Under `commercial-roms`, replay 3-5 console-verified `.bk2` movies through `bk2_interop.rs`, starting with 7280M (*SMB2* (U) game-end glitch). | Each movie reaches its recorded end state, or its desync is recorded in the ledger |
| TI-3 | Ground-truth capture with a Lumacode PPU digitizer [G0 2.9] | H (closes ADR 0043's "no hardware run" gap and adjudicates D1) | M | L | Hardware on the maintainer's side | Later/MD-6 | Decide whether to buy the hardware. | First pixel-exact capture compared against an oracle frame |
| TI-4 | Oracle-vs-sibling MMC5 PCM stem [G0 2.2] | M | S | L | — | v3.8.0 | Part of AO-2. | — |

### 3.9 Research sources

| ID | Item | B | E | R | Provenance | Target | Next step | Gate |
|---|---|---|---|---|---|---|---|---|
| RS-1 | emu-russia/breaks (CC0) as a die-study tie-breaker [G1 2.7] | M | S per question | L | Wiki and `Docs/` allowed; `HDL/` and `Logisim/` are black boxes (MD-5) | v3.7.4 (docs) | Record both rules in `docs/agents/provenance-firewall.md`. | — |
| RS-2 | MesenCE 2.2.0 changelog prose → nesdev-sourced checks (PAL and FDS) [G0 2.3, G1 2.9] | M | S | L | Changelog text only; never the diffs | v3.8.0 | One wiki-derived check per entry; black-box output comparison on `pal_apu_tests` and `fdsirqtests` (MD-4). | One ledger verdict per entry |
| RS-3 | Refresh the local `nesdev_wiki/` mirror | M | S | L | — | v3.7.4 | It is dated 2026-05-23; it lacks `RAMBO-1` and the online mapper-185 submapper-0 text. Re-mirror before AO-14 and MP-1. | New pages present |
| RS-4 | `fdsmon` (FDS Woz monitor) as an FDS smoke ROM [G0 #28] | L | S | L | Licence unknown | Later | Check the licence. | — |

---

## 4. Test ROMs to acquire

| ROM | Source | Licence | Committable? | Gates |
|---|---|---|---|---|
| `nes_tengen_rambo1_research` `rom/` (g1_power_on, g2_banking, g3_bus, g4_cpu_irq, g5_a12_irq, g6_raster; 65 tests) | <https://github.com/teaguecl/nes_tengen_rambo1_research> | MIT (code), CC BY 4.0 (docs) | **Yes**, with REUSE and `LICENSES.md` entries; exclude `hdl/` | MP-1 |
| `ppudecay` | <https://forums.nesdev.org/viewtopic.php?t=24639> (attachment) | Unstated | No, local only | AO-4, AM-3 |
| `mmc5_pcmread_test` (HeeminTV) | wiki Emulator_tests; MesenCE PR #96 conversation | Unstated | No, local only | AO-2 |
| `mmc3irqtest.nes`, `testaaa.nes` (N·K, attachments 19311 and 19288) | <https://forums.nesdev.org/viewtopic.php?t=21352> | Unstated | No, local only | AO-3 |
| `n163_soundram`, `n163_soundram_init` | <https://forums.nesdev.org/viewtopic.php?p=284414>, <https://forums.nesdev.org/viewtopic.php?p=285135> | Unstated | No, local only | AO-13 |
| `powerpadgesture` | <https://forums.nesdev.org/viewtopic.php?t=24192> | Unstated | No, local only | IN-5 |
| `FDS-4030D1-Addr` (**already local** in `tests/roms/external/fds-takuikaninja/`) | <https://github.com/TakuikaNinja/FDS-4030D1-Addr> | None | No (stays gitignored) | AO-5 |
| TASVideos 7280M `.bk2` (*SMB2* (U)) plus 2-4 further console-verified movies | <https://tasvideos.org/7280M> | Movie file; the game ROM is commercial | Movie possibly; ROM never | TI-2 |
| `fdsmon` | NESdev forum f=22 | Unknown | Unknown | RS-4 |
| AccuracyCoin `a4807f1` | <https://github.com/100thCoin/AccuracyCoin> | As already recorded | Already handled by v3.7.3 | — |

---

## 5. Maintainer decisions needed

- **MD-1, Rainbow 682.** Should it be in scope at all, and if so tiered with the
  ESP stubbed? The documentation states no licence and contradicts itself on the
  scanline-IRQ pending flag; there are no test ROMs.
- **MD-2, EPSM.** Options: no support; the ymfm library as a dependency
  (BSD-3-Clause, compatible with GPL-3.0-or-later, an ADR 0006-style decision);
  or a reimplementation from the YM2608 documentation.
- **MD-3, open-bus decay value.** Options: a documented cold value of about
  20 ms; a warm value of about 4-12 ms; or a hardware-option knob with a default.
  It must be a joint oracle and sibling change with one epoch rise, and it
  retires the sibling's circular "≥523 ms" argument. `ppu2c02.sv` asks for
  exactly this adjudicator, and `ppudecay` now supplies it.
- **MD-4, MesenCE as a black-box oracle.** May MesenCE *binaries* be run for
  output comparison, with the source, PRs and commit diffs never opened? If yes,
  record it in `docs/agents/provenance-firewall.md` next to the Mesen2 entry.
- **MD-5, firewall additions.** (1) emu-russia/breaks: the `BreakingNESWiki*`,
  `Docs/` and `Topo/` trees are die studies (allowed); `HDL/` and `Logisim/` are
  black boxes under ADR 0037 despite CC0. Should `Logisim/` count as HDL?
  (2) `teaguecl/.../hdl/` is a black box; `rom/`, `docs/` and `results/` are
  allowed. (3) rainbow-net: only `NES/mapper-doc.md`.
- **MD-6, Lumacode capture hardware.** Whether to buy it (TI-3).
- **MD-7, existing provenance flags met during verification.**
  `m132_txc_22211.rs:185-186` says "cross-referenced against the `GeraNES`
  reference emulator", and `m185_cnrom185.rs:101-102` cites "Mesen2
  CnromProtect". Neither carries a `// Provenance:` header; both are already on
  the maintainer's open list. Decide: attribute as derived, or re-derive from the
  wiki (MP-2, MP-6). Never delete the citation silently.
- **MD-8, MMC3 `$C001` model with incomplete research.** Ship it as BestEffort
  with Sharp `$80` / NEC `$FF`, or wait for the untested chips (Sharp MMC3A, NEC
  MMC3C, MMC6B)?
- **MD-9, MMC5 divider phase.** Should the undocumented 240 Hz divider phase be
  seeded from the power-on PRNG, or fixed at 0? Either way it must be
  deterministic.
- **MD-10, OAM decay window (D9).** Leave it at 3000 cycles until a hardware
  figure exists? The region is Mesen2-derived GPL code, so any change extends its
  provenance note.

---

## 6. Firewall notes (consolidated never-open list)

These must never be opened, quoted or transcribed:

- **Emulator source, PR diffs and commit diffs:** Mesen2 and MesenCE, including
  PRs #96 (diff), #302 and #310 (the #96 *conversation* tab was read; that stays
  prose only); FCEUX, Nestopia, puNES, higan and ares (including the v148 Famicom
  Data Recorder and the PPU shift-register commits), GeraNES, tetanes and
  TetaNES, nesium, x-nes, BizHawk/NesHawk, BlastEm, jgenesis and Stella; MAME,
  including the LZ93D50 commit and `0956c79e`.
- **TriCNES and anything derived from it**, including **AprNes** ("ported from
  TriCNES"). TriCNES itself is reachable only under the ADR 0037 exception, from
  outside the repository, after rungs 1-3.
- **NES HDL:** NES_MiSTer, including PR #468 (composite encoder) and its RAMBO-1
  schematic fix; `teaguecl/nes_tengen_rambo1_research/hdl/`; emu-russia/breaks
  `HDL/` (and `Logisim/`, pending MD-5); any `rtl/` of fpganes or other NES FPGA
  cores.
- **Firmware and FPGA code of rainbow-net.** Only `NES/mapper-doc.md` may be read.
- **The sibling's own `// Provenance:`-headed regions**, for HDL purposes. (None
  was opened in this verification.)
- **For copyright rather than firewall reasons:** FDS BIOS disassemblies and
  commercial-code disassemblies (segaloco); the Blackstripe `.pal` files (no
  licence, do not bundle).
- **Existing in-tree flags:** the OAM-decay region in `ppu.rs` is declared
  Mesen2-derived (GPL). `m132` and `m185` carry emulator cross-references without
  Provenance headers (MD-7). Fixes must be written from the wiki text, never from
  a changelog line's implied implementation.

---

## 7. Already done or covered (not re-proposed)

- **AccuracyCoin re-sync to `a4807f1`:** covered by v3.7.3 "Assay" (147/147, no
  emulator change). The later upstream commits [G1 #6, G2 #8, 5] are DONE except
  the RP2A03H run (AO-8).
- **AccuracyCoin 147/147, including "DMC Playback Rate"** [G0 #1, #34; G2 #2,
  #7].
- **Greyscale masks palette-RAM reads** (`ppu.rs` `read_palette`, `& 0x30`)
  [G0 #13].
- **BizHawk `.bk2` and `.fm2` import** (`bk2_interop.rs`) [G0 #21, #23].
- **Region auto-set from the NES 2.0 header**, in the oracle and the sibling OSD
  [G0 #10].
- **OAM DMA and DMC DMA models** [G0 #11]; **TASVideos accuracy matrix**
  (`tasvideos_extended.rs`) [G0 #12]; **nes-test-roms corpus** [G0 #18].
- **APU Pulse page overhaul** checked against `pulse.rs:142-187`: no defect
  [G1 #22].
- **Already present from the MesenCE 2.2.0 changelog list** [G0 2.3]: N163
  auto-increment stopping at `$7F`, VRC4f, NSF using the console's region, and
  the PPU `$2004`/`$2007`/dot-257 items.
- **Branch targets on the unsigned PC** (nestest 0-diff) [G2 #30].
- **PPU BG shift-register gates** (v2.6.5) [G1 #8].
- **Shader support** [G1 #17]; **emulator on its own thread** [G1 #28]; **audio
  muted during fast-forward** (`emu_thread.rs:735`) [G1 #19, low value].
- **Cross-system items already in place:** BlastEm DC high-pass (`mixer.rs`)
  [G1 X1]; libretro aspect reporting [G1 X2]; jgenesis nametable-write-delay
  analogue [G1 X4].
- **Determinism contract and save-state SRAM bank coverage** [G2 X1, X2];
  **FCEUX-style JSON test server** (MCP server and `rustynes-test-harness`)
  [G2 #25].
- **IPS/BPS/UPS bounds-checked** (`patch.rs:197-220`); only the fuzz target is
  new (TI-1) [G2 #27].
- **MMC5 pulse length table equals the 2A03's** [G2 #9].
- **The Mesen2 to MesenCE succession** is recorded in ADR 0036 and
  `docs/originality-and-provenance.md` [G0 #38, G1 #30].
- **Planned already:** ACC-05, the FDS watchdog, in `v3.8.0-plan.md:67` (AO-5
  refines it).
- **Not applicable or dropped:** SNES and GBA items, x-nes, the stale 2025
  AccuracyCoin ranking, the VT03/VT09 OneBus clones, the debugger bugs of other
  emulators, and governance posts.

---

## 8. Sources

- <https://github.com/SourMesen/Mesen2/releases/tag/2.1.1>
- <https://github.com/nesdev-org/MesenAutoUpdate/blob/main/Mesen2.2.0_Changelog.txt>
- <https://github.com/nesdev-org/MesenCE>
- <https://github.com/nesdev-org/MesenCE/releases/tag/2.2.0>
- <https://github.com/nesdev-org/MesenCE/pull/96> (conversation only)
- <https://github.com/100thCoin/AccuracyCoin>
- <https://github.com/100thCoin/AccuracyCoin/commits/main>
- <https://github.com/teaguecl/nes_tengen_rambo1_research>
- <https://github.com/TakuikaNinja/FDS-4030D1-Addr>
- <https://github.com/BrokeStudio/rainbow-net> (`NES/mapper-doc.md` only)
- <https://github.com/bbbradsmith/nes-audio-tests>
- <https://github.com/TASEmulators/fceux/releases/tag/v2.8.0>
- <https://github.com/erspicu/AprNes> (README only; do not read the code)
- <https://www.nesdev.org/wiki/Emulator_tests>
- <https://www.nesdev.org/wiki/PPU_registers>
- <https://www.nesdev.org/wiki/PPU_variants>
- <https://www.nesdev.org/wiki/MMC5_audio>
- <https://www.nesdev.org/wiki/INES_Mapper_016>
- <https://www.nesdev.org/wiki/INES_Mapper_185>
- <https://www.nesdev.org/wiki/RAMBO-1>
- <https://www.nesdev.org/wiki/NES_2.0>
- <https://www.nesdev.org/wiki/NES_2.0_Mapper_595>
- <https://www.nesdev.org/wiki/NES_2.0_Mapper_682>
- <https://www.nesdev.org/wiki/Hori_Track>
- <https://www.nesdev.org/wiki/Family_Computer_Disk_System>
- <https://www.nesdev.org/wiki/User:TakuikaNinja/FDS_Registers>
- <https://www.nesdev.org/wiki/CPU_interrupts>
- <https://www.nesdev.org/wiki/CPU_pin_out_and_signal_description>
- <https://www.nesdev.org/wiki/Tricky-to-emulate_games>
- <https://www.nesdev.org/wiki/APU>
- <https://www.nesdev.org/wiki/APU_DMC>
- <https://www.nesdev.org/wiki/Board_table>
- <https://nesdev.org/wiki/Submapper>
- <https://nesdev.org/wiki/NTSC_video>
- <https://nesdev.org/wiki/PAL_video>
- <https://www.nesdev.org/wiki/PPU_pinout>
- <https://forums.nesdev.org/viewtopic.php?t=24639>
- <https://forums.nesdev.org/viewtopic.php?t=26832>
- <https://forums.nesdev.org/viewtopic.php?t=21352>
- <https://forums.nesdev.org/viewtopic.php?t=26921>
- <https://forums.nesdev.org/viewtopic.php?t=26359>
- <https://forums.nesdev.org/viewtopic.php?t=17841&start=375>
- <https://forums.nesdev.org/viewtopic.php?t=26093>
- <https://forums.nesdev.org/viewtopic.php?t=26732>
- <https://forums.nesdev.org/viewtopic.php?t=24192>
- <https://forums.nesdev.org/viewtopic.php?p=284414>
- <https://forums.nesdev.org/viewtopic.php?p=285135>
- <https://tasvideos.org/7280M>
- <https://retrorgb.com/mister-updates-to-many-cores-released.html>
- Local mirror pages read for this verification (`nesdev_wiki/`, dated
  2026-05-23): `MMC5_audio`, `INES_Mapper_016`, `INES_Mapper_132`,
  `INES_Mapper_184`, `INES_Mapper_185` (a redirect to `CNROM`), `CNROM`,
  `PPU_OAM`, `User_TakuikaNinja_FDS_Registers`. The mirror has no `RAMBO-1` page.
