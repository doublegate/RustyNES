#!/usr/bin/env bash
# SPDX-FileCopyrightText: 2026 DoubleGate
# SPDX-License-Identifier: GPL-3.0-or-later
# Each case's condition is single-quoted so that `check` evaluates it after the run.
# shellcheck disable=SC2016,SC2001,SC2034
#
# Offline selftest for pr-review-round.sh and pr-thread-answer.sh (v3.8.3,
# `T-CI-REVIEW-HELPERS`): a stub for `gh` serves fixtures and logs what was posted.
# No network, no token; a few seconds.
set -euo pipefail

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
tmp="$(mktemp -d)"
trap 'rm -rf -- "${tmp:?}"' EXIT
mkdir "$tmp/bin"
export FX="$tmp/fx" PR_REVIEW_POLL=0

cat > "$tmp/bin/gh" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
echo "${*//$'\n'/ }" >> "$FX/calls"
# `silent` holds how many more calls fail.
if [ -s "$FX/silent" ] && (( $(cat "$FX/silent") > 0 )); then
  echo $(( $(cat "$FX/silent") - 1 )) > "$FX/silent"
  echo "gh: HTTP 502" >&2
  exit 1
fi
case "$1 $2" in
  "pr view") cat "$FX/head"; exit 0 ;;
  "api graphql")
    if [[ "$*" == *resolveReviewThread* ]]; then
      jq -n --argjson r "$(cat "$FX/resolves")" '{data: {resolveReviewThread: {thread: {isResolved: $r}}}}'
    elif [[ -e "$FX/no-threads" ]]; then
      echo "stub: HTTP 502" >&2; exit 1
    else
      jq '{data: {repository: {pullRequest: {reviewThreads: {nodes: .}}}}}' "$FX/threads"
    fi
    exit 0 ;;
  "api -X") echo "https://example.invalid/reply"; exit 0 ;;
esac
case "$2" in
  */comments\?*) jq -c '.[]| [.]' "$FX/comments" ;;
  */statuses\?*) cat "$FX/statuses" ;;
  *) echo "stub: unexpected $*" >&2; exit 1 ;;
esac
STUB
chmod +x "$tmp/bin/gh"

HEAD=$(printf 'a%.0s' {1..40})
OLD=$(printf 'b%.0s' {1..40})
body() { # sha, text of the round, archive
  printf '<!-- antigravity-pr-review -->\n<!-- agy-reviewed-at: 2026-12-28 10:00 UTC -->\n<!-- agy-reviewed-sha: %s -->\n%s\n%s' "$1" "$2" "${3:-}"
}
comment() { # login, type, updated_at, body
  jq --arg l "$1" --arg t "$2" --arg u "$3" --arg b "$4" \
    '. + [{user: {login: $l, type: $t}, updated_at: $u, body: $b}]' "$FX/comments" > "$FX/new"
  mv "$FX/new" "$FX/comments"
}
bot() { comment "github-actions[bot]" Bot "$1" "$2"; }
reset() {
  rm -rf "$FX"; mkdir "$FX"
  echo "$HEAD" > "$FX/head"
  echo '[]' > "$FX/comments"
  echo '[]' > "$FX/statuses"
  echo true > "$FX/resolves"
  jq -n '[{id: "T1", isResolved: false, comments: {nodes: [{databaseId: 11, path: "a.rs", body: "_note_\n\n**Bold title**\ntext"}]}},
          {id: "T2", isResolved: true, comments: {nodes: [{databaseId: 12, path: "b.rs", body: "**done**"}]}},
          {id: "T3", isResolved: false, comments: {nodes: [{databaseId: 13, path: "c.rs", body: "\r\n<!-- x -->\r\nPlain words.\r\n"}]}}]' > "$FX/threads"
}
pass=0 fail=0 RC=0 OUT=""
run() { RC=0; OUT="$(PATH="$tmp/bin:$PATH" bash "$here/$1" "${@:2}" 2>&1)" || RC=$?; }
has() { grep -qF -- "$1" <<< "$OUT"; }
check() {
  if eval "$2"; then pass=$((pass + 1)); else
    fail=$((fail + 1)); echo "FAILED: $1"; echo "  rc=$RC"; sed 's/^/    | /' <<< "$OUT"
  fi
}
ARCHIVE=$'<!-- agy-archive-section -->\n<details>\n<summary><b>Earlier review rounds</b> (newest first)</summary>\n\n<!-- agy-archive-start -->\nOLDER ROUND\n<!-- agy-archive-end -->\n\n</details>\n'
DROPPED=$'<!-- agy-archive-section -->\n<sub>3 earlier round(s) dropped to stay under GitHub\'s comment size limit.</sub>\n\n<details>\n<summary><b>Earlier review rounds</b> (newest first)</summary>\n\n<!-- agy-archive-start -->\nOLDER ROUND\n<!-- agy-archive-end -->\n\n</details>\n'
EMPTIED=$'<!-- agy-archive-section -->\n<sub>3 earlier round(s) dropped to stay under GitHub\'s comment size limit.</sub>\n\n<!-- agy-archive-start -->\n<!-- agy-archive-end -->\n'

