# Test ROM provenance and licensing

All ROMs vendored under `tests/roms/` are homebrew test programs written
specifically for the purpose of validating NES emulator implementations.
Some carry a licence (MIT, zlib, the FSF all-permissive licence, Brad Smith's
own grant); for the others no licence was found (see the correction below).
No commercial Nintendo software is bundled. End users who want to test
against commercial dumps they own should drop them in
`tests/roms/external/` (gitignored).

The corpus below was sourced from
`https://github.com/christopherpow/nes-test-roms` (commit at clone time
on the build host). Each individual ROM has its own author; aggregator
status of the GitHub repository does not change any underlying terms.

**Correction, 2026-11-15.** Until 2026-11-15 this file stated that blargg's
suites, kevtris's `nestest` and the ROMs mirrored from
`christopherpow/nes-test-roms` (`nes-test-roms/`, `mmc5/`, `m22/`,
`mmc1_a12/`) are public domain. No public-domain dedication and no licence
was found for them. What was checked: the suites' own readme files (the one
vendored here, `blargg/mmc3_test/readme.txt`, ends with the author's name and
states no terms), the NESdev wiki page this file cited
(<https://www.nesdev.org/wiki/Emulator_tests>, which states no licence or
public-domain status), kevtris's `nestest.txt` (no terms), and
`christopherpow/nes-test-roms`, which has **no LICENSE and no README** (so the
"aggregator's root README" this file cited does not exist). These ROMs are
kept as widely mirrored test material and labelled `LicenseRef-NoStatedLicense`
in `REUSE.toml` (text in `LICENSES/LicenseRef-NoStatedLicense.txt`): copyright
stays with their authors, RustyNES grants no licence to them, and the GPL does
not cover them. The "No licence stated" cells below were "Public domain" until
that date.

## blargg's NES test ROMs (Shay Green, `gblargg@gmail.com`)

Shay Green ("blargg") wrote these NES test ROM suites for emulator
authors. The accompanying `readme.txt` for each suite identifies him as
the author and contains no usage restrictions, and no licence grant either.
The suites are widely mirrored and redistributed. This file used to say they
were released into the public domain, citing the NESdev wiki
(`https://www.nesdev.org/wiki/Emulator_tests`); that page states no such
thing (see the correction above).

The following ROMs are vendored:

| File | Suite | Source path in nes-test-roms | Mapper | Author | License |
|------|-------|------------------------------|--------|--------|---------|
| `assorted/cpu_timing_test.nes` | CPU timing | `cpu_timing_test6/cpu_timing_test.nes` | NROM (0) | blargg | No licence stated |
| `assorted/branch_timing_1_basics.nes` | Branch timing | `branch_timing_tests/1.Branch_Basics.nes` | NROM (0) | blargg | No licence stated |
| `assorted/branch_timing_2_backward.nes` | Branch timing | `branch_timing_tests/2.Backward_Branch.nes` | NROM (0) | blargg | No licence stated |
| `assorted/branch_timing_3_forward.nes` | Branch timing | `branch_timing_tests/3.Forward_Branch.nes` | NROM (0) | blargg | No licence stated |
| `assorted/oam_read.nes` | OAM | `oam_read/oam_read.nes` | NROM (0) | blargg | No licence stated |
| `assorted/oam_stress.nes` | OAM | `oam_stress/oam_stress.nes` | NROM (0) | blargg | No licence stated |
| `assorted/cpu_reset_ram_after_reset.nes` | CPU reset | `cpu_reset/ram_after_reset.nes` | NROM (0) | blargg | No licence stated |
| `assorted/cpu_reset_registers.nes` | CPU reset | `cpu_reset/registers.nes` | NROM (0) | blargg | No licence stated |
| `assorted/apu_01_len_ctr.nes` | APU 2005-07-30 | `blargg_apu_2005.07.30/01.len_ctr.nes` | NROM (0) | blargg | No licence stated |
| `assorted/apu_02_len_table.nes` | APU 2005-07-30 | `blargg_apu_2005.07.30/02.len_table.nes` | NROM (0) | blargg | No licence stated |
| `blargg/instr_test_v5/01-basics.nes` ... `16-special.nes` | instr_test-v5 sub-ROMs | `instr_test-v5/rom_singles/*.nes` | MMC1 (1) | blargg | No licence stated |
| `blargg/instr_test_v5/all_instrs.nes` | instr_test-v5 single | `instr_test-v5/all_instrs.nes` | MMC1 (1) | blargg | No licence stated |
| `blargg/instr_test_v5/official_only.nes` | instr_test-v5 single | `instr_test-v5/official_only.nes` | MMC1 (1) | blargg | No licence stated |
| `blargg/instr_misc/instr_misc.nes` + `01-abs_x_wrap`..`04-dummy_reads_apu` | instr_misc (aggregate + 4 sub-ROMs) | `instr_misc/{instr_misc.nes,rom_singles/*.nes}` | MMC1 (1) | blargg | No licence stated (T-71-003) |
| `blargg/instr_timing/instr_timing.nes` + `1-instr_timing`/`2-branch_timing` | instr_timing (aggregate + 2 sub-ROMs) | `instr_timing/{instr_timing.nes,rom_singles/*.nes}` | MMC1 (1) | blargg | No licence stated (T-71-003) |
| `blargg/branch_timing_tests/*.nes` | Branch timing | `branch_timing_tests/*.nes` | NROM (0) | blargg | No licence stated |
| `blargg/cpu_timing_test6/cpu_timing_test.nes` | CPU timing | `cpu_timing_test6/cpu_timing_test.nes` | NROM (0) | blargg | No licence stated |
| `blargg/ppu_vbl_nmi/01-vbl_basics.nes` ... `10-even_odd_timing.nes` | PPU VBL/NMI timing (10 sub-ROMs) | `ppu_vbl_nmi/rom_singles/*.nes` | NROM (0) | blargg | No licence stated |
| `blargg/ppu_open_bus/ppu_open_bus.nes` | PPU open bus | `ppu_open_bus/ppu_open_bus.nes` | NROM (0) | blargg | No licence stated |
| `blargg/cpu_dummy_reads/cpu_dummy_reads.nes` | CPU dummy reads | `cpu_dummy_reads/cpu_dummy_reads.nes` | NROM (0) | blargg | No licence stated |
| `blargg/cpu_dummy_writes/cpu_dummy_writes_oam.nes` | CPU dummy writes (OAM) | `cpu_dummy_writes/cpu_dummy_writes_oam.nes` | NROM (0) | blargg | No licence stated |
| `blargg/cpu_dummy_writes/cpu_dummy_writes_ppumem.nes` | CPU dummy writes (PPU memory) | `cpu_dummy_writes/cpu_dummy_writes_ppumem.nes` | NROM (0) | blargg | No licence stated |
| `blargg/sprite_overflow_tests/1.Basics.nes` ... `5.Emulator.nes` | Sprite overflow (5 sub-ROMs) | `sprite_overflow_tests/*.nes` | NROM (0) | blargg | No licence stated |
| `blargg/sprite_hit_tests/01.basics.nes` ... `11.edge_timing.nes` | Sprite-zero hit (11 sub-ROMs) | `sprite_hit_tests_2005.10.05/*.nes` | NROM (0) | blargg | No licence stated |
| `blargg/apu_test/1-len_ctr.nes` ... `8-dmc_rates.nes` | APU register I/O + DMC (8 sub-ROMs) | `apu_test/rom_singles/*.nes` | NROM (0) | blargg | No licence stated |
| `blargg/apu_mixer/{square,triangle,noise,dmc}.nes` | APU non-linear mixer (4 sub-ROMs) | `apu_mixer/*.nes` | NROM (0) | blargg | No licence stated |
| `nes-test-roms/pal_apu_tests/{01.len_ctr,02.len_table,03.irq_flag,04.clock_jitter,05.len_timing_mode0,06.len_timing_mode1,07.irq_flag_timing,08.irq_timing,10.len_halt_timing,11.len_reload_timing}.nes` | APU length/frame-IRQ/timing — **PAL-calibrated** (10 sub-ROMs; on-screen `PASSED`/`FAILED: #n` verdict, no `$6000` protocol) | `pal_apu_tests/*.nes` | NROM (0) | blargg | No licence stated |
| `blargg/dmc_dma_during_read4/{dma_2007_read,dma_2007_write,dma_4016_read,double_2007_read,read_write_2007}.nes` | DMC DMA + register-readout bug (5 sub-ROMs) | `dmc_dma_during_read4/*.nes` | NROM (0) | blargg | No licence stated |
| `blargg/cpu_interrupts_v2/1-cli_latency.nes` ... `5-branch_delays_irq.nes` | CPU interrupt timing (5 sub-ROMs) | `cpu_interrupts_v2/rom_singles/*.nes` | NROM (0) | blargg | No licence stated |
| `blargg/mmc3_test_2/1-clocking.nes` ... `6-MMC3_alt.nes` | MMC3 IRQ + banking validation (6 sub-ROMs; modern $6000 protocol) | `mmc3_test_2/rom_singles/*.nes` | MMC3 (4) | blargg | No licence stated |
| `blargg/mmc3_test/1-clocking.nes` ... `6-MMC6.nes` | MMC3/MMC6 IRQ counter (6 sub-ROMs; older v1 suite, same $6000 protocol) | `mmc3_test/*.nes` | MMC3 / MMC6 (4) | blargg / kevtris | No licence stated |
| `blargg/mmc3_irq_tests/1.Clocking.nes` ... `6.MMC3_rev_B.nes` | MMC3 IRQ counter (6 sub-ROMs; older visual-only protocol) | `mmc3_irq_tests/*.nes` | MMC3 (4) | blargg / kevtris | No licence stated |

