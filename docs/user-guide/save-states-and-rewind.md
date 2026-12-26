# Save states and rewind

RustyNES has two complementary "go back in time" features:

- **Save states** (`F1` / `F4`) write a full emulator snapshot to disk.
  Use these when you want a checkpoint that survives quitting the
  emulator.
- **Rewind** (hold `F5`) walks backwards through an in-memory ring of
  recent frames. Use this for second-to-second mistakes — fluffed a
  jump in a platformer, missed a turn in a racing game.

Both features capture the full emulated machine, so reloading puts you
exactly where you were — same CPU registers, same PPU mid-frame state,
same APU phase, same mapper bank registers.

## Save states

### Default hotkeys

| Key | Action |
|-----|--------|
| `F1` | Save state to the active slot |
| `F4` | Load state from the active slot |

Both are rebindable. See [Controls](./controls.md).

### Slots

The menu offers **8 slots per ROM**, shown as Slot 1 to Slot 8. The `F1` /
`F4` hotkeys target the **active slot**, which defaults to Slot 1.
Saving overwrites without confirmation. (The save-state code accepts slot
numbers up to 9, but no menu entry or key reaches the last two.)

Pick the active slot, or save/load a specific slot directly, from the
menu bar:

- **File → Save States → Active Slot ▸** — choose the active slot (Slot 1
  to Slot 8) used by `F1` / `F4`.
- **File → Save States → Save to Slot ▸ / Load from Slot ▸** — write or
  read a chosen slot (Slot 1 to Slot 8) without changing the active slot.
- **File → Save States → Manage States…** — a window with every slot's
  picture and age. **Save** and **Load** work on that slot; a click on the
  picture loads it, or saves to it while **Save mode** is ticked.

The file names count from 0, so menu "Slot 1" is `slot0.rns` and "Slot 8"
is `slot7.rns`.

The on-disk layout is one file per slot, per ROM:

```text
<data_dir>/saves/<rom_sha256_hex>/slot0.rns
<data_dir>/saves/<rom_sha256_hex>/slot1.rns
... up to slot9.rns
```

`<data_dir>` is your OS's standard data directory (see
[File locations](./file-locations.md)). `<rom_sha256_hex>` is the 64-character
lowercase hex SHA-256 of the ROM file's contents, so the same game with
the same dump always lands in the same directory — moving the `.nes`
file around doesn't break the saves.

### File format

Each `.rns` file starts with an 8-byte `RUSTYNES` magic, a 2-byte
little-endian format version, a 6-byte truncated ROM SHA-256 sanity tag,
then a sequence of tagged sections: `BUS`, `CPU`, `PPU`, `APU`,
`MAP`. Unknown sections are skipped on load for forward compatibility,
so a state written by a newer version that adds (for example) a
`NETPLAY` section will still load on this version with the new section
ignored.

The format is intentionally simple — no `serde`, no `bincode`, no
`bitflags-serde`. A chip section's version byte is bumped any time its
on-disk layout changes, and loading an incompatible version returns an
error rather than silently corrupting state.

**States are not carried across releases that change a section.** v3.0.0
refuses every state written by v2.9.9 or earlier (its PPU section is
version 12), as v2.9.8 and v2.9.9 refused their predecessors' states. The
message says the state was saved by an older (or newer) release, and the
running game is left untouched. Re-create the state from the game, or from an
in-game save, which the battery `.sav` keeps.

A release that changes one section refuses only the states it cannot read.
v3.8.0 loads v3.7.6's states, except those of mapper 245, of mapper 52
cartridges with work RAM, of VRC4 cartridges with more than 256 KiB of
CHR-ROM, of mapper 88 and 154 files with the old "alternative nametables" bit,
of mapper 75 cartridges wired for four screens once the game has set its
mirroring, of mapper 16 submapper 5 games whose header declares no save memory,
and of PAL music files. Each is refused with its reason.

### Determinism guarantee

Given the same ROM and the same input sequence, a snapshot loaded into
two RustyNES processes produces byte-identical framebuffer and audio
output going forward. This is the same property that makes future TAS
recording and netplay possible.

### When loading fails

If the slot file is missing or refused, the status bar says why
("Load state failed: ..." or "State refused: ...") and the same line goes
to stderr. The running emulator state isn't affected. Common causes:

- You renamed or re-dumped the ROM, changing its SHA-256.
- You moved the data directory.
- The slot file is from an older RustyNES with an incompatible chip
  section version. Since v3.0.0 the message says so: "saved by an older
  release".

The current state continues running; nothing crashes.

