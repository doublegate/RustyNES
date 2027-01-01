#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Offline selftest for scripts/bench_relative_check.sh's one rerun
# (v3.8.1, `T-CI-FRAMETIME-RETRY`). Its gate, from to-dos/ROADMAP.md: "a planted
# slowdown still fails; one slow first run passes and is reported".
#
# HOW. No benchmark runs. The script under test is copied into a scratch git
# repository with two commits (so `HEAD~1` resolves and its base worktree is
# real), and `BENCH_STUB_CARGO` points its two `cargo bench --no-run` builds at
# a stub. For each it writes a small script into the target directory it was
# given, as cargo writes the bench binary, and names it on stdout in cargo's
# JSON. That "binary" carries the path of the checkout it was built from, which
# is what the script under test looks for, and when run it writes criterion's
# `estimates.json` for both gated benches. It knows which A/B from the baseline name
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

# A git hook exports these; inherited, they would point every `git` below,
# and the script under test, at the calling repository (Antigravity on #808).
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_OBJECT_DIRECTORY \
    GIT_ALTERNATE_OBJECT_DIRECTORIES
# And no caller's own gate settings: every run below sets what it needs. Most
# cases are about the verdict, which is the same for every build: they run one.
export BENCH_SETS=core
# Two copies of each program where a row fails (v3.8.3): enough for every rule.
export BENCH_COPIES=2
# And no more than those, and the A/Bs on every processor: the cases of v3.8.4 set these.
export BENCH_COPIES_MAX=0 BENCH_BY_COPIES=0
unset BENCH_MAX_REGRESSION_PCT BENCH_MAX_NOISE_CV_PCT BENCH_RETRY BENCH_BASE_REF \
    BENCH_MEASUREMENT_TIME GITHUB_STEP_SUMMARY
repo="${scratch}/repo"
mkdir -p "${repo}/scripts" "${repo}/crates/rustynes-core" "${repo}/crates/rustynes-frontend"
printf '[[bench]]\nname = "full_frame"\n' > "${repo}/crates/rustynes-core/Cargo.toml"
printf '[[bench]]\nname = "gfx_blit"\n' > "${repo}/crates/rustynes-frontend/Cargo.toml"
cp "${script}" "${repo}/scripts/bench_relative_check.sh"
git -C "${repo}" init -q
git -C "${repo}" -c user.name=selftest -c user.email=selftest@invalid \
    -c commit.gpgsign=false add -A
git -C "${repo}" -c user.name=selftest -c user.email=selftest@invalid \
    -c commit.gpgsign=false -c core.hooksPath=/dev/null commit -q -m base
echo "// change" > "${repo}/crates/rustynes-core/lib.rs"
git -C "${repo}" -c user.name=selftest -c user.email=selftest@invalid \
    -c commit.gpgsign=false add -A
git -C "${repo}" -c user.name=selftest -c user.email=selftest@invalid \
    -c commit.gpgsign=false -c core.hooksPath=/dev/null commit -q -m head

stub="${scratch}/cargo-stub"
cat > "${scratch}/bench-stub" <<'STUB'
# Stub for the bench binary, run as `BIN --bench ... --save-baseline NAME`: write
# each gated bench's mean for this commit and this A/B. Base: 4 ms. Head:
# STUB_HEAD_FIRST_NS on the first A/B, STUB_HEAD_RETRY_NS on the rerun; the word
# MISSING writes no estimate at all. STUB_RETRY_NOISY=1 also writes criterion's
# sample.json and tukey.json for both rerun baselines (the script needs both to
# judge noise), with a robust CV near 20 %, so it reads the rerun as contended.
set -euo pipefail
name=""
while (( $# )); do
    if [[ "$1" == "--save-baseline" ]]; then name="$2"; shift; fi
    shift
done
[[ -n "${name}" ]] || { echo "stub: no --save-baseline" >&2; exit 2; }
echo "${name}" >> "${STUB_LOG}"
case "${name}" in
    relgate_base_*) ns=4000000 ;;
    relgate_head_*_retry) ns="${STUB_HEAD_RETRY_NS}" ;;
    relgate_head_*) ns="${STUB_HEAD_FIRST_NS}" ;;
    *) echo "stub: unexpected baseline ${name}" >&2; exit 2 ;;
esac
# A row that fails is timed again on copies of each binary (`..._copy1`, `..._copy2`). They read
# as the first A/B did, unless STUB_COPIES names them: those of the base, then of the head.
if [[ "${name}" =~ _copy[0-9]+$ && -n "${STUB_COPIES:-}" ]]; then
    read -r -a copies <<<"${STUB_COPIES}"
    at=$(( ${name##*_copy} - 1 ))
    [[ "${name}" != relgate_head_* ]] || at=$(( at + ${#copies[@]} / 2 ))
    ns="${copies[at]}"
fi
# STUB_ONLY=SET: only that build of the head is the slow one.
case "${name}" in
    relgate_head_"${STUB_ONLY:-}"*) ;;
    relgate_*_copy[1-9]*) [[ -n "${STUB_COPIES:-}" ]] || ns=4000000 ;;
    *) ns=4000000 ;;
esac
case "${name}" in
    *_frontend*) ids="frontend/turn_plain frontend/turn_run_ahead_1 frontend/turn_race frontend/race_ghost_block" ;;
    *_shipped*) ids="nes_run_frame_nestest_fast nes_run_frame_flowing_palette_fast nes_run_frame_nestest_fast_hd" ;;
    *) ids="nes_run_frame_nestest_fast nes_run_frame_flowing_palette_fast" ;;
