#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 176 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_holds'


@test "preempt: with no urgent item, a full fleet parks nothing (negative control)" {
  six_of_six_units
  agent-queue add --project game --slug later-one --priority high "later one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'at 6 of 6 run units'
  assert_not_called 'claude-acct park'
  assert_equal "$(outcome)" NOOP
}


@test "preempt: a hand-started session is never a victim, however low its priority" {
  project game beta "$SANDBOX/repos/game"
  export ACCT_FLEET_CAP=1
  started_item run1 lab:game-agent-run1 run area-run1
  started_item hand1 lab:game-agent-hand1 hand area-hand1
  sed -i 's/^priority: high/priority: low/' "$AGENT_QUEUE_DIR"/running/*-hand1.md
  printf 'game-agent-run1\ngame-agent-hand1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  park_stub
  agent-queue add --project game --slug now-one --priority urgent "now one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_not_called 'claude-acct park lab/game-agent-hand1'
  assert_called 'claude-acct park lab/game-agent-run1 --why preempt --for now-one'
}


@test "preempt: a fresh ask at high priority parks the low runner session and starts; an old ask parks nothing" {
  six_of_six_units
  agent-queue add --project game --slug old-ask --priority high --tags requested "old ask" >/dev/null
  agent-queue set old-ask "asked=$(date -d '-2 days' +%F)" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_not_called 'claude-acct park'
  agent-queue add --project game --slug new-ask --priority high --tags requested "new ask" >/dev/null
  agent-queue set new-ask "asked=$(date +%F)" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'claude-acct park lab/game-agent-l2 --why preempt --for new-ask'
  [ -n "$(qitem running new-ask)" ] || fail "the fresh ask did not start after the park"
  [ -n "$(qitem queued old-ask)" ] || fail "the old ask started on the units the park freed"
  grep -q 'preempted l2 (lab/game-agent-l2) for ask new-ask' "$FLEET_DISPATCH_JOURNAL" || fail "no preempted log line"
}


@test "preempt: a session running a fresh ask is never a victim, nor one preempted under DISPATCH_PREEMPT_REST ago" {
  project game beta "$SANDBOX/repos/game"
  export ACCT_FLEET_CAP=2
  started_item a1 lab:game-agent-a1 run area-a1
  sed -i 's/^priority: high/priority: low/' "$AGENT_QUEUE_DIR"/running/*-a1.md
  agent-queue set a1 "asked=$(date +%F)" tags=requested >/dev/null
  started_item r1 lab:game-agent-r1 run area-r1
  sed -i 's/^priority: high/priority: low/' "$AGENT_QUEUE_DIR"/running/*-r1.md
  printf 'game-agent-a1\ngame-agent-r1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  park_stub
  # r1 was parked for an urgent item 10 minutes ago: its marker, never a log line, holds the rest (ar-3470)
  mkdir -p "$FLEET_DISPATCH_DIR/preempted"
  touch -d '-10 min' "$FLEET_DISPATCH_DIR/preempted/r1"
  agent-queue add --project game --slug now-one --priority urgent "now one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'preempt spares r1'
  assert_not_called 'claude-acct park'
  # Negative control: past the rest, r1 is a victim again; the ask never is.
  DISPATCH_PREEMPT_REST=5 run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'claude-acct park lab/game-agent-r1 --why preempt --for now-one'
  assert_not_called 'claude-acct park lab/game-agent-a1'
}


@test "preempt: with only urgent runner sessions live, nothing is parked and the pass says no runner session" {
  project game beta "$SANDBOX/repos/game"
  export ACCT_FLEET_CAP=1
  started_item u1 lab:game-agent-u1 run area-u1
  sed -i 's/^priority: high/priority: urgent/' "$AGENT_QUEUE_DIR"/running/*-u1.md
  echo game-agent-u1 > "$NOTES_FIXTURE/tmux.sessions.lab"
  park_stub
  agent-queue add --project game --slug now-one --priority urgent "now one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'preempt: no runner session to park for urgent now-one'
  assert_not_called 'claude-acct park'
  [ -n "$(qitem queued now-one)" ] || fail "the urgent item started past the run units"
}


@test "preempt: DISPATCH_PREEMPT=0 parks nothing, and a dry run names the victim without parking it" {
  six_of_six_units
  agent-queue add --project game --slug now-one --priority urgent "now one" >/dev/null
  DISPATCH_PREEMPT=0 run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'at 6 of 6 run units'
  assert_not_called 'claude-acct park'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_output --partial 'would preempt l2 (lab/game-agent-l2) for urgent now-one'
  assert_not_called 'claude-acct park'
  [ -n "$(qitem queued now-one)" ] || fail "a dry run started the urgent item"
}


@test "tier3 gate: a run pass promotes no tier-3 row past a shut account gate or a full queue: only the day fill under the gates pulls it" {
  pr_lane_ready
  project game beta "$SANDBOX/repos/game"
  for n in 1 2 3 4; do agent-queue add --project game --slug "work-$n" --priority high "work $n" >/dev/null; done
  acct
  row agent-runtime agent 'wt done never reaps' '- [ ] wt done never reaps (worktree.sh:213) #tier/3'
  pr_lane_verdict 'wt done never reaps' wt

  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(pr_lane_keys)" ''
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
  export ACCT_FLEET_CAP=1
  route_ready
  srcs codex:ok:1 reserve:ok:20
  export DISPATCH_CLEANUP_PROJECTS=game
  agent-queue add --project game --slug red-sweep --priority urgent --tags 'red cause:ab12' "fix the dead sweep" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item red-sweep on lazer-reserve (sonnet)'
  assert_not_called 'agent-codex'
}
