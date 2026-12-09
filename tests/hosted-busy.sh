#!/usr/bin/env bash
# hosted-busy.sh - how many GitHub-hosted job slots this repo's other runs hold right now.
#
#   hosted-busy.sh [<run id to skip>]
#                                   prints one number: the jobs not yet completed, in every running
#                                   tests.yml run of $GITHUB_REPOSITORY but the skipped one, whose
#                                   labels name a GitHub-hosted image (ubuntu-*, windows-*, macos-*;
#                                   a queued one counts: it waits for the same slots); reads the API at $GITHUB_API_URL with
#                                   $GH_TOKEN and says on stderr how much of that token's hourly
#                                   budget is left; any failed call fails the script, never a guess of 0
#
# Why: GitHub's hosted cap (60 jobs on the owning org's Team plan) is shared by every run on
# the account, so a run that sized its hosted shards as if it were alone queued behind the others:
# 2026-12-07 18:47Z, 227 jobs waiting on hosted with the home pool 84% free. tests.yml's weights job
# takes this from its cap and hands the rest to tests/shard.sh --matrix as SHARD_HOSTED_FREE.
# The count is a lower bound: hosted jobs of other workflows (hosted-image.yml's seeder) and of
# the org's other repos are not read; those repos run on their own home runners, so they rarely
# hold a hosted slot, and a slot they do hold only queues a shard of ours briefly.
# Only running tests.yml runs are read: a queued run has started no job, so its shards do not exist
# yet, and the other workflows run on the pool. Why: the run's token has 1,000 calls an hour for the
# whole repo, and the count spends one call per running run on every PR run.
# Limits: it reads 100 runs and 100 jobs per run (a tests.yml run has about 45), and two runs
# planning in the same minute read the same count, so a burst can overfill hosted by one run's
# share; those jobs queue on hosted until a slot frees. Each call is capped at 20 s, so a stalled
# API fails the count well inside the weights job's 3 minutes; tests.yml then runs that pick
# wholly on the pool with a warning.
set -euo pipefail

: "${GITHUB_REPOSITORY:?}" "${GH_TOKEN:?}"
api=${GITHUB_API_URL:-https://api.github.com}/repos/$GITHUB_REPOSITORY
skip=${1-}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

# gh_get <path> [curl option...]: one GET; the URL goes last, where tests/unit/hosted_busy.bats's stub reads it.
gh_get() {
  local path=$1
  shift
  curl -fsS --max-time 20 --retry 2 -H "Authorization: Bearer $GH_TOKEN" -H 'Accept: application/vnd.github+json' "$@" "$api/$path"
}

gh_get "actions/workflows/tests.yml/runs?status=in_progress&per_page=100" -D "$tmp/headers" >"$tmp/runs"
left=$(awk -F': *' 'tolower($1) == "x-ratelimit-remaining" { print $2 + 0 }' "$tmp/headers" 2>/dev/null || true)
echo "hosted-busy.sh: ${left:-unknown} calls left this hour on the run's token" >&2
runs=$(jq -r '.workflow_runs[].id' "$tmp/runs" | awk -v skip="$skip" '$0 != skip')

# One call per run, all at once, so this stays a second or two.
pids=()
for r in $runs; do
  gh_get "actions/runs/$r/jobs?filter=latest&per_page=100" >"$tmp/$r" &
  pids+=("$!")
done
for p in "${pids[@]}"; do wait "$p"; done

busy=0
for r in $runs; do
  n=$(jq -e '[.jobs[] | select(.status != "completed" and any(.labels[]; test("^(ubuntu|windows|macos)-")))] | length' "$tmp/$r")
  busy=$((busy + n))
done
echo "$busy"
