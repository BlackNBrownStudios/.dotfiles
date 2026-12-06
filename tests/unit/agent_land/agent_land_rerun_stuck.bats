#!/usr/bin/env bats
# agent-land: a re-run GitHub took but never started (rerun_stuck), and no "checks: green" while the base's required check is missing (green_held).
# gh, git and notes are stubbed; every call lands in calls.log in order. The setup and fixtures are in common.bash beside it.
# shard-seconds: 8

load 'common'

# PR #4530: `gh run rerun --failed` on run 46930091495 set its startedAt to the request and its status to
# queued, but attempt 2 never came; the watch listed only the passed checks and the job list held only
# attempt 1's jobs, done before the request, gate failed among them (2026-12-02, ar-7472).
PASSED_ONLY='[{"name":"shard weights","bucket":"pass","workflow":"shell tests"},{"name":"ui tier","bucket":"pass","workflow":"shell tests"}]'
GATE_RULE='[{"type":"required_status_checks","parameters":{"strict_required_status_checks_policy":false,"required_status_checks":[{"context":"gate"}]}}]'

# stuck_run <seconds ago>: run 46930091495 of shell tests, queued at attempt 1 since that many seconds
stuck_run() { printf '[{"databaseId":46930091495,"status":"queued","workflowName":"shell tests","attempt":1,"startedAt":"%s"}]' "$(date -u -d "-$1 sec" +%FT%TZ)"; }

# run_jobs <json>: what `gh run view <id> --json jobs` prints for any run; every other gh call goes to
# common.bash's stub, which this wraps.
run_jobs() {
  printf '%s\n' "$1" >"$NOTES_FIXTURE/run.jobs"
  [ -f "$NOTES_FIXTURE/gh.main" ] || mv "$NOTES_FIXTURE/gh.script" "$NOTES_FIXTURE/gh.main"
  gh_script <<'EOF'
if [ "$1 $2" = 'run view' ]; then printf 'gh %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"; cat "$NOTES_FIXTURE/run.jobs"; exit 0; fi
. "$NOTES_FIXTURE/gh.main"
EOF
}

# old_jobs: attempt 1's jobs, all completed 40 minutes ago, gate and a rust crate failed
old_jobs() {
  local done
  done=$(date -u -d '-40 min' +%FT%TZ)
  run_jobs "$(printf '{"jobs":[{"name":"shard weights","status":"completed","conclusion":"success","completedAt":"%s"},{"name":"rust (crates)","status":"completed","conclusion":"failure","completedAt":"%s"},{"name":"gate","status":"completed","conclusion":"failure","completedAt":"%s"}]}' "$done" "$done" "$done")"
}

@test "a re-run that never started, past the budget: stops at checks naming the run, the wait and its failed jobs, never green or merged (ar-7472, #4530 replay)" {
  echo "$GATE_RULE" >"$NOTES_FIXTURE/rules.json"
  printf '%s\n' "$PASSED_ONLY" >"$NOTES_FIXTURE/checks.cancelled"
  stuck_run 1800 >"$NOTES_FIXTURE/runs.open"
  old_jobs
  fake_sleep
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: the re-run of shell tests run 46930091495, asked for 30m ago, never started: it is still attempt 1 with no new job, past the 8.5m CI budget, so its failed jobs stand: rust (crates), gate. gh run cancel 46930091495, then gh run rerun 46930091495 --failed'
  refute_output --partial 'checks: green'
  refute_output --partial 'never registered'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "a re-run not started yet inside the budget: it says so and waits, then lands once the new attempt runs and passes (ar-7472)" {
  printf '%s\n' "$PASSED_ONLY" "$PASSED_ONLY" "$PASSED_ONLY" >"$NOTES_FIXTURE/checks.cancelled"
  { stuck_run 60; echo; echo '[{"databaseId":46930091495,"status":"in_progress","workflowName":"shell tests","attempt":2}]'; } >"$NOTES_FIXTURE/runs.open"
  old_jobs
  fake_sleep
  run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'has not started (still attempt 1, no new job); waiting up to 8.5m'
  assert_line 'landed #42'
  run grep -c '^sleep 60$' "$LOG"
  assert_output 2
}

@test "a queued first run whose jobs have not run is no stuck re-run: it lands as before (ar-7472, negative control)" {
  printf '%s\n' "$PASSED_ONLY" >"$NOTES_FIXTURE/checks.cancelled"
  stuck_run 1800 >"$NOTES_FIXTURE/runs.open"
  run_jobs '{"jobs":[{"name":"gate","status":"queued","conclusion":null,"completedAt":null}]}'
  fake_sleep
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'never started'
  refute_output --partial 'has not started'
  assert_line 'landed #42'
}

@test "a timed-out watch whose rollup passes without the required gate is never green: it stops at checks naming gate, never merged (ar-7472)" {
  echo "$GATE_RULE" >"$NOTES_FIXTURE/rules.json"
  twin_rollup "$(twin_entry 'shard weights' 'shell tests' SUCCESS 100 7)" "$(twin_entry 'gate guard' 'gate guard' SUCCESS 101 8)"
  printf '#!/usr/bin/env bash\nexit 124\n' >"$SANDBOX/bin/timeout"
  chmod +x "$SANDBOX/bin/timeout"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: required check gate never registered on the head'
  refute_output --partial 'checks: green'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "a timed-out watch whose rollup passes beside an open re-run lands: a check left IN_PROGRESS keeps its run open (ar-7472 review)" {
  echo "$GATE_RULE" >"$NOTES_FIXTURE/rules.json"
  twin_rollup "$(twin_entry 'gate' 'shell tests' SUCCESS 100 7)"
  echo '[{"databaseId":100,"status":"in_progress","workflowName":"shell tests","attempt":2}]' >"$NOTES_FIXTURE/runs.open"
  printf '#!/usr/bin/env bash\nexit 124\n' >"$SANDBOX/bin/timeout"
  chmod +x "$SANDBOX/bin/timeout"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'green so far'
  assert_line 'checks: green'
  assert_line 'landed #42'
}
