#!/usr/bin/env bash
# The RustyNES homebrew CI action (action.yml beside this; docs/homebrew-ci.md).
#
#   run.sh check   validate the INPUT_* variables and stop
#   run.sh build   build the `rustynes` binary from this checkout, and say where it is
#                  (`binary=PATH` in $GITHUB_OUTPUT)
#   run.sh test    validate, then run `rustynes test-rom` and `rustynes hazards` of the
#                  binary that $BUILT names
#
# The inputs arrive in the environment and are untrusted: a workflow may pass
# a value taken from a pull request. Each is matched against what it may be
# before it is used, and is only ever passed on as one quoted argument.
#
# Tested by scripts/ci/homebrew-ci-selftest.sh.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)

# A workflow command's message ends at the first newline, so a value quoted in
# one must not contain any.
fail() {
  local message=$*
  echo "::error title=RustyNES homebrew CI::${message//[$'\r\n']/ }"
  exit 1
}

# number NAME VALUE MAX: empty, or a decimal from 1 to MAX.
number() {
  [[ -z $2 ]] && return 0
  # Eight digits at most, so the comparison cannot overflow.
  [[ $2 =~ ^[1-9][0-9]{0,7}$ && $2 -le $3 ]] || fail "$1 must be a number from 1 to $3"
}