esac
slow="${ns}"
for id in ${ids}; do
    # STUB_ROW=REGEX: only those rows are slow; STUB_ROW_RETRY: others on the rerun.
    row="${STUB_ROW:-.}"
    [[ "${name}" != *_retry ]] || row="${STUB_ROW_RETRY:-${row}}"
    [[ "${name}" != *_copy* ]] || row="${STUB_ROW_COPY:-${row}}"
    ns="${slow}"
    [[ "${id}" =~ ${row} ]] || ns=4000000
    # STUB_NESTEST and STUB_FLOWING, "FIRST RERUN COPIES": what each look at that row reads, one
    # of pass, slow, noisy, missing, unclear (copies alone) and crash.
    says=""
    case "${id}" in
        *nestest_fast) says="${STUB_NESTEST:-}" ;;
        *flowing_palette_fast) says="${STUB_FLOWING:-}" ;;
    esac
    if [[ -n "${says}" ]]; then
        read -r says_first says_rerun says_copies <<<"${says}"
        says="${says_first}"
        [[ "${name}" != *_retry ]] || says="${says_rerun}"
        [[ "${name}" != *_copy* ]] || says="${says_copies}"
        case "${says} ${name}" in
            slow\ relgate_head_*) ns=5000000 ;;
            missing\ *) ns=MISSING ;;
            "unclear "relgate_base_*_copy1) ns=2200000 ;;
            crash\ relgate_head_*) echo "stub: the bench crashed" >&2; exit 134 ;;
            *) ns=4000000 ;;
        esac
    fi
    d="${CRITERION_HOME}/${id}/${name}"
    mkdir -p "${d}"
    [[ "${ns}" == "MISSING" ]] && continue
    printf '{"mean":{"point_estimate":%s}}\n' "${ns}" > "${d}/estimates.json"
    # STUB_FIRST_NOISY=REGEX: those rows are noisy on the first A/B.
    if [[ "${says}" == noisy ]] || [[ "${name}" == *_retry && "${STUB_RETRY_NOISY:-0}" == "1" \
            && "${id}" =~ ${STUB_NOISY_ROW:-.} ]] \
        || [[ "${name}" != *_retry && "${id}" =~ ${STUB_FIRST_NOISY:-^$} ]]; then
        # Ten one-iteration samples spread +-30 % around the mean: a robust
        # CV far above the 3.33 % default, and no sample outside fences that
        # wide, so only the CV marks the run contended.
        printf '{"iters":[1,1,1,1,1,1,1,1,1,1],"times":[%s]}\n' \
            "$(awk -v m="${ns}" 'BEGIN { split("0.7 0.75 0.8 0.9 1.0 1.0 1.1 1.2 1.25 1.3", f, " ");
                for (i = 1; i <= 10; i++) printf "%s%d", (i > 1 ? "," : ""), m * f[i] }')" \
            > "${d}/sample.json"
        printf '[0,1,100000000000,100000000000]\n' > "${d}/tukey.json"
    fi
done
if [[ "${name}" == "${STUB_COPY_CRASH:-}" ]]; then echo "stub: a copy crashed" >&2; exit 134; fi
STUB
cat > "${stub}" <<'STUB'
#!/usr/bin/env bash
# Stub for `cargo bench ... --no-run --message-format=json`. Like cargo, it
# names the binary after the target and not after the checkout. STUB_SAME=same-file
# hands the second build the first one's binary, which is what cargo did while
# both commits shared a target directory.
set -euo pipefail
[[ " $* " == *" --no-run "* ]] || { echo "stub: only builds" >&2; exit 2; }
package=""; bench=""; features="-"
for (( i = 1; i <= $#; i++ )); do
    next=$(( i + 1 ))
    case "${!i}" in
        -p) package="${!next}" ;;
        --bench) bench="${!next}" ;;
        --features) features="${!next}" ;;
    esac
done
# A bench that uses what only the head has does not build in the base's worktree.
source="crates/${package}/benches/${bench}.rs"
if [[ -f "${source}" ]] && grep -q "NEEDS THE HEAD" "${source}" && [[ "$(pwd -P)" == */base ]] \
    && { [[ "${features}" == *hd-pack* ]] || ! grep -q "WITH HD" "${source}"; }; then exit 101; fi
[[ -z "${STUB_SOURCES:-}" || ! -f "${source}" ]] || grep -o "MARK [A-Z]*" "${source}" >> "${STUB_SOURCES}" || true
[[ -z "${STUB_BUILDS:-}" ]] || echo "${package} ${bench} ${features}" >> "${STUB_BUILDS}"
exe="${CARGO_TARGET_DIR}/${bench}-stub-${features//,/_}"
mkdir -p "${CARGO_TARGET_DIR}"
if [[ "${STUB_SAME:-}" == "same-file" && -f "${STUB_SAME_AS}" ]]; then
    cp "${STUB_SAME_AS}" "${exe}"
else
    { echo '#!/usr/bin/env bash'
      echo "# built from $(pwd -P)/crates/${package}"
      cat "${STUB_BENCH}"; } > "${exe}"
    chmod +x "${exe}"
    [[ "${STUB_SAME:-}" != "same-file" ]] || cp -p "${exe}" "${STUB_SAME_AS}"
fi
echo '{"reason":"compiler-artifact","target":{"name":"rustynes_core","kind":["lib"]},"executable":null}'
printf '{"reason":"compiler-artifact","target":{"name":"%s","kind":["bench"]},"executable":"%s"}\n' "${bench}" "${exe}"
STUB
export STUB_BENCH="${scratch}/bench-stub" STUB_SAME_AS="${scratch}/first-built"
# A scratch file in /tmp keeps its mode bits, unlike a tracked one here.
chmod +x "${stub}"

pass=0
fail=0
# check NAME EXPECTED_EXIT FIRST_NS RETRY_NS EXPECTED_RUNS GREP [BENCH_RETRY]
#       [NOISY] [MUST-NOT-GREP]
check() {
    local name="$1" want_rc="$2" first="$3" retry="$4" want_runs="$5" want_text="$6"
    local retry_knob="${7:-1}" noisy="${8:-0}" absent="${9:-}"
    local out log rc
    out="${scratch}/${name}.out"
    log="${scratch}/${name}.runs"
    : > "${log}"
    [[ -n "${KEEP_TARGET:-}" ]] || rm -rf "${scratch}/target"
    set +e
    # The limits are pinned, so a caller's own BENCH_* values cannot move a
    # verdict (Antigravity on #808).
    env -u BENCH_BASE_REF -u BENCH_MEASUREMENT_TIME \
        CARGO_TARGET_DIR="${scratch}/target" BENCH_STUB_CARGO="${stub}" \
        BENCH_MAX_REGRESSION_PCT=10 BENCH_MAX_NOISE_CV_PCT=3.33 \
        STUB_LOG="${log}" STUB_HEAD_FIRST_NS="${first}" STUB_HEAD_RETRY_NS="${retry}" \
        STUB_RETRY_NOISY="${noisy}" \
        BENCH_RETRY="${retry_knob}" GITHUB_STEP_SUMMARY="${scratch}/${name}.summary" \
        bash "${repo}/scripts/bench_relative_check.sh" HEAD~1 > "${out}" 2>&1
    rc=$?
    set -e
    local runs
    runs="$(wc -l < "${log}" | tr -d ' ')"
    if [[ "${rc}" == "${want_rc}" && "${runs}" == "${want_runs}" ]] \
        && grep -qF -- "${want_text}" "${out}" \
        && { [[ -z "${absent}" ]] || ! grep -qF -- "${absent}" "${out}"; }; then
        echo "ok   ${name} (exit ${rc}, ${runs} bench runs)"
        pass=$((pass + 1))
    else
        echo "FAIL ${name}: exit ${rc} (want ${want_rc}), ${runs} bench runs (want ${want_runs}), text \"${want_text}\"${absent:+, not \"${absent}\"}"
        sed 's/^/     | /' "${out}"
        fail=$((fail + 1))
    fi
}

# A real regression: 25 % slower on both A/Bs. Fails, after exactly one rerun.
check planted_slowdown_fails 1 5000000 5000000 12 \
    "and the rerun of both commits failed too"
