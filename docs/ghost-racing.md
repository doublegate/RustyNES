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
| Find my character | Looks for the character you play, for a game with no ghost map ([below](#find-my-character)) |
| That's not me | Hides a ghost that is somebody else, and takes back the answer it was drawn from. Your run goes on |
| End Run | Ends your run and keeps it as the last run |
| Race last run, Save last run..., Keep last run | In the window |

Two keys do the same from the game (since v3.8.2, and yours to change in **Settings,
Input**): `[` restarts the race and `]` turns the ghost off. `[` works while the race
runs and right after it, until you reset the game or load something: from then on the
game is yours again, and a key hit by mistake does not throw it away. If your settings
already use one of the two for something else, it stays that, and the race has no key
until you give it one. That holds between the two as well: give one of them the other's key
and the other has none. The settings say what has the key instead.

While a race runs, its time is shown at the top right, and **Get ready** before it. The
window has a switch for it, and the strength (10 to 100 percent) and a tint for the
ghost; all of them take effect at once and are kept. The time is drawn over the window
and is not in a recorded video.

A race is an ordinary recording, so it refuses what a recording refuses: loading
a state, Reset, RAM cheats and debugger writes. It also turns off run-ahead and
rewind until it ends. RetroAchievements hardcore, which is on only for a player who
is logged in, does not allow ghosts, nor looking for your character for one.

With a goal (from a ghost map or a challenge) a run ends on the frame the goal is
reached and its time is its length. Without one, you end it yourself. A kept run
is raced to the goal it was made with, or to none if it had none; only a bare
`.rnm` takes the map's. The run of a challenge is raced in that challenge again, to its
limit, and the new run counts for it and can be sent (since v3.8.2, for runs made since).

The ghost has the colours of the palette you have chosen. Recording a video during a
race records it too. The Bisqwit NTSC filter, shaders that read the console's colour
numbers, and HD packs draw from the console's own picture data, so the ghost does not
appear under them. Since v3.8.2 the window, the
clock and the message at the start say so.

A run, from recording to racing it:

<!-- Diagram source: images/ghost-racing/racing.mmd (both versions: python3 docs/images/render_mermaid.py) -->
<picture><source media="(prefers-color-scheme: dark)" srcset="images/ghost-racing/racing-dark.svg"><img src="images/ghost-racing/racing-light.svg" alt="Ghost racing. Record: record a run from power-on; a run that reaches the goal is kept if it is among the five fastest, one ended with End Run is kept if you press Keep last run; both go to races/&lt;ROM hash&gt;/ as a run and its record. Race: race your personal best, or a movie file (.rnm, from v3.7.4), and the ghost is drawn beside your run; its RAM hash is checked every 30 frames: a match lets the race go on, and after an update with no match the ghost stops before a wrong frame and its time stays listed"></picture>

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
- Two copies of RustyNES open at once keep their runs one after the other (since
  v3.8.2; a file `.lock` in `races/` sees to it). A finished run of the second is tried
  again for two seconds, twenty times a second; what you asked for by a button says that you should try again.
- **Race Personal Best** passes over a run that cannot be raced here, such as one that
  plays a tape, and takes the next best. The time of the first stays listed.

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
- v3.8.2 reads two kinds of cartridge differently, and a ghost of one from before
  names another board and is refused: a game with a serial EEPROM (mappers 16, 157
  and 159) whose file does not say that it saves, and the one mapper 206 game with
  four screens, from a file that does not say so.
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
memory, so nothing more is saved until you use Power Cycle (since v3.8.2) or load the
game again, which brings your own save back. The status bar says **Saving is off: load the game again** for as
long as that is so. A movie recording or playback, and
TAStudio, do the same.

### What it costs

A ghost is a second console. Since v3.8.2 it runs on a thread of its own, a little ahead
of the race, so the game itself costs what it costs in plain play and a second processor
core does the rest ([ADR 0056](adr/0056-a-ghost-runs-on-its-own-thread.md)). Until then
both ran on one thread, and a race cost twice as much as plain play.

**Your run never waits for the ghost.** If this computer cannot make the ghost's frames in
time, the ghost is hidden and the window says so; the race goes on at full speed, and the
ghost is back, at the right place, when it has caught up. Your run and your time are not
affected. **Turn ghost off** stops the second console.

Before a race the screen dims for a moment (**Get ready**), until the ghost's first frames
are made: about a sixth of a second, up to the first checkpoint, and two seconds at most.

If a race is slow on your computer, **Logging** in the Performance window writes down why, a line
a second: since v3.8.2 with what the ghost, the race and its window cost, and how often
the ghost was late ([the columns](performance.md#v382-s11-the-race-in-the-performance-log)).

## Ghost maps

Nothing in the console says which sprites are the player. A **ghost map** does: one
RustyNES makes with you ([Find my character](#find-my-character),
[Mark my character](#mark-my-character)), or one written by hand
([the format](#writing-a-map)).
Without one the ghost is not drawn ([ADR 0057](adr/0057-an-unknown-player-is-not-drawn.md));
the race, its clock and its result are the same. **Show its whole screen** draws
every sprite of it at its own screen position, enemies too, which suits only a game
that does not scroll. Until v3.8.2 that was what a game without a map showed.

### Find my character

Added in v3.8.2 ([ADR 0058](adr/0058-the-player-says-which-character-is-theirs.md)).
For a game with no ghost map, press **Find my character** in the Ghost Race window.

1. RustyNES searches a recording of the game: the ghost's, else your last run, else the
   best kept one; one shorter than five seconds only if there is no other. If there is
   none, record a run first. It takes a minute or two, shows
   how far it is, and can be cancelled. You can go on playing or racing; the search
   touches neither your game nor the recording.
2. It shows four frames of the recording with a character outlined and asks **Is this
   you?**
   - **Yes, that's me** saves the answer. Start a race to see your ghost; one under way goes on
     without. If
     another part of the game was found too, a map screen or a vehicle, you are asked
     about that next; **Done** stops there.
   - **No, show another** goes to the next one found. After the last, the ghost stays
     hidden.
   - **Cancel** leaves everything as it was.
3. The answer is kept for the game, so you are asked once.

Nothing is drawn or saved before you say yes.

**If the ghost is somebody else**, press **That's not me**, in the window or under
**Tools, Ghost Race**, during the race or after it. The ghost is gone at once, the saved answer is
removed, and you can look again; it is there too when you have loaded a map of your own
since, and stays there if the answer could not be removed; what you took back is not suggested again until the game is
closed. Your run, its time and its recording are not affected. If another window of
RustyNES has saved a newer answer for the game in the meantime, that one stays.

**Look for another character** searches again and adds to the answer: for a second
character you play, or a part of the game that was not in the first recording.

The answer is a ghost map at `<data directory>/ghost-maps/<ROM hash>.toml`, whose first
line says that RustyNES keeps it. A map you put there yourself is never written over or
removed, and with one, or with one loaded with **Load map...**, nothing is searched. If
you change RustyNES's file it is yours from then on.

If nobody is found, or only others, [mark your character yourself](#mark-my-character).

#### What it can and cannot find

**It only suggests, because it is not good enough to decide.** The detector was frozen and
tried once on 40 games it had not been made with. To be used without asking it had to find the player in
25 of them and never mark anything else. It found 16 to 18, and in one game it marked a
word on the screen in one frame. The test failed; that is why you are asked.

So in many games you will see one of these:

- **"Your character was not found in this recording."** It marked somebody in 27 of those 40 games, and
  nobody in the other 13. The game then has no ghost picture, as before v3.8.2; its races, times and
  results work all the same. A longer recording, with walking in all directions, can help.
- **An enemy or an opponent in the pictures.** What follows you goes where you go, and
  looks the same to the search. Say no.
- **A ghost that comes and goes.** A frame in which the answer does not hold shows no
  ghost: while the player blinks or is off the screen, in a scene the recording did not have, and
  wherever the two runs cannot be seen to be in one place ([the camera](#the-camera-of-a-map-that-names-none)).
- **A right answer that goes wrong later.** An answer learnt from one recording was tried
  on another recording of the same game, for 48 games. It agreed with a fresh search in
  all but 1.2% of the frames, and those were in two games: in one both marked the same
  character, in the other it was the fresh search that marked an opponent. That is no
  promise for your game. **That's not me** is there for it.

It looks for a character steered with the directions and A of the first controller, whose
place is in the console's own 2 KB of RAM. A crosshair, a paddle, player two or a
place kept in cartridge RAM is not found. It looks at one minute of the recording at
most (after the first 15 seconds of a long one, which are menus) and needs five
seconds at least.

To measure it on your own games: [`scripts/race/README.md`](https://github.com/doublegate/RustyNES/blob/main/scripts/race/README.md).

### Mark my character

Added in v3.8.2 ([ADR 0059](adr/0059-the-player-points-at-their-character.md)). For a game in
which **Find my character** finds nobody, or somebody else: you point at yourself.

1. Record a run and end it, or keep one. It should be of play and not of menus: go in
   all directions, and through more than one screen.
2. Press **Mark my character** in the Ghost Race window, or under **Tools, Ghost Race**. The
   recording is played in the background, which takes some seconds; you can go on playing.
3. A frame of it is shown. **Click the middle of your character.** Then the next frame is
   shown, in which it is somewhere else. Four clicks are asked for, or three if the
   recording has no more frames to show. A few pixels beside do not matter. A larger window shows a larger frame.
   - **I am not on this frame**: a menu, or your character is hidden. No ghost will be drawn
     in a frame like it.
   - **Skip this frame**: you cannot tell. Another one is shown.
   - **Back** takes your last answer back.
   - **Cancel** leaves everything as it was, at any step.
4. RustyNES works out what in the game's memory goes with all your answers. It may ask
   about one more frame, if they fit more than one thing, or about a frame again whose click
   does not go with the others.
5. Four frames are shown with what the ghost would show outlined, and in how much of the
   recording it would be there. **Keep for this game** saves it; **No, mark another
   frame** goes on with one more click. Then start a race.

With the keyboard: Tab to the frame, move the cross with the arrow keys (with Shift by one
pixel), and press Enter or the space bar.

What is kept is the same kind of answer as that of **Find my character**, so **That's not me** takes
it back. If you had given an answer for the game before and the new one contradicts it, the
new one takes its place; the window says so before you keep it. If the two go together, both
are kept, and the four frames show both. A map holds eight places at most; when it is full you
are told, and it stays as it is. If you have a map of your own
for the game, nobody is marked: press **Remove map** first, which keeps the file under
another name.

#### What marking can and cannot do

- **Your character has to be made of sprites.** If you click where there is none, you are
  told so.
- **"Nothing in this game goes with all your clicks"** means that no byte of the console's
  own 2 KB of RAM holds its place in a form RustyNES reads, that you marked two different things
  (yourself and your vehicle), or that a click was on somebody else. Nothing is kept then.
- **It does not know about scenes.** From a few frames nothing can tell which byte says
  "this is a cutscene" or "the player is hidden", so no such byte is looked for. The ghost is
  hidden where your character's sprites are not at the place the memory says, and where the
  two runs' backgrounds do not agree. But if a cutscene or a menu shows the character's sprites at
  that place, the ghost shows them too; and a second player who takes the first
  one's place in memory can be taken for you. A map written by hand can say
  more (`scene`, `hidden_when`).
- **Mark one character.** For another part of the game, a vehicle or a map screen, mark
  again after keeping the first: it is added.

How it did, on recordings of games made by a program that presses buttons at random:

| Tried on | Found | Nothing fits | Somebody else |
| --- | --- | --- | --- |
| 35 recordings the program was made with | 99 of 105 | 6 | 0 |
| 27 recordings it was not made with | 75 of 81 | 6 | 0 |
| 36 recordings of other play in the first games | 105 of 108 | 3 | 0 |
| 8 games, clicked by eye | 6 | 2 | 0 |
| 5 other games, clicked by eye | 2 | 3 | 0 |

In the first three rows the clicks were made by a program, a few pixels beside the character
that **Find my character** marks, three times for each recording. In 5 of the 279 that were found
the rule draws less of the character than the search does, or is there in more frames. They say whether clicks lead to
the right rule, and nothing about people. The last two rows are games in which **Find my
character** found nobody and a character is in more than a few of the frames; there the clicks were made by eye, by the AI
that wrote this, from pictures of the recording. In the 8 games that were
found, 197 frames with the character in them were looked at, and the outline was on it in all
of them; in one frame without it, it was on the second player. After the eight games had been tried
once (five found, one of them in few frames), the program was changed for what was seen in two of them, so
that row is no test; the five games below it were not used for any change. No
person has tried it on these games.

### Writing a map

Put a map at `<data directory>/ghost-maps/<ROM hash>.toml` to have it found
automatically, or load one for the session with **Load map...**. A ghost that is racing
already is drawn by the map its race began with, and the window says so (since v3.8.2):
restart the race to use the new one. **Keep for this game** installs a loaded map there,
unless the game has one already, and **Remove map** stops using it: one loaded for the
session is forgotten, an installed one is renamed to `<ROM hash>.removed-1.toml` beside
its place and not deleted. The window shows the ROM's hash, with a button that copies
it. This is the map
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
| `format` | 1, or 2 for a map with `[[player]]` or with the camera found by RustyNES |
| `rom_sha256` | The ROM's identity: SHA-256 of the `.nes` file after its 16-byte header |
| `name` | Optional label, up to 64 characters |
| `sprites.slots` | The player's OAM slots, 0 to 63 |
| `sprites.first_slot` or `first_offset`, with `count` | For a game that moves its sprites around OAM: the RAM byte holding the first slot (or its byte offset, slot times 4), and how many |
| `camera.x`, `camera.y` | Optional. The camera position in RAM: `[low]` or `[low, high]`. The ghost is moved by the difference between the two runs' cameras |
| `scene` | Optional. Up to 8 RAM bytes (a room, a level). The ghost is drawn only while all of them are equal in both runs |
| `ram_delay` | 0 (default) or 1. Use 1 if the ghost lags or leads by a frame while scrolling: the game finishes its logic inside vertical blank, so its RAM already describes the next frame |
| `run.goal` | Optional. The finish, in the speedrun timer's condition grammar (`crates/rustynes-core/src/speedrun.rs`, the subset of the RetroAchievements syntax it lists). It may read `0x0000` to `0xffff`; with any other address in it, no race starts |
| `run.limit_frames` | Optional. The longest run, 1 to 216,000 frames |

Format 2 has these as well (v3.8.2). Each may be left out, and then a map means what it
did; a map of format 1 that has one is refused:

| Key | Meaning |
| --- | --- |
| `delay` | `{ sprites = 0, camera = 1, scene = 0 }`: a `ram_delay` for each, for a game that moves its camera at another time than its sprites. What is left out has `ram_delay` |
| `camera.wrap_x`, `camera.wrap_y` | Where the camera starts again at 0, such as 512. The ghost is then moved the shorter way round |
| `camera.page_x`, `camera.page_y` | What one of the camera's high byte counts, 1 to 256 (default). 240 for a game that counts its world by screens of 240 lines |
| `playfield` | `[left, top, right, bottom]` in pixels of the screen, up to 256 and 240: the ghost is drawn only inside, so not over a status bar |
| `sprites.count_at` | With `first_slot` or `first_offset`: the RAM byte that says how many sprites the player has now. `count` is then the most there can be |
| `hidden_when` | A condition in the goal's grammar. While it holds in the ghost's game there is nobody to draw: on a map, in a menu, between two lives |

#### A map that says what the player looks like (format 2)

Many games move their sprites around the table from frame to frame, so no slots can be
named. A map of format 2 (v3.8.2) can say instead where RAM holds the player's place and
which sprites are the player's. It is what **Find my character** and **Mark my
character** write:

```toml
format = 2
rom_sha256 = "f235ccf63dc3be5ca1ee45625facee14a7da2f3ff1664b4b57be246f90861b33"
name = "Your character"

[[player]]
x = { ram = [0x0010], world = true, offset = 0 }
y = { ram = [0x0012], offset = 0 }
certain = [[1, 0]]
```

There are one to eight `[[player]]` parts, in place of `[sprites]`; the player is whoever
one of them sees.

| Key | Meaning |
| --- | --- |
| `x`, `y` | The two coordinates of the player's place |
| `ram` | `[address]`, or `[low, high]` with a `shift` for eight bits of a 16-bit position, from bit `shift` (1 to 8) up. Left out for a coordinate that never changes: for both, if the character is always at one place of the screen |
| `world` | `true`: a place in the world, from which the camera is taken off: the one `[camera]` names, or without that the one RustyNES finds. Otherwise a place on the screen |
| `offset` | 0 to 255, added to get to the player's sprites. They are looked for within 22 pixels across and 34 down of it |
| `certain` | The player's kinds of sprite, as `[tile, palette]`. At least one. Only these can begin a ghost |
| `steered` | More of them, which count as the player's but cannot begin one |
| `poses` | Kinds seen only at the player's place, such as lying down. They follow a ghost that is already there |

A frame shows the ghost only if sprites of these kinds are at the place, and not as many
of `certain` and `steered` elsewhere. Without a certain one it goes on from the last
frame it held in: up to six frames back, and no more than eight pixels a frame away. Two
parts that see somebody at different places show nobody; those that agree show all that
any of them sees.

Everything in the table above but `sprites` works in both formats. A version before
v3.8.2 refuses a map of format 2 and says which key it does not know.

#### The camera of a map that names none

In format 1 a map with no `[camera]` draws the ghost at its own place on the screen, as
it always did. So does a map of format 2 with an empty `[camera]` table, which is what to
write for a game on one screen that needs a key of format 2. Without the table, in format 2
the camera is taken from the picture: the scroll most of its
lines were really drawn with, so a status bar does not count, on both consoles. The ghost
is drawn only when both hold:

- **The two are near each other.** How far each camera has gone since the race began is
  added up, so a ghost two screens ahead is not mistaken for one that is here. After a
  cut to another scene that only one run has made, the next point decides alone.
- **The two backgrounds agree** where they overlap: nine in ten of the tiles that say
  anything. Two rooms do not. Where they have nothing to compare, such as an empty sky,
  the ghost is drawn only while neither run has cut to another scene since the start.

The scroll starts again after two screens, 512 pixels across and 480 down. RustyNES
follows it over that point, so a place in the world (`world = true`) may be the low byte
of any count of pixels that itself starts again only at 256. That is what the map
promises down as well as across. Two kinds of game do not keep to it: one that counts its world by
screens of 240 lines (its byte goes from 239 to 0) is 16 pixels out after each screen the
camera has gone, and one whose own count goes on over a cut to another scene, where the
scroll is taken as it is found, may be out by a multiple of 32 after it. Either can cost the
ghost its place, and then the ghost is hidden or incomplete.

So the ghost is hidden rather than put in the wrong place. The price: in a game that
draws its enemies as background, or after one run has changed much of the scene, a ghost that is
beside you may be hidden too.

#### What is checked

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
  minutes), the challenge holds that recording, and whoever you give it to rebuilds
  the start by replaying it. You start at once: your game is there already. Otherwise,
  after a longer recording too, or one in which you rewound, it holds a save state. A
  movie you were recording ends when the challenge starts, and is offered for saving
  first. Whatever refuses the start is asked for before that: then the recording goes on. If
  something refuses it after you were asked where to save the recording, such as netplay
  that began meanwhile, the recording has ended, and you had the offer to save it.
- **Save challenge...** and **Open challenge...** exchange it as a file
  (`.rnchallenge`).

Prefer a seed for a challenge that should outlive an update. A recorded start is
replayed and checked, and refused if this version does not arrive at the same
state. A save state may not load on another version at all: a version reads the states
of older ones as far as it can, and none of a later one's that are laid out anew. Either
way the refusal gives the reason before anything starts. For a challenge from another
emulation epoch whose save state does not load it names the challenge's epoch and this
version's. Under a recorded start the state itself may be younger than the challenge:
racing an older challenge rebuilds its start under the version that races. A challenge
that begins from a save state keeps the state it was made with.

The replay of a recorded start, and of a result you check, shows **Cancel** while it
goes on.

A challenge also says which machine it is for (since v3.8.2): the region and board that
the header of your copy of the game gives, and the console's stock options. Someone
whose copy has another header is told so, with what differs, before anything starts: on
another board the two of you would not be playing the same game. A race of the online service says it by a fingerprint of the
same (since v3.8.3), so somebody who joins with another copy is told before the start, and
today's challenge has a board for each. A challenge file from before v3.8.2, and an online
race made by an earlier version or kept by a service that is not updated yet, does not say
it, and runs as before; a run sent from another board is then
refused by whoever checks it, with the reason. A file with a fingerprint says `format = 3`,
which v3.8.2 and earlier do not open. A file that says it is of `format = 2`,
which v3.8.1 and earlier do not open; any other is still of format 1. The same goes for
the run record of a challenge's run, which names the challenge. An older version does not
read such a record. Nor does it replace it, if its emulation epoch is another one: only a
version of the same epoch writes a run's record anew. Two versions of one epoch that are
used on the same folder can: the older one then writes the record without what it does not
know, and a run of an online challenge loses the machine it was for.

The machine in a file says which console the two of you play on, and cannot help anyone:
one with Game Genie codes, a CPU overclock or extra scanlines is refused, and so is any
machine in a challenge of the online service, whose runs everybody checks on the stock
console. For the same reason **Start from here** is refused while a recording made with
any of the three runs.

A challenge made from here contains the recorded input or the save state, never
the ROM file.

## Online challenges

Off until you turn it on in the Ghost Race window. It needs a build or
configuration that knows a hosted service (`[netplay] hosted_base_url`).

- **Today's challenge** gives everyone the same seed for a UTC day. It needs the
  service to fetch; once fetched it is kept (the last 30) and can be run offline.
- **Create a race** gives an id to pass on (**Copy ID** puts it on the clipboard); **Join** takes one. It is open for
  seven days.
- **Show results** lists up to 50 runs for that challenge, game, goal and limit,
  fastest first. One network holds at most three places, so nobody can fill a board
  with invented times. Every time is marked **unverified** until you check it.
- **Send my last run** sends your run under the display name you chose.

### What is checked, and what is not

| | |
| --- | --- |
| The service | Checks that a file has the shape of a run of that ROM, epoch and length, and refuses one that declares Game Genie codes, a CPU overclock or extra scanlines. It has no ROM and **cannot replay a run**, so every time it lists is a claim |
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
