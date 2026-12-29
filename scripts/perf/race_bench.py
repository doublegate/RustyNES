#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Race a ghost in the real program, in two builds, and say which one keeps up.

The CI speed check times benchmarks both commits have, and v3.8.1 has none of a race
(``rustynes-frontend/frame_turn`` came later). This runs the program itself instead:
its window, its sound, its threads. For each build it records a run, races against it
with the Ghost Race window closed, docked and popped out, each on an idle machine and
under load, and prints one table (v3.8.2 plan, S1.2).

    python3 scripts/perf/race_bench.py --build-only        # ten minutes a build or more
    python3 scripts/perf/race_bench.py                     # about nine minutes; hands off

The first line builds v3.8.1 and HEAD; the second uses those builds and says how long
it will take. While it runs, leave the computer alone and the window in sight: a
covered window is not drawn, and nothing about it is measured.

What is compared
    ``--base`` (v3.8.1) and ``--head`` (HEAD): any commits from v3.8.1 on. Each is
    checked out into a folder of its own and gets the same driver
    (``race_bench/race_driver.rs``) and the two lines that call it. The script proves
    that nothing else differs from the commit and refuses the build otherwise. They
    are built as a release is (``--release``, ``--features full``, the baseline CPU, and on
    x86-64 Linux the release's code alignment), without the profile-guided step some release archives add, in a folder under
    ``~/.cache`` (``XDG_CACHE_HOME``): cargo reads the settings of every folder above a
    build, and this checkout has some. The programs are kept under
    ``target/race-bench/`` and used again while nothing that made them has changed.

What is run
    The game is ``tests/roms/ghost/ghost_demo.nes`` with its ghost map, the same for
    both, steered by the driver. Settings and data are the program's own defaults in a
    folder of this run. ``--config FILE`` takes from a file of yours the settings that
    bear on speed (``KEPT`` below: picture, sound, run-ahead, rewind, race) and nothing
    else, so no login, path or player's name gets into the copy, which is deleted with the run
    whatever happens to it. Your own ``config.toml`` is never opened for writing, and its
    hash is compared at the end.
    Two runs of each build, in the order base, head, head, base.

The verdict (exit status)
    0  the newer build keeps up in every race
    4  it does not
    2  nothing was run: another RustyNES is open, a build or an argument is wrong
    3  no verdict, and why: the machine was busy, a run went wrong, there was one run of
       a build or two disagree, or v3.8.1 was not slowed by the load either, so that it
       proves nothing. The whole rule is above ``verdict``.
    1  never by this script: Python ends so when it cannot even start one

    ``--build-only`` ends with 0 too when both builds are there.
    ``--hidden`` runs on a display of its own that nobody sees. It is for testing this
    script and never gives a verdict.

What it cannot show: see "What a race costs" in docs/performance.md.

Linux only (``/proc``). ``test_race_bench.py`` tests the rules without a build.
"""

from __future__ import annotations

import argparse
import contextlib
import hashlib
import json
import math
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
import tomllib
import traceback
from collections.abc import Iterator, Mapping
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DRIVER = Path(__file__).resolve().parent / "race_bench" / "race_driver.rs"
ROM = ROOT / "tests/roms/ghost/ghost_demo.nes"
GHOST_MAP = ROOT / "tests/roms/ghost/ghost_demo.toml"

# Where the driver goes, and the one tracked file it changes.
HOST = "crates/rustynes-frontend/src/app/race_ops.rs"
GUEST = "crates/rustynes-frontend/src/app/race_ops/race_driver.rs"
HOOK_AT = "    pub(super) fn race_tick(&mut self) {\n"
HOOK = "        self.drive_race();\n"
MODULE = "mod race_driver;\n"

# The window goes from closed to docked to popped out, because nothing but a click
# closes it again.
RACES = ("closed", "docked", "popped")
PLAN = ("record", "plain", "plain+load") + tuple(
    f"{where}{load}" for where in RACES for load in ("", "+load")
)
# Seconds of one run: the driver's warm-ups, recording and measurements, and a start.
RUN_SECONDS = 3 + 16 + 13 * (len(PLAN) - 1) + 6

CONSOLE_FPS = 60.0988
# The load average up to which a machine is quiet; the variable of that name changes it.
QUIET_LOAD = 1.5
# Of the processors, while an idle phase is measured, by anything but the program.
QUIET_CORES = 2.0
# v3.8.1, whose races are known to be slow under load, which the load has to show. By its
# hash, because a clone may lack the tag.
KNOWN_SLOW = "b88c195839d6f239885f410eadde5641ea14f643"
# The exit status of a slower build. Not 1, which is what a crash of Python looks like.
BEHIND = 4
# What the driver's lines begin with. The program and its libraries print others.
MARK = "RACE_BENCH "
# What the program prints, with a reason, when it does not take its settings file, or not
# all of it: until v3.8.2 and since.
NOT_TAKEN = ("unusable, using defaults", "cannot be used as it is")
# One busy process.
HOG = ["sha256sum", "/dev/zero"]


# How a release is built for each system: the processor, and on x86-64 Linux where the code
# lies (release.yml; a test compares the two). Without it two builds also differ by where
# the linker happened to put the same loop.
FLAGS = {
    "x86_64-unknown-linux-gnu": "-C target-cpu=x86-64"
    " -C llvm-args=-align-all-functions=6 -C llvm-args=-align-all-nofallthru-blocks=5",
}


class Refused(Exception):
    """There is nothing to judge, and why."""


class Busy(Refused):
    """The machine is not quiet: come back later (exit 3)."""


# What git sets for a hook, and what would lead it away from the folder it is run in.
ELSEWHERE = (
    "GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_PREFIX",
    "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "GIT_NAMESPACE",
)  # fmt: skip


def git(*args: str, cwd: Path | None = None) -> str:
    env = {k: v for k, v in os.environ.items() if k not in ELSEWHERE}
    done = subprocess.run(["git", *args], cwd=cwd or ROOT, env=env, capture_output=True, text=True)
    if done.returncode:
        raise Refused(f"git {' '.join(args)}: {done.stderr.strip()}")
    return done.stdout


def resolve(commit: str) -> str:
    """The full hash of a commit, whatever it is called."""
    name = f"{commit}^{{commit}}"
    sha = git("rev-parse", "--verify", name).strip()
    if not re.fullmatch("[0-9a-f]{40}", sha):
        raise Refused(f"git does not say which commit {commit} is")
    return sha


# ---- The two builds ---------------------------------------------------------


def with_hook(source: str) -> str:
    """`race_ops.rs` with the driver called once a redraw."""
    if source.count(HOOK_AT) != 1:
        raise Refused(f"{HOST} has no single `race_tick`; this commit is not supported")
    return source.replace(HOOK_AT, HOOK_AT + HOOK) + "\n" + MODULE


def driver_for(race_mod: str) -> str:
    """The driver, told whether this build knows a late ghost."""
    driver = DRIVER.read_text()
    line = "    None // RACE_BENCH_LATE\n"
    if driver.count(line) != 1:
        raise Refused("the driver has lost its RACE_BENCH_LATE line")
    if re.search(r"^    pub ghost_late: bool,$", race_mod, re.M):
        driver = driver.replace(line, "    Some(status.ghost_late) // RACE_BENCH_LATE\n")
    return driver


def prove(tree: Path, driver: str) -> str:
    """Refuse `tree` unless it is its commit plus the driver. Returns the difference."""
    status = git("status", "--porcelain", "--untracked-files=all", cwd=tree).splitlines()
    if sorted(status) != sorted([f" M {HOST}", f"?? {GUEST}"]):
        raise Refused("the build tree holds other changes than the driver's:\n" + "\n".join(status))
    if (tree / GUEST).read_text() != driver:
        raise Refused("the driver in the build tree is not the one of this script")
    # Nor anything git is told to ignore, but for the build's own output elsewhere.
    ignored = git("ls-files", "--others", "--ignored", "--exclude-standard", cwd=tree).split()
    if ignored:
        raise Refused(f"the build tree holds ignored files: {ignored[:5]}")
    diff = git("diff", "--no-ext-diff", "--no-textconv", "--no-color", "--unified=0", cwd=tree)
    changed = [
        line
        for line in diff.splitlines()
        if line[:1] in "+-" and not line.startswith(("+++", "---"))
    ]
    if changed != ["+" + HOOK.rstrip("\n"), "+", "+" + MODULE.rstrip("\n")]:
        raise Refused("the build tree changes more than two lines:\n" + diff)
    return diff


# Settings of a user's shell that would change what is built, by how they begin: cargo's,
# rustc's, the C compiler's, and where libraries are looked for. `RUSTFLAGS` is set anew.
# `GIT_` would lead git elsewhere.
BUILD_SETTINGS = (
    "CARGO_PROFILE_", "CARGO_BUILD_", "CARGO_TARGET_", "CARGO_UNSTABLE_", "CARGO_INCREMENTAL",
    "CARGO_ENCODED_", "RUSTC", "RUSTUP_TOOLCHAIN", "CC", "CXX", "AR", "CFLAGS", "CXXFLAGS",
    "CPPFLAGS", "LDFLAGS", "HOST_C", "TARGET_C", "GIT_",
    "PKG_CONFIG", "LIBRARY_PATH", "CPATH", "C_INCLUDE_PATH", "CPLUS_INCLUDE_PATH", "BINDGEN_",
)  # fmt: skip


def build_env(user: Mapping[str, str], work: Path, sha: str, flags: str, jobs: int) -> dict:
    """The environment of a build in `work`: the user's, but for what would change it."""
    env = {k: v for k, v in user.items() if not k.startswith(BUILD_SETTINGS)}
    env.update(
        CARGO_TARGET_DIR=str(work / "target"),
        CARGO_BUILD_JOBS=str(jobs),
        RACE_BENCH_COMMIT=sha,
        # A release is built for the baseline; the variable goes before what a user's
        # own cargo settings ask for.
        RUSTFLAGS=flags,
    )
    return env


def toolchain_of(sha: str) -> tuple[str, str]:
    """The name of the compiler this commit is built with, and how it describes itself."""
    pin = tomllib.loads(git("show", f"{sha}:rust-toolchain.toml")).get("toolchain", {})
    if not pin.get("channel"):
        raise Refused(f"{sha[:12]} does not say which compiler it needs")
    name = f"+{pin['channel']}"
    return name, run_text("rustc", name, "-vV") + run_text("cargo", name, "-V")


def workshop() -> Path:
    """Where builds are made: on the disk, and not in this checkout (see `settings_for`)."""
    cache = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache")
    # Another checkout may build the same commit at the same time.
    ours = hashlib.sha256(str(ROOT).encode()).hexdigest()[:8]
    return cache.resolve() / "rustynes-race-bench" / ours


def settings_for(tree: Path) -> str:
    """The cargo settings a build in `tree` gets from outside its commit: a user's own.

    Cargo merges the `.cargo/config` and `.cargo/config.toml` of every folder from the
    build up to the root, and those of its home. The ones in between belong to no release
    and to no commit, and are refused."""
    home = Path(os.environ.get("CARGO_HOME") or Path.home() / ".cargo").resolve()
    names = ("config", "config.toml")
    for folder in tree.parents:
        if (folder / ".cargo").resolve() == home:
            continue
        for name in names:
            if os.path.lexists(folder / ".cargo" / name):
                raise Refused(
                    f"cargo would add {folder / '.cargo' / name} to both builds; move it, or"
                    " set XDG_CACHE_HOME to a folder with none above it"
                )
    found = []
    for name in names:
        try:
            text = (home / name).read_text() if os.path.lexists(home / name) else None
            includes = text is not None and "include" in tomllib.loads(text)
        except (OSError, UnicodeDecodeError, tomllib.TOMLDecodeError) as e:
            # Not what the error says of a file's text, which may be a secret.
            raise Refused(f"cannot read {home / name}: {type(e).__name__}") from None
        if includes:
            raise Refused(f"{home / name} includes other files, which this script does not follow")
        found.append(text and hashlib.sha256(text.encode()).hexdigest())
    return f"cargo settings {found}"


def kept_build(home: Path, recipe: str) -> bool:
    """Whether `home` holds the program of this recipe, and still the one it built."""
    with contextlib.suppress(OSError, ValueError, KeyError):
        record = json.loads((home / "built.json").read_text())
        return record["recipe"] == recipe and record["sha256"] == digest(home / "rustynes")
    return False


def build(name: str, sha: str, store: Path, jobs: int) -> Path:
    """The program at commit `sha` with the driver. Built once, then kept."""
    driver = driver_for(git("show", f"{sha}:crates/rustynes-frontend/src/race/mod.rs"))
    toolchain, compiler = toolchain_of(sha)
    host = re.search(r"^host: (\S+)$", compiler, re.M)
    if host is None:
        raise Refused("rustc does not say what it builds for")
    triple = host.group(1)
    flags = FLAGS.get(triple, "-C target-cpu=generic")
    # The compiler by name: a `rustup override` goes before the commit's own choice.
    command = ["cargo", toolchain, "build", "--locked", "--release", "-p", "rustynes-frontend"]
    command += ["--features", "full", "--target", triple]
    # Everything that decides what comes out, a user's own cargo settings (a linker, a
    # profile) included. It is part of the folder's name: another recipe, another build.
    settings = settings_for(workshop() / "any" / "tree")
    recipe = "\n".join([sha, driver, HOOK, MODULE, compiler, settings, flags, *command])
    key = f"{sha[:12]}-{hashlib.sha256(recipe.encode()).hexdigest()[:8]}"
    home = store / key
    program = home / "rustynes"
    if kept_build(home, recipe):
        print(f"{name}: {sha[:12]}, built before ({key})")
        return program
    work = workshop() / key
    print(f"{name}: {sha[:12]}, building in {work}; this takes a while")
    home.mkdir(parents=True, exist_ok=True)
    tree = work / "tree"
    remove(work)
    # Forced: git may still have it on its list, of a build that was killed.
    git("worktree", "add", "--force", "--detach", str(tree), sha)
    try:
        (tree / HOST).write_text(with_hook((tree / HOST).read_text()))
        (tree / GUEST).parent.mkdir(exist_ok=True)
        (tree / GUEST).write_text(driver)
        diff = prove(tree, driver)
        env = build_env(os.environ, work, sha, flags, jobs)
        with (home / "build.log").open("w") as log:
            built = subprocess.run(command, cwd=tree, env=env, stdout=log, stderr=log)
        if built.returncode:
            raise Refused(f"{name}: the build failed, see {home / 'build.log'}")
        prove(tree, driver)
        if settings_for(tree) != settings:
            raise Refused(f"{name}: the cargo settings changed during the build")
        shutil.copy2(work / "target" / triple / "release" / "rustynes", program)
        (home / "proof.diff").write_text(f"commit {sha}\n{command}\nRUSTFLAGS={flags}\n\n{diff}")
        record = {"recipe": recipe, "sha256": digest(program)}
        (home / "built.json").write_text(json.dumps(record, indent=1))
    finally:
        remove(work)
    return program


def remove(work: Path) -> None:
    """All of a build but its program, whether git knows its checkout or not."""
    if (work / "tree").exists():
        with contextlib.suppress(Refused):
            git("worktree", "remove", "--force", str(work / "tree"))
    shutil.rmtree(work, ignore_errors=True)


def run_text(*command: str) -> str:
    try:
        done = subprocess.run(command, capture_output=True, text=True)
    except OSError as e:
        raise Refused(f"cannot run {command[0]}: {e}") from None
    if done.returncode:
        raise Refused(f"{' '.join(command)}: {done.stderr.strip()}")
    return done.stdout


# ---- The machine ------------------------------------------------------------


def others_running(proc_root: Path = Path("/proc")) -> list[str]:
    """Every RustyNES process."""
    found = []
    for proc in proc_root.glob("[0-9]*"):
        # The kernel's name for it, and the file it runs, renamed or not. Each may be
        # hidden from us: the second always is for another user's process.
        comm = exe = ""
        with contextlib.suppress(OSError):
            comm = (proc / "comm").read_text().strip()
        with contextlib.suppress(OSError):
            exe = Path(os.readlink(proc / "exe")).name.removesuffix(" (deleted)")
        if "rustynes" in (comm, exe):
            found.append(f"{comm or exe} ({proc.name})")
    return found


def tied(command: list[str]) -> list[str]:
    """`command`, killed by the kernel when this script is gone, however it went."""
    return ["setpriv", "--pdeathsig", "KILL", "--", *command]


def cpu_seconds() -> tuple[float, float]:
    """(spent, idle) seconds of all processors since the start."""
    ticks = [int(n) for n in Path("/proc/stat").read_text().split("\n", 1)[0].split()[1:9]]
    hz = os.sysconf("SC_CLK_TCK")
    idle = ticks[3] + ticks[4]
    return (sum(ticks) - idle) / hz, idle / hz


def process_seconds(pids: list[int]) -> float:
    """Processor seconds these processes have used."""
    total = 0
    for pid in pids:
        with contextlib.suppress(OSError, IndexError, ValueError):
            # The name can hold spaces and brackets; the numbers follow the last one.
            rest = Path(f"/proc/{pid}/stat").read_text().rpartition(")")[2].split()
            total += int(rest[11]) + int(rest[12])
    return total / os.sysconf("SC_CLK_TCK")


def quiet_load() -> float:
    """The limit in use."""
    given = os.environ.get("QUIET_LOAD", str(QUIET_LOAD))
    with contextlib.suppress(ValueError):
        limit = float(given)
        if math.isfinite(limit) and limit >= 0:
            return limit
    raise Refused(f"QUIET_LOAD={given} is not a load average")


def busy_reasons(limit: float, seconds: float = 3.0) -> list[str]:
    """Why this machine is not quiet enough to start."""
    reasons = []
    load = os.getloadavg()[0]
    if load > limit:
        reasons.append(f"the load average is {load:.2f} (limit {limit}, QUIET_LOAD)")
    before = cpu_seconds()[0]
    time.sleep(seconds)
    cores = (cpu_seconds()[0] - before) / seconds
    if cores > QUIET_CORES:
        reasons.append(f"other programs use {cores:.1f} processors (limit {QUIET_CORES})")
    return reasons


# ---- One run ----------------------------------------------------------------

# What every run needs: hardcore mode allows no races, and is on until the player turns it
# off, account or not.
FRESH = {"welcome_shown": True, "retroachievements": {"hardcore": False}}


def number(value: object) -> bool:
    plain = isinstance(value, (int, float)) and not isinstance(value, bool)
    return plain and math.isfinite(value)


def numbers(value: object) -> bool:
    return isinstance(value, list) and all(number(v) for v in value)


def flag(value: object) -> bool:
    return isinstance(value, bool)


def word(value: object) -> bool:
    return isinstance(value, str)


# The settings that bear on how much work the program has, and what each looks like. A
# list of what is taken and not of what is left out: a new secret is then left out too.
KEPT = {
    "input": {"run_ahead": number},
    "graphics": {
        "present_mode": word, "pacing_mode": word, "max_frame_latency": number,
        "ntsc_filter": word, "ntsc_contrast": number, "ntsc_saturation": number,
        "ntsc_brightness": number, "ntsc_hue": number, "crt_filter": flag,
        "crt_scanline": number, "hide_overscan": flag,
    },
    "audio": {
        "sample_rate": number, "latency_ms": number, "drc": flag, "filter_model": word,
        "output_device": word, "channel_gain": numbers, "pan": numbers, "crossfeed": number,
        "reverb_mix": number, "reverb_room": number, "eq_enabled": flag, "eq_bands": numbers,
        "eq_20_band": flag, "eq_bands_20": numbers,
    },
    "rewind": {
        "enabled": flag, "memory_mib": number, "max_seconds": number, "keyframe_period": number,
    },
    "race": {"whole_screen": flag},
    "enhancements": {
        "disable_sprite_limit": flag, "disable_game_corrections": flag,
        "overclock_scanlines": number, "cpu_overclock": number,
    },
    "emulation": {"fast_dotloop": flag, "famicom_console": flag, "oam_decay": flag},
    "ui": {"zoom_factor": number, "pixel_aspect_correction": flag, "show_fps": flag},
}  # fmt: skip

# v3.8.1 refuses a file, whole, in which one of these is missing from a table that is
# there. The keys are the program's defaults; nobody presses one in a run.
PAD = ("up", "down", "left", "right", "a", "b", "select", "start")
NEEDED = {
    "input": {
        "player1": dict(zip(PAD, ("ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", "KeyX",
                                  "KeyZ", "ShiftRight", "Enter"), strict=True)),
        "player2": dict(zip(PAD, ("KeyW", "KeyS", "KeyA", "KeyD", "KeyG", "KeyF", "KeyT",
                                  "KeyY"), strict=True)),
        "system": {
            "quit": "Escape", "save_state": "F1", "load_state": "F4", "rewind": "Backspace",
            "reset": "F2", "power_cycle": "F3",
        },
    },
    "graphics": {"present_mode": "Mailbox", "shader_presets": {"presets": {}}},
    "audio": {"sample_rate": 44100, "volume": 0.0},
    "rewind": {"enabled": True, "max_seconds": 60, "keyframe_period": 60},
}  # fmt: skip


def shader_stack(value: object) -> dict:
    """The passes of a shader stack, which are built in and have names and numbers."""
    passes = []
    if isinstance(value, dict) and isinstance(value.get("passes"), list):
        for one in value["passes"]:
            if isinstance(one, dict) and word(one.get("id")):
                given = one.get("params")
                params = given if isinstance(given, dict) else {}
                kept = {k: v for k, v in params.items() if number(v)}
                on = one.get("enabled") is not False
                passes.append({"id": one["id"], "enabled": on, "params": kept})
    return {"passes": passes}


def read_settings(text: str) -> dict:
    """A user's `config.toml`. An error says where it is and not what is there: the parser
    names keys, and a file with an error can have anything for one."""
    try:
        return tomllib.loads(text)
    except tomllib.TOMLDecodeError as e:
        where = re.search(r"\(at [a-z0-9, ]+\)$", str(e))
        raise Refused(f"--config is not a settings file {where.group() if where else ''}") from None


def taken_from(theirs: dict) -> dict[str, dict]:
    """What a run takes from a user's settings: see `KEPT`."""
    ours = {}
    for section, keys in KEPT.items():
        table = theirs.get(section)
        if isinstance(table, dict):
            ours[section] = {k: table[k] for k, fits in keys.items() if fits(table.get(k))}
            if (
                section == "graphics"
                and (stack := shader_stack(table.get("shader_stack")))["passes"]
            ):
                ours[section]["shader_stack"] = stack
    return ours


def settings_from(text: str) -> dict:
    """The settings of a run, with what it takes from a user's `config.toml`. It is silent,
    also if the file is empty, which is a run without one."""
    ours = dict(FRESH)
    for section, kept in ({"audio": {}} | taken_from(read_settings(text))).items():
        ours[section] = NEEDED.get(section, {}) | kept
    return ours


def toml_text(value: str) -> str:
    # A JSON string is a TOML one, but for what JSON leaves alone or splits in two.
    return json.dumps(value, ensure_ascii=False).replace("\x7f", "\\u007f")


def toml_value(value: object) -> str:
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, str):
        return toml_text(value)
    if isinstance(value, dict):
        return "{" + ", ".join(f"{toml_text(k)} = {toml_value(v)}" for k, v in value.items()) + "}"
    if isinstance(value, list):
        return "[" + ", ".join(toml_value(v) for v in value) + "]"
    return repr(value)