# The 854497d3 shape: +12.5 % on the first A/B, flat on the rerun. Passes, and
# says so: the log, the annotation and the step summary.
check one_slow_run_passes_and_is_reported 0 4500000 4000000 4 \
    "::warning title=Relative frame-time gate::the first A/B read"
# No regression: one A/B, no rerun.
check clean_run_does_not_rerun 0 4040000 4000000 2 \
    "Relative frame-time gate passed"
# BENCH_RETRY=0 restores the single-A/B gate: the slow first run fails, if the copies agree.
check retry_off_fails_on_first_run 1 4500000 4000000 10 \
    "Relative frame-time gate FAILED" 0
# A missing estimate is a broken harness: it fails at once, with no rerun.
check missing_estimate_fails_without_rerun 1 MISSING 4000000 2 \
    "criterion estimates missing" 1 0 "benching both commits once more"
# Nor is a mean that no program can have. Read as a time, each but NaN was a
# speed-up of a hundred per cent (v3.8.4), and the copies are read the same way.
for mean in 0 -5000000 true NaN '"4000000"'; do
    check "a_mean_of_${mean//\"/}_is_no_result" 1 "${mean}" 4000000 2 \
        "criterion estimates missing" 1 0 "gate passed"
done
STUB_COPIES="4000000 4000000 0 4000000" check a_copy_without_a_time_stops_the_gate 1 5000000 5000000 8 \
    "a copy wrote no estimate"
# A limit is compared with what was measured, not with what is printed: +10.004 %.
check just_over_the_limit_is_over 1 4400160 4400160 12 "Relative frame-time gate FAILED"
check the_limit_itself_is_not 0 4400000 4000000 2 "Relative frame-time gate passed"
# A rerun on a noisy host neither passes nor clears the quiet first failure.
check contended_rerun_keeps_the_first_failure 1 4500000 4500000 12 \
    "the rerun of both commits was too noisy to overturn it" 1 1 \
    "the rerun of both commits passed"
# A rerun whose estimates are missing fails, and says so.
check missing_on_the_rerun_fails 1 4500000 MISSING 4 \
    "on the rerun, criterion estimates were missing"
# Two benches over the limit are listed with a comma between them.
check failing_benches_are_comma_separated 0 4500000 4000000 4 \
    "core:nes_run_frame_nestest_fast +12.50%, core:nes_run_frame_flowing_palette_fast +12.50%"

# v3.8.3 (T-CI-BENCH-ZEN5-PLACEMENT): the copies decide. Both A/Bs read 25 % slower in
# each case, which is what one slow copy of the head does on that processor.
STUB_COPIES="4000000 4040000 4000000 4040000" check a_slow_copy_is_not_the_change 0 5000000 5000000 12 \
    "not the change, but the copy that was timed"
STUB_COPIES="2200000 4000000 4000000 2200000" check copies_that_differ_give_no_verdict 0 5000000 5000000 12 \
    "NO VERDICT on core:nes_run_frame_nestest_fast, core:nes_run_frame_flowing_palette_fast" 1 0 "gate passed"
STUB_COPIES="2200000 4000000 4500000 9000000" check a_slowdown_beyond_every_copy_fails 1 5000000 5000000 12 \
    "Relative frame-time gate FAILED"
STUB_COPIES="4000000 4100000 4500000 4600000" check copies_that_agree_on_a_slowdown_fail 1 5000000 5000000 12 \
    "Relative frame-time gate FAILED"
STUB_COPIES="4000000 4000000 4000000 MISSING" check a_copy_without_a_result_fails 1 5000000 5000000 8 \
    "a copy wrote no estimate"
# The first A/B was quiet and the rerun was not. Copies that disagree are the same noise.
STUB_COPIES="2200000 4000000 4000000 2200000" check noisy_copies_do_not_clear_a_quiet_failure 1 4500000 4500000 12 \
    "the first A/B stands" 1 1 "NO VERDICT on"
# One copy of the base shared its second with something else; the head is 20 % slower.
BENCH_COPIES=5 STUB_COPIES="4000000 4000000 5000000 4000000 4000000 4800000 4800000 4800000 4800000 4800000" \
    check one_disturbed_copy_does_not_hide_a_slowdown 1 5000000 5000000 24 \
    "Relative frame-time gate FAILED" 1 0 "NO VERDICT"
BENCH_COPIES=5 STUB_COPIES="2200000 2200000 2200000 4000000 4000000 4000000 4000000 4000000 4000000 4000000" \
    check copies_at_two_speeds_are_still_no_verdict 0 5000000 5000000 24 "NO VERDICT on"
# v3.8.4: copies of one program differ, as on a Zen 5, and up to nine of each are timed. The stub
# reads the base's nine, then the head's; the shorter lists are never read past their end.
many() { BENCH_COPIES=3 BENCH_COPIES_MAX=9 STUB_COPIES="$1" check "${@:2}"; }
fast3="2200000 4000000 4100000 2210000 2205000 4500000 4300000 4400000 4600000"
# The same code: the head's first three copies are all slow ones.
many "${fast3} 4000000 4700000 3100000 2200000 2210000 2205000 1 1 1" \
    the_same_code_at_two_speeds_passes 0 5000000 5000000 28 "+0.00% by the three fastest"
# 15 % slower, under copies that are 80 to 110 % slower than that: seen, from all nine.
many "${fast3} 2530000 4600000 4700000 2540000 4800000 2535000 4600000 4700000 4800000" \
    a_slowdown_among_slow_copies_fails 1 5000000 5000000 40 "9 fresh copies of each: +14.97% by the three fastest"
# No undisturbed copy of the head among the first six, which agree at a slow speed.
many "${fast3} 4000000 4010000 4020000 4030000 4040000 4050000 2200000 2205000 2210000" \
    slow_copies_that_agree_are_not_believed_early 0 5000000 5000000 40 "+0.00% by the three fastest"
# The base's copies are the unlucky ones, and then the head's 15 % would pass for a speed-up.
many "4000000 4010000 4020000 4030000 4040000 4050000 2200000 2205000 2210000 2530000 2535000 2540000 2530000 2535000 2540000 2530000 2535000 2540000" \
    a_speedup_is_not_believed_early_either 1 5000000 5000000 40 "+14.74% by the three fastest"
# The head's fastest copies never agree: nothing is known, and all nine were asked.
many "${fast3} 3000000 3300000 3700000 4000000 4400000 4800000 5300000 5800000 6400000" \
    copies_that_never_agree_give_no_verdict 0 5000000 5000000 40 "9 fresh copies of each, which do not agree;"
# They do not agree here either, and still every one is slower than every copy of the base.
many "${fast3} 5100000 5600000 6200000 6800000 7500000 8300000 9100000 9900000 9990000" \
    beyond_every_copy_fails_without_agreement 1 5000000 5000000 40 "even the fastest of the head is +13.33% slower than the slowest of the base"
