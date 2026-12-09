#!/usr/bin/env bats
# tests/hosted-busy.sh: the GitHub-hosted job slots this repo's other runs hold, the number the
# weights job takes from CI_HOSTED_CAP. curl is a stub that serves a fixture per API path.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SUBJECT="$BATS_TEST_DIRNAME/../hosted-busy.sh"
  export GITHUB_REPOSITORY=o/r GH_TOKEN=t GITHUB_API_URL=http://api.test
  API="$BATS_TEST_TMPDIR/api"
  mkdir -p "$API" "$BATS_TEST_TMPDIR/bin"
  # The stub: the last argument is the URL; its path past /repos/o/r/, with / and ? and & as _,
  # names the fixture. A missing fixture is an HTTP error, as curl -f gives one.
  cat >"$BATS_TEST_TMPDIR/bin/curl" <<EOF
#!/usr/bin/env bash
url=\${!#}
f=$API/\$(sed 's|^http://api.test/repos/o/r/||; s|[/?&=]|_|g' <<<"\$url")
[ -r "\$f" ] || { echo "curl: (22) 404 \$url" >&2; exit 22; }
cat "\$f"
EOF
  chmod +x "$BATS_TEST_TMPDIR/bin/curl"
  PATH="$BATS_TEST_TMPDIR/bin:$PATH"
}

# fixture_runs <id>...: the in_progress tests.yml runs; it resets the queued list to empty, so call
# fixture_queued after it
fixture_runs() {
  jq -cn '{workflow_runs: [$ARGS.positional[] | {id: tonumber}]}' --args "$@" >"$API/actions_workflows_tests.yml_runs_status_in_progress_per_page_100"
  fixture_queued
}

# fixture_queued <id>[@<seconds ago updated>]...: the tests.yml runs GitHub lists as queued
fixture_queued() {
  jq -cn '{workflow_runs: [$ARGS.positional[] | split("@") | {id: (.[0] | tonumber)} + (if .[1] then {updated_at: (now - (.[1] | tonumber) | floor | todate)} else {} end)]}' --args "$@" >"$API/actions_workflows_tests.yml_runs_status_queued_per_page_100"
}

# fixture_jobs <run id> <status:label,label>...: that run's jobs
fixture_jobs() {
  local r=$1
  shift
  jq -cn '{jobs: [$ARGS.positional[] | split(":") | {status: .[0], labels: (.[1] | split(","))}]}' --args "$@" >"$API/actions_runs_${r}_jobs_filter_latest_per_page_100"
}

@test "counts the hosted jobs not yet done, queued ones too, in every other running tests.yml run" {
  fixture_runs 1 2 3
  fixture_jobs 1 in_progress:ubuntu-24.04 queued:ubuntu-24.04 completed:ubuntu-24.04 in_progress:self-hosted,linux,light
  fixture_jobs 2 queued:ubuntu-24.04 queued:self-hosted,linux,job-pod
  fixture_jobs 3 in_progress:ubuntu-24.04 in_progress:ubuntu-24.04
  run --separate-stderr "$SUBJECT"
  assert_success
  assert_output 5
  [[ $stderr == *"unknown calls left this hour"* ]]
  # The run itself is skipped: its own shards are what the count sizes.
  run --separate-stderr "$SUBJECT" 3
  assert_success
  assert_output 3
}

@test "no run in flight is 0" {
  fixture_runs
  run --separate-stderr "$SUBJECT"
  assert_success
  assert_output 0
}

@test "a failed call fails the count, never a guess" {
  fixture_runs 1 2
  fixture_jobs 1 in_progress:ubuntu-24.04
  # Run 2's jobs are missing, so its call fails.
  run --separate-stderr "$SUBJECT"
  assert_failure
  assert_output ''
  # Negative control: with its jobs there the same count passes; then the run list fails.
  fixture_jobs 2 queued:ubuntu-24.04
  run --separate-stderr "$SUBJECT"
  assert_success
  assert_output 2
  rm "$API/actions_workflows_tests.yml_runs_status_in_progress_per_page_100"
  run --separate-stderr "$SUBJECT"
  assert_failure
}

# fixture_named <run id> <name:status:conclusion:id>...: that run's jobs by name, on the pool
fixture_named() {
  local r=$1
  shift
  jq -cn '{jobs: [$ARGS.positional[] | split(":") | {name: .[0], status: .[1], conclusion: (.[2] | if . == "" then null else . end), id: (.[3] | tonumber), labels: ["self-hosted"]}]}' --args "$@" >"$API/actions_runs_${r}_jobs_filter_latest_per_page_100"
}

# fixture_notice <job id> <hosted count>: that weights job's "hosted shards" annotation
fixture_notice() {
  jq -cn --arg n "$2" '[{annotation_level: "notice", title: "a warning"}, {annotation_level: "notice", title: "hosted shards", message: $n}]' >"$API/check-runs_${1}_annotations_per_page_100"
}

