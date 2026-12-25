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
    are built as a release is (``--release``, ``--features full``, the baseline CPU),
    without the profile-guided step some release archives add. A commit's build is
    kept under ``target/race-bench/`` and used again while the driver is the same.

What is run
    The game is ``tests/roms/ghost/ghost_demo.nes`` with its ghost map, the same for
    both, steered by the driver. Settings and data are the program's own defaults in a
    folder of this run; ``--config FILE`` uses a copy of yours, without the
    achievements account, network settings and recent files. Your own
    ``config.toml`` is never opened for writing, and its hash is compared at the end.
    Two runs of each build, in the order base, head, head, base.

The verdict (exit status)
    0  the newer build keeps up in every race
    1  it does not
    2  nothing was run: another RustyNES is open, a build or an argument is wrong
    3  no verdict, and why: the machine was busy, two runs of one build disagree, or
       the base was not slowed by the load either, so that the load proves nothing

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
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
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
QUIET_LOAD = float(os.environ.get("QUIET_LOAD", "1.5"))
# Of the processors, while an idle phase is measured, by anything but the program.
QUIET_CORES = 2.0


class Refused(Exception):
    """Nothing was measured (exit 2)."""


def git(*args: str, cwd: Path = ROOT) -> str:
    done = subprocess.run(["git", *args], cwd=cwd, capture_output=True, text=True)
    if done.returncode:
        raise Refused(f"git {' '.join(args)}: {done.stderr.strip()}")
    return done.stdout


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
    diff = git("diff", "--unified=0", cwd=tree)
    changed = [
        line
        for line in diff.splitlines()
        if line[:1] in "+-" and not line.startswith(("+++", "---"))
    ]
    if changed != ["+" + HOOK.rstrip("\n"), "+", "+" + MODULE.rstrip("\n")]:
        raise Refused("the build tree changes more than two lines:\n" + diff)
    return diff


def build(name: str, commit: str, store: Path, jobs: int) -> Path:
    """The program at `commit` with the driver. Built once, then kept."""
    sha = git("rev-parse", "--verify", f"{commit}^{{commit}}").strip()
    # The recipe is part of the name: another one is another build.
    race_mod = git("show", f"{sha}:crates/rustynes-frontend/src/race/mod.rs")
    driver = driver_for(race_mod)
    host = re.search(r"^host: (\S+)$", run_text("rustc", "-vV"), re.M)
    if host is None:
        raise Refused("rustc does not say what it builds for")
    triple = host.group(1)
    flags = "-C target-cpu=x86-64" if triple.startswith("x86_64") else "-C target-cpu=generic"
    recipe = "\n".join([driver, HOOK, MODULE, triple, flags, "release full"])
    key = f"{sha[:12]}-{hashlib.sha256(recipe.encode()).hexdigest()[:8]}"
    home = store / key
    program = home / "rustynes"
    if program.exists() and (home / "proof.diff").exists():
        print(f"{name}: {commit} = {sha[:12]}, built before ({key})")
        return program
    print(f"{name}: {commit} = {sha[:12]}, building; this takes a while")
    home.mkdir(parents=True, exist_ok=True)
    tree = home / "tree"
    if tree.exists():
        subprocess.run(["git", "worktree", "remove", "--force", str(tree)], cwd=ROOT)
    git("worktree", "add", "--detach", str(tree), sha)
    try:
        (tree / HOST).write_text(with_hook((tree / HOST).read_text()))
        (tree / GUEST).parent.mkdir(exist_ok=True)
        (tree / GUEST).write_text(driver)
        diff = prove(tree, driver)
        env = dict(
            os.environ,
            CARGO_TARGET_DIR=str(home / "target"),
            CARGO_BUILD_JOBS=str(jobs),
            RACE_BENCH_COMMIT=sha,
            # A release is built for the baseline; the variable goes before what a
            # user's own cargo settings ask for.
            RUSTFLAGS=flags,
        )
        command = ["cargo", "build", "--locked", "--release", "-p", "rustynes-frontend"]
        command += ["--features", "full", "--target", triple]
        with (home / "build.log").open("w") as log:
            built = subprocess.run(command, cwd=tree, env=env, stdout=log, stderr=log)
        if built.returncode:
            raise Refused(f"{name}: the build failed, see {home / 'build.log'}")
        prove(tree, driver)
        shutil.copy2(home / "target" / triple / "release" / "rustynes", program)
        (home / "proof.diff").write_text(f"commit {sha}\n{command}\nRUSTFLAGS={flags}\n\n{diff}")
    finally:
        subprocess.run(["git", "worktree", "remove", "--force", str(tree)], cwd=ROOT)
        shutil.rmtree(home / "target", ignore_errors=True)
    return program


