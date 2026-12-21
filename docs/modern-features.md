# Modern features: what sits around the core, and how it is built

The README calls RustyNES "a complete, modern platform". This page says what
that platform is, feature by feature, as of v3.8.0 "Slipstream": what each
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

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#F8F9FB", "primaryColor": "#EFEFF1", "primaryBorderColor": "#58575E", "primaryTextColor": "#24242B", "secondaryColor": "#F1EFF9", "secondaryBorderColor": "#5C547E", "tertiaryColor": "#FDF4DF", "tertiaryBorderColor": "#7E5D0F", "lineColor": "#8E8D98", "textColor": "#24242B", "edgeLabelBackground": "#F8F9FB", "clusterBkg": "#F8F9FB", "clusterBorder": "#58575E", "titleColor": "#24242B", "noteBkgColor": "#FDF4DF", "noteBorderColor": "#7E5D0F", "noteTextColor": "#24242B", "actorBkg": "#E6E4F0", "actorBorder": "#4F3C93", "actorTextColor": "#24242B", "actorLineColor": "#8E8D98", "signalColor": "#8E8D98", "signalTextColor": "#24242B", "labelBoxBkgColor": "#F1EFF9", "labelBoxBorderColor": "#5C547E", "labelTextColor": "#24242B", "loopTextColor": "#24242B", "activationBkgColor": "#F1EFF9", "activationBorderColor": "#5C547E", "labelBackgroundColor": "#F8F9FB", "stateLabelColor": "#24242B", "compositeBackground": "#F8F9FB", "compositeTitleBackground": "#EFEFF1", "altBackground": "#EFEFF1", "stateBkg": "#EFEFF1", "transitionColor": "#8E8D98", "transitionLabelColor": "#24242B"}, "flowchart": {"nodeSpacing": 40, "rankSpacing": 48, "padding": 12, "wrappingWidth": 220, "curve": "basis"}}}%%
flowchart TB
  subgraph You["Your Console"]
    direction TB
    P["Controller Input"] --> N1["Nes (Main)"]
    N1 --> F1["Framebuffer"]
  end
  subgraph Ghost["Ghost Console"]
    direction TB
    M[".rnm input, frame N"] --> N2["Nes (Ghost)"]
    N2 --> H["RAM Hash, Every 30 Frames"]
    N2 --> O2["Ghost Sprites"]
  end
  H --> C{"Matches the .race.toml record?"}
  C -- no --> S["Stop the Ghost, Say Why"]
  C -- yes --> D["Draw Ghost Sprites"]
  O2 --> D
  G["Ghost Map: Player Sprites, Camera, Goal"] --> D
  F1 --> X["Your Frame + Translucent Ghost"]
  D --> X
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
  class F1,O2,D,G ppu
