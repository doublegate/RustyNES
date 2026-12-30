# Per-PPU-Dot State-Trace Tooling

> **REFERENCE FIREWALL (read first).** The Mesen2 oracle patches described below (a Lua
> `PpuCycle` event, per-cycle trace channels) are **instrumentation of a reference emulator to
> capture its output**, not code to bring into RustyNES. The `ref-proj/` clone they reference has
> been **removed from the repo and the agent's reach** (gitignored). If you genuinely need to
> regenerate one of these oracle traces, build the patched reference emulator **out of tree, outside
> the agent's allowed paths**, capture only its output, and diff — never open or reproduce its source
> into RustyNES. See the "MOST IMPORTANT RULE" section of `AGENTS.md` and
> `docs/ai-emulator-provenance-guardrails.md`.

Operator's guide for the Session-10 PPU observability tooling, with
Session-11 corrections applied. For the design rationale see
`docs/adr/0005-ppu-state-trace.md`. The Cascade A investigation
(`docs/audit/cascade-a-investigation-2026-05-19.md`) and the Session-11
validation run that found the Mesen2 Lua API mismatches
(`docs/audit/session-11-mesen2-trace-validation-2026-05-20.md`) are no
longer in the tree: both were removed in the pre-v1.0.0 documentation cleanup
(commit `7aecf60e`) and are recoverable from git history.

> **State at v3.8.1.** The RustyNES side (the recorder, the fixture and
> `ppu_trace_diff`) works as described below, at schema version 4 with
> 123-byte records. Until v3.8.1 the Mesen2-side emitter
> `scripts/mesen2_ppu_trace.lua` wrote schema version 1 with 113-byte records,
> which `ppu_trace_diff` refuses (`schema mismatch: file is v1, this build
> expects v4`). v3.8.1 (`T-PPU-TRACE-LUA-V4`) brought the script to schema 4:
> it zero-fills `oam_bus_copybuffer` and `data_buffer` (not in Mesen2's flat
> state table) and fills `cpu_cycle` from the key `cpu.cycleCount` when
> present, else zero. What was checked is the byte layout only: the script run
> under a plain Lua 5.4 with a stubbed `emu` table writes a 16 + 16 x 123 byte
> file that `ppu_trace_diff` loads and compares field by field (a flipped
> `data_buffer` byte is reported by name). The script has NOT been run in
> Mesen2 since the change, so the `cpu.cycleCount` key is unconfirmed. The
> same change made `ppu_trace_diff` compare `oam_bus_copybuffer` and
> `data_buffer`, which schema 2 and 3 had added to the record but not to the
> comparator; `cpu_cycle` stays uncompared because it locates a record rather
> than describing PPU state.

## Important caveats from Session-11

* **Mesen2's Lua API has no per-scanline or per-dot callback.** The
  finest granularity is `endFrame` (once per frame at PPU
  `(scanline=240, dot=0)`). A faithful per-PPU-dot reference trace
  canNOT be produced by Lua alone. The reference-trace script
  therefore emits one record per frame; the matching RustyNES-side
  capture should narrow to `scanline=240, dot=0` only (see env-var
  presets below).
* **Mesen2 needs an X11 display even in `--testRunner` mode.** On
  Linux wrap calls in `xvfb-run -a`. The CLI surface is
  `--testRunner <rom> <script.lua>` (note capital R).
* **Mesen2's Lua sandbox blocks `io.open` by default.** Set
  `~/.config/Mesen2/settings.json` `"AllowIoOsAccess": true` once
  per investigator's machine before the reference-trace script can
  write its `.bin` output. Without `MESEN2_PPU_TRACE_OUT` that is
  `mesen2_ppu_trace.bin` in `$XDG_RUNTIME_DIR`, or in `$HOME` where that is unset
  or empty, or else in the current folder; the other `scripts/mesen2_*.lua` do the
  same under their own names.
* **`emu.getState()` returns a FLAT table with dotted-string keys.**
  E.g. `state["ppu.frameCount"]` works, `state.ppu.frameCount` is
  always nil. The Session-10 script's nested-table assumption was
  the load-bearing reason it emitted zero records during its first
  validation run; the bug is now fixed.

## Mesen2 vs RustyNES per-frame comparison preset

To capture comparable traces of AccuracyCoin cold boot:

