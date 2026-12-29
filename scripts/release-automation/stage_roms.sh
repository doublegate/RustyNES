#!/usr/bin/env bash
set -e
LIST=$(realpath "${1:?usage: stage_roms.sh <file with one ROM path a line>}")
cd "$(dirname "$0")/../.."  # the repository root
G=/usr/bin/git
# 1. De-nest the vendored nes-test-roms clone so the parent repo can track files
#    inside it. Only removes the nested git metadata; the ROM files remain.
if [ -e tests/roms/nes-test-roms/.git ]; then
  rm -rf tests/roms/nes-test-roms/.git
  echo "removed nested tests/roms/nes-test-roms/.git"
fi
# 2. Force-add exactly the 73 used .nes files past the gitignore.
xargs -a "$LIST" "$G" add -f
echo "staged nes-test-roms .nes files: $($G diff --cached --name-only -- tests/roms/nes-test-roms/ | grep -c '\.nes$')"
echo "== per-suite =="
$G diff --cached --name-only -- tests/roms/nes-test-roms/ | sed -E 's#tests/roms/nes-test-roms/([^/]+)/.*#\1#' | sort | uniq -c