def run_text(*command: str) -> str:
    return subprocess.run(command, capture_output=True, text=True, check=True).stdout


# ---- The machine ------------------------------------------------------------


def others_running() -> list[str]:
    """Every RustyNES process."""
    found = []
    for proc in Path("/proc").glob("[0-9]*"):
        with contextlib.suppress(OSError):
            # The kernel's name for it, and the file it runs, renamed or not.
            comm = (proc / "comm").read_text().strip()
            exe = Path(os.readlink(proc / "exe")).name.removesuffix(" (deleted)")
            if comm == "rustynes" or exe == "rustynes":
                found.append(f"{comm} ({proc.name})")
    return found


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


def busy_reasons(seconds: float = 3.0) -> list[str]:
    """Why this machine is not quiet enough to start."""
    reasons = []
    load = os.getloadavg()[0]
    if load > QUIET_LOAD:
        reasons.append(f"the load average is {load:.2f} (limit {QUIET_LOAD}, QUIET_LOAD)")
    before = cpu_seconds()[0]
    time.sleep(seconds)
    cores = (cpu_seconds()[0] - before) / seconds
    if cores > QUIET_CORES:
        reasons.append(f"other programs use {cores:.1f} processors (limit {QUIET_CORES})")
    return reasons


# ---- One run ----------------------------------------------------------------

# Hardcore mode allows no races, and is on until the player turns it off, account or not.
NO_HARDCORE = "\n[retroachievements]\nhardcore = false\n"


def settings_from(text: str) -> str:
    """A user's `config.toml` for a run: silent, and without account, network and files."""
    kept, skip = [], False
    for line in text.splitlines():
        table = re.match(r"\s*\[+\s*([A-Za-z_]+)", line)
        if table:
            skip = table.group(1) in ("retroachievements", "netplay", "recent_roms")
        if not skip:
            kept.append(re.sub(r"^(\s*volume\s*=\s*).*", r"\g<1>0.0", line))
    return "\n".join(kept) + "\n" + NO_HARDCORE


class Load:
    """As many busy processes as asked for, while it is on."""

    def __init__(self, hogs: int) -> None:
        self.hogs, self.running = hogs, []

    def set(self, on: bool) -> None:
        if on and not self.running:
            for _ in range(self.hogs):
                hog = ["sha256sum", "/dev/zero"]
                self.running.append(subprocess.Popen(hog, stdout=subprocess.DEVNULL))
        if not on:
            for hog in self.running:
                hog.kill()
            for hog in self.running:
                hog.wait()
            self.running = []


