# Digest findings, group 02 (digests 2026-10-22 to 2026-12-10, 15 digests)

Research agent report, 2026-12-10, saved as written apart from review
corrections, each marked as one where it sits. Research only: no
repository file was edited by the agent. The 11-09 and 12-10 digests had no NES
items, and each digest's RustyNES section (the project's own news) is not
counted.

**Provenance.** Every behaviour fact comes from a NESdev wiki page, forum prose,
a release note, a changelog, or a commit subject quoted in a digest. No emulator
source, commit diff or HDL was opened. Not followed: MesenCE PR #302 and #310,
MAME `0956c79e`, the bsnes and ares commits, and NES_MiSTer. The teaguecl
RAMBO-1 repository contains an `hdl/` directory; under ADR 0037 it is a black
box, and only `rom/`, `docs/` and `results/` may be read.

## Summary

33 NES-relevant items plus 6 cross-system techniques. Of the 33: 5 already in
RustyNES, 10 partial, 3 new ideas, 3 likely defects RustyNES shares (items 10,
13 and 20; 13 is also partial), 13 not applicable. (Review correction, v3.7.4
audit of #707: the item table's Class column gives 5 already, 9 partial
(item 23's composite half included), 2 new (items 22 and 26), 3 likely
defects and 15 not applicable, item 13 counted as both partial and a defect.
The table is the record.)

Top 5:

1. **MMC5 audio clock (likely defect in both cores).** The NESdev MMC5 audio
   page (edited 2026-11-02) says the MMC5 has no frame sequencer: envelope and
   length run on a fixed ~240 Hz clock (M2/7424), and the length counter is
   twice as fast as the APU's. RustyNES clocks them from the 2A03 quarter- and
   half-frame events (`m005_mmc5.rs:1809-1826`). The NSF path and the MiSTer
   goldens inherit this.
2. **FDS DRAM refresh watchdog (`$4030.D1`).** Now fully documented on the wiki
   (Nov 4/8) and verified on hardware. That unblocks ACC-05 in
   `to-dos/plans/v3.8.0-plan.md:67`. The test ROM `4030d1-addr.fds` is already
   in `tests/roms/external/fds-takuikaninja/`, wired as a probe at
   `fds_takuikaninja.rs:131`.
3. **RAMBO-1 (mapper 64).** Hardware-measured findings and six MIT-licensed test
   ROMs with 65 tests (`teaguecl/nes_tengen_rambo1_research`). RustyNES models
   neither the IRQ delays nor the first-clock, A12-filter and power-on rules
   (`m064_rambo1.rs:67-68`). (Review correction: two rules are already
   modelled; see item 13 below.)
4. **Bandai LZ93D50 `$800D` bit 7 (possible defect).** RustyNES ignores the
   direction bit and drives SDA from bit 6 regardless
   (`m016_bandai_fcg.rs:895-908`). A MAME commit subject says SDA must be forced
   high while that bit is set, which fixed Datach *Battle Rush*. The commit was
   not opened.
5. **AccuracyCoin after the `66e87112` pin.** `0e0ebb2`/`48e596f` (DMA Landing
   on Write, now revision-dependent) and `fa5e134` (a return-address fix; the
   NMI/IRQ overlap loop moves from 29489 to 29490 cycles). The test count is
   still 147. This confirms the v3.7.3 re-sync scope; run it under both
   `Cpu2A03Revision` settings.

The report also flags that the taken-branch NMI delay is implemented
(`cpu.rs:759`) but no test pins it, and the comment at `cpu.rs:787-789` says the
quirk is IRQ-only, which contradicts the code; and that
`docs/accuracy-ledger.md:46` describes the FDS watchdog condition incorrectly.

**Classification key:** **already** = RustyNES has it (location cited);
**partial** = some of it exists, or it is planned but not built; **new** =
RustyNES does not have it; **defect?** = a likely accuracy defect RustyNES
shares, needing a red test first; **n/a** = not applicable or not worth acting
on.

## Table of NES-relevant items

| # | Date | Item | Class | Links |
|---|---|---|---|---|
| 1 | 10-22 | The NESdev APU page was rescoped for programmers, and the 2A03 register table was removed | n/a | <https://www.nesdev.org/wiki/APU> |
| 2 | 10-22 | APU DMC page: the units of the pitch table were clarified | already (AccuracyCoin "DMC Playback Rate" passes) | <https://www.nesdev.org/wiki/APU_DMC> |
| 3 | 10-22 | Board table rewritten (+26 KB) | n/a | <https://www.nesdev.org/wiki/Board_table> |
| 4 | 10-22 | HMROM, a draft OPL3 homebrew mapper | n/a | <https://www.nesdev.org/wiki/User:Heemin/HMROM> |
| 5 | 10-22 | Analogue Super Nt+ | n/a | <https://www.analogue.co/mega-sg> |
| 6 | 10-22, 10-28 | Mesen2 archived on 06-04; MesenCE is its successor | partial (consider MesenCE binaries as the black-box oracle) | <https://github.com/nesdev-org/MesenCE> |
| 7 | 10-28 | AccuracyCoin adds "DMC Playback Rate" (147 tests) | already (147/147 at `66e87112`, `docs/STATUS.md:1886`) | <https://github.com/100thCoin/AccuracyCoin> |
| 8 | 10-28, 11-23, 11-26 | AccuracyCoin commits after the pin: `0053e6f`, `836b289`, `0e0ebb2`, `48e596f`, `20c6d23`, `fa5e134` | partial (v3.7.3 re-sync) | <https://github.com/100thCoin/AccuracyCoin/commits/main> |
| 9 | 10-29 | MMC5A die tracing: SL3/CL3 became GPIO; the V-split 3-bit CHR A0-2 counter is disabled; the corrected pulse length table equals the 2A03's | partial (MMC5 length table byte-identical to the APU's, confirmed; MMC5A V-split and `$5207-$520A` not modelled, `m005_mmc5.rs:525`) | <https://forums.nesdev.org/viewtopic.php?t=17841&start=375> |
| 10 | 10-29, wiki 11-02 | MMC5 envelope/length on a fixed ~240 Hz clock (M2/7424); length twice as fast as the APU's | **defect?** (`m005_mmc5.rs:1809-1826`, `docs/apu-2a03.md:486`) | <https://www.nesdev.org/wiki/MMC5_audio> |
| 11 | 11-02 | Palette from a 1985 Toshiba Blackstripe CRT (gamutthingy) | partial (`palette_gen.rs` uses the FCC matrix only; the `.pal` files have no licence, so they cannot be bundled) | <https://forums.nesdev.org/viewtopic.php?t=26093> |
| 12 | 11-02 | SNES Studio, NES OS, RetroGek, Mesen AI-bug-report policy | n/a | <https://forums.nesdev.org/viewtopic.php?t=26918> |
| 13 | 11-05, 11-12 | RAMBO-1: hardware-measured behaviour, six MIT test ROMs, decap | **partial / defect?** (`m064_rambo1.rs:67-68` says the quirks are not modelled) | <https://forums.nesdev.org/viewtopic.php?t=26921>, <https://github.com/teaguecl/nes_tengen_rambo1_research>, <https://www.nesdev.org/wiki/RAMBO-1> |
| 14 | 11-05 | NESRGB, Famicom flash writer, package photos, Opentendo | n/a | <https://forums.nesdev.org/viewforum.php?f=9> |
| 15 | 11-05 | NESCD expansion board, Glitch Boy handheld | n/a | timeextension.com |
| 16 | 11-12 | MMC6 pinout thread (post on 11-08) | n/a (only 2019 content was recoverable) | <https://forums.nesdev.org/viewtopic.php?t=18295> |
| 17 | 11-12 | Badnes 3 emulator announcement | n/a | <https://forums.nesdev.org/viewtopic.php?t=26906> |
| 18 | 11-16, 11-23 | FDS DRAM refresh watchdog: now on the wiki, verified on hardware, MesenCE PR #302 | **partial** (ACC-05 planned for v3.8.0, now unblocked; ROM already local) | <https://www.nesdev.org/wiki/Family_Computer_Disk_System>, <https://www.nesdev.org/wiki/User:TakuikaNinja/FDS_Registers>, <https://forums.nesdev.org/viewtopic.php?t=26359>, <https://github.com/TakuikaNinja/FDS-4030D1-Addr> |
| 19 | 11-16 | Wiki edits: mappers 179, 345, 359 and 016; Bandai FCG pinout; PPU variants; MMC5 | partial (audit needed) | <https://www.nesdev.org/wiki/Special:RecentChanges> |
| 20 | 11-23 | MAME commit subject: LZ93D50 EEPROM I2C write order (SDA forced high while the direction bit is set) | **defect?** (`m016_bandai_fcg.rs:895-908` ignores bit 7) | digest 11-23 only (commit not opened) |
| 21 | 11-23 | MAME VT03/VT09 clone systems | n/a (OneBus not supported; large effort) | digest |
| 22 | 11-26 | FCEUX 2.8.0: RetroAchievements, a Lua source debugger, a profiler, memory-safety fixes | RetroAchievements already; **new**: a guest 6502 profiler and Lua debugging over DAP | <https://github.com/TASEmulators/fceux/releases/tag/v2.8.0> |
| 23 | 11-26 | NES_MiSTer: RAMBO-1/PPU schematic fix, netlist-accurate composite encoder | HDL black box; the RAMBO-1 side is covered by item 13. Composite: partial (LMP88959 and Bisqwit filters exist) | repository page only |
| 24 | 11-26 | FCE Ultra GX 4.0.5; Hades "Classic NES Series" fix | n/a | digest |
| 25 | 11-30 | FCEUX JSON-over-TCP test server and blargg CI | already (`rustynes-test-harness`, the MCP server) | digest |
| 26 | 11-30 | Mapper 595 (NES-4MROM-512), MesenCE PR #310 | **new** | <https://www.nesdev.org/wiki/NES_2.0_Mapper_595> |
| 27 | 11-30 | Mesen2 heap overflow in its IPS RLE handler | partial (`frontend/src/patch.rs:197-220` is bounds-checked, but there is **no patch fuzz target**) | digest |
| 28 | 11-30 | ares Vs. System ROM loading | n/a | digest |
| 29 | 12-03 | TetaNES: a taken branch delays NMI like IRQ | already (`cpu.rs:759`, marked "EXPERIMENT"), but no test pins it and the comment at `cpu.rs:787-789` contradicts the code | <https://www.nesdev.org/wiki/CPU_interrupts> |
| 30 | 12-03 | TetaNES: branch targets computed on the unsigned PC | already (nestest 0-diff) | digest |
| 31 | 12-03 | TetaNES mapper sweep and 1.0 API freeze | n/a | crates.io |
| 32 | 12-03 | Homebrew *Estique II* | n/a | digest |
| 33 | 12-10 | FCEUX Scale2x and palette editor | n/a | digest |

