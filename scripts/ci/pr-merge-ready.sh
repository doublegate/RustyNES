#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# pr-merge-ready.sh -- refuse to call a PR merge-ready until every review bot's LAST word has
# been read and answered, and the required gates are green.
#
#   bash scripts/ci/pr-merge-ready.sh [-R owner/repo] [--required-check NAME]... [--explain] <pr-number>
#
# Exits 0 only when ALL of these hold; otherwise prints one `FAIL:` line per failed check and
# exits 1 (2 for a usage error or an API failure, which is never read as "ready"):
#
#   1. agy-review. The PR head sha has the `agy-review` commit status `success` (posted by the
#      Antigravity reviewer, or set by a maintainer's `/agy-ack <sha> <reason>`). For a PR whose
#      reviewer predates the status, the fallback is the review comment: its newest round must
#      be no older than the head commit's committer date and list no blocking items.
#      The status belongs to the COMMIT, not to the PR, so another PR with the same head can have
#      turned it green. This PR's own newest round must therefore be clean too, or carry an
#      `/agy-ack <sha> <reason>` written on this PR after it; and when another PR has the same
#      head and any review of it ever failed, only such an ack settles it. An ack counts when
#      its author has WRITE access (the association GitHub shows is a label: someone with the
#      Triage role reads COLLABORATOR) and the reviewer's own handler accepted it on this PR:
#      the commit has an "acknowledged: ..." status from after it, and the PR the handler's
#      "Acknowledged" to that person from after that. See the table at `acks=` below.
#   2. agy answered. A maintainer-side comment, review or review reply exists AFTER the final
#      agy round was posted (the review comment's last edit; the same second is not after). This
#      is the rule agents broke: they answered round N, pushed, and merged without reading round
#      N+1.
#   3. Zero unresolved review threads (GraphQL reviewThreads).
#   4. Every CodeRabbit review whose BODY carries findings outside the threads ("Outside diff
#      comments", "Outside the diff (N)", "Additional findings (N)", "Minor comments") has a
#      maintainer-side comment or reply created after it. Those findings never become threads,
#      so check 3 cannot see them.
#   5. Every required check is SUCCESS, and the PR is MERGEABLE. The required checks default to
#      the one pr-merge-ready.conf names; `--required-check NAME` (repeatable) replaces that list,
#      for a repository given with `-R` whose branch protection names other checks.
#   6. Where pr-merge-ready.conf says EVERY_CHECK=1: no check that RAN failed, and none is still
#      running. A repository needs this if no required check stands for all of them, because jobs
#      with a `paths` filter cannot be required by name (they would read MISSING). The reviewer's
#      own job and its status are exempt: rule 1 judges them. So is CodeRabbit's, which may never
#      resolve and blocks nothing.
#
# This script and its self-test are the same files in RustyNES and RustyNES_MiSTer. What differs
# is in pr-merge-ready.conf.
#
# "Maintainer-side" means a non-bot author whose association is OWNER, MEMBER or COLLABORATOR.
# A merged or closed PR is evaluated the same way (mergeability is then not applicable), which
# answers "would this have been merge-ready", the question an audit asks. Nothing dated after the
# merge counts then: no reply, no review status and no check. (GitHub does not say when a thread
# was resolved, so rule 3 is as of now.)
#
# Why (v3.7.4): the reviewer's CI job is green whatever it finds and edits one comment in place,
# so a green PR said nothing about whether the final round was read. 17 merged PRs (#695-#714)
# had an unanswered final round, two with blocking items. Run this before every merge.
#
# Requires bash, gh (authenticated, by someone with push access: GitHub tells nobody else who may
# write, and rule 1 asks) and jq. Read-only: it never writes to GitHub.
# Self-test (offline, `gh` replaced by a fixture stub): bash scripts/ci/pr-merge-ready-selftest.sh
set -euo pipefail
# Every verdict here compares ISO-8601 timestamps as strings (`sort`, awk `>=`, `[[ < ]]`), which
# is only chronological under byte order. A UTF-8 locale's collation is not byte order, so pin it.
export LC_ALL=C

