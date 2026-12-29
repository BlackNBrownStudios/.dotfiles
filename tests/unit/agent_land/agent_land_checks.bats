#!/usr/bin/env bats
# agent-land: the checks step: waiting on a first run, cancelled and failed checks against newer runs, required checks.
# gh, git and notes are stubbed; every call lands in calls.log in order. The setup and fixtures are in common.bash beside it.
# shard-seconds: 48 (split from the old agent_land.bats and agent_land_part2.bats, pro rata to their measured seconds)

load 'common'

@test "a failing PR check stops before the after-gate fetch and the merge, naming the check" {
  printf 'Checks\tfail\t1m\n' >"$NOTES_FIXTURE/checks.out"
  printf 'Checks\n' >"$NOTES_FIXTURE/checks.failed"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: Checks'
  run grep -c 'pr merge\|^notes' <(not_recorded)
  assert_output 0
  # head_checks_live's fetch, then catch_up before's; catch_up after's never runs
  run grep -c '^git -C . fetch -q ' "$LOG"
  assert_output 2
}

@test "a red whose job lost its runner names the machine and its boot after the check (ar-7471)" {
  printf 'Checks\tfail\t1m\n' >"$NOTES_FIXTURE/checks.out"
  printf 'Checks\n' >"$NOTES_FIXTURE/checks.failed"
  printf '%s\n' '{"statusCheckRollup":[{"name":"Checks","workflowName":"Checks","status":"COMPLETED","conclusion":"FAILURE","detailsUrl":"https://github.com/o/r/actions/runs/1/job/137130856490"}]}' >"$NOTES_FIXTURE/checks.rollup"
  # ci-lost-runner: logs its args, prints its line (ci_lost_runner.bats tests what it reads)
  printf '%s\n' '#!/bin/bash' 'echo "$*" >>"$NOTES_FIXTURE/lost.args"' 'echo "rust: lost its runner arc-a on deskslim-1, which rebooted at Dec 2 09:04 (5m ago) while the job ran"' >"$BATS_TEST_TMPDIR/lost"
  chmod +x "$BATS_TEST_TMPDIR/lost"
  LOST_RUNNER_BIN="$BATS_TEST_TMPDIR/lost" run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: Checks; rust: lost its runner arc-a on deskslim-1, which rebooted at Dec 2 09:04 (5m ago) while the job ran'
  assert_equal "$(cat "$NOTES_FIXTURE/lost.args")" 'o/r 137130856490'
}

# A merge-up push opens its workflows' runs one by one: the watch listed only gate guard, read green, no
# run was open for rerun_pending to see, and GitHub refused the merge on the required gate (#3671, ar-6328).
GATE_GUARD_ONLY='[{"name":"gate guard","bucket":"pass","workflow":"gate guard"}]'

GATE_LISTED='[{"name":"gate guard","bucket":"pass","workflow":"gate guard"},{"name":"gate","bucket":"pass","workflow":"shell tests"}]'

@test "a green watch that lists no check branch protection requires: it waits the same (ar-6328)" {
  echo '{"required_status_checks":{"strict":false,"contexts":["gate"]}}' >"$NOTES_FIXTURE/protection.json"
  printf '%s\n' "$GATE_GUARD_ONLY" "$GATE_LISTED" >"$NOTES_FIXTURE/checks.cancelled"
  fake_sleep
  AGENT_LAND_CHECKS_FIRST_RUN_TRIES=5 run "$LAND" 42 --item ship
  assert_success
  assert_line 'checks: green so far, but origin/main requires gate, which the head has not registered yet; waiting on it'
  assert_line 'landed #42'
}

@test "a watch that times out with checks still pending stops at the overall wait bound (ar-4595)" {
  printf '%s\n' '{"statusCheckRollup":[{"name":"Checks (docs)","workflowName":"Checks","status":"IN_PROGRESS","conclusion":null,"detailsUrl":"https://github.com/o/r/actions/runs/1/job/137130856490"}]}' >"$NOTES_FIXTURE/checks.rollup"
  printf '#!/usr/bin/env bash\nexit 124\n' >"$SANDBOX/bin/timeout"
  chmod +x "$SANDBOX/bin/timeout"
  AGENT_LAND_CHECKS_WAIT_TIMEOUT=1 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'the watch timed out with checks still pending; continuing'
  assert_output --partial 'checks failed: timed out waiting for checks after 1s'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

# The checks wait is a plain `gh pr checks`, which the gh wrapper routes to the App, every 60s while one is
# pending: a `gh pr checks --watch` is never routed and spent 4 GraphQL calls per 30s of the human's budget.
@test "checks pending for two reads, then green: read every 60s, never with --watch, and it lands" {
  printf '%s\n' pending pending green >"$NOTES_FIXTURE/checks.seq"
  clock_sleep
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'checks: green'
  assert_line 'landed #42'
  run grep -c 'pr checks 42$' "$LOG"
  assert_output 3
  run grep -c -- '--watch' "$LOG"
  assert_output 0
  run grep '^sleep' "$LOG"
  assert_output $'sleep 60\nsleep 60'
}

@test "a check that fails while others are pending stops at checks at that read, naming it" {
  printf '%s\n' pending $'Checks\tfail\t1m' >"$NOTES_FIXTURE/checks.seq"
  printf 'Checks\n' >"$NOTES_FIXTURE/checks.failed"
  clock_sleep
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: Checks'
  run grep -c 'pr checks 42$' "$LOG"
  assert_output 2
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "checks still pending at CHECKS_WATCH_TIMEOUT end the wait at the bound (124), then the rollup's conclusion decides" {
  printf 'pending\n%.0s' 1 2 3 4 5 >"$NOTES_FIXTURE/checks.seq"
  printf '%s\n' '{"statusCheckRollup":[{"name":"Checks (docs)","workflowName":"Checks","status":"COMPLETED","completedAt":"2026-11-22T10:00:00Z","conclusion":"SUCCESS","detailsUrl":"https://github.com/o/r/actions/runs/1/job/137130856490"}]}' >"$NOTES_FIXTURE/checks.rollup"
  clock_sleep
  AGENT_LAND_CHECKS_WATCH_TIMEOUT=150 run "$LAND" 42 --item ship
  assert_success
  assert_line 'checks: green'
  assert_line 'landed #42'
  # 150s: reads at 0, 60 and 120, the last sleep cut to the 30s left, then the bound
  run grep -c 'pr checks 42$' "$LOG"
  assert_output 3
  run grep '^sleep' "$LOG"
  assert_output $'sleep 60\nsleep 60\nsleep 30'
  run grep -c 'pr view 42 --json statusCheckRollup' "$LOG"
  assert_output 1
}