## Cross-system techniques

| # | Item | Class |
|---|---|---|
| X1 | Stella: the RNG was reseeded from the wall clock, and save states now refuse a mismatched controller type | already (determinism contract); check that Zapper and Four Score states mismatch cleanly |
| X2 | SMS_MiSTer: save states now keep switched-out SRAM banks | already (sibling `state-coverage-gate`, oracle v5 tail) |
| X3 | ares PS1 fixes driven by psx-spx hardware tests | already (house practice) |
| X4 | Gearsystem bitplane lookup table | n/a without a profile |
| X5 | jgenesis TH-pin and controller-counter debug view | new, small (an NES strobe/shift-register view) |
| X6 | jgenesis mid-scanline register latch | n/a |

## 1. MMC5 audio on a fixed ~240 Hz clock (likely shared defect)

**Source: the MMC5 audio wiki page (edited 2026-11-02).** "MMC5 does not have an
equivalent frame sequencer (APU $4017); envelope and length counter are fixed to
a 240Hz update rate." "Length counter operates twice as fast as the APU length
counter (might be clocked at the envelope rate)." The rate is about M2/7424 =
241.079 Hz; that figure comes from die images, with no bench test. The MMC5A
thread (t=17841) raised the same question on 11-02.

**RustyNES today.** `m005_mmc5.rs:1809-1826` clocks the envelopes on the 2A03
quarter frame and the length counters on the half frame, so MMC5 lengths run at
half the documented rate and follow `$4017` mode and its reset phase.
`docs/apu-2a03.md:486` documents this as intended. The NSF path reuses
`Mmc5Audio` (`nsf_expansion.rs:150`), and the MiSTer goldens come from the
oracle, so the sibling likely shares it too.