```bash
# 1. RustyNES side — per-frame trace at scanline 240 / dot 0:
env RUSTYNES_PPU_TRACE_RAW_BOOT=1 \
    RUSTYNES_PPU_TRACE_START_FRAME=0 \
    RUSTYNES_PPU_TRACE_END_FRAME=15 \
    RUSTYNES_PPU_TRACE_SCANLINE_LO=240 \
    RUSTYNES_PPU_TRACE_SCANLINE_HI=240 \
    RUSTYNES_PPU_TRACE_DOT_LO=0 \
    RUSTYNES_PPU_TRACE_DOT_HI=0 \
    RUSTYNES_PPU_TRACE_OUT=/tmp/rustynes_cold.bin \
    cargo test -p rustynes-test-harness --release \
        --features test-roms,ppu-state-trace \
        --test ppu_state_trace_fixture -- --nocapture

# 2. Mesen2 side — same window, Lua script handles Start press:
env MESEN2_PPU_TRACE_OUT=/tmp/mesen2_cold.bin \
    MESEN2_PPU_TRACE_START=0 \
    MESEN2_PPU_TRACE_END=15 \
    MESEN2_PPU_TRACE_START_PRESS_LO=300 \
    MESEN2_PPU_TRACE_START_PRESS_HI=305 \
    xvfb-run -a /path/to/mesen.appimage \
        --testRunner tests/roms/accuracycoin/AccuracyCoin.nes \
        scripts/mesen2_ppu_trace.lua

# 3. Diff (Mesen2 cannot emit sprite-eval FSM / sprite line-up /
# BG latches; skip those fields):
target/release/ppu_trace_diff \
    --reference /tmp/mesen2_cold.bin \
    --actual /tmp/rustynes_cold.bin \
    --all-divergences \
    --skip-fields sprite_eval_n,sprite_eval_m,sprite_eval_found,\
sprite_eval_sec_idx,sprite_eval_copying,\
sprite_eval_overflow_search,sprite_eval_done,\
sprite_eval_read_latch,spr_shift_lo,spr_shift_hi,\
spr_attr,spr_x,at_shift_lo,at_shift_hi,nt_latch,\
at_latch,bg_lo_latch,bg_hi_latch,spr_count,\
spr_zero_in_line,nmi_line,secondary_oam,\
oam_bus_copybuffer,data_buffer
```

---

This tooling is the PPU-side analogue of `crates/rustynes-core/src/irq_trace.rs`
(the per-CPU-cycle IRQ trace fixture that empirically unblocked
Phase B4 of Track C1; see ADR 0002 §"Test fixture"). Same design
pattern (linear buffer with overflow counter, feature-gated, binary

* CSV output, integration-test consumer) applied to PPU state.

---

## Feature flag

`ppu-state-trace`, off by default. Lives in:

* `crates/rustynes-ppu/Cargo.toml` — the recorder code itself + the
  storage field on the `Ppu` struct.
* `crates/rustynes-core/Cargo.toml` — forwards to `rustynes-ppu`.
* `crates/rustynes-test-harness/Cargo.toml` — forwards to `rustynes-core`;
  also gates the `ppu_trace_diff` binary + the
  `ppu_state_trace_fixture` integration test.

When the feature is OFF, every byte of overhead is gone:

* The `state_trace` field on `Ppu` is not present (`#[cfg(...)]`).
* The per-tick recording hook does not compile (`#[cfg(...)]`).
* The `enable_state_trace` / `take_state_trace` / `build_state_record`
  API does not exist.
* The `ppu_trace_diff` binary does not link.
* The `ppu_state_trace_fixture` integration test does not run.

Verified: `cargo check -p rustynes-ppu` (no features) is byte-identical
to pre-Session-10.

---

## Recording a trace from RustyNES

### Option A — via the integration-test fixture

The committed fixture at
`crates/rustynes-test-harness/tests/ppu_state_trace_fixture.rs` is the
turn-key invocation. It boots `AccuracyCoin`, runs the
splash + Start press, then captures a configurable window:

```bash
cd /path/to/RustyNES

# Default: frames 310..=320, visible field only (~82k records per frame).
cargo test -p rustynes-test-harness \
    --release \
    --features test-roms,ppu-state-trace \
    --test ppu_state_trace_fixture \
    -- --nocapture
```

The fixture writes:

* `target/ppu_trace/accuracycoin_default.bin` — packed binary
  trace.
* `target/ppu_trace/accuracycoin_default.preview.csv` — first 200
  records as CSV (full CSV would be too big; use the binary +
  diff tool for full inspection).

Override the window via environment variables (no recompile
needed):