```

![Blueprint of ghost racing: your console (controller input, Nes main, your frame) and the ghost console (.rnm recording, Nes ghost stepped once for each of your frames, its player sprites) feeding a composite; the ghost map's three fields; the run record with a RAM hash every 30 frames that decides whether the ghost is drawn; personal bests; and the cost, about 4.4 ms a frame plain and 9.2 ms with a ghost against a 16.6 ms frame](images/modern-features/ghost-blueprint.png)

How it is built:

- **Two machines, one frame step.** The race controller steps the ghost's `Nes`
  once for each frame of yours. Your machine never reads the ghost's state, so
  your run is unchanged by it, sample for sample.
- **Ghost maps** are small TOML files per game that say which sprites are the
  player, where the camera is and where the finish is. Without one, every sprite
  of the ghost is drawn. With a goal, a run ends on the frame the goal is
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
tape is refused. A race costs about twice the processor time of plain play.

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

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#F8F9FB", "primaryColor": "#EFEFF1", "primaryBorderColor": "#58575E", "primaryTextColor": "#24242B", "secondaryColor": "#F1EFF9", "secondaryBorderColor": "#5C547E", "tertiaryColor": "#FDF4DF", "tertiaryBorderColor": "#7E5D0F", "lineColor": "#8E8D98", "textColor": "#24242B", "edgeLabelBackground": "#F8F9FB", "clusterBkg": "#F8F9FB", "clusterBorder": "#58575E", "titleColor": "#24242B", "noteBkgColor": "#FDF4DF", "noteBorderColor": "#7E5D0F", "noteTextColor": "#24242B", "actorBkg": "#E6E4F0", "actorBorder": "#4F3C93", "actorTextColor": "#24242B", "actorLineColor": "#8E8D98", "signalColor": "#8E8D98", "signalTextColor": "#24242B", "labelBoxBkgColor": "#F1EFF9", "labelBoxBorderColor": "#5C547E", "labelTextColor": "#24242B", "loopTextColor": "#24242B", "activationBkgColor": "#F1EFF9", "activationBorderColor": "#5C547E", "labelBackgroundColor": "#F8F9FB", "stateLabelColor": "#24242B", "compositeBackground": "#F8F9FB", "compositeTitleBackground": "#EFEFF1", "altBackground": "#EFEFF1", "stateBkg": "#EFEFF1", "transitionColor": "#8E8D98", "transitionLabelColor": "#24242B"}}}%%
sequenceDiagram
  autonumber
  participant A as Player A (RustyNES)
  participant S as Hosted service
  participant B as Player B (RustyNES)
  %% style: PAPER behind the messages (docs/images/STYLE.md)
  rect rgb(248, 249, 251)
    A->>S: Fetch today's seed
    Note over A: Race from the seed to the goal,<br/>then replay the run and check it
    A->>S: Send run (input, ROM hash, epoch, frames)
    Note over S: Checks the shape only,<br/>at most 3 places per network
    B->>S: Show results
    S-->>B: Times, each marked unverified
    B->>S: Download A's run
    Note over B: Replays it on B's own copy:<br/>checked, or refused with the reason
  %% style: PAPER behind the messages (docs/images/STYLE.md)
  end
```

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

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#F8F9FB", "primaryColor": "#EFEFF1", "primaryBorderColor": "#58575E", "primaryTextColor": "#24242B", "secondaryColor": "#F1EFF9", "secondaryBorderColor": "#5C547E", "tertiaryColor": "#FDF4DF", "tertiaryBorderColor": "#7E5D0F", "lineColor": "#8E8D98", "textColor": "#24242B", "edgeLabelBackground": "#F8F9FB", "clusterBkg": "#F8F9FB", "clusterBorder": "#58575E", "titleColor": "#24242B", "noteBkgColor": "#FDF4DF", "noteBorderColor": "#7E5D0F", "noteTextColor": "#24242B", "actorBkg": "#E6E4F0", "actorBorder": "#4F3C93", "actorTextColor": "#24242B", "actorLineColor": "#8E8D98", "signalColor": "#8E8D98", "signalTextColor": "#24242B", "labelBoxBkgColor": "#F1EFF9", "labelBoxBorderColor": "#5C547E", "labelTextColor": "#24242B", "loopTextColor": "#24242B", "activationBkgColor": "#F1EFF9", "activationBorderColor": "#5C547E", "labelBackgroundColor": "#F8F9FB", "stateLabelColor": "#24242B", "compositeBackground": "#F8F9FB", "compositeTitleBackground": "#EFEFF1", "altBackground": "#EFEFF1", "stateBkg": "#EFEFF1", "transitionColor": "#8E8D98", "transitionLabelColor": "#24242B"}, "flowchart": {"nodeSpacing": 40, "rankSpacing": 48, "padding": 12, "wrappingWidth": 220, "curve": "basis"}}}%%
flowchart TB
  C["RustyNES Clients"] --> W["Cloudflare Worker<br/>(Limits on Every Route)"]
  W --> L["/signal<br/>netplay lobby"]
  W --> T["/turn-credentials<br/>TURN"]
  W --> RA["/ra/dorequest.php<br/>RA proxy (switched off)"]
  W --> SP["/spectate/(match)<br/>inputs only"]
  W --> CH["/challenge/...<br/>seeds, races, boards"]
  L ~~~ SP
  T ~~~ CH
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
  class W,L,T,RA,SP service
  class CH cartridge
