# Tengen RAMBO-1 (mapper 64) hardware test suite

Six test ROMs by Chris Teague, written from measurements of a real RAMBO-1
(Tengen 337006) and passing on it in an NTSC console.

- **Source:** <https://github.com/teaguecl/nes_tengen_rambo1_research>,
  `rom/build/g*.nes` at commit `19f06123a05d8d8e183a13dec31d9b6ef19f3554`
  (2026-11-28). The files are byte-identical to the upstream images, and to
  a rebuild from the permitted `rom/` tree alone (its `Makefile`, sources and
  `tools/gen_assets.py`, with ca65/ld65 V2.19, 2026-12-11): all six MD5 sums
  below match.
- **Licence:** MIT (`LICENSE` in this directory, copied from the upstream
  repository). The upstream documents and measurements are CC BY 4.0 and are
  not copied here.
- **Firewall:** only the upstream `rom/`, `docs/` and `results/` trees may be
  read. Its `hdl/` tree, its reference model and everything else in it are a
  black box (ADR 0037; MD-5 in `docs/agents/provenance-firewall.md`).
- **What was read, exactly (2026-12-11).** The clone was sparse: only `rom/`,
  `docs/`, `results/` and the top-level `LICENSE`, `LICENSE-docs.md` and
  `README.md` were checked out, so `hdl/` and the reference model were never
  on disk. Inside the permitted trees, only `rom/README.md`, `rom/README.txt`
  and `docs/emulator_guide.md` were read. Outside them, three top-level
  metadata files were read: `LICENSE` and `LICENSE-docs.md`, which the wave's
  brief said to check for the licences (no file in the permitted trees states
  one), and the MD5 table of the top-level `README.md`. None holds a hardware
  description. The MD5 evidence no longer rests on that README: the six images
  were rebuilt from `rom/` alone and are byte-identical to the committed ones.
  The licence still comes from the top-level `LICENSE`. The maintainer
  amended MD-5 on 2026-12-11 to allow a repository's top-level licence files
  and README as metadata, so these reads now fall inside the rule; they stay
  recorded here.

| ROM | Tests | Subject | MD5 |
|---|---|---|---|
| `g1_power_on.nes` | 6 | power-on state (REV 2) | `639b1f9c23c308f16ecf526218084b6e` |
| `g2_banking.nes` | 14 | banking and register decode | `dac2f62556a538ed3ac7711c00e1994c` |
| `g3_bus.nes` | 7 | bus behaviour | `da32644a6576916a27efb93fc179fa32` |
| `g4_cpu_irq.nes` | 15 | CPU-cycle IRQ (REV 2) | `a0d1a17a9d60f26b6f629caefefb00b7` |
| `g5_a12_irq.nes` | 12 | A12 (scanline) IRQ | `d60a4c729fcdf72093827196c8319767` |
| `g6_raster.nes` | 11 | rendering and raster splits | `ad94ebbda90f12c8b31d8d55b7b16de5` |

**Result protocol** (upstream `rom/README.txt`): `$0300` is `$80` while
running, `$00` when every test passed, otherwise the failure code of the first
failing test; `$0301-$0303` hold the signature `DE B0 61`; `$0304` onward is
the zero-terminated ASCII report, one line per test (`NN NAME ... PASS`,
`FAIL` or `SKIP`, a `CODE cc GOT gg EXP ee AT aa` detail line under a failure,
and `INFO` lines for discovery values). G1 to G5 finish within a few frames;
G6 runs a four-second raster demo first and finishes after about 380 frames.

`g1_power_on` is valid only from a power cycle: the console's reset button does
not reset the chip.

The harness is `crates/rustynes-test-harness/tests/rambo1.rs` (feature
`test-roms`); it decodes all 65 per-test verdicts.