```bash
RUSTYNES_PPU_TRACE_START_FRAME=325 \
RUSTYNES_PPU_TRACE_END_FRAME=327 \
RUSTYNES_PPU_TRACE_OUT=/tmp/inc4014_test2.bin \
    cargo test -p rustynes-test-harness --release \
        --features test-roms,ppu-state-trace \
        --test ppu_state_trace_fixture \
        -- --nocapture
```

### Option B — programmatically

```rust
use rustynes_core::Nes;
use rustynes_core::rustynes_ppu::state_trace::{PpuStateTrace, PpuTraceConfig};

let mut nes = Nes::from_rom(&bytes)?;
// Boot the ROM to wherever the bug reproduces ...
for _ in 0..306 { nes.run_frame(); }

let cfg = PpuTraceConfig::visible_only(310..=320);
let trace = PpuStateTrace::with_capacity(4_000_000, cfg);
nes.bus_mut().ppu_mut().enable_state_trace(trace);

for _ in 0..15 { nes.run_frame(); }

let trace = nes.bus_mut().ppu_mut().take_state_trace().unwrap();
std::fs::write("trace.bin", trace.to_binary())?;
```

`PpuTraceConfig` presets:

| Constructor | Scanline window | Dot window | Per-frame records |
|-------------|----------------|-----------|------------------|
| `all(frames)` | all (-1..=260/310) | all (0..=340) | ~89k |
| `visible_only(frames)` | 0..=239 | 0..=340 | ~82k |
| `sprite_eval_window(frames)` | 0..=239 | 64..=256 | ~46k |

Custom windows: build `PpuTraceConfig { frame_range, scanline_range,
dot_range }` directly. All ranges are inclusive.

---

## Recording a reference trace from Mesen2

### Approach A (default) — Lua script, per-frame granularity

`scripts/mesen2_ppu_trace.lua` is the Mesen2-side reference-trace
emitter. It produces a binary file with the SAME schema the
RustyNES fixture emits, so the `ppu_trace_diff` CLI can compare
the two.

Setup:

1. Install Mesen2: <https://www.mesen.ca/> or
   `yay -S mesen2-git` on Arch-family distros.
2. Load `tests/roms/accuracycoin/AccuracyCoin.nes` in Mesen2.
3. **Tools** > **Script Window** > **File** > **Open** —
   navigate to `scripts/mesen2_ppu_trace.lua`.
4. Set the window through environment variables (the script's
   `CONFIG` table reads them, with these defaults):
   * `MESEN2_PPU_TRACE_OUT` — where the `.bin` will be written
     (default `$XDG_RUNTIME_DIR/mesen2_ppu_trace.bin`).
   * `MESEN2_PPU_TRACE_START` / `MESEN2_PPU_TRACE_END` — capture
     window. For AccuracyCoin the test runner starts at ~frame 306;
     the default `310..=350` window covers the first ~40 frames of
     test execution.
   * `MESEN2_PPU_TRACE_START_PRESS_LO` / `_HI` — the frames Start is
     held (default `300..=305`, the same as the RustyNES fixture).
5. Press **F1** in the Script Window to arm the script.
6. Press **Start** on the controller (in Mesen2's controller
   config or via your keyboard map) to launch the AccuracyCoin
   battery. The script logs progress every 10 frames.
7. When the `END_FRAME` is reached the script closes the file
   and logs the final record count.

**Granularity caveat**: the script registers on
`emu.eventType.endFrame` and emits ONE record per frame, at
`(scanline=240, dot=0)` (see "Important caveats from Session-11"
above). Capture the RustyNES side with a matching scanline window
of `240..=240` and dot window of `0..=0` (the env-var preset above).
This paragraph first said the script emitted one record per
scanline through an `emu.eventType.scanline` callback; Session-11
found that callback does not exist, and the script was changed to
`endFrame`.

Recommended `ppu_trace_diff` invocation when the Mesen2 side is
per-frame:

```bash
./target/debug/ppu_trace_diff \
    --reference /tmp/mesen2_inc_4014.bin \
    --actual target/ppu_trace/accuracycoin_default.bin \
    --skip-fields sprite_eval_n,sprite_eval_m,sprite_eval_found,sprite_eval_sec_idx,sprite_eval_copying,sprite_eval_overflow_search,sprite_eval_done,sprite_eval_read_latch,spr_shift_lo,spr_shift_hi,spr_attr,spr_x,spr_count,spr_zero_in_line,at_shift_lo,at_shift_hi,nt_latch,at_latch,bg_lo_latch,bg_hi_latch,secondary_oam,oam_bus_copybuffer,data_buffer \
    --first-divergence
```