**Affected software:** Akumajou Densetsu, Just Breed, Shin 4 Nin Uchi Mahjong,
and MMC5 NSFs.

**Test ROMs:** none found. bbbradsmith `nes-audio-tests` is freely
redistributable but has only `db_mmc5`, which tests volume; the local
`tests/roms/mmc5` ROMs do not cover audio.

**Assessment.** Benefit high. Effort S in the oracle; S to M in the sibling
(RTL, goldens, ladders). Risk low to medium: the 7424 divider is not
bench-confirmed, and the reset phase is undocumented, so seed it
deterministically. Provenance: implementable from documentation alone.

**Next step.** (1) A red unit test: an MMC5 length expires on its own M2/7424
divider in every `$4017` mode. (2) Implement the divider stepped per CPU cycle
and drop the dependency on `notify_frame_event`. (3) Raise `EMULATION_EPOCH`.
(4) A ledger note: "7424 from die images". (5) Optionally a homebrew probe that
polls `$5015` bit 0 against a cycle count, to confirm on hardware.

**Gate.** The new tests pass; AccuracyCoin stays 147/147; MMC5 audio snapshots
are re-blessed with the epoch rise; the sibling's MMC5 stems are re-exported and
its ladders are green.

## 2. FDS DRAM refresh watchdog (unblocks ACC-05)

