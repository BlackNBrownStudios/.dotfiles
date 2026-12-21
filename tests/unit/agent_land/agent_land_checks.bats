#!/usr/bin/env bats
# agent-land: the checks step: waiting on a first run, cancelled and failed checks against newer runs, required checks, Forgejo statuses, and the handoff when the wait outlasts the cache.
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

@test "no checks reported: polled a bounded number of times, then it lands" {
  printf "no checks reported on the 'x' branch\n" >"$NOTES_FIXTURE/checks.out"
  # A land that lands on the local gate does not take the first-run wait.
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=3 AGENT_LAND_CHECKS_FIRST_RUN_TRIES=5 run "$LAND" 42 --item ship
  assert_success
  assert_line --index 3 'checks: none reported'
  run grep -c 'pr checks 42$' "$LOG"
  assert_output 3
}

# ar-1375: #1710's first run came 213s after gh pr create, past the CHECKS_TRIES reads, and a tier-3
# land refused "none reported" for a run that did not exist yet.
@test "no checks reported yet on a land that would refuse: it waits for the head's first run, then lands on its green" {
  for _ in 1 2 3 4; do printf "no checks reported on the 'x' branch\n"; done >"$NOTES_FIXTURE/checks.seq"
  echo green >>"$NOTES_FIXTURE/checks.seq"
  fake_sleep
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_QUEUED_POLL=7 AGENT_LAND_CHECKS_TRIES=2 AGENT_LAND_CHECKS_FIRST_RUN_TRIES=5 run "$LAND" 42 --item ship --ran-checks
  assert_success
  assert_line 'checks: none reported yet, which this land would refuse; waiting up to 5 x 7s for the head'"'"'s first run'
  assert_line 'landed #42'
  run grep -c 'pr checks 42$' "$LOG"
  assert_output 5
  # One CHECKS_POLL sleep inside CHECKS_TRIES, then the queued cadence.
  run grep '^sleep' "$LOG"
  assert_output "$(printf 'sleep 0\nsleep 7\nsleep 7\nsleep 7')"
}

@test "no first run within the first-run wait: stops at checks after CHECKS_TRIES plus that many reads" {
  printf "no checks reported on the 'x' branch\n" >"$NOTES_FIXTURE/checks.out"
  fake_sleep
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_QUEUED_POLL=7 AGENT_LAND_CHECKS_TRIES=2 AGENT_LAND_CHECKS_FIRST_RUN_TRIES=3 run "$LAND" 42 --item ship --ran-checks
  assert_failure 1
  assert_output --partial 'checks failed: none reported, and --ran-checks lands only on checks that ran green'
  run grep -c 'pr checks 42$' "$LOG"
  assert_output 5
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "the #1710 case: a tier-3 land whose PR's first run registers late waits for it and lands on its green" {
  ITEM_PROJECT=agent-runtime item prune 'human'
  printf 'The change.\n\nReview: /code-review high, 2 findings fixed\nRemoved: none, a test body\n' >"$NOTES_FIXTURE/body"
  for _ in 1 2 3; do printf "no checks reported on the 'x' branch\n"; done >"$NOTES_FIXTURE/checks.seq"
  echo green >>"$NOTES_FIXTURE/checks.seq"
  fake_sleep
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_QUEUED_POLL=7 AGENT_LAND_CHECKS_TRIES=2 AGENT_LAND_CHECKS_FIRST_RUN_TRIES=5 run "$LAND" 42 --item prune
  assert_success
  assert_line --partial 'checks: none reported yet, which this land would refuse'
  assert_line 'landed #42'
}

@test "a head with no workflow files gets no first-run wait: a land that refuses none refuses after CHECKS_TRIES" {
  printf "no checks reported on the 'x' branch\n" >"$NOTES_FIXTURE/checks.out"
  touch "$NOTES_FIXTURE/no.workflows"
  fake_sleep
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_QUEUED_POLL=7 AGENT_LAND_CHECKS_TRIES=2 AGENT_LAND_CHECKS_FIRST_RUN_TRIES=5 run "$LAND" 42 --item ship --ran-checks
  assert_failure 1
  assert_output --partial 'checks failed: none reported, and --ran-checks lands only on checks that ran green'
  refute_output --partial 'none reported yet'
  run grep -c 'pr checks 42$' "$LOG"
  assert_output 2
}

# home-config PR #1521, head 1fbd16c8 (2026-11-25): run 5864 went green, then a re-run of the older run
# 5863 posted its red zomboid-scripts last, and the combined status read that red (ar-5884)
fj_runs() {   # <run> <status> posted first, then <run> <status> posted last, for zomboid-scripts
  jq -cn --arg r1 "$1" --arg s1 "$2" --arg r2 "$3" --arg s2 "$4" '[
    {id: 30, status: "pending", context: "checks / zomboid-scripts (pull_request)", target_url: "/o/r/actions/runs/\($r1)/jobs/1"},
    {id: 47, status: $s1, context: "checks / zomboid-scripts (pull_request)", target_url: "/o/r/actions/runs/\($r1)/jobs/1"},
    {id: 48, status: "success", context: "checks / nut-replay (pull_request)", target_url: "/o/r/actions/runs/5864/jobs/4"},
    {id: 56, status: $s2, context: "checks / zomboid-scripts (pull_request)", target_url: "/o/r/actions/runs/\($r2)/jobs/1"}]' >"$NOTES_FIXTURE/fj.status"
}

@test "Forgejo: a stale run's red posted after the newer run's green on the same head reads green and lands" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  fj_runs 5864 success 5863 failure
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'checks: green'
  run grep -c 'POST pulls/42/merge' "$LOG"
  assert_output 1
}

