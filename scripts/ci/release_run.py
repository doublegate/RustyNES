#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
"""What may be released: a commit whose own CI run ran every gate, under its own version.

A push that changes documents alone runs the jobs about documents, and CI is green. Until
v3.8.4 the automatic release took any green run on `main`, so a correction of a sentence,
merged while the run of the version bump was going on or after it had failed, could publish
code that no run had passed.

  release_run.py candidate
      `full=true` for $GITHUB_OUTPUT when the workspace's version has no tag in this clone:
      ci.yml then runs everything, whatever the push changed. A clone without any release tag
      cannot tell, and says true.
  release_run.py evidence JOBS.json --sha SHA
      JOBS.json is the answer of GET /repos/.../actions/runs/ID/attempts/N/jobs. The job
      `every gate ran` of ci.yml needs every other gate, and GitHub skips it when one of them
      failed or was skipped. It has to be there, for this commit, and to have succeeded.
  release_run.py tag TAG [--manifest Cargo.toml]
      TAG names the version of the manifest. A candidate (v1.0.1-rc1) names the version it is
      a candidate for: cargo cannot resolve this workspace under a version with a suffix.

Exit status 0: yes. 1: no, with the reason. 2: it could not be told.
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
# The `name:` of ci.yml's job `every-gate`; workflow_audit.py holds the two together.
EVIDENCE = "every gate ran"
TAG = re.compile(r"v(\d+\.\d+\.\d+)(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?")


class Unknown(Exception):
    """The question has no answer here."""


def workspace_version(manifest: str) -> str:
    """`version` of `[workspace.package]`, and of no other table."""
    try:
        version = tomllib.loads(manifest)["workspace"]["package"]["version"]
    except (tomllib.TOMLDecodeError, KeyError, TypeError) as e:
        raise Unknown(f"no [workspace.package] version in the manifest: {e!r}") from e
    if not isinstance(version, str) or not re.fullmatch(r"\d+\.\d+\.\d+", version):
        raise Unknown(f"the manifest's version {version!r} is not one like 1.2.3")
    return version


def is_candidate(version: str, tags: list[str]) -> bool:
    """Whether the version still has to be released, as far as this clone's tags say."""
    return f"v{version}" not in tags


def why_not(answer: object, sha: str) -> str | None:
    """Why this run is no evidence for a release of `sha`, or None."""
    jobs = answer.get("jobs") if isinstance(answer, dict) else None
    if not isinstance(jobs, list) or not jobs or not all(isinstance(j, dict) for j in jobs):
        raise Unknown("this is no list of a run's jobs")
    if answer.get("total_count") != len(jobs):
        raise Unknown(f"{len(jobs)} jobs of {answer.get('total_count')}: the list is cut")
    if foreign := {str(job.get("head_sha")) for job in jobs} - {sha}:
        raise Unknown(f"the jobs are of {', '.join(sorted(foreign))}, not of {sha}")
    found = [job.get("conclusion") for job in jobs if job.get("name") == EVIDENCE]
    if found == ["success"]:
        return None
    if not found:
        return f"the run has no job `{EVIDENCE}`"
    left_out = sorted(str(j.get("name")) for j in jobs if j.get("conclusion") == "skipped")
    return f"`{EVIDENCE}`: {', '.join(map(str, found))}; skipped: {', '.join(left_out) or 'none'}"


def tag_mismatch(tag: str, version: str) -> str | None:
    """Why `tag` does not name `version`, or None."""
    m = TAG.fullmatch(tag)
    if not m:
        return f"not a release tag (v1.2.3 or v1.2.3-rc1): {tag}"
    if m[1] != version:
        return f"{tag} is on a commit whose version is {version}"
    return None


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=(__doc__ or "").split("\n")[0])
    modes = parser.add_subparsers(dest="mode", required=True)
    modes.add_parser("candidate")
    evidence = modes.add_parser("evidence")
    evidence.add_argument("jobs", type=Path)
    evidence.add_argument("--sha", required=True)
    tag = modes.add_parser("tag")
    tag.add_argument("tag")
    tag.add_argument("--manifest", type=Path, default=ROOT / "Cargo.toml")
    args = parser.parse_args(argv)
    try:
        if args.mode == "candidate":
            version = workspace_version((ROOT / "Cargo.toml").read_text(encoding="utf-8"))
            listed = subprocess.run(
                ["git", "-C", str(ROOT), "tag", "--list", "v*"], check=True, capture_output=True, text=True
            )
            print(f"full={str(is_candidate(version, listed.stdout.split())).lower()}")
            return 0
        if args.mode == "evidence":
            no = why_not(json.loads(args.jobs.read_text(encoding="utf-8")), args.sha)
        else:
            no = tag_mismatch(args.tag, workspace_version(args.manifest.read_text(encoding="utf-8")))
    except (Unknown, OSError, ValueError, subprocess.CalledProcessError) as e:
        print(f"::error::release_run.py {args.mode}: {e}")
        return 2
    if no:
        print(f"::error::release_run.py {args.mode}: {no}")
        return 1
    print(f"release_run.py {args.mode}: yes")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
