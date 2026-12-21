# Feature survey: which RustyNES v3.8.0 features are found in no other NES emulator (survey, 2026-12-20)

A survey of public feature documentation only (READMEs, manuals, websites, release
notes, forum and blog posts). No emulator source was opened, read, quoted or
searched, on GitHub or anywhere else, and no local copy of
any emulator's source was touched. Absence from documentation is
not proof of absence. This is not a certification.

Classification:

- **not found**: in no emulator or tool checked.
- **in another form**: something comparable exists; how ours differs is stated.
- **exists**: found elsewhere; not listed in `docs/originality-and-provenance.md` §4.
- **not established**: only source could settle it, or no page could be read.

## Emulators and tools checked

| Name | What was read (all read 2026-12-20) | Route that worked |
| --- | --- | --- |
| Mesen2 (SourMesen/Mesen2, archived at 2.1.1) | README; mesen.ca docs: debugger (Break Options), memory tools, emulation options, Lua API reference (Test Runner Mode), HD packs, event viewer | `gh api .../readme`; Exa web_fetch / web_search highlights |
| MesenCE (nesdev-org/MesenCE, 2.2.0 / 2.2.1) | README (libretro mirror and nesdev-org), GitHub release notes 2.2.0 and 2.2.1 | `gh api .../readme`; `gh release view -R nesdev-org/MesenCE` |
| GeraNES (gracioni/GeraNES) | README (feature highlights) | `gh api repos/gracioni/GeraNES/readme` |
| FCEUX | README; fceux.com TAS Editor manual: Navigation, Glossary, Advanced Features, Lua API (24 functions); FCEUX Lua functions list | `gh api .../readme`; WebFetch; Exa web_fetch |
| BizHawk / EmuHawk | README; tasvideos.org/Bizhawk/LuaFunctions (tastudio library, read from offset 100000) | `gh api .../readme`; WebFetch (two passes) |
| TetaNES | README feature list | `gh api repos/lukexor/tetanes/readme` |
| puNES | README | `gh api repos/punesemu/puNES/readme` |
| Nestopia UE | README | `gh api repos/0ldsk00l/nestopia/readme` |
| ares | README | `gh api repos/ares-emulator/ares/readme` |
| Nintendulator | qmtpro.com/~nes/nintendulator/ feature paragraph and news | Exa web_fetch (`gh api` readme failed: repo name not found) |
| RetroArch | docs.libretro.com/guides/runahead/ | Exa search highlights |
| Recalbox | recalbox.com blog 2026-09-22 and 2026-10-31; wiki "What's new in 11.0" | Exa search highlights |
| Rec0m88 | rec0m88.com retro-challenges SMB page | Exa search highlights |
| Battletoads Ghost (FCEUX Lua) | speedrun.com post bdxa7 (2018-12-20); github juvester/battletoads-ghost README | Exa web_fetch (WebFetch 403); `gh api .../readme` |
| TASVideos "TAS Ghost" thread | tasvideos.org/Forum/Topics/6490 (Jan-Feb 2008) | WebFetch |
| LuaGhost (BizHawk, PS1) | piper1618.neocities.org/docs/lua_ghost | **could not be read**: WebFetch 403, Exa 403, headless Chromium "Page Not Found". Described from a search engine's summary only |
| MCP servers | GitHub: paulomanrique/mesen-for-ai, Azarem/mesen2-mcp, dmang-dev/mcp-bizhawk, dmang-dev/mcp-retroarch, thomasjvu/mcp-nes, StealthC/bizhawk-mcp-native, KanonZombie/emulator-mcp | Exa search highlights (titles/README text) |
| DAP debuggers | VS Code Marketplace: XRetroCode (Mesen-GDB), VS65 Debugger (VICE/Mesen), cc65/ca65 Debugger; picocomputer RP6502-EMU docs | Exa search highlights |
| Homebrew CI | igwgames/nes-test README; nespascal.com testing page (MesenCE in CI); k0b3n4irb/opensnes luna docs | Exa search highlights |
| FPGA cores | shchuchkin-pkims/nes-pynq-z1 README; 2bitsin/SuborFpga README; akirabaruah/nes-pacs README | Exa search highlights |

## Feature by feature