# inside NAME VALUE: set `resolved` to the absolute path VALUE names, which
# must stay inside the workspace, symbolic links followed.
inside() {
  [[ $2 != *[$'\r\n']* ]] || fail "$1 contains a line break"
  [[ $2 != /* ]] || fail "$1 must be relative to the workspace"
  resolved=$(realpath -m -- "$workspace/$2") || fail "$1 is not a path"
  [[ $resolved == "$workspace"/* ]] || fail "$1 leaves the workspace"
}

# file NAME VALUE: as `inside`, for a regular file that exists. Empty stays empty.
file() {
  resolved=""
  [[ -n $2 ]] || return 0
  inside "$1" "$2"
  [[ -f $resolved ]] || fail "$1: no such file in the workspace"
}

# fresh NAME VALUE: as `inside`, for a directory that is this run's own: new or
# empty, with no `..` and no symbolic link anywhere in its path. The checkout is
# whatever the pull request's author put there, so a name already in it may be a
# link to somewhere else, and writing to it would write there.
#
# The same rule as crates/rustynes-frontend/src/output_dir.rs, which the program
# applies again to what it is given and which says what the rule does not cover:
# another process of the same user changing the checkout while this runs.
fresh() {
  [[ /$2/ != */../* ]] || fail "$1 contains '..'"
  inside "$1" "$2"
  [[ $(realpath -ms -- "$workspace/$2") == "$resolved" ]] ||
    fail "$1 goes through a symbolic link"
  local at=$resolved
  while [[ ! -e $at ]]; do at=${at%/*}; done
  [[ -d $at ]] || fail "$1 must be a new or empty directory"
  [[ ! -e $resolved || (-d $resolved && -z $(find "$resolved" -mindepth 1 -maxdepth 1 -printf x -quit)) ]] ||
    fail "$1 must be a new or empty directory"
}

# claim: create `output`, each missing directory with a plain `mkdir`, which
# fails on anything that has the name, a dangling link included.
claim() {
  local at=$workspace part parts
  IFS=/ read -ra parts <<<"${output#"$workspace"/}"
  for part in "${parts[@]}"; do
    at+=/$part
    [[ -d $at && ! -L $at ]] || mkdir -- "$at" || fail "output: cannot create a directory"
  done
}

# Run a program with workflow commands switched off in its output: a script's
# `print` must not be able to set an annotation or end a group.
quoted() {
  local token status=0
  token=$(od -An -N16 -tx1 /dev/urandom | tr -d ' \n')
  echo "::stop-commands::$token"
  "$@" || status=$?
  echo
  echo "::$token::"
  return "$status"
}

validate() {
  workspace=$(realpath -- "${GITHUB_WORKSPACE:?}")
  [[ -n ${INPUT_ROM:-} ]] || fail "rom is required"
  file rom "$INPUT_ROM"
  rom=$resolved
  file script "${INPUT_SCRIPT:-}"
  script=$resolved
  file golden "${INPUT_GOLDEN:-}"
  golden=$resolved
  file movie "${INPUT_MOVIE:-}"
  movie=$resolved
  output=""
  if [[ -n ${INPUT_OUTPUT:-} ]]; then
    fresh output "$INPUT_OUTPUT"
    output=$resolved
  fi
  number epoch "${INPUT_EPOCH:-}" 99999999
  number frames "${INPUT_FRAMES:-}" 216000
  number hazard-frames "${INPUT_HAZARD_FRAMES:-}" 36000
  hazards=${INPUT_HAZARDS:-fail}
  [[ $hazards =~ ^(fail|warn|off)$ ]] || fail "hazards must be fail, warn or off"
  [[ -n $script || -n $golden || $hazards != off ]] ||
    fail "nothing to check: give script or golden, or leave hazards on"
}

build() {
  # rustup, which the runner image carries, reads rust-toolchain.toml here.
  cd "$root"
  # Where cargo says it put it. A caller's CARGO_TARGET_DIR or a build target moves it, and
  # until v3.8.4 the test then ran whatever stood in target/release, or in RUSTYNES_BIN.
  local said binary
  said=$(cargo build --release --locked -p rustynes-frontend --features scripting --bin rustynes \
    --message-format=json-render-diagnostics)
  binary=$(jq -r 'select(.reason == "compiler-artifact" and .target.name == "rustynes"
    and .target.kind == ["bin"]) | .executable // empty' <<<"$said") || fail "cargo's report cannot be read (jq)"
  [[ -f $binary && -x $binary && $binary != *$'\n'* ]] || fail "cargo named no program it built"
  echo "binary=$binary" >>"${GITHUB_OUTPUT:?}"
  echo "built $binary"
}

check_rom() {
  local args=("$rom") status=0
  [[ -z ${INPUT_FRAMES:-} ]] || args+=(--frames "$INPUT_FRAMES")
  [[ -z ${INPUT_EPOCH:-} ]] || args+=(--epoch "$INPUT_EPOCH")
  [[ -z $script ]] || args+=(--script "$script")
  [[ -z $golden ]] || args+=(--golden "$golden")
  [[ -z $movie ]] || args+=(--movie "$movie")
  [[ -z $output ]] || args+=(--out "$output")
  quoted "$rustynes" test-rom "${args[@]}" || status=$?
  case $status in
    0) ;;
    4) echo "::error title=RustyNES::the ROM failed a check (the log above says which)" ;;
    6) echo "::error title=RustyNES::this version of RustyNES is another emulation epoch" ;;
    *) echo "::error title=RustyNES::test-rom could not run (exit $status)" ;;
  esac
  return "$status"
}

find_hazards() {
  local args=("$rom") status=0
  [[ -z ${INPUT_HAZARD_FRAMES:-} ]] || args+=(--frames "$INPUT_HAZARD_FRAMES")
  [[ -z $movie ]] || args+=(--movie "$movie")
  [[ -z ${INPUT_EPOCH:-} ]] || args+=(--epoch "$INPUT_EPOCH")
  # One analysis, both reports. It fails if it cannot write the file.
  [[ -z $output ]] || args+=(--json-out "$output/hazards.json")
  quoted "$rustynes" hazards "${args[@]}" || status=$?
  case $status in
    0) ;;
    4)
      if [[ $hazards == warn ]]; then
        echo "::warning title=RustyNES::the ROM depends on its power-on state (see the log)"
        status=0
      else
        echo "::error title=RustyNES::the ROM depends on its power-on state (see the log)"
      fi
      ;;
    6) echo "::error title=RustyNES::this version of RustyNES is another emulation epoch" ;;
    *) echo "::error title=RustyNES::hazards could not run (exit $status)" ;;
  esac
  return "$status"
}

run_tests() {
  local first=0 second=0
  # Its own empty settings, so nothing on the runner can affect the run.
  settings=$(mktemp -d)
  trap 'rm -rf -- "$settings"' EXIT
  export RUSTYNES_CONFIG_DIR=$settings/config RUSTYNES_DATA_DIR=$settings/data
  # The program's working directory is where its own rule for links starts.
  cd -- "$workspace"
  [[ -z $output ]] || claim
  # Both run even if the first fails, so one push shows everything wrong.
  if [[ -n $script || -n $golden ]]; then
    check_rom || first=$?
  fi
  if [[ $hazards != off ]]; then
    find_hazards || second=$?
  fi
  # 4 is a check that failed; anything else means one did not run, and says more.
  if [[ $first == 0 || ($first == 4 && $second != 0) ]]; then
    first=$second
  fi
  return "$first"
}

# Before any command: what they run uses GNU options and Linux libraries.
[[ $(uname -s) == Linux ]] || fail "this action runs on Linux runners"
case ${1:-} in
  check) validate ;;
  build) build ;;
  test)
    rustynes=${BUILT:-}
    [[ -f $rustynes && -x $rustynes ]] || fail "no program was built"
    validate
    run_tests
    ;;
  *) fail "usage: run.sh check|build|test" ;;
esac