# shellcheck source=scripts/ci/pr-merge-ready.conf
. "${PR_MERGE_READY_CONF:-$(dirname -- "${BASH_SOURCE[0]}")/pr-merge-ready.conf}"
: "${DEFAULT_REPO:?in pr-merge-ready.conf}" "${DEFAULT_CHECK:?in pr-merge-ready.conf}" "${EVERY_CHECK:?in pr-merge-ready.conf}"
REPO="$DEFAULT_REPO"
EXPLAIN=0
PR=""
REQUIRED_CHECKS=()
usage() { echo "usage: $0 [-R owner/repo] [--required-check NAME]... [--explain] <pr-number>" >&2; exit 2; }
while [ $# -gt 0 ]; do
  case "$1" in
    -R|--repo) [ $# -ge 2 ] || usage; REPO="$2"; shift 2 ;;
    # A check name never starts with `-`: `--required-check --explain 7` is a usage error, not a
    # check called "--explain". A repeated name is kept once, compared EXACTLY: check names
    # contain spaces ("CI success"), so a space-joined substring test would drop "CI" after it.
    --required-check)
      [ $# -ge 2 ] && [ -n "$2" ] && [[ $2 != -* ]] || usage
      dup=0
      if [ "${#REQUIRED_CHECKS[@]}" -gt 0 ]; then
        for existing in "${REQUIRED_CHECKS[@]}"; do [ "$existing" != "$2" ] || dup=1; done
      fi
      [ "$dup" = 1 ] || REQUIRED_CHECKS+=("$2")
      shift 2 ;;
    --explain) EXPLAIN=1; shift ;;
    # The header comment, through the line before `set -euo pipefail`, is the help text.
    -h|--help) sed -n '3,/^set -euo pipefail$/p' "$0" | sed '$d'; exit 0 ;;
    -*) usage ;;
    *) [ -z "$PR" ] || usage; PR="$1"; shift ;;
  esac
