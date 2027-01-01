#!/usr/bin/env bash
# bench_relative_check.sh — same-runner RELATIVE frame-time regression gate.
#
# Companion to `bench_regression_check.sh`, which asserts an ABSOLUTE ceiling
# (~10 ms vs the 16.67 ms NTSC deadline). That ceiling is deliberately loose so
# it never flakes, but the looseness is a real hole: on the ~4 ms/frame the core
# actually runs at, a change could get **2.5x slower** and still pass. This gate
# closes it.
#
# ## Why a percentage gate is safe here when it was not before
#
# `bench_regression_check.sh` says a tight percentage gate "would flake on
# shared runners", and for a CROSS-run comparison (this run's number vs a figure
# recorded on some other machine) that is correct — hosted runners differ by
# tens of percent.
#
# This gate never does that. It builds and benches BOTH commits back to back on
# the SAME runner, in the same job, and compares them to each other.
# Runner-to-runner variance is common-mode and cancels. That is the
# identical technique `pgo.yml` relies on for its >3% promotion bar, and the
# measured back-to-back noise floor on a quiet host is ±0.7% (see
# `docs/performance.md` §P2, where an identical configuration benched against
# its own baseline reported "no change" on all four workloads, p > 0.05).
#
# The default threshold is nevertheless a generous 10%, not 3%: a CI runner is
# noisier than a quiet desktop, and this gate's job is to catch the gross
# regression that the absolute ceiling sleeps through, not to adjudicate a 2%
# micro-optimization. Tightening it is a decision to make once there is CI
# noise data to justify it, not up front.
#
# ## Usage
#
#   scripts/bench_relative_check.sh [BASE_REF]
#
# BASE_REF defaults to $BENCH_BASE_REF, then to `HEAD~1`. If the base commit
# cannot be resolved (shallow clone, root commit, unknown ref) the gate SKIPS
# with a clear message and exit 0 — a gate that cannot establish a baseline must
# not manufacture a verdict.
#
# ## Host contention: the gate refuses to guess (v2.3.1)
#
# The cancellation argument above holds only while the two back-to-back runs see
# a comparable machine. On a contended host they do not: whichever run happens to
# land next to the noisy neighbour is inflated, the "common-mode" assumption
# breaks, and the delta stops measuring the code. v2.3.0 P1 is the worked example
# — profiled on a busy machine it read +2%; re-measured quiet, the same commit
# was -5.13%. The number was not merely imprecise, it had the wrong sign.
#
# So this gate now reads criterion's own contention evidence and declines to
# conclude when the host was too noisy to support a conclusion:
#
#   * **robust CV** — `1.4826 * MAD / median`. This is the trigger. Unlike
#     stddev it is not itself dragged around by the outliers being measured, so
#     it stays a usable yardstick on exactly the contended runs that matter.
#   * **outlier %** — computed the way criterion computes it: each sample's
#     per-iteration average against the Tukey fences criterion already wrote to
#     `tukey.json`. Reported as evidence only; deliberately NOT the trigger.
#
# Outlier % looks like the obvious signal and is a trap here. Criterion's fences
# are IQR-derived, so a benchmark whose bulk is unusually *tight* flags a large
# outlier fraction from tiny absolute excursions. Measured on this repo's own
# saved baselines: `nes_run_frame_flowing_palette_fast` reports **30% outliers
# at 0.19% robust CV** (a superbly quiet run), while `nes_run_frame_nestest_fast`
# reports **0% outliers at 2.79% CV**. The two signals not only disagree, they
# invert. Gating on outlier % would have refused a verdict on the quietest run
# in the set.
#
# The CV threshold is not a magic constant either: it is derived from the effect
# size the gate exists to detect. A gate cannot adjudicate an effect it cannot
# resolve, so the host counts as contended once `3 * CV` exceeds
# `BENCH_MAX_REGRESSION_PCT` — i.e. once the noise band is wide enough to
# swallow the very regression being tested for. At the default 10% limit that is
# a 3.33% CV.
#
# When contended the gate emits **NO VERDICT** (exit 0, loudly) rather than a
# pass or a fail — a clean delta on a noisy host is not evidence of no regression
# any more than a dirty one is evidence of a regression. The one exception is a
# delta that dwarfs even the inflated noise (more than 3x the measured CV):
# contention inflates a measurement, it does not invent a 40% one, so that still
# FAILs. The absolute ceiling in `bench_regression_check.sh` applies either way,
# so declining here never leaves the branch ungated.
#
# ## The same code is not timed (v3.8.2)
#
# A set whose files are the same in both commits is left out, and the log says so:
# see `why_timed` below.
#
# Env knobs:
#   BENCH_BASE_REF            base commit-ish (default HEAD~1)
#   BENCH_MAX_REGRESSION_PCT  fail above this % slower (default 10)
#   BENCH_MAX_NOISE_CV_PCT    above this robust CV %, emit NO VERDICT instead of
#                             pass/fail (default BENCH_MAX_REGRESSION_PCT / 3)
#   BENCH_MEASUREMENT_TIME    criterion measurement seconds (default 3)
#   BENCH_RETRY               1 (default): a bench over the limit on the first
#                             A/B makes the gate bench BOTH commits once more; 0: no
#   BENCH_COPIES              how many fresh copies of each program decide on a row
#                             that would fail (default 6; 0: none, the A/Bs decide)
#   BENCH_COPIES_MAX          how many copies of each program to time at most, where more are
#                             needed (default 24; below BENCH_COPIES it counts as that many).
#                             0 switches the rules of v3.8.4 off: BENCH_COPIES copies, once,
#                             the three fastest are not asked, and `auto` below is 0
#   BENCH_BY_COPIES           1: no A/B, copies decide on every row; 0: as the table says;
#                             auto (default): 1 on an AMD Zen 5 (see "Why the copies"),
#                             unless BENCH_COPIES or BENCH_COPIES_MAX is 0
#   BENCH_CPUINFO             selftest only: read this file instead of /proc/cpuinfo
#   BENCH_SETS                which builds to compare (default "core shipped
#                             frontend", see SETS below)
#   BENCH_STUB_CARGO          selftest only (an ABSOLUTE path: the base is built
#                             in another directory): run this instead of `cargo` for the
#                             two `cargo bench --no-run` builds (bench_relative_check-selftest.sh)
#
# ## Where the code lies (v3.8.2)
#
# A change anywhere moves every function linked after it, and a processor runs
# the same loop faster or slower by where it starts within a cache line. On #838
# all four frontend rows read +33 to +36 % and the core's up to +6 %, twice in one
# job, where the repeat times the same two builds. Both commits executed the same
# number of instructions and their hot functions were the same machine code, and on
# another kind of runner the same rows read +2 to +6 %. That fits where the code
# lies; the mechanism on the first processor was not measured. So ci.yml builds both commits with the
# alignment options the Linux release is built with, which put every function and
# jump target at the same place within its line. By hand, set the same variable
# (CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS, value in release.yml), and
# before believing a large change count instructions: `perf stat -e
# instructions:u` does not care where the code lies.
#
# ## Two builds, and a check that they are two (v3.8.2, S3.3)
#
# Until v3.8.2 both commits were built into ONE target directory, and the gate
# compared the base with itself. Cargo names a workspace member's artifacts by
# its path relative to the workspace root, so the base worktree and the checkout
# produce the same file names, and it judges freshness by mtime. The worktree is
# made after the checkout, so the base always recompiled and the head never did:
# with rustc 1.100.1 the head's `cargo bench` finished in 0.09 s and ran the
# binary the base had just written (same SHA-256, and the base worktree's path
# inside it). `ab_check.sh` had the same fault until v2.9.1.
#
# Each side now has a target directory of its own, is built once, and the file
# that build named is the file that is run, for both A/Bs. Before anything is
# timed the two files are compared: each must carry the path of the checkout it
# was built from (`env!("CARGO_MANIFEST_DIR")`, which the bench uses to find its
# ROMs), and the two must differ. Either failing means the gate would compare a
# commit with itself, and it exits 1 rather than report a pass.
#
# ## One state per row (v3.8.3)
#
# A row is looked at up to three times, and each look reads one of a few things:
#
#   first A/B, rerun:  pass | slow (over the limit) | noisy (see above) | missing (no estimate)
#   fresh copies:      pass | slow | unclear
#
# A slow reading is never the last look: after the first A/B it asks for the rerun, after the
# rerun (or without one) for copies. The verdict of a row is this table and nothing else
# (`verdict_of`), and the verdict of the gate is that of its worst row.
#
#   first               rerun   copies    verdict
#   pass                -       -         pass
#   noisy               -       -         no verdict
#   pass, noisy, slow   pass    -         pass (a slow first A/B is reported)
#   pass, noisy         noisy   -         no verdict
#   any, one is slow            slow      fail
#   any, one is slow            pass      pass (reported)
#   slow                noisy   unclear   fail: the first A/B stands
#   any other with a slow one   unclear   no verdict
#   missing in either A/B       -         fail at once
#   not taken (Zen 5)   -       any       what the copies say: fail, pass or no verdict
#
# "One is slow" is slow then slow or noisy, pass or noisy then slow, and slow alone with
# BENCH_RETRY=0.
#
# Without copies (BENCH_COPIES=0) slow, slow and slow, noisy fail; pass, slow is a pass, which
# is reported, and noisy, slow is no verdict. A program that crashes, in any look, or a copy
# that writes no estimate, stops the gate with an error.
#
# Only the sets with a slow row are run again, and the others keep their first reading.
#
# ### Why the rerun (v3.8.1, `T-CI-FRAMETIME-RETRY`)
#
# On `main` at 854497d3 (2026-12-20, documents and strings only) the gate failed
# `nestest_fast` at +12.10 % against its 10 % limit, and the rerun of the same commit read
# -0.47 %: one slow first A/B on a quiet-looking runner, not a regression. So there is
# exactly ONE more A/B of both commits (base first, then head, as before). A pass on it is
# reported, never silent: a NOTE in the log, a `::warning::` annotation and a line in the
# step summary, naming the bench and its first delta. The price: a regression near the
# limit that one A/B misses can pass, as it could without the rerun. A noisy rerun clears
# nothing.
#
# ### Why the copies (v3.8.3, `T-CI-BENCH-ZEN5-PLACEMENT`)
#
# On an AMD EPYC 9V45 (Zen 5) the speed of a program belongs to the COPY of its file:
# of 32 copies of one bench binary, byte for byte the same, 12 took 2.2 ms a frame in
# every round and 20 took 3.2 to 5.1 (docs/performance.md). A file keeps its physical
# pages in the page cache between processes, so the rerun runs the same slow copy
# again and agrees with the first A/B. So a row that would fail is timed once more on
# BENCH_COPIES new copies of each binary, in turn (the other one first each time). The
# slowest copy of each program is left out if there are four or more: one copy that
# shared its second with something else must not hide a slow-down. They read
#
#   * what the medians say, if the copies of each binary are no further apart than the limit;
#   * else what the three fastest copies of each say, if those agree (below);
#   * else slow, if every copy of the head is slower than every copy of the base by more than
#     the limit, and unclear if not.
#
# ### Why some copies are slow, and why the fastest decide (v3.8.4)
#
# The processor learns which loads have to wait for an earlier store whose address is not
# known yet. It keeps that in a table, and on AMD's processors finds a load there by a
# hash of the PHYSICAL address of the instruction. Two loads on different pages can fall
# on one entry, one that has to wait and one that does not, and then it goes on guessing wrong.
# Which loads meet is settled by the pages the file was given, so it lasts as long as the copy
# does (docs/performance.md, "Which part of the processor").
#
# So a copy can be slower than its program is, and not faster. Where the copies of one
# binary are further apart than the limit, the three fastest of each side stand for it, if they
# are no further apart, fastest to slowest, than a third of the limit: several copies at one
# speed, which nothing undercuts. Each side within the limit of the other is a pass. Anything
# else, a slow-down, a speed-up or no agreement, is believed only when BENCH_COPIES_MAX copies
# of each have been timed, since a side can have met no undisturbed copy yet; until then
# BENCH_COPIES more are.
#
# A pass could come too early in the same way: the base's first six are all slow ones and a
# slowed head looks like them. So on a Zen 5, and wherever copies of one program differ, a
# pass needs two batches. Drawn 20,000 times from the copies timed on an EPYC 9V45, a program made
# 15 % slower passed 0.5 % of the time at worst after one batch of six, and 0.005 to 0.025 %
# after two. That is a calculation from two sets of copies (20 of 32 slow, and 13 of 120),
# not a count of runs, and what is left of the risk.
#
# At the most, 24 copies of each in all nine rows, this takes 24 to 40 minutes of the job's 90 and
# 0.5 GB of disk (docs/performance.md).
#
# What this does not see: a change that makes such meetings MORE LIKELY and the program no
# slower otherwise.
#
# On a Zen 5 an A/B of one file each can also hide a slow-down: the base's copy may be the slow
# one. There the A/Bs are left out and copies decide on every row.
set -euo pipefail

