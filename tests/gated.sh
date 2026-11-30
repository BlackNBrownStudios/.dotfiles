#!/usr/bin/env bash
# gated.sh <owner/repo> <workflow file> <sha> <before> [<cache key>...]
#   Whether a push to main may skip the shell-test suite (.github/workflows/tests.yml, job gated).
#   Prints skip=true or skip=false, a line for $GITHUB_OUTPUT, and on stderr one line saying why,
#   for the run's Summary page. Exit 0 either way; 2 on a usage error.
#
# skip=true only when a green pull_request run already tested what main's tree can affect. That holds when:
#   - the push moved main by one commit: <before> is <sha>'s only parent;
#   - <sha> is the squash merge of a pull request (its merge_commit_sha) whose head H either
#     has <before> as an ancestor and <sha>'s tree (every pull_request run on H tested the merge of a
#     base tip that is an ancestor of <before>, so of H, and that merge's tree is H's), or is behind
#     <before> by commits whose files can affect no test H's run picked: agent-land lands such a head
#     behind main, and the same predicate (.local/lib/moved-misses-pick.sh, read from the compare API
#     and run over this checkout, made full first) says the squash tree differs from a tested one only where no test looks;
#   - <workflow> has a successful pull_request run on that head;
#   - main holds each <cache key> (the caches only a main run saves), since a skipped run saves none.
# Anything else, a gh error included, is skip=false: the full run is the default, and a skip only
# saves time. Why: agent-land lands a green head once its run is green, up to date or behind a main
# that moved during the checks, and the main push then re-ran every job a PR run already ran, its
# waits on the GitHub-hosted pool included (ar-5168; ar-6774: most squashes on a busy main are behind).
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

c='' pr='' ht='' cmp='' run='' n='' out=''
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
api_into c "repos/$repo/commits/$sha" '[.commit.tree.sha, (.parents | length), (.parents[0].sha // "-")] | @tsv'
read -r tree parents parent <<<"$c"
[ "$parents" = 1 ] || no_skip "$sha has ${parents:-no} parents, so it is no squash merge"
[ "$parent" = "$before" ] || no_skip "the push moved main from $before to $sha, more than one commit"

api_into pr "repos/$repo/commits/$sha/pulls" ".[] | select(.merge_commit_sha == \"$sha\" and .merged_at != null) | [.number, .head.sha] | @tsv"
read -r num head <<<"$(head -n 1 <<<"$pr")"
[ -n "${head:-}" ] || no_skip "no merged pull request has $sha as its merge commit"

# The compare from <before> to the head: how far behind it is, the merge base, and the head's files
# since then (both names of a rename, as git diff --no-renames lists them).
files='((.files // [])[] | .filename, (.previous_filename // empty))'
api_into ht "repos/$repo/commits/$head" '.commit.tree.sha'
api_into cmp "repos/$repo/compare/$before...$head" "(.behind_by | tostring), .merge_base_commit.sha, (.files // [] | length | tostring), $files"
{ read -r behind; read -r mb; read -r nown; own=$(cat); } <<<"$cmp"
if [ "$ht" != "$tree" ] || [ "$behind" != 0 ]; then
  [ "${behind:-0}" -gt 0 ] 2>/dev/null || no_skip "main's tree $tree is not PR #$num head $head's tree $ht, and the head is not behind $before"
  [[ $mb =~ ^[0-9a-f]{40}$ ]] || no_skip "the compare of $before and PR #$num head $head names no merge base"
fi

api_into run "repos/$repo/actions/workflows/$wf/runs?event=pull_request&status=success&head_sha=$head&per_page=1" '.workflow_runs[0].id // empty'
[ -n "$run" ] || no_skip "$wf has no green pull_request run on PR #$num head $head"

# The key parameter matches a prefix, so the filter keeps the exact key only.
for key; do
  api_into n "repos/$repo/actions/caches?ref=refs/heads/main&key=$key" "[.actions_caches[] | select(.key == \"$key\")] | length"
  [ "${n:-0}" -gt 0 ] || no_skip "main holds no cache $key, which only a full main run saves"
done

# Last, since the picker takes tens of seconds where every check above is one API call.
if [ "$behind" = 0 ]; then
  why="main $sha has the tree $tree of PR #$num head $head"
else
  api_into cmp "repos/$repo/compare/$head...$before" "(.files // [] | length | tostring), $files"
  { read -r nmoved; moved=$(cat); } <<<"$cmp"
  # The squash's own change: GitHub's squash is the clean merge of <before> and the head, so it can
  # change only files the head changed; anything else is a tree no run saw.
  api_into cmp "repos/$repo/compare/$before...$sha" "(.files // [] | length | tostring), $files"
  { read -r nsquash; squash=$(cat); } <<<"$cmp"
  # The API lists at most 300 files of a compare, so a list that long may be cut short.
  [ "${nown:-300}" -lt 300 ] && [ "${nmoved:-300}" -lt 300 ] && [ "${nsquash:-300}" -lt 300 ] ||
    no_skip "a compare of PR #$num head $head, $before and $sha lists 300 files or more, the API's cap"
  extra=$(grep -vxFf <(printf '%s\n' "$own") <<<"$squash" | grep . | paste -sd, -) || true
  [ -z "$extra" ] || no_skip "main $sha changes files PR #$num head $head does not ($extra)"
  # The picker reads the whole working tree (sourced libs, .local/bin links, the scripts a test runs),
  # and the job's sparse checkout holds only what the cache keys hash.
  if [ "$(git -C "$ROOT" config --bool core.sparseCheckout 2>/dev/null)" = true ]; then
    out=$(git -C "$ROOT" sparse-checkout disable 2>&1) || no_skip "git sparse-checkout disable failed: $(tail -n 1 <<<"$out")"
  fi
  # shellcheck source=../.local/lib/moved-misses-pick.sh
  . "$ROOT/.local/lib/moved-misses-pick.sh"
  moved_misses_pick_files "$ROOT" "$mb" "$moved" "$own" "$sha" ||
    no_skip "PR #$num head $head is $behind commits behind $before, and what main gained since $mb can affect a test its run picked (tests/pick.sh), or the picker could not say"
  why="main $sha is PR #$num head $head plus $behind commits of main since $mb, whose $nmoved files can affect no test the head's run picked"
fi

echo skip=true
echo "gated: skipped: $why, green in $wf run $run" >&2
