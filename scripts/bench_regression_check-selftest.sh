#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Offline selftest for scripts/bench_regression_check.sh (v3.8.3): a result that cannot
# be read is a failure. Until v3.8.3 a truncated estimates.json printed PASS. A stub
# stands in for `cargo bench` and writes the estimates; no benchmark runs. ~2 s.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
scratch="$(mktemp -d)"
trap 'rm -rf "${scratch}"' EXIT
mkdir -p "${scratch}/scripts"
cp "${here}/bench_regression_check.sh" "${scratch}/scripts/"
cat > "${scratch}/cargo" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
rows="nestest flowing_palette nestest_fast flowing_palette_fast"
[[ "$*" != *hd-pack* ]] || rows+=" nestest_fast_hd"
for row in ${rows}; do
    d="target/criterion/nes_run_frame_${row}/new"
    mkdir -p "${d}"
    text='{"mean":{"point_estimate":4000000.5}}'
    [[ "${row}" != "${STUB_ROW}" ]] || text="${STUB_TEXT}"
    [[ "${text}" == NONE ]] || printf '%s' "${text}" > "${d}/estimates.json"
done
STUB
chmod +x "${scratch}/cargo"

fail=0
# check NAME WANT_EXIT WANT_TEXT ROW ESTIMATES
check() {
    local rc=0
    STUB_ROW="$4" STUB_TEXT="$5" BENCH_STUB_CARGO="${scratch}/cargo" \
        bash "${scratch}/scripts/bench_regression_check.sh" > "${scratch}/out" 2>&1 || rc=$?
    if [[ "${rc}" == "$2" ]] && grep -qF -- "$3" "${scratch}/out" \
        && { [[ "$2" == 0 ]] || ! grep -qF "PASS: nes_run_frame_$4:" "${scratch}/out"; }; then
        echo "ok   $1"
    else
        echo "FAIL $1: exit ${rc} (want $2), text \"$3\""
        sed 's/^/     | /' "${scratch}/out"
        fail=1
    fi
}
check every_row_under_the_ceiling 0 "gate passed" none ""
check a_slow_row 1 "exceeds ceiling 10.000 ms" nestest '{"mean":{"point_estimate":10000001}}'
check the_row_with_the_hd_record 1 "exceeds ceiling" nestest_fast_hd '{"mean":{"point_estimate":10000001}}'
for bad in '' '{"mean":{"point_est' '{}' '{"mean":{}}' '{"mean":{"point_estimate":0}}' \
    '{"mean":{"point_estimate":-1}}' '{"mean":{"point_estimate":"4"}}' \
    '{"mean":{"point_estimate":NaN}}' '{"mean":{"point_estimate":true}}' '[]' NONE; do
    check "no_result: ${bad:-an empty file}" 1 "no usable estimate" flowing_palette_fast "${bad}"
done
# A ceiling that is no number is none, and everything is under it.
for bad in nan inf 0 -1 abc; do
    NESTEST_CEILING_NS="${bad}" check "no_ceiling: ${bad}" 1 "" nestest '{"mean":{"point_estimate":4000000}}'
done
exit "${fail}"
