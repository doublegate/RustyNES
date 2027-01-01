# File locations

RustyNES writes to two places: a **config directory** (`config.toml` and
its backups) and a **data directory** (save states, in-game saves, movies,
ghost-race runs and the other per-game files listed below). The
exact paths come from the `directories` crate, which follows each OS's
standard conventions.

The application identifier used by the resolver is:

| Field | Value |
|-------|-------|
| Qualifier | `dev` |
| Organization | `DoubleGate` |
| Application | `RustyNES` |

This produces the paths below.

## Linux

Follows the [XDG Base Directory
Specification](https://specifications.freedesktop.org/basedir-spec/basedir-spec-latest.html).

| Purpose | Path |
|---------|------|
| Config | `$XDG_CONFIG_HOME/rustynes/config.toml` (commonly `~/.config/rustynes/config.toml`) |
| Save states | `$XDG_DATA_HOME/rustynes/saves/<rom_sha256_hex>/slot{0..7}.rns` (commonly `~/.local/share/rustynes/saves/...`) |
| Ghost runs and challenges | `$XDG_DATA_HOME/rustynes/races/<rom_sha256_hex>/` (commonly `~/.local/share/rustynes/races/...`) |
| Ghost maps | `$XDG_DATA_HOME/rustynes/ghost-maps/<rom_sha256_hex>.toml` |

If `$XDG_CONFIG_HOME` is unset, it falls back to `~/.config`. If
`$XDG_DATA_HOME` is unset, it falls back to `~/.local/share`. On Linux the
directory name is the application name in lower case, `rustynes`.

## macOS

Follows the Apple Application Support layout.

| Purpose | Path |
|---------|------|
| Config | `~/Library/Application Support/dev.DoubleGate.RustyNES/config.toml` |
| Save states | `~/Library/Application Support/dev.DoubleGate.RustyNES/saves/<rom_sha256_hex>/slot{0..7}.rns` |
| Ghost runs and challenges | `~/Library/Application Support/dev.DoubleGate.RustyNES/races/<rom_sha256_hex>/` |
| Ghost maps | `~/Library/Application Support/dev.DoubleGate.RustyNES/ghost-maps/<rom_sha256_hex>.toml` |

Note that macOS uses the same directory for config and data (Apple's
convention combines them under Application Support).

## Windows

Follows the standard `%APPDATA%` layout.

| Purpose | Path |
|---------|------|
| Config | `%APPDATA%\DoubleGate\RustyNES\config\config.toml` |
| Save states | `%APPDATA%\DoubleGate\RustyNES\data\saves\<rom_sha256_hex>\slot{0..7}.rns` |
| Ghost runs and challenges | `%APPDATA%\DoubleGate\RustyNES\data\races\<rom_sha256_hex>\` |
| Ghost maps | `%APPDATA%\DoubleGate\RustyNES\data\ghost-maps\<rom_sha256_hex>.toml` |

`%APPDATA%` typically expands to `C:\Users\<username>\AppData\Roaming`.

## What lives where

### Config directory

One file, plus up to three backups of it:

- `config.toml` — your keyboard bindings, rewind settings, audio sample
  rate, NTSC filter setting, Settings → Emulation options, ghost-racing
  settings. See [Configuration](./configuration.md) for the schema.

The file is read once at startup. It's written back whenever you change a
persisted setting from inside the emulator — a rebind (saved automatically),
the Settings window, the `[ui]` toggles (theme, 8:7 aspect, FPS), the
run-ahead picker, opening a ROM (updating the recent list), or dismissing the
first-run Welcome modal — see [Controls](./controls.md) and
[Configuration](./configuration.md).

**Previous versions are kept (v3.7.2).** A save that changes the file first
copies the current `config.toml` to `config.toml.bak`, shifting older copies to
`config.toml.bak.1` and `config.toml.bak.2`; the oldest is dropped. Saving
unchanged settings writes nothing and rotates nothing, so the three are the
three previous saved versions (a later save can bring an older configuration
back, so two of them can match). On Unix each copy this version creates is
readable by your user only (`0600`), whatever the live file's mode, because the
file can hold a RetroAchievements token; a `.bak` an older build left at `0644`
keeps that mode when it rotates to `.bak.1`, so delete or `chmod 600` it. On
Windows no ACL is set: a copy inherits the config directory's access, as
`config.toml` itself does. A save that fails after the rotation (for example
while writing the new file) leaves `config.toml` as it was but the copies
already rotated, so the oldest is gone: after saves A, B, C and D, a failed
save of E leaves D live and D, C and B as the copies. To go back, copy a `.bak` file over `config.toml`
while the emulator is closed.

The directory and file are created on demand. A pristine install has no
config files; the emulator runs from compiled-in defaults until you
change something.

The data directory (below) also holds a `per-game/` subfolder of per-game
`<CRC8>.json` config overlays (Mesen2-style per-game overrides — region,
mapper, mirroring, DIP switches, and similar), keyed by the ROM's CRC. A
per-game file can also live as a sibling next to the ROM itself (`Game.json`
beside `Game.nes`); when both exist, the `per-game/` overlay takes
precedence, and the sibling is consulted only when no overlay is present.

### Data directory

A `saves/` subdirectory, then one directory per ROM (named by the ROM's
64-character lowercase hex SHA-256), then up to 10 slot files:

```text
saves/
  3e9c1d...cafe/
    slot0.rns
    slot1.rns
    ...
  4f5a2b...beef/
    slot0.rns
```

Each `slotN.rns` is a self-contained save state — see
[Save states and rewind](./save-states-and-rewind.md) for the format and
behavior.

Per-ROM directories are created on demand, so a pristine data directory
is empty.

Alongside `saves/`, the data directory also gains sibling folders as you
use the corresponding features: `cheats/<rom_sha256>.toml` (Game Genie +
raw RAM cheats), `movies/` (`.rnm` TAS recordings), `fds-saves/`
(writable `.fds.sav` disk images), `races/<rom_sha256>/` and `ghost-maps/` (the runs
and challenges [ghost racing](../ghost-racing.md) keeps, and its maps; see
below), `recovered/` (what was not saved when the program ended without being able to
ask: `<time>.rnm`, `<time>.rnmproj`, `<time>-hd-pack/`), and — with the
RetroAchievements feature built — `ra-progress/`. Each
is created on demand.

The in-game saves of cartridges are in `battery/<rom_sha256>.sav`. Two kinds of file
beside them are new in v3.8.3:

- `datach-main-unit.sav`: the memory of the Bandai Datach adapter, which all of its games
  share.
- `<rom_sha256>.sav.before-v3.8.3`: the 16 KiB save of a cartridge with two RAM chips, as an older
  version wrote it. RustyNES saves only the chip with the battery now, 8 KiB. To go back to
  v3.8.2, give it this copy under the save's own name.

A save has the size its cartridge has. One kind of game has two: for an MMC5 cartridge with an
iNES 1.0 header, RustyNES saves 8 KiB and the MiSTer core 64 KiB. Since v3.8.4 RustyNES takes both, and
writes back the size it found, so such a file can go from one to the other and back. In RetroArch the `.srm` of such a game is always 64 KiB:
an older one of 8 KiB loads, and grows with its next save.

### Ghost racing files (v3.8.0, desktop only)

Ghost racing keeps its files in the data directory, per game (by the ROM's
SHA-256):

```text
races/<rom_sha256>/
  pb-<start>-<goal>-e<epoch>-<frames>.rnm   the best runs of a start and goal
  run-<start>-e<epoch>-<sequence>.rnm       runs kept with no goal to time
  <either>.race.toml                        the run record beside each run
  challenge-<id>-<goal>.toml                challenges from the online service
ghost-maps/<rom_sha256>.toml                the ghost map used automatically
```

- Up to 5 runs are kept for each start, goal and emulation epoch (the 5
  fastest, or with no goal the 5 most recent), and up to 30 downloaded
  challenges per game. A run is never deleted because it comes from an older
  version.
- Only files RustyNES wrote there itself are replaced or removed. Each such
  text file begins with a line that names it and holds a digest of the rest;
  a file you wrote, copied in or changed is left alone, whatever it is called.
- **Save last run…**, **Race a file…**, **Open challenge…** and **Save
  challenge…** open in the `movies/` folder; a saved run gets its
  `.race.toml` record beside it. A same-seed challenge is a `.rnchallenge`
  file wherever you save it.
- **Load map…** opens in `ghost-maps/` and uses the map you pick for this
  session only. To have a map used every time, put it at
  `ghost-maps/<rom_sha256>.toml`.

### In the browser

The web build at <https://doublegate.github.io/RustyNES/> has no data
directory. It keeps everything in the browser's own storage for the site:

- **Save states** in `IndexedDB` (database `rustynes`, store `save-states`),
  under `<rom_sha256>:slot<N>`.
- **Battery saves** (the in-game save of a cartridge with a battery), from
  v2.9.7, in the same store under `<rom_sha256>:battery`. They are written
  about once a second while the game changes them, and again when you switch
  tabs, close the page, or load another ROM.
  From v2.9.7 to v3.7.6, playing online or recording or playing a movie
  wrote an empty save (or the movie's) over the stored one within about a
  second. From v3.8.0 the stored save is left alone during those; after a
  movie, load the game again (or, from v3.8.2, use Power Cycle) to go on
  saving (the status bar says so). This
  is tested in Chromium and Firefox, not in Safari.
- Where `IndexedDB` is unavailable (some private-browsing modes), both fall
  back to `localStorage`.

Clearing the site's data in the browser deletes them. The lightweight canvas
embed keeps save states the same way but no battery saves.

### Overriding both directories

From v3.7.2, two environment variables replace the platform directories, on
every platform, when they are set and not empty:

| Variable | Replaces | Example |
|----------|----------|---------|
| `RUSTYNES_CONFIG_DIR` | the config directory (the file becomes `$RUSTYNES_CONFIG_DIR/config.toml`) | `RUSTYNES_CONFIG_DIR=~/rn-profile/config` |
| `RUSTYNES_DATA_DIR` | the data directory (save states, battery saves, cheats, movies, ghost-race runs and maps, per-game overlays, RetroAchievements progress) | `RUSTYNES_DATA_DIR=~/rn-profile/data` |

Use them for a portable install on a USB stick or a second profile. RustyNES's
own CI sets both, to a fresh directory, for every test step, so no test can
touch a real configuration.

## Inspecting on your system

To see where your install actually writes (handy when something doesn't
work the way the table above suggests), you can verify the directory
empirically:

**Linux / macOS:**

```bash
# After saving a state at least once
find ~ -name 'slot0.rns' -ipath '*rustynes*' 2>/dev/null
# With RUSTYNES_DATA_DIR set, search that directory instead
find "$RUSTYNES_DATA_DIR" -name 'slot0.rns' 2>/dev/null
```

**Windows (PowerShell):**

```powershell
Get-ChildItem -Path $env:APPDATA -Recurse -Filter slot0.rns -ErrorAction SilentlyContinue
```

## Moving or backing up

- **The config file** is plain TOML — copy it to another machine
  freely.
- **Save data** is keyed by ROM SHA-256 — as long as the destination
  machine has the same ROM dump (same SHA-256), the slot files load
  there too.
- **Rewind state** is in-memory only; it doesn't persist between
  launches.

To start fresh, delete the relevant directory:

| Reset | Action |
|-------|--------|
| Default keybindings | Delete `config.toml` |
| All save states for one ROM | Delete that ROM's directory under `saves/` |
| All save states ever | Delete the `saves/` directory |
| Kept ghost runs and challenges for one ROM | Delete that ROM's directory under `races/` |
| Everything | Delete both the config and the data directory. On Linux they are separate, `$XDG_CONFIG_HOME/rustynes` and `$XDG_DATA_HOME/rustynes` (`~/.config/rustynes` and `~/.local/share/rustynes` when those are unset); on macOS both are `dev.DoubleGate.RustyNES`; on Windows both sit under `DoubleGate\RustyNES`. With `RUSTYNES_CONFIG_DIR` / `RUSTYNES_DATA_DIR` set, delete the directories they name |

The emulator regenerates everything on the next launch / save.

## See also

- [Configuration](./configuration.md) — the schema of `config.toml`
- [Save states and rewind](./save-states-and-rewind.md) — what's in a `.rns` file
- [Controls](./controls.md) — the in-app rebind modal that writes to `config.toml`
