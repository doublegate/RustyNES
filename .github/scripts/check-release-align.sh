#!/usr/bin/env bash
# v3.7.5: guard the x86-64 release code alignment (docs/performance.md,
# "v3.7.5 release code alignment"). The flags live only in release.yml and
# pgo.yml, and neither workflow runs on a pull request, so without this check
# a toolchain bump that drops or renames either LLVM-internal option would
# pass CI and fail only when a release is cut, and the two copies of the
# flag string could drift apart unnoticed. Checks:
#
#   1. release.yml and pgo.yml each set CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS
#      exactly once, to the same value, and that value is non-empty.
#   2. Neither file sets a RUSTFLAGS variable: cargo uses RUSTFLAGS in
#      PREFERENCE to every per-triple entry, so one would silently drop the
#      alignment.
#   3. The pinned rustc accepts the flags (LLVM rejects an unknown
#      -C llvm-args option at start-up with "Unknown command line argument").
#   4. The probe can fail: a misspelled option must be rejected, so check 3
#      is not passing vacuously.
#
# Run with `bash`: the executable bit does not survive core.fileMode=false
# trees. Needs only the toolchain rust-setup installs; no network.
set -euo pipefail

root="$(git rev-parse --show-toplevel)"
release="$root/.github/workflows/release.yml"
pgo="$root/.github/workflows/pgo.yml"
key='CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS'

value_in() {
  # The value of `key: "..."` in file $1; fails unless it appears exactly once.
  local file="$1" lines
  lines="$(grep -E "^[[:space:]]+${key}:" "$file" || true)"
  if [ "$(printf '%s\n' "$lines" | grep -c .)" -ne 1 ]; then
    echo "FAIL: expected exactly one ${key} in ${file#"$root"/}" >&2
    return 1
  fi
  printf '%s\n' "$lines" | sed -E 's/^[^:]+:[[:space:]]*"?([^"]*)"?[[:space:]]*$/\1/'
}

a="$(value_in "$release")"
b="$(value_in "$pgo")"
if [ -z "$a" ]; then
  echo "FAIL: ${key} is empty in release.yml" >&2
  exit 1
fi
if [ "$a" != "$b" ]; then
  echo "FAIL: release.yml and pgo.yml disagree on ${key}:" >&2
  echo "  release.yml: $a" >&2
  echo "  pgo.yml:     $b" >&2
  exit 1
fi
echo "ok: release.yml and pgo.yml set the same flags: $a"

for f in "$release" "$pgo"; do
  if grep -nE '^[[:space:]]+RUSTFLAGS:' "$f"; then
    echo "FAIL: ${f#"$root"/} sets RUSTFLAGS, which replaces ${key}" >&2
    exit 1
  fi
done
echo "ok: neither workflow sets RUSTFLAGS"

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

probe() {
  # Compile an empty library with the given flags; its exit status is rustc's.
  # shellcheck disable=SC2086 # the flags are a deliberately word-split list
  printf '' | rustc --crate-type lib --crate-name align_probe \
    -o "$tmp/probe.rlib" $1 - 2>"$tmp/err"
}

if ! probe "$a"; then
  echo "FAIL: rustc $(rustc --version | cut -d' ' -f2) rejects the release flags:" >&2
  cat "$tmp/err" >&2
  echo "Re-measure or remove them: docs/agents/build-and-frontend.md." >&2
  exit 1
fi
echo "ok: rustc $(rustc --version | cut -d' ' -f2) accepts them"

if probe "-C llvm-args=-align-all-functionz=6"; then
  echo "FAIL: the probe accepted a misspelled LLVM option, so it proves nothing" >&2
  exit 1
fi
echo "ok: the probe rejects a misspelled option"
