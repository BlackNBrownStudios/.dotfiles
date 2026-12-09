#!/usr/bin/env bash
# hosted-busy.sh - how many GitHub-hosted job slots this repo's other runs hold right now.
#
#   hosted-busy.sh [<run id to skip>]
#                                   prints one number: the jobs not yet completed, in every in_progress
#                                   or queued tests.yml run of $GITHUB_REPOSITORY but the skipped one, whose
#                                   labels name a GitHub-hosted image (ubuntu-*, windows-*, macos-*;
#                                   a queued one counts: it waits for the same slots), plus the
#                                   hosted shards a run's weights job planned whose fast jobs do not
#                                   exist yet (its "hosted shards" notice); reads the API at $GITHUB_API_URL with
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
# tests.yml runs GitHub lists as in_progress or as queued are read; the other workflows run on the
# pool. A run is queued whenever none of its jobs runs, which includes a run between jobs: its
# weights job done and every next job waiting on a saturated pool. Why: run 48226349678
# (2026-12-09 04:11Z) read 0 busy while 48226006039 sat queued with 39 hosted shards planned; both
# sent 39 hosted, and 12 waited over two minutes. The run's token has 1,000 calls an hour for the
# whole repo, and the count spends two list calls, one call per listed run on every PR run, and one
# more per run that has planned but not yet created its shards.
# A planned run's shards: fast needs queue-bin, which waits on the job-pod pool, so its jobs are
# created up to minutes after its weights job counted, and until then the jobs list shows none of
# them. Its weights job puts its hosted count in a notice annotation, "hosted shards", read here.
# Why: run 48212092763 (2026-12-09) planned in the same minute as 48212213827, both read 15-16
# slots free, and 9 of its hosted shards waited over two minutes; when the pool is saturated that
# window is minutes and holds many runs.
# Limits: it reads 100 runs and 100 jobs per run (a tests.yml run has about 45), and two weights
# jobs counting at the same moment (each about 10 s) still read the same count, so a burst can
# overfill hosted by one run's share; those jobs queue on hosted until a slot frees. A run on a
# workflow from before the notice plans unseen, as before it. Each call is capped at 20 s, so a stalled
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
# A queued run not updated within QUEUED_FRESH_S is stuck or abandoned, not between jobs: its notice
# would hold planned slots no shard will take, so it is not read. Two list calls are not one
# snapshot: a run that moves between them is missed, the same one-call window a burst already has.
QUEUED_FRESH_S=3600
gh_get "actions/workflows/tests.yml/runs?status=queued&per_page=100" >"$tmp/queued"
runs=$( { jq -r '.workflow_runs[].id' "$tmp/runs"
  jq -r --argjson fresh "$QUEUED_FRESH_S" '.workflow_runs[] | select(.updated_at == null or (now - (.updated_at | fromdate)) < $fresh) | .id' "$tmp/queued" # bounded: a constant number of seconds
} | awk -v skip="$skip" '$0 != skip && !seen[$0]++')

# count_run <run id>: the hosted slots one run holds, its listed jobs plus, when it planned shards
# it has not created yet, its weights job's notice. A job's id is its check run's, whose
# annotations hold the notice.
count_run() {
  local r=$1 n ids j a
  gh_get "actions/runs/$r/jobs?filter=latest&per_page=100" >"$tmp/$r"
  n=$(jq -e '[.jobs[] | select(.status != "completed" and any(.labels[]; test("^(ubuntu|windows|macos)-")))] | length' "$tmp/$r")
  # Planned, not created: weights done or still finishing (its notice can be out before the job
  # ends; none yet reads 0) and no fast job listed, not even fast's skipped one. A list cut at 100
  # jobs holds fast's, unseen: nothing but fast takes a run that far. The job names are tests.yml's
  # (tests/unit/hosted_busy.bats pins both names).
  ids=$(jq -r 'if .total_count > (.jobs | length) or any(.jobs[]; (.name // "") | startswith("fast tier (")) then empty
    else .jobs[] | select(.name == "shard weights" and (.conclusion == "success" or .status != "completed")) | .id end' "$tmp/$r")
  for j in $ids; do
    gh_get "check-runs/$j/annotations?per_page=100" >"$tmp/a$j"
    a=$(jq -e '[.[] | select(.title == "hosted shards") | .message | tonumber] | last // 0' "$tmp/a$j")
    n=$((n + a))
  done
  echo "$n"
}

# Each run's calls in one background job, all runs at once, so this stays a second or two.
pids=()
for r in $runs; do
  count_run "$r" >"$tmp/n$r" &
  pids+=("$!")
done
for p in "${pids[@]}"; do wait "$p"; done
busy=0
for r in $runs; do busy=$((busy + $(<"$tmp/n$r"))); done
echo "$busy"
