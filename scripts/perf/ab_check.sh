#!/usr/bin/env bash
# ab_check.sh — adjudicate ONE optimization against the evidence-quality
# adoption rule it prints at the end (not an effect-size bar; see below).
#
# Companion to `bench_relative_check.sh`, and deliberately a different tool
# answering a different question:
#
#   bench_relative_check.sh  CI gate. "Did this commit regress by more than
#                            BENCH_MAX_REGRESSION_PCT (10%)?" Point estimates
#                            plus the 3x-robust-CV contention rule are the right
#                            statistics for that: the question is whether ONE
#                            delta could be noise.
#
#   ab_check.sh (this)       Adoption decision. "Is this change a reproduced,
#                            real gain?" That is a question about the MEAN of
#                            ~100 samples, where the confidence interval governs
#                            and the standard error falls as CV/sqrt(n). Applying
#                            the 3xCV rule here demands a quiet host no desktop
#                            provides and refuses every verdict -- a mistake made
#                            once, in v2.3.1 G1, and recorded in
#                            docs/performance.md so it is not repeated.
#
# So this script defers to criterion's own `--baseline` change analysis, which
# reports a change interval and a p-value. That is what P2/P3/P4 and G1 used.
#
# ## What it compares
#
# The WORKING TREE against a reference (default HEAD), back to back on the same
# host, each side built into a FRESH target directory of its own (until v2.9.1
# they shared one, and the candidate ran the reference's binary -- see the
# comment at the build step). The reference is built in a throwaway git
# worktree -- never a `git checkout`, so uncommitted work is never touched even
# if the run dies. Optionally applies extra cargo features to the candidate side
# only, which is how a default-OFF feature flag is adjudicated (G1 used exactly
# that shape).
#
# ## Usage
#
#   scripts/perf/ab_check.sh                        # working tree vs HEAD, all three sets
#   scripts/perf/ab_check.sh --set shipped           # one set (core, shipped, frontend)
#   scripts/perf/ab_check.sh --base HEAD~1
#   scripts/perf/ab_check.sh --features ppu-idle-line-fast   # flag A/B, same tree
#   scripts/perf/ab_check.sh --both-features debug-hooks     # both sides as the frontend builds the core (v3.8.1)
#   scripts/perf/ab_check.sh --bench nes_run_frame_nestest   # one workload
#   scripts/perf/ab_check.sh --target snapshot_restore --bench vs_dual   # another bench target
#   scripts/perf/ab_check.sh --package rustynes-apu --target apu_throughput  # another crate (v3.2.0)
#   AB_MEASUREMENT_TIME=20 scripts/perf/ab_check.sh          # tighter intervals
#
# ## What it measures (v3.8.2, S3.2)
#
# Three builds are shipped, and without an option this measures all of them:
#
#   core      `rustynes-core/full_frame` with the default features: the libretro
#             core and every headless tool.
#   shipped   the same benches with `hd-pack` and `debug-hooks`: how the desktop
#             and mobile apps build the core. The record for HD packs is off, as in
#             an ordinary game, and on in `nestest_fast_hd` (v3.8.3).
#   frontend  `rustynes-frontend/frame_turn` with `full`: a turn of the desktop's
#             emulation thread plain, with run-ahead and in a race, and the
#             ghost's own thread (ADR 0056).
#
# Until v3.8.2 only `core` was, so work behind a feature the apps switch on, or
# anywhere in the frontend, could be adopted or rejected on a number that did not
# contain it. The frontend set is the slow one: two builds of the whole program
# with the release profile, a quarter of an hour each or more.
#
# ## Which compiler
#
# Both sides are built by the compiler the WORKING TREE pins (v3.8.3). Each used to
# be built by its own pin, so across a move of the pin the compiler's change of speed
# was read as the code's. `--own-toolchains` builds each by its own pin: with a
# working tree that differs from the reference in the pin alone, that times the
# compiler. A `RUSTUP_TOOLCHAIN` in the environment is used for both.
#
# `--set` picks one. `--bench FILTER` alone measures the sets that have a row the
# filter (criterion's: a regular expression, anywhere in the name) matches; one
# that matches no row anywhere is refused, and a set that ran none is an error, not
# a silent success. Any of `--package`, `--target`, `--features` and
# `--both-features` describes a single measurement of its own, as before.
#
# CPU pinning (`taskset`) is applied when available: measured on this project's
# host it took robust CV from 2.73% to 1.95%, which narrows every confidence
# interval for free.
#
# ## Reading the result
#
# criterion prints, per workload, `change: [lo mid hi] (p = ...)`, and the run
# ends with an A/B/A order-bias control plus the full adoption rule.
#
# The bar is EVIDENCE QUALITY, not effect size (maintainer decision, v2.3.1): a
# consistent, reproduced, statistically clean gain is adoptable even below 3%.
# What is NOT negotiable is the second independent run -- a single run has
# already produced a p=0.00 result on all four workloads that was pure artifact.
# A mixed-sign result across workloads is a rejection, not an average.
#
# Record the outcome in docs/performance.md either way -- including rejections
# with their numbers. That convention is why this campaign could skip so many
# already-settled dead ends.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/../.."

