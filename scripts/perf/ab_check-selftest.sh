#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Offline selftest for scripts/perf/ab_check.sh: which sets `--bench FILTER`
# measures, and that a run which measured nothing is an error (v3.8.2, S3.2).
#
# HOW. The script runs in a scratch repository that has the real benches' sources
# (it reads the row names from them) and a stub for `cargo` in front of the PATH.
# The stub prints a criterion-like result for every row of the bench asked for that
# matches the filter, and what each bench prints whatever the filter. A `--no-run`
# call prints nothing and is logged apart: every set has to be compiled, both sides,
# before it is measured. ~1 s; no benchmark runs. Run with `bash`.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
scratch="$(mktemp -d)"
trap 'rm -rf "${scratch}"' EXIT
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_COMMON_DIR GIT_OBJECT_DIRECTORY \
    GIT_ALTERNATE_OBJECT_DIRECTORIES
repo="${scratch}/repo"
mkdir -p "${repo}/scripts/perf" "${scratch}/bin"
cp "${root}/scripts/perf/ab_check.sh" "${repo}/scripts/perf/"
for bench in rustynes-core/full_frame rustynes-frontend/frame_turn; do
    mkdir -p "${repo}/crates/${bench%/*}/benches"
    cp "${root}/crates/${bench%/*}/benches/${bench#*/}.rs" "${repo}/crates/${bench%/*}/benches/"
    printf '[[bench]]\nname = "%s"\n' "${bench#*/}" > "${repo}/crates/${bench%/*}/Cargo.toml"
done
echo 'channel = "1.2.3"' > "${repo}/rust-toolchain.toml"
git -C "${repo}" init -q
git -C "${repo}" add -A
git -C "${repo}" -c user.name=selftest -c user.email=selftest@invalid -c commit.gpgsign=false \
    -c core.hooksPath=/dev/null commit -q -m base

cat > "${scratch}/bin/cargo" <<'STUB'
#!/usr/bin/env bash
# `cargo bench -p PACKAGE [--features F] --bench BENCH -- [FILTER] --warm-up-time ...`,
# or the same with `--no-run` in place of `--` and what follows: compile only.
set -euo pipefail
package=""; bench=""; features="-"; compile_only=0
while (( $# > 0 )) && [[ "$1" != "--" ]]; do
    case "$1" in
        -p) package="$2"; shift ;;
        --bench) bench="$2"; shift ;;
        --features) features="$2"; shift ;;
        --no-run) compile_only=1 ;;
    esac
    shift
done
source="crates/${package}/benches/${bench}.rs"
if (( compile_only )); then
    # A bench that uses what only the working tree has, always or with one feature.
    if [[ -e IS_THE_REFERENCE ]] && grep -q "NEWER THAN THE REFERENCE" "${source}"; then exit 101; fi
    if [[ -e IS_THE_REFERENCE && "${features}" == *hd-pack* ]] && grep -q "NEWER WITH HD" "${source}"; then
        exit 101
    fi
    grep -o "MARK [A-Z]*" "${source}" >> "${STUB_LOG}.source" || true
    echo "${RUSTUP_TOOLCHAIN:-own $(sed 's/[^0-9.]//g' rust-toolchain.toml)}" >> "${STUB_LOG}.rust"
    echo "${package} ${bench} ${features}" >> "${STUB_LOG}.compiled"
    exit 0
fi
shift
filter="."
[[ "$1" == --* ]] || filter="$1"
echo "${package} ${bench} ${features}" >> "${STUB_LOG}"
echo "reached: this line comes with any filter"
case "${bench}" in
    # Every name in the file, however the call that has it is written.
    full_frame) rows="$(grep -oE '"nes_run_frame_[a-z_]+"' "${source}" | tr -d '"')"
        [[ "${features}" == *hd-pack* ]] || rows="$(grep -v '_hd$' <<<"${rows}")" ;;
    *) rows="frontend/turn_plain frontend/turn_run_ahead_1 frontend/turn_race frontend/race_ghost_block" ;;
esac
for row in ${rows}; do
    if grep -qE -- "${filter}" <<<"${row}"; then
        echo "${row}"
        echo "                        time:   [1.0 ms 1.0 ms 1.0 ms]"
    fi
done
STUB
chmod +x "${scratch}/bin/cargo"