# --- pr-review-round.sh
reset; bot 2026-12-28T10:00:00Z "$(body "$HEAD" "THE ROUND" "$ARCHIVE")"
run pr-review-round.sh 7 o/r 0
check "the newest round is printed without the archive" '[ "$RC" = 0 ] && has "THE ROUND" && ! has "OLDER ROUND" && ! has agy-archive'
check "open threads are listed, with their title or first words" 'has "11 a.rs: **Bold title**" && has "13 c.rs: Plain words." && ! has "12 b.rs"'
for form in DROPPED EMPTIED; do
  reset; bot 2026-12-28T10:00:00Z "$(body "$HEAD" "THE ROUND" "${!form}")"
  run pr-review-round.sh 7 o/r 0
  check "an archive with dropped rounds is cut off too ($form)" '[ "$RC" = 0 ] && has "THE ROUND" && ! has "OLDER ROUND" && ! has "earlier round(s)"'
done
reset; bot 2026-12-28T10:00:00Z "$(body "$HEAD" $'quotes\n<!-- agy-archive-section -->\n<details>\nand GOES ON' "$ARCHIVE")"
run pr-review-round.sh 7 o/r 0
check "a finding that quotes the sentinel is printed whole" '[ "$RC" = 0 ] && has "and GOES ON" && has "<!-- agy-archive-section -->" && ! has "OLDER ROUND"'
reset; bot 2026-12-28T10:00:00Z "$(body "$OLD" "STALE")"
run pr-review-round.sh 7 o/r 0
check "a round of another commit is waited out" '[ "$RC" = 1 ] && has "no review of $HEAD" && ! has STALE'
reset; bot 2026-12-28T10:00:00Z "$(body "$OLD" "STALE" "$(printf '<!-- agy-archive-section -->\n<details>\n<!-- agy-archive-start -->\n<!-- agy-reviewed-sha: %s -->\n<!-- agy-archive-end -->\n' "$HEAD")")"
run pr-review-round.sh 7 o/r 0
check "the head named in the archive is not the round" '[ "$RC" = 1 ]'
reset; bot 2026-12-28T10:00:00Z "$(body "$OLD" "STALE")"; bot 2026-12-28T11:00:00Z "$(body "$HEAD" "SECOND COMMENT")"
run pr-review-round.sh 7 o/r 0
check "of two comments the last edited counts" '[ "$RC" = 0 ] && has "SECOND COMMENT" && ! has STALE'
reset; comment "coderabbitai[bot]" Bot 2026-12-28T12:00:00Z "$(body "$HEAD" "A COPY")"
run pr-review-round.sh 7 o/r 0
check "another bot's copy is not the review" '[ "$RC" = 1 ] && ! has "A COPY"'
reset; jq -n '[{context: "agy-review", state: "success", description: "empty diff; nothing to review"}]' > "$FX/statuses"
run pr-review-round.sh 7 o/r 0
check "an empty diff has no round to wait for" '[ "$RC" = 3 ] && has "empty diff"'
reset; jq -n '[{context: "agy-review", state: "error", description: "timed out"}]' > "$FX/statuses"
run pr-review-round.sh 7 o/r 0
check "the time-out says what the status is" '[ "$RC" = 1 ] && has "its status is: error timed out"'
reset; echo 99 > "$FX/silent"
run pr-review-round.sh 7 o/r 1
check "GitHub not answering is not 'no review yet'" '[ "$RC" = 2 ] && has "not the same as no review"'
reset; echo 99 > "$FX/silent"
run pr-review-round.sh 7 o/r 0
check "nor is it with no time to ask again" '[ "$RC" = 2 ] && ! has "no review of"'
reset; bot 2026-12-28T10:00:00Z "$(body "$HEAD" "THE ROUND")"; touch "$FX/no-threads"
run pr-review-round.sh 7 o/r 0
check "nor when only the threads are not to be had" '[ "$RC" = 2 ] && has "THE ROUND"'
reset; echo 99 > "$FX/silent"
run pr-review-round.sh 7
check "nor when the repository is asked for" '[ "$RC" = 2 ]'
reset; bot 2026-12-28T10:00:00Z "$(body "$HEAD" "THE ROUND")"; echo 2 > "$FX/silent"
run pr-review-round.sh 7 o/r 1
check "two failed answers are waited out" '[ "$RC" = 0 ] && has "THE ROUND"'
for bad in "7 o/.." "7 ../r" "7 o/." "7x o/r" "0 o/r" "7 owner" "7 o/r/x" "7 o/r x"; do
  reset
  # shellcheck disable=SC2086 # Several arguments.
  run pr-review-round.sh $bad
  check "refused: $bad" '[ "$RC" = 2 ] && [ ! -s "$FX/calls" ]'
