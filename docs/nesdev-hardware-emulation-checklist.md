# Nesdev Hardware And Emulation Checklist

**Derived from:** `ref-docs/nesdev-wiki-technical-report.md`
**Primary upstream:** [Nesdev Wiki](https://www.nesdev.org/wiki/Nesdev_Wiki)
**Purpose:** convert the Nesdev-derived reference report into an actionable
accuracy checklist for RustyNES subsystem docs, tests, and TODOs.

This document is intentionally not a wiki mirror. It is the project-facing
control list: if a hardware behavior is relevant to this emulator, it should
either be implemented, explicitly deferred, or covered by a TODO.

> **Status refresh (v3.8.0, 2026-12-20).** The rows below were brought up to date
> where they had fallen behind: the RGB PPUs of the Vs. System and PlayChoice-10 are
> modelled (palette, no skipped dot, no palette reads), the internal data bus and the
> PPU open-bus decay time are modelled, the input devices beyond the pads exist, and
> the first frame after power-on has its full length. AccuracyCoin is 147/147. Each
> cell names the release; `docs/STATUS.md` holds the counts and `to-dos/ROADMAP.md`
> the forward work. The 2026-06-10 refresh below is kept as written, except that its
> pointer to a private planning file is replaced by the roadmap.
>
> **Status refresh (2026-06-10).** The "Project status" cells below reflect that
> the **R1 master-clock accuracy program is complete**
> (AccuracyCoin **100.00% / 139**): the C1 IRQ trio, `$2007`/sprite-eval sub-cycle,
> SH\*, and region (3.2:1 PAL) clusters are all closed; MMC5/VRC7 expansion audio,
> Four Score + Vaus + Zapper input, and **FDS (drive + IRQs + writable
> disks + 2C33 audio)** have landed. **What remains on this checklist:** the
> DMC-controller-conflict model, the two `apu_reset` residuals, `mmc3_test_2/4` #3
> (deferred), and the Vs./PlayChoice-10 RGB PPUs (a separate platform initiative).
> The authoritative forward roadmap is the gap analysis (then a private planning
> file; now `to-dos/ROADMAP.md`).

## Source Priority

Use this hierarchy when references disagree:

1. Passing hardware test ROM behavior in this repository.
2. Nesdev hardware pages and linked forum investigations.
3. Mesen2 or another accuracy-first emulator trace used as an oracle.
4. Older standalone references, only when they do not contradict the above.

Primary source clusters:

- CPU: [CPU](https://www.nesdev.org/wiki/CPU),
  [CPU power up state](https://www.nesdev.org/wiki/CPU_power_up_state),
  [Status flags](https://www.nesdev.org/wiki/Status_flags),
  [CPU interrupts](https://www.nesdev.org/wiki/CPU_interrupts),
  [Instruction reference](https://www.nesdev.org/wiki/Instruction_reference).
- PPU: [PPU](https://www.nesdev.org/wiki/PPU),
  [PPU power up state](https://www.nesdev.org/wiki/PPU_power_up_state),
  [PPU registers](https://www.nesdev.org/wiki/PPU_registers),
  [PPU rendering](https://www.nesdev.org/wiki/PPU_rendering),
  [PPU scrolling](https://www.nesdev.org/wiki/PPU_scrolling),
  [PPU sprite evaluation](https://www.nesdev.org/wiki/PPU_sprite_evaluation).
- APU/DMA/input: [APU](https://www.nesdev.org/wiki/APU),
  [APU Frame Counter](https://www.nesdev.org/wiki/APU_Frame_Counter),
  [DMA](https://www.nesdev.org/wiki/DMA),
  [Controller reading](https://www.nesdev.org/wiki/Controller_reading),
  [Input devices](https://www.nesdev.org/wiki/Input_devices).
- Cartridge: [iNES](https://www.nesdev.org/wiki/INES),
  [NES 2.0](https://www.nesdev.org/wiki/NES_2.0),
  [Mapper](https://www.nesdev.org/wiki/Mapper),
  [Bus conflict](https://www.nesdev.org/wiki/Bus_conflict),
  [Cartridge board reference](https://www.nesdev.org/wiki/Cartridge_board_reference).
- Validation: [Emulator tests](https://www.nesdev.org/wiki/Emulator_tests),
  [Tricky-to-emulate games](https://www.nesdev.org/wiki/Tricky-to-emulate_games),
  [Game bugs](https://www.nesdev.org/wiki/Game_bugs).

## CPU Checklist

| Behavior | Required emulator treatment | Project status |
|---|---|---|
| No decimal arithmetic | Keep D flag observable, but ADC/SBC ignore decimal mode | Implemented; documented in `docs/cpu-6502.md` |
| Status flags | Treat bits 5 and 4 as stack-push artifacts, not internal CPU latches | Implemented; add tests for PHP/BRK/IRQ/NMI stack values when touching interrupt code |
| Reset sequence | Suppress reset stack writes but decrement S by 3 and fetch $FFFC/$FFFD | Implemented; cold-boot SP regression tests exist |
| Power-up register state | A/X/Y normally 0 on tested hardware; RAM is unreliable; reset preserves most state | Deterministic test mode (default) + seeded randomized developer mode (`Nes::from_rom_with_power_on_seed`) both landed v1.5.0 (T-72-002) |
| Unofficial opcodes | Implement all NMOS 6502 unofficial opcodes including unstable store family | Implemented; **SH\* pass 6/6 in AccuracyCoin under R1** — the deeper internal/external data-bus split is coarse but no test demands more |
| Interrupt polling | NMI edge-sensitive, IRQ level-sensitive, BRK/IRQ/NMI vector hijacking | **Closed under the R1 master clock:** `cpu_interrupts_v2` 5/5 strict. The last residual, `mmc3_test_2/4` #3, closed in v3.0.0 (`T-MMC3-BG-A12`; `mmc3_test_2_4_scanline_timing_strict`) |
| Dummy reads/writes | Preserve all documented dummy bus accesses and RMW double writes | Implemented for major suites. The internal CPU data bus is modelled apart from the external one (`internal_data_bus`, `docs/apu-2a03.md`, `$4015` bit 5; complete for cartridge space since v2.9.2) |
| DMA halt eligibility | DMA can halt only on CPU read cycles | Implemented; continue to guard with DMC/OAM DMA tests |

## PPU Checklist

| Behavior | Required emulator treatment | Project status |
|---|---|---|
| Post-reset write mask | Ignore early writes to $2000/$2001/$2005/$2006 until first pre-render/vblank window | Implemented for NTSC/PAL timing; documented in `docs/ppu-2c02.md` |
| Register latch/open bus | Model `_io_db` dynamic latch, write-only reads, and unused PPUSTATUS bits | Implemented. The decay time is a hardware option, 38,400 NTSC CPU cycles by default, since v3.7.4 (AO-4; `docs/accuracy-ledger.md`) |
| PPUDATA buffering | Non-palette reads return old buffer, palette reads bypass while updating buffer side effects | Implemented; the rendering-time `$2007` residual is **closed under R1** (`$2007` Stress 170/170 stable dots) |
| Loopy v/t/x/w | Keep scroll latch behavior and render-time horizontal/vertical reload timing | Implemented; guarded by PPU tests and visual baselines |
| Background fetch pipeline | Preserve all visible, prefetch, and extra nametable fetches | Implemented; Mesen2 trace tooling documents exact pipeline |
| Sprite evaluation | Per-dot secondary-OAM clear, copy, overflow bug, and OAMADDR walk | Implemented; the sub-cycle flag-timing residuals **closed under R1** (AccuracyCoin sprite-eval 9/9) |
| Sprite 0 hit | Set during rendering with left-edge, dot, and pre-render restrictions | Implemented. The stale-shifter item (ACC-04) was closed in v3.3.0 with nothing to attempt against: no test in the corpus fails here |
| NTSC odd-frame skip | Skip dot on odd frames only when rendering is enabled | Implemented and tested by `ppu_vbl_nmi`. Since v3.8.0 the first frame after power-on is the full-length one (`T-PPU-POWER-ON-PARITY`) and the RGB PPUs never skip |
| Region variants | PAL and Dendy timing must not be inferred from NTSC constants | **Region-exact under the R1 master clock:** 3:1 NTSC/Dendy, hardware-true **3.2:1 PAL**; `region_timing` 4/4 |
| PPU variants | 2C03/2C04/2C05/Vs. palettes and behavior are separate from stock 2C02 | Implemented for the Vs. System and PlayChoice-10: the RGB palettes per PPU type, the 2C05 register quirks, no skipped dot and, since v3.8.0, no palette reads (AO-11). See `docs/compatibility.md` |

## APU, DMA, And Input Checklist

| Behavior | Required emulator treatment | Project status |
|---|---|---|
| Frame counter write delay | $4017 effects occur after 3 or 4 CPU clocks depending on APU-cycle phase | Implemented for test ROMs; keep in APU docs |
| 4-step IRQ | Frame IRQ is set only in 4-step mode when IRQ inhibit is clear; $4015 read clears old flag | Implemented; no AccuracyCoin residual (147/147 at upstream `a4807f1`, v3.7.3) |
| 5-step mode | No frame IRQ; mode write can clock quarter/half frame units | Implemented |
| Nonlinear mixer | Use nonlinear pulse and TND paths before console filtering | Implemented |
| DMC load vs reload DMA | Model different scheduling phase, dummy cycle, and alignment cycle | Implemented; no AccuracyCoin residual (147/147 at upstream `a4807f1`, v3.7.3) |
| DMA register-read bugs | Repeated halted reads must affect $2007/$4015/$4016/$4017 side-effect registers | Implemented, not exact: `sprdma_and_dmc_dma` passes, `dmc_dma_during_read4` and `read_joy3` do not in full (`T-DMC-DMA-READ-ALIGNMENT`); AccuracyCoin has no residual (147/147 at upstream `a4807f1`, v3.7.3) |
| Controller strobe/read | $4016 low 3 bits latch OUT lines; $4016/$4017 reads clock device and return D0-D4 plus open bus | Standard pads + **Four Score** + **Arkanoid Vaus paddle + Zapper** via the opt-in per-port `InputDevice` overlay; the Famicom microphone since v2.2.0; the Hori Track, the Network Controller, the Data Recorder and the Power Pad gestures since v3.7.4 (`docs/input-devices.md`) |
| DMC controller conflict | Reads can lose or duplicate joypad bits during DMC DMA | **Modelled since v1.4.0, not exact** (corrected 2026-12-28: `dmc_dma_during_read4/dma_4016_read` fails, `T-DMC-DMA-READ-ALIGNMENT`; its test could not fail before v3.8.3). In `Bus::dmc_dma_read` (the `$4016`/`$4017` DMC-fetch conflict clocks the controller shift register, ORing open-bus high bits with the controller read; PAL / non-`$4000`-page guarded). Checked by blargg `sprdma_and_dmc_dma` (+`_512`) and the `read_joy3/count_errors`/`count_errors_fast` conflict-stress smokes (`count_errors` renders "Conflicts: 134/1000", all compensated); `read_joy3/thorough_test` prints "Failed" for the same reason |

## Cartridge And Mapper Checklist

| Behavior | Required emulator treatment | Project status |
|---|---|---|
| iNES variants | Detect NES 2.0 before trusting upper header bytes; tolerate old dirty iNES padding carefully | Implemented; doc now calls out dirty-header risk |
| NES 2.0 metadata | Preserve mapper, submapper, region, RAM/NVRAM, console type, and default device fields | Parser supports every field (since v2.9.8); the default-device byte is parsed but does not select a device (`docs/cartridge-format.md`) |
| Nametable layout naming | Prefer explicit CIRAM A10 behavior over ambiguous "horizontal/vertical mirroring" prose | Documented in `docs/mappers.md` and `docs/cartridge-format.md` |
| Bus conflicts | For discrete boards, mapper sees CPU value AND PRG ROM byte at the written address | Implemented for supported conflict mappers |
| MMC1 | Serial 5-write protocol, reset write, and consecutive-cycle write ignore behavior | Implemented |
| MMC3 | Filtered PPU A12 rising edge after sufficient low time; revision-sensitive IRQ behavior | Implemented; the scanline-timing residual closed in v3.0.0, and both revisions are selectable since v3.1.0 (`T-MMC3-NEC-OVERRIDE`) |
| MMC5 | PRG/CHR modes, ExRAM, fill, split, multiplier, scanline IRQ, audio | Feature-complete incl. audio (v1.x); only the >8 KiB multi-chip PRG-RAM configs remain (long-tail policy, no fixture) |
| Expansion audio | VRC6, Sunsoft 5B, Namco 163, MMC5, VRC7, FDS require mapper/APU integration | **All landed** via `mix_audio`→`tick_with_external`: VRC6 / 5B / N163 / MMC5 / VRC7 OPLL FM / **FDS 2C33 wavetable** |
| FDS | BIOS, disk timing, IRQs, writable media, and FDS audio are a separate platform surface | **Supported:** parser + RAM adaptor (mapper 20) + user-supplied `disksys.rom` BIOS + read/write drive + timer/transfer IRQs + writable `.fds.sav` + 2C33 wavetable audio. Real-BIOS boot unverified in CI (BIOS non-distributable); device + audio unit-tested |

## Validation Coverage Checklist

| Area | Required coverage | Current action |
|---|---|---|
| CPU reset/power | `cpu_reset`, power-on unit tests, randomized RAM developer mode | Add missing external ROM fixture if license permits. Since v3.8.0 `rustynes hazards` checks a ROM against several power-on states (`docs/hazards.md`) |
| CPU instruction edges | `instr_test_v5`, `instr_misc`, `cpu_timing_test6`, dummy reads/writes | `instr_misc` (5) + `instr_timing` (2) + `cpu_reset` vendored + wired v1.5.0 (T-71-002/003) |
| CPU interrupts | `cpu_interrupts_v2`, IRQ trace fixture, mapper IRQ tests | Passing; the C1 residual (`mmc3_test_2/4` #3) closed in v3.0.0 |
| PPU vblank/open bus | `ppu_vbl_nmi`, `ppu_open_bus`, PPU state traces | Passing; keep traces for future changes |
| Sprites/OAM | sprite hit/overflow, `oam_read`, `oam_stress`, AccuracyCoin | Passing |
| APU/DMA | `apu_test`, `apu_mixer`, `dmc_dma_during_read4`, `sprdma_and_dmc_dma`, `read_joy3`, `pal_apu_tests`, `240pee` (240p suite) | Passing, except 3 of the 5 `dmc_dma_during_read4` ROMs and `read_joy3/thorough_test` (`T-DMC-DMA-READ-ALIGNMENT`); no AccuracyCoin residual (147/147 at upstream `a4807f1`, v3.7.3). v1.4.0 added the `240pee` UxROM+BNROM render gates and confirmed the DMC-controller-conflict coverage |
| Mapper timing | `mmc3_test_2`, `mmc3_irq_tests`, Holy Mapperel, mapper-specific ROMs | MMC3: all of `mmc3_test_2` strict (v3.0.0). VRC2/4: AWJ's `vrc24test` is still not in the corpus; coverage is `m22`'s CHR-bank walk (`tests/m22.rs`) and the local dumps in `tests/roms/external/` |
| Input | Standard pads, DMC conflict, Four Score/Zapper/expansion devices | Standard pads and the DMC conflict by test ROMs; the other devices by unit and bus tests, no public test ROM |
| Commercial canaries | User-supplied external snapshots, never committed ROM bytes | 60-ROM oracle exists |

## Maintenance Rules

1. Any subsystem doc that cites Nesdev should link both the local report and
   the exact upstream page used for the behavior.
2. Any deferred behavior in this checklist needs a TODO ticket under `to-dos/`.
3. If a test ROM contradicts prose in this document, keep the failing test as
   the authoritative evidence and update this checklist after diagnosis.
4. Do not paste full Nesdev tables unless the table is small and needed locally;
   cite the source page for exhaustive tables.
5. Keep commercial-ROM references limited to hashes, behavior, mapper, and user
   reproduction instructions. Do not commit commercial ROM data.

## Phase 7 audit status (v1.5.0, 2026-05-24)

**T-71-001 source-map audit — DONE.** Each subsystem doc was verified to cite
both the local report and an exact upstream Nesdev page: `docs/cpu-6502.md` (5),
`docs/ppu-2c02.md` (6), `docs/apu-2a03.md` (6), `docs/mappers.md` (6),
`docs/cartridge-format.md` (3) carry `nesdev.org/wiki` references and link
`nesdev-wiki-technical-report.md` / this checklist. No stale or missing links
were found that required correction. See
`docs/audit/phase-7-assessment-2026-05-24.md` for the full Phase 7 disposition
(implemented / explicitly-out-of-scope / test-guarded per checklist row).