def to_toml(settings: dict) -> str:
    """`settings` as a file, plain values first, as TOML wants them."""
    plain = {k: v for k, v in settings.items() if not isinstance(v, dict)}
    lines = [f"{k} = {toml_value(v)}" for k, v in plain.items()]
    for name, table in settings.items():
        if name not in plain:
            lines += [f"[{name}]"] + [f"{k} = {toml_value(v)}" for k, v in table.items()]
    text = "\n".join(lines) + "\n"
    if tomllib.loads(text) != settings:
        raise Refused("the settings do not survive being written")
    return text


class Load:
    """As many busy processes as asked for, while it is on."""

    def __init__(self, hogs: int) -> None:
        self.hogs, self.running = hogs, []

    def set(self, on: bool) -> None:
        if on and not self.running:
            for _ in range(self.hogs):
                self.running.append(subprocess.Popen(tied(HOG), stdout=subprocess.DEVNULL))
        if not on:
            for hog in self.running:
                hog.kill()
            for hog in self.running:
                hog.wait()
            self.running = []

    def check(self) -> None:
        """Refuse a phase under load that had less of it."""
        busy = sum(hog.poll() is None for hog in self.running)
        if busy < self.hogs:
            raise Refused(f"only {busy} of the {self.hogs} processes of the load were running")


