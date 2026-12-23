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
#   scripts/perf/ab_check.sh                        # working tree vs HEAD
#   scripts/perf/ab_check.sh --base HEAD~1
#   scripts/perf/ab_check.sh --features ppu-idle-line-fast   # flag A/B, same tree
#   scripts/perf/ab_check.sh --both-features debug-hooks     # both sides as the frontend builds the core (v3.8.1)
#   scripts/perf/ab_check.sh --bench nes_run_frame_nestest   # one workload
#   scripts/perf/ab_check.sh --target snapshot_restore --bench vs_dual   # another bench target
#   scripts/perf/ab_check.sh --package rustynes-apu --target apu_throughput  # another crate (v3.2.0)
#   AB_MEASUREMENT_TIME=20 scripts/perf/ab_check.sh          # tighter intervals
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
repo_root="$(pwd)"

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
        --features) FEATURES="$2"; shift 2 ;;
        --both-features) BOTH_FEATURES="$2"; shift 2 ;;
        --bench) BENCH_FILTER="$2"; shift 2 ;;
        --target) BENCH_TARGET="$2"; shift 2 ;;
        --package) BENCH_PACKAGE="$2"; shift 2 ;;
        -h|--help) sed -n '2,60p' "${BASH_SOURCE[0]}"; exit 0 ;;
        *) echo "unknown argument: $1" >&2; exit 2 ;;
    esac
done

both_args=()
[[ -n "${BOTH_FEATURES}" ]] && both_args+=(--features "${BOTH_FEATURES}")
if ! base_sha="$(git rev-parse --verify --quiet "${BASE_REF}^{commit}")"; then
    # A failure, not a skip. Exit 0 here let a caller record a benchmark that
    # never ran as a success: quiet_ab.sh's queue wrote `rc=0` to FILE.done
    # (CodeRabbit on #604). No caller relies on 0; CI does not run this script.
    echo "FAIL: cannot resolve base ref '${BASE_REF}'; nothing was measured." >&2
    exit 2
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
export CRITERION_HOME="${repo_root}/target/criterion"

bench_args=()
[[ -n "${BENCH_FILTER}" ]] && bench_args+=("${BENCH_FILTER}")
bench_args+=(--warm-up-time "${WARMUP}" --measurement-time "${MEASUREMENT_TIME}")

echo "==> Adoption A/B  (the evidence rule is printed at the end)"
echo "    target    : ${BENCH_PACKAGE} / ${BENCH_TARGET}"
echo "    reference : ${base_sha:0:12} (${BASE_REF})"
if [[ -n "${FEATURES}" ]]; then
    echo "    candidate : same tree + features '${FEATURES}'"
else
    echo "    candidate : working tree"
fi
[[ ${#PIN[@]} -gt 0 ]] && echo "    pinned    : ${PIN[*]}"
[[ -n "${BOTH_FEATURES}" ]] && echo "    both sides: features '${BOTH_FEATURES}'"
echo "    timing    : ${WARMUP}s warm-up, ${MEASUREMENT_TIME}s measurement"
echo

# ---- Reference side -------------------------------------------------------
# A feature-flag A/B compares the SAME tree with and without the flag, so the
# reference is the working tree too; only a code A/B needs the worktree.
if [[ -n "${FEATURES}" ]]; then
    echo "==> Benching reference (flag off)"
    "${PIN[@]}" cargo bench -p "${BENCH_PACKAGE}" "${both_args[@]}" --bench "${BENCH_TARGET}" -- \
        "${bench_args[@]}" --save-baseline ab_ref >/dev/null
else
    echo "==> Benching reference (${base_sha:0:12}) in a throwaway worktree"
    git worktree add --detach "${work}/base" "${base_sha}" >/dev/null
    (
        cd "${work}/base"
        CARGO_TARGET_DIR="${REF_TARGET_DIR}" \
            "${PIN[@]}" cargo bench -p "${BENCH_PACKAGE}" "${both_args[@]}" --bench "${BENCH_TARGET}" -- \
            "${bench_args[@]}" --save-baseline ab_ref
    ) >/dev/null
fi

# ---- Candidate side, compared against it ----------------------------------
echo "==> Benching candidate, compared against the reference"
echo
feat_args=()
[[ -n "${FEATURES}" ]] && feat_args+=(--features "${FEATURES}")
"${PIN[@]}" cargo bench -p "${BENCH_PACKAGE}" "${both_args[@]}" "${feat_args[@]}" --bench "${BENCH_TARGET}" -- \
    "${bench_args[@]}" --baseline ab_ref 2>&1 \
    | grep -E "^[a-z][a-z0-9_]*|time:|change:|Performance has|No change" \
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
        "${bench_args[@]}" --baseline ab_ref 2>&1 \
        | grep -E "^[a-z][a-z0-9_]*|change:|Performance has|No change" \
        | sed 's/^/  /'
else
    (
        cd "${work}/base"
        CARGO_TARGET_DIR="${REF_TARGET_DIR}" \
            "${PIN[@]}" cargo bench -p "${BENCH_PACKAGE}" "${both_args[@]}" --bench "${BENCH_TARGET}" -- \
            "${bench_args[@]}" --baseline ab_ref
    ) 2>&1 \
        | grep -E "^[a-z][a-z0-9_]*|change:|Performance has|No change" \
        | sed 's/^/  /'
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
