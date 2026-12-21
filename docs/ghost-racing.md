# Ghost racing and same-seed challenges

Race a recorded run: it plays beside yours, translucent, frame for frame. Added
in v3.8.0 (`T-GHOST-RACE`); the design is
[ADR 0053](adr/0053-a-ghost-is-checked-not-refused.md) and the code is
`crates/rustynes-frontend/src/race/`.

Everything on this page works with no network, except the section
[Online challenges](#online-challenges).

## Where it works

| Build | Local racing | Online challenges |
| --- | --- | --- |
| Desktop (Windows, macOS, Linux) | Yes, cartridge games | Yes, once turned on |
| Desktop without the `race-online` feature | Yes | No |
| Browser (wasm32) | No | No |
| Android, iOS, libretro | No | No |

FDS disks, NSF music and Vs. DualSystem cabinets cannot be raced. Every controller and
expansion device is recorded and replayed with the run. The one thing that is not is
what is on a Data Recorder's tape, so a run that plays a tape is refused.

## Racing

**Tools, Ghost Race** has the common commands; **Ghost Race Window** has all of
them.

| Command | What it does |
| --- | --- |
| Record a Run | Restarts the game from power-on and records. This is the first run |
| Race Personal Best | Restarts from power-on and races the best run kept for that start and the ghost map's goal. During a challenge it leaves the challenge; a run of the challenge is under **Kept runs** |
| Race a Movie File... | Races a `.rnm` of this game recorded with v3.7.4 or later: yours, or one someone gave you |
| Restart Race | Starts the same race again |
| Turn Ghost Off | Hides the ghost; your run goes on |
| End Run | Ends your run and keeps it as the last run |
| Race last run, Save last run..., Keep last run | In the window |

A race is an ordinary recording, so it refuses what a recording refuses: loading
a state, Reset, RAM cheats and debugger writes. It also turns off run-ahead and
rewind until it ends. RetroAchievements hardcore does not allow ghosts.

With a goal (from a ghost map or a challenge) a run ends on the frame the goal is
reached and its time is its length. Without one, you end it yourself. A kept run
is raced to the goal it was made with, or to none if it had none; only a bare
`.rnm` takes the map's.

Recording a video during a race records the ghost too. The composite NTSC filters
and HD packs draw from the console's own picture data, so the ghost does not
appear under them.

A run, from recording to racing it:

```mermaid
%%{init: {"theme": "base", "themeVariables": {"background": "#F8F9FB", "primaryColor": "#EFEFF1", "primaryBorderColor": "#58575E", "primaryTextColor": "#24242B", "secondaryColor": "#F1EFF9", "secondaryBorderColor": "#5C547E", "tertiaryColor": "#FDF4DF", "tertiaryBorderColor": "#7E5D0F", "lineColor": "#8E8D98", "textColor": "#24242B", "edgeLabelBackground": "#F8F9FB", "clusterBkg": "#F8F9FB", "clusterBorder": "#58575E", "titleColor": "#24242B", "noteBkgColor": "#FDF4DF", "noteBorderColor": "#7E5D0F", "noteTextColor": "#24242B", "actorBkg": "#E6E4F0", "actorBorder": "#4F3C93", "actorTextColor": "#24242B", "actorLineColor": "#8E8D98", "signalColor": "#8E8D98", "signalTextColor": "#24242B", "labelBoxBkgColor": "#F1EFF9", "labelBoxBorderColor": "#5C547E", "labelTextColor": "#24242B", "loopTextColor": "#24242B", "activationBkgColor": "#F1EFF9", "activationBorderColor": "#5C547E", "labelBackgroundColor": "#F8F9FB", "stateLabelColor": "#24242B", "compositeBackground": "#F8F9FB", "compositeTitleBackground": "#EFEFF1", "altBackground": "#EFEFF1", "stateBkg": "#EFEFF1", "transitionColor": "#8E8D98", "transitionLabelColor": "#24242B"}, "flowchart": {"nodeSpacing": 40, "rankSpacing": 48, "padding": 12, "wrappingWidth": 400, "curve": "basis"}}}%%
flowchart TB
  subgraph REC["Record"]
    direction TB
    R["Record a Run (From Power-On)"]
    R -- "goal reached" --> K1["Kept if among the five fastest"]
    R -- "End Run" --> K2["Kept if you press Keep last run"]
    K1 --> F[("races/&lt;ROM hash&gt;/<br/>run + record")]
    K2 --> F
  end
  subgraph RACE["Race"]
    direction TB
    P["Race Personal Best"] --> G["Ghost Drawn Beside Your Run"]
    M["Race a Movie File...<br/>(.rnm, v3.7.4 on)"] --> G
    G -- "RAM hash checked<br/>every 30 frames" --> C["Match: the race goes on"]
    G -- "after an update,<br/>no match" --> S["Ghost stops before a wrong<br/>frame; its time stays listed"]
  end
  F --> P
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

How the two consoles are built, and how the online half works, is drawn in [modern-features.md](modern-features.md#ghost-racing). Source of this figure: the sections below and `crates/rustynes-frontend/src/race/`.

### Personal bests

A finished run with a goal is kept automatically when it is among the five
fastest for its start, goal and emulation epoch. A run with no goal is kept when
you press **Keep last run** (the five newest). They are in
`<data directory>/races/<ROM hash>/`.

- At most 64 different starts and goals are kept per game and epoch. Past that a
  new one is refused; nothing is deleted to make room.
- Only files RustyNES put there itself are ever written over or deleted: a run when
  five better or newer ones are kept, and the oldest of more than 30 downloaded
  challenges. It knows them by the first line of the `.race.toml` or challenge file,
  a digest of the file's name and contents. A file you saved, copied, linked or changed
  is yours, whatever you call it. If yours is where one has to go, the new one is not
  kept, and the message names the file in the way.

### After an update

RustyNES's *emulation epoch* rises whenever a frame, a sample or a bus cycle
changes. Movie playback then refuses older recordings
([ADR 0045](adr/0045-a-core-timing-epoch-guards-movies-and-netplay.md)). Ghosts
do not: a ghost cannot affect your run, so it is raced and checked instead.

- A kept or saved run has a **run record** beside it (`<name>.race.toml`): its
  time, its version, and a hash of the game's RAM every 30 frames. The ghost is
  drawn only while the hashes match. If one does not, the ghost stops before any
  wrong frame is shown, and you are told that the recording no longer plays back
  exactly on this version.
- Its time stays listed, with the version that made it. It is never deleted or
  replaced for being old.
- A `.rnm` from another epoch with no record can be raced after a notice that
  nothing can check it.
- A `.rnm` from v3.7.4 or later can be a ghost. One from v3.7.3 or earlier is
  refused with the reason: its file format leaves out part of what the console was
  set to. The time of a kept run stays listed all the same.

To give someone a run, use **Save last run...** and send both files.

### What ends a race

| While you race | What happens |
| --- | --- |
| You try to play or import a movie, branch, or open netplay or TAStudio | It is greyed out or refused, and the race goes on. End the run first |
| You start another race, or restart this one | The unfinished run is dropped. If the new one cannot start, this one goes on |
| You reach the goal or the limit, choose **End Run**, or hardcore mode comes on | The run is kept as the last run; one that reached its goal is also kept as a best time if it is one |
| The game is reset, power-cycled or put in another state (the menus have these off while you race), it crashes, or a breakpoint stops inside a frame | The run is kept as the last run up to its last checkpoint, at most 29 frames earlier |
| You stop the recording from the Movie menu | It is yours to save as a movie |
| You load a game, reload this one, or close it | The unfinished recording is offered for saving as a movie. A run that had finished is still kept |
| You quit | A run that had finished is still kept |

Your own settings are back as soon as the race is over. Before a race starts your
game's save is written, and the race never touches the file; if the save cannot be
written, the race does not start. The game then goes on from the race's save
memory, so nothing more is saved until you load the game again, which brings your
own save back. The status bar says **Saving is off: load the game again** for as
long as that is so. A movie recording or playback, and
TAStudio, do the same.

### What it costs

A ghost is a second console, so a race takes about twice the processor time of plain
play: about 4.4 ms a frame alone and 9.2 ms with a ghost, of the 16.6 ms there are
(release build, Core i9-10850K, other work running on the machine). A computer that
needs more than 8 ms for a plain frame cannot race at full speed; **Turn ghost off**
gives the speed back.

Before a race the screen dims for a quarter of a second (**Get ready**). The ghost
runs its first 30 frames then, up to its first checkpoint. That takes 100 to 135 ms of
work, which froze the picture when it was done at once; now no frame of it costs more
than a frame of the race.

## Ghost maps

Nothing in the console says which sprites are the player. A **ghost map** does.
Without one, every sprite of the ghost is drawn at its own screen position, which
suits a game that does not scroll.

Put a map at `<data directory>/ghost-maps/<ROM hash>.toml` to have it found
automatically, or load one for the session with **Load map...**. This is the map
for the test game `tests/roms/ghost/ghost_demo.nes`:

```toml
format = 1
rom_sha256 = "f235ccf63dc3be5ca1ee45625facee14a7da2f3ff1664b4b57be246f90861b33"
name = "Ghost demo"
ram_delay = 1
scene = [0x0016]

[sprites]
slots = [4, 5, 6, 7]

[camera]
x = [0x0013, 0x0014]

[run]
goal = "0xH0015=1"
limit_frames = 3600
```

| Key | Meaning |
| --- | --- |
| `format` | Always 1 |
| `rom_sha256` | The ROM's identity: SHA-256 of the `.nes` file after its 16-byte header |
| `name` | Optional label, up to 64 characters |
| `sprites.slots` | The player's OAM slots, 0 to 63 |
| `sprites.first_slot` or `first_offset`, with `count` | For a game that moves its sprites around OAM: the RAM byte holding the first slot (or its byte offset, slot times 4), and how many |
| `camera.x`, `camera.y` | Optional. The camera position in RAM: `[low]` or `[low, high]`. The ghost is moved by the difference between the two runs' cameras |
| `scene` | Optional. Up to 8 RAM bytes (a room, a level). The ghost is drawn only while all of them are equal in both runs |
| `ram_delay` | 0 (default) or 1. Use 1 if the ghost lags or leads by a frame while scrolling: the game finishes its logic inside vertical blank, so its RAM already describes the next frame |
| `run.goal` | Optional. The finish, in the speedrun timer's condition grammar (`crates/rustynes-core/src/speedrun.rs`, the subset of the RetroAchievements syntax it lists) |
| `run.limit_frames` | Optional. The longest run, 1 to 216,000 frames |

Addresses must be work RAM (`0x0000` to `0x07ff`) or cartridge RAM (`0x6000` to
`0x7fff`). A map is validated whole before it is used, can only choose what is
read, and is refused with the reason if anything in it is wrong. A map is at most
16 KiB.

## Same-seed challenges

A challenge is a start two people can both begin from, with an optional goal and a
limit. On one version of RustyNES, everyone who runs it starts from the same
machine state, byte for byte, whatever their settings.

- **Start from seed**: power-on, with the RAM a real console leaves undefined
  filled from a 64-bit seed. Leave the seed empty for a random one.
- **Start from here**: where the game is now. If the game has been recorded since
  power-on (a race, or a movie) and the recording is 1 to 36,000 frames long (ten
  minutes), the challenge holds that recording and rebuilds the start by replaying
  it. Otherwise, after a longer recording too, it holds a save state. A movie you
  were recording ends when the challenge starts, and is offered for saving first.
- **Save challenge...** and **Open challenge...** exchange it as a file
  (`.rnchallenge`).

Prefer a seed for a challenge that should outlive an update. A recorded start is
replayed and checked, and refused if this version does not arrive at the same
state. A save state may not load on another version at all. Either way the refusal
gives the reason.

A challenge made from here contains the recorded input or the save state, never
the ROM file.

## Online challenges

Off until you turn it on in the Ghost Race window. It needs a build or
configuration that knows a hosted service (`[netplay] hosted_base_url`).

- **Today's challenge** gives everyone the same seed for a UTC day. It needs the
  service to fetch; once fetched it is kept (the last 30) and can be run offline.
- **Create a race** gives an id to pass on; **Join** takes one. It is open for
  seven days.
- **Show results** lists up to 50 runs for that challenge, game, goal and limit,
  fastest first. One network holds at most three places, so nobody can fill a board
  with invented times. Every time is marked **unverified** until you check it.
- **Send my last run** sends your run under the display name you chose.

### What is checked, and what is not

| | |
| --- | --- |
| The service | Checks that a file has the shape of a run of that ROM, epoch and length. It has no ROM and **cannot replay a run**, so every time it lists is a claim |
| **Check** and **Race** | Download the run and replay it on your own ROM. "Checked" means the input reaches the goal in exactly that time |
| Your own run | Is checked the same way before it is sent, and against the seed the service has for that challenge. A run with more than 32 KiB of input beyond the controllers (a light gun's aim, for one) is too large to send |
| Never checked | Whether a person played it. A tool-assisted run passes |
| Never checked | Who sent it. A display name is whatever its sender typed |

A result can be sent and checked only on the emulation epoch the challenge was
made under.

What the service receives and keeps is in
[`PRIVACY.md`](https://github.com/doublegate/RustyNES/blob/main/PRIVACY.md); its
limits and kill switch are in
[`services/hosted/README.md`](https://github.com/doublegate/RustyNES/blob/main/services/hosted/README.md).
If it is off or unreachable the window says so, and local racing is unaffected.