```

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

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#F8F9FB", "primaryColor": "#EFEFF1", "primaryBorderColor": "#58575E", "primaryTextColor": "#24242B", "secondaryColor": "#F1EFF9", "secondaryBorderColor": "#5C547E", "tertiaryColor": "#FDF4DF", "tertiaryBorderColor": "#7E5D0F", "lineColor": "#8E8D98", "textColor": "#24242B", "edgeLabelBackground": "#F8F9FB", "clusterBkg": "#F8F9FB", "clusterBorder": "#58575E", "titleColor": "#24242B", "noteBkgColor": "#FDF4DF", "noteBorderColor": "#7E5D0F", "noteTextColor": "#24242B", "actorBkg": "#E6E4F0", "actorBorder": "#4F3C93", "actorTextColor": "#24242B", "actorLineColor": "#8E8D98", "signalColor": "#8E8D98", "signalTextColor": "#24242B", "labelBoxBkgColor": "#F1EFF9", "labelBoxBorderColor": "#5C547E", "labelTextColor": "#24242B", "loopTextColor": "#24242B", "activationBkgColor": "#F1EFF9", "activationBorderColor": "#5C547E", "labelBackgroundColor": "#F8F9FB", "stateLabelColor": "#24242B", "compositeBackground": "#F8F9FB", "compositeTitleBackground": "#EFEFF1", "altBackground": "#EFEFF1", "stateBkg": "#EFEFF1", "transitionColor": "#8E8D98", "transitionLabelColor": "#24242B"}, "flowchart": {"nodeSpacing": 40, "rankSpacing": 48, "padding": 12, "wrappingWidth": 220, "curve": "basis"}}}%%
flowchart TB
  subgraph PeerA["Peer A"]
    direction TB
    IA["Local Input"] --> RA1["RollbackSession<br/>(Snapshot Ring)"]
    RA1 --> EA["Nes"]
  end
  subgraph PeerB["Peer B"]
    direction TB
    IB["Local Input"] --> RB1["RollbackSession<br/>(Snapshot Ring)"]
    RB1 --> EB["Nes"]
  end
  RA1 <-- "UDP or WebRTC, authenticated" --> RB1
  RA1 -- "confirmed inputs" --> REL["Edge Spectate Relay"]
  REL -- "inputs only" --> V1["Viewer: replays locally"]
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
  class REL service
  style PeerA fill:#FBF4E4,stroke:#E3B341,color:#24242B
  style PeerB fill:#FBF4E4,stroke:#E3B341,color:#24242B
```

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

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#F8F9FB", "primaryColor": "#EFEFF1", "primaryBorderColor": "#58575E", "primaryTextColor": "#24242B", "secondaryColor": "#F1EFF9", "secondaryBorderColor": "#5C547E", "tertiaryColor": "#FDF4DF", "tertiaryBorderColor": "#7E5D0F", "lineColor": "#8E8D98", "textColor": "#24242B", "edgeLabelBackground": "#F8F9FB", "clusterBkg": "#F8F9FB", "clusterBorder": "#58575E", "titleColor": "#24242B", "noteBkgColor": "#FDF4DF", "noteBorderColor": "#7E5D0F", "noteTextColor": "#24242B", "actorBkg": "#E6E4F0", "actorBorder": "#4F3C93", "actorTextColor": "#24242B", "actorLineColor": "#8E8D98", "signalColor": "#8E8D98", "signalTextColor": "#24242B", "labelBoxBkgColor": "#F1EFF9", "labelBoxBorderColor": "#5C547E", "labelTextColor": "#24242B", "loopTextColor": "#24242B", "activationBkgColor": "#F1EFF9", "activationBorderColor": "#5C547E", "labelBackgroundColor": "#F8F9FB", "stateLabelColor": "#24242B", "compositeBackground": "#F8F9FB", "compositeTitleBackground": "#EFEFF1", "altBackground": "#EFEFF1", "stateBkg": "#EFEFF1", "transitionColor": "#8E8D98", "transitionLabelColor": "#24242B"}, "flowchart": {"nodeSpacing": 40, "rankSpacing": 48, "padding": 12, "wrappingWidth": 220, "curve": "basis"}}}%%
flowchart TB
  R["Root: power-on"] --> A["Branch 1: Any%"]
  A --> B["Branch 2: Skip Attempt"]
  A --> C["Branch 3: Safe Route"]
  B -. "diffbranches: first differing frame" .- C
  B -- "mergebranch: a range of frames" --> C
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
6 wrong epoch). What a report promises differs by cause
([`hazards.md`](hazards.md#what-a-report-guarantees)):

- **RAM and open bus:** a named read is shown to matter (the runs part with it
  changed and not without), but it need not be the first such read, nor enough
  alone. When no read can be located, the report says *not located* and names
  the place where the runs part instead.
- **Clock alignment:** the dependence is shown; the read named is the likeliest
  one, not a proven one, and when no read explains the difference the write is
  reported instead, marked so.

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#F8F9FB", "primaryColor": "#EFEFF1", "primaryBorderColor": "#58575E", "primaryTextColor": "#24242B", "secondaryColor": "#F1EFF9", "secondaryBorderColor": "#5C547E", "tertiaryColor": "#FDF4DF", "tertiaryBorderColor": "#7E5D0F", "lineColor": "#8E8D98", "textColor": "#24242B", "edgeLabelBackground": "#F8F9FB", "clusterBkg": "#F8F9FB", "clusterBorder": "#58575E", "titleColor": "#24242B", "noteBkgColor": "#FDF4DF", "noteBorderColor": "#7E5D0F", "noteTextColor": "#24242B", "actorBkg": "#E6E4F0", "actorBorder": "#4F3C93", "actorTextColor": "#24242B", "actorLineColor": "#8E8D98", "signalColor": "#8E8D98", "signalTextColor": "#24242B", "labelBoxBkgColor": "#F1EFF9", "labelBoxBorderColor": "#5C547E", "labelTextColor": "#24242B", "loopTextColor": "#24242B", "activationBkgColor": "#F1EFF9", "activationBorderColor": "#5C547E", "labelBackgroundColor": "#F8F9FB", "stateLabelColor": "#24242B", "compositeBackground": "#F8F9FB", "compositeTitleBackground": "#EFEFF1", "altBackground": "#EFEFF1", "stateBkg": "#EFEFF1", "transitionColor": "#8E8D98", "transitionLabelColor": "#24242B"}, "flowchart": {"nodeSpacing": 40, "rankSpacing": 48, "padding": 12, "wrappingWidth": 220, "curve": "basis"}}}%%
flowchart TB
  ROM["ROM, Optional Movie"] --> REF["Reference Run"]
  ROM --> V1["RAM Filled:<br/>$00, $FF, Seeds"]
  ROM --> V2["Open-Bus Bits<br/>Flipped"]
  ROM --> V3["Clock<br/>Alignments"]
  REF --> CMP{"Do the runs part?"}
  V1 --> CMP
  V2 --> CMP
  V3 --> CMP
  CMP -- no --> OK["No Dependence Found"]
  CMP -- yes --> LOC["Locate: change one read, re-run"]
  LOC --> REP["Report: address, PC, frame, cycle"]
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
  class V1,V2,V3 neutral
```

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

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#F8F9FB", "primaryColor": "#EFEFF1", "primaryBorderColor": "#58575E", "primaryTextColor": "#24242B", "secondaryColor": "#F1EFF9", "secondaryBorderColor": "#5C547E", "tertiaryColor": "#FDF4DF", "tertiaryBorderColor": "#7E5D0F", "lineColor": "#8E8D98", "textColor": "#24242B", "edgeLabelBackground": "#F8F9FB", "clusterBkg": "#F8F9FB", "clusterBorder": "#58575E", "titleColor": "#24242B", "noteBkgColor": "#FDF4DF", "noteBorderColor": "#7E5D0F", "noteTextColor": "#24242B", "actorBkg": "#E6E4F0", "actorBorder": "#4F3C93", "actorTextColor": "#24242B", "actorLineColor": "#8E8D98", "signalColor": "#8E8D98", "signalTextColor": "#24242B", "labelBoxBkgColor": "#F1EFF9", "labelBoxBorderColor": "#5C547E", "labelTextColor": "#24242B", "loopTextColor": "#24242B", "activationBkgColor": "#F1EFF9", "activationBorderColor": "#5C547E", "labelBackgroundColor": "#F8F9FB", "stateLabelColor": "#24242B", "compositeBackground": "#F8F9FB", "compositeTitleBackground": "#EFEFF1", "altBackground": "#EFEFF1", "stateBkg": "#EFEFF1", "transitionColor": "#8E8D98", "transitionLabelColor": "#24242B"}, "flowchart": {"nodeSpacing": 40, "rankSpacing": 48, "padding": 12, "wrappingWidth": 220, "curve": "basis"}}}%%
flowchart TB
  S["Snapshot at Frame N"] --> A["Run A: as is"]
  S --> B["Run B: One Thing Changed"]
  A --> H{"Frame hashes equal?"}
  B --> H
  H -- "differ at frame M" --> P["Lens: which pixel"]
  P --> PP["Pixel Provenance: Which Write"]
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
  class P,PP ppu
```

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

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#F8F9FB", "primaryColor": "#EFEFF1", "primaryBorderColor": "#58575E", "primaryTextColor": "#24242B", "secondaryColor": "#F1EFF9", "secondaryBorderColor": "#5C547E", "tertiaryColor": "#FDF4DF", "tertiaryBorderColor": "#7E5D0F", "lineColor": "#8E8D98", "textColor": "#24242B", "edgeLabelBackground": "#F8F9FB", "clusterBkg": "#F8F9FB", "clusterBorder": "#58575E", "titleColor": "#24242B", "noteBkgColor": "#FDF4DF", "noteBorderColor": "#7E5D0F", "noteTextColor": "#24242B", "actorBkg": "#E6E4F0", "actorBorder": "#4F3C93", "actorTextColor": "#24242B", "actorLineColor": "#8E8D98", "signalColor": "#8E8D98", "signalTextColor": "#24242B", "labelBoxBkgColor": "#F1EFF9", "labelBoxBorderColor": "#5C547E", "labelTextColor": "#24242B", "loopTextColor": "#24242B", "activationBkgColor": "#F1EFF9", "activationBorderColor": "#5C547E", "labelBackgroundColor": "#F8F9FB", "stateLabelColor": "#24242B", "compositeBackground": "#F8F9FB", "compositeTitleBackground": "#EFEFF1", "altBackground": "#EFEFF1", "stateBkg": "#EFEFF1", "transitionColor": "#8E8D98", "transitionLabelColor": "#24242B"}, "flowchart": {"nodeSpacing": 40, "rankSpacing": 48, "padding": 12, "wrappingWidth": 220, "curve": "basis"}}}%%
flowchart TB
  AI["MCP client:<br/>an agent or a test script"] -- "stdio" --> MCP["rustynes-mcp"]
  ED["Editor:<br/>any DAP client"] -- "DAP" --> DAP["rustynes-dap"]
  GDB["gdb or lldb"] -- "GDB RSP, loopback" --> DAP
  DBG["cc65 .dbg or<br/>llvm-mos DWARF"] --> DAP
  MCP --> CORE["rustynes-core: headless Nes<br/>rustynes-script: Lua 5.4"]
  DAP --> CORE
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
  class CORE bus
```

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

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#F8F9FB", "primaryColor": "#EFEFF1", "primaryBorderColor": "#58575E", "primaryTextColor": "#24242B", "secondaryColor": "#F1EFF9", "secondaryBorderColor": "#5C547E", "tertiaryColor": "#FDF4DF", "tertiaryBorderColor": "#7E5D0F", "lineColor": "#8E8D98", "textColor": "#24242B", "edgeLabelBackground": "#F8F9FB", "clusterBkg": "#F8F9FB", "clusterBorder": "#58575E", "titleColor": "#24242B", "noteBkgColor": "#FDF4DF", "noteBorderColor": "#7E5D0F", "noteTextColor": "#24242B", "actorBkg": "#E6E4F0", "actorBorder": "#4F3C93", "actorTextColor": "#24242B", "actorLineColor": "#8E8D98", "signalColor": "#8E8D98", "signalTextColor": "#24242B", "labelBoxBkgColor": "#F1EFF9", "labelBoxBorderColor": "#5C547E", "labelTextColor": "#24242B", "loopTextColor": "#24242B", "activationBkgColor": "#F1EFF9", "activationBorderColor": "#5C547E", "labelBackgroundColor": "#F8F9FB", "stateLabelColor": "#24242B", "compositeBackground": "#F8F9FB", "compositeTitleBackground": "#EFEFF1", "altBackground": "#EFEFF1", "stateBkg": "#EFEFF1", "transitionColor": "#8E8D98", "transitionLabelColor": "#24242B"}, "flowchart": {"nodeSpacing": 40, "rankSpacing": 48, "padding": 12, "wrappingWidth": 220, "curve": "basis"}}}%%
flowchart TB
  PIN["Pinned RustyNES Commit"] --> EXP["nes_golden_export"]
  EXP --> G["Goldens: bus per cycle, PPU fetches, frames, APU levels"]
  RTL["SystemVerilog Core"] --> VER["Verilator Testbench"]
  VER --> T["Same Formats from the RTL"]
  G --> D{"Byte-equal?"}
  T --> D
  D -- yes --> NEXT["Next Rung"]
  D -- no --> FIX["Locate and Fix"]
  MUT["Mutant RTL"] --> CHK{"Gate goes red?"}
  CHK -- "caught" --> TRUST["Gate Trusted"]
  CHK -- "not caught" --> STIM["Gate or Stimulus Too Weak"]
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
  class RTL,T,MUT mister
  style G fill:#EFE0E2,stroke:#8E1F2F,stroke-width:1.5px,color:#24242B
```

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

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#F8F9FB", "primaryColor": "#EFEFF1", "primaryBorderColor": "#58575E", "primaryTextColor": "#24242B", "secondaryColor": "#F1EFF9", "secondaryBorderColor": "#5C547E", "tertiaryColor": "#FDF4DF", "tertiaryBorderColor": "#7E5D0F", "lineColor": "#8E8D98", "textColor": "#24242B", "edgeLabelBackground": "#F8F9FB", "clusterBkg": "#F8F9FB", "clusterBorder": "#58575E", "titleColor": "#24242B", "noteBkgColor": "#FDF4DF", "noteBorderColor": "#7E5D0F", "noteTextColor": "#24242B", "actorBkg": "#E6E4F0", "actorBorder": "#4F3C93", "actorTextColor": "#24242B", "actorLineColor": "#8E8D98", "signalColor": "#8E8D98", "signalTextColor": "#24242B", "labelBoxBkgColor": "#F1EFF9", "labelBoxBorderColor": "#5C547E", "labelTextColor": "#24242B", "loopTextColor": "#24242B", "activationBkgColor": "#F1EFF9", "activationBorderColor": "#5C547E", "labelBackgroundColor": "#F8F9FB", "stateLabelColor": "#24242B", "compositeBackground": "#F8F9FB", "compositeTitleBackground": "#EFEFF1", "altBackground": "#EFEFF1", "stateBkg": "#EFEFF1", "transitionColor": "#8E8D98", "transitionLabelColor": "#24242B"}, "flowchart": {"nodeSpacing": 40, "rankSpacing": 48, "padding": 12, "wrappingWidth": 220, "curve": "basis"}}}%%
flowchart TB
  PR["Pull Request"] --> GATES
  subgraph GATES["Gates"]
    direction TB
    subgraph ROW1[" "]
      direction LR
      G1["Fmt, Clippy -D Warnings per Feature Set"] ~~~ G2["Unit, Integration and Test-ROM Battery"] ~~~ G3["Rustdoc -D Warnings, Markdownlint"]
    end
    subgraph ROW2[" "]
      direction LR
      G4["no_std build for thumbv7em"] ~~~ G5["Provenance Audits, REUSE, Cargo-Deny"] ~~~ G6["Bot Reviews"]
    end
    ROW1 ~~~ ROW2
  end
  GATES --> M["Merge"]
  M --> TAG["Tag"]
  TAG --> REL["Release: binaries, docs site, web build"]
  REL --> SIB["Sibling: re-pin, VERIFY=1, ladders, bitstreams"]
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
  class REL release
  class SIB mister
```

A frame, a sample or a bus cycle that moves against the last release raises the
emulation epoch in the same change, so recordings are refused rather than played
back wrongly.

## How the figures were made

All figures are in `docs/images/modern-features/`, each with its source beside it.

| Figure | Made with |
| --- | --- |
| Mermaid diagrams on this page | Written by hand; each block rendered with `mmdc` (mermaid-cli) in a light and a dark theme and looked at before commit |
| `crates-light.svg`, `crates-dark.svg` | Graphviz: `python3 ../render_graphs.py` (`dot -Tsvg crates.dot`, then the palette's dark mapping); the edges come from `cargo metadata --no-deps` at v3.8.0 |
| `mapper-families`, `accuracycoin-catalog`, `race-frame-cost` (each `-light.svg` and `-dark.svg`) | `python3 plots.py` (matplotlib), both versions from the one drawing; the numbers are copied from `STATUS.md`, the AccuracyCoin test and `ghost-racing.md`, and the script names each source |
| `ghost-race-concept.svg` | Drawn as SVG by the `agy` CLI from a text description only: invented shapes, no game art, no logos. A concept, not a screenshot |
| `ghost-blueprint.png`, `hosted-blueprint.png`, `cosim-blueprint.png` | Drawn as SVG by the `agy` CLI from a fact sheet written from the code and docs, every label checked against it; rendered to PNG here. Sources and fact sheets in `src/` |
