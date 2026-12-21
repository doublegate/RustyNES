#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Rebuild every blueprint, concept drawing and wireframe from its agy original.
#
# The originals (`src/<name>-agy.svg`, as agy drew them before the palette
# pass) and the built SVGs are listed in docs/images/blueprints.txt. For each
# entry this copies the original over the built SVG, then runs the same
# pipeline the v3.8.0 figures went through (docs/images/STYLE.md):
#
#   recolor_blueprint.py -> chrome_fixes.py -> wireframe_fixes.py -> align_text.py
#
# and re-renders the PNG next to the built SVG's src/ folder (same base name)
# at the PNG's committed width and height, quantized with pngquant when the
# committed PNG is palette-based. Run from anywhere; it works in the
# repository this script sits in. A clean `git status` afterwards means the
# committed figures are reproduced byte for byte.
#
# Usage: docs/images/build_blueprints.sh [BUILT.svg ...]   (default: all)
# Needs: python3, rsvg-convert, pngquant, file.

set -euo pipefail
root=$(git -C "$(dirname "$0")" rev-parse --show-toplevel)
cd "$root"
list=docs/images/blueprints.txt

want=" $* "
# A named target that is not in the list is an error, not a silent no-op.
for target in "$@"; do
  if ! T="$target" awk 'NF >= 2 && $1 !~ /^#/ && $2 == ENVIRON["T"] { found = 1 } END { exit !found }' "$list"; then
    echo "not in $list: $target" >&2
    exit 2
  fi
done
while read -r orig built; do
  case $orig in '' | '#'*) continue ;; esac
  if [[ $# -gt 0 && $want != *" $built "* ]]; then continue; fi
  cp "$orig" "$built"
  for step in recolor_blueprint chrome_fixes wireframe_fixes align_text; do
    # Stop at the first failing step: going on would render a half-processed
    # SVG over the committed PNG. The SVG is left as the failing step left it,
    # for inspection; `git diff` shows it.
    if ! python3 "docs/images/$step.py" "$built" >/dev/null; then
      echo "FAIL $step $built (stopped; nothing after it was built)" >&2
      exit 1
    fi
  done
  # The repository's pre-commit hook strips trailing whitespace; do the same,
  # so a rebuild matches the committed SVG byte for byte.
  python3 -c 'import sys
p = sys.argv[1]
with open(p, encoding="utf-8") as f:
    lines = f.read().split("\n")
with open(p, "w", encoding="utf-8") as f:
    f.write("\n".join(line.rstrip() for line in lines))' "$built"
  dir=$(dirname "$built")
  name=$(basename "$built" .svg)
  if [[ $dir == */src ]]; then
    png=$(dirname "$dir")/$name.png
  else
    png=""
  fi
  if [[ -n $png && -f $png ]]; then
    read -r w h < <(python3 -c 'import struct, sys
with open(sys.argv[1], "rb") as f:
    f.read(16)
    print(*struct.unpack(">II", f.read(8)))' "$png")
    quantized=0
    # Captured first so `set -e` stops on a failing `file` (a here-string of
    # "$(file ...)" would drop its status), and `-b` so a path that contains
    # "colormap" cannot match. A pipe into `grep -q` races under pipefail (SC2337).
    png_type=$(file -b -- "$png")
    if grep -q colormap <<<"$png_type"; then quantized=1; fi
    rsvg-convert -w "$w" -h "$h" "$built" -o "$png"
    if [[ $quantized == 1 ]]; then
      pngquant --quality=80-100 --speed 1 --force --output "$png" -- "$png"
    fi
    echo "built $built -> $png (${w}x$h)"
  else
    echo "built $built"
  fi
  # README blueprint 1 is shown twice; the docs/ copy must stay byte-identical.
  # Copied as soon as it is rebuilt, so a later failing entry cannot leave the
  # two copies apart.
  if [[ $built == images/src/RustyNES_Arch-Blueprint_1-v2.svg ]]; then
    cp images/RustyNES_Arch-Blueprint_1-v2.png docs/images/architecture/RustyNES_Arch-Blueprint_1-v2.png
    echo "copied images/RustyNES_Arch-Blueprint_1-v2.png -> docs/images/architecture/"
  fi
done <"$list"