def run_once(program: Path, sha: str, home: Path, args: argparse.Namespace) -> dict:
    """Run the plan. Returns the phases, and what else the run said."""
    for name in ("config", "data", "state", "cache", "cwd"):
        (home / name).mkdir(parents=True, mode=0o700)
    settings = "welcome_shown = true\n" + NO_HARDCORE
    if args.config:
        settings = settings_from(args.config.read_text())
    config = home / "config" / "config.toml"
    config.touch(mode=0o600)
    config.write_text(settings)
    rom_sha = hashlib.sha256(ROM.read_bytes()).hexdigest()
    map_text = GHOST_MAP.read_text()
    maps = home / "data" / "ghost-maps"
    maps.mkdir()
    (maps / f"{rom_sha_of(map_text) or rom_sha}.toml").write_text(map_text)
    env = {k: v for k, v in os.environ.items() if not k.startswith("RUSTYNES_")}
    env.update(
        RUSTYNES_CONFIG_DIR=str(home / "config"),
        RUSTYNES_DATA_DIR=str(home / "data"),
        XDG_CONFIG_HOME=str(home / "config"),
        XDG_DATA_HOME=str(home / "data"),
        XDG_STATE_HOME=str(home / "state"),
        XDG_CACHE_HOME=str(home / "cache"),
        RACE_BENCH_PLAN=",".join(PLAN),
    )
    command = [str(program), str(ROM)]
    if args.hidden:
        start = home / "start.sh"
        start.write_text(
            f"#!/bin/sh\nunset DISPLAY\nexec '{program}' '{ROM}' > '{home}/out' 2> '{home}/err'\n"
        )
        start.chmod(0o700)
        command = ["kwin_wayland", "--virtual", "--no-lockscreen", "--no-global-shortcuts"]
        command += ["--width", "1920", "--height", "1200", "--socket", f"race-bench-{os.getpid()}"]
        command += ["--exit-with-session", str(start)]
    (home / "out").touch()
    load = Load(args.hogs)
    phases: dict[str, dict] = {}
    said: dict = {}
    streams = (
        {}
        if args.hidden
        else {
            "stdout": (home / "out").open("w"),
            "stderr": (home / "err").open("w"),
        }
    )
    compositor = (home / "display.log").open("w") if args.hidden else None
    child = subprocess.Popen(
        command,
        cwd=home / "cwd",
        env=env,
        start_new_session=True,
        **(streams or {"stdout": compositor, "stderr": compositor}),
    )
    limit = time.monotonic() + RUN_SECONDS * 2 + 30
    read = (home / "out").open()
    line, idle_mark = "", None
    try:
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
            message, line = line.strip(), ""
            if not message.startswith("{"):
                continue
            event = json.loads(message)
            if "commit" in event and event["commit"] != sha:
                raise Refused(f"the program is {event['commit']}, not {sha}")
            if "begin" in event:
                load.set(event["begin"].endswith("+load"))
                # The warm-up is not looked at: the load of the phase before ends in it.
                idle_mark = None
                if not event["begin"].endswith(("+load", "record")):
                    idle_mark = IdleWatch(child.pid)
            if "phase" in event:
                if idle_mark is not None:
                    cores = idle_mark.cores()
                    event["others"] = cores
                phases[event["phase"]] = event | {"said": said.get("said", "")}
            said.update(event)
    finally:
        load.set(False)
        stop(child)
        for stream in (*streams.values(), compositor):
            if stream is not None:
                stream.close()
        read.close()
    err = (home / "err").read_text(errors="replace")
    pacing = re.findall(r"^rustynes: (pacing = .*)$", err, re.M)
    return {"phases": phases, "problems": not_idle(phases), "pacing": pacing[-1] if pacing else "?"}


def not_idle(phases: dict[str, dict]) -> list[str]:
    """What else ran in the phases that are measured on an idle machine."""
    most = max((p.get("others", 0.0), name) for name, p in phases.items())
    if most[0] <= QUIET_CORES:
        return []
    return [f"other programs used up to {most[0]:.1f} processors in an idle phase ('{most[1]}')"]


def rom_sha_of(map_text: str) -> str | None:
    found = re.search(r'^rom_sha256 = "([0-9a-f]{64})"$', map_text, re.M)
    return found.group(1) if found else None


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

    def cores(self) -> float:
        if self.start is None:
            return 0.0
        now = self.now()
        seconds = max(now[0] - self.start[0], 0.1)
        return max(0.0, (now[1] - self.start[1]) - (now[2] - self.start[2])) / seconds


def session_pids(session: int) -> list[int]:
    pids = []
    for proc in Path("/proc").glob("[0-9]*"):
        with contextlib.suppress(OSError, IndexError):
            if int((proc / "stat").read_text().rpartition(")")[2].split()[3]) == session:
                pids.append(int(proc.name))
    return pids