@test "Forgejo: a red in the newest run fails checks naming its context, though an older run's green posted last" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  fj_runs 5864 failure 5863 success
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: checks / zomboid-scripts (pull_request)'
  run grep -c 'pulls/42/merge' "$LOG"
  assert_output 0
}

@test "Forgejo: a red on the second statuses page fails checks naming it; a full first page is read on" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  jq -cn '[range(100; 50; -1) | {id: ., status: "success", context: "c\(.)", target_url: "/o/r/actions/runs/9/jobs/\(.)"}]' >"$NOTES_FIXTURE/fj.status"
  echo '[{"id":3,"status":"failure","context":"late","target_url":"/o/r/actions/runs/9/jobs/0"}]' >"$NOTES_FIXTURE/fj.status.2"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: late'
  run grep -c '^curl GET commits/.*/statuses?limit=50&page=[12]$' "$LOG"
  assert_output 2
}

@test "Forgejo: a status with no Actions run counts only its newest post, though each post has its own URL" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  echo '[{"id":1,"status":"failure","context":"ci/build","target_url":"https://ci.example/builds/10"},{"id":2,"status":"success","context":"ci/build","target_url":"https://ci.example/builds/11"}]' >"$NOTES_FIXTURE/fj.status"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'checks: green'
}

@test "Forgejo: a land that would refuse none waits for the head's first status, then stops at checks" {
  forgejo
  printf 'https://forgejo.example/o/r.git\n' >"$NOTES_FIXTURE/origin.url"
  echo '[]' >"$NOTES_FIXTURE/fj.status"
  fake_sleep
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_QUEUED_POLL=7 AGENT_LAND_CHECKS_TRIES=2 AGENT_LAND_CHECKS_FIRST_RUN_TRIES=2 run "$LAND" 42 --item ship --ran-checks
  assert_failure 1
  assert_output --partial 'checks: none reported yet, which this land would refuse'
  assert_output --partial 'checks failed: none reported, and --ran-checks lands only on checks that ran green'
  run grep -c '^curl GET commits/.*/status' "$LOG"
  assert_output 4
  run grep '^sleep' "$LOG"
  assert_output "$(printf 'sleep 0\nsleep 7\nsleep 7')"
}