pass=0
fail=0
core="rustynes-core full_frame -;"
shipped="rustynes-core full_frame hd-pack,debug-hooks;"
frontend="rustynes-frontend frame_turn full;"
# check NAME WANT_RC WANT_BUILDS WANT_TEXT ARGUMENTS...
check() {
    local name="$1" want_rc="$2" want="$3" text="$4" rc
    shift 4
    : > "${scratch}/log"
    : > "${scratch}/log.compiled"
    set +e
    PATH="${scratch}/bin:${PATH}" STUB_LOG="${scratch}/log" AB_SETTLE_TIME=0 \
        bash "${repo}/scripts/perf/ab_check.sh" "$@" > "${scratch}/out" 2>&1
    rc=$?
    set -e
    if [[ "${rc}" == "${want_rc}" ]] && grep -qF -- "${text}" "${scratch}/out" \
        && [[ "$(uniq "${scratch}/log" | tr '\n' ';')" == "${want}" ]] \
        && [[ "$(uniq -c "${scratch}/log.compiled" | sed 's/^ *//' | tr '\n' ';')" \
            == "$(uniq "${scratch}/log" | sed 's/^/2 /' | tr '\n' ';')" ]]; then
        echo "ok   ${name}"
        pass=$((pass + 1))
    else
        echo "FAIL ${name}: exit ${rc} (want ${want_rc}), text \"${text}\", measured $(uniq "${scratch}/log" | tr '\n' ';') compiled $(uniq -c "${scratch}/log.compiled" | tr '\n' ';')"
        sed 's/^/     | /' "${scratch}/out"
        fail=$((fail + 1))
    fi
}
check no_option_measures_all_three 0 "${core}${shipped}${frontend}" "ADOPTION RULE"
check a_ghost_row_is_the_frontends 0 "${frontend}" "race_ghost_block" --bench ghost
check a_core_row_is_not_the_frontends 0 "${core}${shipped}" "nestest" --bench nestest_fast
check the_row_with_the_hd_record_is_the_shipped_sets 0 "${shipped}" "nestest_fast_hd" --bench fast_hd
# Every row can be asked for by its name, wherever and however the benches write it.
for row in $(grep -ohE '"(nes_run_frame|turn|race)_[a-z0-9_]+"' "${repo}"/crates/*/benches/*.rs | tr -d '"' | sort -u); do
    case "${row}" in
        *_hd) want="${shipped}" ;;
        nes_*) want="${core}${shipped}" ;;
        *) want="${frontend}" ;;
    esac
    check "the_row_${row}_is_found" 0 "${want}" "${row}" --bench "${row}\$"
done
check a_filter_can_match_every_set 0 "${core}${shipped}${frontend}" "turn_run_ahead_1" --bench run
check a_filter_is_a_regular_expression 0 "${frontend}" "turn_race" --bench '^frontend/turn_(plain|race)$'
check a_filter_nothing_matches_is_refused 2 "" "matches no row of any set" --bench nonsense
check a_set_without_such_a_row_is_an_error 2 "${core}" "core: no row matches 'ghost'" --set core --bench ghost
check so_is_a_bench_of_ones_own 2 "rustynes-core full_frame x;" "nothing was measured" \
    --both-features x --bench nonsense

# Both sides are measured by the working tree's bench, so that a change of the bench is
# not read as a change of the code; a reference that cannot build it has its own.
core_bench="${repo}/crates/rustynes-core/benches/full_frame.rs"
touch "${repo}/IS_THE_REFERENCE"
echo "// MARK OLD" >> "${core_bench}"
git -C "${repo}" add -A
git -C "${repo}" -c user.name=selftest -c user.email=selftest@invalid -c commit.gpgsign=false \
    -c core.hooksPath=/dev/null commit -q -m "a bench with a mark"
rm "${repo}/IS_THE_REFERENCE"
# Two sets each time, `core` and `shipped`: what one of them needed is not the other's.
bench_case() { # NAME, the line that replaces the mark, the marks compiled
    sed -i.bak "s|^// MARK.*|// $2|" "${core_bench}"
    : > "${scratch}/log.source"
    if PATH="${scratch}/bin:${PATH}" STUB_LOG="${scratch}/log" AB_SETTLE_TIME=0 \
        bash "${repo}/scripts/perf/ab_check.sh" --bench 'nestest$' > "${scratch}/out" 2>&1 \
        && [[ "$(tr '\n' ';' < "${scratch}/log.source")" == "$3" ]]; then
        echo "ok   $1"
        pass=$((pass + 1))
    else
        echo "FAIL $1: compiled $(tr '\n' ';' < "${scratch}/log.source"), want $3"
        sed 's/^/     | /' "${scratch}/out"
        fail=$((fail + 1))
    fi
}
bench_case both_sides_have_one_bench "MARK NEW" "MARK NEW;MARK NEW;MARK NEW;MARK NEW;"
bench_case a_reference_that_cannot_build_it_has_its_own "MARK NEW, NEWER THAN THE REFERENCE" \
    "MARK OLD;MARK NEW;MARK OLD;MARK NEW;"
bench_case each_set_is_asked_for_itself "MARK NEW, NEWER WITH HD" "MARK NEW;MARK NEW;MARK OLD;MARK NEW;"

# Both sides are built by one compiler, the working tree's; or each by its own, if asked.
echo 'channel = "4.5.6"' > "${repo}/rust-toolchain.toml"
rust_case() { # NAME, the compilers used, arguments...
    local name="$1" want="$2"
    shift 2
    : > "${scratch}/log.rust"
    if env -u RUSTUP_TOOLCHAIN PATH="${scratch}/bin:${PATH}" STUB_LOG="${scratch}/log" \
        AB_SETTLE_TIME=0 bash "${repo}/scripts/perf/ab_check.sh" --set core "$@" > "${scratch}/out" 2>&1 \
        && [[ "$(tr '\n' ';' < "${scratch}/log.rust")" == "${want}" ]]; then
        echo "ok   ${name}"
        pass=$((pass + 1))
    else
        echo "FAIL ${name}: built by $(tr '\n' ';' < "${scratch}/log.rust"), want ${want}"
        sed 's/^/     | /' "${scratch}/out"
        fail=$((fail + 1))
    fi
}
sed -i.bak "s|^// MARK.*|// MARK NEW|" "${core_bench}"
rust_case both_sides_are_built_by_one_compiler "4.5.6;4.5.6;"
rust_case each_by_its_own_if_asked "own 1.2.3;own 4.5.6;" --own-toolchains
echo "ab_check selftest: ${pass} passed, ${fail} failed"
(( fail == 0 ))