**Source: the FDS wiki and User:TakuikaNinja/FDS_Registers (edited 2026-11-04
and 11-08).** A 7-bit refresh counter resets to 0 while `$4023.D0 = 0`; it
increments on every CPU cycle that accesses memory outside PRG-RAM and pauses on
PRG-RAM accesses. A 12-bit CPU-cycle timer resets to 4095 while D0 = 0; it
reloads with 3245 when the refresh counter overflows, otherwise it decrements
every cycle. An IRQ is raised on underflow while `$4023.D7 = 1`; both counters
keep running while the IRQ is asserted. Acknowledgement: clearing D7
acknowledges the IRQ and disables further ones without touching the counters;
reading `$4030` acknowledges every FDS IRQ except the byte-transfer flag; D0 = 0
disables the source, which also acknowledges it.

**Origin.** TakuikaNinja verified it on a Sharp Twin Famicom; SCSR found the
watchdog on a die scan; the timing matches the Hitachi HM48416AP-12 datasheet.

**Software that depends on it.** FDS *Super Mario Bros.* trips it constantly,
which matters for Minus World and ACE TASes. Games that do everything in NMI use
a 128-pass RAM-read loop to keep it fed. The *Sailor Fuku Bishoujo Zukan* games
crash from a nested watchdog IRQ; this is a game bug, so it is a useful negative
test.

**RustyNES today.** The watchdog is not modelled (`docs/accuracy-ledger.md:46`;
ACC-05 in the v3.8.0 plan, gated on published research). The ledger row should
be corrected: the counters *reset* while D0 = 0, and the IRQ requires D7 = 1.
`tests/roms/external/fds-takuikaninja/4030d1-addr.fds` and `4023-test.fds` are
already probed in `fds_takuikaninja.rs:113-132`, with snapshots.

