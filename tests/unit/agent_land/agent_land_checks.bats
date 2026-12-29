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
  printf '%s\n' '## Phases' '- [ ] the phase' >"$PLAN"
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
  printf '%s\n' '## Phases' '- [ ] the phase' >"$PLAN"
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

@test "the handoff note of a repo with a landing wrapper names it, carrying only the flags it takes, not the bare agent-land argv (ar-8795)" {
  item ship
  handoff_stub 0
  pending_checks
  printf '%s\n' '## Phases' '- [ ] the phase' >"$PLAN"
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
  printf '%s\n' '## Phases' '- [ ] the phase' >"$PLAN"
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