@contextlib.contextmanager
def hidden_display(home: Path) -> Iterator[str]:
    """A compositor nobody sees. Gives the name of its socket."""
    # A name of this run's own: a compositor that was killed leaves its socket.
    name = f"race-bench-{os.getpid()}-{home.name}"
    socket = Path(os.environ["XDG_RUNTIME_DIR"]) / name
    command = ["kwin_wayland", "--virtual", "--no-lockscreen", "--no-global-shortcuts"]
    command += ["--width", "1920", "--height", "1200", "--socket", name]
    # kwin may have a file capability, and the kernel then forgets what `tied` asked for.
    # It ends with its session instead, and that ends with this script.
    command += ["--exit-with-session", f"tail --pid={os.getpid()} -f /dev/null"]
    with (home / "display.log").open("w") as log:
        display = subprocess.Popen(command, stdout=log, stderr=log, start_new_session=True)
        try:
            limit = time.monotonic() + 20
            while not socket.exists():
                if display.poll() is not None or time.monotonic() > limit:
                    raise Refused(f"the hidden display did not start, see {home}/display.log")
                time.sleep(0.05)
            yield name
        finally:
            stop(display, wait=0)
            socket.unlink(missing_ok=True)
            socket.with_name(f"{name}.lock").unlink(missing_ok=True)


