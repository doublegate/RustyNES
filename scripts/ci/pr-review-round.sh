#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# pr-review-round.sh — wait until the Antigravity review of a pull request's current
# head is there, then print its newest round in full, and the threads still open.
#
# Usage: scripts/ci/pr-review-round.sh <pr> [owner/repo] [minutes]
#
# The reviewer edits one comment in place, so "a review exists" is not enough: this
# waits for a body that names the head commit. The rounds before it are folded into the
# same comment and are cut off here. Exits 1 if no review of the head arrived in time.
#
# It prints; it decides nothing. Whether a pull request may be merged is
# pr-merge-ready.sh's answer.
set -euo pipefail

pr=${1:?usage: pr-review-round.sh <pr> [owner/repo] [minutes]}
repo=${2:-$(gh repo view --json nameWithOwner --jq .nameWithOwner)}
minutes=${3:-25}
[[ $repo == ?*/?* ]] || { echo "the repository is owner/repo, not $repo" >&2; exit 2; }
[[ $pr =~ ^[0-9]+$ && $minutes =~ ^[0-9]+$ ]] || { echo "the pull request and the minutes are numbers" >&2; exit 2; }

reviews() {
    gh pr view "$pr" -R "$repo" --json comments \
        --jq '.comments[] | select(.author.login == "github-actions") | .body
              | select(startswith("<!-- antigravity-pr-review -->"))'
}
# The newest round alone. A finding may quote the archive's sentinel; the real one is a
# line of its own with the archive's <details> on the next (docs/agents/review-bots.md).
# It reads to the end of its input: leaving early kills the writer once the archive is
# longer than a pipe holds, and under pipefail that reads as "no review yet".
newest_round() {
    awk '{ sub(/\r$/, "") }
         done { next }
         held != "" { if ($0 == "<details>") { held = ""; done = 1; next } print held; held = "" }
         $0 == "<!-- agy-archive-section -->" { held = $0; next }
         { print }
         END { if (held != "") print held }'
}

# The head is asked for each time, and it is the printed round that has to name it: a
# push while this waits must not pass off the round before it as the current one. The
# first question stands outside the loop: a wrong name or login ends here, not in a wait.
gh pr view "$pr" -R "$repo" --json headRefOid >/dev/null
end=$((SECONDS + minutes * 60))
until head=$(gh pr view "$pr" -R "$repo" --json headRefOid --jq .headRefOid) \
    && body=$(reviews) && round=$(newest_round <<<"$body") \
    && grep -qxF "<!-- agy-reviewed-sha: $head -->" <<<"$round"; do
    if ((SECONDS >= end)); then
        echo "no review of ${head:-the head} after $minutes minutes" >&2
        exit 1
    fi
    sleep 30
done
printf '%s\n' "$round"

echo "--- open threads (id, file, first line) ---"
# shellcheck disable=SC2016 # GraphQL variables, not the shell's
gh api graphql --paginate -F pr="$pr" -F owner="${repo%/*}" -F name="${repo#*/}" -f query='
  query($owner: String!, $name: String!, $pr: Int!, $endCursor: String) {
    repository(owner: $owner, name: $name) { pullRequest(number: $pr) {
      reviewThreads(first: 100, after: $endCursor) { pageInfo { hasNextPage endCursor } nodes {
        isResolved comments(first: 1) { nodes { databaseId path body } } } } } } }' \
    --jq '.data.repository.pullRequest.reviewThreads.nodes[]
          | select(.isResolved | not) | .comments.nodes[0] | select(. != null)
          | "\(.databaseId) \(.path): \([.body | split("\n")[] | select(test("^\\*\\*[^<]"))][0] // "(no title)")"'
