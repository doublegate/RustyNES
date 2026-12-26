#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Measure "Find my character" on your own games (scripts/race/README.md).
#
#   finder-lab.sh record <list> <recordings> [seed]     play each game of a list once
#   finder-lab.sh find   <recordings> <out>             search every recording
#   finder-lab.sh clicks <recordings> <out>             mark whom that finds, by clicks
#   finder-lab.sh apply  <found> <recordings> <out>     rules of one set on another
#   finder-lab.sh race   <list> <found> <out>           a real race with each rule
#
# <list> is a file of your own with one ROM path a line. Recordings and results are
# named after the line, so the games' names are in none of them; keep the list, the
# recordings and the pictures out of the repository all the same.
#
# LAB_JOBS (default 2) games at once: recording uses up to four threads for each.
set -euo pipefail
# An empty folder is no recordings, and not one called '*.rec'.
shopt -s nullglob

if ((BASH_VERSINFO[0] * 100 + BASH_VERSINFO[1] < 403)); then
  echo "finder-lab: needs Bash 4.3 or later, this is $BASH_VERSION" >&2
  exit 2
fi

usage() {
  sed -n '3,18p' "$0" | cut -c3-
  exit 2
}

root=$(cd "$(dirname "$0")/../.." && pwd)
jobs_at_once=${LAB_JOBS:-2}

[[ $jobs_at_once =~ ^[1-9][0-9]*$ ]] || {
  echo "finder-lab: LAB_JOBS is a number from 1" >&2
  exit 2
}
# Before anything is built.
case ${1:-}:$# in
  record:3 | record:4 | find:3 | clicks:3 | apply:4 | race:4) ;;
  *) usage ;;
esac
command=$1
shift

# Optimised, but without the whole-program pass of a release: that takes minutes.
CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 \
  cargo build --quiet --release --manifest-path "$root/Cargo.toml" \
  -p rustynes-frontend --example finder_lab
lab=${CARGO_TARGET_DIR:-$root/target}/release/examples/finder_lab

# The items of this run, and those left out, so that a result of an earlier one is not
# taken for a result of this.
ran=()
left_out=()

# Run the lab for item $1 and keep its last line in <out>/$1.txt.
one() {
  local n=$1 out=$2 said
  shift 2
  if ! said=$("$lab" "$@" 2>&1 | tail -n 1); then
    touch "$out/$n.failed"
  fi
  echo "$n $said" >"$out/$n.txt"
}

# Start item $1 in the background, when there is room.
start() {
  while [ "$(jobs -rp | wc -l)" -ge "$jobs_at_once" ]; do wait -n || true; done
  rm -f "$2/$1.failed" "$2/$1.txt"
  ran+=("$1")
  one "$@" &
}

leave_out() {
  left_out+=("$1 left out: $2")
}

# Say what came of it. Fails when an item did.
results() {
  local out=$1 n failed=0
  wait
  # An empty array is an unset one to Bash 4.3.
  for n in ${ran[@]+"${ran[@]}"}; do
    cat "$out/$n.txt"
    if [ -e "$out/$n.failed" ]; then
      failed=$((failed + 1))
      rm -f "$out/$n.failed"
    fi
  done >"$out/results.txt"
  if [ "${#left_out[@]}" -gt 0 ]; then
    printf '%s\n' "${left_out[@]}" >>"$out/results.txt"
  fi
  cat "$out/results.txt"
  if [ "${#ran[@]}" -eq 0 ]; then
    echo "finder-lab: nothing was run" >&2
    exit 1
  fi
  if [ "$failed" -gt 0 ]; then
    echo "finder-lab: $failed of ${#ran[@]} failed" >&2
    exit 1
  fi
}

case $command in
  record)
    list=$1 out=$2 seed=${3:-1} i=0
    mkdir -p "$out"
    while IFS= read -r rom || [ -n "$rom" ]; do
      i=$((i + 1))
      n=$(printf '%03d' "$i")
      if [ -z "$rom" ]; then continue; fi
      if [ -s "$out/$n.rec" ]; then
        leave_out "$n" "recorded already"
        continue
      fi
      start "$n" "$out" record "$rom" "$out/$n.rec" "$seed"
    done <"$list"
    results "$out"
    ;;
  find | clicks)
    out=$2
    mkdir -p "$out"
    for rec in "$1"/*.rec; do
      n=$(basename "$rec" .rec)
      start "$n" "$out" "$command" "$rec" "$out/$n"
    done
    results "$out"
    ;;
  apply)
    out=$3
    mkdir -p "$out"
    for map in "$1"/*.toml; do
      n=$(basename "$map" .toml)
      if [ ! -s "$2/$n.rec" ]; then
        leave_out "$n" "no recording"
        continue
      fi
      start "$n" "$out" apply "$map" "$2/$n.rec" "$out/$n"
    done
    results "$out"
    ;;
  race)
    out=$3 i=0
    mkdir -p "$out"
    while IFS= read -r rom || [ -n "$rom" ]; do
      i=$((i + 1))
      n=$(printf '%03d' "$i")
      if [ -z "$rom" ]; then continue; fi
      if [ ! -s "$2/$n.toml" ]; then
        leave_out "$n" "nobody was found"
        continue
      fi
      start "$n" "$out" race "$rom" "$2/$n.toml" "$out/$n"
    done <"$1"
    results "$out"
    ;;
  *) usage ;;
esac
