# Testing RustyNES

> **Authoritative references:** [`../testing-strategy.md`](../testing-strategy.md)
> is the spec of the test layers, and [`../STATUS.md`](../STATUS.md) is the
> single source of truth for per-suite pass counts and the mapper-coverage
> matrix. This page is a quick developer-oriented summary.

## Table of Contents

- [Overview](#overview)
- [Test Suite Structure](#test-suite-structure)
- [Running Tests](#running-tests)
- [Test ROMs](#test-roms)
- [Unit Testing](#unit-testing)
- [Integration Testing](#integration-testing)
- [Accuracy Testing](#accuracy-testing)
- [Continuous Integration](#continuous-integration)

---

## Overview

RustyNES employs a layered testing strategy combining unit tests, integration tests, and test ROM validation to ensure cycle-accurate emulation and compatibility. Test ROMs are the spec: when a document and a passing test ROM disagree, the ROM wins and the document is corrected.

### Testing Goals

- **AccuracyCoin 147/147 (100.00%)**, on the catalog re-synced to upstream `a4807f1` in v3.7.3; first reached in v3.6.2, on `66e87112` (147 scored tests). It read 146/146 from v3.1.0, on `f5f41dc2` (146); the 144/144 reported from v2.6.18 to v3.0.1 was overstated, because the older ROM's `Misaligned OAM behavior` fail path fell through to a pass and hid a real failure. It read 144/144 from v2.6.18, on the catalog re-synced at v2.6.17 (144 assigned tests). It read 139/139 before the v2.0.1 re-sync grew it to 141, and 141/141 from v2.0.3
- **Unit test coverage** for all components (the CI floor is 70% of lines, lib tests only)
- **Integration tests** for component interactions
- **Regression tests** for mapper edge cases (265 mapper families)
- **Game compatibility matrix** validation
- **Determinism:** same seed + ROM + input sequence gives a bit-identical framebuffer and audio

### The layers

The layers, in the numbering of
[`../testing-strategy.md`](../testing-strategy.md) (the spec); the counts are
the v3.8.1 figures from [`../STATUS.md`](../STATUS.md) ("Top-line counts").

| Layer | What it checks | Where |
|-------|----------------|-------|
| 1 | Unit tests, per crate | `src/` and `tests/` of each crate |
| 2 | nestest golden log, CPU from `$C000` | `rustynes-test-harness/tests/nestest.rs` |
| 3 | Test-ROM corpus: blargg, kevtris, AccuracyCoin (147/147), others | `rustynes-test-harness/tests/`, ROMs in `tests/roms/` |
| 4 | Golden framebuffers and audio | `screenshots/`, `rustynes-test-harness/golden/` |
| 4.5 | Commercial-ROM oracle over your own dumps (60/0, 169/0 and 10/0 at v3.8.1) | `external_real_games.rs` and siblings, `--features commercial-roms` |
| 4.7 | Co-simulation: RustyNES as the oracle for the MiSTer core | `crates/rustynes-cosim` (outside the workspace) |
| 5 | Fuzzing | `fuzz/fuzz_targets/` (cargo-fuzz, nightly) |
| 6 | CI gating | `.github/workflows/ci.yml`, the `CI success` check |

At v3.8.1, `cargo test --workspace --features test-roms,commercial-roms
--no-fail-fast` reports **5,734 passed, 0 failed, 23 ignored** across 234 test
binaries and doc-test runs.

---

## Test Suite Structure

```text
crates/
├── rustynes-cpu/         # src/ unit tests + tests/ (opcodes, ...)
├── rustynes-ppu/         # src/ unit tests + tests/
├── rustynes-apu/         # src/ unit tests + tests/
├── rustynes-mappers/     # src/ unit tests (per-board bank tables, IRQs)
├── rustynes-core/        # src/ unit tests (bus, scheduler, save states)
└── rustynes-test-harness/
    ├── src/              # runners: blargg protocol, AccuracyCoin, golden compare
    ├── tests/            # one integration-test file per suite (nestest.rs,
    │                     #   blargg_cpu.rs, accuracycoin.rs, external_real_games.rs, ...)
    └── golden/           # committed reference logs and hashes
tests/
└── roms/                 # vendored third-party test ROMs (licences in REUSE.toml
                          #   and tests/roms/LICENSES.md); external/ is gitignored
screenshots/              # visual baseline corpus (committed)
fuzz/fuzz_targets/        # cargo-fuzz harnesses (nightly, standalone crate)
```

---

## Running Tests

### All Tests

```bash
cargo test --workspace                                       # unit + integration
cargo test --workspace --features test-roms                  # + the test-ROM suites
cargo test --workspace --features test-roms,commercial-roms  # + the oracle over your own dumps
```

**Never** `--all-features`: the `scripting` (mlua) and `script-wasm` (piccolo)
backends are mutually exclusive and cannot co-resolve.

`cargo test --workspace` compiles the frontend, so on Linux it needs the
winit / wgpu / cpal system libraries ([BUILD.md](BUILD.md#platform-specific-dependencies)).

### Specific Crate or Test File

```bash
cargo test -p rustynes-cpu
cargo test -p rustynes-test-harness --features test-roms --test blargg_cpu
cargo test -p rustynes-test-harness --features test-roms --test accuracycoin
```

### Specific Test

```bash
cargo test -p rustynes-test-harness --features test-roms nestest   # name substring
```

### Expected-fail probes and flakes

```bash
cargo test --workspace --features test-roms --no-fail-fast -- --ignored   # the #[ignore]'d probes
cargo test --workspace -- --test-threads=1                                # serial, for flakes
```

Every by-design `#[ignore]` has a `*_currently_fails` companion that runs in
the normal suite, so a surprise pass fails loudly. The catalogue is
[`../accuracy-ledger.md`](../accuracy-ledger.md).

### With Output

```bash
cargo test -p rustynes-cpu -- --nocapture
```

---

## Test ROMs

### Core Test ROMs

The corpus is vendored in `tests/roms/` and committed, so there is nothing to
download. Commercial ROMs are never committed; the oracle reads your own dumps
from the gitignored `tests/roms/external/`.

**nestest** (CPU validation, golden-log compare from `$C000`):

```bash
cargo test -p rustynes-test-harness --features test-roms --test nestest
```

**blargg and kevtris suites** (CPU, PPU, APU, mappers): each has its own file
in `crates/rustynes-test-harness/tests/`, for example `blargg_cpu.rs`,
`blargg_ppu_2005.rs`, `blargg_apu_2005.rs`, `cpu_interrupts_v2.rs`,
`apu_test.rs`. The per-suite counts are in [`../STATUS.md`](../STATUS.md).

**AccuracyCoin** (147 scored tests): `accuracycoin.rs`, with the run-ahead and
mirror variants beside it.

### Adding a Test ROM

Add a ROM only if its licence allows redistribution, or its author stated
none and the file is recorded as such, and record it in `REUSE.toml` and
`tests/roms/LICENSES.md` (root [`CONTRIBUTING.md`](../../CONTRIBUTING.md),
"Test ROM Legalities").

---

## Unit Testing

Unit tests sit beside the code (`#[cfg(test)] mod tests`) in each crate. For
accuracy work, pin the failing expectation first, then implement until it
passes. Prefer concrete asserted values over smoke checks, and keep a fixed
bug's test as a regression gate.

Real examples to copy from:

- CPU: `crates/rustynes-cpu/tests/opcodes.rs`
- APU frame counter: `crates/rustynes-apu/src/frame_counter.rs`
- Mappers: the `tests` module at the bottom of each board in
  `crates/rustynes-mappers/src/`

Property tests use `proptest` where an invariant holds for all inputs.

---

## Integration Testing

Integration suites go through `rustynes-core` (which re-exports the chip
crates) and live in `crates/rustynes-test-harness/tests/`. ROM-driven suites
start with `#![cfg(feature = "test-roms")]`. Save-state round trips
(`save_state.rs`), movies (`movie.rs`, `tas_bk2_replay.rs`) and visual
regression (`visual_regression.rs`) each have their own suite there; netplay's
determinism suite is `crates/rustynes-netplay/tests/determinism.rs`.

---

## Accuracy Testing

### Test-ROM and commercial oracles

The layered accuracy story (golden framebuffers, the commercial-ROM oracle,
co-simulation, the TASVideos / extended emulator-test pass) is in
[`../testing-strategy.md`](../testing-strategy.md); the per-suite results are
in [`../STATUS.md`](../STATUS.md) and every open or by-design residual is in
[`../accuracy-ledger.md`](../accuracy-ledger.md).

### Emulation epoch

A change that moves a frame, a sample or a bus cycle against the last release
re-blesses a golden and must raise `EMULATION_EPOCH` in the same change (ADR
0045); since v3.8.2 the epoch is 15, and `epoch_fingerprint.rs` guards it.

### Regression Testing

Pin the failing case as a test first, then fix. For finding the commit that
broke a ROM, `scripts/regression-bisect/` wraps `git bisect run` around a
harness test.

---

## Continuous Integration

The workflows live in `.github/workflows/`. `ci.yml` aggregates its jobs into
the one required check, `CI success`:

- **Lint:** `cargo fmt --all --check`; clippy `-D warnings` for the workspace
  and every enumerated feature set (`scripting`, `scripting,hd-pack`,
  `retroachievements`, `full`, both wasm flavours); `RUSTDOCFLAGS="-D warnings"
  cargo doc --workspace --no-deps`.
- **Tests:** `cargo test --workspace` (Linux, plus macOS and Windows on full
  runs) and `cargo test --workspace --features test-roms` in release mode.
- **Coverage:** `cargo llvm-cov --workspace --lib --fail-under-lines 70`.
- **Also:** the `no_std` cross-build (`thumbv7em-none-eabihf`), the libretro
  buildbot targets and the frame-time regression gate.

Beside it: `web.yml` (wasm build, size budget, Pages), `android.yml`,
`ios.yml`, `release.yml` / `release-auto.yml`, `security.yml` (cargo-audit,
cargo-deny), `feature-powerset.yml`, `hosted.yml` and the weekly
`toolchain-canary.yml`. Markdown is linted by `markdownlint-cli` v0.50.1,
pinned in `.pre-commit-config.yaml`:

```bash
pre-commit run markdownlint --all-files
```

---

## References

- [testing-strategy.md](../testing-strategy.md) - the test layers (spec)
- [STATUS.md](../STATUS.md) - per-suite counts
- [accuracy-ledger.md](../accuracy-ledger.md) - ignored tests and residuals
- [NesDev Wiki: Emulator Tests](https://www.nesdev.org/wiki/Emulator_tests)
- [TASVideos Accuracy Tests](https://tasvideos.org/EmulatorResources/NESAccuracyTests)

---

**Related Documents**:

- [BUILD.md](BUILD.md) - Building the project
- [CONTRIBUTING.md](CONTRIBUTING.md) - Development workflow
- [DEBUGGING.md](DEBUGGING.md) - Debugging failing tests