**Test ROM licences.** FDS-4030D1-Addr has no licence, so it stays in the
gitignored `external/` directory. `fdsirqtestsV7_patched.fds` is present
locally; the wiki does not say whether it covers the watchdog.

**Assessment.** Effort M in the oracle (bus-access classification, IRQ, save
state, epoch rise) plus M in the sibling. Risk medium, because FDS frames move.
Do not model the analog decay: it varies by adapter. Provenance:
implementable from documentation alone; do not open the MesenCE PR.

**Next step.** (1) Fix the ledger row. (2) Red tests for the reset values, the
3245 reload, the D7 gate and the three acknowledge paths. (3) Make the
`4030d1-addr` probe assert that no `XXXX` return addresses are shown (the ROM's
README says `XXXX` appears when the watchdog is absent). (4) Fold it into the
v3.8.0 row-5a FDS pass with one epoch rise.

**Gate.** The 4030d1-addr snapshot is pinned; fdsirqtests v7 shows no
regression; FDS SMB is stable with the watchdog on; the sibling's FDS goldens are
re-exported and its FDS ladder is green.

## 3. RAMBO-1: hardware-verified MIT test ROMs

**Source: forum thread t=26921 (latest post 2026-11-09).** teaguecl measured a
real chip with a logic analyzer; Furrtek decapped it. Findings:

- After a `$C001` write, the first real clock loads the latch unchanged. The
  thread asks for the wiki's "ORed with 1" note to be removed.
- A12 rule: if A12 has been low for 16 or more M2 cycles at the `$C001` write,
  the first rising edge is not counted, and the IRQ fires on the second edge.
- Reload: a 4-bit counter at 16 becomes 17, and the 8-bit counter loads at the
  next real clock.
- CPU-cycle mode: the first clock comes 5 M2 cycles after `$C001`, not 4. /IRQ
  asserts 1 M2 after the zero clock.
- Registers R6, R7 and RF use bits 0-4 only. R8 and R9 are writable with K = 0
  and keep their values.
- Power-on state: PRG banks read `$1F`, mirroring is vertical, the latch is
  `$FF`, and /IRQ is asserted until `$E000` is written.

The wiki (edited 11-16) adds that scanline-mode IRQs fire two M2 falls after the
A12 rise, cycle-mode IRQs fire one M2 later than naive, and `$A001-$BFFF` have
no function.

**Test ROMs.** `github.com/teaguecl/nes_tengen_rambo1_research` holds six ROMs
with 65 tests, all verified on hardware:

| ROM | Covers |
|---|---|
| g1_power_on | power-on state |
| g2_banking | PRG/CHR banking |
| g3_bus | register decoding and bus behaviour |
| g4_cpu_irq | CPU-cycle IRQ mode |
| g5_a12_irq | A12 (scanline) IRQ |
| g6_raster | IRQ during real rendering |

Licences: code MIT, docs CC BY 4.0, hardware CERN-OHL-P. Do not open its `hdl/`
directory.

**RustyNES today.** `m064_rambo1.rs:67-68` says the reload kick and the
one-cycle assertion delay are "not separately modelled". A 4-cycle prescaler
exists, reset on `$C001`. None of the newer findings is modelled. (Review
correction, 2026-12-10: two rules are already modelled: the first clock after
`$C001` loads the latch unchanged, and R8/R9 keep their values when written with
K=0. The other findings still apply; wave 2B of v3.7.4 measures all of them
against the teaguecl suite.) The sibling
likely shares this; NES_MiSTer's own RAMBO-1 fix is HDL and off-limits. The
NewRisingSun heuristics in the thread were derived from emulators, so they are
not facts to adopt.

