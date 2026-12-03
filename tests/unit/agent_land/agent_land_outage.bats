#!/usr/bin/env bats
# agent-land: a GitHub outage in the checks step (outage_wait, outage_retrigger): a head with no checks while provider-status names an
# incident on Actions or Webhooks waits it out, then re-triggers CI on recovery; with no incident it gives up as before.
# gh, git, notes and provider-status are stubbed (common.bash); provider-status reads land in provider.calls, the rest in calls.log.
# shard-seconds: 12

load 'common'

NONE="no checks reported on the 'x' branch"
INCIDENT='[{"name":"GitHub","state":"incident","incidents":[{"name":"Actions delayed","impact":"major","url":null,"components":["Actions","Webhooks"]}]}]'

# no_checks_then <n> <last>: n watches that report no checks, then <last> (green, or a failed watch's output)
no_checks_then() {
  for ((i = 0; i < $1; i++)); do printf '%s\n' "$NONE"; done >"$NOTES_FIXTURE/checks.seq"
  printf '%s\n' "$2" >>"$NOTES_FIXTURE/checks.seq"
}

# #4530 (2026-12-03): its pull_request events fell in an Actions incident, no run ever came, and the land
# gave up after 20 minutes of reads; GitHub never replays a dropped event.
@test "no checks while GitHub has an Actions incident: it waits the incident out, then closes and reopens the PR and lands on that run's green" {
  no_checks_then 4 green
  printf '%s\n' "$INCIDENT" "$INCIDENT" >"$NOTES_FIXTURE/provider.seq"
  fake_sleep
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_QUEUED_POLL=7 AGENT_LAND_CHECKS_TRIES=2 AGENT_LAND_CHECKS_FIRST_RUN_TRIES=0 run "$LAND" 42 --item ship --ran-checks
  assert_success
  assert_line 'outage: GitHub: Actions delayed (major); no checks on the head, so the land waits for GitHub to recover (up to 21600s, a read per 7s)'
  assert_line --regexp '^outage: over \(Actions delayed \(major\)\), after 0m; the head still has no checks, so CI is re-triggered$'
  assert_line 'outage: closed and reopened #42, which starts the head'"'"'s run'
  assert_line 'landed #42'
  # one "outage:" line per incident, not one per read
  run grep -c '^outage: GitHub' <<<"$output"
  assert_output 1
  # three reads, GitHub's row only: incident, incident, clear
  run sort -u "$NOTES_FIXTURE/provider.calls"
  assert_output 'provider-status --json GitHub'
  run grep -c . "$NOTES_FIXTURE/provider.calls"
  assert_output 3
  # the close and reopen come after the last empty watch and before the watch that went green
  local c o m
  c=$(grep -n '^gh pr close 42' "$LOG" | cut -d: -f1)
  o=$(grep -n '^gh pr reopen 42' "$LOG" | cut -d: -f1)
  m=$(grep -n 'gh pr merge 42' "$LOG" | cut -d: -f1)
  [ -n "$c" ] && [ "$c" -lt "$o" ] && [ "$o" -lt "$(grep -n 'pr checks 42 --watch' "$LOG" | tail -1 | cut -d: -f1)" ] && [ "$o" -lt "$m" ]
  run grep -c 'pr checks 42 --watch' "$LOG"
  assert_output 5
  # each read during the incident waits the queued cadence
  run grep -c '^sleep 7$' "$LOG"
  assert_output 2
}

@test "NEGATIVE CONTROL: no checks and no GitHub incident on Actions or Webhooks keeps today's give-up, with no outage wait" {
  printf '%s\n' "$NONE" >"$NOTES_FIXTURE/checks.out"
  fake_sleep
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=2 AGENT_LAND_CHECKS_FIRST_RUN_TRIES=0 run "$LAND" 42 --item ship --ran-checks
  assert_failure 1
  assert_output --partial 'checks failed: none reported, and --ran-checks lands only on checks that ran green'
  refute_output --partial 'outage:'
  run grep -c 'provider-status' "$NOTES_FIXTURE/provider.calls"
  assert_output 1
  # an incident on another component, and a status page that cannot be read, are no outage either
  for page in '[{"name":"GitHub","state":"incident","incidents":[{"name":"Codespaces down","impact":"major","url":null,"components":["Codespaces"]}]}]' 'not json'; do
    printf '%s\n' "$page" >"$NOTES_FIXTURE/provider.json"
    AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=2 AGENT_LAND_CHECKS_FIRST_RUN_TRIES=0 run "$LAND" 42 --item ship --ran-checks
    assert_failure 1
    assert_output --partial 'checks failed: none reported'
    refute_output --partial 'outage:'
  done
  run grep -c 'pr close\|pr reopen' "$LOG"
  assert_output 0
}