done

# A review may quote either sentinel on a line of its own (one of _agy_comment_body.sh did).
START='<!-- agy-archive-start -->' SECTION='<!-- agy-archive-section -->' END_='<!-- agy-archive-end -->'
for quoted in "$START" "$SECTION" "$SECTION"$'\n\n'"text"$'\n'"$START" "$END_" "$START"$'\n'"$END_"; do
  for archive in "" "$ARCHIVE" "$DROPPED"; do
    reset; bot 2026-12-28T10:00:00Z "$(body "$HEAD" "$(printf 'FIRST\n```\n%s\n```\nLAST FINDING' "$quoted")" "$archive")"
    run pr-review-round.sh 7 o/r 0
    check "a round that quotes ${quoted//$'\n'/ } is whole" \
      '[ "$RC" = 0 ] && has "LAST FINDING" && ! has "OLDER ROUND"'
  done
done

# The section and the start sentinel together, as in a review of the reviewer itself.
ROUND='<!-- agy-round -->'
for archive in "" "$ARCHIVE" "$DROPPED"; do
  archive="${archive/OLDER ROUND/$ROUND$'\n'OLDER ROUND}"
  reset; bot 2026-12-28T10:00:00Z "$(body "$HEAD" "$(printf 'FIRST\n%s\n%s\nLAST FINDING' "$SECTION" "$START")" "$archive")"
  run pr-review-round.sh 7 o/r 0
  check "a round that quotes both sentinels together is whole" \
    '[ "$RC" = 0 ] && has "LAST FINDING" && ! has "OLDER ROUND"'
done
reset; bot 2026-12-28T10:00:00Z "$(body "$HEAD" "$(printf 'FIRST\n%s\nLAST FINDING' "$SECTION")" \
  "$(printf '\n%s\n%s\nOLDER ROUND\n%s' "$START" "$ROUND" "$END_")")"
run pr-review-round.sh 7 o/r 0
check "a comment from before the section sentinel may quote it" \
  '[ "$RC" = 0 ] && has "LAST FINDING" && ! has "OLDER ROUND"'
reset; : > "$FX/head"
run pr-review-round.sh 7 o/r 0
check "no head is no answer, not a round" '[ "$RC" = 2 ]'

# --- pr-thread-answer.sh
reset
run pr-thread-answer.sh 7 11 'fixed, see `x`' o/r
check "one thread is answered and resolved" \
  '[ "$RC" = 0 ] && has "resolved: true" && grep -qF "repos/o/r/pulls/7/comments/11/replies -f body=fixed, see \`x\`" "$FX/calls" && grep -qF "id=T1" "$FX/calls"'
reset; echo false > "$FX/resolves"
run pr-thread-answer.sh 7 11 text o/r
check "a thread that stays open is a failure" '[ "$RC" = 1 ] && has "still open"'
for id in 12 99; do
  reset
  run pr-thread-answer.sh 7 "$id" text o/r
  check "nothing is posted for $id, resolved or unknown" '[ "$RC" = 1 ] && ! grep -q "replies" "$FX/calls"'
done
for bad in "7 011" "7 11x" "x 11"; do
  reset
  # shellcheck disable=SC2086
  run pr-thread-answer.sh $bad text o/r
  check "refused: $bad" '[ "$RC" = 2 ] && [ ! -s "$FX/calls" ]'
done

echo "review helpers selftest: ${pass} passed, ${fail} failed"
[ "$fail" -eq 0 ]