@test "no checks reported with --ran-checks (a direct run's landing, which no review backs): stops at checks, as tier 3 does" {
  printf "no checks reported on the 'x' branch\n" >"$NOTES_FIXTURE/checks.out"
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=2 run "$LAND" 42 --item ship --ran-checks
  assert_failure 1
  assert_output --partial 'checks failed: none reported, and --ran-checks lands only on checks that ran green'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "no checks reported on a base whose protection requires checks: stops at checks, never tries the merge" {
  printf "no checks reported on the 'x' branch\n" >"$NOTES_FIXTURE/checks.out"
  echo '{"required_status_checks":{"strict":false,"contexts":["Checks"]}}' >"$NOTES_FIXTURE/protection.json"
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=2 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: none reported on the head, and origin/main requires checks'
  run grep -c '^gh pr merge' "$LOG"
  assert_output 0
}

@test "no checks reported on a base whose ruleset requires checks: stops at checks without reading protection" {
  printf "no checks reported on the 'x' branch\n" >"$NOTES_FIXTURE/checks.out"
  echo '[{"type":"required_status_checks","parameters":{"strict_required_status_checks_policy":true,"required_status_checks":[{"context":"Checks"}]}}]' >"$NOTES_FIXTURE/rules.json"
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=1 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'origin/main requires checks, so GitHub would refuse the merge'
  run grep -c 'branches/main/protection\|^gh pr merge' "$LOG"
  assert_output 0
}

@test "no checks reported on a base that requires up-to-date branches but names no check: it lands" {
  printf "no checks reported on the 'x' branch\n" >"$NOTES_FIXTURE/checks.out"
  echo '{"required_status_checks":{"strict":true,"contexts":[],"checks":[]}}' >"$NOTES_FIXTURE/protection.json"
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=1 run "$LAND" 42 --item ship
  assert_success
  assert_line --index 3 'checks: none reported'
}

@test "no checks reported while an Actions run is queued: it keeps waiting past the bound" {
  printf "no checks reported on the 'x' branch\n" >"$NOTES_FIXTURE/checks.out"
  printf '1\n1\n1\n' >"$NOTES_FIXTURE/runs.queued"
  printf '#!/bin/sh\necho "sleep $1" >>"$NOTES_FIXTURE/calls.log"\n' >"$SANDBOX/bin/sleep"
  chmod +x "$SANDBOX/bin/sleep"
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=2 run "$LAND" 42 --item ship
  assert_success
  # 3 polls see a queued run (the bound never counts), then 2 more see none
  run grep -c 'pr checks 42$' "$LOG"
  assert_output 5
  # a queued run is re-read a minute apart, not at the no-checks cadence (ar-1345)
  run grep '^sleep' "$LOG"
  assert_output $'sleep 60\nsleep 60\nsleep 60\nsleep 0'
}

@test "a cancelled check while a newer run of its workflow goes on: it waits, then lands on that run's green" {
  printf '%s\n' "$CANCELLED" >"$NOTES_FIXTURE/checks.cancelled"
  printf '%s\n' '[{"status":"in_progress","workflowName":"Checks"}]' >"$NOTES_FIXTURE/runs.open"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'checks: cancelled: Checks; waiting on the newer run of its workflow on the head'
  assert_line 'checks: green'
  assert_line 'landed #42'
  run grep -c 'pr checks 42$' "$LOG"
  assert_output 2
  run grep '^sleep' "$LOG"
  assert_output 'sleep 60'
}

@test "a cancelled check with no run of its workflow left: read a bounded number of times, then stops at checks, never merges" {
  printf '%s\n' "$CANCELLED" "$CANCELLED" >"$NOTES_FIXTURE/checks.cancelled"
  # an open run of another workflow is not the cancelled check's replacement
  printf '%s\n' '[{"status":"queued","workflowName":"Deploy"}]' '[{"status":"queued","workflowName":"Deploy"}]' >"$NOTES_FIXTURE/runs.open"
  fake_sleep
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=2 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: cancelled: Checks, and no run of its workflow is left on the head to replace it'
  refute_line 'checks: green'
  run grep -c 'pr checks 42$' "$LOG"
  assert_output 2
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "a cancelled check whose replacement registers during the bounded reads: it lands on that run's green" {
  printf '%s\n' "$CANCELLED" >"$NOTES_FIXTURE/checks.cancelled"
  fake_sleep
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=3 run "$LAND" 42 --item ship
  assert_success
  assert_line 'landed #42'
  run grep '^sleep' "$LOG"
  assert_output 'sleep 0'
}

# gh run rerun --failed, then agent-land a second later: the watch listed only the passed jobs, read
# green, and GitHub refused the merge BLOCKED (dotfiles#3546, run 45643023619, 2026-11-25, ar-6084).
RERUN_GAP='[{"name":"shard weights","bucket":"pass","workflow":"shell tests"},{"name":"ui tier","bucket":"pass","workflow":"shell tests"}]'

@test "a green watch while a re-run of its workflow has no check yet: it waits, then lands on the re-run's green (ar-6084)" {
  printf '%s\n' "$RERUN_GAP" >"$NOTES_FIXTURE/checks.cancelled"
  printf '%s\n' '[{"status":"queued","workflowName":"shell tests","attempt":2}]' >"$NOTES_FIXTURE/runs.open"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'checks: green so far, but a run on the head has no check for its jobs yet (a re-run, or a workflow with none listed); waiting on it'
  assert_line 'landed #42'
  run grep -c 'pr checks 42$' "$LOG"
  assert_output 2
  run grep '^sleep' "$LOG"
  assert_output 'sleep 60'
  [ "$(grep -n 'pr checks 42$' "$LOG" | tail -1 | cut -d: -f1)" -lt "$(grep -n 'gh pr merge 42' "$LOG" | cut -d: -f1)" ]
}

@test "a green watch while a run of a workflow no check lists is pending: it waits, then lands (ar-6084)" {
  printf '%s\n' '[{"name":"gate guard","bucket":"pass","workflow":"gate guard"}]' >"$NOTES_FIXTURE/checks.cancelled"
  printf '%s\n' '[{"status":"pending","workflowName":"shell tests","attempt":1},{"status":"completed","conclusion":"success","workflowName":"gate guard","attempt":1}]' >"$NOTES_FIXTURE/runs.open"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'checks: green so far, but a run on the head has no check for its jobs yet (a re-run, or a workflow with none listed); waiting on it'
  assert_line 'landed #42'
  run grep -c 'pr checks 42$' "$LOG"
  assert_output 2
}

# A merge-up push opens its workflows' runs one by one: the watch listed only gate guard, read green, no
# run was open for rerun_pending to see, and GitHub refused the merge on the required gate (#3671, ar-6328).
GATE_GUARD_ONLY='[{"name":"gate guard","bucket":"pass","workflow":"gate guard"}]'

GATE_LISTED='[{"name":"gate guard","bucket":"pass","workflow":"gate guard"},{"name":"gate","bucket":"pass","workflow":"shell tests"}]'

@test "a green watch that lists no check a ruleset requires: it waits for the head to register it, then lands (ar-6328)" {
  echo '[{"type":"required_status_checks","parameters":{"strict_required_status_checks_policy":false,"required_status_checks":[{"context":"gate"}]}}]' >"$NOTES_FIXTURE/rules.json"
  printf '%s\n' "$GATE_GUARD_ONLY" "$GATE_GUARD_ONLY" "$GATE_LISTED" >"$NOTES_FIXTURE/checks.cancelled"
  fake_sleep
  AGENT_LAND_CHECKS_FIRST_RUN_TRIES=5 run "$LAND" 42 --item ship
  assert_success
  assert_line 'checks: green so far, but origin/main requires gate, which the head has not registered yet; waiting on it'
  assert_line 'landed #42'
  run grep -c 'pr checks 42$' "$LOG"
  assert_output 3
  run grep -c '^sleep 60$' "$LOG"
  assert_output 2
  [ "$(grep -n 'pr checks 42$' "$LOG" | tail -1 | cut -d: -f1)" -lt "$(grep -n 'gh pr merge 42' "$LOG" | cut -d: -f1)" ]
}

@test "a green watch that lists no check branch protection requires: it waits the same (ar-6328)" {
  echo '{"required_status_checks":{"strict":false,"contexts":["gate"]}}' >"$NOTES_FIXTURE/protection.json"
  printf '%s\n' "$GATE_GUARD_ONLY" "$GATE_LISTED" >"$NOTES_FIXTURE/checks.cancelled"
  fake_sleep
  AGENT_LAND_CHECKS_FIRST_RUN_TRIES=5 run "$LAND" 42 --item ship
  assert_success
  assert_line 'checks: green so far, but origin/main requires gate, which the head has not registered yet; waiting on it'
  assert_line 'landed #42'
}

@test "a required check the head never registers: stops at checks naming it after CHECKS_FIRST_RUN_TRIES waits, never the merge (ar-6328)" {
  echo '[{"type":"required_status_checks","parameters":{"strict_required_status_checks_policy":false,"required_status_checks":[{"context":"gate"}]}}]' >"$NOTES_FIXTURE/rules.json"
  for _ in 1 2 3 4; do echo "$GATE_GUARD_ONLY"; done >"$NOTES_FIXTURE/checks.cancelled"
  fake_sleep
  AGENT_LAND_CHECKS_FIRST_RUN_TRIES=2 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: required check gate never registered on the head'
  run grep -c '^gh pr merge' "$LOG"
  assert_output 0
}

@test "a required check unlisted while a run on the head is open: that run is waited on first, without spending the registration tries (ar-6328 review)" {
  echo '[{"type":"required_status_checks","parameters":{"strict_required_status_checks_policy":false,"required_status_checks":[{"context":"gate"}]}}]' >"$NOTES_FIXTURE/rules.json"
  printf '%s\n' "$GATE_GUARD_ONLY" "$GATE_GUARD_ONLY" "$GATE_LISTED" >"$NOTES_FIXTURE/checks.cancelled"
  printf '%s\n' '[{"status":"queued","workflowName":"shell tests","attempt":1}]' >"$NOTES_FIXTURE/runs.open"
  fake_sleep
  AGENT_LAND_CHECKS_FIRST_RUN_TRIES=1 run "$LAND" 42 --item ship
  assert_success
  assert_line 'landed #42'
}

@test "a green watch whose head lists every required check lands with no extra wait (ar-6328)" {
  echo '[{"type":"required_status_checks","parameters":{"strict_required_status_checks_policy":false,"required_status_checks":[{"context":"gate"}]}}]' >"$NOTES_FIXTURE/rules.json"
  printf '%s\n' "$GATE_LISTED" >"$NOTES_FIXTURE/checks.cancelled"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'has not registered yet'
  run grep -c 'pr checks 42$' "$LOG"
  assert_output 1
}

@test "a check that registers pending after a green watch is watched again, never green (ar-6084 review)" {
  printf '%s\n' '[{"name":"gate guard","bucket":"pass","workflow":"gate guard"},{"name":"gate","bucket":"pending","workflow":"shell tests"}]' >"$NOTES_FIXTURE/checks.cancelled"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'landed #42'
  run grep -c 'pr checks 42$' "$LOG"
  assert_output 2
  [ "$(grep -n 'pr checks 42$' "$LOG" | tail -1 | cut -d: -f1)" -lt "$(grep -n 'gh pr merge 42' "$LOG" | cut -d: -f1)" ]
}

@test "a green watch beside a first attempt of its own workflow or a run waiting on approval lands at once; a failed runs read is never green (ar-6084)" {
  printf '%s\n' "$RERUN_GAP" >"$NOTES_FIXTURE/checks.cancelled"
  # a push run of its own held by concurrency, another workflow's run waiting on an environment, its own completed re-run
  printf '%s\n' '[{"status":"pending","workflowName":"shell tests","attempt":1},{"status":"waiting","workflowName":"Deploy","attempt":1},{"status":"completed","conclusion":"success","workflowName":"shell tests","attempt":2}]' >"$NOTES_FIXTURE/runs.open"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'green so far'
  assert_line 'landed #42'
  run grep -c '^sleep' "$LOG"
  assert_output 0
  : >"$LOG"
  printf 'OPEN\n' >"$NOTES_FIXTURE/state"
  printf '%s\n' "$RERUN_GAP" >"$NOTES_FIXTURE/checks.cancelled"
  printf '%s\n' 'ERR gh: API rate limit exceeded (HTTP 403)' >"$NOTES_FIXTURE/runs.open"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: reading the runs on the head: gh: API rate limit exceeded (HTTP 403)'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "a cancelled check of an older run of its workflow on the head is no verdict: it lands on the newer run's green (ar-3095)" {
  printf '%s\n' "$TWIN_CANCELLED" >"$NOTES_FIXTURE/checks.cancelled"
  twin_rollup "$TWIN_TEMPLATE" "$TWIN_OLD_GATE" "$TWIN_NEW_GATE" "$TWIN_NEW_FAST"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'checks: green (cancelled: fast tier (${{ matrix.tier }} ${{ matrix.shard }}), a matrix job of an older run of its workflow on the head)'
  assert_line 'landed #42'
  run grep -c 'pr checks 42$' "$LOG"
  assert_output 1
  run grep -c '^sleep' "$LOG"
  assert_output 0
}

@test "a cancelled check of its workflow's newest run on the head stays the verdict, whatever another workflow's newer run did (ar-3095)" {
  printf '%s\n' "$TWIN_CANCELLED" >"$NOTES_FIXTURE/checks.cancelled"
  twin_rollup "$TWIN_TEMPLATE" "$(twin_entry 'fast tier (unit 1)' 'shell tests' SUCCESS 100 11)" "$(twin_entry deploy Deploy SUCCESS 101 12)"
  fake_sleep
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=1 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: cancelled: fast tier (${{ matrix.tier }} ${{ matrix.shard }}), and no run of its workflow is left on the head to replace it'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "a cancelled matrix job of an older run whose newer run has no job matching its template stays the verdict (ar-3095)" {
  printf '%s\n' "$TWIN_CANCELLED" >"$NOTES_FIXTURE/checks.cancelled"
  # the newer run is another event's, with only its gate: nothing in it replaced the matrix job
  twin_rollup "$TWIN_TEMPLATE" "$TWIN_NEW_GATE" "$(twin_entry 'fast tierX' 'shell tests' SUCCESS 101 13)"
  fake_sleep
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=1 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: cancelled: fast tier (${{ matrix.tier }} ${{ matrix.shard }}), and no run of its workflow is left on the head'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "a cancelled check the rollup does not list is never green on the rollup (ar-3095)" {
  printf '%s\n' '[{"name":"lint","bucket":"cancel","workflow":"shell tests"}]' >"$NOTES_FIXTURE/checks.cancelled"
  twin_rollup "$TWIN_NEW_GATE" "$TWIN_NEW_FAST"
  fake_sleep
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=1 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: cancelled: lint, and no run of its workflow is left on the head'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "after a watch timeout, the older twin run's cancelled jobs and failed gate are no verdict (ar-3095)" {
  twin_rollup "$TWIN_TEMPLATE" "$TWIN_OLD_GATE" "$TWIN_NEW_GATE" "$TWIN_NEW_FAST"
  printf '#!/usr/bin/env bash\nexit 124\n' >"$SANDBOX/bin/timeout"
  chmod +x "$SANDBOX/bin/timeout"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'checks: green'
  assert_line 'landed #42'
}

@test "after a watch timeout, a failed check of an older run that no newer entry shares a name with stays red (ar-3095)" {
  twin_rollup "$(twin_entry 'only in the old run' 'shell tests' FAILURE 100 7)" "$TWIN_NEW_GATE" "$TWIN_NEW_FAST"
  printf '#!/usr/bin/env bash\nexit 124\n' >"$SANDBOX/bin/timeout"
  chmod +x "$SANDBOX/bin/timeout"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: only in the old run'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "a failed check with a run of its workflow and event created after it (startedAt still zero): it waits, then lands on that run's green" {
  printf 'Checks\tfail\t1m\n' >"$NOTES_FIXTURE/checks.seq"
  echo green >>"$NOTES_FIXTURE/checks.seq"
  printf 'Checks\n' >"$NOTES_FIXTURE/checks.failed"
  printf '%s\n' "$STALE" >"$NOTES_FIXTURE/checks.stale"
  printf '%s\n' '[{"status":"queued","workflowName":"Checks","event":"pull_request","createdAt":"2026-11-21T15:32:03Z","startedAt":"0001-01-01T00:00:00Z"}]' >"$NOTES_FIXTURE/runs.open"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'checks: failed: Checks; waiting on the newer run of its workflow on the head'
  assert_line 'landed #42'
  run grep -c 'pr checks 42$' "$LOG"
  assert_output 2
  run grep '^sleep' "$LOG"
  assert_output 'sleep 60'
}

@test "a failed check with a newer run of its workflow and event opened before it failed: the higher run id waits, then lands on that run's green" {
  printf 'Checks\tfail\t1m\n' >"$NOTES_FIXTURE/checks.seq"
  echo green >>"$NOTES_FIXTURE/checks.seq"
  printf 'Checks\n' >"$NOTES_FIXTURE/checks.failed"
  printf '%s\n' "$STALE_LINKED" >"$NOTES_FIXTURE/checks.stale"
  printf '%s\n' '[{"databaseId":44993676563,"status":"in_progress","workflowName":"Checks","event":"pull_request","createdAt":"2026-11-22T06:25:44Z","startedAt":"2026-11-22T06:25:44Z"}]' >"$NOTES_FIXTURE/runs.open"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'checks: failed: Checks; waiting on the newer run of its workflow on the head'
  assert_line 'landed #42'
  run grep -c 'pr checks 42$' "$LOG"
  assert_output 2
}

@test "a failed check whose only open run is the one its link names: the run id is no newer run, it stops at checks" {
  printf 'Checks\tfail\t1m\n' >"$NOTES_FIXTURE/checks.out"
  printf 'Checks\n' >"$NOTES_FIXTURE/checks.failed"
  printf '%s\n' "$STALE_LINKED" >"$NOTES_FIXTURE/checks.stale"
  printf '%s\n' '[{"databaseId":44993658091,"status":"in_progress","workflowName":"Checks","event":"pull_request","createdAt":"2026-11-22T06:25:30Z","startedAt":"2026-11-22T06:25:30Z"},{"databaseId":44993700000,"status":"queued","workflowName":"Checks","event":"schedule","createdAt":"2026-11-22T06:25:50Z","startedAt":"2026-11-22T06:25:50Z"}]' >"$NOTES_FIXTURE/runs.open"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: Checks'
  refute_output --partial 'waiting on the newer run'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "a failed check with no Actions run in its link: a higher-id open run created before it is no newer run, it stops at checks" {
  printf 'Checks\tfail\t1m\n' >"$NOTES_FIXTURE/checks.out"
  printf 'Checks\n' >"$NOTES_FIXTURE/checks.failed"
  printf '%s\n' '[{"name":"Checks","bucket":"fail","workflow":"Checks","event":"pull_request","completedAt":"2026-11-22T06:26:12Z","link":""}]' >"$NOTES_FIXTURE/checks.stale"
  printf '%s\n' '[{"databaseId":44993676563,"status":"in_progress","workflowName":"Checks","event":"pull_request","createdAt":"2026-11-22T06:25:44Z","startedAt":"2026-11-22T06:25:44Z"}]' >"$NOTES_FIXTURE/runs.open"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: Checks'
  refute_output --partial 'waiting on the newer run'
}

@test "a failed check whose open runs are the one it failed in, another event's or another workflow's: it stops at checks, never merges" {
  printf 'Checks\tfail\t1m\n' >"$NOTES_FIXTURE/checks.out"
  printf 'Checks\n' >"$NOTES_FIXTURE/checks.failed"
  printf '%s\n' "$STALE" >"$NOTES_FIXTURE/checks.stale"
  printf '%s\n' '[{"status":"in_progress","workflowName":"Checks","event":"pull_request","createdAt":"2026-11-21T15:02:38Z","startedAt":"2026-11-21T15:02:38Z"},{"status":"queued","workflowName":"Checks","event":"schedule","createdAt":"2026-11-21T15:10:00Z","startedAt":"2026-11-21T15:10:00Z"},{"status":"queued","workflowName":"Tests","event":"pull_request","createdAt":"2026-11-21T15:32:03Z","startedAt":"2026-11-21T15:32:03Z"}]' >"$NOTES_FIXTURE/runs.open"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: Checks'
  refute_output --partial 'waiting on the newer run'
  run grep -c 'pr checks 42$' "$LOG"
  assert_output 1
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "a failed read of the head's runs behind a failed check: a lost connection reads again, any other error stops at checks" {
  printf 'Checks\tfail\t1m\n' >"$NOTES_FIXTURE/checks.seq"
  echo green >>"$NOTES_FIXTURE/checks.seq"
  printf 'Checks\n' >"$NOTES_FIXTURE/checks.failed"
  printf '%s\n' "$STALE" >"$NOTES_FIXTURE/checks.stale"
  printf '%s\n' 'ERR gh: Server Error (HTTP 502)' >"$NOTES_FIXTURE/runs.open"
  fake_sleep
  AGENT_LAND_CHECKS_POLL=0 run "$LAND" 42 --item ship
  assert_success
  assert_line 'checks: lost the connection to the API (1 of 5 retries), reading again'
  assert_line 'landed #42'
  : >"$LOG"
  printf 'OPEN\n' >"$NOTES_FIXTURE/state"
  printf 'Checks\tfail\t1m\n' >"$NOTES_FIXTURE/checks.out"
  printf '%s\n' 'ERR gh: API rate limit exceeded (HTTP 403)' >"$NOTES_FIXTURE/runs.open"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: Checks (reading the runs on the head: gh: API rate limit exceeded (HTTP 403))'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "a failed read of the cancelled checks is never green: a lost connection reads again, any other error stops at checks" {
  printf '%s\n' 'ERR gh: Server Error (HTTP 502)' >"$NOTES_FIXTURE/checks.cancelled"
  fake_sleep
  AGENT_LAND_CHECKS_POLL=0 run "$LAND" 42 --item ship
  assert_success
  assert_line 'checks: lost the connection to the API (1 of 5 retries), reading again'
  assert_line 'landed #42'
  : >"$LOG"
  printf 'OPEN\n' >"$NOTES_FIXTURE/state"
  printf '%s\n' 'ERR gh: API rate limit exceeded (HTTP 403)' >"$NOTES_FIXTURE/checks.cancelled"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: reading the checks after the watch: gh: API rate limit exceeded (HTTP 403)'
  refute_line 'checks: green'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "a failed read of the head's queued runs is not 0 queued: a lost connection reads again, any other error stops at checks (ar-2235)" {
  printf '%s\n' 'no checks reported on the pr-42 branch' >"$NOTES_FIXTURE/checks.out"
  printf '%s\n' 'ERR gh: Server Error (HTTP 502)' >"$NOTES_FIXTURE/runs.queued"
  fake_sleep
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=1 run "$LAND" 42 --item ship --ran-checks
  assert_failure 1
  assert_line 'checks: lost the connection to the API (1 of 5 retries), reading again'
  refute_output --partial 'reading the runs on the head'
  : >"$LOG"
  printf '%s\n' 'ERR gh: API rate limit exceeded (HTTP 403)' >"$NOTES_FIXTURE/runs.queued"
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=1 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: reading the runs on the head: gh: API rate limit exceeded (HTTP 403)'
  refute_output --partial 'checks: none reported'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "a watch that dies on a 403 with no check named stops as a read error, not a red check (ar-2235)" {
  printf '%s\n' 'gh: API rate limit exceeded (HTTP 403)' >"$NOTES_FIXTURE/checks.seq"
  : >"$NOTES_FIXTURE/checks.failed"
  AGENT_LAND_CHECKS_POLL=0 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: the watch ended with no failed check to name: gh: API rate limit exceeded (HTTP 403)'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "a PR whose only checks read skipping at that moment keeps waiting while a run is queued, then lands on green (ar-2485)" {
  printf '%s\n' $'Run Checks\tthe slot refused\tskipping' green >"$NOTES_FIXTURE/checks.seq"
  : >"$NOTES_FIXTURE/checks.failed"
  printf '%s\n' true >"$NOTES_FIXTURE/checks.skipping"
  printf '%s\n' 1 >"$NOTES_FIXTURE/runs.queued"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'checks: only skipping reported; waiting'
  assert_line 'checks: green'
  assert_line 'landed #42'
  run grep -c 'pr checks 42$' "$LOG"
  assert_output 2
  run grep '^sleep' "$LOG"
  assert_output 'sleep 60'
}

@test "a queued-runs answer that is not a count is a failed read, never 0 queued (ar-2235)" {
  printf '%s\n' 'no checks reported on the pr-42 branch' >"$NOTES_FIXTURE/checks.out"
  printf '%s\n' 'A new release of gh is available' >"$NOTES_FIXTURE/runs.queued"
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=1 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: reading the runs on the head: not a count: A new release of gh is available'
  refute_output --partial 'checks: none reported'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "a watch that times out with a check left IN_PROGRESS and conclusion SUCCESS lands on its conclusion (ar-4595)" {
  printf '%s\n' '{"statusCheckRollup":[{"name":"Checks (docs)","workflowName":"Checks","status":"IN_PROGRESS","completedAt":"2026-11-22T10:00:00Z","conclusion":"SUCCESS","detailsUrl":"https://github.com/o/r/actions/runs/1/job/137130856490"}]}' >"$NOTES_FIXTURE/checks.rollup"
  printf '#!/usr/bin/env bash\nprintf "timeout %%s\\n" "$1" >>"$NOTES_FIXTURE/calls.log"\nexit 124\n' >"$SANDBOX/bin/timeout"
  chmod +x "$SANDBOX/bin/timeout"
  # the land's clock is held at 0, so the watch's time left is exactly 45 and never a second less
  echo 0 >"$NOTES_FIXTURE/clock"
  AGENT_LAND_CLOCK="$NOTES_FIXTURE/clock" AGENT_LAND_CHECKS_WATCH_TIMEOUT=45 run "$LAND" 42 --item ship
  assert_success
  assert_line 'checks: green'
  assert_line 'landed #42'
  run grep '^timeout ' "$LOG"
  assert_output 'timeout 45'
  run grep -c 'pr view 42 --json statusCheckRollup' "$LOG"
  assert_output 1
}

@test "a watch that times out with a check left IN_PROGRESS and conclusion FAILURE stops at checks, naming the check (ar-4595)" {
  printf '%s\n' '{"statusCheckRollup":[{"name":"Checks (docs)","workflowName":"Checks","status":"IN_PROGRESS","completedAt":"2026-11-22T10:00:00Z","conclusion":"FAILURE","detailsUrl":"https://github.com/o/r/actions/runs/1/job/137130856490"}]}' >"$NOTES_FIXTURE/checks.rollup"
  printf '#!/usr/bin/env bash\nexit 124\n' >"$SANDBOX/bin/timeout"
  chmod +x "$SANDBOX/bin/timeout"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: Checks (docs)'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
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

@test "a cancelled check whose open run on HEAD already has a conclusion is not waited on as a newer run (ar-4595)" {
  printf '%s\n' "$CANCELLED" >"$NOTES_FIXTURE/checks.cancelled"
  printf '%s\n' '[{"status":"in_progress","conclusion":"success","workflowName":"Checks"}]' >"$NOTES_FIXTURE/runs.open"
  fake_sleep
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=1 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: cancelled: Checks, and no run of its workflow is left on the head to replace it'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "a red read after a watch timeout waits on a newer run of its workflow on the head, then stops at checks once none is left (ar-4595)" {
  printf '%s\n' '{"statusCheckRollup":[{"name":"Checks (docs)","workflowName":"Checks","status":"COMPLETED","conclusion":"CANCELLED","detailsUrl":"https://github.com/o/r/actions/runs/1/job/2"}]}' >"$NOTES_FIXTURE/checks.rollup"
  printf '%s\n' '[{"status":"in_progress","workflowName":"Checks"}]' >"$NOTES_FIXTURE/runs.open"
  printf '#!/usr/bin/env bash\nexit 124\n' >"$SANDBOX/bin/timeout"
  chmod +x "$SANDBOX/bin/timeout"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks: red: Checks (docs); waiting on the newer run of its workflow on the head'
  assert_output --partial 'checks failed: Checks (docs)'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "a rollup with no readable verdict after a watch timeout stops at checks, never reads as green (ar-4595)" {
  printf '%s\n' 'not json' >"$NOTES_FIXTURE/checks.rollup"
  printf '#!/usr/bin/env bash\nexit 124\n' >"$SANDBOX/bin/timeout"
  chmod +x "$SANDBOX/bin/timeout"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'the rollup gave no verdict'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

# --- the wait handoff: a dispatched session's checks wait ends before the prompt cache TTL (ar-6496) ---

pending_checks() {
  printf '%s\n' '{"statusCheckRollup":[{"name":"Checks (docs)","workflowName":"Checks","status":"IN_PROGRESS","conclusion":null,"detailsUrl":"https://github.com/o/r/actions/runs/1/job/137130856490"}]}' >"$NOTES_FIXTURE/checks.rollup"
  printf '#!/usr/bin/env bash\nexit 124\n' >"$SANDBOX/bin/timeout"
  chmod +x "$SANDBOX/bin/timeout"
}

@test "a handoff note names a relative --plan by its absolute path, since the landing may have left that cwd for the PR's checkout (ar-10329)" {
  item ship
  handoff_stub 0
  pending_checks
  printf '%s\n' '- [ ] the phase' >"$PLAN"
  cd "$(dirname "$PLAN")"
  AGENT_QUEUE_ITEM=ship AGENT_LAND_HANDOFF_AFTER=1 run "$LAND" 42 --item ship --plan "$(basename "$PLAN")" --phase 'the phase'
  assert_failure 6
  run cat "$HOME/.agent/handoffs/ship-land-o-r-42.md"
  assert_output --partial "agent-land 42 --item ship --plan $(printf '%q' "$(realpath -m "$PLAN")") --phase"
}

@test "a dispatched session whose checks wait passes HANDOFF_AFTER hands its item off awaiting the PR and exits 6, with the landing command in the note (ar-6496)" {
  item ship
  handoff_stub 0
  pending_checks
  printf '%s\n' '- [ ] the phase' >"$PLAN"
  AGENT_QUEUE_ITEM=ship AGENT_LAND_HANDOFF_AFTER=1 run "$LAND" 42 --item ship --plan "$PLAN" --phase 'the phase'
  assert_failure 6
  assert_output --partial 'ship: handed off (1 of 2) to wait on o/r#42 in review'
  assert_output --partial 'is handed off, end this session now (/wind-down, not auto)'
  run grep -c . "$SANDBOX/handoff.log"
  assert_output 1
  run grep -o -- '--await o/r#42' "$SANDBOX/handoff.log"
  assert_output '--await o/r#42'
  note="$HOME/.agent/handoffs/ship-land-o-r-42.md"
  run cat "$note"
  assert_output --partial 'agent-land 42 --item ship --plan'
  assert_output --partial "--phase the\\ phase"
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "a handoff removes the notes older than AGENT_LAND_HANDOFF_KEEP_D that no open item names, never a named or fresh one (ar-10961)" {
  item ship
  handoff_stub 0
  pending_checks
  h="$HOME/.agent/handoffs"
  mkdir -p "$h" "$AGENT_QUEUE_DIR/queued"
  printf 'x\n' >"$h/gone-land-o-r-1.md"
  printf 'x\n' >"$h/open-land-o-r-2.md"
  printf 'x\n' >"$h/fresh-land-o-r-3.md"
  printf 'handoff: %s\n' "$h/open-land-o-r-2.md" >"$AGENT_QUEUE_DIR/queued/open.md"
  touch -d '-20 days' "$h/gone-land-o-r-1.md" "$h/open-land-o-r-2.md"
  touch -d '-2 days' "$h/fresh-land-o-r-3.md"
  AGENT_QUEUE_ITEM=ship AGENT_LAND_HANDOFF_AFTER=1 AGENT_LAND_HANDOFF_KEEP_D=30 run "$LAND" 42 --item ship
  assert_failure 6
  [ -f "$h/gone-land-o-r-1.md" ]
  AGENT_QUEUE_ITEM=ship AGENT_LAND_HANDOFF_AFTER=1 run "$LAND" 42 --item ship
  assert_failure 6
  [ ! -e "$h/gone-land-o-r-1.md" ]
  [ -f "$h/open-land-o-r-2.md" ]
  [ -f "$h/fresh-land-o-r-3.md" ]
  [ -f "$h/ship-land-o-r-42.md" ]
}

@test "the handoff note of a repo with a landing wrapper names it, carrying only the flags it takes, not the bare agent-land argv (ar-8795)" {
  item ship
  handoff_stub 0
  pending_checks
  printf '%s\n' '- [ ] the phase' >"$PLAN"
  mkdir -p "$BATS_TEST_TMPDIR/repo/scripts/test"
  : >"$BATS_TEST_TMPDIR/repo/scripts/test/gate-and-land.sh"
  printf '%s\n' "$BATS_TEST_TMPDIR/repo" >"$NOTES_FIXTURE/toplevel"
  AGENT_QUEUE_ITEM=ship AGENT_LAND_HANDOFF_AFTER=1 run "$LAND" 42 --item ship --plan "$PLAN" --phase 'the phase'
  assert_failure 6
  run cat "$HOME/.agent/handoffs/ship-land-o-r-42.md"
  assert_output --partial "$BATS_TEST_TMPDIR/repo/scripts/test/gate-and-land.sh --title <the PR title, used only if no PR is open> --item ship --plan $(printf '%q' "$PLAN") --phase the\\ phase"
  refute_output --partial 'agent-land 42'
  refute_output --partial '    agent-land'
}

@test "a landing the wrapper cannot express (a --merge-commit landing) keeps the bare agent-land argv even in a repo with the wrapper (ar-8795)" {
  item ship
  handoff_stub 0
  pending_checks
  mkdir -p "$BATS_TEST_TMPDIR/repo/scripts/test"
  : >"$BATS_TEST_TMPDIR/repo/scripts/test/gate-and-land.sh"
  printf '%s\n' "$BATS_TEST_TMPDIR/repo" >"$NOTES_FIXTURE/toplevel"
  AGENT_QUEUE_ITEM=ship AGENT_LAND_HANDOFF_AFTER=1 run "$LAND" 42 --item ship --merge-commit
  assert_failure 6
  run cat "$HOME/.agent/handoffs/ship-land-o-r-42.md"
  assert_output --partial '    agent-land 42 --item ship --merge-commit'
  refute_output --partial 'gate-and-land'
}

@test "NEGATIVE CONTROL: the handoff note of a repo with no landing wrapper keeps the bare agent-land argv (ar-8795)" {
  item ship
  handoff_stub 0
  pending_checks
  printf '%s\n' '- [ ] the phase' >"$PLAN"
  mkdir -p "$BATS_TEST_TMPDIR/repo"
  printf '%s\n' "$BATS_TEST_TMPDIR/repo" >"$NOTES_FIXTURE/toplevel"
  AGENT_QUEUE_ITEM=ship AGENT_LAND_HANDOFF_AFTER=1 run "$LAND" 42 --item ship --plan "$PLAN" --phase 'the phase'
  assert_failure 6
  run cat "$HOME/.agent/handoffs/ship-land-o-r-42.md"
  assert_output --partial '    agent-land 42 --item ship --plan'
  refute_output --partial 'gate-and-land'
}

@test "NEGATIVE CONTROL: a hand session and a short wait are left alone: the checks wait runs to its own bound with no handoff (ar-6496)" {
  item ship
  handoff_stub 0
  pending_checks
  # a hand session: no AGENT_QUEUE_ITEM, however long it waits
  AGENT_LAND_HANDOFF_AFTER=1 AGENT_LAND_CHECKS_WAIT_TIMEOUT=2 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: timed out waiting for checks after 2s'
  # a dispatched session whose wait ends before HANDOFF_AFTER
  AGENT_QUEUE_ITEM=ship AGENT_LAND_CHECKS_WAIT_TIMEOUT=1 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: timed out waiting for checks after 1s'
  # another session's item: this session's launch item is not the one landing
  AGENT_QUEUE_ITEM=other AGENT_LAND_HANDOFF_AFTER=1 AGENT_LAND_CHECKS_WAIT_TIMEOUT=2 run "$LAND" 42 --item ship
  assert_failure 1
  # HANDOFF_AFTER=0 turns it off
  AGENT_QUEUE_ITEM=ship AGENT_LAND_HANDOFF_AFTER=0 AGENT_LAND_CHECKS_WAIT_TIMEOUT=2 run "$LAND" 42 --item ship
  assert_failure 1
  [ ! -e "$SANDBOX/handoff.log" ]
}

@test "a handoff agent-queue refuses (AGENT_HANDOFF_MAX spent) is asked once and the wait goes on to its bound (ar-6496)" {
  item ship
  handoff_stub 2
  pending_checks
  AGENT_QUEUE_ITEM=ship AGENT_LAND_HANDOFF_AFTER=1 AGENT_LAND_CHECKS_WAIT_TIMEOUT=3 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'wait: not handed off (agent-queue: ship has handed off 2 times'
  assert_output --partial 'checks failed: timed out waiting for checks after 3s'
  run grep -c . "$SANDBOX/handoff.log"
  assert_output 1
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