## kevtris

| File | Source | Mapper | Author | License |
|------|--------|--------|--------|---------|
| `nestest/nestest.nes` | `other/nestest.nes` (kevtris, 2004) | NROM (0) | kevtris | No licence stated |
| `nestest/nestest.log` | `other/nestest.txt` (Nintendulator-generated) | n/a | kevtris / Nintendulator | No licence stated |

`nestest` was written by kevtris specifically for emulator validation and
is distributed together with the matching Nintendulator-generated golden
log. This file used to say both were released into the public domain; the
canonical source, `https://www.qmtpro.com/~nes/misc/nestest.txt`, names the
author ("By: Kevin Horton", V1.00, 09/06/04) and states no licence.

## MMC5 mapper test ROMs

| File | Source | Mapper | Author | License |
|------|--------|--------|--------|---------|
| `mmc5/mapper_mmc5test_v1.nes` | `mmc5test/mmc5test_v1.nes` | MMC5 (5) | Various (`christopherpow/nes-test-roms` aggregator) | No licence stated (the aggregator has no README) |
| `mmc5/mapper_mmc5test_v2.nes` | `mmc5test/mmc5test_v2.nes` | MMC5 (5) | Various | No licence stated |
| `mmc5/mapper_mmc5exram.nes` | `mmc5test/mmc5exram.nes` | MMC5 (5) | Quietust (on screen) | No licence stated |

These suites exercise MMC5 bank switching, ExRAM modes (00 nametable / 01
ExGrafix attributes / 10 general RAM / 11 read-only), PRG banking modes,
CHR banking, and the scanline IRQ counter. They are aggregated in the
`mmc5test` directory of `nes-test-roms`. This file used to say the
aggregator's root README places the collection under public-domain terms;
the aggregator has no README. `mapper_mmc5exram.nes` names its author on
screen ("Written by Quietust").

## Holy Mapperel (Damian Yerrick / Tepples)

| File | Source | Mapper | Author | License |
|------|--------|--------|--------|---------|
| `holy_mapperel/M0_P32K_CR8K_V.nes` | `holy-mapperel-bin-0.02.7z/testroms/M0_P32K_CR8K_V.nes` | NROM (0) | Damian Yerrick | zlib |
| `holy_mapperel/M0_P32K_CR32K_V.nes` | as above | NROM (0) | Damian Yerrick | zlib |
| `holy_mapperel/M1_P128K_CR8K.nes` | as above | MMC1 (1) | Damian Yerrick | zlib |
| `holy_mapperel/M1_P128K_C32K.nes` | as above | MMC1 (1) | Damian Yerrick | zlib |
| `holy_mapperel/M2_P128K_CR8K_V.nes` | as above | UxROM (2) | Damian Yerrick | zlib |
| `holy_mapperel/M3_P32K_C32K_H.nes` | as above | CNROM (3) | Damian Yerrick | zlib |
| `holy_mapperel/M4_P128K_CR8K.nes` | as above | MMC3 (4) | Damian Yerrick | zlib |
| `holy_mapperel/M4_P128K_CR32K.nes` | as above | MMC3 (4) | Damian Yerrick | zlib |
| `holy_mapperel/M4_P256K_C256K.nes` | as above | MMC3 (4) | Damian Yerrick | zlib |
| `holy_mapperel/M7_P128K_CR8K.nes` | as above | AxROM (7) | Damian Yerrick | zlib |
| `holy_mapperel/M9_P128K_C64K.nes` | as above | MMC2 (9) | Damian Yerrick | zlib |
| `holy_mapperel/M10_P128K_C64K_W8K.nes` | as above | MMC4 (10) | Damian Yerrick | zlib |
| `holy_mapperel/M10_P128K_C64K_S8K.nes` | as above | MMC4 (10) | Damian Yerrick | zlib |
| `holy_mapperel/M34_P128K_CR8K_H.nes` | as above | M34 (34) | Damian Yerrick | zlib |
| `holy_mapperel/M66_P64K_C16K_V.nes` | as above | GxROM (66) | Damian Yerrick | zlib |
| `holy_mapperel/M69_P128K_C64K_W8K.nes` | as above | FME-7 (69) | Damian Yerrick | zlib |
| `holy_mapperel/M69_P128K_C64K_S8K.nes` | as above | FME-7 (69) | Damian Yerrick | zlib |
| `holy_mapperel/M1_P512K_CR8K_S8K.nes` | built from the v0.02 tag (`c022622`), see below | MMC1 SUROM (1) | Damian Yerrick | zlib |
| `holy_mapperel/M1_P512K_CR8K_S32K.nes` | built from the v0.02 tag (`c022622`), see below | MMC1 SXROM (1) | Damian Yerrick | zlib |
| `holy_mapperel/README.md` | as above | n/a | Damian Yerrick | zlib |
| `holy_mapperel/CHANGES.txt` | as above | n/a | Damian Yerrick | zlib |

