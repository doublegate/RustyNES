#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Offline selftest for the version check of scripts/package/macos-app.sh: the oldest
# macOS that the binary asks for has to be the one its Info.plist promises, in every
# architecture. Apple's tools are stand-ins here; `otool` prints what the case gives
# it. The real ones run in ci.yml's full-build job. Under a second.
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
scratch="$(mktemp -d)"
trap 'rm -rf "${scratch}"' EXIT
mkdir "${scratch}/bin"
for tool in plutil codesign; do
  printf '#!/bin/sh\nexit 0\n' > "${scratch}/bin/${tool}"
done
# shellcheck disable=SC2016 # The stand-in expands it.
printf '#!/bin/sh\n[ "$1 $2 $3" = "-arch all -l" ] || exit 9\ncat "$OTOOL_SAYS"\n' > "${scratch}/bin/otool"
chmod +x "${scratch}"/bin/*
echo binary > "${scratch}/rustynes"

fail=0
# check NAME WANT_EXIT WANT_TEXT, with what otool prints on stdin
check() {
  local rc=0
  cat > "${scratch}/says"
  PATH="${scratch}/bin:${PATH}" OTOOL_SAYS="${scratch}/says" MACOS_APP_SELFTEST=1 \
    bash "${here}/macos-app.sh" "${scratch}/rustynes" v1.2.3-rc1 "${scratch}/out" \
    > "${scratch}/log" 2>&1 || rc=$?
  if [ "${rc}" = "$2" ] && grep -qF -- "$3" "${scratch}/log"; then
    echo "ok   $1"
  else
    echo "FAIL $1: exit ${rc} (want $2), text \"$3\""
    sed 's/^/     | /' "${scratch}/log"
    fail=1
  fi
}
# `check` reads what the stub prints. Not `... | check`: a pipe runs it in a subshell, and
# its `fail=1` is lost there.
build() { printf '     cmd LC_BUILD_VERSION\n platform 1\n    minos %s\n      sdk 26.0\n' "$1"; }

check the_version_agrees 0 "wrote" < <(build 11.0)
grep -qF "<string>11.0</string>" "${scratch}/out/RustyNES.app/Contents/Info.plist" \
  || { echo "FAIL the plist does not name 11.0"; fail=1; }
check both_architectures_agree 0 "wrote" < <(build 11.0; build 11.0)
check a_later_system_is_refused 1 "asks for macOS '26.0'" < <(build 26.0)
check the_second_architecture_counts 1 "asks for macOS '11.0, 26.0'" < <(build 11.0; build 26.0)
check no_version_at_all_is_refused 1 "asks for macOS ''" < <(echo "     cmd LC_SEGMENT_64")
check another_commands_minos_is_not_it 1 "asks for macOS ''" < <(echo "     cmd LC_OTHER"; echo "    minos 11.0")
exit "${fail}"
