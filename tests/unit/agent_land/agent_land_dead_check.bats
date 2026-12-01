#!/usr/bin/env bats
# agent-land: --admin and a required check whose app is gone (dead_required).
# The setup and fixtures are in common.bash beside it.

load 'common'

GATE_GUARD_ONLY='[{"name":"gate guard","bucket":"pass","workflow":"gate guard"}]'

@test "--admin and a required check no recent merged PR reported: merges past the dead check after one poll" {
  echo '[{"type":"required_status_checks","parameters":{"strict_required_status_checks_policy":false,"required_status_checks":[{"context":"gate"}]}}]' >"$NOTES_FIXTURE/rules.json"
  echo '[{"statusCheckRollup":[{"name":"gate guard"}]},{"statusCheckRollup":[{"context":"other"}]}]' >"$NOTES_FIXTURE/recent.json"
  for _ in 1 2 3 4; do echo "$GATE_GUARD_ONLY"; done >"$NOTES_FIXTURE/checks.cancelled"
  fake_sleep
  AGENT_CALLER_FAKE='{"kind":"human"}' AGENT_LAND_CHECKS_FIRST_RUN_TRIES=2 run "$LAND" 42 --item ship --admin
  assert_success
  assert_line 'checks: origin/main requires gate, which none of its last 10 merged PRs reported (a removed app); --admin merges past it'
  assert_line 'landed #42'
  run grep -c '^sleep 60$' "$LOG"
  assert_output 1
}

@test "no --admin and a dead required check: still waits and stops at checks" {
  echo '[{"type":"required_status_checks","parameters":{"strict_required_status_checks_policy":false,"required_status_checks":[{"context":"gate"}]}}]' >"$NOTES_FIXTURE/rules.json"
  echo '[{"statusCheckRollup":[{"name":"gate guard"}]}]' >"$NOTES_FIXTURE/recent.json"
  for _ in 1 2 3 4; do echo "$GATE_GUARD_ONLY"; done >"$NOTES_FIXTURE/checks.cancelled"
  fake_sleep
  AGENT_LAND_CHECKS_FIRST_RUN_TRIES=2 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: required check gate never registered on the head'
  run grep -c '^gh pr merge' "$LOG"
  assert_output 0
}

@test "--admin and a required check recent merged PRs did report: still waits and stops at checks" {
  echo '[{"type":"required_status_checks","parameters":{"strict_required_status_checks_policy":false,"required_status_checks":[{"context":"gate"}]}}]' >"$NOTES_FIXTURE/rules.json"
  echo '[{"statusCheckRollup":[{"name":"gate"}]}]' >"$NOTES_FIXTURE/recent.json"
  for _ in 1 2 3 4; do echo "$GATE_GUARD_ONLY"; done >"$NOTES_FIXTURE/checks.cancelled"
  fake_sleep
  AGENT_CALLER_FAKE='{"kind":"human"}' AGENT_LAND_CHECKS_FIRST_RUN_TRIES=2 run "$LAND" 42 --item ship --admin
  assert_failure 1
  assert_output --partial 'checks failed: required check gate never registered on the head'
  run grep -c '^gh pr merge' "$LOG"
  assert_output 0
}
