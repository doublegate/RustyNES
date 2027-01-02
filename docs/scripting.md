# Lua scripting

RustyNES has an optional, sandboxed **Lua 5.4** scripting engine (the v1.1.0
flagship, Workstream E). Scripts can read and write emulator memory, inspect
CPU state, react to per-frame / per-access events, draw an overlay, and drive a
few control actions.

Scripting is **off by default**. The reference engine is **native-only** (it
embeds vendored Lua 5.4 via `mlua`, which needs a C toolchain). Build it in
with:

```bash
cargo run --release -p rustynes-frontend --features scripting -- path/to/rom.nes
```

A build without the feature is byte-identical to a plain build (no Lua, no `cc`
dependency), and the default wasm builds never include it.

## Experimental wasm backend (piccolo)

There is also an **experimental, off-by-default wasm Lua backend** built on
[piccolo](https://crates.io/crates/piccolo) — a pure-Rust Lua VM with no C
dependency, so it compiles to `wasm32-unknown-unknown` where the native
`mlua`/`cc` path cannot. Enable it on the browser build with the `script-wasm`
feature:

```bash
cargo build -p rustynes-frontend --target wasm32-unknown-unknown --features script-wasm
```

Load a script from the browser via the JS bridge:
`window.wasm_bindgen.rustynes_load_script("emu.onFrame(function() ... end)")`
(and `rustynes_stop_script()` to unload). Output goes to the browser console.

The piccolo backend is **explicitly NOT byte-parity** with the native mlua
engine — it is a different VM with a different (incomplete) Lua 5.4
implementation and its own GC + fuel accounting. This is acceptable because
scripts are observational / overlay + *gated* writes and are **never** part of
the framebuffer/audio determinism oracle (AccuracyCoin / nestest / TAS /
netplay). See [ADR 0012](adr/0012-wasm-lua-piccolo-backend.md).

What the piccolo backend supports vs. not:

| Capability | piccolo (wasm) | mlua (native) |
|---|---|---|
| `emu.onFrame` | yes | yes |
| `emu.read` / `peek` / `readRange` | yes (per-frame **snapshot**) | yes (live) |
| `emu.cpu` / `frame` / `cycle` | yes (snapshot) | yes (live) |
| `emu.log` / `print` | yes | yes |
| `emu.drawText` / `drawRect` / `drawPixel` / `drawLine` | yes | yes |
| `memory:peek` / `peek_ppu` / `read_chr` / `read_palette` / `read_oam` / `read_range` | yes (snapshot) *(v2.1.10)* | yes (live) |
| `memory:poke` | yes — gated + **deferred** *(v2.1.10)* | yes — gated, live |
| `emu.write` | yes — gated + **deferred** (applied after the frame's callbacks; the snapshot is updated so a same-frame read sees it) | yes — gated, live |
| `emu.pause` / `saveState` / `loadState` | applied *(v3.8.4; dropped before)*; a state is loaded when the browser has read it | applied |
| `emu.setInput` | applied, gated *(v3.8.4; dropped before)* | applied |
| `emu.onExec` / `onRead` / `onWrite` | **no-op** (native-only) | yes |
| `emu.onNmi` / `onIrq` | **no-op** (native-only) | yes |
| `emu.addEventCallback` (`reset` / `spriteZeroHit` / `codeBreak` / `startFrame` / …) | **no-op** (registers cleanly, never fires; native-only) | yes |

As of **v2.1.10 "Creator Tools"** the piccolo backend gained the read-parity
`memory` table (CPU / PPU / palette / CHR / OAM reads served from an extended
per-frame snapshot; `poke` keeps the same gated + deferred contract as
`emu.write`) and the `emu.drawLine` primitive, closing most of the read + HUD
gap. The remaining native-only carve-out is the per-access / per-interrupt
replay callbacks and the host-fired lifecycle events (`addEventCallback`), which
need the native event dispatch — they register as no-ops on wasm so a portable
script does not error (ADR 0012).

The runaway-loop guard is shared in spirit: piccolo's `Fuel` is fed the same
per-frame instruction budget (`DEFAULT_INSTRUCTION_BUDGET`, 1,000,000), and
exhaustion surfaces as a `ScriptError::Budget`.

**The piccolo backend has no heap limit (v2.9.0 re-audit NF-09).** The 64 MiB
limit below (SEC-02) is native-only. piccolo 0.3.3 allocates through a
`gc-arena` 0.5.3 arena that reports how much it holds (`Lua::gc_metrics()`) but
offers no limit, no fallible allocation and no allocator hook, so an allocation
cannot be refused: a script that keeps growing a string (piccolo has no
`string.rep`, but `..` allocates) can exhaust the browser tab's memory. A
check of the reported total between small fuel slices could abort such a
script after the fact; it is not built, and would be weaker than SEC-02, not
equal to it. The exposure is the user's own tab, with an experimental,
off-by-default feature. The host-queue bounds do apply (the log and draw count
caps, and the 4 KiB `drawText` clip from NF-03); the NF-01 and NF-02 holes do
not exist here, since piccolo runs no `__gc` finalizers and has no C pattern
functions.

On the native (mlua) backend, v2.7.3 closed three ways around the sandbox's
limits (frontend audit SEC-02 / SEC-03):

- **The budget cannot be caught.** The instruction hook raises an ordinary Lua
  error, and `pcall`, `xpcall` and `coroutine.resume` catch ordinary errors, so a
  runaway loop wrapped in any of them used to catch its own abort and run
  forever, holding the emulator lock. The sandbox replaces those three with
  wrappers that re-raise once the budget has tripped this frame. Ordinary errors
  are still caught as usual.
- **Coroutines are under the budget.** The hook was bound to the main thread,
  and mlua removed it inside every coroutine, so a loop in a coroutine ran with
  no budget at all. It is now a global hook, which Lua copies into each new
  coroutine.
- **The heap is capped at 64 MiB.** An allocation past it fails with a Lua
  memory error rather than exhausting the host.

The v2.9.0 re-audit found more code the budget could not reach, and v2.9.0
closes it on the native backend:

- **No `__gc` finalizers (re-audit NF-01).** Lua 5.4 runs a `__gc` metamethod
  with debug hooks switched off, so the budget hook never fires inside one, and
  a finalizer runs in whatever GC step reaches it (under the emulator lock) and
  again when the engine is closed (on **Stop**). An endless finalizer froze the
  app, and pressing Stop froze it again. `setmetatable` now raises an error for
  any metatable that carries a `__gc` key. That is sufficient because Lua arms a
  finalizer only if `__gc` is present when `setmetatable` runs; adding it to the
  metatable afterwards is inert, and a test pins that.
- **Pattern matching is under the budget (re-audit NF-02).** `string.find`,
  `string.match`, `string.gmatch` and `string.gsub` were single C calls, and the
  budget hook only fires between VM instructions. Lua patterns backtrack, so
  `string.rep('a', 3000):find('.-.-.-.-b')` did roughly n^4 steps with no VM
  instruction at all and hung the app. The four functions (and the `s:find(...)`
  method form, which resolves through the same `string` table) are now a Rust
  re-expression of Lua 5.4's own matcher (`lua_pattern.rs`, derived from Lua's
  MIT-licensed `lstrlib.c` and declared as such) that counts its steps and
  charges them to the frame's instruction budget; an exhausted budget raises the
  same uncatchable abort as a runaway loop. One step is charged per pattern item
  tried and per repetition, and linear work (a plain `find`'s scan, gsub output)
  at one step per 64 bytes. Results and error messages match the C library
  across a 145-case parity test; two error texts differ, and are listed in the
  module docs. gsub's output buffer is host memory, so it is capped at the
  64 MiB heap limit and fails with Lua's own "not enough memory". The cap is
  checked before every append, not only between matches: until review on #561
  one replacement string full of `%0` escapes could grow the buffer far past
  it within a single match (`gsub_output_never_passes_the_cap`).
- **Strings copied to the host are bounded (re-audit NF-03).** The 64 MiB limit
  covers the Lua heap, but a string a script hands to the host is copied out of
  it: 128 `emu.drawText` calls with one 8 MiB string held 1 GiB of host memory,
  and `userdata.set` the same, persistently. Every copy out of Lua now has a
  bound, set by how long the host keeps it:

  | Copy | Bound | Over it |
  | --- | --- | --- |
  | `emu.drawText` text; `client.opentool` / `addcheat` / `removecheat`; `tastudio` markers, branch text, cell text and icon keys | 4 KiB each (the log-line cap), so with the 8,192-per-frame count cap each queue holds at most 32 MiB | clipped |
  | one `comm.*` request (URL plus body or payload) | 1 MiB | Lua error |
  | the `comm.*` outbound queue, between host drains | 16 MiB | not queued; `httpGet` / `httpPost` / `ws_open` / `mmfRead` return 0 |
  | the script's memory-mapped files (names plus mapped regions, header and page rounding included; v3.5.0) | 16 MiB and 256 names | write dropped |
  | inbound WebSocket text the frame thread has not drained (v3.5.0), 64 bytes a message on top (v3.8.2) | 4 MiB, then the socket is not read until it drains; one message or frame at most 1 MiB | a larger message closes the socket |
  | outbound WebSocket text waiting for the socket (v3.7.6) | 4 MiB and 1,024 messages | message dropped, socket kept; the first drop is reported on stderr |
  | a `userdata` key / value | 4 KiB / 1 MiB | Lua error |
  | the `userdata` store | 16 MiB and 65,536 keys | Lua error |

  Each queue has its own bound rather than sharing one pool, because hosts
  drain different queues (mobile drains only the log), and a shared pool would
  let an undrained queue starve the others. A restored `userdata` store obeys
  the same limits; an entry that does not fit is skipped.
- **Stop stops the `comm.*` backlog (re-audit NF-08, `script-ipc`).** The
  desktop's IPC worker queue was unbounded and survived **Stop**; each HTTP
  request can take up to 20 s, so a stopped script's requests kept going out,
  and the next load blocked the window while the old worker drained them.
  **Stop** now drops the IPC host, which cancels its backlog at the next request
  boundary and waits at most 100 ms for a request in flight (it is then left to
  finish on its own, bounded by its timeout). The queue holds at most 256
  requests; a request refused because it is full is answered at once as a
  transport failure (`status = 0` / an empty buffer / a closed socket) and the
  console notes it, and the frame thread never waits on it.

## Loading a script

Open the console: **Debug → Execution → Lua Script**. Click **Load .lua…**, pick a file, and it runs immediately. The
console shows `print` / `emu.log` output, the loaded path, the `onFrame`
callback count, and any load / runtime error. **Reload** re-reads the file;
**Stop** unloads it.

Nine examples live in [`examples/scripts/`](../examples/scripts) (the full
list is under [Example script library](#example-script-library)), among them
`hud.lua` (an on-screen frame/PC HUD), `ram_watch.lua` (a write tracer + RAM
dump), and the v1.5.0 dev/TAS set — `memory_scanner.lua` (a Cheat-Engine-style
RAM next-scan), `tas_frame_analysis.lua` (rolling in-memory checkpoints +
`pause_at_frame` + per-frame deltas), and `game_state_tracker.lua` (a
symbol-aware HUD that resolves watched fields by name).

## The `emu` API

### Memory

| Call | Description |
|---|---|
| `emu.read(addr)` | Read one byte from the CPU bus (`$0000-$FFFF`), side-effect-free. |
| `emu.readRange(addr, len)` | Read `len` bytes starting at `addr`; returns a 1-based array. |
| `emu.write(addr, value)` | Write a byte into **system RAM** (`$0000-$1FFF`). See *Determinism* below. |

### State

| Call | Description |
|---|---|
| `emu.cpu()` | Table `{ a, x, y, s, p, pc }` — the current CPU register file. |
| `emu.frame` | The current frame number (a value, refreshed each pump). |
| `emu.cycle` | The cumulative CPU cycle counter. |

### Callbacks

| Call | When it fires |
|---|---|
| `emu.onFrame(fn)` | Once per emulated frame. |
| `emu.onExec(addr, fn)` | After a frame, for each time the CPU executed an instruction at `addr` (`fn(addr)`). |
| `emu.onRead(addr, fn)` | After a frame, for each CPU read of `addr` (`fn(addr, value)`). |
| `emu.onWrite(addr, fn)` | After a frame, for each CPU write to `addr` (`fn(addr, value)`). |
| `emu.onNmi(fn)` | After a frame, once per NMI the CPU serviced that frame (`fn(vector)`, `vector == 0xFFFA`). |
| `emu.onIrq(fn)` | After a frame, once per IRQ / BRK the CPU serviced that frame (`fn(vector)`, `vector == 0xFFFE`). |

`onExec` / `onRead` / `onWrite` / `onNmi` / `onIrq` are **observational** and are
dispatched by replaying the frame's trace / bus-access / interrupt-service logs
*after* the frame completes — they report what happened, they do not intercept
execution mid-instruction (a deliberate limitation that keeps the cycle-accurate
core `#![no_std]` and the determinism contract intact; see ADR 0010).

`onNmi` / `onIrq` tap the CPU's **committed** interrupt-service commit point
(`Bus::notify_irq_service`, the same point the IRQ trace records) — the cycle the
CPU fetches its service vector — *not* the speculative `poll_nmi` / `poll_irq`
sampler that ADR 0010 flagged as unreliable (removed at v2.9.8, ADR 0042). So a callback sees exactly the
interrupts the CPU actually serviced, in service order, classified by the vector
that was fetched (`0xFFFA` ⇒ NMI, `0xFFFE` ⇒ IRQ/BRK — robust even when an NMI
hijacks an in-progress IRQ/BRK sequence).

### Control

| Call | Effect |
|---|---|
| `emu.pause()` | Pause emulation. |
| `emu.saveState(slot)` | Save to numbered slot. |
| `emu.loadState(slot)` | Load from numbered slot (ignored under RA-hardcore). |
| `emu.setInput(port, buttons)` | Override port `port`'s (0 = P1, 1 = P2) controller buttons for the next frame (`buttons` is the standard NES bitmask: bit 0 = A, 1 = B, 2 = Select, 3 = Start, 4-7 = Up/Down/Left/Right). Merged at the deterministic late-latch; **gated identically to `emu.write`** (no-op under netplay / TAS replay / RA-hardcore). |

### Overlay + logging

| Call | Effect |
|---|---|
| `emu.drawText(x, y, text [, color])` | Draw text (NES px coords; `color` is `0xRRGGBBAA`, default white). |
| `emu.drawRect(x, y, w, h [, color])` | Draw a filled rectangle. |
| `emu.drawPixel(x, y [, color])` | Draw a single pixel. |
| `emu.drawLine(x1, y1, x2, y2 [, color])` *(v2.1.10)* | Draw a straight line segment — the fourth HUD primitive, ideal for graphs / plots / hitbox overlays. Full mlua + piccolo parity. |
| `emu.log(...)` | Append to the console. `print(...)` is redirected here too. At most 8,192 lines per frame, each cut at 4 KiB (the queue is host memory, outside the script heap limit). |

All four draw primitives are pure overlay: they decorate the presented frame and
are **never** write-gated (drawing cannot perturb deterministic state).

Overlay coordinates are NES-framebuffer space (256×240), mapped onto the actual
letterboxed game rect — honouring 8:7 pixel-aspect correction and the overscan
crop — so HUD coordinates line up with game pixels.

### Driving the emulator (v1.6.0 Workstream B2)

The callbacks above are *reactive* — the host drives the emulator and calls your
`onFrame` once per frame. The **driving** primitives let a single script drive
the emulator a frame at a time instead, the FCEUX / BizHawk model that bots and
TAS scripts want: linear "do this, advance one frame, then do that" logic.

| Call | Effect |
|---|---|
| `emu.run(fn)` | Register `fn` as the **driving coroutine**. It runs until it next calls `emu.frameadvance()`. Only one driver is active at a time (a later `emu.run` replaces it). |
| `emu.frameadvance()` | Yield control back to the emulator. The host advances **exactly one frame**, then resumes the coroutine where it left off, so each `emu.frameadvance()` corresponds to one emulated frame. |

```lua
emu.run(function()
  while true do
    emu.setInput(0, 0x01)  -- hold A
    emu.frameadvance()     -- one frame elapses, then we resume here
  end
end)
```

`emu.frameadvance()` is a thin alias of Lua's `coroutine.yield()`, so it only
works inside the coroutine `emu.run` creates; calling it elsewhere raises an
error (surfaced to the script console, never a host crash). A driver that
returns simply stops being resumed.

Driving is **determinism-safe**: a driver issues the same `emu.write` /
`emu.setInput` / `load_state` effects as any callback, and those are gated
identically to `emu.write` (a silent no-op under netplay / TAS replay /
RA-hardcore). Driving is **native-only** (the mlua backend), the same carve-out
as the dev/TAS API below. See `examples/scripts/driving_loop.lua`.

## The dev / TAS API (v1.5.0 Workstream B)

A deeper automation surface for memory inspection, cart introspection,
in-script checkpointing, and symbol-aware debugging. These tables and methods
are **native-only** (the mlua backend) — the same documented carve-out as
`onExec` / `onNmi` (the experimental piccolo/wasm backend keeps the v1.2.0
subset; see [ADR 0012](adr/0012-wasm-lua-piccolo-backend.md)). All
state-mutating calls are **gated identically to `emu.write`** (a silent no-op
under netplay / TAS replay / RA-hardcore), so they cannot perturb a
deterministic / locked session.

> These new tables use **colon-call** syntax (`memory:peek(addr)`,
> `cart:mapper_id()`, `emu:save_state(1)`, `sym:addr("main")`). The original
> `emu.read` / `emu.write` / `emu.saveState` (dot form) are unchanged.

### `memory` — explicit CPU + PPU memory access (B1)

| Call | Description |
|---|---|
| `memory:peek(addr)` | One CPU-bus byte (`$0000-$FFFF`), side-effect-free (`$2002` does not clear VBL; `$2007` does not advance the read buffer). |
| `memory:read_range(addr, len)` | `len` CPU bytes from `addr` (wrapping), 1-based array. `len` ≤ 65536. |
| `memory:peek_ppu(addr)` | One PPU-bus byte (`$0000-$3FFF`: CHR, nametables, palette), side-effect-free. |
| `memory:read_range_ppu(addr, len)` | `len` PPU bytes from `addr` (wrapping the 14-bit PPU space). `len` ≤ 16384. |
| `memory:read_u16_le(addr)` *(v1.6.0)* | A 16-bit **little-endian** word — two CPU `peek`s (`addr`, `addr+1`), side-effect-free. The common need for positions / timers / pointers. |
| `memory:read_u16_be(addr)` *(v1.6.0)* | A 16-bit **big-endian** word from `addr`. |
| `memory:read_oam(index)` *(v1.6.0)* | One byte of sprite RAM (**OAM**) — the third read domain alongside CPU and PPU; `index` wraps to `0-255`. |
| `memory:read_palette(index)` *(v2.1.10)* | One palette-RAM entry (`$3F00-$3F1F`, `index` masked to `0-31`), returning the raw 6-bit NES colour index (`0-63`). Side-effect-free. |
| `memory:read_chr(addr)` *(v2.1.10)* | One CHR / pattern-table byte (`$0000-$1FFF`, `addr` masked to 13 bits), resolved through the mapper's current CHR banking exactly as the PPU fetches it. Side-effect-free. |
| `memory:poke(addr, value)` | Write a byte into **system RAM** (`$0000-$1FFF`). Gated like `emu.write`. |
| `memory:write_range(addr, bytes)` | Write a 1-based byte array starting at `addr` into system RAM. Gated like `emu.write`. |

> **Side-effect-free reads (the `*Debug` contract).** Every `memory:*` read
> above uses the emulator's debug-peek path, so observing memory never trips
> open-bus, advances the `$2007` read buffer, clears the `$2002` VBL latch, or
> fires a mapper side-effect. On this observational engine the standard reads
> ARE the side-effect-free / `*Debug` variant — there is no separate
> latch-consuming read to guard against.

### `joypad` — controller input (B3)

| Call | Description |
|---|---|
| `joypad:get(port)` *(v1.6.0)* | The latched standard-controller bitmask for `port` (`0` = P1, `1` = P2, `2`/`3` = Four Score), in `Buttons` bit order (`A`=bit 0 .. `Right`=bit 7). Read-only and side-effect-free (reads the latch, not the shift register). |
| `joypad:set(port, buttons)` *(v1.6.0)* | Override a controller's button bitmask for the frame — identical to `emu.setInput(port, buttons)`, so like that call it applies to the **standard ports `0` (P1) / `1` (P2)** the host latches; ports `≥ 2` are accepted but not applied (the frontend feeds only P1/P2). Gated like `emu.write`: a silent no-op under a locked / replayed session (netplay / TAS replay / RA-hardcore). |

### `cart` — read-only cart / system queries (B2)

| Call | Description |
|---|---|
| `cart:mapper_id()` | The loaded iNES / NES 2.0 mapper id (20 for an FDS image, 31 for an NSF). Before v2.9.8 it read 0 for every board without its own debug view (`UxROM`, CNROM, `AxROM`, ...) and for an NSF. |
| `cart:prg_size()` | PRG-ROM size in bytes. |
| `cart:chr_size()` | CHR-ROM size in bytes (0 for CHR-RAM boards). |
| `cart:sha256()` | Lowercase-hex SHA-256 identifying the ROM (64 chars): for an iNES / NES 2.0 image, of the bytes after the 16-byte header (since v2.9.8; the whole file before); for FDS and NSF, of the whole image. A header-only edit does not change it. |
| `cart:region()` | `"NTSC"`, `"PAL"`, or `"Dendy"`. |
| `cart.frame` | The current frame number (mirrors `emu.frame`). |

### In-memory save-state slots (B3)

| Call | Effect |
|---|---|
| `emu:save_state(slot)` | Snapshot the full emulator state into in-memory script slot `slot` (`0-255`). Read-only — always allowed. |
| `emu:load_state(slot)` | Restore from script slot `slot`. Returns `true` on success, `false` for an empty slot or a locked session. **Gated like `emu.write`.** |

These slots are **distinct** from the host's on-disk numbered slots
(`emu.saveState` / `emu.loadState`): they live in the script engine for the
session and are never persisted, so a TAS / analysis script can checkpoint and
roll back without touching the user's save files.

### Debug hooks for scripts (B4)

| Call | Effect |
|---|---|
| `emu:on_breakpoint(addr, fn)` | Register `fn(pc)` to fire each time the CPU executed an instruction at `addr` that frame. Observational — replayed from the per-frame exec-PC log (like `onExec`), never a mid-instruction intercept; arms the exec log. |
| `emu:pause_at_frame(n)` | Queue a one-shot pause that fires when the emulated frame count reaches `n`. |
| `sym:addr(name)` | The CPU address for label `name`, or `nil`. |
| `sym:name(addr)` | The label at `addr`, or `nil`. |

The `sym` table resolves against the debugger's loaded symbol-file labels
(`.sym` / Mesen `.mlb` / FCEUX `.nl`, the v1.4.0 Workstream D loader). The host
pushes the current symbol map into the engine when a script loads and on every
symbol load / clear, so `sym:` tracks whatever is loaded. With no symbol file
loaded, both queries return `nil`.

## Scriptable TAStudio + full Lua parity (v1.7.0 "Forge" Workstream B)

v1.6.0 built the `TAStudio` piano-roll *editor*; v1.7.0 makes it
**programmable** (bots, generated TASes, analysis canvases) and rounds out the
Mesen2 parity surface. All native-only (the mlua backend), behind `scripting`;
the experimental piccolo wasm backend hosts none of it (the same carve-out as
the dev/TAS surface above).

<a id="tastudio--control-the-piano-roll-editor-b1"></a>

### `tastudio` — control the piano-roll editor (B1)

Colon-call form (`tastudio:engaged()`). **Queries** read a snapshot of the live
editor the host pushes each frame; **mutators** queue an action the host applies
to the editor (and are **gated identically to `emu.write`** — silent no-ops
under netplay / TAS replay / RA-hardcore). When no `TAStudio` session is open,
`engaged()` is `false` and every query returns its empty / `nil` form.

| Call | Effect |
|---|---|
| `tastudio:engaged()` | `true` while the editor is open. |
| `tastudio:getrecording()` | The editor's recording mode. |
| `tastudio:getseekframe()` | The current cursor / seek frame. |
| `tastudio:getselection()` | The selected `(first, last)` frame range, or `(nil, nil)`. |
| `tastudio:islag(frame)` | `true`/`false` lag verdict, or `nil` if `frame` is not yet emulated. |
| `tastudio:hasstate(frame)` | `true` if a greenzone save-state exists at `frame`. |
| `tastudio:getmarker(frame)` | The marker label at `frame`, or `nil`. |
| `tastudio:getbranches()` | An array of `{ frame=, text=, parent=, length= }` per saved branch. `parent` is the number of the branch it was forked from (absent for a root) and `length` its input log's length in frames (both v3.8.0). |
| `tastudio:getcurrentbranch()` | The branch the working timeline descends from (the last added, saved or loaded), or `nil`. v3.8.0. |
| `tastudio:diffbranches(a, b [, first, last])` | The runs of frames in which two timelines' input differs, as an array of `{ first=, last= }` (inclusive), or `nil` if either does not exist. `0` is the working timeline. At most 4,096 runs; if there are more, a second result is the frame to pass as `first` for the rest, else `nil`. v3.8.0. |
| `tastudio:getbranchtext(index)` | A branch's annotation text (1-based), or `nil`. |
| `tastudio:getbranchinput(index, frame)` | The branch's `(p1, p2)` button bitmasks at `frame`, or `(nil, nil)`. |
| `tastudio:setrecording(bool)` / `:togglerecording()` | Set / toggle recording mode. **Gated.** |
| `tastudio:setplayback(frame \| markerName)` | Seek the cursor to a frame or a named marker. **Gated.** |
| `tastudio:setlag(frame, bool)` | Override a frame's lag verdict. **Gated.** |
| `tastudio:setmarker(frame, text)` / `:removemarker(frame)` | Set/rename or clear a marker. **Gated.** |
| `tastudio:submitinputchange(frame, port, buttons)` | **Stage** one input edit (does not apply yet). **Gated.** |
| `tastudio:applyinputchanges()` | Flush the staged edits as one atomic batch (the host re-seeks at most once). **Gated.** |
| `tastudio:addbranch([text])` | Fork the working timeline into a new branch, a child of the current one. Refused when the project is full (below). **Gated.** v3.8.0. |
| `tastudio:savebranch(index)` | Overwrite a branch with the working timeline; its parent and text stay. **Gated.** v3.8.0. |
| `tastudio:removebranch(index)` | Delete a branch; its children move up to its parent. Later branches are renumbered. **Gated.** v3.8.0. |
| `tastudio:mergebranch(from, into, first, last)` | Copy input frames `first` to `last` (inclusive) of one timeline into another. `0` is the working timeline. **Gated.** v3.8.0. |
| `tastudio:loadbranch(index)` | Restore a saved branch. **Gated.** |
| `tastudio:setbranchtext(index, text)` | Set a branch's annotation. **Gated.** |

`submitinputchange` + `applyinputchanges` are the BizHawk atomic-edit pattern:
stage any number of per-frame edits, then apply them all in one shot so the
editor re-derives state once. (`setrecording` and `setlag` are accepted but the
editor model has no target for them, so they are documented host stubs;
`setbranchtext` was one until v3.8.0.)

A script can fill a project only as far as it can be opened again: 1 GiB, counted
as the load counts it. Every branch is charged its whole input log, markers,
save-state and text, and the working timeline its log and markers. From v3.8.0 an
`addbranch`, `savebranch`, `loadbranch`, `mergebranch`, `setbranchtext`,
`setmarker` or input edit that would pass it is refused and changes nothing; the
terminal says so once per frame. There is no separate limit on the number of
branches.

The branch tree, in the numbers a script uses (timeline 0 is the working one):

<!-- Diagram source: images/scripting/tastudio-timelines.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="images/scripting/tastudio-timelines-dark.svg"><img src="images/scripting/tastudio-timelines-light.svg" alt="TAStudio timelines: timeline 0 is the working timeline, the one you edit; addbranch makes a fork at the cursor that keeps its input, markers, cursor and state, a child of the current branch. Branch 1 is a root with children 2 and 3, and branch 4 is a child of 3; diffbranches(2, 4) gives the runs of frames in which they differ; mergebranch(4, 0, first, last) copies input frames first to last of branch 4 into timeline 0, which replays from the first changed frame"></picture>

A branch is a snapshot taken when it was forked; `parent` in `getbranches` is the line drawn here. `diffbranches` only reads, and a merge into a branch leaves the working timeline alone (sources: `crates/rustynes-frontend/src/tastudio/mod.rs`, `Branch`; `tastudio/branches.rs`, `diff_timelines` and `merge_timelines`).

Branches are numbered from 1 everywhere, in the order `getbranches` returns
them. (Until v3.8.0 the host read `loadbranch`'s number from 0, so it loaded the
branch after the one named.) Like every mutator, the branch commands are applied
after the frame's callbacks, in the order they were called: a branch added in
one frame is in `getbranches` from the next. A diff or a merge covers the whole
frame, players 3 and 4 and the non-controller input included, not only the two
controllers `getbranchinput` returns; what a merge does exactly is in
[frontend.md](frontend.md#v380--the-branch-tree).

```lua
-- Keep the boss fight of branch 2 and everything else of branch 1. The merge
-- is applied after this frame's callbacks, so read the result in a later frame.
tastudio:mergebranch(2, 1, 5400, 7200)

-- Every difference that is left, one page of at most 4,096 runs per frame. The
-- runs are kept in a table: the console shows the last 500 lines only.
local from, frames, all = 0, 0, {}
emu.onFrame(function()
  frames = frames + 1
  if frames < 2 or not from then return end
  local runs, more = tastudio:diffbranches(1, 2, from)
  for _, run in ipairs(runs or {}) do
    all[#all + 1] = run.first .. '-' .. run.last
  end
  from = more
  if not from then emu.log(#all .. ' runs differ, the first is ' .. (all[1] or 'none')) end
end)
```

### `tastudio` analysis-canvas callbacks (B2)

The event callbacks are observational: they are told what happened. The cell-query
callbacks annotate the piano roll, as **pure overlay** that can never mutate state; the
desktop asks them and draws what they return (below the table).

| Call | Effect |
|---|---|
| `tastudio:onqueryitembg(fn)` | `fn(frame, column)` returns a `0xRRGGBBAA` cell background, or `nil`. |
| `tastudio:onqueryitemtext(fn)` | `fn(frame, column)` returns replacement cell text, or `nil`. |
| `tastudio:onqueryitemicon(fn)` | `fn(frame, column)` returns an icon's name, or `nil`: `bug`, `branch`, `clock`, `eye`, `gamepad`, `info`, `pause`, `play`, `question`, `save`, `stop`, `trophy`, `x`. Another name shows nothing. |
| `tastudio:clearIconCache()` | Ask again about every cell in sight. |
| `tastudio:ongreenzoneinvalidated(fn)` | `fn(firstFrame)` is called when an edit, a merge, a branch load or a project load makes a cached state stale. `firstFrame` is the frame after the edit: from there on, states are run again. Several edits at once are one call, with the earliest. |
| `tastudio:onbranchload(fn)` | `fn(index)` is called for each branch loaded, by the player or a script, with the number `tastudio:getbranches()` gives it by then. A branch removed before the call is not told. |

The three `onqueryitem` callbacks are asked about the cells the piano roll shows
(desktop, since v3.8.3; before, nothing asked them). Column 0 is the frame number,
1 to 8 are player 1's A, B, Select, Start, Up, Down, Left and Right, and 9 to 16
player 2's while they are shown. A cell is asked about once, and again after an edit
or a `clearIconCache()`, between two redraws and for at most 700 cells in one; so a
script whose answer depends on anything else has to call that. An error is shown in
the script console.

Both are called when the window is next redrawn, also while the game is paused, after the
script's own callbacks and the `tastudio` commands they queued: a branch a frame callback
loads is told in the same pass, and the queries show the editor as it is by then. The
events of one pass share one instruction budget, however many there are. A callback that
raises an error does not keep the others from being called; running out of the budget ends
the pass, and what was not told by then is not told later. (v3.8.2; they were never called
before.)

### Full Lua parity (B3, Mesen2)

| Call | Effect |
|---|---|
| `emu.getScreenBuffer()` | The 256×240 frame as a flat array (1-based) of `0xRRGGBBAA` pixels. Read-only. |
| `emu.getPixel(x, y)` | One `0xRRGGBBAA` pixel, or `nil` if out of the 256×240 frame. |
| `emu:setScreenBuffer(t)` | Paint the **display** framebuffer from such an array (output only — never a register/latch; a later real frame fully repaints). Shown in the redraw it was called in, in place of the frame and of an HD pack's; call it every frame to keep it there (v3.8.3; before, the desktop showed the frame as it was). The composite NTSC filters draw from palette indices and still show the game. **Gated** like `emu.write`. |
| `emu:getState()` | A structured map: CPU `a`/`x`/`y`/`s`/`p`/`pc` + `frameCount` / `cycle` / `region`. Read-only. |
| `emu:setState(t)` | Write back the CPU register file from such a map (a partial table leaves the rest untouched). **Gated** like `emu.write`. |
| `emu.addEventCallback(fn, type)` | Register `fn` for an event. Engine-fired: `startFrame`, `endFrame`, `inputPolled`, `nmi`, `irq`, `stateLoaded`, `stateSaved`. Host-fired *(v2.1.10)*: `reset` (soft-reset / power-cycle), `spriteZeroHit` (`fn(frame)`, once per frame the PPU sprite-0 hit flag was set — sampled non-destructively), `codeBreak` (`fn(pc)`, on a debugger breakpoint). All observational (no live `Nes`). An unknown type errors at load. |
| `emu.addMemoryCallback(fn, "write", start[, end])` | A **value-modifying** write watch over `[start, end]`: `fn(addr, value)` may RETURN a replacement byte, which is poked back through the gated `poke_ram` path (a scriptable cheat / watchpoint). **Gated** like `emu.write`. |
| `emu.takeScreenshot()` | Write the current frame to a PNG (the host owns the encoder + screenshot dir). A read-only side effect — *not* gated. |
| `emu.getScriptDataFolder()` | A per-script sandboxed data directory (the clean persist-without-arbitrary-FS path), or `nil`. |

The value-modifying memory callback rides the same post-frame access-log replay
as the observational `onWrite`, so it never intercepts mid-instruction; the poke
of the replacement byte is the mutation, gated exactly like `emu.write` (dropped
under a locked / replayed session). `startFrame` / `endFrame` / `inputPolled`
fire from the per-frame pump; `stateLoaded` / `stateSaved` fire from the
in-memory `emu:load_state` / `save_state` slots.

## Host IPC / automation (v1.7.0 "Forge" Workstream E)

The power-user tier (modelled on BizHawk's `comm` / `client` / `userdata`
libraries) that turns RustyNES into a platform for external bots / RL agents /
randomizers / stream tools. The defining property: **a script never gets a raw
socket or any OS handle** — the host owns every connection and marshals plain
values across the boundary, so the sandbox guarantee below is preserved.

### `comm` — host-mediated IPC (E1, `script-ipc` only)

Enabled by the off-by-default `script-ipc` feature
(`cargo build -p rustynes-frontend --features scripting,script-ipc`). The
**host** (`rustynes-frontend::script_host::ScriptHost`) owns the TCP / HTTP /
WebSocket / memory-mapped-file connection and does the I/O off the emulator lock
on a dedicated worker thread; the script only queues a request and polls the
result. See ADR 0016.

| Call | Effect |
|---|---|
| `comm.socketServerSend(data)` | Send `data` over the host's configured outbound TCP socket (`RUSTYNES_COMM_TCP` endpoint). Fire-and-forget. |
| `comm.httpGet(url)` → `id` | Issue an HTTP GET; returns a correlation `id`. |
| `comm.httpPost(url, body)` → `id` | Issue an HTTP POST. |
| `comm.ws_open(url)` → `id` | Open a WebSocket (`ws://` or `wss://`, host-owned). One socket at a time: a second `ws_open` closes the first. Since v3.5.0. |
| `comm.ws_send(text)` | Send a text frame on the open socket (dropped if none is open). |
| `comm.ws_close()` | Close the WebSocket. |
| `comm.mmfWrite(name, data)` | Write `data` into the named shared-memory region `rnmf-<name>`, which another process can open (since v3.5.0). |
| `comm.mmfRead(name, len)` → `id` | Read up to `len` bytes from the region `rnmf-<name>`, whether this script or another process wrote it. |
| `comm.receive()` → table or `nil` | Pop the oldest host-fulfilled result. `{kind="http", id, status, body}`, `{kind="ws", id, open, message}`, or `{kind="mmf", id, data}`. |

`comm.*` is a **new non-deterministic source**, so every verb is gated EXACTLY
like `emu.write`: under netplay / TAS replay or record / RA-hardcore the verb is
dropped at the source (the async ones return `id = 0`), no `CommCmd` is queued,
and the host opens no connection. The core synthesis never sees a `CommCmd`.

**HTTP destinations (v2.7.3, frontend audit SEC-04).** A script may reach public
addresses. It may not reach an address that resolves to loopback, a private
range (RFC 1918, CGNAT, IPv6 unique-local), link-local (including the
`169.254.169.254` cloud-metadata endpoint), or an unspecified, broadcast,
multicast or documentation address (IPv4-mapped and IPv4-compatible IPv6 forms are
judged as their IPv4 address), **unless the user lists the host** in the
`RUSTYNES_COMM_HTTP_ALLOW` environment variable: comma-separated `host` or
`host:port` entries, for example `RUSTYNES_COMM_HTTP_ALLOW=localhost:8080,127.0.0.1`.
This keeps a local bot or RL endpoint one line of configuration away, while a
downloaded script cannot probe the machine's own services. It is the same
arrangement as TCP, where the user names the endpoint (`RUSTYNES_COMM_TCP`).

- The check runs on the addresses the connection actually uses (in the HTTP
  client's resolver), so a hostname that resolves inward is caught, including
  one that changes its answer between lookups.
- Redirects are **not followed**: the 3xx status comes back to the script, and
  any next request goes through the same check.
- No proxy is used, even one set in `HTTP_PROXY` / `HTTPS_PROXY` / `ALL_PROXY`:
  a CONNECT proxy resolves the target itself, where the check cannot see it.
  Behind a mandatory proxy, script HTTP does not work.
- A refused request returns `status = 0`, like any transport failure.
- Response bodies are limited to 10 MiB. A body that is larger, or that
  cannot be read to the end, is a transport failure: `status = 0` and an empty
  `body`, never a truncated one.

#### WebSockets (v3.5.0, CR-01)

Until v3.5.0 `comm.ws_open` answered `{kind="ws", open=false}` at once. It is
now a WebSocket client (`tungstenite`, the crate the netplay signaling client
already uses), and the script still never holds the socket:

- **Events.** Every result is a `{kind="ws", id, open, message}` table, `id`
  being the one `ws_open` returned: `open=true, message=nil` once the
  handshake completes; `open=true, message=<text>` for each inbound message, in
  order; and exactly one `open=false` when the socket ends, however it ends
  (`ws_close`, the server closing, an error, a refused destination, a second
  `ws_open`). A binary message is delivered as text with invalid UTF-8
  replaced. Messages that arrive after `ws_close` are read and dropped while
  the close handshake completes; they are not delivered.
- **Destinations** follow the HTTP rule above, on the addresses the socket
  connects to: the host resolves the name once, refuses it if any address is
  non-public and the host is not in `RUSTYNES_COMM_HTTP_ALLOW`, and dials one
  of those addresses itself before the WebSocket handshake begins. Only `ws://`
  and `wss://` are accepted; `wss://` verifies the server against the bundled
  web PKI roots. No proxy, no redirects.
- **Bounds.** The connect and each handshake are limited to 10 s. One inbound
  message (or frame) is at most 1 MiB; a larger one closes the socket. While
  4 MiB of inbound text waits for the frame thread to drain it, the socket is
  not read at all, so a server that floods it is held back by its own TCP
  window rather than by this process's memory. Each message counts for 64 bytes
  more than its text, so empty ones are held back too (v3.8.2). At most eight
  sockets may be connecting, open or closing at once: one that a second `ws_open`
  replaced counts until its handshake or its close is over, and past eight
  `ws_open` answers `open=false` (v3.8.2). The socket that was open is closed in that case
  too: `ws_send` names no socket, and what a script sends after a `ws_open` is not meant
  for the server before it. Outbound (since v3.7.6), at
  most 1,024 messages and 4 MiB of text wait for the socket, also while it is
  still connecting. When either is reached `ws_send` drops the new message:
  the socket stays open, the messages already waiting go out in order, and
  the first drop on each socket is reported on stderr. A full outbound queue
  never holds `ws_close` back; like any request it is refused when the IPC
  worker's own queue is full. A write the peer leaves blocked for 10 s ends the
  socket (`open=false`). There is no deadline for a peer that has merely gone
  quiet, so a script that must not lose a message should wait for replies, with
  a deadline of its own.
- **Off the frame thread.** The socket runs on a thread of its own; the IPC
  worker only hands it messages, so a slow handshake delays no HTTP request
  and no frame. Nothing about the Lua side changed: `ws_send` queues a request
  under the same per-request (1 MiB) and per-frame queue (16 MiB) bounds as
  every `comm.*` verb, and results arrive through `comm.receive()` under the
  same instruction budget. Stopping the script closes the socket.

#### Memory-mapped files (v3.5.0, CR-02)

Until v3.5.0 a memory-mapped file was a map inside the emulator, invisible to
any other program. `comm.mmfWrite(name, data)` now writes real OS shared
memory, named `rnmf-<name>`, that any process run by the same user can open:

| Platform | Object | How another program opens it |
| --- | --- | --- |
| Linux | POSIX shared memory (`/dev/shm/rnmf-<name>.<uid>`) | `shm_open("/rnmf-<name>.<uid>")` |
| macOS | POSIX shared memory | `shm_open("/rnmf-<name>.<uid>")` |
| Windows | a named file mapping in the session's `Local\` namespace | `OpenFileMappingW(..., L"Local\\rnmf-<name>")` |

`<uid>` is the user's effective uid in lowercase hexadecimal (`os.geteuid()`
formatted with `:x` in Python; `3e8` for uid 1000). In Python,
`multiprocessing.shared_memory.SharedMemory(f"rnmf-<name>.{os.geteuid():x}")` on
POSIX and `SharedMemory("Local\\rnmf-<name>")` on Windows.

- **Names** are 1 to 16 characters of `A-Z a-z 0-9 _ . -` (the prefix, the name
  and the `.<uid>` suffix must fit macOS's 30-character limit); anything else is refused (a write
  is dropped, a read returns an empty buffer). The prefix means a script can
  only open regions in RustyNES's namespace, never another program's.
- **Layout.** Each region begins with a 32-byte header, then the payload. All
  fields are little-endian `u32`:

  | Offset | Field |
  | --- | --- |
  | 0 | magic `RNMF` (the bytes `52 4E 4D 46`) |
  | 4 | layout version, `1` |
  | 8 | capacity: payload bytes the region can hold |
  | 12 | length: payload bytes currently valid |
  | 16 | sequence counter: odd while a write is in progress |
  | 20-31 | reserved, zero |
  | 32 | the payload |

  A reader loads the sequence counter; if it is odd, or differs after the copy,
  the copy raced a write and is retried. A tool writing a region for a script
  to read follows the same protocol (make the counter odd, write, make it
  even), and writes the header itself; a region with no valid header reads as
  empty.
- **Size.** A region is sized to its first write (header plus payload, rounded
  up to 4 KiB). A larger later write replaces it with a bigger region and clears
  the old one's magic, which is a reader's signal to reopen the name. **On
  Windows** a region cannot be replaced while another program still has it
  open (the OS keeps a mapping alive until every handle closes), so such a
  write is refused with that reason and the region keeps its old capacity,
  header and data; a write that fits still lands. Size the first write for the
  largest payload, or have the reader close the region before it grows.
- **Lifetime.** The regions a script wrote are removed when the IPC host stops
  (Stop or Reload). A region another program created is opened afresh for each
  `mmfRead` and is never removed by RustyNES.
- **Permissions and other users (threat model).** Shared-memory names are a
  namespace other local users can create objects in, so a hostile user could
  pre-create a region's name to read what a script publishes, plant data it
  reads, or block the name. Three rules stop the first two: the OS name is
  per user (the `.<uid>` suffix on POSIX, the session's `Local\` namespace on
  Windows); RustyNES creates regions owner-only (POSIX mode `0600` with
  `O_EXCL`; on Windows a protected DACL granting only the owner); and an
  existing object is used only after checking it is ours (POSIX: owned by our
  effective uid with no group or other permission bits; Windows: owned by our
  user SID). One that fails is refused (a write is dropped and reported once,
  a read returns an empty buffer), never adopted. A squatter can still make
  the name unusable (denial of service); a process running as the same user
  can read and write the region, as it can the user's files.

### `client` — host automation (E2)

Ships with the base `scripting` surface (no feature gate). Collected and applied
by the host after the frame.

| Call | Effect |
|---|---|
| `client.opentool(name)` | Open a debugger panel (`cpu`/`ppu`/`oam`/`apu`/`memory`/`mapper`/`trace`/`watch`/`events`/`script`). |
| `client.screenshot()` | Capture the framebuffer to a file. |
| `client.screenshottoclipboard()` | Capture to the system clipboard. |
| `client.setwindowsize(scale)` | Set the integer window scale. |
| `client.speedmode(pct)` | Set emulation speed (`100` = realtime). Presentation-only. |
| `client.frameskip(n)` | Accepted and ignored, by design (v2.9.7), with a log line saying so. The PPU renders every frame for accuracy, and the presenter already shows only the latest frame at the display's refresh, so a skip would save nothing. Use `client.speedmode` for speed. |
| `client.reboot_core()` | Power-cycle the running ROM. **Gated like `emu.write`.** |
| `client.pause_av()` / `client.unpause_av()` | A/V-recorder pause intent (recorder is start/stop only today). |
| `client.addcheat(code)` / `client.removecheat(code)` | Add/remove a Game Genie code. **Gated like `emu.write`.** |

The observational verbs (screenshot, window size, speed, …) are
presentation-only and never perturb the deterministic core; the state-changing
verbs (`reboot_core`, cheats) are dropped under a locked session.

### `userdata` — persisted KV store (E3)

A per-script string→string store the host persists across runs (and may carry
into save-states). Script-local host memory, never emulator state, so it is not
write-gated.

| Call | Effect |
|---|---|
| `userdata.set(key, value)` | Store a string value. |
| `userdata.get(key)` → string or `nil` | Read a value. |
| `userdata.containskey(key)` → bool | Membership test. |
| `userdata.remove(key)` → bool | Remove a key (returns whether it existed). |
| `userdata.keys()` → table | All keys, sorted (deterministic order). |

## Determinism + safety

- **Sandbox.** Only the `table` / `string` / `math` / `coroutine` standard
  libraries are available. `io`, `os`, `package`, `require`, `debug`, and the
  unsafe base loaders (`load`, `loadfile`, `dofile`, `loadstring`,
  `collectgarbage`) are removed — a script cannot touch the filesystem, the
  process, or the network.
- **Budget.** A runaway script (e.g. an infinite loop in a callback) is aborted
  by a per-frame VM-instruction budget.
- **No scripts in RetroAchievements hardcore (v3.4.0).** RA prohibits
  scripting in hardcore outright ("Memory editors, debuggers, and/or
  scripting/TAS/recorded input playback are strictly prohibited"), so the
  write gate below is no longer the whole story there: the desktop refuses to
  load a script while hardcore is active and stops a running one before its
  next callback, and the mobile bridge refuses `load_script` and unloads a
  running script on the next frame (`docs/frontend.md`, "Hardcore mode").
- **Write gating.** `emu.write` *and* `emu.setInput` mutate state / input, so
  both are **disabled** during netplay, TAS-movie replay/record, and
  RetroAchievements hardcore mode — the same policy as the Game Genie / raw-RAM
  cheat path. The gate is enforced twice: the engine drops the command at the
  source (it never queues), and the host re-checks the identical condition
  (`netplay_locked || movie_locked`, which folds in RA-hardcore) at the
  late-latch — so a locked / replayed session is provably unperturbed. Reads and
  the overlay are always allowed. The v1.5.0 dev/TAS mutators ride the **same**
  `set_writes_locked` gate: `memory:poke`, `memory:write_range`, and
  `emu:load_state` are silent no-ops under a locked session (an in-script
  `emu:save_state` is a read-only snapshot and is always allowed; `emu:load_state`
  returns `false` rather than mutating). The `memory:peek*` / `read_range*`,
  `cart:*`, and `sym:*` queries are pure reads, so they always run. The v1.7.0
  Workstream-B mutators ride the **same** gate: every `tastudio:*` editor mutator,
  `emu:setScreenBuffer`, `emu:setState`, and the value-modify poke of an
  `emu.addMemoryCallback` write watch are all dropped at the source under a locked
  session (the `tastudio:*` queries, `emu.getScreenBuffer`/`getPixel`/`getState`,
  and `emu.takeScreenshot` are reads / read-only side effects, so they always run).
  The v1.7.0 host-IPC / automation surface rides the **same** gate: every `comm.*`
  verb (E1, `script-ipc`) and the state-changing `client.*` verbs (`reboot_core` /
  `addcheat` / `removecheat`, E2) are dropped at the source under a locked
  session, so a script can neither open a connection nor perturb the run while
  netplay / replay / hardcore is active. The `userdata.*` KV store (E3) is
  script-local host memory and is never gated.
- **Host-mediated IPC (no raw sockets).** With `script-ipc` on, the `comm`
  table still does **not** expose a socket / file handle / OS object — it only
  queues marshalled requests, and the host (`script_host`) owns the connection
  and does the I/O off the emulator lock. The sandbox stdlib set is unchanged,
  so a script with IPC enabled still cannot reach `io` / `os` / `package` / the
  raw network. See ADR 0016.
- **`emu.setInput` late-latch.** When unlocked, a `setInput(port, buttons)` is
  applied at the *same* deterministic point a real keypress enters — the
  per-frame controller latch, just before the frame runs — so a session that
  records or replays this exact input stream stays bit-identical. The override is
  one-shot per call (it does not stick across frames); a script that wants a
  button held re-issues it from `onFrame`.
- **Pacing.** The engine runs on the UI thread (Lua is not thread-safe to share
  with the emulation thread), so callbacks fire at display rate; the
  exec/read/write logs reflect the most recent emulated frame. Callbacks execute
  while the host holds the emulator lock (they need live state), so a heavy
  script costs frame time — the per-frame instruction budget (default 1M, ~10 ms)
  bounds a runaway. Keep per-frame work light.
- **Registry safety.** Registered callbacks are stored **Rust-side** (as Lua
  registry keys), not in a script-visible global. A script cannot inspect,
  clobber, or inject junk into the callback registry, so it can never corrupt
  the host pump — the protection is structural, not best-effort.
- **Overlay coordinates** are mapped onto the actual letterboxed game rect
  (honouring 8:7 pixel-aspect correction + overscan crop), so HUD coordinates
  line up with game pixels.

## Debugging a script (v3.7.4, `DB-4`)

A script can be debugged in an editor through the `rustynes-dap` adapter: a
`launch` request that names a `script` runs it beside the program, and the
client debugs it as a second thread with line breakpoints, `next` / `stepIn` /
`stepOut`, the stack, and each frame's locals and upvalues
([dap-debugger.md](dap-debugger.md#lua-scripts-thread-2)). The script runs in
the sandbox described above, unchanged: `debug`, `require` and `load` stay
unreachable from it.

The engine underneath is `ScriptEngine::new_debuggable` (the `lua-debug`
feature, native only). The feature is off by default. `rustynes-dap` turns it
on (through its default `lua` feature), and any other native host may opt in
to it directly, without building `rustynes-dap`:

- **One hook.** The debuggable engine widens the budget hook to line events
  at every entry (a constant mask, so every coroutine inherits it; Lua copies
  masks at coroutine creation). With nothing armed a line event returns after
  one atomic check (`LuaDebugger::line_events` stays 0); a debugged script
  runs about three times slower per line unarmed, eight times armed
  ([dap-debugger.md](dap-debugger.md#lua-scripts-thread-2)). Only count
  events charge the budget, and a stop runs no VM instruction, so waiting at
  one never does. The frontend's engine (`ScriptEngine::new`) keeps the
  count hook alone.
- **Locals and upvalues** come from `debug.getlocal` / `debug.getupvalue`,
  taken host-side before the sandbox removes the `debug` global
  ([ADR 0052](adr/0052-lua-debugging-widens-the-budget-hook.md)).
- **Inspection runs no script code**: raw table reads, no `tostring`, and
  `evaluate` takes names and dotted paths only.
- **Chunks.** Only a chunk loaded with `ScriptEngine::load_chunk` stops, and
  its name must start with `@` (Lua's convention for a file), so it can
  never collide with the sandbox's own `=` chunks (its `pcall` wrappers, the
  prelude), which are stepped through.

The frontend's Lua console builds its engine with `ScriptEngine::new` and has
no debugger; the experimental wasm backend has none either.

## Example script library

Well-commented example scripts live in `examples/scripts/`. Load one from
Debug → Execution → Lua Script → Load .lua…. Every bundled example is compile-time embedded
and exercised by a `rustynes-script` test (`bundled_example_scripts_load_and_run`),
so a doc-referenced example never bit-rots against the API.

| Script | Demonstrates |
|---|---|
| `ram_watch.lua` | Watch + log RAM values each frame. |
| `hud.lua` | A minimal on-screen HUD (`drawText` / `drawRect`). |
| `hud_graph.lua` *(v2.1.10)* | A scrolling value graph drawn with `emu.drawLine`. |
| `palette_viewer.lua` *(v2.1.10)* | An on-screen palette + CHR inspector (`memory:read_palette` / `read_chr`). |
| `lifecycle_events.lua` *(v2.1.10)* | Every `emu.addEventCallback` lifecycle event (`reset` / `spriteZeroHit` / `codeBreak` / …). |
| `memory_scanner.lua` | A simple changed-value memory scanner. |
| `game_state_tracker.lua` | Track structured game state across frames. |
| `tas_frame_analysis.lua` | Per-frame TAS analysis via the `tastudio` query API. |
| `driving_loop.lua` | Drive the emulator a frame at a time (`emu.run` / `frameadvance`). |

## See also

- `docs/adr/0010-lua-scripting-engine.md` — the architecture decision.
- `docs/adr/0016-host-mediated-script-ipc.md` — the host-mediated IPC security
  posture (the host owns the socket; the sandbox never does).
- `crates/rustynes-script/` — the engine crate.
- `crates/rustynes-frontend/src/script_host.rs` — the host-mediated IPC bridge.