Source URL: <https://github.com/pinobatch/holy-mapperel> (release v0.02,
2018-09-29). The two 512 KiB MMC1 images (v2.7.2) are not in
the binary release; they were built from the `v0.02` tag with its own
`make_roms.py` (cc65 2.19, Python 3.14; one line patched in the build tool:
`from collections import Sequence` -> `collections.abc`, required since Python
3.10, which changes no ROM byte). That build reproduces all 17 release ROMs
above **byte-for-byte**, which is the evidence the two new images come from
the same program. README's "Legal" section states <!-- REUSE-IgnoreStart -->"Copyright 2013-2017
Damian Yerrick / Available under zlib License."<!-- REUSE-IgnoreEnd --> The zlib license is
permissive: redistribution requires only that the origin not be
misrepresented and that altered source versions be clearly marked.

These ROMs are cartridge-PCB-assembly tests that detect the mapper via
mirroring tests, then size PRG/CHR and exercise bank reachability.
Output is **visual** (on-screen text + Morse-coded audio beeps), not
the blargg `$6000` status protocol — so the integration tests in
`crates/rustynes-test-harness/tests/holy_mapperel.rs` are smoke gates.

The Holy Mapperel ROMs for mappers 28, 78.3, 118, and 180 are also committed
under `extra/mappers/` (same Damian Yerrick zlib license) for manual
investigation; see "Additional committed test-ROM directories" below.

## Tengen RAMBO-1 hardware suite (Chris Teague)

| File | Source | Mapper | Author | License |
|------|--------|--------|--------|---------|
| `rambo1/g1_power_on.nes` ... `g6_raster.nes` (six ROMs, 65 tests) | `teaguecl/nes_tengen_rambo1_research`, `rom/build/` at `19f06123a05d8d8e183a13dec31d9b6ef19f3554` | RAMBO-1 (64) | Chris Teague | MIT |
| `rambo1/LICENSE` | the repository's top-level `LICENSE` | n/a | Chris Teague | MIT |

Source URL: <https://github.com/teaguecl/nes_tengen_rambo1_research>. The
repository licenses its code, firmware, test ROM sources and build files under
MIT and its documents and measurements (`docs/`, `results/`) under CC BY 4.0;
only the six built test ROMs are committed here, byte-identical to the
upstream images (the MD5 sums in its top-level README match). Every test was
run on a real RAMBO-1 (337006) in an NTSC console. Each ROM reports through
`$0300` (status), `$0301-$0303` (signature `DE B0 61`) and a zero-terminated
ASCII report from `$0304`; `crates/rustynes-test-harness/tests/rambo1.rs`
decodes the report into its 65 per-test verdicts. Only the repository's
`rom/`, `docs/` and `results/` trees may be read; its `hdl/` tree and
everything else in it are a black box (ADR 0037, MD-5 in
`docs/agents/provenance-firewall.md`). The top-level `LICENSE`,
`LICENSE-docs.md` and `README.md` (the MD5 table) were also read, outside
that allowance; `rambo1/README.md` records exactly what was read. The ROM
identity is re-derived from `rom/` alone (a rebuild with ca65/ld65 V2.19 is
byte-identical); the licence rests on the top-level `LICENSE`, read under MD-5 as
amended by the maintainer on 2026-12-11 (top-level licence files and READMEs
are readable metadata).

## DPCM Letterbox (Damian Yerrick / Tepples)

| File | Source | Mapper | Author | License |
|------|--------|--------|--------|---------|
| `dpcmletterbox/dpcmletterbox.nes` | `dpcmletterbox/dpcmletterbox.nes` | NROM (0) | Damian Yerrick | Permissive (royalty-free) |
| `dpcmletterbox/README.txt` | as above | n/a | Damian Yerrick | Permissive |
| `dpcmletterbox/CHANGES.txt` | as above | n/a | Damian Yerrick | Permissive |

