#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Each case's condition is single-quoted so that `check` evaluates it after the run: SC2016 is
# the intent here, file-wide.
# shellcheck disable=SC2016
#
# pr-merge-ready-selftest.sh -- offline checks of scripts/ci/pr-merge-ready.sh.
#
# The merge rule is only as good as the script that decides it, and that script reads GitHub. It
# is tested here against fixtures instead: a `gh` stub on PATH answers every call the script makes
# from JSON files written per case, and logs each call (its arguments and the LC_ALL it saw), so a
# case can assert both the verdict and how the script asked for it. No network, no token, no
# runner; about a second.
#
# Every case below is shaped by a rule in the script's header: each FAIL line the script can print
# has a case that must produce it, and the ready case must produce none. A mutation that drops one
# of the rules (the per_page parameter, the LC_ALL pin, the --required-check list, a check) turns
# at least one case red.
#
# Run: bash scripts/ci/pr-merge-ready-selftest.sh
# PR_MERGE_READY=<path> runs the cases against another copy of the script (mutation testing). The
# copy must sit in scripts/ci/, because the script sources ../_agy_comment_body.sh beside itself.

set -euo pipefail

HERE="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
SUT="${PR_MERGE_READY:-$HERE/pr-merge-ready.sh}"
[ -f "$SUT" ] || { echo "missing $SUT" >&2; exit 2; }
command -v jq > /dev/null || { echo "jq is required" >&2; exit 2; }

TMPD="$(mktemp -d)"
trap 'rm -rf -- "${TMPD:?}"' EXIT
mkdir -p "$TMPD/bin"
export STUB_DIR="$TMPD/fx"
# The cases have their own settings, so that they are the same in both repositories; this
# repository's are looked at by themselves, below.
export PR_MERGE_READY_CONF="$TMPD/conf"
settings() { printf 'DEFAULT_REPO="own/repo"\nDEFAULT_CHECK="CI success"\nEVERY_CHECK=%s\n' "$1" > "$PR_MERGE_READY_CONF"; }
settings 0

# The stub. Paths are matched on the REST resource; anything it does not recognise exits 1, which
# the script must report as an API failure (exit 2), never as a verdict.
cat > "$TMPD/bin/gh" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
all="$*"
printf 'LC_ALL=%s|%s\n' "${LC_ALL:-}" "${all//$'\n'/ }" >> "$STUB_DIR/calls.log"
[ ! -f "$STUB_DIR/fail" ] || { echo "stub: forced API failure" >&2; exit 1; }
# A failure scoped to one REST list (the file holds a substring of the path).
if [ -f "$STUB_DIR/fail_path" ] && [[ ${2:-} == *"$(cat "$STUB_DIR/fail_path")"* ]]; then
  echo "stub: forced failure of ${2:-}" >&2
  exit 1
