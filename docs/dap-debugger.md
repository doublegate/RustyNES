<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# Source-level debugger (`rustynes-dap`)

`rustynes-dap` debugs a homebrew NES program in its C source from an editor,
over the [Debug Adapter Protocol](https://microsoft.github.io/debug-adapter-protocol/),
and offers a GDB Remote Serial Protocol stub beside it. It reads the debug
information of the two C toolchains NES homebrew uses: **cc65** (`ld65
--dbgfile`) and **llvm-mos** (DWARF in the ELF). Added in v3.6.0
(`T-DEBUG-DAP`, D33). Decisions: [ADR 0049](adr/0049-a-debug-adapter-over-the-headless-core.md).
Code: `crates/rustynes-dap/`.

## Building a program to debug

```bash
# cc65: -g for C and assembler debug info, --dbgfile for the linker's file.
cl65 -t nes -g -Wl --dbgfile,game.dbg -o game.nes game.c

# llvm-mos: -g; the ELF is written beside the image as game.nes.elf.
mos-nes-nrom-clang -O0 -g -o game.nes game.c
```

Optimisation makes stepping jump around and removes variables, as on any
target; `-O0` is the debugging build.

## Running it

```bash
cargo build --release -p rustynes-dap
```

An editor launches `target/release/rustynes-dap` as its debug adapter (stdio;
no port, no listener) and sends a `launch` request with these arguments:

| argument | meaning |
| --- | --- |
| `program` | the iNES / NES 2.0 image (required unless `--rom` was given) |
| `debugInfo` | the cc65 `.dbg` or the llvm-mos ELF; default: `<program>.elf`, then `<program stem>.dbg`, if present |
| `sourceRoot` | directory that relative source names resolve against; default: the debug file's directory |
| `stopOnEntry` | stop at the reset vector before running (default `false`) |
| `script` | a Lua script to run beside the program and debug as thread 2 (v3.7.4; see [Lua scripts](#lua-scripts-thread-2)) |

The adapter runs its own headless console; it does not attach to a running
`rustynes` window. Three threads share the work: `dap-reader` parses the
client's messages into a channel, `dap-session` owns the console (and a Lua
script, if any) and polls that channel once per emulated frame and per hook, so
`pause`, `setBreakpoints` and `disconnect` take effect within a frame, and the
thread that started the adapter writes every reply through a bounded queue of
1,024 messages. The GDB stub below runs the console on the thread that started it and reads
packets on a `gdb-reader` thread.

Editors that take an adapter command directly (Neovim's `nvim-dap`, Emacs
`dape`, Helix, Zed) point it at the binary. VS Code needs a debugger
contribution; a `package.json`-only extension is enough:

```json
{
  "name": "rustynes-debug", "version": "0.0.1", "engines": { "vscode": "^1.80.0" },
  "contributes": { "debuggers": [{
    "type": "rustynes", "label": "RustyNES", "program": "/path/to/rustynes-dap",
    "languages": ["c"]
  }] }
}
```

and a `launch.json` entry:

```json
{ "type": "rustynes", "request": "launch", "name": "Debug game",
  "program": "${workspaceFolder}/game.nes", "debugInfo": "${workspaceFolder}/game.dbg" }
```

The extension snippet above has not been exercised in a VS Code instance by
the project; the protocol it relies on is what the tests drive.

![Blueprint-style drawing of the three tool paths. MCP: an AI agent speaks JSON-RPC over stdio to rustynes-mcp, whose calls go through one Mutex around a session with its own headless console; read-only and machine-changing tools are listed. DAP: an editor talks over stdio to a dap-reader thread, a dap-session thread that owns the engine, and the calling thread that writes replies. GDB: a client over loopback TCP to a gdb-reader thread and the stub on the calling thread; memory and register writes answer E01. None of them reaches the desktop window's game.](images/tool-paths/tool-paths-blueprint.svg)

The two front ends, and the threads they run on:

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#F8F9FB", "primaryColor": "#EFEFF1", "primaryBorderColor": "#58575E", "primaryTextColor": "#24242B", "secondaryColor": "#F1EFF9", "secondaryBorderColor": "#5C547E", "tertiaryColor": "#FDF4DF", "tertiaryBorderColor": "#7E5D0F", "lineColor": "#8E8D98", "textColor": "#24242B", "edgeLabelBackground": "#F8F9FB", "clusterBkg": "#F8F9FB", "clusterBorder": "#58575E", "titleColor": "#24242B", "noteBkgColor": "#FDF4DF", "noteBorderColor": "#7E5D0F", "noteTextColor": "#24242B", "actorBkg": "#E6E4F0", "actorBorder": "#4F3C93", "actorTextColor": "#24242B", "actorLineColor": "#8E8D98", "signalColor": "#8E8D98", "signalTextColor": "#24242B", "labelBoxBkgColor": "#F1EFF9", "labelBoxBorderColor": "#5C547E", "labelTextColor": "#24242B", "loopTextColor": "#24242B", "activationBkgColor": "#F1EFF9", "activationBorderColor": "#5C547E", "labelBackgroundColor": "#F8F9FB", "stateLabelColor": "#24242B", "compositeBackground": "#F8F9FB", "compositeTitleBackground": "#EFEFF1", "altBackground": "#EFEFF1", "stateBkg": "#EFEFF1", "transitionColor": "#8E8D98", "transitionLabelColor": "#24242B"}, "flowchart": {"nodeSpacing": 40, "rankSpacing": 48, "padding": 12, "wrappingWidth": 400, "curve": "basis"}}}%%
flowchart TB
  ED["Editor (A DAP Client)"] -- "requests on stdin" --> RD["Thread dap-reader"]
  RD -- "by channel" --> SE["thread dap-session:<br/>owns the Engine and its<br/>own Nes; looks for requests<br/>every frame and at each hook"]
  SE -- "replies and events,<br/>channel bounded at 1,024" --> WR["calling thread:<br/>numbers and writes<br/>each message"]
  WR -- "on stdout" --> ED2["The Same Editor"]
  GC["GDB Client"] -- "remote protocol,<br/>loopback TCP only" --> GR["Thread gdb-reader"]
  GR -- "by channel" --> ST["GDB stub on the<br/>calling thread: owns the<br/>Engine and its own Nes"]
  SE --> RUN["Both change only the<br/>run state: run, pause,<br/>step, breakpoints"]
  ST --> RUN
  ST --> RO["Memory and register<br/>writes (G, P, M, X)<br/>answer E01"]
  %% style: subject classes (docs/images/STYLE.md)
  classDef cpu fill:#E98592,stroke:#D7263D,stroke-width:1.5px,color:#471922
  classDef ppu fill:#89A5DE,stroke:#2D5FC4,stroke-width:1.5px,color:#1A2845
  classDef apu fill:#7DBC9A,stroke:#17874A,stroke-width:1.5px,color:#153226
  classDef cartridge fill:#F6C960,stroke:#55545E,stroke-width:1.5px,color:#24242B
  classDef bus fill:#BAB1E2,stroke:#5C547E,stroke-width:1.5px,color:#37344A
  classDef frontend fill:#A092D3,stroke:#4F3C93,stroke-width:1.5px,color:#231E39
  classDef service fill:#EFD495,stroke:#55545E,stroke-width:1.5px,color:#24242B
  classDef mister fill:#A3334A,stroke:#58131D,stroke-width:1.5px,color:#FFFFFF
  classDef refused fill:#FDEAE2,stroke:#8C3E1A,stroke-width:1.5px,color:#24242B,stroke-dasharray:6 3
  classDef neutral fill:#EFEFF1,stroke:#58575E,stroke-width:1.5px,color:#24242B
  classDef release fill:#F9BD82,stroke:#55545E,stroke-width:1.5px,color:#24242B
```

Each owns its own console; neither reaches a `rustynes` window. Source: `crates/rustynes-dap/src/dap.rs` (`OUT_QUEUE`, the `dap-reader` and `dap-session` threads) and `gdb.rs` (the `gdb-reader` thread, the loopback check).

## What it does

| | |
| --- | --- |
| Breakpoints | source lines (a line with no code moves to the next one that has some), function names, raw addresses (instruction breakpoints) |
| Stepping | `next` (over calls), `stepIn` (into calls that have source; it finishes the callee's prologue so the stop is on its first body line), `stepOut`, and single instructions with `granularity: "instruction"`; `pause` |
| Stack | one frame per recorded call, innermost first, with the source line of each call site |
| Variables | Locals (parameters first) per frame, Globals, Registers (`A` `X` `Y` `P` with flags, `S`, `PC`, and an expandable `DMC` entry: shift register, bits remaining, silence, sample buffer, current address, bytes remaining, DMA pending, DAC, IRQ enable, loop; v3.7.4) |
| Evaluate | a variable name, a register name, or `$XXXX` / `0xXXXX` for one byte |
| Memory | `readMemory` over the CPU bus, without register side effects (reading `$2002` does not clear VBlank) |
| Profile | **`guest-profiler` feature only** (v3.7.4, off by default): the custom `profile` request, `action` `start` / `stop` / `report` (default) and `top` (1-512, default 32). Per `JSR` target and per NMI / IRQ / `BRK` handler: calls, inclusive and exclusive CPU cycles; `lastFrame`, `lastPeriod` and `totals`. Answered while stopped |

The profiler is fed after every `run_frame` the engine makes, including the
partial ones its function hooks and breakpoints return, and sums those into
whole frames, so `lastFrame.attributed` equals that frame's CPU cycles.
Instruction steps run untraced; their cycles are attributed to the innermost
frame at the next report and counted as `untraced`. In VS Code it is reached
with `session.customRequest('profile', {action: 'start'})`. Build with
`cargo build -p rustynes-dap --features guest-profiler`.

### What the debug information gives, per toolchain

| | cc65 | llvm-mos |
| --- | --- | --- |
| Lines | C lines (`type=1`), so steps move by C statement; a pure-assembler program uses its assembler lines | the DWARF line program; `is_stmt` rows are statement starts |
| Locals | `csym` `sc=auto`: offset from the soft-stack pointer (`c_sp`, or `sp` in cc65 2.19) as it stands after the prologue's `JSR pusha` | `DW_OP_fbreg` from the frame base `RS0` (`__rc0`/`__rc1`) |
| Globals | `csym` `ext`/`static`, else the `_name` data labels the C compiler emits | `DW_TAG_variable` at file scope |
| Types | none recorded: every variable shows as one byte, with a type saying so | DWARF base types, pointers, typedefs, qualifiers, enums, arrays |

The frame base is sampled at each function's **frame hook** on every call
(for llvm-mos the line program's `prologue_end`; for cc65 the instruction
after a prologue `JSR` to a push routine) and kept in a shadow call stack, so
caller frames show their own locals. Stopped on a function's opening brace,
before its frame hook has run, its frame-relative variables say "frame base
not yet set".

## Lua scripts (thread 2)

v3.7.4 (`DB-4`, `T-LUA-DAP-THREAD`). A `launch` that names a `script` runs
that Lua script against the program, as the frontend's Lua console runs one
(see [scripting.md](scripting.md)): its top level once, then its `onFrame`
callbacks after every emulated frame. The client sees two threads, `6502`
(id 1) and `Lua` (id 2), and debugs the script in its own source:

```json
{ "type": "rustynes", "request": "launch", "name": "Debug game + script",
  "program": "${workspaceFolder}/game.nes", "script": "${workspaceFolder}/watch.lua" }
```

| | |
| --- | --- |
| Breakpoints | `setBreakpoints` on the script's path: line breakpoints, answered in request order. A line in the script is reported verified as given; a line with no code never stops (breakpoints are not moved, since a script's functions are not all loaded when its breakpoints arrive). Line 0, a non-number or a line past the script's end is answered unverified |
| Stepping | `next` (stays in the function or returns to a caller), `stepIn` (the next line of the script, entering calls), `stepOut` (the next line in a caller); a step that leaves the callback (`stepOut` from its outermost frame, `next` past its last line) ends at the next line of the script that runs: the next callback of the same frame, or the next frame's first. Since v3.7.6 a step belongs to its function and coroutine: a tail call is stepped over like any call, resuming a coroutine does not stop inside it, a yield returns to the code that resumed it, and `next` on `emu.frameadvance()` ends on the `emu.run` driver's next line, one frame later. `pause` with `threadId: 2` stops the script at its next line without stopping the machine first, and without ending a step of the 6502 |
| Stack | every Lua frame, innermost first (`startFrame` / `levels` page it); frames in the script carry its source and line, the sandbox's own Lua and host functions are shown as `subtle` frames with no source |
| Variables | Locals and Upvalues per frame (`_ENV` left out); tables expand, array part first, at most 256 entries; a frame shows at most 200 of each. A list that was cut ends in an entry named `...` (v3.7.6) |
| Evaluate | a name (the innermost local, then an upvalue, then a global in the frame's own `_ENV`) or a dotted path such as `player.pos.x`, in a Lua frame (no `frameId`: the innermost); the 6502's frame is refused |
| Output | the script's `print` / `emu.log` arrive as `output` events (category `stdout`), and what it printed before a stop arrives before that `stopped` event; a script error arrives as `stderr`, followed by a `thread` event (`exited`, thread 2), after which the thread is gone from `threads` and the program runs on. The thread also exits when the script has nothing left to run: no callback was registered, or its `emu.run` driver returned (v3.7.6) |

**How a stop works.** A Lua stop is served inside the script, on the Lua
hook's own stack, because that is the only place the script's frame exists:
the adapter answers the client's requests from there and returns to the
script when the client resumes. Meanwhile the machine sits between two
frames and the stop is `allThreadsStopped`. The 6502 thread then shows one
frame, the registers as the script's callback began. `readMemory` is refused
until the script resumes, and 6502 breakpoint requests (`setBreakpoints` on a
C source, function and instruction breakpoints) are queued and answered when
it does, in order, before any later stop is reported. Resuming, by `continue`
or a step, resumes every thread, so a step the 6502 was in the middle of ends
there without a stop of its own (v3.7.6; before, it went on and stopped later).
Stepping the `Lua` thread while the machine is stopped at
a 6502 breakpoint arms a step and runs the machine until the script's next
line (reported with reason `step`). A `disconnect` at a Lua stop ends the session there: requests queued at
that stop are dropped, and nothing is sent after `terminated`. Output goes
through a bounded queue (1,024 messages): a client that stops reading holds
the adapter back rather than letting script output pile up in memory.

A client that counts lines or columns from 0 (`linesStartAt1: false`,
`columnsStartAt1: false` in `initialize`) is converted for at the connection's
two ends, for C and Lua sources alike (v3.7.6). Script lines are counted as
Lua's lexer counts them, a lone carriage return included.

**What a debug session costs, and what it leaves alone.** The Lua sandbox
already has a VM hook: the per-frame instruction budget, a count hook every
10,000 instructions. The debuggable engine (only `rustynes-dap` builds one,
and only for a `launch` that names a script) widens that same hook to line
events at every script entry; nothing else gets a line hook. The line events
are requested even while nothing is armed, because Lua copies a hook mask
into each coroutine when it is created, and mlua applies a global hook's mask
to the running thread only: a mask that changed with the arming would leave
every coroutine created before a breakpoint deaf to it. (A per-thread hook is
no way round it: mlua removes a hook a new coroutine copies from a thread
hook, which also drops the instruction budget there; v3.7.4's first attempt
did that and a test that spins in such a coroutine hung.) While nothing is
armed a line event returns after one atomic load (`LuaDebugger::line_events`
stays 0); only count events charge the budget. With the busy `onFrame`
callback of `measure_hook_cost` (a 20,000-iteration loop, 300 frames, release
build, three rounds, machine load 8-21):

| engine | per frame |
| --- | --- |
| ordinary (`ScriptEngine::new`, the frontend's) | 419.5-470.7 µs |
| debuggable, a handler installed, nothing armed | 1.23-1.49 ms, 0 line events served |
| debuggable, armed by a breakpoint on a line that never runs | 3.50-4.05 ms, 6,000,604 line events served |

So a script debugged over DAP runs about three times slower per Lua line with
no breakpoint set, and about eight times slower with one, as interpreters
usually do under a line debugger. Outside such a session nothing changes: the
frontend builds its engine with `ScriptEngine::new` (the budget's count hook
alone, as before), and a DAP session without a `script` runs no Lua at all.

**What a client cannot do.** As on the 6502 side, nothing a client sends
writes: there is no `setVariable`, and `evaluate` resolves names and raw table
fields only, so no request runs script code. Inspection reads tables with raw
`next` and renders values without `tostring`, so a script's `__index`,
`__pairs` or `__tostring` never runs while it is stopped. The script's own
`emu.write` runs as it does in the frontend: it is the program being
debugged. Locals and upvalues come from Lua's `debug` library, which the
ordinary sandbox never loads; the debuggable engine keeps three of its
functions host-side and removes the library from the script's globals before
any script code runs ([ADR 0052](adr/0052-lua-debugging-widens-the-budget-hook.md)).

The `lua` feature (on by default in `rustynes-dap`) carries this. A build with
`--no-default-features` refuses a `launch` that names a script. Native only:
the experimental wasm backend (`script-wasm`, piccolo) has no debugger and is
unchanged.

## GDB stub

```bash
rustynes-dap --gdb 127.0.0.1:2345 --rom game.nes [--debug-info game.nes.elf]
```

One client, loopback only (a non-loopback address is refused). Packets:
`qSupported`, `QStartNoAckMode`, `qXfer:features:read:target.xml`, `?`, `g`,
`p`, `m`, `Z0`/`Z1`, `z0`/`z1`, `c`, `s`, `vCont`, the `0x03` interrupt,
`k`, `D`. `vCont` takes a list of actions (`vCont;s:1;c`) and applies the
leftmost one for thread 1 (v3.7.6). `G`, `P`, `M` and `X` answer `E01`: the stub is read-only.

The target description numbers `a x y p s pc` as registers 0-5, which are
llvm-mos's DWARF numbers for them. With an llvm-mos ELF it adds the imaginary
registers `rcN` (from the ELF's `__rcN` symbols) and `rsN` (adjacent pairs),
each with its DWARF number in a `dwarf_regnum` attribute (LLDB's extension;
GDB ignores it).

**No released GDB or LLDB has a MOS 6502 architecture**, so the stub's
clients today are scripts and front ends that symbolicate themselves; it has
not been tried with a GDB or LLDB build that has MOS support.

## Security posture

- The DAP server speaks only on its own stdin/stdout; it opens no socket.
- The GDB stub binds loopback only and serves one client.
- Nothing either protocol offers writes emulated memory or registers.
- Files are read only where the launching user names them (`program`,
  `debugInfo`, `script`, or the command line), size-bounded: 16 MiB for a
  ROM, 64 MiB for debug information, 1 MiB for a Lua script, 1 MiB for a DAP
  message, 4 KiB for a GDB packet.
- A Lua script runs in the same sandbox as in the frontend (no `io`, `os`,
  `require`, `load` or `debug`; the instruction budget; the 64 MiB heap).

## Gate

`cargo test -p rustynes-dap` runs, against `tests/roms/dap/` (our own
`dapdemo.c`, CC0-1.0, built by `build.py` with both toolchains and committed):

- `tests/dap_e2e.rs`: the real binary over stdio with a scripted DAP client,
  per toolchain: stop at a source breakpoint, check the stack (`add3` called
  from `main`'s call line), read the parameter `v == 5` and `main`'s local,
  `next` to the return line and read `r == 8` (as a variable, through
  `readMemory` and through `evaluate`), continue to the second call
  (`v == 8`, global `counter == 8`), pause while running, disconnect.
- `tests/engine_fixtures.rs`: the same through the engine API, plus step in
  and step out, a breakpoint that moves forward, and the **no-perturbation**
  check (a debugged machine equals the bare core byte for byte at the same
  stop).
- `tests/lua_e2e.rs` (v3.7.4, `DB-4`): a Lua script beside the cc65 fixture:
  a line breakpoint stops thread 2 with the stack (`tick` called from the
  `onFrame` callback), the local `n` and the upvalue `frames`, `evaluate`, and
  the 6502 thread's one frame and registers; `continue` runs a frame and stops
  again with the next value; the script's `print` arrives as output; `next`
  steps over the call (`got == 40`), `stepIn` enters `tick` and `stepOut`
  leaves it; `pause` of thread 2 stops the script, a 6502 instruction
  breakpoint sent at that stop is answered after the `continue`,
  `readMemory` is refused there, and `disconnect` at a Lua stop exits
  cleanly; without a script there is one thread.
- `rustynes-script`'s `lua_debug` unit tests: breakpoints, locals, upvalues,
  raw table expansion, dotted `evaluate`, step over / in / out, pause, abort,
  no metamethod run by inspection, locals inside a coroutine, no `debug`
  global in the sandbox, a stop not charged to the budget, and no line event
  served while nothing is armed (the hook still asks for line events, because
  its mask is constant; an unarmed one returns before it is served or
  counted).
- `tests/gdb_e2e.rs`: the stub over TCP: target description, `Z0`, `c` stops
  at the line's address, `v` read through `rs0` plus its `fbreg` offset,
  `s`, write refusals, interrupt, and the non-loopback refusal.

CI's `dap-fixtures` job rebuilds the fixtures with pinned toolchains (cc65
`034f73a9e1`, llvm-mos SDK v23.3.0) and runs these tests against that build
(`RUSTYNES_DAP_FIXTURES`), so the gate covers what the toolchains produce
today, not only what was committed.

### Mutations

Each mutant was applied to the crate and `cargo test -p rustynes-dap` run
(driver and logs in the gitignored `salvaged/evidence/v3.6.0-dap/`). The
first sweep left three NOT CAUGHT; each was a gap in the tests, closed by
the test named in the last column, and the re-run caught all three.

| mutant | first sweep | caught by |
| --- | --- | --- |
| cc65 frame hook left on the prologue `JSR` | caught | cc65 variable reads |
| continue does not step off the breakpoint it is on | caught | second-call reads (`v == 8`) |
| a returned frame kept on the shadow stack (`<=` for `<`) | caught | stack and step checks |
| a line step stops on its own line | caught | `next` line checks |
| `next` and `stepIn` swapped | caught | step-over and step-in checks |
| caller position taken as the pushed word, not the `JSR` | NOT CAUGHT (same source line) | the caller's PC must hold a `JSR` opcode |
| frame offset subtracted | caught | `r` reads |
| debugger reads through the side-effecting bus probe | NOT CAUGHT (no register was read) | the no-perturbation check now reads all 64 KiB, `$2002` included |
| DAP reports a breakpoint stop as a step | caught | DAP stop-reason checks |
| GDB stop reply PC byte order | caught | GDB stop-address checks |
| GDB `M` no longer refused | caught | GDB write-refusal check |
| cc65 overlapping C lines: the wider wins | NOT CAUGHT (no overlap in the fixtures) | cc65 unit test with an enclosing C line |
| DWARF frame hook left at `low_pc` | caught | llvm-mos variable reads |
| DWARF `fbreg` offset off by one | caught | decoder unit test and llvm-mos reads |

Four more, for defects the release review found (Antigravity on #631), each
written as a test that failed before its fix:

| mutant | caught by |
| --- | --- |
| GDB reader keeps writing `+` after `QStartNoAckMode` | the GDB client refuses a byte before `$` in no-ack mode |
| every run steps off its first instruction (`resume` for `proceed`) | a breakpoint on the reset vector stops a session launched without `stopOnEntry` |
| a header line over 1,024 bytes read on as a second header | framing unit test with a smuggled `Content-Length` |
| `program` opened without the regular-file check | a FIFO as `program` is refused (the mutant blocks until the client's 60 s timeout) |

v3.7.4 (`DB-4`), the Lua thread. Each mutant was applied and the named
suite run (`rustynes-script`'s `lua_debug` tests or `tests/lua_e2e.rs`). The
first sweep left three NOT CAUGHT: two were test gaps, closed by the tests in
the last column, and one (a fallback addressing path that never ran) was
removed instead.

| mutant | first sweep | caught by |
| --- | --- | --- |
| the unarmed hook serves line events (v3.7.4 round 3: the mask is constant; the guard is the armed check) | caught | no line event served while nothing is armed |
| step over stops one level deeper (`<=` to `<`) | caught | `step_over_stays_in_the_caller` |
| step out stops at the same depth (`<` to `<=`) | caught | step in / step out |
| stops in any chunk, the sandbox's own Lua included | NOT CAUGHT | `step_in_passes_through_the_sandboxs_own_lua` (a `pcall` wrapper on the step) |
| a dotted `evaluate` reads through `__index` | caught | `inspection_runs_no_metamethod` |
| `getlocal` one level off | NOT CAUGHT (the fallback path) | the fallback was removed; the remaining path is caught by eight tests |
| `_ENV` listed as an upvalue | NOT CAUGHT | `env_is_not_listed_as_an_upvalue` |
| the Lua stop reads its own deferred requests back | caught | the 6502 breakpoint request at a Lua stop (it spun) |
| `pause` of thread 2 pauses the machine | caught | `pause_stops_the_script...` |
| no per-frame hook after `run_frame` | caught | every `lua_e2e` stop |
| a 6502 breakpoint request at a Lua stop refused, not queued | caught | `pause_stops_the_script...` |

The review of #736 found defects; each was fixed with a test that fails
without the fix (a mutant reverting it), except where noted:

| mutant | caught by |
| --- | --- |
| the server goes on after a `disconnect` at a top-level Lua stop | nothing after `terminated` |
| output printed before a stop not handed over first | the output precedes `stopped` (first sweep: NOT CAUGHT; the test now prints before the breakpoint in the same entry) |
| a client `frameId` subtracted unchecked | `i64::MIN` refused |
| the `emu.run` driver's hook mask not refreshed | a breakpoint set later stops in the driver |
| the debug hook charges line events to the budget | a kept coroutine created while armed (first sweep: NOT CAUGHT, because the driver refresh hid it; the test now uses a plain coroutine) |
| a pending step not converted when the entry returns | a step out of the outermost frame finishes in the next entry |
| a global read from the VM table, not the frame's `_ENV` | `local _ENV = {...}` |
| no table-handle reuse | a cyclic table returns its own handle |
| no `thread` exited event | a failed script exits its thread |

The second review round (and the maintainer's review) added these; the core
ones are `rustynes-core`'s `tests/frame_logs_across_breaks.rs`:

| mutant | caught by |
| --- | --- |
| every `run_frame` clears the per-frame logs (a breakpoint split loses the frame's first part) | a frame split by a breakpoint, or run by single steps, logs what one `run_frame` logs |
| a single step logs no PC | the same |
| a step that completes a frame does not end its logs | the same (the next frame starts a fresh log) |
| a `getlocal` error taken for the end of the list | a lookup error is reported, not resolved to a global |
| line events served while nothing is armed | no line event served while nothing is armed |
| installing the handler does not recompute the armed flag | a handler installed after the breakpoints arms them (first sweep: NOT CAUGHT) |

The third round (Antigravity at 2026-12-13, on 2dc3e93c):

| mutant | caught by |
| --- | --- |
| requests deferred at a mid-session Lua stop drained one per frame | every deferred request answered before the next stop (first sweep: NOT CAUGHT, because the fixture's function hooks poll mid-frame; the test now runs without debug information) |
| a `run_frame` that ran nothing (the latch a step left) closes the open frame | a run after a step completed the frame keeps the next frame's stepped PCs |
| a reset keeps a split frame's logs open | a reset abandons a split frame (first sweep: NOT CAUGHT, because the breakpoint sat where frames began; it now sits two instructions in) |

The fourth round (Antigravity at 2026-12-13 05:36 UTC, on fa228753):

| mutant | caught by |
| --- | --- |
| a refused restore closes the split frame | a refused restore leaves the frame open, and a quiet one abandons it |
| a quiet restore (a rewind) keeps the split frame open | the same |
| a missing level offset resolves a name past its local | without the offset, a shadowed name is an error |

The fifth round (CodeRabbit on fa228753 and e6a090f8; Antigravity at
06:45 UTC, which found nothing blocking):

| mutant | caught by |
| --- | --- |
| a step on a jammed CPU logs a PC | steps on a jammed CPU log nothing |
| a new frame clears only the logs that are recording | a log switched on at a breakpoint holds no earlier frame |
| the old handler is restored over one installed during the stop | a handler that replaces itself stays replaced |
| any chunk name accepted for debugging | a debugged chunk's name must start with `@` |
| a non-numeric `frameId` taken as frame 0 | the paging / evaluate e2e test |
| a breakpoint past the script's last line verified | the same |
| step over probes one level too deep | step over stays in the caller |

Not caught, and kept: draining the requests a top-level Lua stop deferred
before the first frame runs (the same drain now runs before every resume). The core's power-on `run_frame` returns before
any instruction, so the server's first poll already lands before the program
runs; the drain makes that independent of the core. The end-to-end test
(`a_6502_breakpoint_set_at_a_top_level_lua_stop_holds_from_the_first_instruction`)
pins the behaviour either way.

The sixth round (CodeRabbit at 2026-12-13 14:48 UTC, on 484a2f6f):

| mutant | caught by |
| --- | --- |
| every `run_frame` clears the "controller polled" flag (a breakpoint split forgets a poll before the stop) | input polled before a breakpoint counts for the whole frame |
| a step that starts a frame keeps the previous frame's poll | a stepped frame starts unpolled |
| the power-on `run_frame` (which runs nothing) leaves its frame open, so a host `$4016` read before the next call marks that next frame polled | `nes::tests::lag_flag_tracks_controller_reads_per_frame` (caught by CI on b3a34310, where the clear first moved) |
| a panicking `output` leaves the session waiting (no wake on unwind) | a panicking writer ends the session and keeps its panic |
| a save state loaded by a frame callback keeps the shadow call stack and arrival cache | a save state loaded by the frame hook drops the shadow stack |
| the replaced stop handler dropped under the handler lock | a replaced handler is dropped outside the handler lock |
| the engine keeps its stop handler when dropped | a handler holding the debugger does not keep it alive |
| the `emu.frameadvance` prelude loaded under mlua's default `@file:line` name | the prelude has an internal chunk name |

The same round made the core tests compare the ordered `(write, addr, value)`
access records, not only their count, and bounded every end-to-end test's
wait for the adapter to exit (killed and reaped after 60 s).

The first attempt at refreshing coroutine hook masks set a per-thread hook on
each tracked coroutine. mlua removes a per-thread hook that a new coroutine
copies, so a coroutine created inside one ran with no instruction budget, and
the test that spins in one (`a_coroutine_inside_the_driver_still_hits_the_budget`)
hung instead of failing. The constant mask replaced that approach. The tests
that run coroutines or budget loops now run under a 60-second deadline
(`within`), so a hang fails the test instead of spinning.

Not caught, and kept as a second line: clearing the requests a Lua stop
deferred when it ends the session. The server already ends without reading
them (the `aborted` checks after `configurationDone` and after every run).

Not caught, and recorded rather than tested: dropping the explicit thread
argument of `getlocal` / `getinfo`. mlua already runs a call made from a
coroutine's hook on that coroutine, so the coroutine test passes either way;
the argument is kept as a guard.

Not mutation-run: `stepIn` running to the callee's prologue only when the
`JSR` actually arrived there (an interrupt taken on that step needs a
stimulus the fixtures do not have), and the stems writer's directory sync.

## Not done

- No VS Code extension is shipped (the `package.json` above is a sketch), and
  no editor other than the scripted client has been run against the adapter.
- No GDB or LLDB has driven the stub (none has a MOS target).
- cc65 functions whose prologue pushes more than once (`__cdecl__` or
  variadic ones; the default `__fastcall__` pushes only its last argument)
  are untested: the frame hook follows the first push routine only, so their
  locals' offsets may be off by the remaining pushes (Antigravity on #631).
  A function with no parameters is covered: `main(void)`'s local reads
  correctly in both fixtures.
- No writes, by design (ADR 0049).
- cc65 types (cc65 records none); DWARF location lists and composite
  locations; lexical-block scoping (block variables are shown for the whole
  function); disassembly (`disassemble`); data breakpoints and watchpoints;
  conditional and hit-count breakpoints.
- FDS and NSF images (`launch` takes iNES / NES 2.0 only).
- Lua, what is left of `T-LUA-DAP-FOLLOWUPS` (v3.7.6): Lua records that a call
  was a tail call and no more, so stepping over a tail call from a function that
  was itself tail-called with the same function (a loop written as
  `return loop(n - 1)`, from its second round on) stops in the next round; and
  a step out of a callback the host calls several times in one frame (`onNmi`,
  a memory callback) ends in the next frame's first line if no other callback
  runs in between.
- Lua (v3.7.4): conditional, hit-count and log-point breakpoints; writing a
  variable; moving a breakpoint off a line with no code; following a
  coroutine switch as a call when stepping (depth is measured on the running
  coroutine's stack); the 6502 thread's source view and memory while the Lua
  thread is stopped; the script's overlay draws and control commands, which
  have no window here and are discarded. No editor but the scripted client
  has driven the Lua thread.