# The three fastest count as one speed within a third of the limit: 3.7 % apart they do not.
many "${fast3} 2200000 2240000 2282000 4000000 4100000 4200000 4300000 4400000 4500000" \
    the_three_fastest_have_to_agree 0 5000000 5000000 40 "NO VERDICT on"
# The size of a batch does not switch the rule off: all of them at once, and more than the most.
BENCH_COPIES=9 BENCH_COPIES_MAX=9 STUB_COPIES="${fast3} 2530000 4600000 4700000 2540000 4800000 2535000 4600000 4700000 4800000" \
    check one_batch_of_all_copies_decides 1 5000000 5000000 40 "9 fresh copies of each: +14.97% by the three fastest"
BENCH_COPIES=12 BENCH_COPIES_MAX=9 STUB_COPIES="${fast3} 4000000 4000000 2200000 \
4000000 4700000 3100000 2200000 4000000 4000000 4000000 4000000 4000000 4000000 2210000 2205000" \
    check a_batch_above_the_most_decides 0 5000000 5000000 52 "12 fresh copies of each: +0.23% by the three fastest"
# Exactly the limit is not over it, as in the A/B: as floats, 4.4 to 4 is 10.000000000000009 %.
STUB_COPIES="4000000 4000000 4400000 4400000" check copies_at_exactly_the_limit_pass 0 5000000 5000000 12 \
    "+10.00% by the medians"
STUB_COPIES="4000000 4400000 4000000 4400000" check copies_exactly_the_limit_apart_agree 0 5000000 5000000 12 \
    "+0.00% by the medians"
# On a Zen 5 a slow copy of the base can hide a slow-down in the A/B: copies decide on every row.
printf 'processor\t: 0\nvendor_id\t: AuthenticAMD\ncpu family\t: 26\nmodel name\t: a Zen 5\n' > "${scratch}/zen5"
sed 's/: 26/: 25/' "${scratch}/zen5" > "${scratch}/zen3"
sed 's/AuthenticAMD/GenuineIntel/' "${scratch}/zen5" > "${scratch}/intel26"
on() { BENCH_BY_COPIES=auto BENCH_CPUINFO="${scratch}/$1" many "${@:2}"; }
slower="2530000 4600000 4700000 2540000 4800000 2535000 4600000 4700000 4800000"
on zen5 "${fast3} ${slower}" a_zen5_asks_copies_for_every_row 1 4000000 4000000 36 "no A/B, copies decide"
on zen5 "${fast3} ${fast3}" a_zen5_passes_the_same_code 0 4000000 4000000 24 "PASS: core:"
# With BENCH_COPIES_MAX=0 the rules of v3.8.4 are off there too: the A/B, as elsewhere.
BENCH_BY_COPIES=auto BENCH_CPUINFO="${scratch}/zen5" check a_zen5_with_the_rules_off_keeps_the_ab 0 4000000 4000000 2 \
    "gate passed"
# A first batch that agrees is no pass yet: the base had met slow copies alone.
on zen5 "4000000 4010000 4020000 2200000 2205000 2210000 4000000 4000000 4000000 4050000 4060000 4070000 2530000 2535000 2540000 4600000 4600000 4600000" \
    a_zen5_pass_needs_a_second_batch 1 4000000 4000000 36 "+14.97% by the three fastest"
on zen5 "4000000 4000000 4000000 4000000 4000000 4000000 1 1 1 4000000 4000000 4000000 4000000 4000000 4000000 1 1 1" \
    a_zen5_passes_after_the_second_batch 0 4000000 4000000 24 "6 fresh copies of each: +0.00% by the medians"
on zen5 "${fast3} 3000000 3300000 3700000 4000000 4400000 4800000 5300000 5800000 6400000" \
    a_zen5_can_have_no_verdict 0 4000000 4000000 36 "NO VERDICT on"
on zen5 "${fast3} 2200000 MISSING 1 1 1 1 1 1 1" a_zen5_copy_without_a_result_fails 1 4000000 4000000 6 \
    "a copy wrote no estimate"
on zen3 "${fast3} ${slower}" an_older_amd_keeps_the_ab 0 4000000 4000000 2 "gate passed"
on intel26 "${fast3} ${slower}" another_make_keeps_the_ab 0 4000000 4000000 2 "gate passed"
BENCH_BY_COPIES=1 BENCH_COPIES=0 check by_copies_needs_copies 2 0 0 0 "needs BENCH_COPIES"
BENCH_BY_COPIES=yes check by_copies_is_checked 2 0 0 0 "must be 0, 1 or auto"
BENCH_COPIES_MAX=many check the_most_copies_is_checked 2 0 0 0 "must be 0 to 99"
if [[ "$(grep -o 'relgate_[a-z]*_core_copy[12]' "${scratch}/a_slow_copy_is_not_the_change.runs" | head -4 | paste -sd' ' -)" \
    == "relgate_base_core_copy1 relgate_head_core_copy1 relgate_head_core_copy2 relgate_base_core_copy2" ]]; then
    echo "ok   the_copies_take_turns_in_going_first"; pass=$((pass + 1))
else
    echo "FAIL the_copies_take_turns_in_going_first"; fail=$((fail + 1))
fi
# The table in the header of the script, every line of it: what each look reads, and the verdict
# of the row. The other row passes; where the first look at this one is not slow, it is the one
# that asks for the rerun, and the rerun clears it.
table_case() { # FIRST RERUN COPIES VERDICT [the other row, "FIRST RERUN COPIES"]
    local want_rc=0 text runs=2 other="${5:-pass - -}" retry=1
    if [[ "$2" != - ]]; then
        runs=4
        [[ "$1" == slow || -n "${5:-}" ]] || other="slow pass -"
    elif [[ "$1" == slow ]]; then
        retry=0
    fi
    [[ "$3" == - ]] || runs=$(( runs + 2 * BENCH_COPIES ))
    [[ -z "${5:-}" || "$5" == *" -" ]] || runs=$(( runs + 2 * BENCH_COPIES ))
    case "$4" in
        pass) text="Relative frame-time gate passed" ;;
        fail) want_rc=1 text="Relative frame-time gate FAILED" ;;
        noisy) text="NO VERDICT (host too noisy to resolve the effect)" ;;
        unclear) text="NO VERDICT on core:nes_run_frame_nestest_fast" ;;
        missing) want_rc=1 text="criterion estimates missing" ;;
        crash) want_rc=134 text="stub: the bench crashed"; [[ "$3" == - ]] || runs=6 ;;
    esac
    STUB_NESTEST="$1 $2 $3" STUB_FLOWING="${other}" \
        check "table_$1_$2_$3_copies_${BENCH_COPIES}_with_${other// /_}" "${want_rc}" 0 0 "${runs}" "${text}" "${retry}"
}
table_case pass  -     - pass
table_case noisy -     - noisy
table_case slow  pass  - pass
table_case pass  pass  - pass
table_case noisy pass  - pass
table_case pass  noisy - noisy
table_case noisy noisy - noisy
for seen in "slow -" "slow slow" "slow noisy" "pass slow" "noisy slow"; do
    # shellcheck disable=SC2086 # two words
    {
        table_case ${seen} slow fail
        table_case ${seen} pass pass
        case "${seen}" in
            "slow noisy") table_case ${seen} unclear fail ;;
            *) table_case ${seen} unclear unclear ;;
        esac
        case "${seen}" in
            slow*) BENCH_COPIES=0 table_case ${seen} - fail ;;
            pass*) BENCH_COPIES=0 table_case ${seen} - pass ;;
            noisy*) BENCH_COPIES=0 table_case ${seen} - noisy ;;
        esac
    }