@test "a run whose weights job planned its shards but whose fast jobs do not exist yet counts its hosted shards notice" {
  # Run 48212092763 (2026-12-09) counted 16 free while 48212213827's 33 hosted shards waited behind
  # queue-bin, unlisted, and 9 of its own waited over two minutes.
  fixture_runs 1 2 3 4 5 6
  fixture_named 1 "shard weights:completed:success:11" "fleet front binaries:queued::12"
  fixture_notice 11 33
  # Run 2's fast jobs exist: its shards are counted by their labels, never its notice too.
  fixture_jobs 2 queued:ubuntu-24.04 in_progress:ubuntu-24.04
  jq '.jobs += [{name: "shard weights", status: "completed", conclusion: "success", id: 21, labels: ["self-hosted"]}, {name: "fast tier (unit 1/2)", status: "queued", labels: ["self-hosted"]}]' \
    "$API/actions_runs_2_jobs_filter_latest_per_page_100" >"$BATS_TEST_TMPDIR/j" && mv "$BATS_TEST_TMPDIR/j" "$API/actions_runs_2_jobs_filter_latest_per_page_100"
  # Run 3's weights still runs with its notice out, run 6's before its notice (0), and run 4's fast
  # was skipped (its template name).
  fixture_named 3 "shard weights:in_progress::31"
  fixture_notice 31 5
  fixture_named 6 "shard weights:in_progress::61"
  jq -cn '[]' >"$API/check-runs_61_annotations_per_page_100"
  fixture_named 4 "shard weights:completed:success:41" 'fast tier (${{ matrix.tier }} ${{ matrix.shard }}):completed:skipped:42'
  # Run 5's list is cut at 100 jobs, so its fast jobs are past the page: its notice is not read.
  fixture_named 5 "shard weights:completed:success:51"
  jq '.total_count = 101' "$API/actions_runs_5_jobs_filter_latest_per_page_100" >"$BATS_TEST_TMPDIR/j" && mv "$BATS_TEST_TMPDIR/j" "$API/actions_runs_5_jobs_filter_latest_per_page_100"
  run --separate-stderr "$SUBJECT"
  assert_success
  assert_output 40
  # Negative control: before the notice (a workflow from before it), the run plans unseen.
  jq -cn '[]' >"$API/check-runs_11_annotations_per_page_100"
  run --separate-stderr "$SUBJECT"
  assert_success
  assert_output 7
  # A failed annotations read fails the count, as any call does.
  rm "$API/check-runs_11_annotations_per_page_100"
  run --separate-stderr "$SUBJECT"
  assert_failure
}

@test "a run GitHub lists as queued between jobs counts its planned hosted shards" {
  # Run 48226349678 (2026-12-09 04:11Z) read 0 busy while 48226006039, its weights done and its
  # next jobs waiting on the pool, was listed as queued with 39 hosted shards planned.
  fixture_runs 1
  fixture_jobs 1 in_progress:ubuntu-24.04
  fixture_queued 2@60 3 1 4@7200
  # Run 4 has not moved in two hours: stuck, so its notice is not read.
  fixture_named 4 "shard weights:completed:success:41" "fleet front binaries:queued::42"
  fixture_notice 41 30
  fixture_named 2 "shard weights:completed:success:21" "fleet front binaries:queued::22"
  fixture_notice 21 39
  # Run 3 has started no job: it holds nothing.
  jq -cn '{jobs: []}' >"$API/actions_runs_3_jobs_filter_latest_per_page_100"
  run --separate-stderr "$SUBJECT"
  assert_success
  # Run 1 is in both lists and counts once.
  assert_output 40
  # The skipped run is skipped from the queued list too.
  run --separate-stderr "$SUBJECT" 2
  assert_success
  assert_output 1
  # Negative control: off the queued list, run 2 plans unseen.
  fixture_queued 3
  run --separate-stderr "$SUBJECT"
  assert_success
  assert_output 1
  # A failed queued list fails the count, as any call does.
  rm "$API/actions_workflows_tests.yml_runs_status_queued_per_page_100"
  run --separate-stderr "$SUBJECT"
  assert_failure
}

@test "the job names and notice title the count reads are tests.yml's" {
  local wf="$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
  grep -qxF '    name: shard weights' "$wf" || fail "the weights job is not named 'shard weights'"
  grep -qF '    name: fast tier (${{ matrix.tier }} ${{ matrix.shard }})' "$wf" || fail "the fast job's name does not start 'fast tier ('"
  grep -qF '::notice title=hosted shards::' "$wf" || fail "the weights job puts no 'hosted shards' notice"
  grep -qE '^ +checks: read' "$wf" || fail "the weights job cannot read check-run annotations"
}
