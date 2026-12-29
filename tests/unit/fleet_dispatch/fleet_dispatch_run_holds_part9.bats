#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 176 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_holds'


@test "a full fleet with no urgent item parks nothing (negative control)" {
  six_of_six_units
  agent-queue add --project game --slug later-one --priority high "later one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'at 6 run units held, none free'
  assert_not_called 'claude-acct park'
  assert_equal "$(outcome)" NOOP
}


@test "a full fleet parks nothing: an urgent item waits for a unit, a lower one behind it too" {
  six_of_six_units
  agent-queue add --project game --slug now-one --priority urgent "now one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'run units held, none free'
  assert_not_called 'claude-acct park'
  assert_not_called 'wt new'
  [ -n "$(qitem queued now-one)" ] || fail "the urgent item left the queue with no unit free"
}


@test "tier3 gate: a run pass promotes the tier-3 row however full the queue, and a shut account gate starts nothing" {
  pr_lane_ready
  project game beta "$SANDBOX/repos/game"
  for n in 1 2 3 4; do agent-queue add --project game --slug "work-$n" --priority high "work $n" >/dev/null; done
  acct
  row agent-runtime agent 'wt done never reaps' '- [ ] wt done never reaps (worktree.sh:213) #tier/3'
  pr_lane_verdict 'wt done never reaps' wt

  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(pr_lane_keys)" 'wt done never reaps'
  assert_equal "$(outcome)" BLOCKED
  assert_not_called 'wt new'
}


@test "a start routed past the account hold ends it: the Stopped line counts no start" {
  local d="$HOME/.local/state/agentctl/fleet-dispatch"
  route_ready
  srcs codex:ok:5
  mkdir -p "$d"; echo "$(( $(date +%s) - 3 * 3600 - 30 ))" > "$d/held_since"; printf 'no account has room; alt is the closest, 4 points over its weekly pace' > "$d/held_why"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_failure
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item fix-menu on codex'
  assert_equal "$(outcome)" WORKED
  [ ! -e "$d/held_since" ] || fail "a start past the account hold left it standing"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_success
  assert_output ''
}


@test "a red past the ceiling routes only to a harness that can hold the red-fix gate" {
  run_room 1
  route_ready
  srcs codex:ok:1 reserve:ok:20
  export DISPATCH_CLEANUP_PROJECTS=game
  agent-queue add --project game --slug red-sweep --priority urgent --tags 'red cause:ab12' "fix the dead sweep" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item red-sweep on lazer-reserve (sonnet)'
  assert_not_called 'agent-codex'
}
