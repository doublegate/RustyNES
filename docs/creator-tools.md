# Creator Tools

**References:** the authoritative detail is in [`frontend.md`](frontend.md); scripting has its own spec in [`scripting.md`](scripting.md). This page is a curated handbook entry point.

Beyond just running games, RustyNES ships a suite of tools for TAS authors,
ROM hackers, cheat writers, and the merely curious. They are all **frontend-side**
and, where they read the emulator, read-only against the deterministic core (the
overlay never advances emulator-visible state). Most are surfaced from the **Tools**
and **Debug** menus.

![Blueprint-style drawing of the three tool paths. MCP: an AI agent speaks JSON-RPC over stdio to rustynes-mcp, whose calls go through one Mutex around a session with its own headless console; read-only and machine-changing tools are listed. DAP: an editor talks over stdio to a dap-reader thread, a dap-session thread that owns the engine, and the calling thread that writes replies. GDB: a client over loopback TCP to a gdb-reader thread and the stub on the calling thread; memory and register writes answer E01. None of them reaches the desktop window's game.](images/tool-paths/tool-paths-blueprint.svg)

The drawing shows how the three programmable front ends reach a console; [mcp-server.md](mcp-server.md) and [dap-debugger.md](dap-debugger.md) describe each.

## Debugger

Mesen2-style chip-inspection panels open from the **Debug** menu, each in its
own window over the running game: **Chip State** (CPU registers and
disassembly, PPU, APU, OAM, Mapper), **Memory** (Memory, Memory Compare) and
**Execution** (Trace Logger, Watch / Breakpoints, Event Viewer, Lua Script).
Opening one forces the overlay that hosts them visible; chip panels need
`&mut Nes` and a per-frame core poll, so they render only while it is. (The
backtick key toggled the debugger overlay until v1.7.0; it now toggles the
status-bar RetroAchievements read-out. The NSF player is under **Tools**.) See
[`frontend.md`](frontend.md#chip-panels-vs-tool-panels) and
[`user-guide/debugger.md`](user-guide/debugger.md).

## Cheats & Game Genie

The **Cheats** tool panel edits Game Genie and raw address/value codes. Codes are
keyed on the ROM's identifying CRC32s (the header-excluded key *and* the full-file
No-Intro key), so a code matches whichever dump variant the user has. A curated,
header-robust Game Genie code database ships with the app (v2.1.3 "Codex").

## ROM Info & ROM Database

- **ROM Database** (editable) — view and correct the loaded ROM's per-game DB
  entry (mirroring / region / mapper / submapper / title), persisted to a user
  overlay. Mirroring applies live; header overrides apply on next load.
- **ROM Info** (read-only, v2.2.0 "Capstone") — a purely observational companion:
  the loaded ROM's two identity CRC32s (game-DB key + No-Intro full-file key),
  its SHA-256, its effective DB entry, and its decoded cartridge header (mapper,
  region, PRG-ROM / CHR-ROM sizes). See [`frontend.md`](frontend.md).

## Movies & TAStudio

RustyNES records, plays, and branches input movies (`.rnm`), and imports foreign
formats (`.fm2` / `.bk2` and legacy `.fcm` / `.fmv` / `.mc2` / `.vmv`). The
**TAStudio** piano-roll editor gives a frame-by-frame input timeline with seeking
and branching. Determinism (same ROM + seed + input ⇒ byte-identical frames) is
what makes movie replay exact — see [`testing-strategy.md`](testing-strategy.md)
for the determinism contract. The `.rnm` deserializer is hardened against
malformed input (bounded allocations; fuzz-tested, see `fuzz/`).

**What a movie records.** Since v2.9.8 (`.rnm` format 3) a frame records all
four controller ports, so a Four Score session replays whole; the `.fm2`
importer keeps pads 3 and 4 too. Since v3.5.0 (`.rnm` format 7,
`T-MOVIE-INPUT-STREAM`) a frame also records every other input the core takes
from a host: the expansion device on each port (Zapper aim and trigger, Vaus,
Power Pad, Family Trainer, SNES mouse, Family BASIC and Subor keyboards, both
Hyper Shots), the Famicom microphone, the Vs. coin acceptors and service button,
the inserted FDS disk side, and Datach barcode scans (`rustynes_core::ExtraInput`).
So a Zapper, Vs. or FDS run replays byte-identically, and a disk swap or a
barcode scan made while recording is recorded rather than refused. Reset and
Power Cycle are still not recorded, and are still refused while a movie records
or plays.

A frame from an importer, a TAStudio blank frame or an input macro carries no
non-controller input (`extra` is `None`) and leaves the machine's devices and
disk as they are, so it cannot unplug a Zapper or eject a disk. The TAStudio
project file (`.rnmproj`) keeps the whole frame since its version 2 (players 3
and 4 included); a version-1 project still loads, with players 1 and 2 only.
Version 3 (v3.8.0) adds the branch tree, with a diff and a merge between any
two timelines ([`frontend.md`](frontend.md#v380--the-branch-tree)); older
projects load with every branch a root.
A project is refused when its file exceeds 1 GiB (since v3.5.1), and when its
input logs and markers, every branch included, would decode to more than
1 GiB of memory (since v3.6.1; checked from the declared counts before any
record is decoded).

`rustynes verify` catches a divergent replay after the fact, because its
attestation folds in the input (controller and non-controller) and the video
the run produced.

## Ghost racing (v3.8.0)

**Tools → Ghost Race** records a run and races it, or a `.rnm` movie of the
same game, as a translucent ghost that plays beside your run frame for frame.
Desktop only. See [Ghost racing](ghost-racing.md).

## Homebrew development (v3.6.0 and later)

- **`rustynes test-rom`** (v3.8.0) runs a ROM headless for a project's CI: Lua
  assertions and golden hashes of the picture and the audio, with a GitHub
  Action. See [Testing homebrew in CI](homebrew-ci.md).
- **`rustynes hazards`** (v3.8.0) runs a ROM from several power-on states and
  reports a read that depends on uninitialised RAM, open bus or the clock
  alignment. See [the power-on hazard finder](hazards.md).
- **`rustynes-dap`** (v3.6.0) debugs a cc65 or llvm-mos program in its C source
  from an editor, and offers a read-only GDB stub. See
  [the source-level debugger](dap-debugger.md).
- **`rustynes-mcp`** (v3.5.0) serves one ROM to a Model Context Protocol client,
  with forks and replayable movies. See [the MCP server](mcp-server.md).

## Scripting (Lua)

An embedded Lua engine exposes an emulation API (memory peek/poke, frame hooks,
input, drawing) for tool-assisted automation and overlays. See the dedicated
[Scripting (Lua)](scripting.md) page.

## RetroAchievements

A built-in RetroAchievements client (login, achievement list, hardcore mode).
See [RetroAchievements](cheevos-browser.md).