**Movies (`.rnm`) follow the same rule, and also record which emulator
behaviour they were made with** (the emulation epoch, v3.0.0). A movie
recorded by v2.9.9 or earlier, or by a version that emulates differently, is
refused with a message naming the reason, instead of replaying into a
desync; v3.8.2 (emulation epoch 15, movie format 10) refuses the movies of
v3.8.1 and earlier. A recording from v3.7.4 on can still be raced as a ghost
([ghost racing](../ghost-racing.md#after-an-update), which names the few games
whose old ghosts are refused). Movies imported from other emulators (`.fm2`, `.bk2`, `.fcm`, `.fmv`,
`.vmv`) still import.

### "Saving is off: load the game again"

A movie (recording or playing), TAStudio, a ghost race and netplay each run
the game on save memory that is not yours: empty, or the movie's. While that
is so, nothing the game saves to its battery is kept, and this stays true
after the session ends, even after a movie has played to its end. Since
v3.8.0 the status bar says "Saving is off: load the game again" for as long
as it holds (during a netplay session it waits until you leave, since loading
the game again would end the session). Load the game again (File → Open ROM... or Open Recent, picking the same
file) and saving resumes from your own `.sav`. From v3.8.2, Power Cycle (`F3`) does
the same once the session has ended. A Reset does not, because what the movie left
in the game's memory survives it.

Before any of these sessions starts, RustyNES writes the game's save file.
If that write fails (a full disk, a read-only folder), the session is
refused ("the game's save could not be written, and this would lose it"), and the save stays in memory until it can be
written. Earlier releases started anyway and could lose the progress since
the last save.

## Rewind

### Hotkey

| Key | Action |
|-----|--------|
| `F5` (held) | Walk backwards through the rewind ring, one frame per held tick |

Releasing `F5` resumes forward play from the point in time you rewound
to. The rewind ring continues capturing from there — you can rewind,
release, play a few seconds, then rewind again.

### How it works

Every emulated frame, the core captures a compact snapshot of the
machine state into a ring buffer:

- Once per second (every 60 frames at NTSC) the snapshot is stored as
  an LZ4-compressed full keyframe.
- The frames in between are stored as LZ4-compressed XOR deltas against
  the most recent keyframe — because NES screen content changes slowly,
  most delta bytes are 0 and they compress aggressively.

When the ring exceeds its byte budget (default 32 MiB), oldest entries
are evicted first. Orphaned deltas whose keyframe was evicted are
themselves dropped, and if that empties the history the next capture is a
full snapshot again.

### Configuration

The `[rewind]` table in `config.toml`. A key you leave out is a default:

```toml
[rewind]
enabled = true        # default — set to false to disable rewind entirely
memory_mib = 32       # default — memory the history may use, in MiB (1 to 256)
max_seconds = 60      # kept for older versions; memory_mib decides
keyframe_period = 60  # default — one keyframe per second (at NTSC)
```

Lowering `keyframe_period` makes step-back faster (less delta work) at
the cost of memory. Raising it does the opposite. When the history
reaches `memory_mib` the oldest frames go. How long it lasts depends on the
game: over 31 games 32 MiB held about 6 to 24 minutes, typically 13. That is
an estimate, not a promise.

Until v3.8.2 the setting was called `max_seconds`, but it never limited the
time: every value from 3 up gave the same 32 MiB. An existing file keeps
exactly the memory it had.

### What gets captured

The rewind snapshot is a strict subset of the save-state snapshot, but
covers all emulator-observable state:

- CPU registers + pending interrupt latches
- PPU palette RAM, OAM, internal scroll registers, current scanline/dot,
  open-bus state, the framebuffer
- APU per-channel state including envelope counters, sweep units, DMC
  DMA bookkeeping
- Cartridge RAM (PRG-RAM, ExRAM, CHR-RAM where applicable)
- Mapper bank registers and IRQ-counter state
- Both controller shift registers and strobe state
- Cycle counter

What is **not** captured: the host audio ring (its dynamic-rate-control
resync absorbs the brief discontinuity), the wgpu surface (next redraw
recreates the texture from the framebuffer), or any debugger panel
state.

### Memory footprint

A typical NES title's rewind ring sits at 1-9 MiB in steady state with
the defaults: 60 keyframes (one per second) of ~14 KiB each plus ~3540
deltas of ~1-3 KiB each. Games with heavily-changing screen content
(scrolling shooters, full-screen palette flashes) use more; games with
relatively static screens (RPG dialogue, menus) use less. The 32 MiB
upper cap is a hard ceiling.

## See also

- [Configuration](./configuration.md) — the `[rewind]` section reference
- [File locations](./file-locations.md) — where `<data_dir>/saves/` lives on your OS
- [Troubleshooting](./troubleshooting.md) — what to do when a load fails
