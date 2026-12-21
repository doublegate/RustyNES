# Debugging RustyNES

## Table of Contents

- [Overview](#overview)
- [Built-in Debugger](#built-in-debugger)
- [Logging](#logging)
- [Common Issues](#common-issues)
- [Debugging Tools](#debugging-tools)
- [Test ROM Debugging](#test-rom-debugging)
- [Performance Profiling](#performance-profiling)

---

## Overview

RustyNES provides comprehensive debugging tools for both developers and users troubleshooting emulation issues.

---

## Built-in Debugger

### Activating the Debugger

The egui debugger ships in the default frontend build (no separate feature
flag). Launch the app and toggle the debugger overlay in-app:

```bash
cargo run --release -p rustynes-frontend -- rom.nes
```

Press `` ` `` (backtick) to toggle the debugger overlay, or open individual
chip panels from the **Debug** menu. The panels are read-only and never
advance emulator-visible state. See
[`../frontend.md`](../frontend.md) §"Debugger panels" for the full panel list.

### Debugger Features

The overlay's panels are CPU, PPU, OAM, APU, Memory, Mapper and Input; the
**Tools** and **Debug** menus add breakpoints and watchpoints (execute, read,
write, with conditions), a call stack with step into / over / out, RAM search,
a trace logger, the event viewer, symbol files (`.sym`, `.mlb`, `.nl`, ca65
`.dbg`), an inline assembler, a header editor, graphical PPU editors, memory
compare, Pixel Provenance and TAStudio. The user-facing tour is
[`../user-guide/debugger.md`](../user-guide/debugger.md); the panel
implementations are under `crates/rustynes-frontend/src/debugger/`.

Some views need an opt-in Cargo feature: the event viewer and per-dot trace
need `debug-hooks`, and the guest 6502 profiler needs `guest-profiler` (both in
`full`; see [BUILD.md](BUILD.md#feature-flags)).

There is no text command console: the debugger is driven from the egui
windows. For scripted or remote control use one of the headless front ends
below.

### Headless debugging front ends

| Tool | What it is for | Spec |
|------|----------------|------|
| `rustynes-dap` | Source-level debugging of cc65 / llvm-mos homebrew from an editor (Debug Adapter Protocol, plus a GDB stub) | [`../dap-debugger.md`](../dap-debugger.md), ADR 0049 |
| `rustynes-mcp` | One ROM served to a Model Context Protocol client: observe, step, run reproducible experiments | [`../mcp-server.md`](../mcp-server.md), ADR 0048 |
| `rustynes test-rom` | A homebrew project's CI: run frames, a movie or a Lua check script and compare with a golden file | [`../homebrew-ci.md`](../homebrew-ci.md) |
| `rustynes verify` | Replay a `.rnm` movie headless and check its attestation | `rustynes verify --help` |

---

## Logging

The desktop frontend has no `log`/`RUST_LOG` logger: errors go to stderr
(prefixed `rustynes:`), and `RUST_LOG` changes nothing. The diagnostic
channels are:

- **Performance log:** `RUSTYNES_PERF_LOG` (any value) turns on the
  Performance panel's perf-logging checkbox at launch, so a scripted run
  writes the per-frame CSV with no clicks (`scripts/perf/perf_capture.sh`; see
  [`../frontend.md`](../frontend.md) and [`../performance.md`](../performance.md)).
- **Trace logger:** the debugger's trace logger writes executed instructions
  to a file.
- **Mobile hosts:** `rustynes-android` and `rustynes-ios` log through the
  `log` crate to the platform log (logcat, the unified log).

---

## Common Issues

### Graphics Glitches

**Symptoms**: Incorrect sprites, background corruption

**Debugging**:

1. Enable PPU debugger
2. Check pattern tables (correct tiles loaded?)
3. Check nametables (correct tile IDs?)
4. Verify palette RAM
5. Check PPU register writes

**Common Causes**:

- PPU timing errors
- Incorrect scrolling implementation
- CHR banking bugs (mappers)

### Audio Issues

**Symptoms**: Missing sound, distorted audio

**Debugging**:

1. Check APU register writes
2. Verify channel enable flags ($4015)
3. Check frame counter mode
4. Inspect channel waveforms

**Common Causes**:

- APU timing errors
- Incorrect mixer output
- Sample rate mismatch

### Input Not Working

**Symptoms**: Controller unresponsive

**Debugging**:

1. Log $4016/$4017 reads/writes
2. Verify strobe sequence
3. Check button state propagation

**Common Causes**:

- Missing strobe write
- Incorrect read sequence
- DPCM conflict (rare)

---

## Debugging Tools

### Per-dot PPU and CPU traces

The test harness records per-PPU-dot state traces and CPU boot traces behind
its own features (`ppu-state-trace`, `cpu-boot-trace`); the procedure is
[`../ppu-trace-tooling.md`](../ppu-trace-tooling.md). Comparing a trace with a
reference emulator's output (never its source) is described in
[`../tooling/oracle-tooling-setup.md`](../tooling/oracle-tooling-setup.md).

### Regression bisection

`scripts/regression-bisect/` wraps `git bisect run` around a chosen harness
test, mapping its exit code to good / bad / skip; see its `README.md`.

---

## Test ROM Debugging

### Using nestest

nestest runs as an integration test that compares the CPU against the
golden log from `$C000` (`crates/rustynes-test-harness/tests/nestest.rs`):

```bash
cargo test -p rustynes-test-harness --features test-roms --test nestest
```

A failure names the first log line that differs.

### blargg Tests

**Run one suite** (the test files are in `crates/rustynes-test-harness/tests/`):

```bash
cargo test -p rustynes-test-harness --features test-roms --test blargg_cpu
```

**Interpret results** (the protocol `crates/rustynes-test-harness/src/blargg.rs`
reads):

- The ROM writes the signature `$DE $B0 $61` to `$6001-$6003` once its
  status is valid
- `$6000` = `$80`: still running; `$81`: needs a reset
- `$6000` = `$00-$7F`: finished with that result code (`$00` = pass)
- A text message is at `$6004` onward

---

## Performance Profiling

### CPU Profiling (Linux)

**Using perf**:

```bash
cargo build --release -p rustynes-frontend
perf record -g ./target/release/rustynes rom.nes
perf report
```

**Using flamegraph**:

```bash
cargo install flamegraph
cargo flamegraph --bin rustynes -- rom.nes
```

### Memory Profiling

**Using valgrind (massif)**:

```bash
valgrind --tool=massif ./target/release/rustynes rom.nes
ms_print massif.out.<pid>
```

---

## References

- [NesDev Wiki: Debugging](https://www.nesdev.org/wiki/Debugging)
- [nestest ROM](https://www.nesdev.org/nestest.txt)
- [blargg Test Suite](http://blargg.8bitalley.com/nes-tests/)

---

**Related Documents**:

- [TESTING.md](TESTING.md) - Test suite
- [BUILD.md](BUILD.md) - Build instructions
- [CONTRIBUTING.md](CONTRIBUTING.md) - Development workflow
