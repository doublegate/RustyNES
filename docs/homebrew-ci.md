<!-- SPDX-License-Identifier: GPL-3.0-or-later -->
# Testing homebrew in CI

> **Status:** implemented in v3.8.0 (`T-HOMEBREW-HAZARDS`, D33). This document
> is the spec of `rustynes test-rom` (`crates/rustynes-frontend/src/rom_test.rs`)
> and of the GitHub Action in `.github/actions/homebrew-ci/`.

Three checks for a homebrew NES project, on every push, with no window and no
audio device:

- **Lua assertions** about what the program does;
- **goldens**: the picture after chosen frames, and all the audio, must be
  exactly what they were;
- the [power-on hazard finder](hazards.md).

## `rustynes test-rom`

```text
rustynes test-rom <ROM> [--frames N] [--movie M.rnm] [--script CHECK.lua]
                  [--golden GOLDEN.json [--bless [--check-at N,N,...]]]
                  [--out DIR] [--epoch N]
```

`<ROM>` is an iNES / NES 2.0 cartridge or an NSF / NSFe music file; an FDS
disk is refused, since the command takes no BIOS. It runs with the core's
defaults, not your settings, so the result is the same on every machine. The run lasts `--frames`, else as long as the golden says, else as
long as the movie, else 600 frames; at most 216,000 (an hour).

| Exit code | |
| --- | --- |
| 0 | every check passed, or the golden was written |
| 4 | a check failed |
| 6 | this RustyNES is another emulation epoch than the one asked for |
| 1 | an error: a file, the ROM, the arguments |

2 stays clap's usage error.

### Lua assertions

The script has the API of [scripting.md](scripting.md), and any error it raises
fails the run with the frame it was raised in. `print` and `emu.log` go to the
output. `emu.setInput` presses buttons for the next frame; with `--movie` the
movie's input is played and wins. Pausing, save slots, screenshots, overlays and
the `client` and `tastudio` calls belong to the window and do nothing here.

```lua
-- Press Start on the title screen; the game must be running a second later.
local frame = 0
emu.onFrame(function()
  frame = frame + 1
  if frame == 120 then emu.setInput(0, 0x08) end
  if frame == 180 then
    assert(emu.read(0x0020) == 1, "the game did not start")
  end
end)
```

A press asked for while the script loads is held for the first frame. A script
that no frame would call is an error, because it would check nothing and pass. Scripts need a build with the `scripting` feature; the action's has it.

### Goldens

`--bless` writes the file, and a run without it compares:

```sh
rustynes test-rom game.nes --golden ci/golden.json --bless --frames 600 --check-at 120,600 --out shots
# look at shots/*.png, listen to shots/audio.wav, then commit ci/golden.json
rustynes test-rom game.nes --golden ci/golden.json
```

It holds SHA-256 hashes: of the 256 x 240 RGBA picture after each chosen frame,
and of every sample of the run (48 kHz mono, 32-bit float, little-endian). Any
change to the program that moves a picture or a sample fails the check, so bless
again when you meant the change. `--out` writes the pictures and the audio of a
run, failed ones included, so you can see what changed. Delete or rename the last
run's directory before the next.

### Where output goes

`--out` here, `--json-out` of `rustynes hazards` and the action's `output` follow
one rule, because in CI everything below the working directory is whatever a pull
request's author put there, symbolic links included:

- The path has no `..`.
- From where it enters the working directory, no part of it is a symbolic link.
  Links outside the working directory are yours and are followed, so
  `--json-out /tmp/report.json` works where `/tmp` is one. The output directory
  itself, or the new file, is never a link.
- The output directory is new or empty. Missing directories are created one by one, and
  every file is created new; neither succeeds on a name that exists.

The rule does not cover another process of the same user that changes the
directories while the command runs. Such a process can already write wherever
the command can.

**Goldens belong to one emulation epoch.** When a RustyNES release changes a
frame or a sample it raises the epoch (15 in v3.8.2, 16 in v3.8.3). The file records the epoch
it was made under, and a build of another refuses it with exit code 6 instead of
blaming your program. To move to a newer RustyNES, check the new output and
bless again.

## The GitHub Action

```yaml
name: ROM tests
on: [push, pull_request]

permissions:
  contents: read

jobs:
  test:
    runs-on: ubuntu-24.04
    timeout-minutes: 40
    steps:
      - uses: actions/checkout@v7
        with:
          persist-credentials: false
      - run: make game.nes            # however you build it
      - uses: doublegate/RustyNES/.github/actions/homebrew-ci@<full commit SHA>
        with:
          rom: game.nes
          epoch: 16
          script: ci/check.lua
          golden: ci/golden.json
          output: ci-output
      - uses: actions/upload-artifact@v7
        if: always()
        with:
          name: rom-test
          path: ci-output
```

| Input | Default | |
| --- | --- | --- |
| `rom` | required | the ROM |
| `epoch` | | the emulation epoch to insist on, for either command |
| `frames` | the golden's, else the movie's, else 600 | frames to run |
| `script`, `golden`, `movie` | | as the options above |
| `hazards` | `fail` | `fail`, `warn` (a warning on the run) or `off` |
| `hazard-frames` | 300, or the movie's length | frames per hazard run |
| `output` | | a directory for the pictures, the audio and `hazards.json` |

Paths are relative to the workspace and must stay inside it, symbolic links
included; `output` follows the rule [above](#where-output-goes). `test-rom` runs
only when `script` or `golden` is given, and `hazards` unless it is `off`; it
uses the default 4 RAM patterns (the action has no input for `--seeds`). Both
commands run even if the first fails, and the step's exit code is the one of a
command that could not run before that of a check that failed.

**What it installs.** RustyNES is built from the action's own commit, so the SHA
in your `uses:` line pins it, together with the Rust toolchain
(`rust-toolchain.toml`) and every crate (`Cargo.lock`, `--locked`). The program it
tests is the one cargo reports to have built, wherever your settings put it. The system
libraries the binary links against come from the runner image's Ubuntu archive
and are not pinned one by one; naming the image (`ubuntu-24.04`) holds them to
that release. Linux runners only. The build takes several minutes each run; the
action does not cache it.

**What it trusts.** It needs no secret and no token; give the job `contents:
read`. Your inputs are passed to its script through environment variables, never
written into a command, and each is checked before use
(`scripts/ci/homebrew-ci-selftest.sh`). Workflow commands are switched off while
your script's output is printed. Lua runs in the sandbox of
[scripting.md](scripting.md), without file or network access, under its usual
instruction budget.

Two things this page does not claim. The action has been tested through its
script, against a real build and a stand-in, but not yet on a GitHub runner. And
it needs a commit that contains it: use one from v3.8.0 or later.