def run_once(program: Path, sha: str, home: Path, args: argparse.Namespace) -> dict:
    """Run the plan. Returns the phases, and what else the run said. Its logs stay; the
    settings, which can be a user's, do not."""
    for name in ("config", "data", "state", "cache", "cwd"):
        (home / name).mkdir(parents=True, mode=0o700)
    try:
        config = os.open(
            home / "config" / "config.toml", os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o600
        )
        with os.fdopen(config, "w", encoding="utf-8") as file:
            file.write(args.settings)
        if not args.hidden:
            return follow(program, sha, home, args.hogs, dict(os.environ))
        with hidden_display(home) as display:
            env = os.environ | {"WAYLAND_DISPLAY": display}
            env.pop("DISPLAY", None)
            return follow(program, sha, home, args.hogs, env)
    finally:
        shutil.rmtree(home / "config", ignore_errors=True)


def follow(program: Path, sha: str, home: Path, hogs: int, user: dict) -> dict:
    """Start the program and do what its plan needs from outside, until it is through."""
    map_text = GHOST_MAP.read_text()
    maps = home / "data" / "ghost-maps"
    maps.mkdir()
    (maps / f"{rom_sha_of(map_text)}.toml").write_text(map_text)
    env = {k: v for k, v in user.items() if not k.startswith("RUSTYNES_")}
    env.update(
        RUSTYNES_CONFIG_DIR=str(home / "config"),
        RUSTYNES_DATA_DIR=str(home / "data"),
        XDG_CONFIG_HOME=str(home / "config"),
        XDG_DATA_HOME=str(home / "data"),
        XDG_STATE_HOME=str(home / "state"),
        XDG_CACHE_HOME=str(home / "cache"),
        RACE_BENCH_PLAN=",".join(PLAN),
    )
    load = Load(hogs)
    phases: dict[str, dict] = {}
    said: dict = {}
    line, watch = "", None
    with (home / "out").open("w") as out, (home / "err").open("w") as err:
        child = subprocess.Popen(
            tied([str(program), str(ROM)]),
            cwd=home / "cwd",
            env=env,
            stdout=out,
            stderr=err,
            start_new_session=True,
        )
    limit = time.monotonic() + RUN_SECONDS * 2 + 30
    try:
        with (home / "out").open(errors="replace") as read:
            while "done" not in said:
                part = read.readline()
                line += part
                if not line.endswith("\n"):
                    if child.poll() is not None and not part:
                        raise Refused(f"the program ended early ({child.returncode}), see {home}")
                    if time.monotonic() > limit:
                        raise Refused(f"the program did not get through its plan, see {home}")
                    time.sleep(0.02)
                    continue
                event, line = event_of(line, home), ""
                if "commit" in event:
                    if event["commit"] != sha:
                        raise Refused(f"the program is {event['commit']}, not {sha}")
                    err = (home / "err").read_text(errors="replace")
                    if any(words in err for words in NOT_TAKEN):
                        raise Refused(f"the program did not take the settings, see {home}/err")
                elif event and "commit" not in said:
                    raise Refused(f"the program does not say which commit it is, see {home}/out")
                if "begin" in event:
                    load.set(event["begin"].endswith("+load"))
                    # The warm-up is not looked at: the load of the phase before ends in it.
                    if watch is not None:
                        watch.end()
                    watch = None
                    if not event["begin"].endswith(("+load", "record")):
                        watch = IdleWatch(child.pid)
                if "phase" in event:
                    if watch is not None:
                        event["others"] = watch.cores()
                    if event["phase"].endswith("+load"):
                        load.check()
                    phases[event["phase"]] = event | {"said": said.get("said", "")}
                said.update(event)
    finally:
        if watch is not None:
            watch.end()
        load.set(False)
        stop(child)
    text = (home / "err").read_text(errors="replace")
    pacing = re.findall(r"^rustynes: (pacing = .*)$", text, re.M)
    return {"phases": phases, "problems": not_idle(phases), "pacing": pacing[-1] if pacing else "?"}