| RustyNES feature (since) | Nearest thing found elsewhere (URL) | Class |
| --- | --- | --- |
| Ghost racing: a recorded run replayed on a second emulated console, frame-locked, its player sprites drawn translucently from that console's own picture data under a per-game ghost map; checkpointed so a ghost from an older version is raced only while it still plays back exactly (v3.8.0) | Per-game Lua scripts that log the player's X/Y each frame and draw a stored sprite there: Battletoads Ghost for FCEUX (<https://github.com/juvester/battletoads-ghost>, <https://www.speedrun.com/post/bdxa7>); Blackthorne Lua script and mcc's modified Snes9x compositing savestate playthroughs into a video (<https://tasvideos.org/Forum/Topics/6490>, 2008); LuaGhost for a PS1 game in BizHawk (page unreadable). No built-in ghost in Mesen2, MesenCE, GeraNES, FCEUX, BizHawk, TetaNES, puNES, Nestopia UE, ares, Nintendulator or RetroArch docs | in another form |
| Same-seed challenges: a file that starts two players from the same machine state (v3.8.0) | Movies anchored to a save state (FCEUX, BizHawk); sharing a save state | exists (alone); listed only as part of the challenge bullet |
| Daily challenges and shared races through a hosted service, where a listed time is a claim until **Check** replays it on the player's own copy of the game (v3.8.0) | Recalbox Challenges (score capture, replays, automatic anti-cheat, 2026; <https://www.recalbox.com/blog/2026-09-22-recalbox-challenges-arcade-retrogaming-emulation>); Rec0m88 browser daily challenges recording inputs for replay (<https://rec0m88.com/retro-challenges/games/nes/super-mario-bros/>). Neither documents a replay check run by the viewer on their own ROM copy. None in any NES emulator checked | in another form |
| Power-on hazard finder `rustynes hazards`: runs a ROM from several power-on states (RAM, open bus, CPU/PPU/APU alignment) and reports whether the runs depend on them, with a read at fault where one can be located (RAM and open bus: a read shown to matter, not necessarily the first; alignment: the likeliest read, or the write), ignoring reads that come to nothing; text/JSON (v3.8.0) | Mesen2 "Break on uninitialized memory read" and "Highlight uninitialized memory reads" (<https://www.mesen.ca/docs/debugging/debugger.html>, <https://mesen.ca/docs/debugging/memorytools.html>): one run, RAM only, interactive | in another form |
| `rustynes test-rom` + GitHub Action for homebrew (v3.8.0) | Mesen `--testrunner` headless Lua mode (<https://mesen.ca/docs/apireference.html>); nes-test (Jasmine + Mesen, <https://github.com/igwgames/nes-test>); MesenCE used in CI by nes-pascal; luna `test` manifests for SNES | exists |
| TAStudio branch tree with names, frame diff and frame-range merge, also from Lua (v3.8.0) | FCEUX TAS Editor: 10 bookmark slots with branches and a Branches Tree; Lua has `getcurrentbranch`, no diff or merge (<https://fceux.com/web/help/taseditor/Navigation.html>, .../LuaAPI.html). BizHawk: branches with Id/Frame/Text, Lua read/load/callbacks, no add/diff/merge (<https://tasvideos.org/Bizhawk/LuaFunctions>) | in another form (tree exists; diff/merge not found) |
| Latency oracle: measures a game's frames of input lag and the run-ahead depth that removes them (v2.3.6) | RetroArch documents a manual frame-advance procedure (<https://docs.libretro.com/guides/runahead/>); Mesen forum advice is manual | not found |
| RAM Atlas: classifies each work-RAM byte by behaviour, then pokes it and re-simulates to test whether it matters (v2.3.6) | RAM search/watch (FCEUX, BizHawk), Mesen memory access counters | in another form |
| Pixel provenance: click a pixel, get dot, tile, sprite, and the CPU write behind each byte; replay attestation (v2.3.2, fixed v2.3.6) | Mesen event viewer (register writes by dot) and PPU viewers (<https://www.mesen.ca/docs/debugging/eventviewer.html>) | in another form |
| Divergence probe and lens: two configurations of one ROM, first differing frame, then the pixel, handed to pixel provenance (v2.3.6 / v2.3.8) | Nothing found in the docs checked | not found |
| MiSTer core written from documentation and co-simulated against the emulator per cycle (golden vectors from a pinned commit, mutation-tested gates); no hardware has run it (v2.4.1 on) | FPGA NES projects verify against their own reference models (nes-pynq-z1 frame hashes) or Verilator frames; none found paired with a software emulator as a cycle-level oracle | not found |
| Machine-checked accuracy tiers (Core/Curated/BestEffort), snapshot schema audit (ADR 0011) | GeraNES publishes generated mapper-coverage and test reports; no tiering enforced by tests found | in another form (already in §4) |
| MCP server over the headless core (v3.5.0) | Community MCP servers for Mesen2, BizHawk, RetroArch and NES exist (see list above); ours is first-party | exists |
| DAP source-level debugger (cc65, llvm-mos) + GDB stub (v3.6.0) | XRetroCode / Mesen-GDB (DAP over Mesen2's core, cc65 .dbg); VS65 Debugger; RP6502-EMU | exists |
| Lua debugging over DAP (v3.7.4) | not established (would need each host's docs in detail) | not established |
| Emulation epoch on movies and netplay (ADR 0045) | Movie headers record emulator/core version (BizHawk); netplay version checks are common | exists |
| `no_std` core cross-compiled for thumbv7em | NES emulators on microcontrollers exist (nofrendo ports); not compared in detail | exists |
| Determinism contract | BizHawk and FCEUX are built on deterministic re-recording | exists |
| Pure-Rust EPSM (YM2608) with rhythm drums (v3.7.5) | MesenCE supports the EPSM (release notes 2.2.0: "Fixed EPSM misbehaving on reset") | exists |
| HD-pack builder (v1.2.0 on) | Mesen HD Pack Builder (<https://www.mesen.ca/docs/hdpacks.html>); GeraNES loads Mesen-style packs | exists |
| Vs. DualSystem two screens | Mesen, MAME | exists |
| Shader stack, NTSC filters | RetroArch, GeraNES, TetaNES | exists |
| Browser build with WebRTC netplay and rollback | GeraNES web build with room netplay; TetaNES web build; RetroArch netplay | exists (rollback in a browser: not established) |
| RetroAchievements in the browser | not established | not established |
| Live-patch recorder (IPS/BPS from live edits) and `patch-regress` (v3.7.0) | Patch creation from hex edits exists in some debuggers; regression replay not established | not established |
| Dump check, audio stems, NSF rip, memory-export interface for autosplitters, AV recording, ROM database editor, Android/iOS apps on one core, libretro core | Common elsewhere (DAT tools, NSF tools, LiveSplit, Mesen/BizHawk) | exists |
| Hosted service and its privacy design | Not an emulator feature; not compared | not compared |

> **Corrections (2026-12-21), added below the table, which is kept as written.**
>
> - The ghost-racing row says a ghost from an older version "is raced only while
>   it still plays back exactly". That holds for a recording with a run record,
>   whose checkpoints are checked; an older recording with no run record has no
>   checkpoints and is raced only after a notice that nothing can check it
>   (ADR 0053, `docs/ghost-racing.md`). Raised by review on #800.
> - The row "Pure-Rust EPSM (YM2608)" names the wrong chip: RustyNES models the
>   EPSM board's Yamaha **YMF288** (OPN3-L), a variant of the YM2608 (OPNA); only
>   the rhythm drums come from a YM2608 rhythm ROM, which the user supplies
>   ([`docs/epsm.md`](../epsm.md); v3.8.1 plan row S5.20, `T-DOCS-EPSM-CHIP-NAME`).
>
> The survey's findings for both rows are unchanged.

## Pages that could not be read

- <https://piper1618.neocities.org/docs/lua_ghost> (WebFetch 403, Exa 403, headless
  Chromium "Page Not Found"). Described from a search engine summary only.
- `quietust/nintendulator` README through `gh api` (repository name not found);
  the project website was read instead.
- tasvideos.org TAStudio manual pages (`/Bizhawk/TAStudio`, `/Bizhawk/TAStudio/Branches`:
  404); the Lua functions page was read instead.
- FCEUX "Branches specs" chapter (404); Navigation, Glossary and Lua API pages read.
