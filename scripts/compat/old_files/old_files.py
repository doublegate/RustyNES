#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Load what released versions saved with this checkout, in every host. See README.md.

    python3 scripts/compat/old_files/old_files.py --work DIR v3.8.2 v3.8.3
    python3 scripts/compat/old_files/old_files.py --work DIR --read-only v3.8.3
"""

from __future__ import annotations

import argparse
import collections
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

import images

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]


def run(*command: object, **how) -> None:
    print("+", *command, flush=True)
    subprocess.run([str(part) for part in command], check=True, **how)


def has_datach_record(source: Path) -> bool:
    """Whether the phones' bridge of that version keeps the Datach's shared memory (v3.8.3)."""
    bridge = source / "crates/rustynes-mobile/src/lib.rs"
    return "fn open_main_unit" in bridge.read_text(encoding="utf-8")


def build(source: Path, name: str, work: Path) -> None:
    """The driver and the libretro core of `source`, as `bin/<name>/`."""
    out, crate = work / "bin" / name, work / "driver"
    shutil.rmtree(crate, ignore_errors=True)
    shutil.copytree(HERE / "driver", crate)
    manifest = (crate / "Cargo.toml.in").read_text(encoding="utf-8")
    (crate / "Cargo.toml").write_text(manifest.replace("@SRC@", str(source)), encoding="utf-8")
    shutil.copy(source / "Cargo.lock", crate)
    # A folder for each: cargo takes the crates of one checkout for those of another.
    target = work / "target"
    shutil.rmtree(target, ignore_errors=True)
    env = os.environ | {"CARGO_TARGET_DIR": str(target), "CARGO_INCREMENTAL": "0"}
    env["CARGO_PROFILE_DEV_DEBUG"] = "0"
    flags = "--cfg unit" if has_datach_record(source) else ""
    run("cargo", "build", cwd=crate, env=env | {"RUSTFLAGS": flags})
    run("cargo", "build", "-p", "rustynes-libretro", cwd=source, env=env)
    out.mkdir(parents=True, exist_ok=True)
    shutil.copy(target / "debug/old-files-driver", out)
    shutil.copy(target / "debug/librustynes.so", out)
    shutil.rmtree(target)


def hosts(mode: str, name: str, work: Path, files: Path) -> str:
    """Run both hosts of build `name` over `files`; what they print."""
    built, home = work / "bin" / name, work / "home"
    home.mkdir(exist_ok=True)
    # The player's own settings and saves are nobody's business here.
    env = os.environ | {"HOME": str(home)}
    env |= {f"XDG_{kind}_HOME": str(home / kind) for kind in ("CONFIG", "DATA", "CACHE", "STATE")}
    said = ""
    for command in (
        [built / "old-files-driver", mode, work / "images", files],
        [sys.executable, HERE / "libretro_host.py", mode, built / "librustynes.so"]
        + [work / "images", files],
    ):
        print("+", *command, flush=True)
        done = subprocess.run(command, env=env, check=True, stdout=subprocess.PIPE, text=True)
        said += done.stdout
    return said


def table(tag: str, said: str) -> bool:
    """Print what became of the files of `tag`; whether nothing is DIFFERENT."""
    groups: dict[tuple[str, str], list[str]] = collections.defaultdict(list)
    for line in said.splitlines():
        name, what, verdict = line.split("\t", 2)
        groups[what, re.sub(r"\S*/\S+\.\w+", "<file>", verdict)[:230]].append(name)
    print(f"\n== files of {tag}")
    for (what, verdict), names in sorted(groups.items()):
        plain = verdict in ("same", "none", "plays") or len(names) > 40
        print(f"{what:24}|{len(names):4}| {verdict}" + ("" if plain else " :: " + " ".join(names)))
    return not any("DIFFERENT" in verdict or "PANIC" in verdict for _, verdict in groups)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawTextHelpFormatter)
    parser.add_argument("tags", nargs="+", help="released versions, v3.8.0 or newer")
    parser.add_argument("--work", type=Path, required=True, help="a folder of its own; about 10 GB")
    parser.add_argument("--every-mapper", action="store_true", help="an image for each number too")
    parser.add_argument("--read-only", action="store_true", help="the files are there: only read")
    args = parser.parse_args()
    work = args.work.resolve()
    work.mkdir(parents=True, exist_ok=True)
    if not args.read_only:
        shutil.rmtree(work / "images", ignore_errors=True)
        images.build(work / "images", args.every_mapper)
        for tag in args.tags:
            source = work / "source"
            run("git", "-C", ROOT, "worktree", "add", "--detach", source, tag)
            try:
                build(source, tag, work)
            finally:
                run("git", "-C", ROOT, "worktree", "remove", "--force", source)
            shutil.rmtree(work / "files" / tag, ignore_errors=True)
            (work / "files" / tag).mkdir(parents=True)
            print(hosts("write", tag, work, work / "files" / tag), end="")
    build(ROOT, "here", work)
    good = [table(tag, hosts("read", "here", work, work / "files" / tag)) for tag in args.tags]
    return 0 if all(good) else 1


if __name__ == "__main__":
    sys.exit(main())