This homebrew abuses the NTSC NES's DPCM sample-playback hardware as a
scanline timer to split the screen twice **without** a mapper-generated
IRQ — driven entirely by the DMC's "sample finished" IRQ cadence and a
sprite-0-hit timing reference. It is therefore a sensitive
cycle-accuracy + DMC-IRQ-timing sentinel: any drift in DMC rate timing,
sprite-0 hit dot, or the NMI↔DMC phase shows up as a moved raster split
(a changed framebuffer hash). README "Legal" section: <!-- REUSE-IgnoreStart -->"Copyright 2010
Damian Yerrick / Copying and distribution ... permitted in any medium
without royalty provided the copyright notice ... preserved."<!-- REUSE-IgnoreEnd --> Wired as a
deterministic frame-hash visual smoke (no input) in
`crates/rustynes-test-harness/tests/tasvideos_extended.rs`.

## AccuracyCoin (100thCoin / Chris Siebert)

| File | Source | Mapper | Author | License |
|------|--------|--------|--------|---------|
| `accuracycoin/AccuracyCoin.nes` | `AccuracyCoin.nes` at repo root | NROM (0) | Chris Siebert (100thCoin) | MIT |
| `accuracycoin/LICENSE` | as above | n/a | Chris Siebert | MIT |
| `AccuracyCoin/sub-tests/controller-strobing.nes` | derived from upstream `AccuracyCoin.asm` (suite 13 / test 7 — `TEST_ControllerStrobing`) | NROM (0) | derivative of Chris Siebert (100thCoin) | MIT (inherits upstream) |
| `AccuracyCoin/sub-tests/implied-dummy-reads.nes` | derived from `AccuracyCoin.asm` (suite 19 / test 1 — `TEST_ImpliedDummyRead`) | NROM (0) | derivative of Chris Siebert | MIT (inherits) |
| `AccuracyCoin/sub-tests/frame-counter-irq.nes` | derived from `AccuracyCoin.asm` (suite 13 / test 2 — `TEST_FrameCounterIRQ`) | NROM (0) | derivative of Chris Siebert | MIT (inherits) |
| `AccuracyCoin/sub-tests/apu-reg-activation.nes` | derived from `AccuracyCoin.asm` (suite 13 / test 6 — `TEST_APURegActivation`) | NROM (0) | derivative of Chris Siebert | MIT (inherits) |

The sub-test ROMs under `AccuracyCoin/sub-tests/` (34 in total; the four
with dedicated Rust regression tests are tabulated above, and the rest follow
the identical build + MIT-inheritance pattern) are derivative
works produced by patching the upstream `AccuracyCoin.asm` source to
jump directly into a single target test at boot (bypassing both the
menu-screen and the full-battery loop). They are built by
`scripts/accuracycoin-build/build_sub_test_rom.py` and inherit the
upstream MIT license. The patch logic is documented in the build
script; the patched `AutomaticallyRunEveryTestInROM` routine is
streamlined to "set Y=suite_idx, X=test_idx, JSR RunTest, halt" and the
boot path's `InfiniteLoop` spin is redirected to enter that wrapper
immediately. Each sub-test ROM reaches its target test by frame ~30 on
RustyNES (verified via `crates/rustynes-test-harness/src/bin/
validate_sub_test_rom.rs`), unblocking the Session-22 Mesen2 wall-time
oracle blocker for the v1.0.0-final Phase 3 / Phase 4 work.

Source URL: <https://github.com/100thCoin/AccuracyCoin>, commit `a4807f1`
(taken 2026-12-10 for v3.7.3). The `LICENSE` file of that commit is the MIT License
(<!-- REUSE-IgnoreStart -->"Copyright (c) 2025 Chris Siebert"<!-- REUSE-IgnoreEnd -->); the full text is vendored
alongside the .nes file.

AccuracyCoin is a single-NROM-cartridge battery of NES accuracy tests. The ROM is
**interactive** — pass/fail results are reported visually (on-screen "PASS"/"FAIL"
plus hex error codes) with no `$6000` status protocol. The integration test in
`crates/rustynes-test-harness/tests/accuracycoin.rs` decodes the per-test result
state from RAM and asserts the measured pass rate, which RustyNES holds at
**147/147 (100.00%)** at upstream `a4807f1` (see `docs/STATUS.md`).

**Kept at `a4807f1` (maintainer, 2026-12-26).** Upstream changed its licence on
2026-12-24 (commit `8fcf360a`) to one named MITNC-1.0. RustyNES keeps the copy it has,
which came under the MIT License with the notice above, and takes nothing newer: no ROM,
no source and no test derived from a later commit. The sub-test ROMs, the mirror ROM and
`SOURCE_CATALOG.tsv` are built from the same MIT source. `docs/STATUS.md` therefore counts
against `a4807f1`, and a later upstream may hold tests that RustyNES has not been run on.

