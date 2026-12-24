# Modern features: what sits around the core, and how it is built

The README calls RustyNES "a complete, modern platform". This page says what
that platform is, feature by feature, as of v3.8.1 "Whetstone", which added no feature to v3.8.0 "Slipstream": what each
feature does for a player or a developer, how it is built, what it relies on,
where it stops, and since when it has shipped. Each section links to the page
that specifies it; this one does not repeat those pages.

Where a 2026-12-20 survey of other emulators' public documentation found no
counterpart, the section says so in the same words as
[`originality-and-provenance.md` §4](originality-and-provenance.md#features-we-found-in-no-other-nes-emulator-checked-2026-12-20),
which lists those features with the nearest thing found elsewhere. That survey
read documentation only, never source, and it is not a certification: a feature
missing from a manual can still exist. The pages read are in
[`audits/feature-uniqueness-survey-2026-12-20.md`](audits/feature-uniqueness-survey-2026-12-20.md).

## Contents

- [One core, many hosts](#one-core-many-hosts)
- [Ghost racing](#ghost-racing)
- [Same-seed and daily challenges](#same-seed-and-daily-challenges)
- [The hosted service](#the-hosted-service)
- [Netplay: rollback, WebRTC and spectating](#netplay-rollback-webrtc-and-spectating)
- [TAStudio and its branch tree](#tastudio-and-its-branch-tree)
- [Tools for homebrew developers](#tools-for-homebrew-developers)
- [Tools that explain a frame](#tools-that-explain-a-frame)
- [Agents and editors: MCP, DAP, GDB and Lua](#agents-and-editors-mcp-dap-gdb-and-lua)
- [The MiSTer core and co-simulation](#the-mister-core-and-co-simulation)
- [Accuracy that the build checks](#accuracy-that-the-build-checks)
- [Sound, picture and cartridges](#sound-picture-and-cartridges)
- [Platforms](#platforms)
- [The release gates](#the-release-gates)
- [How the figures were made](#how-the-figures-were-made)

## One core, many hosts

Every feature on this page sits on one emulator core. `rustynes-core` owns a
single master clock and a bus that owns every mutable chip; each CPU cycle is a
real bus access, and the PPU is caught up to each half of it
([`architecture.md`](architecture.md); the cycle, the DMA engine and a frame are
in [`scheduler.md`](scheduler.md#one-cpu-cycle), with timing diagrams). The chip
crates are `#![no_std]` with `alloc`, and CI builds the core for a
microcontroller target (`thumbv7em-none-eabihf`) to keep them so.

The workspace graph runs one way. The chips know nothing of each other's crates
(except the mappers, which use sound chips from the APU crate), the core ties
them together, headless tools sit on the core, and the hosts sit on top.

<picture><source media="(prefers-color-scheme: dark)" srcset="images/modern-features/crates-dark.svg"><img src="images/modern-features/crates-light.svg" alt="The RustyNES v3.8.0 workspace crate graph: the no_std chip stack (cpu, ppu, apu, mappers, core), the headless tools (script, mcp, dap, probe, netplay, gamedb, test-harness), and the hosts (frontend, libretro, mobile, android, ios); rustynes-cosim sits outside the workspace"></picture>

**The determinism contract** is what lets one core serve all of this: the same
seed, ROM and input give the same framebuffer and audio, bit for bit. Rewind,
run-ahead, rollback netplay, movies, TAStudio, ghost racing, the hazard finder,
the MCP server's forks and the MiSTer goldens are all built on it. Nothing in the
core reads the wall clock, the OS random generator or thread timing; netplay's
rate control and run-ahead live in the frontend.

**The emulation epoch** ([ADR 0045](adr/0045-a-core-timing-epoch-guards-movies-and-netplay.md))
is a number that rises in the same change as anything that moves a frame, a
sample or a bus cycle. Movies (`.rnm` format 10) and netplay (protocol 10) carry
it and refuse another epoch with the reason (in a two-player netplay session only
the host names it; the joiner ends at its handshake time-out). v3.8.0 is epoch
14. Ghost racing is the one consumer that does not refuse: it checks instead
([ADR 0053](adr/0053-a-ghost-is-checked-not-refused.md)).

## Ghost racing

*Shipped in v3.8.0. Desktop builds, cartridge games. Spec:
[`ghost-racing.md`](ghost-racing.md). Code: `crates/rustynes-frontend/src/race/`.*

![Concept illustration, not a screenshot: two boxes, "Your console" and "Ghost console (replaying a recording)", send arrows marked "same frame, every frame" into one screen where a solid blocky runner and a faint copy of it run toward a flag marked "goal"](images/modern-features/ghost-race-concept.svg)

Record a run, then race it, or race a `.rnm` someone gave you. The ghost is not a
picture stored with the run. It is a **second console** that replays the
recording, frame-locked to yours, and its player's sprites are drawn translucently
over your picture where your camera would see them.

<!-- Diagram source: images/modern-features/ghost-racing.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="images/modern-features/ghost-racing-dark.svg"><img src="images/modern-features/ghost-racing-light.svg" alt="Ghost racing: your console runs controller input through Nes (main) to its framebuffer; the ghost console runs the .rnm input, frame N, through Nes (ghost), which gives a RAM hash every 30 frames and the ghost sprites. If the hash matches the .race.toml record, the ghost sprites are drawn, placed by the ghost map (player sprites, camera, goal); if not, the ghost stops and says why. Your frame and the translucent ghost are shown together"></picture>

![Blueprint of ghost racing: your console (controller input, Nes main, your frame) and the ghost console (.rnm recording, Nes ghost stepped once for each of your frames, its player sprites) feeding a composite; the ghost map's three fields; the run record with a RAM hash every 30 frames that decides whether the ghost is drawn; personal bests; and the cost, about 4.4 ms a frame plain and 9.2 ms with a ghost against a 16.6 ms frame](images/modern-features/ghost-blueprint.png)

How it is built:

- **Two machines, two threads.** The ghost's `Nes` runs a little ahead of the race on
  a thread of its own, and one of its finished frames goes with each frame of yours
  ([ADR 0056](adr/0056-a-ghost-runs-on-its-own-thread.md)). Your machine never reads
  the ghost's state and never waits for it, so your run is unchanged by it, sample
  for sample.
- **Ghost maps** are small TOML files per game that say which sprites are the
  player, where the camera is and where the finish is. Without one the
  ghost is not drawn, unless its whole screen is asked for. With a goal, a run ends on the frame the goal is
  reached, and its time is its length in frames.
- **Runs survive updates.** A kept run has a `.race.toml` record beside it: its
  time, its version, and a hash of the game's RAM every 30 frames. The ghost is
  drawn only while the hashes match; when one does not, the ghost stops before a
  wrong frame is shown. Movie playback refuses another epoch; a ghost is checked
  instead, because it cannot affect your run.
- **Personal bests** are kept per game, start, goal and epoch, five per key, and
  only files RustyNES wrote itself are ever replaced or removed.
- **A race is a recording,** so it refuses what a recording refuses: loading a
  state, Reset, RAM cheats, debugger writes. Run-ahead and rewind are off until
  it ends. Your save file is written before the race and never touched by it.

<picture><source media="(prefers-color-scheme: dark)" srcset="images/modern-features/race-frame-cost-dark.svg"><img src="images/modern-features/race-frame-cost-light.svg" alt="Bar chart: about 4.4 ms of processor time per frame for plain play and 9.2 ms for a race with a ghost, against a 16.6 ms NTSC frame"></picture>

**Limits.** Not in the browser, the mobile apps or the libretro core; not for FDS
disks, NSF files or Vs. DualSystem cabinets; a run that plays a Data Recorder
tape is refused. A race needs a second processor core to keep its ghost on the screen;
the chart above is of v3.8.1, which ran both consoles on one.

**Elsewhere.** Ghosts exist as per-game Lua scripts that log a player's position
and draw a stored sprite, and as a modified Snes9x from 2008. None of the
emulators surveyed documents a built-in ghost
([§4](originality-and-provenance.md#features-we-found-in-no-other-nes-emulator-checked-2026-12-20)).

## Same-seed and daily challenges

*Shipped in v3.8.0. Spec: [`ghost-racing.md`](ghost-racing.md#same-seed-challenges).*

A **challenge** is a start two people can both begin from, with an optional goal
and time limit, saved as a `.rnchallenge` file.

- **Start from seed:** power-on, with the RAM a real console leaves undefined
  filled from a 64-bit seed.
- **Start from here:** the recorded input since power-on (1 to 36,000 frames),
  replayed and checked to rebuild the start, or else a save state. Never the ROM.

**Online challenges** use the hosted service, and are off until turned on: a
daily seed per UTC day, shared races with an id, and result boards of up to 50
runs. The service has no ROM, so it cannot replay a run. Every listed time is
marked **unverified** until **Check** replays it on the player's own copy.

<!-- Diagram source: images/modern-features/daily-challenge.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="images/modern-features/daily-challenge-dark.svg"><img src="images/modern-features/daily-challenge-light.svg" alt="Daily challenge sequence: 1, player A fetches today&#x27;s seed from the hosted service, races from the seed to the goal, then replays the run and checks it; 2, A sends the run (input, ROM hash, epoch, frames), and the service checks only its shape, at most 3 places per network; 3, player B asks for the results; 4, the service sends the times, each marked unverified; 5, B downloads A&#x27;s run and replays it on B&#x27;s own copy: checked, or refused with the reason"></picture>

What is never checked: whether a person played the run (a tool-assisted run
passes) or who sent it (a display name is what its sender typed).

**Elsewhere.** Recalbox Challenges and the Rec0m88 site run challenges with
leaderboards and replays. Neither documents a check that the player runs on their
own copy, and no NES emulator surveyed has challenges
([§4](originality-and-provenance.md#features-we-found-in-no-other-nes-emulator-checked-2026-12-20)).

## The hosted service

*Since v3.4.0. Code and runbook:
[`services/hosted/README.md`](https://github.com/doublegate/RustyNES/blob/main/services/hosted/README.md).
What it keeps: [`PRIVACY.md`](https://github.com/doublegate/RustyNES/blob/main/PRIVACY.md).*

One Cloudflare Worker gives the clients what a static page cannot: the netplay
lobby, short-lived TURN credentials, the browser RetroAchievements proxy, the
spectate relay and the challenges.

![Blueprint of the hosted service: desktop, browser, Android and iOS clients reach one Cloudflare Worker with five routes (/signal, /turn-credentials, /ra/dorequest.php, /spectate/(match), /challenge/...), and its rules: public with limits, IPv6 counted by network and /48, daily counts deleted within an hour, no ROM and no replay on the service, and the kill switches](images/modern-features/hosted-blueprint.png)

<!-- Diagram source: images/modern-features/hosted-service.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="images/modern-features/hosted-service-dark.svg"><img src="images/modern-features/hosted-service-light.svg" alt="The hosted service: RustyNES clients reach a Cloudflare Worker that checks the origin on every route; its routes are /signal (the netplay lobby), /turn-credentials (TURN), /ra/dorequest.php (the RA proxy, switched off), /spectate/(match) (inputs only), /challenge/... (seeds, races, boards) and /healthz (liveness)"></picture>

The service is public, so every route has limits. An IPv6 caller is counted by
its network (a whole /48 is bounded too), and the daily counts are deleted within
an hour after each UTC day ends. The lobby and each spectated match are Durable
Objects. The room protocol is a byte-for-byte port of
`crates/rustynes-netplay/src/signaling.rs`, checked by recorded vectors that both
the Rust code and the TypeScript relay must reproduce. TURN and the
RetroAchievements proxy have kill switches (the proxy stays off until
RetroAchievements answers the integration request), and the runbook prefers
switching a feature off to rolling the Worker back.

## Netplay: rollback, WebRTC and spectating

*Rollback over UDP and browser WebRTC since v1.0.0; authenticated datagrams since
v3.4.0 (protocol 9); edge spectating since v3.7.0 (protocol 10). Specs:
[`netplay-webrtc.md`](netplay-webrtc.md), [`netplay-session.md`](netplay-session.md).*

`rustynes-netplay` runs a `RollbackSession`: each peer predicts the other's input,
runs ahead, and on a late input restores a snapshot and re-simulates. Determinism
makes the re-simulation exact. Every native datagram carries a per-session secret
([ADR 0046](adr/0046-a-per-session-secret-authenticates-every-netplay-datagram.md)),
and protocol 10 adds desync forensics and spectating through the edge relay.

<!-- Diagram source: images/modern-features/netplay.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="images/modern-features/netplay-dark.svg"><img src="images/modern-features/netplay-light.svg" alt="Netplay: peer A and peer B each feed local input into a RollbackSession (a snapshot ring) that runs a Nes; the two sessions exchange inputs over UDP or WebRTC, authenticated; peer A sends confirmed inputs to the edge spectate relay, which sends inputs only to a viewer that replays them locally"></picture>

A viewer receives inputs, not video, and runs its own emulator; a viewer that
falls behind catches up from a checkpoint. Netplay refuses a peer of another
emulation epoch.

**Elsewhere.** Netplay is common (RetroArch, GeraNES rooms). It is not in §4.

## TAStudio and its branch tree

*TAStudio (piano roll, greenzone, markers) since v1.6.0; branch tree, diff and merge
since v3.8.0 (`T-TAS-BRANCH-TREE`). Specs: [`frontend.md`](frontend.md) and
[`scripting.md`](scripting.md).*

Branches form a tree: each knows the branch it was forked from, and can carry a
name. Two timelines can be compared frame by frame, and a range of input frames
copied from one into another, in the panel and from Lua (`tastudio:addbranch`,
`savebranch`, `removebranch`, `diffbranches`, `mergebranch`, `getcurrentbranch`,
and `setbranchtext`, which now works). Projects are saved as `.rnmproj` version
3; an edit that would grow a project past 1 GiB in memory is refused.

<!-- Diagram source: images/modern-features/tastudio-branches.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="images/modern-features/tastudio-branches-dark.svg"><img src="images/modern-features/tastudio-branches-light.svg" alt="A TAStudio branch tree: addbranch on timeline 0, the working timeline, makes branch 1, Any%; branch 1 has two children, branch 2, Skip Attempt, and branch 3, Safe Route; diffbranches gives the runs of frames in which branches 2 and 3 differ, and mergebranch copies a range of frames from branch 2 into branch 3"></picture>

**Elsewhere.** FCEUX's TAS Editor has a branches tree over ten bookmark slots, and
BizHawk's TAStudio has branches that Lua can read and load. Neither documents a
diff or a merge ([§4](originality-and-provenance.md#features-we-found-in-no-other-nes-emulator-checked-2026-12-20)).

## Tools for homebrew developers

### The power-on hazard finder

*Shipped in v3.8.0. Spec: [`hazards.md`](hazards.md).*

`rustynes hazards <ROM>` runs a program from several power-on states and reports,
for each cause (uninitialised RAM, open bus, or the CPU/PPU/APU clock alignment),
whether the runs depend on it and, where it can, a read at fault: its address,
program counter, frame and cycle, as text, JSON or both (exit 0 clean, 4 hazard,
6 wrong epoch, 1 an error such as an unreadable file, ROM or movie or a report
that could not be written, and 2 clap's usage error). What a report promises
differs by cause
([`hazards.md`](hazards.md#what-a-report-guarantees)):

- **RAM and open bus:** a named read is shown to matter (the runs part with it
  changed and not without), but it need not be the first such read, nor enough
  alone. When no read can be located, the report says *not located* and names
  the place where the runs part instead.
- **Clock alignment:** the dependence is shown; the read named is the likeliest
  one, not a proven one, and when no read explains the difference the write is
  reported instead, marked so.

<!-- Diagram source: images/modern-features/hazard-finder.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="images/modern-features/hazard-finder-dark.svg"><img src="images/modern-features/hazard-finder-light.svg" alt="The hazard finder in short: a ROM and an optional movie give a reference run and three variants, RAM filled with $FF and seeds (against zeroed RAM), open-bus bits flipped and clock alignments; if the runs part, it locates the cause by replaying with fewer changes, or by comparing the writes, and reports address, PC, frame and cycle; if not, no dependence is found"></picture>

Reads that come to nothing (dummy reads, masked bits, a byte saved and put back)
are not reported. About 22 consoles run for the length given. The finder steps
its consoles through `debug-hooks` that no movie, state or netplay session
records. Limits: cartridges only; cartridge RAM, CHR-RAM, OAM and the palette at
power-on are not varied; a clean report covers those runs and that input only.

**Elsewhere.** Mesen2 can break on, and highlight, reads of uninitialised RAM in
one interactive run
([§4](originality-and-provenance.md#features-we-found-in-no-other-nes-emulator-checked-2026-12-20)).

### `rustynes test-rom` and the GitHub Action

*Shipped in v3.8.0. Spec: [`homebrew-ci.md`](homebrew-ci.md).*

Headless ROM tests: Lua assertions, and golden hashes of chosen frames and of all
the audio, pinned to an emulation epoch so that an emulator change cannot pass
silently. The Action in `.github/actions/homebrew-ci/` builds RustyNES from the
commit you name and needs no secrets. Headless test runners exist elsewhere
(Mesen's `--testrunner`, nes-test); it is not in §4.

### Other developer tools

- **Live-patch recorder** (v3.7.0, [`live-patch-recorder.md`](live-patch-recorder.md)):
  live PRG/CHR edits and RAM pins become IPS/BPS files, and `rustynes
  patch-regress` replays movies against the patched ROM.
- **Dump check** (v3.5.0, [`dump-check.md`](dump-check.md)): a ROM against
  No-Intro DATs and the NES 2.0 database.
- **Audio stems and NSF ripping** (v3.6.0, [`audio-stems.md`](audio-stems.md)).
- **Memory-export interface** (v3.5.0, [`memory-export-interface.md`](memory-export-interface.md),
  [ADR 0047](adr/0047-a-published-memory-export-block-for-speedrun-tools.md)):
  auto-timing as RetroAchievements-grammar RAM predicates, timed in master-clock
  cycles.

## Tools that explain a frame

*Specs: [`latency-oracle.md`](latency-oracle.md), [`ram-atlas.md`](ram-atlas.md),
[`pixel-provenance.md`](pixel-provenance.md), [`divergence-lens.md`](divergence-lens.md),
[`audio-provenance.md`](audio-provenance.md). Probe crate: `crates/rustynes-probe`.*

These tools answer "why" rather than "what", by re-running the deterministic core
from a snapshot with one thing changed.

| Tool | Since | Question | How |
| --- | --- | --- | --- |
| Latency oracle | v2.3.6 | How many frames of input lag, and which run-ahead depth removes them? | Re-runs from a snapshot with the press at each frame offset |
| RAM Atlas | v2.3.6 | What is each work-RAM byte for? | Classifies behaviour (a hypothesis), then pokes the byte and re-runs (a fact) |
| Pixel provenance | v2.3.2, fixed v2.3.6 | Why is this pixel this colour? | Dot, tile, sprite, and the CPU write behind each byte |
| Divergence lens | v2.3.6, v2.3.8 | Where do two configurations of one ROM part? | First differing frame by hash, then the pixel |

<!-- Diagram source: images/modern-features/frame-tools.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="images/modern-features/frame-tools-dark.svg"><img src="images/modern-features/frame-tools-light.svg" alt="Tools that explain a frame: from a snapshot at frame N, run A as is and run B with one thing changed; if their frame hashes differ at frame M, the Lens finds which pixel and Pixel Provenance finds which write"></picture>

**Elsewhere.** RetroArch documents a manual procedure for the latency number;
Mesen2's event viewer, PPU viewers and memory counters observe what the RAM Atlas
and pixel provenance explain. We found nothing like the two-configuration
comparison ([§4](originality-and-provenance.md#features-we-found-in-no-other-nes-emulator-checked-2026-12-20)).

## Agents and editors: MCP, DAP, GDB and Lua

*MCP server v3.5.0 ([`mcp-server.md`](mcp-server.md),
[ADR 0048](adr/0048-an-mcp-server-over-the-headless-core.md)); DAP debugger and
GDB stub v3.6.0 ([`dap-debugger.md`](dap-debugger.md),
[ADR 0049](adr/0049-a-debug-adapter-over-the-headless-core.md)); Lua scripts in
the debugger v3.7.4 ([ADR 0052](adr/0052-lua-debugging-widens-the-budget-hook.md));
Lua scripting since v1.1.0 ([`scripting.md`](scripting.md)).*

<!-- Diagram source: images/modern-features/agent-tools.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="images/modern-features/agent-tools-dark.svg"><img src="images/modern-features/agent-tools-light.svg" alt="Agents and editors: an MCP client (an agent or a test script) uses rustynes-mcp over stdio; an editor (any DAP client) uses rustynes-dap over DAP, gdb or lldb over the GDB remote protocol on loopback, and rustynes-dap reads cc65 .dbg or llvm-mos DWARF; both drive rustynes-core, a headless Nes, with rustynes-script for Lua 5.4"></picture>

- **MCP** serves one ROM to a Model Context Protocol client: step frames or
  instructions, read memory without side effects, screenshots, nametables, OAM,
  sandboxed Lua, and **forks**: branch a machine, run input on it, diff two forks
  (RAM, save RAM, pixels, registers), adopt one. `movie_verify` replays a movie on
  a fresh machine and compares state byte for byte. Writes are limited to work
  RAM.
- **DAP** debugs a homebrew C program in its source (cc65 and llvm-mos):
  breakpoints, line stepping, call stack, locals. A read-only loopback GDB stub
  sits beside it, and a Lua script can be debugged as a second thread.

**Elsewhere.** Community MCP servers exist for Mesen2, BizHawk and RetroArch, and
DAP debugging of cc65 programs exists over Mesen2's core (XRetroCode) and VICE.
These are not in §4.

## The MiSTer core and co-simulation

*Since v2.4.1. Spec: [`mister.md`](mister.md),
[ADR 0037](adr/0037-mister-fpga-core-independent-hdl-implementation.md). No
hardware has run any bitstream
([ADR 0043](adr/0043-v3-is-the-api-major-and-a-release-candidate-core.md)).*

![Blueprint of the MiSTer co-simulation: a pinned RustyNES commit and nes_golden_export on the oracle side, the SystemVerilog core and its Verilator testbench on the other, the five streams compared byte for byte, the ladder of rungs 0 to 7, and the rules (mutation-tested gates, VERIFY=1, no hardware has run any bitstream)](images/modern-features/cosim-blueprint.png)

A sibling repository writes a new NES in SystemVerilog for the MiSTer, from
public documentation only, and uses RustyNES as its verification oracle. Rust
does not become a bitstream. `crates/rustynes-cosim` (outside the workspace)
exports golden traces; a Verilator testbench writes the same formats from the
RTL; diff tools compare them.

<!-- Diagram source: images/modern-features/mister-cosim.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="images/modern-features/mister-cosim-dark.svg"><img src="images/modern-features/mister-cosim-light.svg" alt="Co-simulation: a pinned RustyNES commit runs nes_golden_export to make goldens (bus per cycle, PPU fetches, frames, APU levels); the SystemVerilog core runs in the Verilator testbench, giving the same formats from the RTL; if they are byte-equal, on to the next rung, else locate and fix. A mutant RTL must turn the gate red: caught means the gate is trusted, not caught means the gate or the stimulus is too weak"></picture>

Each gate is shown by mutation to fail before it is trusted. `VERIFY=1`
regenerates the goldens elsewhere and passes only if every artifact reproduces
byte for byte, which is how a moved pin is shown not to have moved a golden.
Each release attaches a timing-closed bitstream pair as a release candidate.

**Elsewhere.** Other FPGA NES projects test against their own reference models or
frames; we found none paired with a software emulator as a cycle-level oracle
([§4](originality-and-provenance.md#features-we-found-in-no-other-nes-emulator-checked-2026-12-20)).

## Accuracy that the build checks

*Specs: [`testing-strategy.md`](testing-strategy.md), [`STATUS.md`](STATUS.md),
[ADR 0011](adr/0011-mapper-tiering.md).*

Test ROMs are the specification. RustyNES passes every scored AccuracyCoin test
and matches the Nintendulator `nestest` log with zero diff. The count is a CI
gate, not a sentence: when the upstream catalog grows, the gate is re-blessed to
the new total and nothing that passed may stop passing. The counts of v1.0.0,
v2.0.3 and v2.6.18 are as reported then: the v3.1.0 re-sync showed that the older ROM's
*Misaligned OAM behavior* test had passed by mistake ([`STATUS.md`](STATUS.md)).

<picture><source media="(prefers-color-scheme: dark)" srcset="images/modern-features/accuracycoin-catalog-dark.svg"><img src="images/modern-features/accuracycoin-catalog-light.svg" alt="Step chart of scored AccuracyCoin tests reported passing, where the count is recorded: 139 at v1.0.0, 141 at v2.0.3, 144 at v2.6.18, 146 at v3.1.0, 147 at v3.6.2 and 147 at v3.8.0; the 139, 141 and 144 are starred, because the older ROM passed its failing Misaligned OAM behavior test by mistake"></picture>

Mappers carry a tier: **Core** (pinned by test ROMs), **Curated** (checked
against commercial games) or **BestEffort** (written from the NESdev page, no
accuracy claim). The tier is a test-enforced property, and the snapshot schema
audit fails the build when a save-state field and its schema disagree.

## Sound, picture and cartridges

- **265 mapper families** (v3.8.0 added 43, all BestEffort), the Famicom Disk
  System, Vs. System and PlayChoice-10 boards, the Vs. DualSystem on two screens
  ([ADR 0032](adr/0032-vs-dualsystem-desktop-presentation.md)), and four-screen
  cartridges (v3.8.0). Table: [`mappers.md`](mappers.md).

<picture><source media="(prefers-color-scheme: dark)" srcset="images/modern-features/mapper-families-dark.svg"><img src="images/modern-features/mapper-families-light.svg" alt="Step chart of mapper families by release: 51 at v1.0.0, then 87, 101, 113, 123, 150, 168, 172, 174, 191, 208, 217, 222, and 265 at v3.8.0"></picture>

- **Expansion audio**, including the VRC7's FM sound and a pure-Rust EPSM (the
  board's Yamaha YMF288, OPN3-L) with rhythm drums from a user-supplied YM2608
  rhythm ROM (v3.7.5; drums BestEffort;
  [`epsm.md`](epsm.md), [`expansion-audio.md`](expansion-audio.md)). The mixer is
  a lookup-table non-linear mix with band-limited synthesis.
- **Picture:** an in-core generated NTSC palette, a composable shader stack and
  composite filters, all display-only so goldens stay byte-identical
  ([ADR 0013](adr/0013-composable-shader-stack.md), [`crt-composite.md`](crt-composite.md)).
- **HD packs** in Mesen's format, with a builder
  ([ADR 0017](adr/0017-hd-pack-builder.md), [ADR 0018](adr/0018-hd-pack-real-mesen-format.md)).
- **RetroAchievements**, native with hardcore; casual-only and experimental in the
  browser ([`cheevos-browser.md`](cheevos-browser.md)).

These exist in other emulators too, and are not in §4.

## Platforms

One core runs as the desktop app (`winit` + `wgpu` + `cpal` + `egui`), the browser
build (WebAssembly, with in-game saves and online play over WebRTC), the Android
and iOS apps through one bridge crate (`rustynes-mobile`,
[ADR 0024](adr/0024-mobile-bridge-and-hybrid-android-host.md),
[ADR 0026](adr/0026-ios-host-and-shim.md)), and the libretro core for RetroArch.
Ghost racing is desktop-only in v3.8.0.

## The release gates

*Detail: [`agents/ci-and-release.md`](agents/ci-and-release.md),
[`testing-strategy.md`](testing-strategy.md).*

<!-- Diagram source: images/modern-features/release-gates.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="images/modern-features/release-gates-dark.svg"><img src="images/modern-features/release-gates-light.svg" alt="The release gates: a pull request passes the gates (fmt and clippy -D warnings per feature set; unit, integration and test-ROM battery; rustdoc -D warnings; the no_std build for thumbv7em; provenance audits, REUSE and cargo-deny; bot reviews; markdownlint; the Mermaid render-drift check) and merges to main. Auto Release then makes the notes, the tag and the binaries, and the sibling re-pins and runs VERIFY=1, the ladders and the bitstreams; a push to main that touches the site or the code also deploys the docs site and the web build to Pages"></picture>

A frame, a sample or a bus cycle that moves against the last release raises the
emulation epoch in the same change, so recordings are refused rather than played
back wrongly.

## How the figures were made

All figures are in `docs/images/modern-features/`, each with its source beside it.

| Figure | Made with |
| --- | --- |
| The ten diagrams (`ghost-racing`, `daily-challenge`, `hosted-service`, `netplay`, `tastudio-branches`, `hazard-finder`, `frame-tools`, `agent-tools`, `mister-cosim`, `release-gates`; each `.mmd`, `-light.svg` and `-dark.svg`) | Mermaid, written by hand; `python3 ../render_mermaid.py` renders each source with the pinned `mmdc` (mermaid-cli) in a light and a dark theme, and every pair was looked at before commit |
| `crates-light.svg`, `crates-dark.svg` | Graphviz: `python3 ../render_graphs.py` (`dot -Tsvg crates.dot`, then the palette's dark mapping); the edges come from `cargo metadata --no-deps` at v3.8.0 |
| `mapper-families`, `accuracycoin-catalog`, `race-frame-cost` (each `-light.svg` and `-dark.svg`) | `python3 plots.py` (matplotlib), both versions from the one drawing; the numbers are copied from `STATUS.md`, the AccuracyCoin test and `ghost-racing.md`, and the script names each source |
| `ghost-race-concept.svg` | Drawn as SVG by the `agy` CLI from a text description only: invented shapes, no game art, no logos. A concept, not a screenshot |
| `ghost-blueprint.png`, `hosted-blueprint.png`, `cosim-blueprint.png` | Drawn as SVG by the `agy` CLI from a fact sheet written from the code and docs, every label checked against it; rendered to PNG here. Sources and fact sheets in `src/` |
