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

# fixture_runs <id>...: the running tests.yml runs
fixture_runs() {
  jq -cn '{workflow_runs: [$ARGS.positional[] | {id: tonumber}]}' --args "$@" >"$API/actions_workflows_tests.yml_runs_status_in_progress_per_page_100"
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