cd "$(dirname "$0")/.."
repo_root="$(pwd)"

BASE_REF="${1:-${BENCH_BASE_REF:-HEAD~1}}"
MAX_REGRESSION_PCT="${BENCH_MAX_REGRESSION_PCT:-10}"
# Default derived from the regression limit rather than picked: the gate declines
# once the noise band (3x CV) is wide enough to swallow the effect it is testing
# for. Overridable, but the derivation is the point.
# Derived with awk, which treats the value as DATA. The obvious form
# interpolates ${MAX_REGRESSION_PCT} into inline Python source, so a non-numeric
# BENCH_MAX_REGRESSION_PCT would either break parsing or execute as code.
MAX_NOISE_CV_PCT="${BENCH_MAX_NOISE_CV_PCT:-$(awk -v r="${MAX_REGRESSION_PCT}" \
    'BEGIN { if (r + 0 <= 0) { print "3.33" } else { printf "%.2f", (r + 0) / 3 } }')}"
# An OVERRIDE is copied verbatim, so validate it here rather than letting a value
# like `3oops` reach the python comparison below and die mid-run with a traceback
# after both benches have already been paid for — the most expensive possible
# moment to discover a bad argument.
#
# Both a character check AND a digit check are needed. Rejecting only
# `*[!0-9.]*` / `*.*.*` still admits a bare `.` (one dot, no other characters),
# which `float()` cannot parse; requiring at least one digit closes that.
require_number() {
    case "$2" in
        ''|*[!0-9.]*|*.*.*) ;;      # empty / non-numeric char / more than one dot
        *[0-9]*) return 0 ;;        # has a digit and survived the above: valid
    esac
    echo "bench_relative_check: $1 must be a number, got '$2'" >&2
    exit 2
}
require_number BENCH_MAX_NOISE_CV_PCT "${MAX_NOISE_CV_PCT}"
require_number BENCH_MAX_REGRESSION_PCT "${MAX_REGRESSION_PCT}"
MEASUREMENT_TIME="${BENCH_MEASUREMENT_TIME:-3}"
# Checked here, before the base commit is resolved or a worktree made.
RETRY="${BENCH_RETRY:-1}"
case "${RETRY}" in
    0|1) ;;
    *) echo "bench_relative_check: BENCH_RETRY must be 0 or 1, got '${RETRY}'" >&2; exit 2 ;;
