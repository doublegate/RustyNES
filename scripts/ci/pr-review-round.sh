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

head=$(gh pr view "$pr" -R "$repo" --json headRefOid --jq .headRefOid)
reviews() {
    gh pr view "$pr" -R "$repo" --json comments \
        --jq '.comments[] | select(.author.login == "github-actions") | .body'
}

end=$((SECONDS + minutes * 60))
until body=$(reviews) && grep -q "$head" <<<"$body"; do
    if ((SECONDS >= end)); then
        echo "no review of $head after $minutes minutes" >&2
        exit 1
    fi
    sleep 30
done
awk '/reviewed-at/ && n++ { exit } /agy-archive-section/ { exit } { print }' <<<"$body"

echo "--- open threads (id, file, first line) ---"
# shellcheck disable=SC2016 # GraphQL variables, not the shell's
gh api graphql -F pr="$pr" -F owner="${repo%/*}" -F name="${repo#*/}" -f query='
  query($owner: String!, $name: String!, $pr: Int!) {
    repository(owner: $owner, name: $name) { pullRequest(number: $pr) {
      reviewThreads(first: 100) { nodes {
        isResolved comments(first: 1) { nodes { databaseId path body } } } } } } }' \
    --jq '.data.repository.pullRequest.reviewThreads.nodes[]
          | select(.isResolved | not) | .comments.nodes[0]
          | "\(.databaseId) \(.path): \([.body | split("\n")[] | select(test("^\\*\\*[^<]"))][0] // "(no title)")"'