def stop(child: subprocess.Popen) -> None:
    """Let it end by itself, then make it: this child and what it started."""
    for sign in (None, signal.SIGINT, signal.SIGKILL):
        if sign is not None:
            with contextlib.suppress(ProcessLookupError):
                os.killpg(child.pid, sign)
        with contextlib.suppress(subprocess.TimeoutExpired):
            child.wait(timeout=10)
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
        where = phase.removesuffix("+load")
        if got["race"] != (where != "plain"):
            wrong.append(
                f"{name}: '{phase}' had {'a' if got['race'] else 'no'} race running"
                f" (the window says: {got.get('said') or 'nothing'})"
            )
        if where != "plain" and got["racing"] < got["looks"]:
            wrong.append(f"{name}: the ghost was gone in part of '{phase}'")
        if got["popped"] != (where == "popped") or got["docked"] != (where in ("docked", "popped")):
            wrong.append(f"{name}: the window was not as '{phase}' says")
        # The driver looks five times a second, at a redraw. Too seldom, and the window
        # was covered or on another desktop, where nothing is drawn.
        if got["looks"] < 8 or got["seconds"] > 15:
            wrong.append(f"{name}: the window was hardly drawn in '{phase}'; keep it in sight")
        if not got["audio"]:
            wrong.append(f"{name}: there was no sound output in '{phase}'")
    return wrong


def behind(race: dict, plain: dict) -> list[str]:
    """What a race lost, of the figures of one phase in all runs. The game without a race
    under the same load is the measure: the race may cost nothing the player notices."""
    lost = []
    if race["fps"] < CONSOLE_FPS * 0.99 and race["fps"] < plain["fps"] - 0.5:
        lost.append(f"{race['fps']:.1f} frames a second")
    for what, words in (("drops", "time drops"), ("underruns", "gaps in the sound")):
        if race[what] > plain[what] + 1:
            lost.append(f"{race[what]:g} {words}")
    return lost


def together(runs: list[dict]) -> dict[str, dict]:
    """Per phase: the mean of the runs' speeds and percentiles, the worst of the rest."""
    out = {}
    for phase in PLAN[1:]:
        got = [r["phases"][phase] for r in runs]
        late = [100 * g["late"] / max(g["looks"], 1) for g in got if g["late"] is not None]
        out[phase] = {
            "fps": mean([fps(g) for g in got]),
            "spread": max(fps(g) for g in got) - min(fps(g) for g in got),
            **{k: mean([g[k] for g in got]) for k in ("p50", "p95", "p99", "cost_p50")},
            **{k: max(g[k] for g in got) for k in ("max", "drops", "underruns")},
            "late": max(late) if late else None,
        }
    return out


def verdict(base: list[dict], head: list[dict], needs_slow_base: bool) -> tuple[int, list[str]]:
    """(exit status, why)."""
    wrong = []
    for name, runs in (("base", base), ("head", head)):
        for run in runs:
            wrong += not_a_race(run, name) + [f"{name}: {p}" for p in run["problems"]]
    if wrong:
        return 3, wrong
    was, now = together(base), together(head)
    for name, both in (("base", was), ("head", now)):
        for phase, got in both.items():
            # A build that cannot keep up does not fail to by the same amount each time.
            allowed = max(1.0, 0.1 * (CONSOLE_FPS - got["fps"]))
            if got["spread"] > allowed:
                wrong.append(
                    f"{name}: the runs differ by {got['spread']:.1f} frames a second in '{phase}'"
                )
    if wrong:
        return 3, wrong
    slow = [p for p in PLAN if p.endswith("+load") and p[:5] != "plain"]
    if needs_slow_base and not any(behind(was[p], was["plain+load"]) for p in slow):
        return 3, ["the load did not slow the base's races either, so it shows nothing"]
    lost = []
    for phase in PLAN[3:]:
        plain = now["plain+load" if phase.endswith("+load") else "plain"]
        if why := behind(now[phase], plain):
            lost.append(f"'{phase}' lost against the plain game: {', '.join(why)}")
    if lost:
        return 1, lost
    return 0, ["every race ran as fast as the plain game under the same load"]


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


