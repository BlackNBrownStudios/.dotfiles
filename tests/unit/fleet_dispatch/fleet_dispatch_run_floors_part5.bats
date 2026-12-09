#!/usr/bin/env bats
# A part of fleet_dispatch_run_floors.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 139 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_floors'


@test "red floor: agent-hold and an account in its reserve still hold a red" {
  red_held_machine
  agent-queue add --project game --slug r --tags 'red cause:ab12' "fix r" >/dev/null
  stub agent-hold '[ "$2" = dispatch ] && exit 1; exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_not_called 'wt new'
  stub agent-hold 'exit 0'
  acct main:reserve
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'inside the last 15% kept for the human'
  assert_not_called 'wt new'
}


# A red-floor start went past the machine gates, and it is still a start: the hold ends, so the Stopped
# line never counts a fleet that is starting work (ar-4387; it once kept the hold, 2026-11-06).
@test "red floor: a red start past the machine gates ends the hold" {
  local d="$HOME/.local/state/agentctl/fleet-dispatch"
  red_held_machine
  acct alt:ok:/home/u/.claude-personal
  agent-queue add --project game --slug r --tags 'red cause:ab12' "fix r" >/dev/null
  mkdir -p "$d"; echo "$(( $(date +%s) - 3 * 3600 - 30 ))" > "$d/held_since"; printf 'fleet-assess says HOLD' > "$d/held_why"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_failure
  assert_output --partial 'Dispatch stopped 3h00m: fleet-assess says HOLD'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item r on the red floor'
  assert_equal "$(outcome)" WORKED
  [ ! -e "$d/held_since" ] || fail "a red-floor start left the hold standing"
  [ ! -e "$d/held_why" ] || fail "a red-floor start left held_why"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_success
  assert_output ''
}


# 2026-11-18: 34 Claude sessions past a target of 30 held every item while codex, go and ocfree sat
# idle with room: the target is Claude's budget, so another source's item waits on its own room only.
@test "other sources: past a full Claude pace target, an item routed to another source with room starts; a Claude-only one waits" {
  route_ready
  acct main:ok
  export ACCT_FLEET_CAP=6 DISPATCH_RED_FLOOR=0 DISPATCH_PER_PASS=3
  fleet_state 8
  # Negative control: no other source has room, so the full target starts nothing and asks model-lane nothing.
  srcs codex:reserve:5
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'at 8 live sessions, the pace target is 6, starting nothing'
  assert_not_called 'agent-codex'
  assert_not_called 'model-lane classify'
  # A Claude-only verdict: claude is refused at the full target, the item stays queued, the pass is NOOP.
  srcs codex:ok:5
  LANE=haiku run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial '1 slot(s) free on other sources'
  assert_output --partial 'claude: the Claude pace target is full'
  assert_output --partial 'at 8 live sessions, the pace target is 6, starting nothing'
  assert_not_called 'agent-codex'
  [ -n "$(qitem queued fix-menu)" ] || fail "a Claude-only item left the queue past a full Claude target"
  assert_equal "$(outcome)" NOOP
  # The verdict names codex, which has room: it starts there, past the Claude target.
  rm -f "$FLEET_DISPATCH_DIR/lane-cache"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item fix-menu on codex (sol)'
  assert_equal "$(qfield "$(qitem running fix-menu)" agent)" codex
  assert_equal "$(outcome)" WORKED
}


# Plan vast-soaring-prism P3: with the canary floor gone, a non-Claude lane's canary goes the other-source way.
@test "other sources: past a full Claude pace target, a canary pinned to another source with room starts there" {
  route_ready
  acct main:ok
  export ACCT_FLEET_CAP=6 DISPATCH_RED_FLOOR=0 DISPATCH_PER_PASS=3
  fleet_state 8
  agent-queue move fix-menu done --status ok >/dev/null   # route_ready's claude item would only wait
  agent-queue add --project game --slug ca-cx --agent codex --priority high --from canary --tags canary "check(canary): a 2026w47" >/dev/null
  agent-queue set ca-cx model=sol canary=a >/dev/null
  # Negative control: codex has no room, so the canary waits like any item.
  srcs codex:reserve:5
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'at 8 live sessions, the pace target is 6, starting nothing'
  assert_not_called 'agent-codex'
  [ -n "$(qitem queued ca-cx)" ] || fail "the canary left the queue with no source room"
  srcs codex:ok:5
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item ca-cx on codex (sol)'
}


# ar-3471: the human floor and the preempt only saw a QUEUED fresh ask, and the board fill does not run behind
# a gate or a full target, so a #requested row asked today sat on the board. ask_top_up queues it first.
@test "ask floor: a #requested row asked inside DISPATCH_ASK_FRESH_H is queued and starts past the weekly pace; an old one, an agent's and a plain one wait" {
  pace_shut
  # The low-water top-up promotes rows whatever holds starts; at 0 it stays out of this case.
  export DISPATCH_LOW_WATER=0
  export DISPATCH_NOTES_INGEST="$SANDBOX/ingest.jsonl" DISPATCH_ASK_FRESH_H=24
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  row game human old-ask "- [ ] fix(game): an old ask #requested since:$(date -d '-3 days' +%F) $T <!-- id:old-ask -->"
  row game human agent-ask "- [ ] fix(game): an agent follow-up #requested since:$(date +%F) $T <!-- id:agent-ask -->"
  row game human plain "- [ ] fix(game): no ask since:$(date +%F) $T <!-- id:plain -->"
  jq -cn '{id: "agent-ask", action: "added", want: "human", by: "agent", session_id: "s-1"}' > "$DISPATCH_NOTES_INGEST"
  for k in old-ask agent-ask plain; do verdict game human "$k" dispatch S 1 "$k"; done
  # Negative control: none is a fresh ask of the human's, so the weekly pace holds the pass and queues nothing.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'fresh ask row'
  assert_not_called 'wt new'
  [ -z "$(qitem queued old-ask)$(qitem queued agent-ask)" ] || fail "an ask outside the window or an agent's was queued by the ask floor"
  row game human new-ask "- [ ] fix(game): a new ask #requested since:$(date +%F) $T <!-- id:new-ask -->"
  verdict game human new-ask dispatch S 1 new-ask
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'queued 1 fresh ask row(s)'
  assert_output --partial 'started queue item new-ask on the human floor, past the weekly pace'
  refute_output --partial 'started queue item old-ask'
  refute_output --partial 'started queue item agent-ask'
  refute_output --partial 'started queue item plain'
}


@test "ask floor: a fresh ask row is queued behind a full pace target; DISPATCH_ASK_FRESH_H=0 turns it off" {
  full_fleet
  # The low-water top-up promotes rows whatever holds starts; at 0 it stays out of this case.
  export DISPATCH_LOW_WATER=0
  export DISPATCH_ASK_FRESH_H=0
  row game human new-ask "- [ ] fix(game): a new ask #requested since:$(date +%F) $T <!-- id:new-ask -->"
  verdict game human new-ask dispatch S 1 new-ask
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'fresh ask row'
  [ -z "$(qitem queued new-ask)" ] || fail "the ask floor queued a row with DISPATCH_ASK_FRESH_H=0"
  export DISPATCH_ASK_FRESH_H=24
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'queued 1 fresh ask row(s)'
}
