#!/usr/bin/env bats
# fleet-bench waits (the native verb, bench/forecast_verbs.rs): per run and runner kind, how long a burst's jobs waited for a runner.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.
# shard-seconds: 6 (estimated at 1.5 s a test: each runs the entry once)

load 'common'
bats_require_minimum_version 1.5.0

# waits_fixture: the job archive and run ledger readers serve two runs inside the window and one after it.
# Run 1: two home shards (waits 30 s and 90 s), one hosted (5 s), one home cancelled unrun, and a job of
# another name (waited 999 s) that is not a shard. Run 2: one hosted shard (40 s), and its attempt 2 a home
# shard no runner has taken (600 s to --to). A Forgejo run is skipped, run 4 has no job detail, run 3 is after --to.
waits_fixture() {
  cat > "$SANDBOX/jobs.json" <<'EOF'
[{"run_id":1,"attempt":1,"created_at":"2026-12-09T05:00:00Z","jobs":[
  {"name":"fast tier (unit 1/2)","kind":"home","runner_name":"pod-a","conclusion":"success","created_at":"2026-12-09T05:00:00Z","started_at":"2026-12-09T05:00:30Z"},
  {"name":"fast tier (unit 2/2)","kind":"home","runner_name":"pod-b","conclusion":"success","created_at":"2026-12-09T05:00:00Z","started_at":"2026-12-09T05:01:30Z"},
  {"name":"fast tier (integ 1/1)","kind":"hosted-linux","runner_name":"GitHub Actions 1","conclusion":"success","created_at":"2026-12-09T05:00:00Z","started_at":"2026-12-09T05:00:05Z"},
  {"name":"fast tier (editors 1/1)","kind":"home","runner_name":null,"conclusion":"cancelled","created_at":"2026-12-09T05:00:00Z","started_at":"2026-12-09T05:10:00Z"},
  {"name":"gate","kind":"home","runner_name":"pod-c","conclusion":"success","created_at":"2026-12-09T05:00:00Z","started_at":"2026-12-09T05:16:39Z"}]},
 {"run_id":2,"attempt":1,"created_at":"2026-12-09T05:05:00Z","jobs":[
  {"name":"fast tier (unit 1/1)","kind":"hosted-linux","runner_name":"GitHub Actions 2","conclusion":"success","created_at":"2026-12-09T05:05:00Z","started_at":"2026-12-09T05:05:40Z"}]},
 {"run_id":2,"attempt":2,"created_at":"2026-12-09T05:50:00Z","jobs":[
  {"name":"fast tier (unit 1/1)","kind":"home","runner_name":null,"conclusion":null,"created_at":"2026-12-09T05:50:00Z","started_at":null}]},
 {"run_id":9,"attempt":1,"forge":"forgejo","created_at":"2026-12-09T05:00:00Z","jobs":[
  {"name":"fast tier (unit 1/1)","kind":"home","runner_name":null,"conclusion":"success","created_at":"2026-12-09T05:00:00Z","started_at":"2026-12-09T05:00:10Z"}]},
 {"run_id":4,"attempt":1,"created_at":"2026-12-09T05:20:00Z","jobs":null},
 {"run_id":3,"attempt":1,"created_at":"2026-12-09T06:30:00Z","jobs":[
  {"name":"fast tier (unit 1/1)","kind":"home","runner_name":"pod-d","conclusion":"success","created_at":"2026-12-09T06:30:00Z","started_at":"2026-12-09T06:50:00Z"}]}]
EOF
  printf '[{"id":1,"branch":"agent-1-x"},{"id":2,"branch":"agent-2-y"}]\n' > "$SANDBOX/runs.json"
  printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$*" > "%s/jobs.args"\ncat "%s/jobs.json"\n' "$SANDBOX" "$SANDBOX" > "$SANDBOX/bin/jobs-stub"
  printf '#!/usr/bin/env bash\ncat "%s/runs.json"\n' "$SANDBOX" > "$SANDBOX/bin/runs-stub"
  chmod +x "$SANDBOX/bin/jobs-stub" "$SANDBOX/bin/runs-stub"
  export BENCH_JOBS_CMD=jobs-stub BENCH_CI_RUNS_CMD=runs-stub
}

@test "waits: per run and kind, the jobs a runner took, the longest wait, the unrun and the queued; then each kind's median and max" {
  waits_fixture
  run "$SUBJECT" waits --repo o/r --from 2026-12-09T04:50:00Z --to 2026-12-09T06:00:00Z
  assert_success
  assert_line 'o/r, jobs "fast tier*", 3 runs, 1 Forgejo runs skipped (their jobs carry no runner)'
  assert_line '1 2026-12-09T05:00:00Z agent-1-x: home 2 max 90 s, 1 unrun; hosted-linux 1 max 5 s'
  assert_line '2 2026-12-09T05:05:00Z agent-2-y: hosted-linux 1 max 40 s'
  assert_line '2/2 2026-12-09T05:50:00Z agent-2-y: home 0 max 600 s, 1 still queued'
  assert_line 'home: 2 runs, longest wait per run median 345 s, max 600 s, 1 unrun, 1 still queued'
  assert_line 'hosted-linux: 2 runs, longest wait per run median 22.5 s, max 40 s'
  refute_output --partial '999'
  refute_output --partial '1200'
  run cat "$SANDBOX/jobs.args"
  assert_output 'o/r --since 2026-12-09T04:50:00Z'
}

@test "waits: --json carries the rows and the per-kind summary; --job picks another job family" {
  waits_fixture
  run "$SUBJECT" waits --json --repo o/r --from 2026-12-09T04:50:00Z --to 2026-12-09T06:00:00Z
  assert_success
  run jq -c '[.runs[0].kinds.home, .kinds["hosted-linux"].max]' <<<"$output"
  assert_output '[{"n":2,"queued":0,"unrun":1,"max":90},40]'
  run "$SUBJECT" waits --repo o/r --job gate --from 2026-12-09T04:50:00Z --to 2026-12-09T06:00:00Z
  assert_line 'home: 1 runs, longest wait per run median 999 s, max 999 s'
}

@test "waits: an unreadable job archive exits 1; a run ledger it cannot read says so and leaves the branch as -" {
  waits_fixture
  BENCH_JOBS_CMD=false run "$SUBJECT" waits --from 2026-12-09T04:50:00Z --to 2026-12-09T06:00:00Z
  assert_failure 1
  assert_output --partial 'the job archive is unreadable'
  BENCH_CI_RUNS_CMD=false run "$SUBJECT" waits --repo o/r --from 2026-12-09T04:50:00Z --to 2026-12-09T06:00:00Z
  assert_success
  assert_line 'fleet-bench: waits: the run ledger is unreadable for o/r, so every branch reads -'
  assert_line '2 2026-12-09T05:05:00Z -: hosted-linux 1 max 40 s'
}

@test "waits: a flag with no value or an unknown flag is a usage error" {
  waits_fixture
  run "$SUBJECT" waits --repo
  assert_failure 2
  assert_output --partial 'usage: fleet-bench waits'
  run "$SUBJECT" waits --nope
  assert_failure 2
}