def event_of(line: str, home: Path) -> dict:
    """What the driver said in this line; nothing, if somebody else wrote it."""
    if not line.startswith(MARK):
        return {}
    try:
        event = json.loads(line.removeprefix(MARK))
    except ValueError:
        event = None
    if not isinstance(event, dict):
        raise Refused(f"the driver said something that makes no sense, see {home}/out")
    return event


def not_idle(phases: dict[str, dict]) -> list[str]:
    """What else ran in the phases that are measured on an idle machine."""
    others = {name: p.get("others") for name, p in phases.items() if not name.endswith("+load")}
    if unseen := [name for name, cores in others.items() if cores is None]:
        return [f"nothing says whether the machine was idle in '{unseen[0]}'"]
    most = max(((cores, name) for name, cores in others.items()), default=(0.0, ""))
    if most[0] <= QUIET_CORES:
        return []
    return [f"other programs used up to {most[0]:.1f} processors in an idle phase ('{most[1]}')"]


def rom_sha_of(map_text: str) -> str:
    return tomllib.loads(map_text)["rom_sha256"]


class IdleWatch:
    """What everything but one session uses, from three seconds after its start."""

    def __init__(self, session: int) -> None:
        self.session = session
        self.start: tuple[float, float, float] | None = None
        self.timer = threading.Timer(3.0, self.mark)
        self.timer.daemon = True
        self.timer.start()

    def now(self) -> tuple[float, float, float]:
        return time.monotonic(), cpu_seconds()[0], process_seconds(session_pids(self.session))

    def mark(self) -> None:
        self.start = self.now()

    def end(self) -> None:
        self.timer.cancel()

    def cores(self) -> float | None:
        """Processors in use, or None if it was not watched."""
        if self.start is None:
            return None
        now = self.now()
        seconds = max(now[0] - self.start[0], 0.1)
        return max(0.0, (now[1] - self.start[1]) - (now[2] - self.start[2])) / seconds


