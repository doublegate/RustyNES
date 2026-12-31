#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# pr-review-round.sh — wait until the Antigravity review of a pull request's current
# head is there, then print its newest round in full, and the threads still open.
#
# Usage: scripts/ci/pr-review-round.sh <pr> [owner/repo] [minutes]
#
# The reviewer edits one comment in place, so "a review exists" is not enough: this
# waits for a body that names the head commit. The rounds before it are folded into the
# same comment and are cut off, by the rule that pr-merge-ready.sh cuts by
# (`agy_body_head` in ../_agy_comment_body.sh).
#
# Exit 0: the round is printed. 1: no review of the head arrived in time. 2: a wrong
# argument, or GitHub does not answer, which is not "no review yet". 3: the head has no
# difference to the base, so the reviewer posted no round and there is none to wait for.
#
# It prints; it decides nothing. Whether a pull request may be merged is
# pr-merge-ready.sh's answer. Self-test: review-helpers-selftest.sh.
set -euo pipefail

usage="usage: pr-review-round.sh <pr> [owner/repo] [minutes]"
pr=${1:?$usage}
# Exit 2, from wherever GitHub gave no answer: 1 is "no review", a statement about the review.
no_answer() { echo "GitHub did not answer $1 (above): not the same as no review" >&2; exit 2; }
repo=${2:-$(gh repo view --json nameWithOwner --jq .nameWithOwner)} || no_answer "which repository this is"
minutes=${3:-25}
[[ $repo =~ ^[A-Za-z0-9_-][A-Za-z0-9_.-]*/[A-Za-z0-9_.-]*[A-Za-z0-9_-][A-Za-z0-9_.-]*$ ]] || { echo "the repository is owner/repo, not $repo" >&2; exit 2; }
[[ $pr =~ ^[1-9][0-9]*$ && $minutes =~ ^[0-9]+$ ]] || { echo "$usage" >&2; exit 2; }

here="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=scripts/_agy_comment_body.sh
. "$here/../_agy_comment_body.sh"
marker='<!-- antigravity-pr-review -->'

# The reviewer's comment, or nothing. If there are ever two, the one it edited last. By the
# identity it posts as: another bot that quotes the comment carries its marker along.
review() {
    gh api "repos/$repo/issues/$pr/comments?per_page=100" --paginate \
        | jq -rs --arg m "$marker" 'add // [] | [.[]
              | select(.user.type == "Bot" and .user.login == "github-actions[bot]")
              | select((.body // "") | startswith($m))] | sort_by(.updated_at) | last | .body // ""'
}
# The newest agy-review status of commit $1, as "state description".
status() {
    gh api "repos/$repo/commits/$1/statuses?per_page=100" --paginate \
        | jq -rs 'add // [] | [.[] | select(.context == "agy-review")] | first
                  | if . then "\(.state) \(.description // "")" else "" end'
}

# The head is asked for each time, and it is the printed round that has to name it: a
# push while this waits must not pass off the round before it as the current one.
end=$((SECONDS + minutes * 60))
silent=0
while :; do
    if head=$(gh pr view "$pr" -R "$repo" --json headRefOid --jq .headRefOid) \
        && [[ -n $head ]] && body=$(review) && said=$(status "$head"); then
        silent=0
        round=$(agy_body_head "$marker" <<<"$body")
        [[ -z $head || $(agy_body_reviewed_sha <<<"$body") != "$head" ]] || break
        if [[ $said == "success empty diff"* ]]; then
            echo "the reviewer found an empty diff on $head: there is no round" >&2
            exit 3
        fi
    else
        # A failed answer or two in a long wait are ordinary. Three in a row are a wrong name,
        # a login or an outage; and so is one with no time left to ask again.
        silent=$((silent + 1))
        if ((silent == 3 || SECONDS >= end)); then no_answer "$silent times in a row"; fi
    fi
    if ((silent == 0 && SECONDS >= end)); then
        echo "no review of ${head:-the head} after $minutes minutes${said:+; its status is: $said}" >&2
        exit 1
    fi
    sleep "${PR_REVIEW_POLL:-30}"
done
printf '%s\n' "$round"

echo "--- open threads (id, file, first line) ---"
# The title is the first bold line, or the first line with any text.
# shellcheck disable=SC2016 # GraphQL variables, not the shell's
threads=$(gh api graphql --paginate -F pr="$pr" -F owner="${repo%/*}" -F name="${repo#*/}" -f query='
  query($owner: String!, $name: String!, $pr: Int!, $endCursor: String) {
    repository(owner: $owner, name: $name) { pullRequest(number: $pr) {
      reviewThreads(first: 100, after: $endCursor) { pageInfo { hasNextPage endCursor } nodes {
        isResolved comments(first: 1) { nodes { databaseId path body } } } } } } }') || no_answer "with the threads"
# jq has nothing to say to an empty answer, and ends with 0.
[[ $threads == *[![:space:]]* ]] || no_answer "with the threads"
jq -r '.data.repository.pullRequest.reviewThreads.nodes[]
          | select(.isResolved | not) | .comments.nodes[0] | select(. != null)
          | [(.body // "") | split("\n")[] | sub("\r$"; "")] as $lines
          | "\(.databaseId) \(.path): \(
              [$lines[] | select(test("^\\*\\*[^<]"))][0]
              // [$lines[] | select(test("[^ \t]") and (test("^[ \t]*<") | not))][0]
              // "(no text)")"' <<<"$threads" || no_answer "with the threads of #$pr"