**Assessment.** Benefit high (Skull & Crossbones, Klax, Hard Drivin', Shinobi,
Rolling Thunder). Effort M. Risk medium: re-check the CHANGELOG:3430
reload-on-0 change against g5.

**Next step.** (1) Commit the ROMs to `tests/roms/rambo1/` with a REUSE MIT
entry and a line in `LICENSES.md`. (2) Read `rom/README.md` for how results are
reported. (3) Record the baseline. (4) Fix one finding per commit, red first.

**Gate.** All 65 tests pass; the RAMBO-1 coverage rows are re-blessed with the
epoch rise; the sibling gets six new stems.

## 4. Bandai LZ93D50 `$800D` direction bit (possible defect)

**Source.** A MAME commit subject from 11-18 says SDA must be forced high while
the direction bit is set; the fix made Datach *Battle Rush* work (the commit was
not opened). The INES Mapper 016 wiki page (edited 11-14) gives bit 5 = SCL,
bit 6 = SDA and bit 7 = "Direction bit (1=Enable Read)", and defers to the I2C
and 24C02 datasheets. On an open-drain bus, a master that has released the line
cannot pull it low.

**RustyNES today.** `m016_bandai_fcg.rs:895-908` passes bit 6 through whatever
bit 7 is, for both the 24C02 and the Datach X24C01, so writing bit 7 = 1 and
bit 6 = 0 while SCL is high produces a spurious START or STOP. Battle Rush boots
in the snapshots, so the risk is mostly in the save and EEPROM paths.

**Assessment.** Effort S. Risk low. Provenance: the I2C spec and the datasheets.

**Next step.** (1) A red unit test. (2) Derive `sda_effective = bit6 || bit7`
from the datasheet semantics, not from MAME. (3) An EEPROM write-then-read movie
on Battle Rush and one LZ93D50 24C02 title.

**Gate.** The unit test passes; the EEPROM survives a round trip across power
cycles; no other snapshot changes (raise the epoch if one does).

## 5. AccuracyCoin after `66e87112` (v3.7.3)

Commits since the pin: `0e0ebb2` and `48e596f` (11-13), DMA Landing on Write,
now with 2A03 revisions that have a 3-APU-cycle load-DMA delay; `fa5e134`
(11-23), a `CopyReturnAddressToByte0` high-byte fix, the NMI/IRQ overlap loop
moving from 29489 to 29490 cycles, and `TEST_NmiAndIrq` moved off a page cross;
smaller typo and comment changes (`0053e6f`, `836b289`, `20c6d23`) and a
CONTRIBUTING file added then deleted (`f7d09e7`, `a4807f1`). The test count is
still 147.

**Next step.** Re-sync. Run the suite under both `Cpu2A03Revision::Rp2A03G` and
`Rp2A03H` (`hardware_options.rs:377`), and update the `rom_fnv` column.

**Gate.** 147/147 on both revisions, in the oracle and in the sibling ladder.

## 6. The taken-branch NMI delay is not pinned by a test

TetaNES 0.18 states the rule, and the wiki says "Interrupts are ... not [polled]
before the third CPU cycle on a taken branch." No test ROM covers the NMI case;
`cpu_interrupts_v2` covers only IRQ. RustyNES implements the rule at
`cpu.rs:759-772` as an "EXPERIMENT", but the comment at `cpu.rs:787-789` says
the quirk is IRQ-only, and no test covers NMI.

**Next step.** (1) A unit test plus a mutant. (2) Fix the comment. (3) Document
the rule in `docs/cpu-6502.md`. Effort S.

**Gate.** The new test and its mutant behave as expected; nestest and
`cpu_interrupts_v2` are unchanged.

## 7. Mapper 595 (NES-4MROM-512)

What the wiki describes (page dated 2025-09-12): 512 KiB flash (SST39SF040), a
16 KiB switchable window at `$8000` with the last bank fixed; 8 KiB of PRG-RAM;
16 KiB of CHR-RAM, which also holds the four nametables; PRG banking at `$C000+`
through a 5-bit shift register (bit 0 is shifted in on every write, there is no
reset bit, and the register is always live); flash writes at `$8000-$BFFF` work
as on UNROM 512.