## "full palette" ROMs

| File | Source | Mapper | Author | License |
|------|--------|--------|--------|---------|
| `assorted/full_palette.nes` | `full_palette/full_palette.nes` | NROM (0) | blargg | No licence stated |
| `assorted/flowing_palette.nes` | `full_palette/flowing_palette.nes` | NROM (0) | blargg | No licence stated |
| `assorted/nestest.nes` | `other/nestest.nes` | NROM (0) | kevtris | No licence stated |

## Expansion-audio tests (Brad Smith / `bbbradsmith`)

Source URL: <https://github.com/bbbradsmith/nes-audio-tests> (master
branch, commit at clone time on the build host). Upstream `readme.md`
"License" section states:

> These files may be freely redistributed and modified for any purpose.
> Credit to the original author and/or a link to the original source
> would be appreciated, but is not required.

This is a permissive grant in the author's own words (no SPDX identifier
matches it, so `REUSE.toml` labels it `LicenseRef-bbbradsmith-permissive`,
quoting it verbatim); the credit request is a courtesy, not a redistribution
restriction. Until 2026-11-15 this file called it "effectively a public-domain
dedication"; it is a licence grant, not a dedication. The upstream `readme.md` is
vendored alongside the .nes files as `audio-tests/UPSTREAM_README.md`.

These ROMs exercise expansion-audio chip behaviour that the blargg /
kevtris suites do not cover: full-volume relative-loudness comparisons
(`db_*` family), VRC7 patch / clip / filter-noise tests, N163 long-wave
period accuracy, 5B (Sunsoft FME-7) envelope / phase / sweep / clip
behaviour, and APU triangle silence / DAC linearity edge cases.

| File | Source | Mapper | Author | License |
|------|--------|--------|--------|---------|
| `audio-tests/db_apu.nes` | `build/db_apu.nes` | NROM (0) | bbbradsmith | Permissive (own grant) |
| `audio-tests/db_vrc6a.nes` | `build/db_vrc6a.nes` | VRC6a (24) | bbbradsmith | Permissive |
| `audio-tests/db_vrc6b.nes` | `build/db_vrc6b.nes` | VRC6b (26) | bbbradsmith | Permissive |
| `audio-tests/db_vrc7.nes` | `build/db_vrc7.nes` | VRC7 (85) | bbbradsmith | Permissive |
| `audio-tests/db_n163.nes` | `build/db_n163.nes` | Namco 163 (19) | bbbradsmith | Permissive |
| `audio-tests/db_5b.nes` | `build/db_5b.nes` | FME-7 / 5B (69) | bbbradsmith | Permissive |
| `audio-tests/db_mmc5.nes` | `build/db_mmc5.nes` | MMC5 (5) | bbbradsmith | Permissive |
| `audio-tests/test_vrc7.nes` | `build/test_vrc7.nes` | VRC7 (85) | bbbradsmith | Permissive |
| `audio-tests/test_n163_longwave.nes` | `build/test_n163_longwave.nes` | Namco 163 (19) | bbbradsmith | Permissive |
| `audio-tests/patch_vrc7.nes` | `build/patch_vrc7.nes` | VRC7 (85) | bbbradsmith | Permissive |
| `audio-tests/clip_vrc7.nes` | `build/clip_vrc7.nes` | VRC7 (85) | bbbradsmith | Permissive |
| `audio-tests/noise_vrc7.nes` | `build/noise_vrc7.nes` | VRC7 (85) | bbbradsmith | Permissive |
| `audio-tests/clip_5b.nes` | `build/clip_5b.nes` | FME-7 / 5B (69) | bbbradsmith | Permissive |
| `audio-tests/noise_5b.nes` | `build/noise_5b.nes` | FME-7 / 5B (69) | bbbradsmith | Permissive |
| `audio-tests/sweep_5b.nes` | `build/sweep_5b.nes` | FME-7 / 5B (69) | bbbradsmith | Permissive |
| `audio-tests/envelope_5b.nes` | `build/envelope_5b.nes` | FME-7 / 5B (69) | bbbradsmith | Permissive |
| `audio-tests/phase_5b.nes` | `build/phase_5b.nes` | FME-7 / 5B (69) | bbbradsmith | Permissive |
| `audio-tests/tri_silence.nes` | `build/tri_silence.nes` | NROM (0) | bbbradsmith | Permissive |
| `audio-tests/dac_square.nes` | `build/dac_square.nes` | NROM (0) | bbbradsmith | Permissive |
| `audio-tests/UPSTREAM_README.md` | `readme.md` | n/a | bbbradsmith | Permissive |