def session_pids(session: int) -> list[int]:
    pids = []
    for proc in Path("/proc").glob("[0-9]*"):
        with contextlib.suppress(OSError, IndexError, ValueError):
            if int((proc / "stat").read_text().rpartition(")")[2].split()[3]) == session:
                pids.append(int(proc.name))
    return pids


def stop(child: subprocess.Popen, wait: float = 10) -> None:
    """Let it end by itself, then make it: this child and what it started."""
    # Not SIGINT: what a shell starts in the background is deaf to it, children too.
    for sign in (None, signal.SIGTERM, signal.SIGKILL):
        if sign is not None:
            with contextlib.suppress(ProcessLookupError):
                os.killpg(child.pid, sign)
        with contextlib.suppress(subprocess.TimeoutExpired):
            child.wait(timeout=wait if sign is None else 10)
            return


# ---- The verdict ------------------------------------------------------------


def fps(phase: dict) -> float:
    return phase["frames"] / phase["seconds"]


def mean(values: list[float]) -> float:
    return sum(values) / len(values)


def not_a_race(run: dict, name: str) -> list[str]:
    """Why a run's phases are not what they are called."""
    wrong = []
    for phase in PLAN[1:]:
        got = run["phases"].get(phase)
        if got is None:
            wrong.append(f"{name}: '{phase}' is missing")
            continue
        if got["seconds"] <= 0:
            wrong.append(f"{name}: no time went by in '{phase}'")
            continue
        where = phase.removesuffix("+load")
        race = got["race"] or (where == "plain" and got["racing"] > 0)
        if race != (where != "plain"):
            wrong.append(
                f"{name}: '{phase}' had {'a' if race else 'no'} race running"
                f" (the window says: {got.get('said') or 'nothing'})"
            )
        if where != "plain" and got["racing"] < got["looks"]:
            wrong.append(f"{name}: the ghost was gone in part of '{phase}'")
        at_the_end = (got["docked"], got["popped"])
        # At every look, and when it was over.
        if got["window"] < got["looks"] or at_the_end != (
            where in ("docked", "popped"),
            where == "popped",
        ):
            wrong.append(f"{name}: the window was not as '{phase}' says")
        # The driver looks five times a second, at a redraw. Too seldom, and the window
        # was covered or on another desktop, where nothing is drawn. Only a race that was
        # slower than its plain game has an excuse: then that is what is wrong with it.
        seldom = got["looks"] < 3 * got["seconds"]
        if seldom and where != "plain" and (plain := run["phases"].get(plain_of(phase))):
            seldom = plain["seconds"] <= 0 or "fps" not in loss(got, plain)
        if got["looks"] < 8 or got["seconds"] > 15 or seldom:
            wrong.append(f"{name}: the window was hardly drawn in '{phase}'; keep it in sight")
        if fps(got) > CONSOLE_FPS * 1.05:
            wrong.append(
                f"{name}: the game ran too fast in '{phase}', {fps(got):.1f} frames a second"
            )
        if not got["audio"]:
            wrong.append(f"{name}: there was no sound output in '{phase}'")
    return wrong


def plain_of(phase: str) -> str:
    """The phase that measures this one: the plain game, with load or without."""
    return "plain+load" if phase.endswith("+load") else "plain"


def loss(got: dict, against: dict) -> dict[str, str]:
    """The figures in which one phase was worse than another, in words. Half a frame a
    second, one time drop and one gap in the sound are no difference, and neither is any
    speed at which the console itself runs."""
    lost = {}
    if fps(got) < CONSOLE_FPS * 0.99 and fps(got) < fps(against) - 0.5:
        lost["fps"] = f"{fps(got):.1f} frames a second, not {fps(against):.1f}"
    for what, words in (("drops", "time drops"), ("underruns", "gaps in the sound")):
        if got[what] > against[what] + 1:
            lost[what] = f"{got[what]} {words}, not {against[what]}"
    return lost


def together(runs: list[dict]) -> dict[str, dict]:
    """Per phase: the mean of the runs' speeds and percentiles, the worst of the rest. For
    the table, which is there to be read: the verdict looks at each run by itself."""
    out = {}
    for phase in PLAN[1:]:
        got = [r["phases"][phase] for r in runs]
        late = [100 * g["late"] / max(g["looks"], 1) for g in got if g["late"] is not None]
        out[phase] = {
            "fps": mean([fps(g) for g in got]),
            **{k: mean([g[k] for g in got]) for k in ("p50", "p95", "p99", "cost_p50")},
            **{k: max(g[k] for g in got) for k in ("max", "drops", "underruns")},
            "late": max(late) if late else None,
        }
    return out


# THE RULE (also in docs/performance.md; change both).
#
# 1. A run is void if a phase was not what it is called, or the machine was not idle where
#    it should have been. One void run voids the comparison.
# 2. A race is only ever compared with the plain game of the same run and the same load. It
#    lost there if it was worse in speed, time drops or gaps (`loss`), or if its ghost was
#    hidden for more than half the time.
# 3. The plain game, by which the races are measured, is compared with the base's: it lost
#    if in one of those figures it was worse than in every run of the base.
# 4. Only then are the runs of a build put together, phase by phase: lost in all of them is
#    lost, in none is kept, anything else is unclear.
# 5. The first of these that holds is the verdict:
#      void        a run is void
#      unclear     a build has one run; the plain game was not the same in two runs of a
#                  build, or not sound without load; v3.8.1, as the base, lost no race
#                  under load; a phase of the newer build is unclear
#      slower      a phase of the newer build is lost that the base did not lose
#      still slow  a race is lost, and the base lost it too
#      pass        nothing was lost
VOID, UNCLEAR, SLOWER, STILL_SLOW, PASS = "void", "unclear", "slower", "still slow", "pass"
STATUS = {VOID: 3, UNCLEAR: 3, SLOWER: BEHIND, STILL_SLOW: BEHIND, PASS: 0}
LOST, KEPT_UP = "lost", "kept"