done
table_case missing -       - missing
for first in slow pass noisy; do table_case "${first}" missing - missing; done
table_case crash   -       - crash
table_case slow    crash   - crash
table_case slow    slow    crash crash
# The gate has the verdict of its worst row, whichever comes first.
table_case slow slow  pass    fail    "pass slow slow"
table_case pass slow  slow    fail    "slow slow pass"
table_case slow slow  unclear fail    "slow noisy unclear"
table_case slow slow  unclear unclear "slow slow pass"
table_case slow noisy pass    pass    "slow slow pass"
# A copy that fails after it wrote its result is no result.
STUB_COPIES="4000000 4000000 4000000 4000000" STUB_COPY_CRASH=relgate_head_core_copy2 \
    check a_copy_that_crashes_fails 134 5000000 5000000 7 "stub: a copy crashed" 1 0 "gate passed"
BENCH_COPIES=0 check no_copies_leaves_it_to_the_rerun 1 5000000 5000000 4 \
    "and the rerun of both commits failed too"
BENCH_COPIES=1 check one_copy_is_no_comparison 2 5000000 5000000 0 "BENCH_COPIES must be 0 or 2 to 99"
# A result of an earlier run, still in the target directory, is not this run's.
mkdir -p "${scratch}/target/criterion/nes_run_frame_nestest_fast"/relgate_{base,head}_core
for side in base head; do
    echo '{"mean":{"point_estimate":4000000}}' \
        > "${scratch}/target/criterion/nes_run_frame_nestest_fast/relgate_${side}_core/estimates.json"
done
KEEP_TARGET=1 check an_old_result_does_not_fill_in 1 MISSING 4000000 2 "criterion estimates missing"

# A BENCH_RETRY that is neither 0 nor 1 is refused before anything runs.
: > "${scratch}/badretry.runs"
set +e
CARGO_TARGET_DIR="${scratch}/target" BENCH_STUB_CARGO="${stub}" BENCH_RETRY=yes \
    STUB_LOG="${scratch}/badretry.runs" STUB_HEAD_FIRST_NS=4000000 STUB_HEAD_RETRY_NS=4000000 \
    bash "${repo}/scripts/bench_relative_check.sh" HEAD~1 > "${scratch}/badretry.out" 2>&1
badrc=$?
set -e
if [[ "${badrc}" == "2" ]] && grep -qF "BENCH_RETRY must be 0 or 1" "${scratch}/badretry.out" \
    && [[ ! -s "${scratch}/badretry.runs" ]] \
    && ! grep -qF "Preparing worktree" "${scratch}/badretry.out"; then
    echo "ok   invalid_retry_value_is_refused (exit 2, no worktree, no bench run)"
    pass=$((pass + 1))
else
    echo "FAIL invalid_retry_value_is_refused: exit ${badrc} (want 2)"
    fail=$((fail + 1))
fi

# A relative CARGO_TARGET_DIR is taken from the repository root, so the base
# bench (run in the throwaway worktree) lands beside the head's.
set +e
( cd "${repo}" && CARGO_TARGET_DIR=tgt-rel BENCH_STUB_CARGO="${stub}" \
    BENCH_MAX_REGRESSION_PCT=10 BENCH_MAX_NOISE_CV_PCT=3.33 \
    STUB_LOG=/dev/null STUB_HEAD_FIRST_NS=4000000 STUB_HEAD_RETRY_NS=4000000 \
    bash scripts/bench_relative_check.sh HEAD~1 > "${scratch}/relative.out" 2>&1 )
relrc=$?
set -e
if [[ "${relrc}" == "0" ]] \
    && [[ -f "${repo}/tgt-rel/full_frame-stub--" ]]; then
    echo "ok   relative_target_dir_is_taken_from_the_repository_root"
    pass=$((pass + 1))
else
    echo "FAIL relative_target_dir_is_taken_from_the_repository_root: exit ${relrc}"
    sed 's/^/     | /' "${scratch}/relative.out"
    fail=$((fail + 1))
fi

# The defect of v2.2.3 to v3.8.1: the head's build is the base's binary. The gate
# must say it is broken, and time nothing.
set +e
rm -f "${STUB_SAME_AS}"; : > "${scratch}/same.runs"; rm -rf "${scratch}/target"
env STUB_SAME=same-file CARGO_TARGET_DIR="${scratch}/target" BENCH_STUB_CARGO="${stub}" \
    BENCH_MAX_REGRESSION_PCT=10 BENCH_MAX_NOISE_CV_PCT=3.33 \
    STUB_LOG="${scratch}/same.runs" STUB_HEAD_FIRST_NS=4000000 STUB_HEAD_RETRY_NS=4000000 \
    bash "${repo}/scripts/bench_relative_check.sh" HEAD~1 > "${scratch}/same.out" 2>&1
samerc=$?
set -e
if [[ "${samerc}" == "1" && ! -s "${scratch}/same.runs" ]] \
    && grep -qF "the HEAD binary was not built from this checkout" "${scratch}/same.out" \
    && grep -qF "the BASE and HEAD binaries are the same file contents" "${scratch}/same.out" \
    && grep -qF "gate BROKEN" "${scratch}/same.out"; then
    echo "ok   one_binary_for_both_commits_is_refused"
    pass=$((pass + 1))
else
    echo "FAIL one_binary_for_both_commits_is_refused: exit ${samerc}"
    sed 's/^/     | /' "${scratch}/same.out"
    fail=$((fail + 1))
fi

# T-CI-BENCH-IDENTICAL-CODE (v3.8.2): two commits that compile the same files for a
# set have the same code there, and a difference between their timings is the
# machine's. source_case NAME WANT_RC WANT_RUNS WANT_TEXT PATH TEXT makes one commit
# that writes TEXT to PATH, on a repository with a real dependency tree, and the
# head's bench always reads 25 % slower.
src="${scratch}/src"
mkdir -p "${src}"/{scripts,docs,tests/roms} "${src}"/crates/{rustynes-core,chip,data,other}/src
cp "${script}" "${src}/scripts/bench_relative_check.sh"
printf '[workspace.dependencies]\nchip = { path = "crates/chip" }\nother = { path = "crates/other" }\n' > "${src}/Cargo.toml"
printf '[dependencies]\nchip = { workspace = true }\n[target."cfg(unix)".dev-dependencies]\nd = { path = "../data", package = "data" }\n[[bench]]\nname = "full_frame"\n' \
    > "${src}/crates/rustynes-core/Cargo.toml"