esac
COPIES="${BENCH_COPIES:-6}"
case "${COPIES}" in
    0|[2-9]|[1-9][0-9]) ;;
    *) echo "bench_relative_check: BENCH_COPIES must be 0 or 2 to 99, got '${COPIES}'" >&2; exit 2 ;;
esac
COPIES_MAX="${BENCH_COPIES_MAX:-24}"
[[ "${COPIES_MAX}" =~ ^[0-9]{1,2}$ ]] \
    || { echo "bench_relative_check: BENCH_COPIES_MAX must be 0 to 99, got '${COPIES_MAX}'" >&2; exit 2; }
COPIES_MAX=$(( 10#${COPIES_MAX} ))
CPUINFO="${BENCH_CPUINFO:-/proc/cpuinfo}"
BY_COPIES="${BENCH_BY_COPIES:-auto}"
case "${BY_COPIES}" in
    0|1) ;;
    auto)
        # AMD's family 26 is Zen 5. Zen 3 and 4 have such a table too, and there no copy of
        # these programs was seen to be slow.
        BY_COPIES=0
        if (( COPIES && COPIES_MAX )) && [[ -r "${CPUINFO}" && ! -d "${CPUINFO}" ]] \
            && grep -qE '^vendor_id[[:space:]]*: AuthenticAMD$' -- "${CPUINFO}" \
            && grep -qE '^cpu family[[:space:]]*: 26$' -- "${CPUINFO}"; then
            BY_COPIES=1
        fi ;;
    *) echo "bench_relative_check: BENCH_BY_COPIES must be 0, 1 or auto, got '${BY_COPIES}'" >&2; exit 2 ;;
esac
if (( BY_COPIES && ! COPIES )); then
    echo "bench_relative_check: BENCH_BY_COPIES=1 needs BENCH_COPIES" >&2
    exit 2