def race_loss(run: dict, phase: str) -> dict[str, str]:
    """What a race lost against the plain game of its own run."""
    race = run["phases"][phase]
    lost = loss(race, run["phases"][plain_of(phase)])
    # A late ghost is not drawn, which is how the game keeps its speed. A race in which it
    # hardly ever is has been given up, not run.
    if race["late"] and race["late"] > 0.5 * race["looks"]:
        lost["late"] = (
            f"the ghost was hidden {100 * race['late'] / race['looks']:.0f} % of the time"
        )
    return lost


def plain_loss(run: dict, phase: str, base: list[dict]) -> dict[str, str]:
    """The figures in which the plain game was worse than in every run of the base."""
    each = [loss(run["phases"][phase], other["phases"][phase]) for other in base]
    return {what: words for what, words in each[0].items() if all(what in one for one in each)}


def combined(phase: str, losses: list[dict[str, str]]) -> tuple[str, str]:
    """One phase of a build in all its runs: lost, kept or unclear, and in words."""
    those = [lost for lost in losses if lost]
    if not those:
        return KEPT_UP, ""
    words = "; ".join(", ".join(lost.values()) for lost in those)
    said = f"'{phase}' lost in {len(those)} of {len(losses)} runs: {words}"
    return (LOST if len(those) == len(losses) else UNCLEAR), said


def verdict(base: list[dict], head: list[dict], known_slow: bool) -> tuple[str, list[str]]:
    """What the runs say, by the rule above, and why. `known_slow`: the base is v3.8.1."""
    void, unclear = [], []
    for name, runs in (("base", base), ("head", head)):
        if len(runs) < 2:
            unclear.append(f"{name}: one run cannot show that another would say the same")
        for run in runs:
            void += not_a_race(run, name) + [f"{name}: {p}" for p in run["problems"]]
    if void:
        return VOID, void
    if unclear:
        return UNCLEAR, unclear
    for name, runs in (("base", base), ("head", head)):
        for phase in PLAN[1:3]:
            speeds = [fps(run["phases"][phase]) for run in runs]
            # A build that cannot keep up does not fail to by the same amount each time.
            if max(speeds) - min(speeds) > max(1.0, 0.1 * (CONSOLE_FPS - mean(speeds))):
                unclear.append(
                    f"{name}: the plain game was not the same in each run, '{phase}':"
                    f" {min(speeds):.1f} to {max(speeds):.1f} frames a second"
                )
    # Of the newer build, the comparison with the base says it.
    console = {"frames": CONSOLE_FPS, "seconds": 1, "drops": 0, "underruns": 0}
    if bad := [lost for run in base if (lost := loss(run["phases"]["plain"], console))]:
        words = ", ".join(bad[0].values())
        unclear.append(f"base: even without load the plain game was not sound: {words}")
    races = {
        name: {p: combined(p, [race_loss(run, p) for run in runs]) for p in PLAN[3:]}
        for name, runs in (("base", base), ("head", head))
    }
    slowed = any(got == LOST for p, (got, _) in races["base"].items() if p.endswith("+load"))
    if known_slow and not slowed:
        unclear.append("the load did not slow the races of v3.8.1 either, so it shows nothing")
    plain = {p: combined(p, [plain_loss(run, p, base) for run in head]) for p in PLAN[1:3]}
    lost, new = [], False
    for phase, (got, words) in (plain | races["head"]).items():
        before = phase in races["base"] and races["base"][phase][0] == LOST
        words += " (compared with the base)" * (phase in plain) + " (in the base too)" * before
        if got == LOST:
            lost.append(words)
            new = new or not before
        elif got == UNCLEAR:
            unclear.append(words)
    if unclear:
        return UNCLEAR, unclear + lost
    if lost:
        return (SLOWER if new else STILL_SLOW), lost
    good = ["every race ran as fast as the plain game of the same run and load"]
    if not slowed:
        good.append("the load is not known to slow any race: the base's kept up as well")
    return PASS, good


def table(base: dict[str, dict], head: dict[str, dict]) -> str:
    rows = [
        f"{'phase':<12} {'build':<5} {'fps':>6} {'drops':>5} {'gaps':>5}"
        f" {'p50':>6} {'p95':>6} {'p99':>6} {'max':>7} {'cost':>6} {'ghost late':>10}"
    ]
    for phase in PLAN[1:]:
        for name, both in (("base", base), ("head", head)):
            g = both[phase]
            late = "-" if phase.startswith("plain") else "n/a"
            if g["late"] is not None and late != "-":
                late = f"{g['late']:.0f} %"
            rows.append(
                f"{phase if name == 'base' else '':<12} {name:<5} {g['fps']:>6.1f}"
                f" {g['drops']:>5} {g['underruns']:>5} {g['p50']:>6.1f} {g['p95']:>6.1f}"
                f" {g['p99']:>6.1f} {g['max']:>7.1f} {g['cost_p50']:>6.2f} {late:>10}"
            )
    rows.append(
        "fps, p50, p95, p99 and cost: mean of the runs. drops (the game skipped time), gaps"
        " (the\nsound ran dry) and max: the worst run. p50 to max: ms between two frames;"
        " a pause that\ncounts as a drop is not in them. cost: ms to make one frame."
        " ghost late: share of the time\nthe ghost was hidden because it was behind;"
        " n/a where a build holds the game up instead."
    )
    return "\n".join(rows)


# ---- The command ------------------------------------------------------------


def user_config() -> Path:
    home = os.environ.get("XDG_CONFIG_HOME") or str(Path.home() / ".config")
    return Path(home) / "rustynes" / "config.toml"


def digest(path: Path) -> str | None:
    with contextlib.suppress(FileNotFoundError):
        return hashlib.sha256(path.read_bytes()).hexdigest()
    return None


def uncommitted() -> bool:
    return bool(git("status", "--porcelain", "--untracked-files=no").strip())


def arguments() -> argparse.Namespace:
    parser = argparse.ArgumentParser(
        description=(__doc__ or "").split("\n\n", 1)[0],
        epilog="See the head of this file for what it does and what it cannot show.",
    )
    parser.add_argument("--base", default=KNOWN_SLOW, help="the older commit (default: v3.8.1)")
    parser.add_argument("--head", default="HEAD", help="the newer commit (default: %(default)s)")
    parser.add_argument("--build-only", action="store_true", help="build both and stop")
    parser.add_argument("--jobs", type=int, default=os.cpu_count() or 4, help="build jobs")
    parser.add_argument("--hogs", type=int, default=os.cpu_count() or 4, help="busy processes")
    parser.add_argument("--repeat", type=int, default=2, help="runs of each build (default: 2)")
    parser.add_argument("--config", type=Path, help="a config.toml to take the settings from")
    parser.add_argument("--hidden", action="store_true", help="on a hidden display; no verdict")
    parser.add_argument("--allow-busy", action="store_true", help="run anyway; no verdict")
    return parser.parse_args()