**Next step.** Write `m595_4mrom.rs`, reusing the mapper-30 flash logic, with
unit tests. Do not read the MesenCE PR. Effort S.

## 8. Fuzz target for patch parsing

Mesen2 fixed an IPS RLE heap overflow, and FCEUX fixed parser memory-safety
bugs. RustyNES's `patch.rs` is bounded (`checked_add`, a 64 MiB output cap), but
`fuzz/fuzz_targets/` has no patch target.

**Next step.** Add a `patch_apply` target covering IPS (with RLE records), BPS
and UPS. Effort S. **Gate:** 10 minutes of fuzzing with no crash.

## 9. Guest 6502 profiler and Lua debugging (from FCEUX 2.8.0)

RustyNES has `callstack.rs`, but `perf_panel.rs` measures the host, not the
emulated code.

- **(a) Guest profiler.** Count inclusive and exclusive cycles per JSR target and
  per interrupt handler, and expose them over DAP and MCP. Effort M. **Gate:**
  the per-frame totals equal the frame's CPU cycle count, and the build without
  the feature is byte-identical.
- **(b) Lua debugging.** Use mlua debug hooks to expose Lua scripts as a second
  DAP thread, native backend only. Effort M to L.

## 10. Smaller audit items

- Compare the 2026-11 wiki edits against RustyNES: mappers 179, 345, 359 and
  016, and the MMC5 page.
- PPU variants (edited 11-13): palette RAM and OAMDATA are unreadable on
  RP2C02E-0 and earlier, RP2C03B, RC2C05-99 and the WDL "6528". RustyNES's
  `PpuRevision` has only G and H; check how Vs. RGB titles behave.
- Add presets to `palette_gen` using TV decoder matrices from chip datasheets,
  such as the CXA1870S. Do not bundle the Blackstripe `.pal` files, which have no
  licence.
- An optional MMC5A revision: `$5010` bit 0 reads 1, and the V-split CHR A0-2
  counter is disabled.
- A debugger view of each controller's strobe and shift register, from jgenesis.

## Firewall notes

- Never open: MesenCE PR #302 or #310, the MAME LZ93D50 commit, NES_MiSTer, or
  `teaguecl/.../hdl/`.
- The teaguecl ROMs are MIT-licensed and can be committed.
- Keep the TakuikaNinja FDS ROMs and the Blackstripe palettes local; neither
  states a licence.

## Sources

- <https://www.nesdev.org/wiki/MMC5_audio>
- <https://forums.nesdev.org/viewtopic.php?t=17841&start=375>
- <https://www.nesdev.org/wiki/Family_Computer_Disk_System>
- <https://www.nesdev.org/wiki/User:TakuikaNinja/FDS_Registers>
- <https://forums.nesdev.org/viewtopic.php?t=26359>
- <https://github.com/TakuikaNinja/FDS-4030D1-Addr>
- <https://forums.nesdev.org/viewtopic.php?t=26921>
- <https://github.com/teaguecl/nes_tengen_rambo1_research>
- <https://www.nesdev.org/wiki/RAMBO-1>
- <https://www.nesdev.org/wiki/INES_Mapper_016>
- <https://github.com/100thCoin/AccuracyCoin/commits/main>
- <https://www.nesdev.org/wiki/CPU_interrupts>
- <https://www.nesdev.org/wiki/NES_2.0_Mapper_595>
- <https://www.nesdev.org/wiki/PPU_variants>
- <https://forums.nesdev.org/viewtopic.php?t=26093>
- <https://forums.nesdev.org/viewtopic.php?t=18295>
- <https://github.com/TASEmulators/fceux/releases/tag/v2.8.0>
- <https://github.com/bbbradsmith/nes-audio-tests>
