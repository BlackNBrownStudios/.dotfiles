#!/usr/bin/env bash
# weights-run.sh - the run that last saved the shard weights table, for download-artifact's run-id.
#
#   GH_TOKEN=<token> GITHUB_REPOSITORY=<owner/repo> weights-run.sh [<artifact>]
#
# Prints the id of the run that uploaded the newest live <artifact> (default `shard-weights`; `fn-trace`, the
# function trace map tests/fn-trace.sh builds on a full run) of a main run in this repo, or nothing when
# the API answered and none exists (never seeded, or past its retention). Exit 1 when the API could
# not be read: a lookup that failed must fail the job, never read as "no table".
# Why: the table lived in the Actions cache, whose version hashes the compression method, so a pool
# pod (no zstd, gzip) and a hosted runner (zstd) never saw each other's entry and a hosted weights
# job split every shard by @test count (run 46734186680, ar-8047). An artifact is read by the same
# API from every runner kind. The artifact list is repo-wide, so only a main run of this repo (not a fork or
# branch run that edits tests.yml) is trusted: the old cache was branch-scoped for the same reason. The gate job in tests.yml uploads it; the weights job reads it.
set -euo pipefail

: "${GH_TOKEN:?GH_TOKEN is not set}" "${GITHUB_REPOSITORY:?GITHUB_REPOSITORY is not set}"
api=${GITHUB_API_URL:-https://api.github.com}
name=${1:-shard-weights}
[[ $name =~ ^[A-Za-z0-9_-]+$ ]] || { echo "weights-run: bad artifact name '$name'" >&2; exit 2; }

list=$(curl -fsS --retry 3 -H "Authorization: Bearer $GH_TOKEN" -H 'Accept: application/vnd.github+json' \
  "$api/repos/$GITHUB_REPOSITORY/actions/artifacts?name=$name&per_page=100") ||
  { echo "weights-run: could not list the $name artifacts" >&2; exit 1; }
jq -er '[.artifacts[] | select((.expired | not) and .workflow_run.head_branch == "main" and .workflow_run.head_repository_id == .workflow_run.repository_id)] | sort_by(.created_at) | last | .workflow_run.id // empty' <<<"$list" ||
  [ "$(jq -r '[.artifacts[] | select((.expired | not) and .workflow_run.head_branch == "main" and .workflow_run.head_repository_id == .workflow_run.repository_id)] | length' <<<"$list")" = 0 ] ||
  { echo "weights-run: the artifact list has no run id for its newest entry" >&2; exit 1; }