## VRC2 mapper-22 CHR-banking test

| File | Source | Mapper | Author | License |
|------|--------|--------|--------|---------|
| `m22/0-127.nes` | `m22chrbankingtest/0-127.nes` | VRC2a (22) | NewRisingSun (aggregated in `christopherpow/nes-test-roms`) | No licence stated (aggregator) |

This is a CHR-banking smoke test for mapper 22 — verifies all 128
4 KiB CHR banks are reachable. Sourced from the
`m22chrbankingtest/` directory of `christopherpow/nes-test-roms`. (This
file used to cite an aggregator root README with public-domain terms; there
is none.)

## MMC1 A12 test

| File | Source | Mapper | Author | License |
|------|--------|--------|--------|---------|
| `mmc1_a12/mmc1_a12.nes` | `MMC1_A12/mmc1_a12.nes` | MMC1 (1) | Bregalad (title screen "(C) 2010 BREGALAD"; this row said tepples until 2026-11-15), aggregated in `christopherpow/nes-test-roms` | No licence stated (aggregator) |

Verifies MMC1's behaviour with respect to PPU A12 transitions — a
quirk that affects mappers (like MMC3) that depend on A12 for IRQ
counter clocking. The MMC1 path is the control case (no A12-based
IRQ). Sourced from `MMC1_A12/` in `nes-test-roms`.

## Additional committed test-ROM directories (blanket coverage)

Beyond the individually-tabulated suites above, the repository commits the
directories below under `tests/roms/`. All are homebrew from the same
authors and aggregator already documented in this file, under the same terms
(a licence where one is recorded above, otherwise none stated); none is
commercial software.

- `nes-test-roms/` (89 `.nes` committed): the committed subset of the working
  clone of `christopherpow/nes-test-roms`, the aggregator named in this file's
  header (it states no licence). Each suite retains its own author and license (blargg,
  kevtris, tepples, Damian Yerrick, NewRisingSun, bbbradsmith, and others); the
  suites RustyNES actively gates are tabulated in the sections above.
- `extra/` (56 `.nes`: `apu/` 19, `cpu/` 3, `mappers/` 23, `ppu/` 11): a curated
  overflow of the same suites — additional blargg APU/CPU/PPU tests (no
  licence stated), Damian Yerrick Holy Mapperel variants (zlib, including the mapper 28
  / 78.3 / 118 / 180 boards), and related homebrew — kept out of the
  actively-gated set but retained for manual investigation.
- `AccuracyCoin/sub-tests/` (34 `.nes`): the boot-into-one-test derivatives of
  `AccuracyCoin.asm` described above, all MIT (inheriting upstream).

The authoritative running total is 362 committed `.nes` files under
`tests/roms/` (per `git ls-files`; excluding the gitignored `tests/roms/external/`
and any untracked clone contents); no commercial
ROM is among them. (This line said 338 while `git ls-files` counted 339; the
v3.6.0 recount is 339 plus the two `dap/` fixtures below. It then said 341
while `git ls-files` counted 347: v3.7.4's six `rambo1/` ROMs were never
added to it. v3.7.5 adds the six `epsm/` ROMs, the last of which the total had
missed, v3.8.0 the seven `hazards/` ROMs and the one `ghost/` ROM, and v3.8.4 the
one `vs/` ROM.)

## `dap/`: the source-level debugger fixtures (RustyNES, v3.6.0)

`dap/dapdemo.c` and `dap/build.py` were written for RustyNES (`T-DEBUG-DAP`)
and are dedicated to the public domain under **CC0-1.0**. `build.py` compiles
the C file twice; the outputs are committed so the `rustynes-dap` tests run
without either toolchain installed:

| File | Built by | Contains, besides `dapdemo.c`'s code | Licence of that code |
| --- | --- | --- | --- |
| `dap/dapdemo_cc65.nes`, `dap/dapdemo_cc65.dbg` | cc65 (`cl65 -t nes -g`), commit `034f73a9e1` | the cc65 NES runtime library and its CHR font (`nes.lib`: `crt0`, the C stack routines, `neschar`) | zlib (cc65) |
| `dap/dapdemo_llvm_mos.nes`, `dap/dapdemo_llvm_mos.elf` | the llvm-mos SDK v23.3.0 (`mos-nes-nrom-clang -O0 -g`) | the SDK's NES-NROM startup and runtime | Apache-2.0 WITH LLVM-exception (llvm-mos SDK) |