for c in chip data other; do printf '[package]\nname = "%s"\n' "${c}" > "${src}/crates/${c}/Cargo.toml"; done
echo 'const T: &str = include_str!("../../../docs/table.txt");' > "${src}/crates/chip/src/lib.rs"
for f in docs/table.txt docs/guide.md tests/roms/a.nes crates/other/src/lib.rs crates/data/src/lib.rs; do echo x > "${src}/${f}"; done
in_src() { git -C "${src}" -c user.name=selftest -c user.email=selftest@invalid -c commit.gpgsign=false -c core.hooksPath=/dev/null "$@"; }
in_src init -q
in_src add -A
in_src commit -q -m base
source_case() {
    local name="$1" want_rc="$2" want_runs="$3" want_text="$4" path="$5" text="$6" rc runs
    echo "${text}" >> "${src}/${path}"
    in_src add -A
    in_src commit -q -m "${name}"
    [[ -z "${AFTER_COMMIT:-}" ]] || echo "// not committed" >> "${src}/${AFTER_COMMIT}"
    rm -rf "${scratch}/target"; : > "${scratch}/${name}.runs"
    set +e
    env CARGO_TARGET_DIR="${scratch}/target" BENCH_STUB_CARGO="${stub}" \
        BENCH_MAX_REGRESSION_PCT=10 BENCH_MAX_NOISE_CV_PCT=3.33 STUB_LOG="${scratch}/${name}.runs" \
        STUB_HEAD_FIRST_NS=5000000 STUB_HEAD_RETRY_NS=5000000 \
        bash "${src}/scripts/bench_relative_check.sh" HEAD~1 > "${scratch}/${name}.out" 2>&1
    rc=$?
    set -e
    runs="$(wc -l < "${scratch}/${name}.runs" | tr -d ' ')"
    if [[ "${rc}" == "${want_rc}" && "${runs}" == "${want_runs}" ]] && grep -qF -- "${want_text}" "${scratch}/${name}.out"; then
        echo "ok   ${name} (exit ${rc}, ${runs} bench runs)"
        pass=$((pass + 1))
    else
        echo "FAIL ${name}: exit ${rc} (want ${want_rc}), ${runs} bench runs (want ${want_runs}), text \"${want_text}\""
        sed 's/^/     | /' "${scratch}/${name}.out"
        fail=$((fail + 1))
    fi
}
same="core: both commits compile the same files"
slower="Relative frame-time gate FAILED"
source_case only_a_guide_changed 0 0 "${same}" docs/guide.md "more"
source_case only_an_unrelated_crate_changed 0 0 "${same}" crates/other/src/lib.rs "// more"
source_case a_dependency_changed 1 12 "${slower}" crates/chip/src/lib.rs "// more"
source_case a_dependency_of_one_target_changed 1 12 "${slower}" crates/data/src/lib.rs "// more"
source_case an_included_file_changed 1 12 "${slower}" docs/table.txt "more"
source_case the_benchs_rom_changed 1 12 "${slower}" tests/roms/a.nes "more"
source_case the_profile_changed 1 12 "${slower}" Cargo.toml "[profile.release]"
source_case the_lock_file_changed 1 12 "${slower}" Cargo.lock "version = 4"
# A release changes the workspace's version and no code (T-CI-BENCH-ZEN5-PLACEMENT). The
# version of a package from elsewhere is another matter.
set_lock() {
    printf 'version = 4\n[[package]]\nname = "chip"\nversion = "%s"\n[[package]]\nname = "libm"\nversion = "%s"\nsource = "registry"\n' \
        "$1" "$2" > "${src}/Cargo.lock"
}
set_version() {
    python3 - "${src}/Cargo.toml" "$1" <<'PY'
import re, sys
path, version = sys.argv[1:]
text = re.sub(r'\n\[workspace\.package\]\nversion = "[^"]*"\n', "", open(path).read())
open(path, "w").write(text + f'\n[workspace.package]\nversion = "{version}"\n')
PY
}
set_lock 1.0.0 0.1.0
set_version 1.0.0
in_src add -A
in_src commit -q -m "a workspace with a version"
set_lock 1.0.1 0.1.0
set_version 1.0.1
source_case only_our_version_changed 0 0 "${same}" docs/guide.md "more"
set_lock 1.0.1 0.2.0
source_case the_version_of_a_dependency_changed 1 12 "${slower}" docs/guide.md "more"
set_version 1.0.2
# A crate of this repository that is not the workspace's keeps a version of its own.
printf '[[package]]\nname = "vendored"\nversion = "0.3.2"\n' >> "${src}/Cargo.lock"
in_src commit -qam "a vendored crate"
python3 - "${src}/Cargo.lock" <<'PY'
import sys
p = sys.argv[1]
t = open(p).read()
open(p, "w").write(t.replace('version = "0.3.2"', 'version = "0.3.3"'))
PY
source_case a_vendored_crates_version_changed 1 12 "${slower}" docs/guide.md "more"
# A version that is there on one side only is a difference.
in_src rm -q --cached Cargo.lock
python3 - "${src}/Cargo.lock" <<'PY'
import sys
p = sys.argv[1]
t = open(p).read()
open(p, "w").write(t.replace('name = "chip"\nversion = "1.0.1"', 'name = "chip"', 1))
PY
source_case a_version_that_went_away 1 12 "${slower}" docs/guide.md "more"
source_case our_version_and_a_crate_changed 1 12 "${slower}" crates/chip/src/lib.rs "// more"
set_version 1.0.3
source_case our_version_and_a_profile_changed 1 12 "${slower}" Cargo.toml $'[profile.bench]\ndebug = 1'
sed 's/^debug = 1$/debug = true/' "${src}/Cargo.toml" > "${scratch}/Cargo.toml"
cp "${scratch}/Cargo.toml" "${src}/Cargo.toml"
source_case one_is_not_true 1 12 "${slower}" docs/guide.md "more"
# What cannot be read is not called equal: a manifest with an error in it, unchanged
# by the commit that is timed.
echo "[broken" >> "${src}/crates/chip/Cargo.toml"
in_src commit -qam "a manifest that does not parse"
source_case an_unreadable_manifest_is_timed 1 12 "${slower}" docs/guide.md "more"
# The caller's tree is what gets built: an edit not committed yet counts.
in_src revert --no-edit HEAD~1 > /dev/null
source_case a_mended_manifest_is_read_again 0 0 "${same}" docs/guide.md "more"
AFTER_COMMIT=crates/data/src/new.rs source_case a_file_git_does_not_know_is_timed 1 12 "${slower}" docs/guide.md "more"
rm "${src}/crates/data/src/new.rs"
AFTER_COMMIT=crates/chip/src/lib.rs source_case an_uncommitted_edit_is_timed 1 12 "${slower}" docs/guide.md "more"