done
case "$PR" in ''|*[!0-9]*) usage ;; esac
# `${#arr[@]}`, not `"${arr[@]}"`: expanding an empty array under `set -u` errors on bash < 4.4.
[ "${#REQUIRED_CHECKS[@]}" -gt 0 ] || REQUIRED_CHECKS=("$DEFAULT_CHECK")
[[ $REPO =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] && [[ ! $REPO =~ (^|/)\.\.?(/|$) ]] \
  || { echo "invalid repo '$REPO'" >&2; exit 2; }

# The reviewer's own comment-format helpers (marker prefixes, the newest-round split, the
# Blocking-section parser), sourced rather than re-implemented so the two cannot drift.
HERE="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
BODY_LIB="$HERE/../_agy_comment_body.sh"
[ -f "$BODY_LIB" ] || { echo "missing $BODY_LIB" >&2; exit 2; }
# shellcheck source=scripts/_agy_comment_body.sh
. "$BODY_LIB"
AGY_MARKER='<!-- antigravity-pr-review -->'

# Scratch files: the comment and review lists can be far larger than one argv value allows.
TMP="$(mktemp -d)"
trap 'rm -rf -- "${TMP:?}"' EXIT

fails=0
fail() { echo "FAIL: $*"; fails=$((fails + 1)); }
ok() { [ "$EXPLAIN" = 1 ] && echo "ok:   $*"; return 0; }
note() { [ "$EXPLAIN" = 1 ] && echo "      $*"; return 0; }
api_die() { echo "error: $* (an API failure is never read as ready)" >&2; exit 2; }
# All paginated REST lists, merged into one array. `per_page=100` (the REST maximum) rather than
# the default 30: a long review history is a handful of requests instead of many, which keeps the
# check inside the rate limit and shrinks the window in which a page can shift under a new comment.
list() {
  local sep='?'
  [[ $1 == *\?* ]] && sep='&'
  gh api "${1}${sep}per_page=100" --paginate 2>"$TMP/err" | jq -s 'add // []'
}

# gh's stderr is kept out of the report (it prints usage hints there) unless the call fails.
pr_json="$(gh pr view "$PR" -R "$REPO" --json number,state,mergedAt,headRefOid,mergeable,statusCheckRollup 2>"$TMP/err")" \
  || api_die "gh pr view $PR failed: $(head -c 300 "$TMP/err")"
head="$(jq -r '.headRefOid' <<< "$pr_json")"
state="$(jq -r '.state' <<< "$pr_json")"
[[ $head =~ ^[0-9a-f]{40}$ ]] || api_die "PR #$PR head '$head' is not a sha"
[ "$EXPLAIN" = 1 ] && echo "PR ${REPO}#${PR}: state ${state}, head ${head}"
if [ "$state" != OPEN ]; then
  echo "note: PR #$PR is ${state}$(jq -r 'if .mergedAt then " (merged " + .mergedAt + ")" else "" end' <<< "$pr_json"); reporting whether it would have been merge-ready at its final head"
fi

list "repos/${REPO}/issues/${PR}/comments" > "$TMP/ic.json" || api_die "listing comments failed: $(head -c 300 "$TMP/err")"
list "repos/${REPO}/pulls/${PR}/comments" > "$TMP/rc.json" || api_die "listing review comments failed: $(head -c 300 "$TMP/err")"
list "repos/${REPO}/pulls/${PR}/reviews" > "$TMP/rv.json" || api_die "listing reviews failed: $(head -c 300 "$TMP/err")"

# Every maintainer-side activity time (comments, review replies, submitted reviews), sorted. For a
# merged PR only activity up to the merge counts: a reply written afterwards (an audit's follow-up)
# did not inform the merge.
cutoff="$(jq -r '.mergedAt // "9999"' <<< "$pr_json")"
maint_times="$(jq -rn --arg cut "$cutoff" --slurpfile ic "$TMP/ic.json" --slurpfile rc "$TMP/rc.json" --slurpfile rv "$TMP/rv.json" '
  def maint: (.user.type != "Bot") and ((.author_association // "") | IN("OWNER","MEMBER","COLLABORATOR"))
             and (((.body // "") | startswith("<!-- antigravity-pr-review -->")) | not);
  ([$ic[0][], $rc[0][] | select(maint) | .created_at] + [$rv[0][] | select(maint) | .submitted_at // empty])
  | map(select(. <= $cut)) | sort | .[]')"
last_maint="$(tail -n 1 <<< "$maint_times")"
# The earliest maintainer-side time strictly after $1, or nothing. Strictly: GitHub's times are
# whole seconds, so a reply stamped in a round's own second may have been written before it.
maint_after() { awk -v t="$1" '$0 > t { print; exit }' <<< "$maint_times"; }

# --- 1. agy-review -------------------------------------------------------------
# From the full list, newest first, and not from the combined status: that is the state of today,
# and a merged PR is judged at its merge.
list "repos/${REPO}/commits/${head}/statuses" \
  | jq --arg cut "$cutoff" '[.[] | select(.context == "agy-review" and .created_at <= $cut)]' > "$TMP/st.json" \
  || api_die "listing the statuses of ${head} failed: $(head -c 300 "$TMP/err")"
status="$(jq 'first // {}' "$TMP/st.json")"
st_state="$(jq -r '.state // ""' <<< "$status")"
st_desc="$(jq -r '.description // ""' <<< "$status")"

# The review comment: its body STARTS with the marker; take the most recently edited, which holds
# the final round. (Its own creation is excluded from maintainer activity above.)
# Only the reviewer's own comment: the identity agy-review.sh's SELECT_OURS_JQ pins. The marker
# is an HTML comment that any bot quoting or summarizing the PR carries along, so "any Bot, or the
# OWNER" let another app's (or a pasted) copy stand in for the newest round.
agy_comment="$(jq --arg m "$AGY_MARKER" '[.[] | select((.body // "") | startswith($m))
                  | select(.user.type == "Bot" and .user.login == "github-actions[bot]")]
                  | sort_by(.updated_at) | last // {}' "$TMP/ic.json")"
agy_body="$(jq -r '.body // ""' <<< "$agy_comment")"
agy_posted="$(jq -r '.updated_at // ""' <<< "$agy_comment")"
round="" r_sha="" r_at=""
if [ -n "$agy_body" ]; then
  round="$(agy_body_head "$AGY_MARKER" <<< "$agy_body")"
  r_sha="$(agy_body_reviewed_sha <<< "$agy_body")"
  r_at="$(agy_body_header_value "$AGY_REVIEWED_AT_PREFIX" <<< "$agy_body")"
  note "agy comment: newest round reviewed-at '${r_at:-?}', reviewed-sha '${r_sha:-<none: older reviewer>}', last posted ${agy_posted}"
fi

# Does $1 hold write access? 0 yes, 1 no; an outage ends the script. The same question, and the
# same answers, as agy-review.sh's `agy_has_write_access`.
has_write_access() {
  local perm
  if ! perm="$(gh api "repos/${REPO}/collaborators/$(jq -rn --arg v "$1" '$v|@uri')/permission" \
                 --jq '.permission // empty' 2>"$TMP/err")"; then
    grep -q 'HTTP 404' "$TMP/err" || api_die "reading the access of ${1} failed: $(head -c 300 "$TMP/err")"
    return 1
  fi
  [[ $perm == admin || $perm == maintain || $perm == write ]]
}

# When `/agy-ack <this head> <reason>` was ACCEPTED on THIS PR after its newest round, or nothing.
# agy-review.sh's `agy_ack_parse` reads the same first line; an ack it would refuse for a missing
# reason or another commit is not one here either. It refuses for more than that, so what it DID is
# read, not guessed: for an ack it accepts it posts the status "acknowledged: <reason>" on the
# commit, and then the comment "Acknowledged: ... on `<head>` (by `<login>`)" on the PR.
#
# So an ack A of person P is accepted if there are such a status S and such a comment C for P with
# A <= S <= C (whole seconds). Neither alone will do: S does not say which PR or whose ack it was,
# and C may answer an earlier one. No reply has to be matched to its ack:
#
#   what happened                                             A <= S <= C        so
#   posted, nothing yet                                       no S, no C         no
#   answered "Acknowledged"                                   yes                yes
#   answered "Not acknowledged"                               no S, no C         no
#   never answered, then another by P, accepted               S and C of the 2nd yes, for both
#   the status was set and the comment failed                 no C               no; the next one yes
#   refused, then accepted                                    S and C of the 2nd yes
#   accepted, then a new round of the same head               A before the round not looked at
#   accepted before the round, answered after it; then
#     a second one that is refused                            S before the 2nd   no
#   accepted, then a new head                                 S is on the old commit  no
#   two people, one accepted and one refused, in any order    C names its person each their own
#   accepted on another PR with the same head                 no C here          no
#
# "For both": the person's word on this head after this round was accepted, which is all rule 1
# asks. Prints "<time> <login> yes|no" for each ack.
acks="$(jq -r --arg head "$head" --arg posted "$agy_posted" --arg cut "$cutoff" --slurpfile st "$TMP/st.json" '
  def line: (.body // "") | split("\n")[0] | sub("\r$"; "");
  [$st[0][] | select(.state == "success" and ((.description // "") | startswith("acknowledged:"))) | .created_at] as $set
  | [.[] | select(.user.type == "Bot" and .user.login == "github-actions[bot]" and .created_at <= $cut)
         | . as $c | line
         | capture("^Acknowledged: `agy-review` is now `success` on `(?<on>[0-9a-f]+)` [(]by `(?<by>[^`]+)`[)]")? // empty
         | select(.on == $head) | {by, at: $c.created_at}] as $said
  | [.[] | select(.user.type != "Bot" and ((.author_association // "") | IN("OWNER","MEMBER","COLLABORATOR")))
         | select($posted != "" and .created_at > $posted and .created_at <= $cut)
         | {at: .created_at, who: .user.login,
            sha: ((line | capture("^/agy-ack[ \t]+(?<sha>[0-9a-fA-F]{7,40})[ \t]+[^ \t]")? // empty).sha | ascii_downcase)}
         | select(.sha as $sha | $head | startswith($sha))]
  | sort_by(.at)[] | . as $a
  | any($set[]; . as $s | $s >= $a.at and any($said[]; .by == $a.who and .at >= $s))
  | "\($a.at) \($a.who) \(if . then "yes" else "no" end)"' "$TMP/ic.json")" || api_die "reading the /agy-ack comments failed"
own_ack_at="" ack_refused=""
while read -r at who accepted; do
  [ -n "$at" ] || continue
  if ! has_write_access "$who"; then
    ack_refused="the /agy-ack at ${at} is by someone without write access"
  elif [ "$accepted" != yes ]; then
    ack_refused="the reviewer has not accepted the /agy-ack at ${at}"
  else
    own_ack_at="$at"
  fi
done <<< "$acks"

# The other PRs, open or closed, whose head is this very commit ("#8, #9"), or nothing.
shared_with="$(list "repos/${REPO}/commits/${head}/pulls" \
  | jq -r --arg head "$head" --argjson pr "$PR" \
      '[.[] | select(.head.sha == $head and .number != $pr) | "#\(.number)"] | unique | join(", ")')" \
  || api_die "listing the PRs of ${head} failed: $(head -c 300 "$TMP/err")"

# Rule 1 for a success status whose round names this head: is it THIS PR's success?
check_own_round() {
  local verdict sections past
  if [ -n "$own_ack_at" ]; then
    ok "agy-review is success on ${head:0:12} (${st_desc}); acknowledged on this PR at ${own_ack_at}"
    return 0
  fi
  [ -z "$ack_refused" ] || note "not counted: ${ack_refused}"
  verdict="$(agy_blocking_verdict <<< "$round")"
  sections="$(agy_blocking_section_count <<< "$round")"
  if [ "$verdict" != none ]; then
    fail "agy-review is success on ${head:0:12}, but this PR's newest agy round lists blocking issues (${verdict}) and has no /agy-ack on this PR after it${ack_refused:+ (${ack_refused})}${shared_with:+; the same commit is the head of PR ${shared_with}}"
    return 0
  fi
  if [ "$sections" != 1 ]; then
    fail "agy-review is success on ${head:0:12}, but this PR's newest agy round has ${sections} Blocking issues sections, not one, and no /agy-ack on this PR after it"
    return 0
  fi
  if [ -n "$shared_with" ]; then
    past="$(jq '[.[] | select(.state == "failure" or .state == "error")] | length' "$TMP/st.json")"
    if [ "$past" -gt 0 ]; then
      fail "PR ${shared_with} has the same head ${head:0:12}, and a review of that commit failed before the success: the status cannot say for which PR. Read both rounds, then /agy-ack ${head:0:12} <reason> on this PR"
      return 0
    fi
  fi
  ok "agy-review is success on ${head:0:12} (${st_desc})"
}

if [ -n "$st_state" ]; then
  # A commit status is keyed by (repository, sha, context), not by PR: a success set while the same
  # commit sat on another PR (or before a reopen) must not vouch for THIS PR's review. So the PR's
  # own review comment must exist and, where it names a sha, name this head.
  if [ "$st_state" = success ] && [ -z "$agy_body" ] && [[ $st_desc == "empty diff"* ]]; then
    # agy-review.sh posts this success without a comment, so that an empty PR is not left pending.
    # There is no round to have read and nothing to merge: close the PR, or push what is missing.
    fail "the reviewer found an empty diff on ${head:0:12} and posted no review: there is nothing to merge"
  elif [ "$st_state" = success ] && [ -z "$agy_body" ]; then
    fail "agy-review is success on ${head:0:12}, but this PR has no Antigravity review comment"
  elif [ "$st_state" = success ] && [ "$r_sha" != "$head" ]; then
    # The status and the sha marker were introduced together (#720), so a review of this head on
    # this PR always carries the marker; a missing one is not evidence and fails (re-run /agy-review).
    fail "agy-review is success on ${head:0:12}, but this PR's newest agy round reviewed ${r_sha:-<no agy-reviewed-sha marker>}"
  elif [ "$st_state" = success ]; then
    check_own_round
  else
    fail "agy-review is ${st_state} on ${head:0:12}: ${st_desc}"
  fi
elif [ -z "$agy_body" ]; then
  fail "no agy-review status on ${head:0:12} and no Antigravity review comment on the PR"
elif [ -n "$r_sha" ]; then
  if [ "$r_sha" = "$head" ]; then
    fail "the newest agy round reviewed ${head:0:12} but no agy-review status was posted (statuses permission?)"
  else
    fail "the newest agy round reviewed ${r_sha:0:12}, not the head ${head:0:12}: the head's round has not been posted yet"
  fi
else
  # Legacy fallback: a reviewer that predates the status and the sha marker.
  head_date="$(gh api "repos/${REPO}/commits/${head}" --jq '.commit.committer.date')" \
    || api_die "reading head commit ${head} failed"
  # Compared as a string below: an empty or malformed date would decide the comparison by accident.
  [[ $head_date =~ ^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z$ ]] \
    || api_die "head commit ${head} has no readable committer date ('${head_date}')"
  r_iso=""
  if [[ $r_at =~ ^([0-9]{4}-[0-9]{2}-[0-9]{2})\ ([0-9]{2}:[0-9]{2})\ UTC$ ]]; then
    # Minute resolution: the round's EARLIEST second, so a commit later in the same minute fails.
    r_iso="${BASH_REMATCH[1]}T${BASH_REMATCH[2]}:00Z"
  fi
  verdict="$(agy_blocking_verdict <<< "$round")"
  note "legacy agy comment (no sha marker): round ${r_iso:-?} vs head committed ${head_date}; blocking: ${verdict}"
  if [ -z "$r_iso" ]; then
    fail "the agy comment has no readable agy-reviewed-at line and no agy-review status"
  elif [[ $r_iso < $head_date ]]; then
    fail "the newest agy round (${r_at}) predates the head commit (${head_date}): stale, the head's round has not been posted"
  elif [ "$verdict" != none ]; then
    fail "the newest agy round lists blocking issues (${verdict}) and this reviewer cannot be /agy-ack'ed"
  else
    ok "legacy agy round (${r_at}) postdates the head commit and lists no blocking issues"
  fi
fi

# --- 2. agy answered ---------------------------------------------------------------
if [ -n "$agy_posted" ]; then
  answer="$(maint_after "$agy_posted")"
  if [ -n "$answer" ]; then
    ok "the final agy round (posted ${agy_posted}) has a maintainer-side reply at ${answer}"
  else
    fail "the final agy round (posted ${agy_posted}${r_at:+, reviewed-at ${r_at}}) has no maintainer-side reply after it; last maintainer activity ${last_maint:-never}"
  fi
else
  # Never skipped silently: with no review comment there is no final round to have answered.
  fail "no Antigravity review comment on this PR, so no final round has been answered"
fi

# --- 3. unresolved review threads ------------------------------------------------------
owner="${REPO%%/*}" name="${REPO#*/}"
# shellcheck disable=SC2016  # GraphQL variables, not shell
threads="$(gh api graphql --paginate -f owner="$owner" -f name="$name" -F number="$PR" -f query='
  query($owner: String!, $name: String!, $number: Int!, $endCursor: String) {
    repository(owner: $owner, name: $name) { pullRequest(number: $number) {
      reviewThreads(first: 100, after: $endCursor) {
        pageInfo { hasNextPage endCursor }
        nodes { isResolved path comments(first: 1) { nodes { author { login } url } } }
      } } } }' | jq -s '[.[].data.repository.pullRequest.reviewThreads.nodes[]]')" \
  || api_die "the reviewThreads query failed"
unresolved="$(jq '[.[] | select(.isResolved | not)]' <<< "$threads")"
n_unres="$(jq 'length' <<< "$unresolved")"
if [ "$n_unres" -eq 0 ]; then
  ok "0 unresolved review threads (of $(jq 'length' <<< "$threads"))"
else
  fail "${n_unres} unresolved review thread(s)"
  jq -r '.[] | "      - \(.path) (\(.comments.nodes[0].author.login // "?")) \(.comments.nodes[0].url // "")"' <<< "$unresolved"
fi

# --- 4. CodeRabbit review bodies -----------------------------------------------------------
cr="$(jq -c '[.[] | select(.user.login == "coderabbitai[bot]")
               | select((.body // "") | test("Outside diff (range )?comments|Outside the diff \\([0-9]+\\)|Additional findings \\([0-9]+\\)|Minor comments"; "i"))
               | select(.submitted_at != null) | {id, submitted_at, html_url}]' "$TMP/rv.json")"
n_cr="$(jq 'length' <<< "$cr")"
cr_bad=0
while IFS=$'\t' read -r at url; do
  [ -n "$at" ] || continue
  answer="$(maint_after "$at")"
  if [ -n "$answer" ]; then
    note "CodeRabbit body findings at ${at} answered at ${answer}"
  else
    fail "CodeRabbit review ${url} (${at}) carries findings in its body with no maintainer-side reply after it"
    cr_bad=1
  fi
done < <(jq -r '.[] | [.submitted_at, .html_url] | @tsv' <<< "$cr")
[ "$cr_bad" = 1 ] || ok "${n_cr} CodeRabbit review(s) with body findings, each answered"

# --- 5. required checks and mergeability --------------------------------------------------
# A running CheckRun has conclusion "" (not null) and a status; a fresh head may have no rollup.
# `gh` gives a commit status the time of its posting as `startedAt` and no `completedAt`. For a job
# only its end counts: one that began before the merge can have ended after it. A time
# that is not set is "", null or the year 1. A SKIPPED job did not run and may have no end;
# then its start is asked for, and only without either is it let through.
# shellcheck disable=SC2016 # $cut is jq's
ROLLUP='def rollup: (.statusCheckRollup // [])[]
  | (((.conclusion // "") | ascii_upcase) == "SKIPPED") as $skipped
  | ((if .context then [.startedAt, .createdAt] elif $skipped then [.completedAt, .startedAt] else [.completedAt] end) | map(select(. != null and . != "" and (startswith("0001-") | not))) | first // "") as $at
  | {n: (.name // .context), w: (.workflowName // ""),
     c: (if $at > $cut then "NOT FINISHED BEFORE THE MERGE"
         elif $at == "" and $cut != "9999" and ($skipped | not) then "WITHOUT A TIME, SO NOT KNOWN TO BE FROM BEFORE THE MERGE"
         elif (.conclusion // "") != "" then .conclusion else (.state // .status // "PENDING") end | ascii_upcase)}; '
for check in "${REQUIRED_CHECKS[@]}"; do
  ci="$(jq -r --arg name "$check" --arg cut "$cutoff" "$ROLLUP"'
          [rollup | select(.n == $name) | .c] | if length == 0 then "MISSING" else (unique | join(",")) end' \
          <<< "$pr_json")"
  if [ "$ci" = SUCCESS ]; then
    ok "required check '${check}' is SUCCESS"
  else
    fail "required check '${check}' is ${ci}"
  fi
done

# --- 6. every check that ran ----------------------------------------------------------------
# NEUTRAL and SKIPPED are not failures. A review job that failed and was recovered by /agy-review
# leaves its red CheckRun behind (that run updates the status alone), and a status of the reviewer
# from after a merge is not this PR's; rule 1 reads the ones that count.
if [ "$EVERY_CHECK" = 1 ]; then
  ran_bad="$(jq -r --arg cut "$cutoff" "$ROLLUP"'
        [rollup | select(.w != "Antigravity PR Review" and (.n | IN("CodeRabbit", "agy-review") | not))
        | select(.c | IN("SUCCESS","NEUTRAL","SKIPPED") | not)
        | "\(.n) is \(.c)"] | join("; ")' <<< "$pr_json")"
  if [ -n "$ran_bad" ]; then
    fail "a check that ran is not green: ${ran_bad}"
  else
    ok "every check that ran is SUCCESS, NEUTRAL or SKIPPED"
  fi
fi
mergeable="$(jq -r '.mergeable' <<< "$pr_json")"
if [ "$state" != OPEN ]; then
  note "mergeability not applicable (${state})"
elif [ "$mergeable" = MERGEABLE ]; then
  ok "PR is MERGEABLE"
else
  fail "PR mergeable state is ${mergeable}"
fi

if [ "$fails" -gt 0 ]; then
  echo "NOT merge-ready: ${fails} check(s) failed (PR ${REPO}#${PR}, head ${head})"
  exit 1
fi
# The full sha, for `gh pr merge --match-head-commit`: a push after this check then refuses the merge.
echo "merge-ready: PR ${REPO}#${PR}, head ${head}"