def prepare(args: argparse.Namespace) -> None:
    """All that can be found wrong before a race is run, the quick things first. Adds to
    `args`: the settings, the commits, the programs, why the machine is busy, a folder for
    the logs and the hash of the user's own settings."""
    needed = ["setpriv", "tail", HOG[0]] + ["kwin_wayland"] * args.hidden
    if missing := [name for name in needed if shutil.which(name) is None]:
        raise Refused(f"this script needs {', '.join(missing)}")
    if not sys.platform.startswith("linux"):
        raise Refused("this script reads /proc, so it needs Linux")
    if args.hidden and not os.environ.get("XDG_RUNTIME_DIR"):
        raise Refused("--hidden needs XDG_RUNTIME_DIR, where the display's socket goes")
    if args.repeat < 1 or args.hogs < 1 or args.jobs < 1:
        raise Refused("--repeat, --hogs and --jobs are at least 1")
    # What would only be found after ten minutes of building.
    for file in (DRIVER, ROM, GHOST_MAP):
        if not file.is_file():
            raise Refused(f"{file} is missing")
    if not args.build_only:
        alone()
    limit = quiet_load()
    if limit != QUIET_LOAD:
        print(f"QUIET_LOAD: a load average up to {limit} counts as quiet, not {QUIET_LOAD}")
    try:
        text = args.config.read_text(encoding="utf-8") if args.config else ""
    except (OSError, UnicodeDecodeError) as e:
        raise Refused(f"cannot read --config: {e}") from None
    args.settings = to_toml(settings_from(text))
    if args.config:
        taken = [f"{t}.{k}" for t, kept in taken_from(read_settings(text)).items() for k in kept]
        print(f"Settings taken from {args.config}: {', '.join(sorted(taken)) or 'none'}")
    args.commits = {"base": resolve(args.base), "head": resolve(args.head)}
    if args.commits["base"] == args.commits["head"]:
        raise Refused("base and head are the same commit")
    if uncommitted():
        print("Note: this checkout has changes that are in no commit, and so in no build")
    args.store = ROOT / "target" / "race-bench"
    args.programs = {n: build(n, sha, args.store, args.jobs) for n, sha in args.commits.items()}
    if args.build_only:
        return
    alone()
    args.busy = busy_reasons(limit)
    if args.busy and not args.allow_busy:
        raise Busy("the machine is busy:\n  - " + "\n  - ".join(args.busy))
    args.user_config = digest(user_config())
    args.logs = Path(tempfile.mkdtemp(prefix="run-", dir=args.store))


def alone() -> None:
    if running := others_running():
        raise Refused(f"another RustyNES is open: {', '.join(running)}. Close it first")


def measure(args: argparse.Namespace) -> int:
    """All runs, the table and the verdict. Returns the exit status."""
    commits = args.commits
    order = (["base", "head", "head", "base"] * args.repeat)[: 2 * args.repeat]
    print(
        f"{len(order)} runs, about {RUN_SECONDS * len(order) / 60:.0f} minutes, half of it with"
        f" {args.hogs} busy processes.\nLeave the computer alone and the window in sight."
    )
    started = time.monotonic()
    runs: dict[str, list[dict]] = {"base": [], "head": []}
    logs = args.logs
    for n, name in enumerate(order, 1):
        print(f"  run {n} of {len(order)}: {name}", flush=True)
        run = run_once(args.programs[name], commits[name], logs / f"{n}-{name}", args)
        # Opened in the meantime, it had its share of the machine.
        alone()
        runs[name].append(run)
    minutes = (time.monotonic() - started) / 60
    if digest(user_config()) != args.user_config:
        print(f"WARNING: {user_config()} changed during the runs")
    (logs / "result.json").write_text(json.dumps({"commits": commits, "runs": runs}, indent=1))
    print(f"\nbase {commits['base'][:12]} ({args.base}), head {commits['head'][:12]} ({args.head})")
    for name, both in runs.items():
        # A build that cannot keep up may leave the display's rhythm for the clock's.
        print(f"{name}: " + "; ".join(sorted({r["pacing"] for r in both})))
    print(f"{minutes:.1f} minutes; logs: {logs}\n")
    if not any(not_a_race(r, "") for both in runs.values() for r in both):
        print(table(together(runs["base"]), together(runs["head"])) + "\n")
    word, why = verdict(runs["base"], runs["head"], commits["base"] == KNOWN_SLOW)
    if args.busy or args.hidden:
        because = args.busy + ["this was a hidden display"] * args.hidden
        print("NOT A MEASUREMENT: " + "; ".join(because))
        print(f"(the rule said: {word}: {'; '.join(why)})")
        return 3
    print({0: "PASS", BEHIND: "FAIL", 3: "NO VERDICT"}[STATUS[word]] + f" ({word})")
    print("\n".join(f"  - {reason}" for reason in why))
    return STATUS[word]


def command() -> int:
    """The whole of it. Whatever goes wrong, foreseen or not, is never a result: until the
    first run it is a refusal, and from then on it is no verdict."""
    status = 2
    try:
        args = arguments()
        # A log that is read while this runs.
        sys.stdout.reconfigure(line_buffering=True)
        prepare(args)
        if args.build_only:
            print(f"Built, see {args.store}/*/proof.diff for what differs. No race was run.")
            return 0
        status = 3
        return measure(args)
    except KeyboardInterrupt:
        return 130
    except Busy as busy:
        print(f"NO VERDICT, nothing was run: {busy}")
        return 3
    except Refused as refused:
        why = str(refused)
    except Exception as unforeseen:
        traceback.print_exc()
        why = f"unforeseen, see above: {type(unforeseen).__name__}"
    begins = (
        "race_bench: nothing was run" if status == 2 else "race_bench: NO VERDICT, a run failed"
    )
    print(f"{begins}: {why}", file=sys.stderr)
    return status


def ended(signum: int, _frame: object) -> None:
    """End as after an error, so that what was started and copied goes too."""
    sys.exit(128 + signum)


if __name__ == "__main__":
    signal.signal(signal.SIGTERM, ended)
    signal.signal(signal.SIGHUP, ended)
    sys.exit(command())