# Each side is built into a target directory of its own.
if [[ -f "${repo}/tgt-rel/full_frame-stub--" ]] \
    && grep -qF "built from $(cd "${repo}" && pwd -P)/crates/" "${repo}/tgt-rel/full_frame-stub--"; then
    echo "ok   the_heads_target_directory_holds_the_heads_binary"
    pass=$((pass + 1))
else
    echo "FAIL the_heads_target_directory_holds_the_heads_binary"
    fail=$((fail + 1))
fi

# v3.8.2 (S3.2): the builds that are shipped. sets_case NAME ONLY WANT_RC WANT_TEXT
# runs all three with only the build ONLY of the head slow (25 %).
printf '[[bench]]\nname = "frame_turn"\n[dependencies]\nrustynes-core = { path = "../rustynes-core" }\n' \
    >> "${repo}/crates/rustynes-frontend/Cargo.toml"
git -C "${repo}" -c user.name=selftest -c user.email=selftest@invalid -c commit.gpgsign=false \
    -c core.hooksPath=/dev/null commit -qam "the frontend gets its bench"
echo "// more" >> "${repo}/crates/rustynes-core/lib.rs"
git -C "${repo}" -c user.name=selftest -c user.email=selftest@invalid -c commit.gpgsign=false \
    -c core.hooksPath=/dev/null commit -qam "a change on top"
sets_case() {
    local name="$1" base="$2" only="$3" want_rc="$4" want_text="$5" want_builds="$6" rc
    rm -rf "${scratch}/target"; : > "${scratch}/${name}.builds"
    set +e
    env -u BENCH_SETS STUB_ONLY="${only}" STUB_BUILDS="${scratch}/${name}.builds" \
        CARGO_TARGET_DIR="${scratch}/target" BENCH_STUB_CARGO="${stub}" \
        BENCH_MAX_REGRESSION_PCT=10 BENCH_MAX_NOISE_CV_PCT=3.33 STUB_LOG=/dev/null \
        STUB_HEAD_FIRST_NS=5000000 STUB_HEAD_RETRY_NS=5000000 \
        bash "${repo}/scripts/bench_relative_check.sh" "${base}" > "${scratch}/${name}.out" 2>&1
    rc=$?
    set -e
    # Every set is timed for its files here, not because they could not be read.
    if [[ "${rc}" == "${want_rc}" ]] && grep -qF -- "${want_text}" "${scratch}/${name}.out" \
        && ! grep -qF "cannot tell" "${scratch}/${name}.out" \
        && [[ "$(sort -u "${scratch}/${name}.builds" | tr '\n' ';')" == "${want_builds}" ]]; then
        echo "ok   ${name}"
        pass=$((pass + 1))
    else
        echo "FAIL ${name}: exit ${rc} (want ${want_rc}), text \"${want_text}\""
        sed 's/^/     | /' "${scratch}/${name}.out" "${scratch}/${name}.builds"
        fail=$((fail + 1))
    fi
}
all="rustynes-core full_frame -;rustynes-core full_frame hd-pack,debug-hooks;rustynes-frontend frame_turn full;"
sets_case only_the_shipped_build_is_slow HEAD~1 shipped 1 "SLOW: shipped:nes_run_frame_nestest_fast regressed +25.00%" "${all}"
sets_case only_the_frontend_is_slow HEAD~1 frontend 1 "SLOW: frontend:frontend/turn_race regressed +25.00%" "${all}"
sets_case all_three_builds_are_compared HEAD~1 none 0 "gate passed" "${all}"
# A base from before the frontend had the bench: said, and the rest compared.
sets_case a_bench_the_base_lacks_is_named HEAD~2 none 0 \
    "::warning title=Relative frame-time gate::PARTIAL: frontend: the base has no bench 'frame_turn'" \
    "rustynes-core full_frame -;rustynes-core full_frame hd-pack,debug-hooks;"
# Both commits are measured by the head's bench; a base that cannot build it has its own,
# and a row that its own does not have is left out, by name.
bench_file="${repo}/crates/rustynes-core/benches/full_frame.rs"
mkdir -p "${bench_file%/*}"
bench_case() { # NAME, the head's bench, WANT_TEXT, the marks built from, in order, the sets
    local name="$1" rc
    printf '// MARK OLD\n"nes_run_frame_nestest_fast" "nes_run_frame_flowing_palette_fast"\n' > "${bench_file}"
    git -C "${repo}" add -A
    git -C "${repo}" -c user.name=selftest -c user.email=selftest@invalid -c commit.gpgsign=false \
        -c core.hooksPath=/dev/null commit -q --allow-empty -m "the base of ${name}"
    echo "$2" > "${bench_file}"
    git -C "${repo}" -c user.name=selftest -c user.email=selftest@invalid -c commit.gpgsign=false \
        -c core.hooksPath=/dev/null commit -qam "${name}"
    rm -rf "${scratch}/target"; : > "${scratch}/${name}.sources"
    set +e
    env BENCH_SETS="${5:-shipped}" STUB_SOURCES="${scratch}/${name}.sources" CARGO_TARGET_DIR="${scratch}/target" \
        BENCH_STUB_CARGO="${stub}" BENCH_MAX_REGRESSION_PCT=10 BENCH_MAX_NOISE_CV_PCT=3.33 STUB_LOG=/dev/null \
        STUB_HEAD_FIRST_NS=4000000 STUB_HEAD_RETRY_NS=4000000 \
        bash "${repo}/scripts/bench_relative_check.sh" HEAD~1 > "${scratch}/${name}.out" 2>&1
    rc=$?
    set -e
    if [[ "${rc}" == 0 ]] && grep -qE -- "$3" "${scratch}/${name}.out" \
        && [[ "$(uniq "${scratch}/${name}.sources" | tr '\n' ';')" == "$4" ]]; then
        echo "ok   ${name}"
        pass=$((pass + 1))
    else
        echo "FAIL ${name}: exit ${rc}, built from $(uniq "${scratch}/${name}.sources" | tr '\n' ';')"
        sed 's/^/     | /' "${scratch}/${name}.out"
        fail=$((fail + 1))
    fi
}
bench_case both_commits_have_one_bench "// MARK NEW" "^shipped:nes_run_frame_nestest_fast_hd +4.000" "MARK NEW;"
bench_case a_base_that_cannot_build_it_has_its_own "// MARK NEW, NEEDS THE HEAD" \
    "PARTIAL: shipped:nes_run_frame_nestest_fast_hd: the base's bench has no such row" "MARK OLD;MARK NEW;"