BASE_REF="HEAD"
FEATURES=""
# v3.8.1: features applied to BOTH sides (`--both-features`), so an A/B can
# measure the configuration a frontend ships rather than the bare core. The
# frontend builds `rustynes-core` with `debug-hooks` on every target, the
# browser demo included, and no bench enabled it before; with it the core
# executes 4-5% more instructions a frame (docs/performance.md, the v3.8.1
# core section).
BOTH_FEATURES=""
BENCH_FILTER=""
SET=""
# Set by an option that describes a measurement of its own (see "What it measures").
OWN=0
OWN_TOOLCHAINS=0
# The criterion bench TARGET (a `[[bench]]` in rustynes-core). `full_frame` is
# the frame-cost workloads the adoption rule was written for. Until v2.9.1 it
# was the only target this script could run, which is why v2.9.0 could record
# the dual cabinet's serialize cost (NL-09) but not adjudicate a fix for it: a
# serialize change does not move a frame.
BENCH_TARGET="full_frame"
# The crate that owns BENCH_TARGET (v3.2.0; `rustynes-core` before, which put
# the chip crates' own benches, such as the APU's, out of reach).
BENCH_PACKAGE="rustynes-core"
MEASUREMENT_TIME="${AB_MEASUREMENT_TIME:-10}"
WARMUP="${AB_WARMUP_TIME:-2}"

while [[ $# -gt 0 ]]; do
    case "$1" in
        --base) BASE_REF="$2"; shift 2 ;;
        --set) SET="$2"; shift 2 ;;
        --own-toolchains) OWN_TOOLCHAINS=1; shift ;;
        --features) FEATURES="$2"; OWN=1; shift 2 ;;
        --both-features) BOTH_FEATURES="$2"; OWN=1; shift 2 ;;
        --bench) BENCH_FILTER="$2"; shift 2 ;;
        --target) BENCH_TARGET="$2"; OWN=1; shift 2 ;;
        --package) BENCH_PACKAGE="$2"; OWN=1; shift 2 ;;
        -h|--help) sed -n '2,/^set -euo/{/^#/p;}' "${BASH_SOURCE[0]}"; exit 0 ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done

if [[ -n "${SET}" && "${OWN}" == 1 ]]; then
    echo "--set names a whole measurement; it does not go with --package, --target, --features or --both-features" >&2
    exit 2
