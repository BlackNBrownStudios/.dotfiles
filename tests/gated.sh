#!/usr/bin/env bash
# gated.sh <owner/repo> <workflow file> <sha> <before> [<cache key>...]
#   Whether a push to main may skip the shell-test suite (.github/workflows/tests.yml, job gated).
#   Prints skip=true or skip=false, a line for $GITHUB_OUTPUT, and on stderr one line saying why,
#   for the run's Summary page. Exit 0 either way; 2 on a usage error.
#
# skip=true only when a green pull_request run already tested main's tree. That holds when:
#   - the push moved main by one commit: <before> is <sha>'s only parent;
#   - <sha> is the squash merge of a pull request (its merge_commit_sha) whose head has <before>
#     as an ancestor and <sha>'s tree. Every pull_request run on that head tested the merge of a
#     base tip that is an ancestor of <before>, so of the head, and that merge's tree is the head's;
#   - <workflow> has a successful pull_request run on that head;
#   - main holds each <cache key> (the caches only a main run saves), since a skipped run saves none.
# Anything else, a gh error included, is skip=false: the full run is the default, and a skip only
# saves time. Why: agent-land lands an up-to-date head once its run is green, and the main push
# then re-ran every job on the same tree, its waits on the GitHub-hosted pool included (ar-5168).
set -uo pipefail

usage() {
  echo "usage: gated.sh <owner/repo> <workflow file> <sha> <before> [<cache key>...]" >&2
  exit 2
}
[ $# -ge 4 ] || usage
repo=$1 wf=$2 sha=$3 before=$4
shift 4
# The shas and keys go into jq filters and query strings, so each is checked for its shape first.
[[ $repo =~ ^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$ && $wf =~ ^[A-Za-z0-9._-]+$ ]] || usage
[[ $sha =~ ^[0-9a-f]{40}$ && $before =~ ^[0-9a-f]{40}$ ]] || usage
for key; do [[ $key =~ ^[A-Za-z0-9._-]+$ ]] || usage; done

no_skip() {
  echo skip=false
  echo "gated: full run: $*" >&2
  exit 0
}

# api_into <var> <path> <jq filter>: the API's answer into <var>, or a full run naming the call that
# failed. Not a command substitution, whose subshell no_skip would only end.
api_into() {
  local out
  out=$(gh api "$2" --jq "$3" 2>&1) || no_skip "gh api $2 failed: $(tail -n 1 <<<"$out")"
  printf -v "$1" '%s' "$out"
}

c='' pr='' ht='' behind='' run='' n=''
api_into c "repos/$repo/commits/$sha" '[.commit.tree.sha, (.parents | length), (.parents[0].sha // "-")] | @tsv'
read -r tree parents parent <<<"$c"
[ "$parents" = 1 ] || no_skip "$sha has ${parents:-no} parents, so it is no squash merge"
[ "$parent" = "$before" ] || no_skip "the push moved main from $before to $sha, more than one commit"

api_into pr "repos/$repo/commits/$sha/pulls" ".[] | select(.merge_commit_sha == \"$sha\" and .merged_at != null) | [.number, .head.sha] | @tsv"
read -r num head <<<"$(head -n 1 <<<"$pr")"
[ -n "${head:-}" ] || no_skip "no merged pull request has $sha as its merge commit"

api_into ht "repos/$repo/commits/$head" '.commit.tree.sha'
[ "$ht" = "$tree" ] || no_skip "main's tree $tree is not PR #$num head $head's tree $ht"
api_into behind "repos/$repo/compare/$before...$head" '.behind_by'
[ "$behind" = 0 ] || no_skip "PR #$num head $head is ${behind:-an unknown count of} commits behind $before"

api_into run "repos/$repo/actions/workflows/$wf/runs?event=pull_request&status=success&head_sha=$head&per_page=1" '.workflow_runs[0].id // empty'
[ -n "$run" ] || no_skip "$wf has no green pull_request run on PR #$num head $head"

# The key parameter matches a prefix, so the filter keeps the exact key only.
for key; do
  api_into n "repos/$repo/actions/caches?ref=refs/heads/main&key=$key" "[.actions_caches[] | select(.key == \"$key\")] | length"
  [ "${n:-0}" -gt 0 ] || no_skip "main holds no cache $key, which only a full main run saves"
done

echo skip=true
echo "gated: skipped: main $sha has the tree $tree of PR #$num head $head, green in $wf run $run" >&2