# With two sets, the second one is asked for itself.
bench_case each_set_is_asked_for_itself "// MARK NEW, NEEDS THE HEAD WITH HD" \
    "PARTIAL: shipped:nes_run_frame_nestest_fast_hd: the base's bench has no such row" \
    "MARK NEW;MARK OLD;MARK NEW;" "core shipped"
# One slow first run of one row, a quiet rerun of it, and noise on another row: the
# noise is not on the row on trial, so the rerun clears it. Noise on that row does not.
noise_case() {
    local name="$1" noisy_row="$2" want_rc="$3" want_text="$4" rc
    rm -rf "${scratch}/target"
    set +e
    env BENCH_SETS="core frontend" STUB_ONLY=core STUB_ROW=nestest STUB_RETRY_NOISY=1 STUB_NOISY_ROW="${noisy_row}" \
        CARGO_TARGET_DIR="${scratch}/target" BENCH_STUB_CARGO="${stub}" \
        BENCH_MAX_REGRESSION_PCT=10 BENCH_MAX_NOISE_CV_PCT=3.33 STUB_LOG=/dev/null \
        STUB_HEAD_FIRST_NS=4500000 STUB_HEAD_RETRY_NS=4000000 \
        bash "${repo}/scripts/bench_relative_check.sh" HEAD~1 > "${scratch}/${name}.out" 2>&1
    rc=$?
    set -e
    if [[ "${rc}" == "${want_rc}" ]] && grep -qF -- "${want_text}" "${scratch}/${name}.out"; then
        echo "ok   ${name}"
        pass=$((pass + 1))
    else
        echo "FAIL ${name}: exit ${rc} (want ${want_rc}), text \"${want_text}\""
        sed 's/^/     | /' "${scratch}/${name}.out"
        fail=$((fail + 1))
    fi
}
noise_case noise_on_another_row_does_not_undo_a_rerun flowing 0 "the rerun of both commits passed"
noise_case noise_on_the_row_on_trial_does nestest 1 "the rerun of both commits was too noisy to decide"
# A row that is slow on the rerun alone was not slow on both: reported, and no
# failure. One that is slow on both fails whatever else the rerun finds.
other_row_case() {
    local name="$1" retry_row="$2" want_rc="$3" want_text="$4" only="${5:-core}" row="${6:-nestest}"
    local noisy_row="${7:-}" rc
    rm -rf "${scratch}/target"; : > "${scratch}/${name}.summary"; : > "${scratch}/${name}.runs"
    set +e
    env BENCH_SETS="core frontend" STUB_ONLY="${only}" STUB_ROW="${row}" STUB_ROW_RETRY="${retry_row}" \
        STUB_RETRY_NOISY="${noisy_row:+1}" STUB_NOISY_ROW="${noisy_row:-none}" \
        CARGO_TARGET_DIR="${scratch}/target" BENCH_STUB_CARGO="${stub}" \
        BENCH_MAX_REGRESSION_PCT=10 BENCH_MAX_NOISE_CV_PCT=3.33 STUB_LOG="${scratch}/${name}.runs" \
        STUB_HEAD_FIRST_NS=5000000 STUB_HEAD_RETRY_NS=5000000 \
        GITHUB_STEP_SUMMARY="${scratch}/${name}.summary" \
        bash "${repo}/scripts/bench_relative_check.sh" HEAD~1 > "${scratch}/${name}.out" 2>&1
    rc=$?
    set -e
    if [[ "${rc}" == "${want_rc}" ]] && grep -qF -- "${want_text}" "${scratch}/${name}.out"; then
        echo "ok   ${name}"
        pass=$((pass + 1))
    else
        echo "FAIL ${name}: exit ${rc} (want ${want_rc}), text \"${want_text}\""
        sed 's/^/     | /' "${scratch}/${name}.out"
        fail=$((fail + 1))
    fi
}
other_row_case slow_on_the_rerun_alone_is_no_failure flowing 0 \
    "::warning title=Relative frame-time gate::only the rerun read core:nes_run_frame_flowing_palette_fast +25.00% over"
other_row_case slow_on_both_fails nestest 1 "and the rerun of both commits failed too"
# With a third row too noisy there is no verdict, and it does not call the row that was
# slow on the rerun a pass.
BENCH_COPIES=0 other_row_case no_verdict_names_what_was_slow_once turn_race 0 \
    "are a pass, but for frontend:frontend/turn_race +25.00% on the rerun alone" \
    frontend turn_plain ghost_block
# A frontend row too noisy on the first A/B, and a core row that the rerun clears: the
# frontend is not benched again, so there is still no verdict on that row.
rm -rf "${scratch}/target"
set +e
env BENCH_SETS="core frontend" STUB_ONLY=core STUB_ROW=nestest STUB_FIRST_NOISY=turn_race \
    CARGO_TARGET_DIR="${scratch}/target" BENCH_STUB_CARGO="${stub}" \
    BENCH_MAX_REGRESSION_PCT=10 BENCH_MAX_NOISE_CV_PCT=3.33 STUB_LOG=/dev/null \
    STUB_HEAD_FIRST_NS=4500000 STUB_HEAD_RETRY_NS=4000000 \
    bash "${repo}/scripts/bench_relative_check.sh" HEAD~1 > "${scratch}/unjudged.out" 2>&1
unjudged_rc=$?
set -e
if [[ "${unjudged_rc}" == 0 ]] && grep -qF "the rerun of both commits passed there" "${scratch}/unjudged.out" \
    && grep -qF "on frontend:frontend/turn_race." "${scratch}/unjudged.out" \
    && ! grep -qF "gate passed" "${scratch}/unjudged.out"; then
    echo "ok   noise_in_a_set_that_is_not_rerun_is_not_forgotten"
    pass=$((pass + 1))
else
    echo "FAIL noise_in_a_set_that_is_not_rerun_is_not_forgotten: exit ${unjudged_rc}"
    sed 's/^/     | /' "${scratch}/unjudged.out"
    fail=$((fail + 1))
fi
# The rerun benches `core` only: four runs of it, two of the frontend.
if [[ "$(grep -v _copy "${scratch}/slow_on_both_fails.runs" | grep -c _core)" == 4 \
    && "$(grep -c _frontend "${scratch}/slow_on_both_fails.runs")" == 2 ]]; then
    echo "ok   only_the_failing_set_is_benched_again"
    pass=$((pass + 1))
else
    echo "FAIL only_the_failing_set_is_benched_again"
    sed 's/^/     | /' "${scratch}/slow_on_both_fails.runs"
    fail=$((fail + 1))
fi
if BENCH_SETS="core nonsense" bash "${repo}/scripts/bench_relative_check.sh" HEAD~1 > "${scratch}/sets.out" 2>&1; then
    echo "FAIL an_unknown_set_is_refused"; fail=$((fail + 1))
else
    echo "ok   an_unknown_set_is_refused"; pass=$((pass + 1))
fi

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