The `.dbg` file records, as ld65 writes it, the absolute paths cc65's library
was built from, source file sizes and modification times, and the name of
cl65's temporary assembler file. The ELF records no build path
(`-fdebug-prefix-map`).

## `hazards/`: the power-on hazard ROMs (RustyNES, v3.8.0)

`hazards/build.py` was written for RustyNES (`T-HOMEBREW-HAZARDS`) from the
nesdev wiki and is dedicated to the public domain under **CC0-1.0**, like the
ROMs it builds with `ca65`/`ld65` (cc65 034f73a9e); no library or runtime is
linked. `python3 tests/roms/hazards/build.py --check` rebuilds them and compares.

| File | What it does |
| --- | --- |
| `hazards/clean.nes` | depends on nothing about the power-on state |
| `hazards/restart.nes` | the same, with NMI handlers that never return |
| `hazards/uninit_ram.nes` | branches on a byte of RAM it never wrote |
| `hazards/uninit_oam.nes` | copies a sprite whose `Y` it never wrote by OAM DMA |
| `hazards/open_bus.nes` | compares the byte that floats at `$5000` |
| `hazards/alignment.nes` | reads `$2002` on the dot the vblank flag is set |
| `hazards/dma_phase.nes` | the same after an OAM DMA of 513 or 514 cycles |
| `hazards/expected.txt` | the read at fault in each, from the linker's labels |

## `vs/`: the Vs. System ROMs (RustyNES, v3.8.4)

`vs/build.py` was written for RustyNES from the nesdev wiki and is dedicated to the
public domain under **CC0-1.0**, like what it builds with `ca65`/`ld65` (cc65
034f73a9e); no library or runtime is linked. `python3 tests/roms/vs/build.py --check`
rebuilds and compares.

| File | What it does |
| --- | --- |
| `vs/gun.nes` | reads the Vs. System's light gun in blanking and down the picture |

## `epsm/`: the EPSM register-path ROMs (RustyNES, v3.7.5)

`epsm/build.py` was written for RustyNES (`T-EPSM-YM2608-RUST`, plan
deliverable D10) and is dedicated to the public domain under **CC0-1.0**. It
generates five small ca65 programs, assembles them with ca65/ld65 (cc65 commit
`034f73a9e`) and writes the expected-writes table the G2 tests read
(`crates/rustynes-core/tests/epsm_register_path.rs`); no library or runtime
is linked, so the outputs are CC0-1.0 too:

| File | Contents |
| --- | --- |
| `epsm/epsm_direct.nes` | writes a fixed table of YMF288 registers through `$401C-$401F` |
| `epsm/epsm_universal.nes` | writes the same table through the universal `$4016` protocol, every store a long write |
| `epsm/epsm_writes.txt` | that table, one `bank register value` line per write |
| `epsm/epsm_parity.nes`, `epsm/epsm_parity_dmc.nes` | short `$4016` stores at a known CPU/APU parity after the wiki's OAM and DMC DMA syncs, plus `DEC $4016` and `ASL $4016` |
| `epsm/epsm_parity_writes.txt` | the writes the parity ROMs must deliver |
| `epsm/epsm_sync_probe.nes` | which CPU/APU parity each DMA sync leaves, by the controller-strobe method (no EPSM writes) |
| `epsm/epsm_notes.nes` | 19 notes over the FM, SSG and rhythm units, one at a time, for the comparison with MesenCE (gate G3) and the determinism test (G4) |
| `epsm/epsm_notes.json` | each note's frames, unit and documented pitch |

## `ghost/`: the ghost-racing example game (RustyNES, v3.8.0)

`ghost/build.py` was written for RustyNES (`T-GHOST-RACE`) and is dedicated to the
public domain under **CC0-1.0**. It generates one small ca65 program and links no
library, so `ghost/ghost_demo.nes` is CC0-1.0 too: a player in four sprites, a
room two screens wide with a scrolling camera, a hazard that is not the player,
and a finish post. `ghost/ghost_demo.toml` is its ghost map, the example in
`docs/ghost-racing.md`. `ghost/v3.7.5-run.rnm` is button input recorded on it with
the released v3.7.5, and `ghost/v3.7.5-run.race.toml` holds the checkpoints that
version's core gives the recording; both are CC0-1.0.

## Notes

- The `tests/roms/external/` directory is gitignored and reserved for
  end users who want to plug in commercial dumps they own. Nothing
  copyrighted by Nintendo or any third-party publisher is committed
  here.
- ROMs whose author stated no licence are kept and labelled
  `LicenseRef-NoStatedLicense` in `REUSE.toml` (maintainer decision,
  2026-11-15); until then this note promised to remove any ROM whose
  licensing was unclear. An author who wants a ROM credited differently,
  licensed or removed can open an issue.
