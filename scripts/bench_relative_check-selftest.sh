#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Offline selftest for scripts/bench_relative_check.sh's one rerun
# (v3.8.1, `T-CI-FRAMETIME-RETRY`). Its gate, from to-dos/ROADMAP.md: "a planted
# slowdown still fails; one slow first run passes and is reported".
#
# HOW. No benchmark runs. The script under test is copied into a scratch git
# repository with two commits (so `HEAD~1` resolves and its base worktree is
# real), and `BENCH_STUB_CARGO` points its two `cargo bench` calls at a stub
# that writes criterion's `estimates.json` for both gated benches. The stub
# knows which commit it is benching from its working directory (the base runs
# in the script's throwaway worktree) and which A/B from the baseline name
# (`relgate_*_retry` is the rerun), and reads the head's mean for each A/B
# from the environment. It writes no `sample.json`, so every run takes the
# script's "no sample data" path (not contended) and the verdict rests on the
# deltas alone. ~2 s; no network, no cargo.
#
# Run with `bash`: the executable bit does not survive core.fileMode=false
# trees.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
script="${here}/bench_relative_check.sh"
scratch="$(mktemp -d)"
trap 'rm -rf "${scratch}"' EXIT

repo="${scratch}/repo"
mkdir -p "${repo}/scripts"
cp "${script}" "${repo}/scripts/bench_relative_check.sh"
git -C "${repo}" init -q
git -C "${repo}" -c user.name=selftest -c user.email=selftest@invalid \
    -c commit.gpgsign=false add -A
git -C "${repo}" -c user.name=selftest -c user.email=selftest@invalid \
    -c commit.gpgsign=false commit -q -m base
echo change > "${repo}/file.txt"
git -C "${repo}" -c user.name=selftest -c user.email=selftest@invalid \
    -c commit.gpgsign=false add -A
git -C "${repo}" -c user.name=selftest -c user.email=selftest@invalid \
    -c commit.gpgsign=false commit -q -m head

stub="${scratch}/cargo-stub"
cat > "${stub}" <<'STUB'
#!/usr/bin/env bash
# Stub for `cargo bench ... --save-baseline NAME`: write each gated bench's
# mean for this commit and this A/B. Base: 4 ms. Head: STUB_HEAD_FIRST_NS on
# the first A/B, STUB_HEAD_RETRY_NS on the rerun.
set -euo pipefail
name=""
while (( $# )); do
    if [[ "$1" == "--save-baseline" ]]; then name="$2"; shift; fi
    shift
done
[[ -n "${name}" ]] || { echo "stub: no --save-baseline" >&2; exit 2; }
echo "${name}" >> "${STUB_LOG}"
case "${name}" in
    relgate_base*) ns=4000000 ;;
    relgate_head_retry) ns="${STUB_HEAD_RETRY_NS}" ;;
    relgate_head) ns="${STUB_HEAD_FIRST_NS}" ;;
    *) echo "stub: unexpected baseline ${name}" >&2; exit 2 ;;
esac
for id in nes_run_frame_nestest_fast nes_run_frame_flowing_palette_fast; do
    d="${CARGO_TARGET_DIR}/criterion/${id}/${name}"
    mkdir -p "${d}"
    printf '{"mean":{"point_estimate":%s}}\n' "${ns}" > "${d}/estimates.json"
done
STUB
# A scratch file in /tmp keeps its mode bits, unlike a tracked one here.
chmod +x "${stub}"

pass=0
fail=0
# case NAME EXPECTED_EXIT FIRST_NS RETRY_NS EXPECTED_RUNS GREP [BENCH_RETRY]
check() {
    local name="$1" want_rc="$2" first="$3" retry="$4" want_runs="$5" want_text="$6"
    local retry_knob="${7:-1}"
    local out log rc
    out="${scratch}/${name}.out"
    log="${scratch}/${name}.runs"
    : > "${log}"
    rm -rf "${scratch}/target"
    set +e
    CARGO_TARGET_DIR="${scratch}/target" BENCH_STUB_CARGO="${stub}" \
        STUB_LOG="${log}" STUB_HEAD_FIRST_NS="${first}" STUB_HEAD_RETRY_NS="${retry}" \
        BENCH_RETRY="${retry_knob}" GITHUB_STEP_SUMMARY="${scratch}/${name}.summary" \
        bash "${repo}/scripts/bench_relative_check.sh" HEAD~1 > "${out}" 2>&1
    rc=$?
    set -e
    local runs
    runs="$(wc -l < "${log}" | tr -d ' ')"
    if [[ "${rc}" == "${want_rc}" && "${runs}" == "${want_runs}" ]] \
        && grep -qF -- "${want_text}" "${out}"; then
        echo "ok   ${name} (exit ${rc}, ${runs} bench runs)"
        pass=$((pass + 1))
    else
        echo "FAIL ${name}: exit ${rc} (want ${want_rc}), ${runs} bench runs (want ${want_runs}), text '${want_text}'"
        sed 's/^/     | /' "${out}"
        fail=$((fail + 1))
    fi
}

# A real regression: 25 % slower on both A/Bs. Fails, after exactly one rerun.
check planted_slowdown_fails 1 5000000 5000000 4 \
    "and it held on a second A/B of both commits"
# The 854497d3 shape: +12.5 % on the first A/B, flat on the rerun. Passes, and
# says so: the log, the annotation and the step summary.
check one_slow_run_passes_and_is_reported 0 4500000 4000000 4 \
    "::warning title=Relative frame-time gate::the first A/B read"
# No regression: one A/B, no rerun.
check clean_run_does_not_rerun 0 4040000 4000000 2 \
    "Relative frame-time gate passed"
# BENCH_RETRY=0 restores the single-A/B gate: the slow first run fails.
check retry_off_fails_on_first_run 1 4500000 4000000 2 \
    "Relative frame-time gate FAILED" 0

# The step summary carries the report of a passing rerun.
if grep -qF "the rerun of both commits passed" \
    "${scratch}/one_slow_run_passes_and_is_reported.summary" 2>/dev/null; then
    echo "ok   rerun_pass_reaches_the_step_summary"
    pass=$((pass + 1))
else
    echo "FAIL rerun_pass_reaches_the_step_summary"
    fail=$((fail + 1))
fi

echo "bench_relative_check selftest: ${pass} passed, ${fail} failed"
(( fail == 0 ))