def main() -> int:
    parser = argparse.ArgumentParser(
        description=(__doc__ or "").split("\n\n", 1)[0],
        epilog="See the head of this file for what it does and what it cannot show.",
    )
    parser.add_argument("--base", default="v3.8.1", help="the older commit (default: %(default)s)")
    parser.add_argument("--head", default="HEAD", help="the newer commit (default: %(default)s)")
    parser.add_argument("--build-only", action="store_true", help="build both and stop")
    parser.add_argument("--jobs", type=int, default=os.cpu_count() or 4, help="build jobs")
    parser.add_argument("--hogs", type=int, default=os.cpu_count() or 4, help="busy processes")
    parser.add_argument("--repeat", type=int, default=2, help="runs of each build (default: 2)")
    parser.add_argument("--config", type=Path, help="a config.toml to take the settings from")
    parser.add_argument("--hidden", action="store_true", help="on a hidden display; no verdict")
    parser.add_argument("--allow-busy", action="store_true", help="run anyway; no verdict")
    args = parser.parse_args()
    # A log that is read while this runs.
    sys.stdout.reconfigure(line_buffering=True)
    if not sys.platform.startswith("linux"):
        raise Refused("this script reads /proc, so it needs Linux")
    if args.repeat < 1 or args.hogs < 1 or args.jobs < 1:
        raise Refused("--repeat, --hogs and --jobs are at least 1")
    if args.config and not args.config.is_file():
        raise Refused(f"there is no {args.config}")
    store = ROOT / "target" / "race-bench"
    commits = {}
    programs = {}
    for name, commit in (("base", args.base), ("head", args.head)):
        commits[name] = git("rev-parse", "--verify", f"{commit}^{{commit}}").strip()
        programs[name] = build(name, commit, store, args.jobs)
    if commits["base"] == commits["head"]:
        raise Refused("base and head are the same commit")
    if args.build_only:
        print(f"Built. What differs from each commit: {store}/*/proof.diff")
        return 0
    if running := others_running():
        raise Refused(f"another RustyNES is open: {', '.join(running)}. Close it first")
    busy = busy_reasons()
    if busy and not args.allow_busy:
        print("NO VERDICT, nothing was run: the machine is busy.")
        print("\n".join(f"  - {reason}" for reason in busy))
        return 3
    order = (["base", "head", "head", "base"] * args.repeat)[: 2 * args.repeat]
    print(
        f"{len(order)} runs, about {RUN_SECONDS * len(order) / 60:.0f} minutes, half of it with"
        f" {args.hogs} busy processes.\nLeave the computer alone and the window in sight."
    )
    before = digest(user_config())
    started = time.monotonic()
    runs: dict[str, list[dict]] = {"base": [], "head": []}
    logs = Path(tempfile.mkdtemp(prefix="run-", dir=store))
    for n, name in enumerate(order, 1):
        print(f"  run {n} of {len(order)}: {name}", flush=True)
        if running := others_running():
            raise Refused(f"another RustyNES was opened: {', '.join(running)}")
        run = run_once(programs[name], commits[name], logs / f"{n}-{name}", args)
        runs[name].append(run)
        # Logs stay; the copy of a user's settings does not.
        shutil.rmtree(logs / f"{n}-{name}" / "config", ignore_errors=True)
    minutes = (time.monotonic() - started) / 60
    if digest(user_config()) != before:
        print(f"WARNING: {user_config()} changed during the runs")
    (logs / "result.json").write_text(json.dumps({"commits": commits, "runs": runs}, indent=1))
    print(f"\nbase {commits['base'][:12]} ({args.base}), head {commits['head'][:12]} ({args.head})")
    for name, both in runs.items():
        # A build that cannot keep up may leave the display's rhythm for the clock's.
        print(f"{name}: " + "; ".join(sorted({r["pacing"] for r in both})))
    print(f"{minutes:.1f} minutes; logs: {logs}\n")
    if not any(not_a_race(r, "") for both in runs.values() for r in both):
        print(table(together(runs["base"]), together(runs["head"])) + "\n")
    status, why = verdict(runs["base"], runs["head"], args.base == "v3.8.1")
    if busy or args.hidden:
        because = busy if busy else ["this was a hidden display"]
        found = {0: "keeps up", 1: "falls behind", 3: "no verdict"}[status]
        print("NOT A MEASUREMENT: " + "; ".join(because))
        print(f"(the rules said: {found}: {'; '.join(why)})")
        return 3
    print({0: "PASS", 1: "FAIL", 3: "NO VERDICT"}[status])
    print("\n".join(f"  - {reason}" for reason in why))
    return status


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Refused as refused:
        print(f"race_bench: {refused}", file=sys.stderr)
        sys.exit(2)
    except KeyboardInterrupt:
        sys.exit(130)