fi
# The rows of a set, as criterion names them, read from the bench that has them.
set_rows() {
    local prefix="" bench=crates/rustynes-core/benches/full_frame.rs
    if [[ "$1" == frontend ]]; then
        prefix="frontend/"
        bench=crates/rustynes-frontend/benches/frame_turn.rs
    fi
    # A call can stand on several lines, so the file is read as one.
    # The row with the HD record exists only where the `hd-pack` feature is on.
    tr '\n' ' ' < "${bench}" | grep -oE 'bench_(function\( *|row\( *c, *)"[^"]+"' |
        sed -E "s/.*\"([^\"]+)\"/${prefix//\//\\/}\\1/" |
        if [[ "$1" == core ]]; then grep -v '_hd$'; else cat; fi
}
SETS=()
case "${SET}" in
    "") if [[ "${OWN}" == 1 ]]; then SETS=(own); elif [[ -z "${BENCH_FILTER}" ]]; then SETS=(core shipped frontend)
        else
            # Do not spend half an hour building a bench without such a row.
            for name in core shipped frontend; do
                if grep -qE -- "${BENCH_FILTER}" <<<"$(set_rows "${name}")"; then SETS+=("${name}"); fi
            done
            if [[ ${#SETS[@]} == 0 ]]; then
                echo "FAIL: --bench '${BENCH_FILTER}' matches no row of any set; nothing was measured. The rows:" >&2
                { set_rows core; set_rows frontend; } | sed 's/^/    /' >&2
                exit 2
            fi
        fi ;;
    core|shipped|frontend) SETS=("${SET}") ;;
    *) echo "unknown set: ${SET} (core, shipped or frontend)" >&2; exit 2 ;;
esac

if ! base_sha="$(git rev-parse --verify --quiet "${BASE_REF}^{commit}")"; then
    # A failure, not a skip. Exit 0 here let a caller record a benchmark that
    # never ran as a success: quiet_ab.sh's queue wrote `rc=0` to FILE.done
    # (CodeRabbit on #604). No caller relies on 0; CI does not run this script.
    echo "FAIL: cannot resolve base ref '${BASE_REF}'; nothing was measured." >&2
    exit 2
fi

if [[ "${OWN_TOOLCHAINS}" == 1 ]]; then
    unset RUSTUP_TOOLCHAIN
    echo "==> Each side is built by the compiler it pins"
else
    if [[ -z "${RUSTUP_TOOLCHAIN:-}" ]]; then
        RUSTUP_TOOLCHAIN="$(sed -nE 's/^channel *= *"([^"]+)".*/\1/p' rust-toolchain.toml)"
        if [[ -z "${RUSTUP_TOOLCHAIN}" ]]; then
            echo "FAIL: rust-toolchain.toml names no channel; nothing was measured." >&2
            exit 2
        fi
    fi
    export RUSTUP_TOOLCHAIN
    echo "==> Both sides are built by Rust ${RUSTUP_TOOLCHAIN}"
fi

# Pin to a fixed CPU set when possible. Frequency scaling and scheduler
# migration are the dominant noise sources on a desktop; pinning removes the
# second and stabilises the first.
PIN=()
if command -v taskset >/dev/null 2>&1; then
    ncpu="$(nproc 2>/dev/null || echo 1)"
    if [[ "${ncpu}" -ge 6 ]]; then
        PIN=(taskset -c 2-5)
    fi
fi

work="$(mktemp -d)"
cleanup() {
    git worktree remove --force "${work}/base" >/dev/null 2>&1 || true
    rm -rf "${work}"
}
trap cleanup EXIT

# BOTH SIDES BUILD INTO FRESH TARGET DIRECTORIES OF THEIR OWN (v2.9.1): the
# candidate into `${work}/target-cand` (the reference into `target-ref`, below).
# The candidate used to build into `${repo_root}/target`, and after the
# reference fix below it still ran a STALE binary: an earlier run of the old
# script had left same-named artifacts there, newer than the working tree, and
# cargo reported them fresh. A fresh directory per run cannot inherit anything.
# It costs one full build per side per run, which the reference already paid.
export CARGO_TARGET_DIR="${work}/target-cand"
# THE REFERENCE BUILDS INTO ITS OWN TARGET DIRECTORY (v2.9.1). Until then both
# sides shared `${repo_root}/target`, and that silently made every code A/B
# compare the REFERENCE WITH ITSELF. Cargo names a workspace member's artifacts
# by a hash of its path RELATIVE TO THE WORKSPACE ROOT, so the throwaway
# worktree and the working tree produce the same file names, and freshness is
# judged by mtime: a working tree edited before the run is older than the
# reference build, so the candidate `cargo bench` reports it fresh and runs the
# reference's binary. Found on NL-09, whose candidate measured identical to its
# reference; the binary still carried the deleted worktree's
# CARGO_MANIFEST_DIR, and cargo "finished in 0.11s" without compiling the
# working tree at all. Feature-flag A/Bs (same tree) were never affected.
#
# criterion keeps baselines under `$CRITERION_HOME` (default: the target
# directory), so it is pinned to ONE place for both sides, or the candidate
# could not find the reference's `ab_ref` baseline.
REF_TARGET_DIR="${work}/target-ref"
#
# A new one for every run (v3.8.3): the names are the same each time, and a result of
# an earlier run could stand in for a row the reference never wrote.
export CRITERION_HOME="${work}/criterion"

bench_args=()
[[ -n "${BENCH_FILTER}" ]] && bench_args+=("${BENCH_FILTER}")
bench_args+=(--warm-up-time "${WARMUP}" --measurement-time "${MEASUREMENT_TIME}")

echo "==> Adoption A/B  (the evidence rule is printed at the end)"
echo "    reference : ${base_sha:0:12} (${BASE_REF})"
[[ ${#PIN[@]} -gt 0 ]] && echo "    pinned    : ${PIN[*]}"
echo "    timing    : ${WARMUP}s warm-up, ${MEASUREMENT_TIME}s measurement"
[[ -n "${FEATURES}" ]] || git worktree add --detach "${work}/base" "${base_sha}" >/dev/null

# One set: the reference, the candidate, and the reference again.
measured=0
measure() {
local set_name="$1"
case "${set_name}" in
    core) BENCH_PACKAGE=rustynes-core BENCH_TARGET=full_frame BOTH_FEATURES="" ;;
    shipped) BENCH_PACKAGE=rustynes-core BENCH_TARGET=full_frame BOTH_FEATURES="hd-pack,debug-hooks" ;;
    frontend) BENCH_PACKAGE=rustynes-frontend BENCH_TARGET=frame_turn BOTH_FEATURES="full" ;;
esac
local both_args=() feat_args=()
[[ -n "${BOTH_FEATURES}" ]] && both_args+=(--features "${BOTH_FEATURES}")
# The sets share bench names, so each has a baseline of its own.
local baseline="ab_ref_${set_name}"
echo
echo "==> SET ${set_name}"
if [[ -z "${FEATURES}" ]] && ! grep -sqxF "name = \"${BENCH_TARGET}\"" "${work}/base/crates/${BENCH_PACKAGE}/Cargo.toml"; then
    echo "    NOT MEASURED: ${base_sha:0:12} has no bench '${BENCH_TARGET}' in ${BENCH_PACKAGE}."
    return 0
fi
measured=1
echo "    target    : ${BENCH_PACKAGE} / ${BENCH_TARGET}"
if [[ -n "${FEATURES}" ]]; then
    echo "    candidate : same tree + features '${FEATURES}'"
else
    echo "    candidate : working tree"
fi
[[ -n "${BOTH_FEATURES}" ]] && echo "    both sides: features '${BOTH_FEATURES}'"
echo

# ---- Compile first, on every core ------------------------------------------
# The measured commands are pinned to four cores, and so was the compiling they
# start: the `frontend` set took about a quarter of an hour a side that way. The
# same commands with `--no-run` and without the pin leave the pinned ones only
# to run what is built. It matters beyond this run, too: a compile cache such as
# sccache starts its server from the first compile it is asked for, the server
# keeps the pin of whatever started it, and every later build on the machine
# then compiles on four cores until that server ends. A feature-flag comparison
# has both sides in one target directory and builds them in turn, so it keeps
# compiling where it measures.
if [[ -z "${FEATURES}" ]]; then
    echo "==> Compiling both sides"
    # The working tree's bench measures both (v3.8.3), so that a change of the bench is
    # not read as a change of the code. A reference that cannot build it has its own.
    local source="crates/${BENCH_PACKAGE}/benches/${BENCH_TARGET}.rs"
    compile_reference() {
        ( cd "${work}/base" && CARGO_TARGET_DIR="${REF_TARGET_DIR}" \
            cargo bench -p "${BENCH_PACKAGE}" "${both_args[@]}" --bench "${BENCH_TARGET}" --no-run )
    }
    # Asked for each set, from the reference's own file: another set's features may need
    # what the reference lacks.
    git -C "${work}/base" show "HEAD:${source}" > "${work}/own-bench"
    if [[ -f "${source}" ]] && ! cmp -s "${source}" "${work}/own-bench"; then
        cp "${source}" "${work}/base/${source}"
        if ! compile_reference; then
            echo "    NOTE: the reference does not build this tree's bench; it is measured by its own."
            cp "${work}/own-bench" "${work}/base/${source}"
            compile_reference
        fi
    else
        compile_reference
    fi
    cargo bench -p "${BENCH_PACKAGE}" "${both_args[@]}" --bench "${BENCH_TARGET}" --no-run
    # Compiling warms the processor; let it settle before the first figure.
    sleep "${AB_SETTLE_TIME:-20}"
fi

# ---- Reference side -------------------------------------------------------
# A feature-flag A/B compares the SAME tree with and without the flag, so the
# reference is the working tree too; only a code A/B needs the worktree.
if [[ -n "${FEATURES}" ]]; then
    echo "==> Benching reference (flag off)"
    "${PIN[@]}" cargo bench -p "${BENCH_PACKAGE}" "${both_args[@]}" --bench "${BENCH_TARGET}" -- \
        "${bench_args[@]}" --save-baseline "${baseline}" > "${work}/reference.out"
else
    echo "==> Benching reference (${base_sha:0:12}) in a throwaway worktree"
    (
        cd "${work}/base"
        CARGO_TARGET_DIR="${REF_TARGET_DIR}" \
            "${PIN[@]}" cargo bench -p "${BENCH_PACKAGE}" "${both_args[@]}" --bench "${BENCH_TARGET}" -- \
            "${bench_args[@]}" --save-baseline "${baseline}"
    ) > "${work}/reference.out"
fi
# Criterion is content with a filter that matches nothing.
if ! grep -q "time:" "${work}/reference.out"; then
    echo "FAIL: ${set_name}: no row matches '${BENCH_FILTER}'; nothing was measured." >&2
    exit 2
fi

# ---- Candidate side, compared against it ----------------------------------
echo "==> Benching candidate, compared against the reference"
echo
[[ -n "${FEATURES}" ]] && feat_args+=(--features "${FEATURES}")
"${PIN[@]}" cargo bench -p "${BENCH_PACKAGE}" "${both_args[@]}" "${feat_args[@]}" --bench "${BENCH_TARGET}" -- \
    "${bench_args[@]}" --baseline "${baseline}" 2>&1 \
    | grep -E "^[a-z][a-z0-9_/]*|time:|change:|Performance has|No change" \
    | sed 's/^/  /'

# ---- ORDER-BIAS CONTROL (A/B/A) -------------------------------------------
# The reference is always benched FIRST, so anything that makes the machine
# monotonically faster over the life of the run — page cache warming, CPU
# governor ramping, a background job finishing, thermal/boost settling — is
# indistinguishable from "the candidate is faster". This is not hypothetical:
# v2.3.1 G2's first run reported a clean −1.84%..−2.75% (p=0.00 on all four
# workloads) for a `#[repr(C)]` layout change that, re-measured, showed no
# effect at all. The candidate had not improved; the machine had.
#
# So bench the REFERENCE a second time, last, against its own first run. Any
# change reported below is pure position-in-the-run bias and is the noise floor
# the candidate's numbers must be read against. Ideally it is "No change" on
# every workload; if it is not, the candidate result above is worth exactly as
# much as this drift is small.
echo
echo "==> Order-bias control: re-benching the REFERENCE against itself, last"
echo
if [[ -n "${FEATURES}" ]]; then
    "${PIN[@]}" cargo bench -p "${BENCH_PACKAGE}" "${both_args[@]}" --bench "${BENCH_TARGET}" -- \
        "${bench_args[@]}" --baseline "${baseline}" 2>&1 \
        | grep -E "^[a-z][a-z0-9_/]*|change:|Performance has|No change" \
        | sed 's/^/  /'
else
    (
        cd "${work}/base"
        CARGO_TARGET_DIR="${REF_TARGET_DIR}" \
            "${PIN[@]}" cargo bench -p "${BENCH_PACKAGE}" "${both_args[@]}" --bench "${BENCH_TARGET}" -- \
            "${bench_args[@]}" --baseline "${baseline}"
    ) 2>&1 \
        | grep -E "^[a-z][a-z0-9_/]*|change:|Performance has|No change" \
        | sed 's/^/  /'
fi
}

for set_name in "${SETS[@]}"; do
    measure "${set_name}"
done
if [[ "${measured}" == 0 ]]; then
    # As for a base that does not resolve: nothing measured is not a success.
    echo "FAIL: the reference has none of the benches asked for; nothing was measured." >&2
    exit 2
fi

cat <<'EOF'

READ THE ORDER-BIAS CONTROL FIRST. It re-benches the reference against itself,
so whatever it reports is drift from position-in-the-run alone. If it is not
"No change" on every workload, the candidate numbers above carry at least that
much systematic error and a small result is not interpretable.

ADOPTION RULE (maintainer decision, v2.3.1): a consistent, well-established gain
is adoptable even below 3%. The old flat ">3%" bar existed to stop noise-chasing,
not because 2% is worthless -- so the burden moved from EFFECT SIZE to EVIDENCE
QUALITY. Adopt when ALL of:

  * reproduced by a SECOND INDEPENDENT RUN (not a re-read of the same run);
  * p < 0.05 on the workloads that moved;
  * the order-bias control reports no drift;
  * the sign is consistent across workloads -- mixed signs is a rejection, never
    something to average;
  * the shipped `_fast` variants move (fast_dotloop is default-on since v2.2.3,
    so a change that only moves the non-fast variants moves nothing a user runs).

The second run is not optional ceremony. v2.3.1 G2 produced a textbook -1.84%..
-2.75% at p=0.00 on ALL FOUR workloads, from an order-bias artifact; it measured
as exactly zero on re-run. Under a size-only bar that would have been rejected
for being under 3%. Under an evidence-based bar it is rejected for the right
reason -- it was never real.

Record the outcome in docs/performance.md either way, rejections included.
EOF
