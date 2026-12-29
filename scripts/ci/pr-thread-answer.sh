#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# pr-thread-answer.sh — answer ONE review thread and resolve that thread only.
#
# Usage: scripts/ci/pr-thread-answer.sh <pr> <comment-id> <text> [owner/repo]
#
# One thread a call, on purpose: a thread is answered by someone who has read it. The
# comment id is the one pr-review-round.sh prints. The thread is looked up first, and
# nothing is posted if there is no such thread or it is resolved already. Exit 0 only
# when GitHub says that the thread is resolved. Self-test: review-helpers-selftest.sh.
set -euo pipefail

usage="usage: pr-thread-answer.sh <pr> <comment-id> <text> [owner/repo]"
pr=${1:?$usage}
comment=${2:?$usage}
text=${3:?$usage}
repo=${4:-$(gh repo view --json nameWithOwner --jq .nameWithOwner)} || { echo "GitHub did not say which repository this is" >&2; exit 2; }
[[ $repo =~ ^[A-Za-z0-9_-][A-Za-z0-9_.-]*/[A-Za-z0-9_.-]*[A-Za-z0-9_-][A-Za-z0-9_.-]*$ ]] || { echo "the repository is owner/repo, not $repo" >&2; exit 2; }
[[ $pr =~ ^[1-9][0-9]*$ && $comment =~ ^[1-9][0-9]*$ ]] || { echo "$usage" >&2; exit 2; }

# shellcheck disable=SC2016 # GraphQL variables, not the shell's
thread=$(gh api graphql --paginate -F pr="$pr" -F owner="${repo%/*}" -F name="${repo#*/}" -f query='
  query($owner: String!, $name: String!, $pr: Int!, $endCursor: String) {
    repository(owner: $owner, name: $name) { pullRequest(number: $pr) {
      reviewThreads(first: 100, after: $endCursor) { pageInfo { hasNextPage endCursor } nodes {
        id isResolved comments(first: 1) { nodes { databaseId } } } } } } }' \
    | jq -r --argjson id "$comment" '.data.repository.pullRequest.reviewThreads.nodes[]
          | select(.comments.nodes[0].databaseId == $id and (.isResolved | not)) | .id')
if [[ -z $thread ]]; then
    echo "no open thread $comment on #$pr" >&2
    exit 1
fi
gh api -X POST "repos/$repo/pulls/$pr/comments/$comment/replies" -f body="$text" --jq .html_url
# shellcheck disable=SC2016
resolved=$(gh api graphql -f id="$thread" -f query='
  mutation($id: ID!) { resolveReviewThread(input: {threadId: $id}) { thread { isResolved } } }' \
    | jq -r '.data.resolveReviewThread.thread.isResolved') || resolved="no answer"
if [[ $resolved != true ]]; then
    echo "answered, but thread $comment is still open ($resolved)" >&2
    exit 1
fi
echo "resolved: true"