@test "a head with no workflow files never reads the status page: its missing checks are not the outage's" {
  printf '%s\n' "$NONE" >"$NOTES_FIXTURE/checks.out"
  printf '%s\n' "$INCIDENT" >"$NOTES_FIXTURE/provider.json"
  touch "$NOTES_FIXTURE/no.workflows"
  fake_sleep
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=2 AGENT_LAND_CHECKS_FIRST_RUN_TRIES=0 run "$LAND" 42 --item ship --ran-checks
  assert_failure 1
  assert_output --partial 'checks failed: none reported'
  [ ! -e "$NOTES_FIXTURE/provider.calls" ]
}

@test "an incident still open at OUTAGE_WAIT stops at checks, naming it, with nothing merged or reopened" {
  printf '%s\n' "$NONE" >"$NOTES_FIXTURE/checks.out"
  printf '%s\n' "$INCIDENT" >"$NOTES_FIXTURE/provider.json"
  fake_sleep
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=2 AGENT_LAND_CHECKS_FIRST_RUN_TRIES=0 AGENT_LAND_OUTAGE_WAIT=0 run "$LAND" 42 --item ship --ran-checks
  assert_failure 1
  assert_output --partial 'checks failed: outage: GitHub: Actions delayed (major), still open after 0s with no checks on the head'
  run grep -c 'pr merge\|pr close\|pr reopen' "$LOG"
  assert_output 0
}

@test "a reopen that fails after the close stops at checks and names the command that reopens the PR" {
  no_checks_then 3 green
  printf '%s\n' "$INCIDENT" >"$NOTES_FIXTURE/provider.seq"
  # gh pr reopen fails, so the PR outage_retrigger closed stays closed
  mv "$SANDBOX/bin/gh" "$SANDBOX/bin/gh.real"
  printf '#!/usr/bin/env bash\n[ "$1 $2" != "pr reopen" ] || { echo "GraphQL: Could not open the pull request" >&2; exit 1; }\nexec "$0.real" "$@"\n' >"$SANDBOX/bin/gh"
  chmod +x "$SANDBOX/bin/gh"
  fake_sleep
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_QUEUED_POLL=7 AGENT_LAND_CHECKS_TRIES=2 AGENT_LAND_CHECKS_FIRST_RUN_TRIES=0 run "$LAND" 42 --item ship --ran-checks
  assert_failure 1
  assert_output --partial '#42 is closed and its reopen failed (GraphQL: Could not open the pull request): gh pr reopen 42'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "a base that moved on during the outage in a way that merges up: the merge-up push re-triggers CI, with no close and reopen" {
  own_lines_move
  no_checks_then 3 green
  printf '%s\n' "$INCIDENT" >"$NOTES_FIXTURE/provider.seq"
  # the catch-up before the checks, the re-trigger's, then the one after the checks
  printf '0\n1\n0\n' >"$NOTES_FIXTURE/behind.seq"
  fake_sleep
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_QUEUED_POLL=7 AGENT_LAND_CHECKS_TRIES=2 AGENT_LAND_CHECKS_FIRST_RUN_TRIES=0 run "$LAND" 42 --item ship --ran-checks
  assert_success
  assert_line 'outage: the merge-up push starts the head'"'"'s run'
  assert_line 'landed #42'
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 1
  run grep -c 'pr close\|pr reopen' "$LOG"
  assert_output 0
}

@test "a dispatched session past HANDOFF_AFTER is not handed off while it waits out an outage, and is once CI is re-triggered" {
  item ship
  handoff_stub 0
  no_checks_then 4 green
  printf '%s\n' "$INCIDENT" "$INCIDENT" >"$NOTES_FIXTURE/provider.seq"
  # the land reaches its first read well inside HANDOFF_AFTER=4 (about 1s here), and that read takes 4s, so
  # every check after it is past HANDOFF_AFTER: SECONDS is agent-land's clock, which a stub cannot move
  mv "$SANDBOX/bin/provider-status" "$SANDBOX/bin/provider-status.real"
  printf '#!/usr/bin/env bash\n[ -e "$NOTES_FIXTURE/slow.done" ] || { touch "$NOTES_FIXTURE/slow.done"; /bin/sleep 4.1; }\nexec "$0.real" "$@"\n' >"$SANDBOX/bin/provider-status"
  chmod +x "$SANDBOX/bin/provider-status"
  fake_sleep
  AGENT_QUEUE_ITEM=ship AGENT_LAND_HANDOFF_AFTER=4 AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_QUEUED_POLL=7 AGENT_LAND_CHECKS_TRIES=2 AGENT_LAND_CHECKS_FIRST_RUN_TRIES=0 run "$LAND" 42 --item ship --ran-checks
  # two incident reads held it; the re-trigger starts a run, which own_parked_pr can land
  assert_failure 6
  assert_line --partial "outage: GitHub: Actions delayed (major)"
  [ "$(grep -n '^outage: closed and reopened #42' <<<"$output" | cut -d: -f1)" -lt "$(grep -n 'handed off' <<<"$output" | head -1 | cut -d: -f1)" ]
  run grep -c . "$SANDBOX/handoff.log"
  assert_output 1
}