fi
# A list is served as two pages (two JSON arrays on stdout), which is what `--paginate` prints for
# a two-page list; the script must merge them.
pages() { jq -c '.[0:(length / 2 | floor)]' "$1"; jq -c '.[(length / 2 | floor):]' "$1"; }
jqflag=""
args=("$@")
for ((i = 0; i < ${#args[@]}; i++)); do
  [ "${args[$i]}" = --jq ] && jqflag="${args[$((i + 1))]:-}"
done
case "${1:-} ${2:-}" in
  "pr view") cat "$STUB_DIR/pr.json"; exit 0 ;;
  "api graphql")
    jq -c '{data: {repository: {pullRequest: {reviewThreads: {pageInfo: {hasNextPage: false, endCursor: null}, nodes: .}}}}}' \
      "$STUB_DIR/threads.json"
    exit 0 ;;
esac
[ "${1:-}" = api ] || { echo "stub: unexpected gh $*" >&2; exit 1; }
path="${2%%\?*}"
case "$path" in
  repos/*/issues/*/comments) pages "$STUB_DIR/ic.json" ;;
  repos/*/pulls/*/comments) pages "$STUB_DIR/rc.json" ;;
  repos/*/pulls/*/reviews) pages "$STUB_DIR/rv.json" ;;
  repos/*/collaborators/*/permission)
    p="$(jq -r --arg who "${path#*/collaborators/}" '.[$who | sub("/permission$"; "")] // ""' "$STUB_DIR/access.json")"
    [ -n "$p" ] || { echo "gh: Not Found (HTTP 404)" >&2; exit 1; }
    jq -n --arg p "$p" '{permission: $p}' | jq -r "${jqflag:-.}" ;;
  repos/*/commits/*/statuses) pages "$STUB_DIR/history.json" ;;
  repos/*/commits/*/pulls) pages "$STUB_DIR/shared.json" ;;
  repos/*/commits/*) jq -r "${jqflag:-.}" "$STUB_DIR/commit.json" ;;
  *) echo "stub: unexpected path $path" >&2; exit 1 ;;
esac
STUB
chmod +x "$TMPD/bin/gh"

HEAD_SHA="$(printf 'a%.0s' {1..40})"
OTHER_SHA="$(printf 'b%.0s' {1..40})"
MARK='<!-- antigravity-pr-review -->'

agy_body() { # $1 reviewed sha, $2 the round's text
  printf '%s\n<!-- agy-reviewed-at: 2026-12-12 10:00 UTC -->\n<!-- agy-reviewed-sha: %s -->\n## Antigravity review\n\n%s\n' \
    "$MARK" "$1" "$2"
}

# A merge-ready PR: agy-review success on the head, the final round answered after it was posted,
# no unresolved thread, an answered CodeRabbit body, `CI success` green, mergeable.
reset_fixtures() {
  rm -rf -- "$STUB_DIR"
  mkdir -p "$STUB_DIR"
  : > "$STUB_DIR/calls.log"
  jq -n --arg h "$HEAD_SHA" '{number: 7, state: "OPEN", mergedAt: null, headRefOid: $h, mergeable: "MERGEABLE",
      statusCheckRollup: [{name: "CI success", status: "COMPLETED", conclusion: "SUCCESS", completedAt: "2026-12-12T09:55:00Z"},
                          {name: "build (ubuntu)", status: "COMPLETED", conclusion: "SUCCESS", completedAt: "2026-12-12T09:54:00Z"}]}' > "$STUB_DIR/pr.json"
  jq -n --arg b "$(agy_body "$HEAD_SHA" $'### Blocking issues\n\nNone found.')" '[
      {user: {login: "doublegate", type: "User"}, author_association: "OWNER", body: "@coderabbitai review",
       created_at: "2026-12-12T08:00:00Z", updated_at: "2026-12-12T08:00:00Z"},
      {user: {login: "github-actions[bot]", type: "Bot"}, author_association: "NONE", body: $b,
       created_at: "2026-12-12T09:00:00Z", updated_at: "2026-12-12T10:00:00Z"},
      {user: {login: "context7[bot]", type: "Bot"}, author_association: "NONE", body: "Docs preview ready.",
       created_at: "2026-12-12T09:10:00Z", updated_at: "2026-12-12T09:10:00Z"},
      {user: {login: "doublegate", type: "User"}, author_association: "OWNER", body: "Round answered.",
       created_at: "2026-12-12T10:05:00Z", updated_at: "2026-12-12T10:05:00Z"}]' > "$STUB_DIR/ic.json"
  echo '[]' > "$STUB_DIR/rc.json"
  jq -n '[{id: 1, user: {login: "coderabbitai[bot]", type: "Bot"}, author_association: "NONE",
           body: "Actionable comments posted: 0\n\n<details><summary>Minor comments (1)</summary></details>",
           submitted_at: "2026-12-12T09:30:00Z", html_url: "https://example.invalid/review/1"}]' > "$STUB_DIR/rv.json"
  # Who may do what, by login; anyone else is a 404.
  jq -n '{doublegate: "admin", triager: "read"}' > "$STUB_DIR/access.json"
  jq -n '{commit: {committer: {date: "2026-12-12T09:50:00Z"}}}' > "$STUB_DIR/commit.json"
  # The PRs that hold the head commit (this one and a stacked one, whose own head is another
  # commit), and every status that commit was given.
  jq -n --arg h "$HEAD_SHA" --arg o "$OTHER_SHA" '[{number: 7, head: {sha: $h}}, {number: 8, head: {sha: $o}}]' \
    > "$STUB_DIR/shared.json"
  # Newest first, as GitHub lists them.
  jq -n '[{context: "agy-review", state: "success", description: "reviewed, no blocking issues", created_at: "2026-12-12T10:00:01Z"},
          {context: "agy-review", state: "pending", description: "running", created_at: "2026-12-12T09:51:00Z"}]' > "$STUB_DIR/history.json"
  jq -n '[{isResolved: true, path: "src/a.rs", comments: {nodes: [{author: {login: "coderabbitai"}, url: "u1"}]}}]' \
    > "$STUB_DIR/threads.json"
}
# Edit one fixture in place with a jq program.
fx() { local f="$STUB_DIR/$1"; shift; jq "$@" "$f" > "$f.new" && mv -- "$f.new" "$f"; }

pass=0 failn=0
OUT="" RC=0
run() { # run the script under test with the stub; sets OUT and RC
  RC=0
  OUT="$(PATH="$TMPD/bin:$PATH" bash "$SUT" "$@" 2>&1)" || RC=$?
}
# The conditions are single-quoted on purpose: they are evaluated here, after `run` has set RC and
# OUT, not when the case is written (hence the file-wide SC2016 exception at the top).
check() { # $1 description, $2 a condition evaluated with eval
  local what="$1" cond="$2"
  if eval "$cond"; then
    pass=$((pass + 1))
  else
    failn=$((failn + 1))
    echo "FAILED: $what"
    echo "  condition: $cond"
    echo "  rc=$RC, output:"
    while IFS= read -r line; do printf '    | %s\n' "$line"; done <<< "$OUT"
  fi
}
has() { grep -qF -- "$1" <<< "$OUT"; }

# --- the ready case ---------------------------------------------------------------------------------
reset_fixtures
run 7
check "a ready PR is merge-ready" '[ "$RC" = 0 ] && has "merge-ready: PR own/repo#7, head $HEAD_SHA" && ! has FAIL'

# --- LC_ALL is pinned, whatever the caller's locale -----------------------------------------------
reset_fixtures
LC_ALL=en_US.UTF-8 LANG=en_US.UTF-8 run 7
check "every gh call runs under LC_ALL=C, over an exported caller LC_ALL" \
  '[ "$RC" = 0 ] && [ -s "$STUB_DIR/calls.log" ] && ! grep -qv "^LC_ALL=C|" "$STUB_DIR/calls.log"'
# With LC_ALL unset in the caller, only an EXPORTED pin reaches gh: a bare `LC_ALL=C` would not.
reset_fixtures
saved_lc_all="${LC_ALL-}" had_lc_all="${LC_ALL+set}"
unset LC_ALL
LANG=en_US.UTF-8 run 7
if [ -n "$had_lc_all" ]; then export LC_ALL="$saved_lc_all"; fi
check "every gh call runs under LC_ALL=C when the caller sets only LANG" \
  '[ "$RC" = 0 ] && [ -s "$STUB_DIR/calls.log" ] && ! grep -qv "^LC_ALL=C|" "$STUB_DIR/calls.log"'

# --- per_page on every paginated list, and the two pages merged ---------------------------------------
reset_fixtures
run 7
check "the three REST lists ask for per_page=100" \
  '[ "$(grep -cE "(issues/7/comments|pulls/7/comments|pulls/7/reviews)\?per_page=100 --paginate" "$STUB_DIR/calls.log")" = 3 ]'
check "no REST list call goes out without per_page" \
  '[ "$(grep -cE "/(comments|reviews)(\?| |$)" "$STUB_DIR/calls.log")" = 3 ] && [ -z "$(grep -E "/(comments|reviews)(\?| |$)" "$STUB_DIR/calls.log" | grep -v "per_page=100")" ]'
# Four comments, split two and two: the agy round is on the stub's FIRST page and the maintainer's
# answer on the SECOND, so a script that kept either page alone fails this case.
check "the agy round (page 1) and its answer (page 2) are both read" \
  '[ "$RC" = 0 ] && [ "$(jq -c ".[0:2] | map(.user.login)" "$STUB_DIR/ic.json")" = "[\"doublegate\",\"github-actions[bot]\"]" ] && [ "$(jq -r ".[3].body" "$STUB_DIR/ic.json")" = "Round answered." ]'

# --- 1. agy-review -----------------------------------------------------------------------------------
reset_fixtures
fx history.json '.[0].state = "failure" | .[0].description = "2 blocking issues"'
run 7
check "an agy-review failure status fails" '[ "$RC" = 1 ] && has "FAIL: agy-review is failure on" && has "NOT merge-ready: 1 check(s) failed"'

reset_fixtures
fx ic.json --arg b "$(agy_body "$OTHER_SHA" 'No blocking issues.')" '.[1].body = $b'
run 7
check "a success status with a round that reviewed another sha fails" \
  '[ "$RC" = 1 ] && has "but this PR'"'"'s newest agy round reviewed $OTHER_SHA"'

reset_fixtures
fx ic.json 'map(select(.user.type != "Bot"))'
run 7
check "a success status with no review comment on the PR fails" \
  '[ "$RC" = 1 ] && has "this PR has no Antigravity review comment" && has "no final round has been answered"'

# --- 1, continued: a success that this PR's own round does not carry -------------------------------
# The status belongs to the COMMIT. When two PRs have the same head, the clean round (or the ack) of
# one turns the other green too, whatever the other's round found.
BLOCKING_ROUND=$'### Blocking issues\n\n- `a.rs:1`: this loses a save.\n\n### Suggestions\n\nNone.'
CLEAN_ROUND=$'### Blocking issues\n\nNone found.\n\n### Suggestions\n\nNone.'
# What the reviewer does with an ack it accepts: a status on the commit, then a comment.
say() { # $1 login, $2 type, $3 association, $4 body, $5 time
  fx ic.json --arg l "$1" --arg t "$2" --arg as "$3" --arg b "$4" --arg at "$5" \
    '. + [{user: {login: $l, type: $t}, author_association: $as, body: $b, created_at: $at, updated_at: $at}]'
}
status_set() { # $1 time
  fx history.json --arg at "$1" '[{context: "agy-review", state: "success", description: "acknowledged: x", created_at: $at}] + .'
}
said_yes() { # $1 login, $2 time, $3 the commit
  say "github-actions[bot]" Bot NONE "Acknowledged: \`agy-review\` is now \`success\` on \`${3:-$HEAD_SHA}\` (by \`$1\`). A push re-runs the review and replaces this." "$2"
}
said_no() { say "github-actions[bot]" Bot NONE "Not acknowledged: a review of \`$HEAD_SHA\` is still running." "$1"; }
own_ack() { # $1 the comment's first line, $2 created_at, $3 association, $4 login, $5 "refused"
  say "${4:-doublegate}" User "$3" "$1" "$2"
  if [ "${5:-}" = refused ]; then said_no "${2%0Z}5Z"; return; fi
  status_set "${2%0Z}4Z"
  said_yes "${4:-doublegate}" "${2%0Z}5Z"
}
blocked_round() { reset_fixtures; fx ic.json --arg b "$(agy_body "$HEAD_SHA" "$BLOCKING_ROUND")" '.[1].body = $b'; }

blocked_round
run 7
check "a success status over this PR's own blocking round fails" \
  '[ "$RC" = 1 ] && has "FAIL: agy-review is success on" && has "lists blocking issues (blocking 1)"'
blocked_round; own_ack "/agy-ack ${HEAD_SHA:0:12} false positive" "2026-12-12T10:20:00Z" OWNER
run 7
check "an /agy-ack on this PR after that round carries it" '[ "$RC" = 0 ] && ! has FAIL'
blocked_round; own_ack "/agy-ack ${HEAD_SHA:0:12} false positive" "2026-12-12T09:59:00Z" OWNER
run 7
check "an /agy-ack from before that round does not" '[ "$RC" = 1 ] && has "lists blocking issues"'
blocked_round; own_ack "/agy-ack ${HEAD_SHA:0:12} false positive" "2026-12-12T10:00:00Z" OWNER
run 7
check "an /agy-ack from the round's own second does not" '[ "$RC" = 1 ] && has "lists blocking issues"'
blocked_round; own_ack "/agy-ack ${OTHER_SHA:0:12} false positive" "2026-12-12T10:20:00Z" OWNER
run 7
check "an /agy-ack of another commit does not" '[ "$RC" = 1 ] && has "lists blocking issues"'
blocked_round; own_ack "/agy-ack ${HEAD_SHA:0:12}" "2026-12-12T10:20:00Z" OWNER
run 7
check "an /agy-ack without a reason does not" '[ "$RC" = 1 ] && has "lists blocking issues"'
blocked_round; own_ack "/agy-ack ${HEAD_SHA:0:12} false positive" "2026-12-12T10:20:00Z" CONTRIBUTOR
run 7
check "an /agy-ack by someone who is not a maintainer does not" '[ "$RC" = 1 ] && has "lists blocking issues"'
# GitHub calls a user with the Triage role a COLLABORATOR; the reviewer refuses such an ack.
blocked_round; own_ack "/agy-ack ${HEAD_SHA:0:12} false positive" "2026-12-12T10:20:00Z" COLLABORATOR triager
run 7
check "an /agy-ack by a collaborator without write access does not" '[ "$RC" = 1 ] && has "without write access"'
blocked_round; own_ack "/agy-ack ${HEAD_SHA:0:12} false positive" "2026-12-12T10:20:00Z" COLLABORATOR stranger
run 7
check "nor one by someone GitHub knows no access of" '[ "$RC" = 1 ] && has "without write access"'
# The table at `acks=` in the script, a row a case. Each line of a story is
#   ack [LOGIN] | yes [LOGIN] | no | status | round | old-yes   and the second of 10:20 it happened in.
story() { # NAME, "ready" or "not", the lines
  local name="$1" want="$2" what who at rc=1 line
  shift 2
  blocked_round
  for line in "$@"; do
    read -r at what who <<< "$line"
    at="2026-12-12T10:20:${at}Z"
    case "$what" in
      ack) say "${who:-doublegate}" User COLLABORATOR "/agy-ack ${HEAD_SHA:0:12} read" "$at" ;;
      yes) said_yes "${who:-doublegate}" "$at" ;;
      old-yes) said_yes "${who:-doublegate}" "$at" "$OTHER_SHA" ;;
      no) said_no "$at" ;;
      status) status_set "$at" ;;
      # The round is posted anew: its comment is edited, and it is answered.
      round) fx ic.json --arg at "$at" '.[1].updated_at = $at' ;;
      *) echo "no such line: $line" >&2; exit 2 ;;
    esac
  done
  say doublegate User OWNER "Round answered." "2026-12-12T10:21:00Z"
  jq '. + {other: "write"}' "$STUB_DIR/access.json" > "$STUB_DIR/a.new" && mv "$STUB_DIR/a.new" "$STUB_DIR/access.json"
  run 7
  [ "$want" = not ] || rc=0
  check "acks: $name" "[ \"\$RC\" = $rc ]"
}
story "posted, nothing yet" not "10 ack"
story "answered yes" ready "10 ack" "12 status" "13 yes"
story "all in one second" ready "10 ack" "10 status" "10 yes"
story "answered no" not "10 ack" "13 no"
story "never answered, then accepted" ready "10 ack" "20 ack" "22 status" "23 yes"
story "never answered twice, then accepted" ready "10 ack" "15 ack" "20 ack" "22 status" "23 yes"
story "the status was set and the comment failed" not "10 ack" "12 status"
story "and the next one is accepted" ready "10 ack" "12 status" "20 ack" "22 status" "23 yes"
story "a comment without the status" not "10 ack" "13 yes"
story "refused, then accepted" ready "10 ack" "13 no" "20 ack" "22 status" "23 yes"
story "accepted, then a new round" not "10 ack" "12 status" "13 yes" "20 round"
story "and accepted again" ready "10 ack" "12 status" "13 yes" "20 round" "30 ack" "32 status" "33 yes"
story "accepted before the round, answered after it, then refused" not \
  "10 ack" "12 status" "20 round" "30 ack" "31 yes" "33 no"
story "the same with somebody else's refusal between" not \
  "10 ack" "12 status" "20 round" "25 ack other" "26 no" "30 ack" "31 yes" "33 no"
story "accepted for another head" not "10 ack" "12 status" "13 old-yes"
story "two people, one accepted and then one refused" ready "10 ack" "11 ack other" "12 status" "13 yes" "14 no"
story "two people, one refused and then one accepted" ready "10 ack other" "11 ack" "12 no" "13 status" "14 yes"
story "an answer to somebody else" not "10 ack" "11 ack triager" "12 status" "13 yes other"
story "accepted on another PR with the same head" not "10 ack" "12 status" "13 no"
blocked_round; own_ack "/agy-ack ${HEAD_SHA:0:12} false positive" "2026-12-12T10:20:00Z" OWNER doublegate refused
run 7
check "an /agy-ack the reviewer did not accept does not" '[ "$RC" = 1 ] && has "the reviewer has not accepted"'
own_ack "/agy-ack ${HEAD_SHA:0:12} again" "2026-12-12T10:30:00Z" OWNER
run 7
check "a later one that it accepted does" '[ "$RC" = 0 ] && ! has FAIL'
blocked_round; own_ack "/agy-ack ${HEAD_SHA:0:12} false positive" "2026-12-12T10:20:00Z" OWNER
printf 'collaborators/' > "$STUB_DIR/fail_path"
run 7
check "an access lookup that fails is an API failure" '[ "$RC" = 2 ] && has "an API failure is never read as ready"'

reset_fixtures
fx ic.json --arg b "$(agy_body "$HEAD_SHA" "$CLEAN_ROUND"$'\n\n### Blocking issues\n\nNone found.')" '.[1].body = $b'
run 7
check "a round with two Blocking sections is not read as clean" '[ "$RC" = 1 ] && has "2 Blocking issues sections"'

# Another PR with the same head: this PR's round reads clean, but the commit was once refused, and
# the status cannot say for which of the two.
shared_head() { reset_fixtures; fx shared.json --arg h "$HEAD_SHA" '.[1].head.sha = $h'; }
shared_head
run 7
check "a head shared with another PR passes while no review of it ever failed" '[ "$RC" = 0 ] && ! has FAIL'
shared_head; fx history.json '. + [{context: "agy-review", state: "failure", created_at: "2026-12-12T09:40:00Z"}]'
run 7
check "a shared head whose review once failed fails" \
  '[ "$RC" = 1 ] && has "FAIL: PR #8 has the same head" && has "NOT merge-ready: 1 check(s) failed"'
own_ack "/agy-ack ${HEAD_SHA:0:12} read, both are clean" "2026-12-12T10:20:00Z" OWNER
run 7
check "an /agy-ack on this PR settles a shared head" '[ "$RC" = 0 ] && ! has FAIL'
shared_head; fx history.json '. + [{context: "other", state: "failure", created_at: "2026-12-12T09:40:00Z"}]'
run 7
check "another context's failure on a shared head says nothing about the review" '[ "$RC" = 0 ]'
reset_fixtures; fx history.json '. + [{context: "agy-review", state: "failure", created_at: "2026-12-12T09:40:00Z"}]'
run 7
check "a head of this PR alone may have failed before (a re-run settled it)" '[ "$RC" = 0 ]'

# The reviewer posts success with NO comment for an empty diff. There is no round to have read and
# nothing to merge, so the PR is refused, and the message says which case it is.
reset_fixtures
fx ic.json 'map(select(.user.type != "Bot"))'
fx history.json '.[0].description = "empty diff; nothing to review"'
run 7
check "a PR with an empty diff is refused, and told so" '[ "$RC" = 1 ] && has "the reviewer found an empty diff"'

# --- 1, continued: no agy-review status at all -------------------------------------------------------
no_status() { reset_fixtures; echo '[]' > "$STUB_DIR/history.json"; }
no_status; fx ic.json 'map(select(.user.type != "Bot"))'
run 7
check "no status and no review comment fails" '[ "$RC" = 1 ] && has "FAIL: no agy-review status on" && has "and no Antigravity review comment on the PR"'
no_status
run 7
check "a round of the head whose status is missing fails" '[ "$RC" = 1 ] && has "but no agy-review status was posted"'
no_status; fx ic.json --arg b "$(agy_body "$OTHER_SHA" "$CLEAN_ROUND")" '.[1].body = $b'
run 7
check "no status and a round of another commit fails" '[ "$RC" = 1 ] && has "the head'"'"'s round has not been posted yet"'

# The legacy fallback: a comment from before the reviewer wrote the sha marker and the status.
legacy() { # $1 the reviewed-at line ('' for none), $2 the round
  no_status
  fx ic.json --arg b "$(printf '%s\n%s\n## Antigravity review\n\n%s\n' "$MARK" "$1" "$2")" '.[1].body = $b'
}
AT='<!-- agy-reviewed-at: 2026-12-12 10:00 UTC -->'
legacy "$AT" "$CLEAN_ROUND"
run --explain 7
check "a legacy round after the head commit, nothing blocking, passes" '[ "$RC" = 0 ] && has "ok:   legacy agy round"'
legacy "$AT" "$BLOCKING_ROUND"
run 7
check "a legacy round that lists a blocking issue fails" '[ "$RC" = 1 ] && has "the newest agy round lists blocking issues (blocking 1)"'
legacy "$AT" "No headings here."
run 7
check "a legacy round with no Blocking section fails" '[ "$RC" = 1 ] && has "the newest agy round lists blocking issues (missing)"'
legacy '' "$CLEAN_ROUND"
run 7
check "a legacy round with no readable time fails" '[ "$RC" = 1 ] && has "has no readable agy-reviewed-at line"'
legacy "$AT" "$CLEAN_ROUND"; fx commit.json '.commit.committer.date = "2026-12-12T10:00:30Z"'
run 7
check "a legacy round from before the head commit fails" '[ "$RC" = 1 ] && has "predates the head commit"'
legacy "$AT" "$CLEAN_ROUND"; fx commit.json '.commit.committer.date = null'
run 7
check "a head commit without a readable date is an API failure, not an old commit" \
  '[ "$RC" = 2 ] && has "an API failure is never read as ready" && ! has merge-ready'

# --- the same second is not after ------------------------------------------------------------------
reset_fixtures
fx ic.json '.[3].created_at = .[1].updated_at'
run 7
check "a reply in the final round's own second does not answer it" '[ "$RC" = 1 ] && has "has no maintainer-side reply after it"'
reset_fixtures
fx rv.json '.[0].submitted_at = "2026-12-12T10:05:00Z"'
run 7
check "a reply in a CodeRabbit review's own second does not answer it" \
  '[ "$RC" = 1 ] && has "carries findings in its body with no maintainer-side reply after it"'

# --- names this script repeats from elsewhere ---------------------------------------------------------
# The default required check is a job name, and the reviewer's login is agy-review.sh's: a rename
# there would make this script refuse everything (safe, but baffling), so it is caught here.
# shellcheck source=scripts/ci/pr-merge-ready.conf
own_settings() { ( . "$HERE/pr-merge-ready.conf"; printf '%s' "${!1}" ); }
# shellcheck disable=SC2034 # read by `check`
required_in="$(grep -lxF "    name: $(own_settings DEFAULT_CHECK)" "$HERE"/../../.github/workflows/*.yml)"
check "this repository's required check is a job of one workflow, which always runs" \
  '[ -f "$required_in" ] && ! grep -qE "^ +paths(-ignore)?:" "$required_in"'
check "the repository is the one agy-review.sh is in" \
  '[[ "$(own_settings DEFAULT_REPO)" == doublegate/RustyNES* ]] && [[ "$(own_settings EVERY_CHECK)" == [01] ]]'
check "the workflow rule 6 leaves out is the reviewer's" \
  'grep -qxF "name: Antigravity PR Review" "$HERE/../../.github/workflows/antigravity-review.yml" && grep -qF "\"Antigravity PR Review\"" "$SUT"'
# What `acks=` looks for is what agy-review.sh writes, word for word, or no ack would count again.
check "agy-review.sh sets the status that an ack is known by" \
  'grep -qF "agy_set_status \"\$head\" success \"acknowledged: " "$HERE/../agy-review.sh" && grep -qF "startswith(\"acknowledged:\")" "$SUT"'
# The reply of agy-review.sh with this fixture's names in it, against the one the cases use.
check "agy-review.sh writes the reply that an ack is known by" \
  '[ "$(sed -n "s/^ *agy_ack_reply \"\$pr\" \"\(Acknowledged: .*\)\" || true\$/\1/p" "$HERE/../agy-review.sh" | tr -d "\\\\" | sed "s/\${head}/$HEAD_SHA/; s/\${who}/doublegate/")" = "$(reset_fixtures; said_yes doublegate 2026-12-12T10:20:00Z; jq -r "last.body" "$STUB_DIR/ic.json")" ]'
check "the reviewer's login is the one agy-review.sh edits its comment as" \
  '[ "$(grep -cF ".user.login == \"github-actions[bot]\"" "$HERE/../agy-review.sh")" -ge 1 ] && grep -qF ".user.login == \"github-actions[bot]\"" "$SUT"'

# --- 2. the final round answered --------------------------------------------------------------------
reset_fixtures
fx ic.json '.[3].created_at = "2026-12-12T09:55:00Z"'
run 7
check "a reply older than the final round does not answer it" \
  '[ "$RC" = 1 ] && has "FAIL: the final agy round (posted 2026-12-12T10:00:00Z" && has "has no maintainer-side reply after it"'

reset_fixtures
fx ic.json '.[3].author_association = "NONE"'
run 7
check "a reply by a non-maintainer does not answer the round" '[ "$RC" = 1 ] && has "has no maintainer-side reply after it"'

reset_fixtures
fx pr.json '.state = "MERGED" | .mergedAt = "2026-12-12T10:02:00Z"'
run 7
check "a merged PR: a reply after the merge did not inform it" \
  '[ "$RC" = 1 ] && has "note: PR #7 is MERGED" && has "has no maintainer-side reply after it"'

# A merged PR is judged at its merge: what was posted later did not inform it.
merged() { reset_fixtures; fx pr.json '.state = "MERGED" | .mergedAt = "2026-12-12T10:06:00Z"'; }
merged; fx pr.json '.statusCheckRollup[0].completedAt = "2026-12-12T10:05:30Z"'
run 7
check "a merged PR that was ready reads as ready" '[ "$RC" = 0 ] && ! has FAIL'
merged; fx history.json '[{context: "agy-review", state: "success", description: "late", created_at: "2026-12-12T11:00:00Z"},
  {context: "agy-review", state: "failure", description: "1 blocking issue", created_at: "2026-12-12T10:00:01Z"}]'
run 7
check "a review status set after the merge does not count" '[ "$RC" = 1 ] && has "FAIL: agy-review is failure on"'
# The same for a commit status, which has no completedAt, and for a check whose times are blank.
merged; fx pr.json '.statusCheckRollup[0] = {__typename: "StatusContext", context: "CI success", state: "SUCCESS", startedAt: "2026-12-12T10:30:00Z"}'
run 7
check "a required commit status from after the merge does not count" '[ "$RC" = 1 ] && has "NOT FINISHED BEFORE THE MERGE"'
merged; fx pr.json '.statusCheckRollup[0] = {context: "CI success", state: "SUCCESS", createdAt: "2026-12-12T10:05:00Z"}'
run 7
check "one from before it does" '[ "$RC" = 0 ]'
merged; fx pr.json '.statusCheckRollup[0] += {completedAt: "", startedAt: "2026-12-12T10:01:00Z"}'
run 7
check "a job that began before the merge has not ended before it" '[ "$RC" = 1 ] && has "WITHOUT A TIME"'
merged; fx pr.json '.statusCheckRollup[0] |= del(.completedAt)'
run 7
check "a check without a time is not known to be from before the merge" '[ "$RC" = 1 ] && has "WITHOUT A TIME"'
merged; fx pr.json '.statusCheckRollup[0].completedAt = "2026-12-12T10:30:00Z"'
run 7
check "a check that finished after the merge does not count" '[ "$RC" = 1 ] && has "is NOT FINISHED BEFORE THE MERGE"'

# --- 3. unresolved review threads ----------------------------------------------------------------------
reset_fixtures
fx threads.json '. + [{isResolved: false, path: "src/b.rs", comments: {nodes: [{author: {login: "cursor"}, url: "u2"}]}}]'
run 7
check "an unresolved thread fails, and is listed" \
  '[ "$RC" = 1 ] && has "FAIL: 1 unresolved review thread(s)" && has "src/b.rs (cursor) u2"'

# --- 4. CodeRabbit review bodies ----------------------------------------------------------------------
reset_fixtures
fx rv.json '.[0].submitted_at = "2026-12-12T10:10:00Z"'
run 7
check "a CodeRabbit body with findings and no later reply fails" \
  '[ "$RC" = 1 ] && has "FAIL: CodeRabbit review https://example.invalid/review/1 (2026-12-12T10:10:00Z) carries findings"'

reset_fixtures
fx rv.json '.[0].submitted_at = "2026-12-12T10:10:00Z" | .[0].body = "Actionable comments posted: 0"'
run 7
check "a CodeRabbit body without findings needs no reply" '[ "$RC" = 0 ]'

# --- 5. required checks ------------------------------------------------------------------------------
reset_fixtures
fx pr.json '.statusCheckRollup[0] = {name: "CI success", status: "IN_PROGRESS", conclusion: ""}'
run 7
check "a running CI success is not SUCCESS" '[ "$RC" = 1 ] && has "FAIL: required check '"'"'CI success'"'"' is IN_PROGRESS"'

reset_fixtures
fx pr.json '.statusCheckRollup = [{name: "build (ubuntu)", status: "COMPLETED", conclusion: "SUCCESS"}]'
run 7
check "the default required check is CI success" '[ "$RC" = 1 ] && has "FAIL: required check '"'"'CI success'"'"' is MISSING"'
run --required-check "build (ubuntu)" 7
check "--required-check replaces the default" '[ "$RC" = 0 ] && ! has FAIL'
run --required-check "build (ubuntu)" --required-check "lint" 7
check "every --required-check must pass" \
  '[ "$RC" = 1 ] && has "FAIL: required check '"'"'lint'"'"' is MISSING" && ! has "'"'"'build (ubuntu)'"'"' is"'

reset_fixtures
fx pr.json '.statusCheckRollup[1].conclusion = "FAILURE"'
run --required-check "build (ubuntu)" 7
check "a failed --required-check fails" '[ "$RC" = 1 ] && has "FAIL: required check '"'"'build (ubuntu)'"'"' is FAILURE"'

reset_fixtures
run --required-check "" 7
check "an empty --required-check is a usage error" '[ "$RC" = 2 ] && has "usage:"'

reset_fixtures
run --required-check
check "--required-check with no argument at all is a usage error" '[ "$RC" = 2 ] && has "usage:"'
run --required-check 7
check "--required-check that eats the PR number leaves a usage error" '[ "$RC" = 2 ] && has "usage:"'
run --required-check --explain 7
check "a flag is not taken as a check name" '[ "$RC" = 2 ] && has "usage:"'
run --explain --required-check "CI success" --required-check "CI success" 7
check "a repeated --required-check is evaluated once" \
  '[ "$RC" = 0 ] && [ "$(grep -cF "required check '"'"'CI success'"'"' is SUCCESS" <<< "$OUT")" = 1 ]'
# Names that contain spaces, or are words of another name, are all distinct checks.
run --required-check "CI success" --required-check "CI" --required-check "build (ubuntu)" --required-check "build" 7
check "a check name inside another is still required" \
  '[ "$RC" = 1 ] && has "FAIL: required check '"'"'CI'"'"' is MISSING" && has "FAIL: required check '"'"'build'"'"' is MISSING" && has "NOT merge-ready: 2 check(s) failed"'
run --required-check "build" --required-check "lint" --required-check "build lint" 7
check "a name spanning two others is still required" \
  '[ "$RC" = 1 ] && has "FAIL: required check '"'"'build lint'"'"' is MISSING"'
fx pr.json '.statusCheckRollup[0] = {context: "CI success", state: "SUCCESS"}'
run 7
check "a commit-status (StatusContext) CI success counts" '[ "$RC" = 0 ]'
fx pr.json '.statusCheckRollup[0] = {context: "CI success", state: "PENDING"}'
run 7
check "a pending StatusContext fails" '[ "$RC" = 1 ] && has "FAIL: required check '"'"'CI success'"'"' is PENDING"'

# Identity: a later comment that starts with the agy marker but comes from another bot (or a
# human pasting one) is not the reviewer's round and must not stand in for it.
reset_fixtures
fx ic.json --arg b "$(agy_body "0000000000000000000000000000000000000000" 'No blocking issues.')" \
  '. + [{user: {login: "coderabbitai[bot]", type: "Bot"}, author_association: "NONE", body: $b,
         created_at: "2026-12-12T23:00:00Z", updated_at: "2026-12-12T23:00:00Z"}]'
run 7
check "a marker-carrying comment from another bot is ignored" '[ "$RC" = 0 ] && ! has "reviewed 000000000000"'
reset_fixtures
fx ic.json --arg b "$(agy_body "0000000000000000000000000000000000000000" 'No blocking issues.')" \
  '. + [{user: {login: "doublegate", type: "User"}, author_association: "OWNER", body: $b,
         created_at: "2026-12-12T23:30:00Z", updated_at: "2026-12-12T23:30:00Z"}]'
run 7
check "a marker-carrying comment pasted by the owner is ignored" '[ "$RC" = 0 ] && ! has "reviewed 000000000000"'
# Fail-closed direction: the real round reviewed an OLD commit, and another bot posts a later copy
# naming the HEAD with no blocking issues. The copy must not make the PR merge-ready.
reset_fixtures
fx ic.json --arg b "$(agy_body "1111111111111111111111111111111111111111" 'No blocking issues.')" \
  'map(if .user.login == "github-actions[bot]" then .body = $b else . end)'
fx ic.json --arg b "$(agy_body "$HEAD_SHA" 'No blocking issues.')" \
  '. + [{user: {login: "coderabbitai[bot]", type: "Bot"}, author_association: "NONE", body: $b,
         created_at: "2026-12-12T23:00:00Z", updated_at: "2026-12-12T23:00:00Z"}]'
run 7
check "a spoofed later copy naming the head cannot stand in for a stale round" '[ "$RC" = 1 ] && has "reviewed 111111111111"'

# An inline review reply (pulls/N/comments) answers a round as a comment does.
reset_fixtures
fx ic.json '.[3].created_at = "2026-12-12T09:55:00Z"'
fx rc.json '[{user: {login: "doublegate", type: "User"}, author_association: "OWNER", body: "Fixed.",
              created_at: "2026-12-12T10:07:00Z", path: "src/a.rs"}]'
run 7
check "an inline review reply after the round answers it" '[ "$RC" = 0 ]'

reset_fixtures
run --explain 7
check "--explain lists each passed check" \
  '[ "$RC" = 0 ] && [ "$(grep -c "^ok: " <<< "$OUT")" -ge 5 ]'
run --help
check "--help prints the header through the requirements line" \
  '[ "$RC" = 0 ] && has "pr-merge-ready.sh -- refuse to call a PR merge-ready" && has "Requires bash, gh" && ! has "set -euo pipefail"'

reset_fixtures
fx pr.json '.mergeable = "CONFLICTING"'
run 7
check "a conflicting PR fails" '[ "$RC" = 1 ] && has "FAIL: PR mergeable state is CONFLICTING"'

# --- -R, usage and API failures ------------------------------------------------------------------
reset_fixtures
run -R other-owner/other.repo --required-check "build (ubuntu)" 7
check "-R reads the named repository, with its own required check" \
  '[ "$RC" = 0 ] && has "merge-ready: PR other-owner/other.repo#7" && ! grep -q "doublegate" "$STUB_DIR/calls.log" && ! grep -q "RustyNES" "$STUB_DIR/calls.log" && grep -qF "name=other.repo" "$STUB_DIR/calls.log" && grep -qF "repos/other-owner/other.repo/issues/7/comments?per_page=100" "$STUB_DIR/calls.log" && grep -qF "owner=other-owner" "$STUB_DIR/calls.log" && grep -qF -- "-R other-owner/other.repo" "$STUB_DIR/calls.log"'

reset_fixtures
run -R "../x" 7
check "a malformed -R is refused" '[ "$RC" = 2 ] && has "invalid repo"'
run 7x
check "a non-numeric PR is a usage error" '[ "$RC" = 2 ] && has "usage:"'

reset_fixtures
touch "$STUB_DIR/fail"
run 7
check "an API failure exits 2 and is never read as ready" '[ "$RC" = 2 ] && has "an API failure is never read as ready" && ! has merge-ready'

# A failure inside list() (gh api ... | jq -s) must not become an empty list: that is pipefail.
for ep in issues/7/comments pulls/7/comments pulls/7/reviews; do
  reset_fixtures
  printf '%s' "$ep" > "$STUB_DIR/fail_path"
  run 7
  check "a failed $ep list exits 2, not an empty list" '[ "$RC" = 2 ] && has "an API failure is never read as ready" && ! has merge-ready'
done

# Rule 6, where the settings ask for it: every check that RAN must be green.
reset_fixtures
fx pr.json '.statusCheckRollup[1] = {name: "testbench", status: "COMPLETED", conclusion: "FAILURE"}'
run 7
check "without the setting only the required checks count" '[ "$RC" = 0 ]'
settings 1
fx pr.json '.statusCheckRollup[1] = {name: "testbench", status: "COMPLETED", conclusion: "FAILURE"}'
run 7
check "a failed check that is not required still blocks" '[ "$RC" = 1 ] && has "FAIL: a check that ran is not green: testbench is FAILURE"'
fx pr.json '.statusCheckRollup[1] = {name: "testbench", status: "IN_PROGRESS", conclusion: ""}'
run 7
check "a running check that is not required still blocks" '[ "$RC" = 1 ] && has "testbench is IN_PROGRESS"'
fx pr.json '.statusCheckRollup[1] = {name: "markdownlint", status: "COMPLETED", conclusion: "SKIPPED"}'
run 7
check "a skipped check does not block" '[ "$RC" = 0 ]'
fx pr.json '.statusCheckRollup[1] = {name: "CodeRabbit", status: "IN_PROGRESS", conclusion: ""}'
run 7
check "CodeRabbit never resolving does not block" '[ "$RC" = 0 ]'
fx pr.json '.statusCheckRollup[1] = {context: "Socket Security", state: "FAILURE"}'
run 7
check "a failed commit status that is not required still blocks" '[ "$RC" = 1 ] && has "Socket Security is FAILURE"'
fx pr.json '.statusCheckRollup[1] = {name: "review", workflowName: "Antigravity PR Review", status: "COMPLETED", conclusion: "FAILURE"}'
run 7
check "a failed reviewer job recovered by /agy-review does not block (rule 1 owns it)" '[ "$RC" = 0 ]'
fx pr.json '.statusCheckRollup[1] = {name: "review", workflowName: "Some Other Workflow", status: "COMPLETED", conclusion: "FAILURE"}'
run 7
check "a failed job named review in another workflow still blocks" '[ "$RC" = 1 ] && has "review is FAILURE"'
merged
fx pr.json '.statusCheckRollup += [{context: "agy-review", state: "FAILURE", startedAt: "2026-12-12T11:00:00Z"}]'
run 7
check "a review status from after the merge is rule 1's to judge" '[ "$RC" = 0 ] && ! has FAIL'
merged
fx pr.json '.statusCheckRollup[1] = {name: "testbench", status: "COMPLETED", conclusion: "SUCCESS", completedAt: "2026-12-12T11:00:00Z"}'
run 7
check "a check that ran green after the merge says nothing about it" '[ "$RC" = 1 ] && has "testbench is NOT FINISHED BEFORE THE MERGE"'
merged
fx pr.json '.statusCheckRollup[1] = {name: "testbench", status: "COMPLETED", conclusion: "SKIPPED", completedAt: "0001-01-01T00:00:00Z"}'
run 7
check "a skipped check without a time does not fail a merged PR" '[ "$RC" = 0 ] && ! has FAIL'
merged
fx pr.json '.statusCheckRollup[1] = {name: "testbench", status: "COMPLETED", conclusion: "SKIPPED", startedAt: "2026-12-12T11:00:00Z", completedAt: null}'
run 7
check "a check skipped after the merge says nothing about it, though it has no end" '[ "$RC" = 1 ] && has "testbench is NOT FINISHED BEFORE THE MERGE"'
merged
fx pr.json '.statusCheckRollup[1] = {name: "testbench", status: "COMPLETED", conclusion: "NEUTRAL", completedAt: null}'
run 7
check "a neutral check ran, so without a time it is not known to be from before" '[ "$RC" = 1 ] && has "testbench is WITHOUT A TIME"'
settings 0
reset_fixtures

echo "pr-merge-ready selftest: ${pass} passed, ${failn} failed"
[ "$failn" -eq 0 ]
