#!/usr/bin/env bats
# agent-land: a GitHub outage in the checks step (outage_wait, outage_retrigger): a head with no checks while provider-status names an
# incident on Actions or Webhooks waits it out, then re-triggers CI on recovery; with no incident it gives up as before.
# gh, git, notes and provider-status are stubbed (common.bash); provider-status reads land in provider.calls, the rest in calls.log.
# The wait, its bound and the reopen run on the scripted-calls harness (src/land/run/checks/outage.rs); these two stay
# here: the merge-up runs a real git merge and push, and the handoff reads the process env and the handoffs store.
# shard-seconds: 4 (an estimate: two of the seven cases measured at 12 are left)

load 'common'

NONE="no checks reported on the 'x' branch"
INCIDENT='[{"name":"GitHub","state":"incident","incidents":[{"name":"Actions delayed","impact":"major","url":null,"components":["Actions","Webhooks"]}]}]'

# land_outage [<arg>...]: agent-land 42 on a tier-3 land (--ran-checks), CHECKS_TRIES 2 reads and no first-run
# wait, so the outage read comes right after them; the queued cadence is 7s
land_outage() {
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_QUEUED_POLL=7 AGENT_LAND_CHECKS_TRIES=2 AGENT_LAND_CHECKS_FIRST_RUN_TRIES=0 run "$LAND" 42 --item ship --ran-checks "$@"
}

# no_checks_then <n> <last>: n watches that report no checks, then <last> (green, or a failed watch's output)
no_checks_then() {
  for ((i = 0; i < $1; i++)); do printf '%s\n' "$NONE"; done >"$NOTES_FIXTURE/checks.seq"
  printf '%s\n' "$2" >>"$NOTES_FIXTURE/checks.seq"
}

@test "a base that moved on during the outage in a way that merges up: the merge-up push re-triggers CI, with no close and reopen" {
  own_lines_move
  no_checks_then 3 green
  printf '%s\n' "$INCIDENT" >"$NOTES_FIXTURE/provider.seq"
  # the catch-up before the checks, the re-trigger's, then the one after the checks
  printf '0\n1\n0\n' >"$NOTES_FIXTURE/behind.seq"
  fake_sleep
  land_outage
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
  # the land's clock (AGENT_LAND_CLOCK) reads 0 up to the first provider-status read and 5 from it on, so every check
  # after that read is past HANDOFF_AFTER=4, however slowly a loaded runner starts the land
  echo 0 >"$NOTES_FIXTURE/clock"
  mv "$SANDBOX/bin/provider-status" "$SANDBOX/bin/provider-status.real"
  printf '#!/usr/bin/env bash\necho 5 >"$NOTES_FIXTURE/clock"\nexec "$0.real" "$@"\n' >"$SANDBOX/bin/provider-status"
  chmod +x "$SANDBOX/bin/provider-status"
  fake_sleep
  AGENT_QUEUE_ITEM=ship AGENT_LAND_HANDOFF_AFTER=4 AGENT_LAND_CLOCK="$NOTES_FIXTURE/clock" land_outage
  # two incident reads held it; the re-trigger starts a run, which own_parked_pr can land
  assert_failure 6
  assert_line --partial "outage: GitHub: Actions delayed (major)"
  assert_line --partial "waited 5s on #42's checks"
  [ "$(grep -n '^outage: closed and reopened #42' <<<"$output" | cut -d: -f1)" -lt "$(grep -n 'handed off' <<<"$output" | awk 'NR<=1' | cut -d: -f1)" ]
  run grep -c . "$SANDBOX/handoff.log"
  assert_output 1
}
