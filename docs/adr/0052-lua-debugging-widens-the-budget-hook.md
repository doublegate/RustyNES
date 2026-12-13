# 52. Lua debugging widens the budget hook in the debugger's engine, which alone loads `debug`

## Status

Accepted, 2026-12-12. v3.7.4, `DB-4` (`T-LUA-DAP-THREAD`).

## Context

`rustynes-dap` (ADR 0049) debugs a homebrew program's C source. v3.7.4 adds the
Lua script that may run beside it as a second DAP thread: line breakpoints,
stepping, the stack, and each frame's locals and upvalues.

Three facts about the Lua side shape the design:

- **Lua 5.4 has one hook per state, and the sandbox already owns it.** Every
  script entry installs a count hook every 10,000 VM instructions that
  enforces the per-frame instruction budget (`mlua_backend.rs`, SEC-03), and
  removes it on the way out.
- **mlua's safe API cannot read a frame's locals or upvalues.** It exposes a
  frame's source, line and function. Locals and upvalues are only reachable
  through the `debug` library's `getlocal` / `getupvalue`, and mlua refuses
  to load that library into a state built with its safe constructor.
- **A frame exists only while the script runs.** The script is called from
  the host between emulated frames; once the call returns, its locals are
  gone. A stop has to be served while the script is still inside the call.

## Decision

1. **Widen the budget hook; never add a second one.** In the debuggable
   engine only, every script entry installs the budget's count trigger plus
   line events, with one callback: a count event charges the budget, a line
   event goes to the debugger if anything is armed (a breakpoint, a pending
   step, a requested pause, and a handler to serve the stop), read from one
   atomic flag kept current by every change to the debugger's state. The
   mask is constant on purpose. Lua copies a hook mask into a coroutine when
   it is created, and mlua applies a global hook's mask to the running thread
   only, so a mask that followed the arming left coroutines created before a
   breakpoint deaf to it; a per-thread hook does not work either (mlua drops
   a thread hook a new coroutine copies, and the budget with it). The
   ordinary engine keeps the count hook alone.
2. **Only an engine built for a debugger loads `debug`.**
   `ScriptEngine::new_debuggable` (the `lua-debug` feature, which only
   `rustynes-dap` enables) builds its state with `Lua::unsafe_new_with`,
   takes `getlocal`, `getupvalue` and `getinfo` out as host-held function
   handles, and then builds the ordinary sandbox on that state, which
   removes the `debug` global before any script code runs. `require` and
   `package` are never loaded, so the library is not reachable by name. This
   is the one `unsafe` call in `rustynes-script`, with its safety argument at
   the call site, and the `debug` global is removed right there as well.
   `AGENTS.md`'s convention lists the crates that carry `unsafe`; this
   feature-gated exception is the maintainer's to record there. `ScriptEngine::new`, which the frontend uses, is
   unchanged.
3. **Serve the stop inside the hook.** The line hook hands a `LuaStop` to a
   host handler, which answers the client's requests from there and returns
   how to resume. In the adapter, the handler reads the same request inbox
   and writes through the same output channel as the server (a writer thread
   now numbers the messages). Requests that need the machine, which is
   between frames under the stop, are refused (`readMemory`) or queued for
   the server and answered after the script resumes (6502 breakpoint
   changes).
4. **Inspect without running script code.** Tables are read with raw
   `next`, values rendered without `tostring`, and `evaluate` accepts a name
   or a dotted path of raw field reads. Nothing a client sends writes.

## Consequences

- A script debugged over DAP runs about three times slower per Lua line with
  nothing armed (one hook call and an atomic load per line; no event is
  served) and about eight times slower with a breakpoint set
  (`docs/dap-debugger.md` records the measurement). The frontend and every
  other host are unaffected.
- `rustynes-script` now contains one `unsafe` block, behind a feature that is
  off unless `rustynes-dap` is in the build. Workspace builds unify the
  feature, so a workspace build of the frontend compiles the debuggable
  constructor too; the frontend never calls it.
- Waiting at a stop runs no VM instruction, so a stop never charges the
  instruction budget.
- While the Lua thread is stopped, the 6502 thread shows one frame and the
  registers as the callback began; its source view and memory reads wait for
  the script to resume.
- The experimental wasm backend (piccolo, `script-wasm`) has no debugger and
  is unchanged; the `lua-debug` code is compiled out under it.
- A step does not follow a coroutine switch as a call: its depth is measured
  on the running coroutine's stack.
- Every coroutine of a debugged script, the `emu.run` driver included, has
  the same mask, so breakpoints and steps reach code in any of them, and
  only count events charge the budget there too.
- A step pending when a script entry returns becomes a step in: the frame it
  measured depth against is gone, and a step out of a callback's outermost
  frame would otherwise never finish.