fi
# The SHIPPED configuration: the `*_fast` pair runs the fast dot path, which is
# the PPU default and what every user runs. Until 2026-09-23 this named the stock
# pair, which silently measured the same fast path (the default changed in
# v2.2.3 and the stock benches never selected a path). They now select the
# exact path explicitly, so gating on them would compare a base that measured
# the fast path against a head that measures the exact one -- a +12.7% "regression"
# on nestest that is a change of subject, not of code. The `*_fast` benches
# measure the same routine on both sides of that change.
#
# Three builds, because three are shipped (v3.8.2, S3.2):
#
#   core      the core with its default features: what the libretro core and
#             every headless tool run. The only one this gate knew before.
#   shipped   the same benches with `hd-pack` and `debug-hooks`: how the desktop
#             and mobile apps build the core. Code behind either feature could
#             get slower without a row here moving. The per-pixel record for HD
#             packs is off, as in those apps, and on in the one row `_fast_hd`
#             (v3.8.3; it was on in every row before, `T-BENCH-SHIPPED-TELEMETRY`).
#   frontend  a turn of the desktop's emulation thread with every feature
#             (`full`): plain, with run-ahead, in a race, and the ghost's own
#             thread (`rustynes-frontend/benches/frame_turn.rs`).
#
# One line each: name, package, bench target, features, filter for the bench's
# own command line. The rows are "SET:criterion id".
set_line() {
    case "$1" in
        core)     echo "rustynes-core full_frame - _fast$" ;;
        shipped)  echo "rustynes-core full_frame hd-pack,debug-hooks _fast(_hd)?$" ;;
        frontend) echo "rustynes-frontend frame_turn full ." ;;
        *) echo "bench_relative_check: BENCH_SETS names '$1', which is none of core, shipped, frontend" >&2; return 2 ;;
    esac
}
set_ids() {
    case "$1" in
        core) echo "$1:nes_run_frame_nestest_fast $1:nes_run_frame_flowing_palette_fast" ;;
        shipped) echo "$1:nes_run_frame_nestest_fast $1:nes_run_frame_flowing_palette_fast $1:nes_run_frame_nestest_fast_hd" ;;
        frontend) echo "$1:frontend/turn_plain $1:frontend/turn_run_ahead_1 $1:frontend/turn_race $1:frontend/race_ghost_block" ;;
    esac
}
read -r -a SETS <<<"${BENCH_SETS:-core shipped frontend}"
(( ${#SETS[@]} )) || { echo "bench_relative_check: BENCH_SETS is empty" >&2; exit 2; }
for bench_set in "${SETS[@]}"; do set_line "${bench_set}" >/dev/null || exit 2; done

# ---- Do the two commits compile the same code for a set? -------------------
# Then a difference between their timings says nothing about the change, and there
# is nothing to time (v3.8.2, T-CI-BENCH-IDENTICAL-CODE). It is not a small one: the
# gate failed #840 for core:nes_run_frame_flowing_palette_fast, 74 % slower and 59 %
# on the rerun, both beyond their noise, on a branch that changed no file the core's
# bench compiles (AMD EPYC 9V45; +0.11 % for the same code on a Xeon 8370C). The two
# binaries still differ: each holds the path it was built at, which moves what
# lies after it. Why that processor minds was not measured.
#
# Prints why the set has to be timed, or nothing when both commits have the same
# files for it: the bench's package and every package of this repository it depends
# on, the files outside them that their sources name by a relative path
# (`include_str!`), the test ROMs the benches read, and what decides how all of it is
# built. When any of that cannot be read, the answer is "time it".
why_timed() {
    python3 - "${work_dir}/base" "${repo_root}" "${base_sha}" "$1" <<'PY'
import json
import re
import subprocess
import sys
from pathlib import Path

BUILD = ["Cargo.toml", "Cargo.lock", ".cargo", "rust-toolchain.toml", "rust-toolchain", "tests/roms"]
KINDS = ("dependencies", "dev-dependencies", "build-dependencies")


def compiled(root, package):
    """The paths, relative to root, that the package's bench is built from."""
    import tomllib

    def read(path):
        return tomllib.loads(path.read_text(encoding="utf-8"))

    workspace = read(root / "Cargo.toml") if (root / "Cargo.toml").is_file() else {}
    shared = workspace.get("workspace", {}).get("dependencies", {})
    # `[patch]` swaps a package for one of ours under vendor/.
    patched = [p for t in workspace.get("patch", {}).values() for p in t.values() if "path" in p]
    todo = [root / "crates" / package, *(root / p["path"] for p in patched)]
    seen, named = set(), set()
    while todo:
        crate = todo.pop().resolve()
        if crate in seen:
            continue
        seen.add(crate)
        manifest = read(crate / "Cargo.toml")
        tables = [manifest, *manifest.get("target", {}).values()]
        for name, dep in ((n, d) for t in tables for k in KINDS for n, d in t.get(k, {}).items()):
            if isinstance(dep, dict) and dep.get("workspace"):
                dep, base = shared[name], root
            else:
                base = crate
            if isinstance(dep, dict) and "path" in dep:
                todo.append(base / dep["path"])
        for source in crate.rglob("*.rs"):
            text = source.read_text(encoding="utf-8", errors="replace")
            for up in re.findall(r'"/?((?:\.\./)+[^"\\]+)"', text):
                for start in (source.parent, crate):
                    target = (start / up).resolve()
                    if target.is_relative_to(root) and target != root and target.exists():
                        named.add(target)
    return {str(p.relative_to(root)) for p in seen | named}


def only_our_version(base, head, name):
    """Whether the root manifest or the lock file differs in this workspace's own version
    alone. A release changes that and no code, and was timed for it (T-CI-BENCH-ZEN5-PLACEMENT)."""
    if name not in ("Cargo.toml", "Cargo.lock"):
        return False
    if not all((Path(root) / name).is_file() for root in (base, head)):
        return False
    import tomllib

    def read(root):
        data = tomllib.loads((Path(root) / name).read_text(encoding="utf-8"))
        manifest = tomllib.loads((Path(root) / "Cargo.toml").read_text(encoding="utf-8"))
        ours = manifest["workspace"]["package"]["version"]
        # Replaced and not removed: a version that only one side has is a difference.
        # In the lock file a package without a source is a crate of this repository, and
        # one of the workspace's has its version; a vendored one keeps its own.
        if name == "Cargo.toml":
            data["workspace"]["package"]["version"] = "ours"
        else:
            for package in data.get("package", []):
                if "source" not in package and package.get("version") == ours:
                    package["version"] = "ours"
        # As text: to Python 1 == True, and `debug = 1` is not `debug = true`.
        return json.dumps(data, sort_keys=True, default=str)

    return read(base) == read(head)


base, head, base_sha, package = sys.argv[1:]
try:
    paths = set(BUILD)
    for tree in (base, head):
        paths |= compiled(Path(tree).resolve(), package)
    # Against the files as they are, which is what the head is built from.
    diff = ["git", "-C", head, "diff", "--name-only", base_sha, "--", *sorted(paths)]
    # And what git does not know yet, in a run by hand.
    new = ["git", "-C", head, "ls-files", "--others", "--exclude-standard", "--", *sorted(paths)]
    changed = [
        name
        for cmd in (diff, new)
        for name in subprocess.run(cmd, check=True, capture_output=True, text=True).stdout.splitlines()
        if not only_our_version(base, head, name)
    ]
except Exception as e:  # noqa: BLE001 - whatever it is, the set is timed
    print(f"cannot tell what its bench is built from ({type(e).__name__}: {e})")
else:
    if changed:
        print(f"{len(changed)} file(s) of its build differ, {changed[0]} the first")
PY
}

# ---- Resolve the base commit, or skip -------------------------------------
if ! base_sha="$(git rev-parse --verify --quiet "${BASE_REF}^{commit}")"; then
    echo "SKIP: cannot resolve base ref '${BASE_REF}' (shallow clone or root commit?)."
    echo "      The relative gate needs both commits; the absolute ceiling in"
    echo "      bench_regression_check.sh still applies."
    exit 0
fi
head_sha="$(git rev-parse HEAD)"
if [[ "${base_sha}" == "${head_sha}" ]]; then
    echo "SKIP: base and HEAD are the same commit (${head_sha:0:12}) — nothing to compare."
    exit 0
fi

echo "==> Relative frame-time gate"
echo "    base: ${base_sha:0:12} (${BASE_REF})"
echo "    head: ${head_sha:0:12}"
echo "    fail if HEAD is more than ${MAX_REGRESSION_PCT}% slower"
echo "    no verdict above ${MAX_NOISE_CV_PCT}% robust CV (host too noisy to resolve it)"

# Recorded purely as evidence in the log: a reader diagnosing a NO VERDICT wants
# to know what the machine was doing. Nothing branches on this — load average is
# a lagging 1-minute figure and the runner may not be Linux, so the actual
# contention decision is made from criterion's own per-sample data below.
if [[ -r "${CPUINFO}" && ! -d "${CPUINFO}" ]]; then
    # Hosted runners differ, and where the code lies costs one processor what it
    # does not cost another: two runs are comparable on the same one only.
    echo "    cpu:  $(sed -n 's/^model name[[:space:]]*: *//p' -- "${CPUINFO}" | sort | uniq -c | tr -s ' ' | paste -sd ';' -)"
fi
echo "    options, both builds: RUSTFLAGS='${RUSTFLAGS:-}' x86-64 Linux: '${CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS:-}'"
if [[ -r /proc/loadavg ]]; then
    echo "    host: load avg $(cut -d' ' -f1-3 /proc/loadavg) across $(nproc 2>/dev/null || echo '?') cpus"
fi

# ---- Bench the BASE commit in a throwaway worktree ------------------------
# A worktree, never `git checkout`: this script must not touch the working tree
# it was invoked from. Uncommitted work stays untouched even if the run dies.
work_dir="$(mktemp -d)"
cleanup() {
    git worktree remove --force "${work_dir}/base" >/dev/null 2>&1 || true
    rm -rf "${work_dir}"
}
trap cleanup EXIT

git worktree add --detach "${work_dir}/base" "${base_sha}" >/dev/null

# One target directory a side (see the header). The base's is fresh and goes
# with the worktree; the head's is the caller's, where the absolute gate has
# just built the same tree. criterion keeps its baselines under $CRITERION_HOME, so
# that is one place both sides write to, and a new one for each run of this script
# (v3.8.3): in the target directory the results of an earlier run stood under the same
# names, and one of them could fill in for a row that this run never wrote.
# A relative value is taken from the repository root (Antigravity on #808).
CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-${repo_root}/target}"
[[ "${CARGO_TARGET_DIR}" == /* ]] || CARGO_TARGET_DIR="${repo_root}/${CARGO_TARGET_DIR}"
head_target="${CARGO_TARGET_DIR}"
base_target="${work_dir}/target-base"
export CARGO_TARGET_DIR
export CRITERION_HOME="${work_dir}/criterion"

# Build one side's bench of one set and print the path of the binary cargo named.
# `cargo` itself, or the selftest's stub. The compiler's messages go to stderr as
# usual (`json-render-diagnostics`): with plain `json` they are lines on stdout,
# which the filter below drops, and a bench that does not build fails in silence.
#
# The frontend is built without LTO and debug info. With the release profile its
# library, its binary (cargo builds a package's binaries for its benches) and the
# bench are each a fat-LTO link of the whole program, twice over for two commits:
# most of an hour on a hosted runner. Both sides are built alike, and what the
# frontend rows are there to catch, work added to a turn, is not something LTO
# removes. `ab_check.sh`, where an adoption is decided, uses the full profile.
build_bench() {
    local root="$1" target="$2" package bench features _
    local args=()
    read -r package bench features _ <<<"$(set_line "$3")"
    [[ "${features}" == "-" ]] || args=(--features "${features}")
    (
        cd "${root}"
        if [[ "$3" == "frontend" ]]; then
            export CARGO_PROFILE_BENCH_LTO=off CARGO_PROFILE_BENCH_CODEGEN_UNITS=16 \
                CARGO_PROFILE_BENCH_DEBUG=false
        fi
        CARGO_TARGET_DIR="${target}" "${BENCH_STUB_CARGO:-cargo}" bench \
            -p "${package}" ${args[@]+"${args[@]}"} --bench "${bench}" --no-run --message-format=json-render-diagnostics
    ) | python3 -c '
import json, sys
exe = None
for line in sys.stdin:
    try:
        m = json.loads(line)
    except ValueError:
        continue
    if m.get("reason") == "compiler-artifact" and m.get("executable") \
            and m["target"]["name"] == sys.argv[1] and "bench" in m["target"]["kind"]:
        exe = m["executable"]
if exe is None:
    sys.exit(f"bench_relative_check: cargo named no executable for bench {sys.argv[1]}")
print(exe)
' "${bench}"
}

# The two binaries must be the two commits' own (see the header).
check_two_builds() {
    local name="$1" package="$2" base_exe="$3" head_exe="$4" base_dir head_dir bad=0
    base_dir="$(cd "${work_dir}/base" && pwd -P)/crates/${package}"
    head_dir="$(cd "${repo_root}" && pwd -P)/crates/${package}"
    grep -aqF -- "${base_dir}" "${base_exe}" || { echo "FAIL: ${name}: the BASE binary was not built from the base worktree"; bad=1; }
    grep -aqF -- "${head_dir}" "${head_exe}" || { echo "FAIL: ${name}: the HEAD binary was not built from this checkout"; bad=1; }
    cmp -s "${base_exe}" "${head_exe}" && { echo "FAIL: ${name}: the BASE and HEAD binaries are the same file contents"; bad=1; }
    if (( bad )); then
        echo "      base: ${base_exe}"
        echo "      head: ${head_exe}"
        echo "      A target directory the gate of v3.8.1 or earlier has used can still hold"
        echo "      the other commit's binary: remove it, or set CARGO_TARGET_DIR to a new one."
        echo "==> Relative frame-time gate BROKEN: it would compare a commit with itself."
        exit 1
    fi
    echo "    ${name}: two builds: base $(cksum < "${base_exe}" | cut -d' ' -f1), head $(cksum < "${head_exe}" | cut -d' ' -f1) (cksum)"
}

# The sets both commits have, in order, with their binaries. A base from before a
# bench existed has nothing to compare: that set is left out, and the log says so.
RUN_SETS=()
NOT_COMPARED=()
SAME_CODE=()
BASE_EXES=()
HEAD_EXES=()
BENCH_IDS=()
for bench_set in "${SETS[@]}"; do
    read -r package bench _ _ <<<"$(set_line "${bench_set}")"
    if ! grep -sqxF "name = \"${bench}\"" "${work_dir}/base/crates/${package}/Cargo.toml"; then
        note="${bench_set}: the base has no bench '${bench}' in ${package}, so nothing compares it"
        echo "NOTE: ${note}."
        echo "::warning title=Relative frame-time gate::PARTIAL: ${note}"
        [[ -z "${GITHUB_STEP_SUMMARY:-}" ]] || echo "Relative frame-time gate, PARTIAL: ${note}." >> "${GITHUB_STEP_SUMMARY}"
        NOT_COMPARED+=("${bench_set}")
        continue
    fi
    why="$(why_timed "${package}")"
    if [[ -z "${why}" ]]; then
        note="${bench_set}: both commits compile the same files, so there is nothing to time"
        echo "NOTE: ${note}."
        [[ -z "${GITHUB_STEP_SUMMARY:-}" ]] || echo "Relative frame-time gate: ${note}." >> "${GITHUB_STEP_SUMMARY}"
        SAME_CODE+=("${bench_set}")
        continue
    fi
    echo "    ${bench_set}: ${why}"
    echo "==> Building ${bench_set}: BASE (${base_sha:0:12})"
    # Both commits are measured by the HEAD's bench (v3.8.3). A bench decides what a row
    # means, so with each commit's own a change of the bench read as a change of the
    # code. Where the base cannot build it, its own does, and a row that has no
    # counterpart there is left out.
    source="crates/${package}/benches/${bench}.rs"
    own_bench=0
    base_exe=""
    # Asked for each set, from the base's own file: another set's features may need what
    # the base lacks.
    if git -C "${work_dir}/base" show "HEAD:${source}" > "${work_dir}/own-bench" 2>/dev/null \
        && [[ -f "${repo_root}/${source}" ]] && ! cmp -s "${repo_root}/${source}" "${work_dir}/own-bench"; then
        cp "${repo_root}/${source}" "${work_dir}/base/${source}"
        if ! base_exe="$(build_bench "${work_dir}/base" "${base_target}" "${bench_set}")"; then
            echo "NOTE: ${bench_set}: the base does not build this commit's bench; it is measured by its own."
            cp "${work_dir}/own-bench" "${work_dir}/base/${source}"
            own_bench=1
            base_exe=""
        fi
    fi
    [[ -n "${base_exe}" ]] || base_exe="$(build_bench "${work_dir}/base" "${base_target}" "${bench_set}")"
    echo "==> Building ${bench_set}: HEAD (${head_sha:0:12})"
    head_exe="$(build_bench "${repo_root}" "${head_target}" "${bench_set}")"
    check_two_builds "${bench_set}" "${package}" "${base_exe}" "${head_exe}"
    RUN_SETS+=("${bench_set}")
    BASE_EXES+=("${base_exe}")
    HEAD_EXES+=("${head_exe}")
    read -r -a ids <<<"$(set_ids "${bench_set}")"
    if (( own_bench )); then
        kept=()
        for id in "${ids[@]}"; do
            if grep -qF "\"${id##*[:/]}\"" "${work_dir}/base/${source}"; then
                kept+=("${id}")
            else
                note="${id}: the base's bench has no such row, so nothing compares it"
                echo "NOTE: ${note}."
                echo "::warning title=Relative frame-time gate::PARTIAL: ${note}"
            fi
        done
        ids=(${kept[@]+"${kept[@]}"})
    fi
    BENCH_IDS+=(${ids[@]+"${ids[@]}"})
done
if (( ! ${#RUN_SETS[@]} && ${#SAME_CODE[@]} )); then
    echo "==> Relative frame-time gate: nothing to time (${SAME_CODE[*]}: the same code in both commits)."
    exit 0
fi
(( ${#RUN_SETS[@]} )) || { echo "SKIP: the base has none of the benches asked for."; exit 0; }

# Bench both commits, set by set, base first, saving the baselines
# `relgate_base_SET$1` and `relgate_head_SET$1` (`$1` is empty for the first A/B,
# `_retry` for the rerun). Only the sets named after it, if any are. `--bench` is what
# `cargo bench` passes to a harness.
bench_both() {
    local suffix="$1" i name filter
    shift
    for (( i = 0; i < ${#RUN_SETS[@]}; i++ )); do
        name="${RUN_SETS[i]}"
        [[ $# == 0 || " $* " == *" ${name} "* ]] || continue
        read -r _ _ _ filter <<<"$(set_line "${name}")"
        echo "==> Benching ${name}: BASE (${base_sha:0:12})${suffix:+ again (rerun)}"
        "${BASE_EXES[i]}" --bench "${filter}" \
            --warm-up-time 1 --measurement-time "${MEASUREMENT_TIME}" \
            --save-baseline "relgate_base_${name}${suffix}"

        echo "==> Benching ${name}: HEAD (${head_sha:0:12})${suffix:+ again (rerun)}"
        "${HEAD_EXES[i]}" --bench "${filter}" \
            --warm-up-time 1 --measurement-time "${MEASUREMENT_TIME}" \
            --save-baseline "relgate_head_${name}${suffix}"
    done
}
(( BY_COPIES )) || bench_both ""

# ---- Compare -------------------------------------------------------------
# Read the two saved baselines directly rather than criterion's `change/`
# estimates: `change/` is only written when a `--baseline` comparison ran, and
# reading the means ourselves keeps the arithmetic visible in the log.
#
# Where one side's result of a row ("SET:criterion id") is. `$2` is `base` or
# `head`, `$3` the suffix of the A/B.
result_dir() {
    echo "${CRITERION_HOME}/${1#*:}/relgate_$2_${1%%:*}$3"
}
mean_ns() {
    local est
    est="$(result_dir "$@")/estimates.json"
    [[ -f "${est}" ]] || { echo "MISSING"; return; }
    # A finite number above zero, or it is no result (as in bench_regression_check.sh).
    python3 - "${est}" <<'PY'
import json
import math
import sys

try:
    with open(sys.argv[1], encoding="utf-8") as f:
        mean = json.load(f)["mean"]["point_estimate"]
    good = type(mean) in (int, float) and math.isfinite(mean) and mean > 0
except (ValueError, KeyError, TypeError):
    good = False
print(repr(float(mean)) if good else "MISSING")
PY
}

# Contention evidence for one saved baseline, straight from criterion's own
# artifacts: `sample.json` (per-sample iteration counts + elapsed times) and
# `tukey.json` (the four Tukey fences criterion already computed). Emits
# "<outlier%> <robust-CV%>", or "MISSING" when either artifact is absent.
noise_of() {
    local dir
    dir="$(result_dir "$@")"
    [[ -f "${dir}/sample.json" && -f "${dir}/tukey.json" ]] || { echo "MISSING"; return; }
    python3 - "${dir}" <<'PY'
import json, statistics, sys

d = sys.argv[1]
sample = json.load(open(f"{d}/sample.json"))
# Criterion classifies on the per-sample AVERAGE (elapsed / iterations), which is
# also the scale its Tukey fences are expressed in. Guard against a zero iters
# entry rather than trusting the file.
avgs = [t / i for t, i in zip(sample["times"], sample["iters"]) if i]
if not avgs:
    print("MISSING")
    raise SystemExit

# tukey.json is [lo_severe, lo_mild, hi_mild, hi_severe]; anything outside the
# mild fences is an outlier, matching criterion's "Found N outliers" tally.
_, lo_mild, hi_mild, _ = json.load(open(f"{d}/tukey.json"))
outliers = sum(1 for a in avgs if a < lo_mild or a > hi_mild)

# Robust spread: MAD scaled to a normal-consistent sigma. Unlike stddev this is
# not itself inflated by the very outliers being measured, so it stays a usable
# yardstick on exactly the contended runs this gate cares about.
med = statistics.median(avgs)
mad = statistics.median([abs(a - med) for a in avgs])
cv = (1.4826 * mad / med * 100) if med else 0.0
print(f"{outliers / len(avgs) * 100:.1f} {cv:.2f}")
PY
}

# What each look read, by the row's place in BENCH_IDS (see the table in the header), and the
# deltas of the two A/Bs. `-` is a look that was not taken.
FIRST=() RERUN=() FRESH=() FIRST_PCT=() RERUN_PCT=()
READ=() PCT=()
for (( row = 0; row < ${#BENCH_IDS[@]}; row++ )); do
    FIRST[row]=- RERUN[row]=- FRESH[row]=- FIRST_PCT[row]="" RERUN_PCT[row]=""
done

# Read one A/B (two saved baselines) into READ and PCT, for the rows of the sets named
# after the suffix; the others get `-`.
read_ab() {
    local suffix="$1" id over dwarfs
    shift
    printf '\n%-46s %11s %11s %9s %9s %8s\n' \
        "bench" "base (ms)" "head (ms)" "delta" "outliers" "noise"
    printf '%-46s %11s %11s %9s %9s %8s\n' \
        "-----" "---------" "---------" "-----" "--------" "-----"
    for (( row = 0; row < ${#BENCH_IDS[@]}; row++ )); do
        id="${BENCH_IDS[row]}"
        READ[row]=- PCT[row]=""
        [[ " $* " == *" ${id%%:*} "* ]] || continue
        base_ns="$(mean_ns "${id}" base "${suffix}")"
        head_ns="$(mean_ns "${id}" head "${suffix}")"
        if [[ "${base_ns}" == "MISSING" || "${head_ns}" == "MISSING" ]]; then
            echo "FAIL: ${id}: criterion estimates missing (base=${base_ns} head=${head_ns})"
            READ[row]=missing
            continue
        fi

        base_noise="$(noise_of "${id}" base "${suffix}")"
        head_noise="$(noise_of "${id}" head "${suffix}")"
        if [[ "${base_noise}" == "MISSING" || "${head_noise}" == "MISSING" ]]; then
            # Fall back to the pre-v2.3.1 behaviour rather than skipping: without
            # sample data we cannot show the host was quiet, but we also cannot show
            # it was noisy, and the delta itself is still a real measurement.
            out_pct="n/a"
            noise_pct="n/a"
            bench_contended=0
        else
            read -r base_out base_cv <<<"${base_noise}"
            read -r head_out head_cv <<<"${head_noise}"
            read -r out_pct noise_pct bench_contended <<<"$(python3 - \
                "$base_out" "$head_out" "$base_cv" "$head_cv" "$MAX_NOISE_CV_PCT" <<'PY'
import sys
bo, ho, bc, hc, limit = (float(x) for x in sys.argv[1:6])
# Worst case of the two runs on each axis: if EITHER commit was measured on a
# noisy machine, the comparison between them is compromised.
out, cv = max(bo, ho), max(bc, hc)
print(f"{out:.1f} {cv:.2f} {1 if cv > limit else 0}")
PY
    )"
        fi

        # `over` from the numbers, not from the two decimals that are printed.
        read -r base_ms head_ms delta_pct over <<<"$(python3 - "$base_ns" "$head_ns" "$MAX_REGRESSION_PCT" <<'PY'
import sys
from fractions import Fraction
b, h, limit = (Fraction(x) for x in sys.argv[1:4])
pct = (h - b) / b * 100
print(f"{float(b/10**6):.3f} {float(h/10**6):.3f} {float(pct):+.2f} {int(pct > limit)}")
PY
    )"
        printf '%-46s %11s %11s %8s%% %8s%% %7s%%\n' \
            "${id}" "${base_ms}" "${head_ms}" "${delta_pct}" "${out_pct}" "${noise_pct}"

        PCT[row]="${delta_pct}%"

        # Over the limit on a QUIET host is a regression. Over the limit on a noisy
        # one is only a regression if it is too large for that noise to explain —
        # 3x the measured robust CV. Contention inflates a measurement; it does not
        # invent a 40% one.
        if (( bench_contended )); then
            READ[row]=noisy
            [[ "${over}" == "1" ]] || continue
            dwarfs="$(python3 -c "print('1' if ${delta_pct} > 3 * ${noise_pct} else '0')")"
            if [[ "${dwarfs}" != "1" ]]; then
                echo "NOTE: ${id} is ${delta_pct}% slower, but the host was contended"
                echo "      (${out_pct}% outliers, ${noise_pct}% robust CV) and the delta is"
                echo "      within 3x that noise — not attributable to the code change."
                continue
            fi
            echo "SLOW: ${id} regressed ${delta_pct}% — beyond 3x the ${noise_pct}% measured"
            echo "      noise, so host contention cannot account for it."
            READ[row]=slow
        elif [[ "${over}" == "1" ]]; then
            echo "SLOW: ${id} regressed ${delta_pct}% (limit ${MAX_REGRESSION_PCT}%)"
            READ[row]=slow
        else
            READ[row]=pass
        fi
    done
    echo
}

# The table of the header: FIRST RERUN COPIES in, one of `pass`, `fail`, `noisy` and
# `unclear` out. The last two are both no verdict, for the host's noise and for copies that
# differ. `trial` is a row whose last look was slow: the copies have to be asked, if they are on.
verdict_of() {
    case "$1 $2 $3" in
        "copies - -") echo trial ;;
        "copies - slow") echo fail ;;
        "copies - pass") echo pass ;;
        "copies - unclear") echo unclear ;;
        missing\ * | *\ missing\ *) echo fail ;;
        "pass - -" | "pass pass -" | "noisy pass -" | "slow pass -") echo pass ;;
        "noisy - -" | "pass noisy -" | "noisy noisy -") echo noisy ;;
        "slow - -" | "slow slow -" | "slow noisy -" | "pass slow -" | "noisy slow -")
            if (( COPIES )); then echo trial; return; fi
            case "$1" in
                slow) echo fail ;;
                pass) echo pass ;;
                noisy) echo noisy ;;
            esac ;;
        "slow - "* | *" slow "* | "slow noisy "*)
            case "$3" in
                slow) echo fail ;;
                pass) echo pass ;;
                unclear) if [[ "$2" == noisy ]]; then echo fail; else echo unclear; fi ;;
                *) echo "bench_relative_check: no such state: $1 $2 $3" >&2; return 1 ;;
            esac ;;
        *) echo "bench_relative_check: no such state: $1 $2 $3" >&2; return 1 ;;
    esac
}
# VERDICT, by row.
VERDICT=()
decide() {
    for (( row = 0; row < ${#BENCH_IDS[@]}; row++ )); do
        VERDICT[row]="$(verdict_of "${FIRST[row]}" "${RERUN[row]}" "${FRESH[row]}")"
    done
}
# The rows whose "FIRST RERUN COPIES VERDICT" matches a pattern, with a comma between
# them, and with the delta of the `first` or `rerun` A/B if that is asked for.
rows() {
    local out="" pct
    for (( row = 0; row < ${#BENCH_IDS[@]}; row++ )); do
        # shellcheck disable=SC2053 # a pattern
        [[ "${FIRST[row]} ${RERUN[row]} ${FRESH[row]} ${VERDICT[row]}" == $1 ]] || continue
        pct=""
        [[ "${2:-}" != first ]] || pct=" ${FIRST_PCT[row]}"
        [[ "${2:-}" != rerun ]] || pct=" ${RERUN_PCT[row]}"
        out+="${out:+, }${BENCH_IDS[row]}${pct}"
    done
    echo "${out}"
}
# Say it in the log, as an annotation and in the step summary.
report() {
    echo "NOTE: $1."
    echo "::warning title=Relative frame-time gate::$1"
    [[ -z "${GITHUB_STEP_SUMMARY:-}" ]] || echo "Relative frame-time gate: $1." >> "${GITHUB_STEP_SUMMARY}"
}

if (( BY_COPIES )); then
    echo "==> On this processor the speed belongs to the copy of a program: no A/B, copies decide"
    for (( row = 0; row < ${#BENCH_IDS[@]}; row++ )); do FIRST[row]=copies; done
else
    read_ab "" "${RUN_SETS[@]}"
    FIRST=(${READ[@]+"${READ[@]}"})
    FIRST_PCT=(${PCT[@]+"${PCT[@]}"})
fi
decide

# One rerun of both commits when a row was slow (see the header). A missing estimate is a
# broken harness, not a slow runner, and fails at once (Antigravity on #808).
slow_rows="$(rows "slow - *" first)"
if [[ -n "${slow_rows}" && -z "$(rows "missing *")" && "${RETRY}" == "1" ]]; then
    echo "==> First A/B over the limit (${slow_rows}); benching both commits once more."
    # Only the sets with a slow row: the others are judged already, and another
    # look at them could only bring their noise in.
    retry_sets=()
    for bench_set in "${RUN_SETS[@]}"; do
        [[ " ${slow_rows}" != *" ${bench_set}:"* ]] || retry_sets+=("${bench_set}")
    done
    bench_both "_retry" "${retry_sets[@]}"
    read_ab "_retry" "${retry_sets[@]}"
    RERUN=("${READ[@]}")
    RERUN_PCT=("${PCT[@]}")
    decide
    over="over the ${MAX_REGRESSION_PCT}% limit"
    said="$(rows "slow pass *" first)"
    [[ -z "${said}" ]] || report "the first A/B read ${said} ${over}; the rerun of both commits passed there (one slow run, not a regression)"
    said="$(rows "slow noisy *" first)"
    [[ -z "${said}" ]] || report "the first A/B read ${said} ${over}; the rerun of both commits was too noisy to decide, so the first A/B stands unless fresh copies clear it"
    said="$(rows "pass slow *" rerun)"
    [[ -z "${said}" ]] || report "only the rerun read ${said} ${over}, not the first A/B"
    said="$(rows "noisy slow *" rerun)"
    [[ -z "${said}" ]] || report "the rerun read ${said} ${over}, and the first A/B was too noisy there"
fi

# Time one row ("SET:criterion id") on fresh copies of both binaries, and print
# `slow`, `pass` or `unclear` and the figures (see the header).
judge_by_copies() {
    # It runs in a command substitution, and there bash switches this off: a copy that
    # fails would be passed over.
    set -e
    local id="$1" name="${1%%:*}" i j side sides exe suffix pattern
    pattern="^${id#*:}\$"
    for (( i = 0; i < ${#RUN_SETS[@]}; i++ )); do
        [[ "${RUN_SETS[i]}" == "${name}" ]] && break
    done
    mkdir -p "${work_dir}/copies"
    local base=() head=() says upto="${COPIES}"
    j=1
    while :; do
        for (( ; j <= upto; j++ )); do
            # The one that goes first has the machine in another state than the second.
            sides=(base head)
            (( j % 2 )) || sides=(head base)
            for side in "${sides[@]}"; do
                exe="${BASE_EXES[i]}"
                [[ "${side}" == base ]] || exe="${HEAD_EXES[i]}"
                # All of them stay until the end, so that no copy gets the pages of another.
                cp "${exe}" "${work_dir}/copies/${side}_${name}_${j}"
                "${work_dir}/copies/${side}_${name}_${j}" --bench "${pattern}" \
                    --warm-up-time 0.5 --measurement-time 1 \
                    --save-baseline "relgate_${side}_${name}_copy${j}" >&2
            done
            suffix="_copy${j}"
            base+=("$(mean_ns "${id}" base "${suffix}")")
            head+=("$(mean_ns "${id}" head "${suffix}")")
        done
        says="$(read_copies "${base[*]}" "${head[*]}")"
        [[ "${says}" == more\ * ]] || break
        echo "    ${id}: ${says#more }; timing more" >&2
        upto=$(( upto + COPIES < COPIES_MAX ? upto + COPIES : COPIES_MAX ))
    done
    rm -rf "${work_dir}/copies"
    echo "${says}"
}
# What the copies' times of both sides say: `slow`, `pass`, `unclear` or `more`, and the figures.
read_copies() {
    python3 - "${MAX_REGRESSION_PCT}" "${BY_COPIES}" "${COPIES_MAX}" "${COPIES}" "$1" "$2" <<'PY'
import statistics
import sys
from fractions import Fraction

# Exact, as the A/B is: as floats, 4.4 to 4 is 10.000000000000009 %, and over a limit of 10.
limit, by_copies = Fraction(sys.argv[1]), sys.argv[2] == "1"
most, step = int(sys.argv[3]), int(sys.argv[4])
escalate = most > 0
most = max(most, step)
if "MISSING" in sys.argv[5] + sys.argv[6]:
    sys.exit("bench_relative_check: a copy wrote no estimate")
base, head = (sorted(Fraction(x) for x in a.split()) for a in sys.argv[5:7])
timed = len(base)
fastest = [side[:3] for side in (base, head)]
if timed >= 4:
    base.pop()
    head.pop()


def apart(xs):
    return (max(xs) / min(xs) - 1) * 100


def slower(a, b):
    return (statistics.median(b) / statistics.median(a) - 1) * 100


beyond = (min(head) / max(base) - 1) * 100
pct, how = None, ""
if max(apart(base), apart(head)) <= limit:
    pct, how = slower(base, head), "by the medians"
# A third of the limit, as the noise of one run may be; this is a spread, and no CV.
elif escalate and max(apart(side) for side in fastest) <= limit / 3:
    pct, how = slower(*fastest), "by the three fastest"
# Two batches before a pass, where one file of each says little (see the header).
enough = min(2 * step, most) if escalate and (by_copies or how != "by the medians") else step
if pct is not None and abs(pct) <= limit and timed >= enough:
    verdict = "pass"
elif timed < most:
    verdict = "more"
elif pct is not None:
    verdict = "slow" if pct > limit else "pass"
else:
    verdict = "slow" if beyond > limit else "unclear"
if pct is not None:
    said = f": {float(pct):+.2f}% {how}"
elif verdict == "slow":
    said = (
        f", which do not agree, but even the fastest of the head is {float(beyond):+.2f}% "
        "slower than the slowest of the base"
    )
else:
    said = ", which do not agree"
print(
    f"{verdict} {timed} fresh copies of each{said}; copies of the base are up to "
    f"{float(apart(base)):.1f}% apart, of the head {float(apart(head)):.1f}%"
)
PY
}

if [[ -n "$(rows "* trial")" && -z "$(rows "*missing*")" ]]; then
    (( BY_COPIES )) || echo "==> Over the limit; timing ${COPIES} fresh copies of each program"
    for (( at = 0; at < ${#BENCH_IDS[@]}; at++ )); do
        [[ "${VERDICT[at]}" == trial ]] || continue
        # Not in a condition: a copy that writes no result has to stop the script.
        copies="$(judge_by_copies "${BENCH_IDS[at]}")"
        FRESH[at]="${copies%% *}"
        VERDICT[at]="$(verdict_of "${FIRST[at]}" "${RERUN[at]}" "${FRESH[at]}")"
        note="${BENCH_IDS[at]}: ${copies#* }"
        case "${VERDICT[at]} ${FRESH[at]}" in
            fail\ unclear) echo "FAIL: ${note}; the first A/B stands" ;;
            fail\ *) echo "FAIL: ${note}" ;;
            unclear\ *) echo "NO VERDICT: ${note}" ;;
            pass\ *)
                if (( BY_COPIES )); then
                    echo "PASS: ${note}"
                else
                    report "${note}: not the change, but the copy that was timed"
                fi ;;
        esac
    done
fi

# The verdict of the gate: the worst of its rows.
failed="$(rows "* fail")"
unclear="$(rows "* unclear")"
too_noisy="$(rows "* noisy")"
if [[ -n "${failed}" || -n "$(rows "*missing*")" ]]; then
    echo "FAIL: ${failed}"
    # Said in a variable, not a substitution inside the heredoc.
    detail=""
    if [[ -n "$(rows "* missing *")" ]]; then
        detail="; on the rerun, criterion estimates were missing"
    elif [[ -n "$(rows "slow slow * fail")" ]]; then
        detail=", and the rerun of both commits failed too"
    elif [[ -n "$(rows "slow noisy * fail")" ]]; then
        detail=", and the rerun of both commits was too noisy to overturn it"
    fi
    cat <<EOF
==> Relative frame-time gate FAILED.

A difference beyond ${MAX_REGRESSION_PCT}% on a same-runner back-to-back A/B is not
runner noise${detail}. It is the change, or
it is where the change moved other code: one kind of processor has read that as
+59 % (see why_timed above). Fresh copies of both programs were timed as well, if
BENCH_COPIES is not 0, and it was not the copy. Before calling it one or the other, count the
instructions of both builds (\`perf stat -e instructions:u\`): equal counts
point to placement but do not prove it, since one instruction can copy more
bytes (docs/agents/perf-and-panels.md); different counts are the change.
Reproduce locally:

    scripts/bench_relative_check.sh ${BASE_REF}

If the regression is intentional and justified, record the measurement in
docs/performance.md (that file documents changes that did NOT clear the bar as
well as ones that did) and raise BENCH_MAX_REGRESSION_PCT for this run.
EOF
    exit 1
fi

if [[ -n "${unclear}" ]]; then
    note="NO VERDICT on ${unclear}: copies of one program differ by more than ${MAX_REGRESSION_PCT}% on this machine"
    [[ -z "${too_noisy}" ]] || note+="; nor on ${too_noisy}: too noisy"
    report "${note}"
    echo "    Neither a pass nor a failure. Run it again on another machine, or count"
    echo "    the instructions of both builds (docs/performance.md)."
    exit 0
fi

if [[ -n "${too_noisy}" ]]; then
    others="No row regressed; the rows not named here are a pass."
    once="$(rows "pass slow - pass" rerun)"
    [[ -z "${once}" ]] || others="The rows not named here are a pass, but for ${once} on the rerun alone (above)."
    cat <<EOF
==> Relative frame-time gate: NO VERDICT (host too noisy to resolve the effect)
    on ${too_noisy}.
    ${others}

Measured sample spread exceeded ${MAX_NOISE_CV_PCT}% robust CV, so the noise band
(3x CV) is wide enough to swallow the ${MAX_REGRESSION_PCT}% regression this gate
tests for. The two back-to-back runs did not see a comparable machine, and the
common-mode cancellation the gate depends on does not hold. This is reported as
neither a pass nor a fail on purpose: a clean delta measured on a noisy host is
not evidence that nothing regressed. (v2.3.0 P1 read +2% contended and -5.13%
quiet — the same commit, opposite signs.)

No regression large enough to outrun the measured noise was found, so this does
not block. The absolute ceiling in bench_regression_check.sh still applies.

To get a real verdict, re-run on a quiet machine — or locally:

    scripts/bench_relative_check.sh ${BASE_REF}
EOF
    exit 0
fi
if (( ${#NOT_COMPARED[@]} )); then
    echo "==> PARTIAL: ${NOT_COMPARED[*]} not compared, the base has no such bench. The rest:"
fi
if (( ${#SAME_CODE[@]} )); then
    echo "==> ${SAME_CODE[*]}: the same code in both commits, not timed. The rest:"
fi
echo "==> Relative frame-time gate passed (no bench regressed beyond ${MAX_REGRESSION_PCT}%,"
echo "    on a host quiet enough for the comparison to mean something)."
