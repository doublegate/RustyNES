# `accuracycoin/` — AccuracyCoin Battery (Lowercase Layout)

The runtime ROM + license file for Chris Siebert's AccuracyCoin battery.
The lowercase directory is the path that the runtime harness expects;
the uppercase [`../AccuracyCoin/`](../AccuracyCoin/) directory holds the
upstream test catalog (TSV) that the diagnostic decoder needs, plus the
custom sub-test ROMs. It holds no copy of the battery ROM itself.

This file is `RUNTIME.md`, not `README.md`, because the two directories
differ only in case: on a case-insensitive filesystem (macOS, Windows) they
are one directory, and two `README.md` paths collide on clone.

## Files

| File | Author | License |
|------|--------|---------|
| `AccuracyCoin.nes` | Chris Siebert (100thCoin) | MIT |
| `LICENSE` | Chris Siebert | MIT (full text) |

## Source

`https://github.com/100thCoin/AccuracyCoin` (main branch, commit `a4807f1`,
fetched 2026-12-10 for v3.7.3, md5 `46c55cbeb397b6264eee5bae9d11529c`;
previously `66e87112`, fetched 2026-11-05 (v3.6.2, md5
`6cab1c9cc644e51ff4830fbe779f66d9`), `f5f41dc2`, fetched 2026-10-07 (v3.1.0),
`46199ae4`, fetched 2026-09-19, `69c8860`, fetched 2026-09-11, and `71f57fb`,
fetched 2026-05-10). Repository LICENSE is the MIT License,
<!-- REUSE-IgnoreStart -->"Copyright (c) 2025 Chris Siebert".<!-- REUSE-IgnoreEnd -->

The `69c8860` -> `46199ae4` window is two commits and **165 differing ROM
bytes**, and both commits are the same one-line defect in two places: a
missing `INC <ErrorCode` between sub-tests, which made two sub-tests of one
routine report the *same* failure code and so made `Fail(N)` ambiguous.
`9bc42d1e` fixed it in `TEST_MisalignedOAM2Addr`; `46199ae4` fixed it in
`TEST_FrozenOAM2Inc2` — the instance this project reported upstream. It
changes no verdict here, because the codes only distinguish *failures* and
the battery passes; re-extracting `SOURCE_CATALOG.tsv` from the new
`AccuracyCoin.asm` reproduces the committed TSV **byte-identically**, since
the insertion moves code and not the result-address map.

The `46199ae4` -> `f5f41dc2` window is nine commits: two new tests (`DMA
Landing on Write`, `DMC Reload Timing`), fixes to `DMC Sync`, `Misaligned OAM
Behavior` and `BG Serial In`, a renamed PPU "Data Bus" -> "IO Bus", and
546 bytes saved by new row macros (see `../AccuracyCoin/README.md`). One of
the fixes changed a verdict here. `adacbc23` ("stack fix") makes
`FAIL_MisalignedOAM_Behavior` pop the return address its `JSR` pushed. Before
it, a failure in tests 2-7 of that routine returned INTO the test body,
which ran on to its final `LDA #1` and recorded a pass, so this emulator's
three real failures there (tests 3, 6, 7) read as 144/144. The new ROM
exposed them; v3.1.0 fixes them (`docs/ppu-2c02.md`).

The `f5f41dc2` -> `66e87112` window is twelve commits: one new test (`DMC
Playback Rate`, suite `CPU Behavior 2`, result address `$0498`), an updated
`DMA Sync Pretest`, an updated `DMA Landing on Write`, a stack fix in
`Misaligned OAM Behavior`, and extra checks in the tests that rely on DMC
DMAs. This emulator passed the new ROM on first run with no emulator change
(147 of 147).

The `66e87112` -> `a4807f1` window is nine commits and adds or removes no
test: `extract_catalog.py` on the new source reproduces `SOURCE_CATALOG.tsv`
byte for byte (152 rows, every result address unchanged). `0e0ebb2` and
`48e596f` give `DMA Landing on Write` a prerequisite check of the PPU register
mirrors, synced to VBlank first; `fa5e134` fixes `CopyReturnAddressToByte0`,
which did not carry the subtraction of the return-address offset (renamed
`rtsOff`) into the pushed high byte, moves `TEST_NmiAndIrq`'s answer tables
off a page boundary and drops redundant `CMP #0`s; the rest is comments and
typos (`AccuracyCoin.asm` +127 / -114). This emulator passed the new ROM on
first run with no emulator change (147 of 147: 135 pass, 12 pass with a code,
0 fail); the only difference in the test's per-entry output is one diagnostic
trace that fires at frame 2682 where it fired at 2654, the time the new
prerequisite takes.

## What it is

AccuracyCoin is a single-NROM-cartridge battery of **147 NES accuracy
tests** (plus 5 print-only `DRAW` tests) spanning CPU, PPU, APU, bus, IRQ, NMI, dummy-read / dummy-write,
DMA, and mapper behaviour. It is interactive on real hardware (the user
navigates with D-Pad / A / Start), but our harness uses a fixed
button-press script that triggers "run all" and then reads the result
addresses out of CPU RAM directly.

Current pass rate (measured via the RAM-direct decoder), against a catalog
of 152 rows / 147 assigned tests: **100.00%** (147 of 147, v3.7.3 at
`a4807f1`; also at `66e87112` from v3.6.2). The last two
gaps were both on the `Advanced Sprite Evaluation` page — "Misaligned OAM2
Address" closed in v2.6.17, and "Frozen OAM2 Increment" in v2.6.18 on the
rule that a `$2001` mask change during dot N must not act on dot N
(`docs/accuracy-ledger.md`). Floor: 0.60.
See `docs/STATUS.md` for the authoritative breakdown.

## Harness

| Harness file | Purpose |
|--------------|---------|
| `crates/rustynes-test-harness/src/accuracy_coin.rs` | Drives ROM from power-on; reads pass-rate from RAM via the catalog decoder. |
| `crates/rustynes-test-harness/src/accuracy_coin_catalog.rs` | `OnceLock`-lazy 152-entry catalog parsed from the TSV in `../AccuracyCoin/SOURCE_CATALOG.tsv`. |
| `crates/rustynes-test-harness/tests/accuracycoin.rs` | The CI gate — prints per-suite breakdown + per-failing-test list. |

## Why two directories?

The integration harness `include_str!`s the upstream test catalog
(`../AccuracyCoin/SOURCE_CATALOG.tsv`) at compile time. The same harness
also reads the `.nes` ROM at runtime via the workspace-root-relative
path `tests/roms/accuracycoin/AccuracyCoin.nes`. The two directories
exist because of this case-sensitivity split — they are NOT duplicates
in spirit. The uppercase directory mirrors the upstream repository name.

## License

MIT (full text in `LICENSE`).
