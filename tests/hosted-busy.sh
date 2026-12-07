#!/usr/bin/env bash
# hosted-busy.sh - how many GitHub-hosted job slots this repo's other runs hold right now.
#
#   hosted-busy.sh [<run id to skip>]
#                                   prints one number: the jobs not yet completed, in every queued or
#                                   in-progress run of $GITHUB_REPOSITORY but the skipped one, whose
#                                   labels do not name self-hosted (so a queued hosted job counts: it
#                                   waits for the same slots); reads the API at $GITHUB_API_URL with
#                                   $GH_TOKEN; any failed call fails the script, never a guess of 0
#
# Why: GitHub's hosted cap (about 40 jobs, seen 2026-11-23 and 2026-12-07) is shared by every run on
# the account, so a run that sized its hosted shards as if it were alone queued behind the others:
# 2026-12-07 18:47Z, 227 jobs waiting on hosted with the home pool 84% free. tests.yml's weights job
# takes this from its cap and hands the rest to tests/shard.sh --matrix as SHARD_HOSTED_FREE.
# Runs of the account's other repos are not counted: they run on the home pool.
# Limits: it reads 100 runs per status and 100 jobs per run (a tests.yml run has about 45), and two
# runs planning in the same minute read the same count, so a burst can overfill hosted by one
# run's share until the queued jobs show in the next count. Each call is capped at 20 s, so a
# stalled API fails the count well inside the weights job's 3 minutes; tests.yml then runs that
# pick wholly on the pool with a warning.
set -euo pipefail

: "${GITHUB_REPOSITORY:?}" "${GH_TOKEN:?}"
api=${GITHUB_API_URL:-https://api.github.com}/repos/$GITHUB_REPOSITORY
skip=${1-}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

gh_get() {
  curl -fsS --max-time 20 --retry 2 -H "Authorization: Bearer $GH_TOKEN" -H 'Accept: application/vnd.github+json' "$api/$1"
}

gh_get "actions/runs?status=queued&per_page=100" >"$tmp/runs-queued" &
q=$!
gh_get "actions/runs?status=in_progress&per_page=100" >"$tmp/runs-in_progress"
wait "$q"
runs=$(jq -r '.workflow_runs[].id' "$tmp/runs-queued" "$tmp/runs-in_progress" | sort -u | awk -v skip="$skip" '$0 != skip')

# One call per run, all at once: about 15 runs at a busy hour, so this stays a second or two.
pids=()
for r in $runs; do
  gh_get "actions/runs/$r/jobs?filter=latest&per_page=100" >"$tmp/$r" &
  pids+=("$!")
done
for p in "${pids[@]}"; do wait "$p"; done

busy=0
for r in $runs; do
  n=$(jq -e '[.jobs[] | select(.status != "completed" and ((.labels | index("self-hosted")) | not))] | length' "$tmp/$r")
  busy=$((busy + n))
done
echo "$busy"