The skipped fields are the ones Mesen2's Lua API does NOT expose
via `emu.getState()`; the script writes zeros into them. The
remaining fields (frame, scanline, dot, ctrl, mask, status,
oam_addr, v, t, fine_x, w_toggle, bg_shift_lo, bg_shift_hi,
oam_fnv1a64, nmi_line) ARE compared. `oam_bus_copybuffer` and
`data_buffer` (schema 2 and 3) are compared between two RustyNES traces and
skipped here, because the script writes zeros for them; `cpu_cycle` is never
compared. Since v3.8.1 a reference with no records against an actual with
some exits 1 ("one trace is empty"), not 0.

### Approach B (fallback) — parse Mesen2's trace log

If finer-than-scanline reference resolution is required, the
fallback is to parse Mesen2's built-in debugger trace log
(**Tools** > **Debugger** > **Trace Logger**). Mesen2's trace
log dumps per-CPU-cycle CPU state including the cycle's PPU
scanline + dot. A future companion script
(`scripts/parse_mesen2_trace_log.py`, **not** included in
Session-10 — deferred until needed) would convert that log to
our binary schema by interpolating PPU state from the per-cycle
samples. Documented here as the escape hatch.

### Approach C (landed 2026-05-23) — Mesen2 source patch for `EventType::PpuCycle`

For the v1.0.0-final work (Phase 0 of its plan), a small Mesen2 C++ patch lands a new
`EventType::PpuCycle` event that Lua scripts can register for to
get TRUE per-PPU-cycle granularity (89342 events per NTSC frame).
The patch is local to an **out-of-tree** working clone of upstream
Mesen2 (kept outside the repo and the agent's allowed paths;
historically `ref-proj/Mesen2/`, now removed) and lives in two
files:

1. `Core/Shared/EventType.h` — adds `PpuCycle` to the `EventType`
   enum (positioned between `CodeBreak` and the
   `LastValue` sentinel so `magic_enum::enum_entries<EventType>`
   picks it up).
2. `Core/NES/NesPpu.cpp::Exec` — emits
   `_emu->ProcessEvent(EventType::PpuCycle)` immediately after the
   existing `_emu->ProcessPpuCycle<CpuType::Nes>()` call (line
   ~1365 pre-patch).

Build with the standard upstream invocation:

```bash
cd /path/to/out-of-tree/Mesen2   # outside the repo + the agent's reach
# Touch all .cpp files that #include the EventType.h chain so
# magic_enum re-runs at compile time:
find Core -name "*.cpp" | xargs grep -l "ScriptingContext\.h\|EventType\.h" | xargs touch
make -j20
```

The resulting `bin/linux-x64/Release/Mesen` + `MesenCore.so`
expose `emu.eventType.ppuCycle` to Lua. Verify with:

```bash
strings -a bin/linux-x64/Release/MesenCore.so | grep -aE '^PpuCycle$'
```

Should output `PpuCycle`. Lua scripts then register a per-cycle
callback via:

```lua
emu.addEventCallback(function() ... end, emu.eventType.ppuCycle)
```

Inside the callback, `emu.getState().ppu.cycle` /
`emu.getState().ppu.scanline` give the current PPU position
(note flat-key access per Session-11 caveat: use
`emu.getState()["ppu.cycle"]`). Per-cycle Lua overhead is
non-negligible (~10 µs/call); plan for ~1-5 effective FPS under
`xvfb-run -a --testRunner` mode. Acceptable for offline oracle
capture against the custom-sub-test ROMs that boot to target
test by frame ≤ 400.

The patch is **NOT** upstreamed — it lives only in the
out-of-tree Mesen2 clone (never inside this repo). CI builds of
RustyNES do not depend on a patched Mesen2; the per-PPU-cycle
oracle is invoked only by investigator-side manual runs during
accuracy-fix development. Documented as Approach C so future
investigators can re-apply the same two-file patch to their own
out-of-tree Mesen2 build.

---

## Diffing two traces

The `ppu_trace_diff` CLI reads two binary traces and reports
field-level divergences:

```bash
# Build (feature-gated).
cargo build -p rustynes-test-harness --features ppu-state-trace --bin ppu_trace_diff

# First divergence only (default).
./target/debug/ppu_trace_diff \
    --reference /tmp/mesen2_inc_4014.bin \
    --actual target/ppu_trace/accuracycoin_default.bin

# All divergences, cap at 5 reports.
./target/debug/ppu_trace_diff \
    --reference /tmp/mesen2_inc_4014.bin \
    --actual target/ppu_trace/accuracycoin_default.bin \
    --all-divergences --max-reports 5

# Skip fields that one side doesn't populate.
./target/debug/ppu_trace_diff \
    --reference /tmp/mesen2_inc_4014.bin \
    --actual target/ppu_trace/accuracycoin_default.bin \
    --skip-fields oam_fnv1a64,t
```

Exit codes:

* `0` — traces equivalent under the chosen comparator.
* `1` — divergence reported.
* `2` — parse / I/O error.

Output format per divergence:

```text
[diff @ frame=315 scanline=12 dot=137]
  (anchor: ref(frame=315,scanline=12,dot=137) vs actual(frame=315,scanline=12,dot=137))
    spr_shift_lo                   ref=[00, 03, 00, 00, ...] actual=[00, 04, 00, 00, ...]
    spr_count                      ref=2                  actual=3
```

---

## Schema versioning

Binary schema version is **`4`** (v2.6.5), and the record is
**123 bytes**. It was `1` at Session-10; this section had not
been moved since, which is how a spec becomes a stale claim
about the layout beneath it.

| schema | added | why |
|---|---|---|
| 2 | `oam_bus_copybuffer` | v2.5.6 — the sprite-eval gate observed a model the diagnostic did not expose |
| 3 | `data_buffer` | v2.6.5 — the `$2007` read buffer, for the PPU DATA state machine |
| 4 | `cpu_cycle` | v2.6.5 — stamps each per-dot record with the CPU cycle it belongs to |

**`cpu_cycle` is what makes two consoles comparable at dot
resolution at all.** Without it a reader has to infer the
cycle from the dot, and the two sides stamp their records at
different points within the cycle — which produced, and then
retracted, a "two-dot CPU/PPU alignment" diagnosis in v2.6.5
(sibling ledger 3.39 / 3.42). It is written by
`Bus::set_trace_cpu_cycle` in `cpu_clock`, the path a running
console takes. Until v2.9.8 there was a second call site in the
pre-v2.0.0 `tick_one_cpu_cycle` (removed with ADR 0042). Wiring
only that one left every record `0` while the field, the column
and the plumbing all looked correct, which is what
`state_trace_records_carry_their_cpu_cycle` exists to catch.

Bump
`PPU_TRACE_SCHEMA_VERSION` in
`crates/rustynes-ppu/src/state_trace.rs` whenever the
`PpuStateRecord` byte layout changes; the `to_binary` /
`from_binary` round trip will refuse to load a mismatched
version with a clear `schema mismatch: file is vN, this build
expects vM` error.

A const-time `RECORD_SIZE` check in `state_trace.rs` catches
accidental drift at compile time. Run `cargo test
-p rustynes-ppu --features ppu-state-trace state_trace::tests`
to exercise the full schema roundtrip suite.

---

## Determinism contract

The recorder is strictly **read-only** — it reads `&self` at
the end of every `Ppu::tick` and pushes a packed record into a
bounded buffer. It never writes to PPU state, never calls into
the bus, never allocates beyond the bounded `Vec::push`. The
default-feature-off build is byte-identical to pre-Session-10
(see ADR 0005 §"Compliance with the determinism contract").

When the feature is ON, the build's behavior is byte-identical
EXCEPT for the cost of `Vec::push` calls into the trace
buffer (which only happens when `enable_state_trace` has been
called). The fixture asserts a binary-roundtrip invariant on
every run, so latent corruption of the trace is detected.

---

## Future work

* **Per-dot Mesen2 reference**: Approach C above (2026-05-23)
  gives a patched, out-of-tree build per-cycle events; no
  committed script uses them yet.
* **Compressed binary output**: tail of the trace file is
  highly compressible (most records differ from the prior by a
  handful of fields). LZ4 or gzip the binary out-of-band; the
  diff tool currently reads uncompressed only.
* **In-place per-scanline RLE**: requires a schema bump (the next
  is v5). Use reserved-flags bit 4 (TBD).
* **A schema with full per-record OAM**: see ADR 0005 §"Future
  schema bumps" (which numbers it v2; versions 2-4 have since gone
  to other fields, see "Schema versioning").
