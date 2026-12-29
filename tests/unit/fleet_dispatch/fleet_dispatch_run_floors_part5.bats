#!/usr/bin/env bats
# A part of fleet_dispatch_run_floors.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 139 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_floors'


# ar-3471: the human floor and the preempt only saw a QUEUED fresh ask, and the board fill does not run behind
# a gate or a full target, so a #requested row asked today sat on the board. the pass's one promote queues it first.
@test "ask floor: a #requested row asked inside DISPATCH_ASK_FRESH_H is queued and starts past the weekly pace; an old one, an agent's and a plain one wait" {
  pace_shut
  export DISPATCH_NOTES_INGEST="$SANDBOX/ingest.jsonl"
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  row game human old-ask "- [ ] fix(game): an old ask #requested since:$(date -d '-3 days' +%F) $T <!-- id:old-ask -->"
  row game human agent-ask "- [ ] fix(game): an agent follow-up #requested since:$(date +%F) $T <!-- id:agent-ask -->"
  row game human plain "- [ ] fix(game): no ask since:$(date +%F) $T <!-- id:plain -->"
  jq -cn '{id: "agent-ask", action: "added", want: "human", by: "agent", session_id: "s-1"}' > "$DISPATCH_NOTES_INGEST"
  for k in old-ask agent-ask plain; do verdict game human "$k" dispatch S 1 "$k"; done
  # Negative control: none is a fresh ask of the human's, so the human floor starts none and the weekly pace holds the pass; the promote queued all three.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'promoted 3 row(s) ahead of the queue pass'
  assert_not_called 'wt new'
  row game human new-ask "- [ ] fix(game): a new ask #requested since:$(date +%F) $T <!-- id:new-ask -->"
  verdict game human new-ask dispatch S 1 new-ask
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'promoted 1 row(s) ahead of the queue pass'
  assert_output --partial 'started queue item new-ask on the human floor, past the weekly pace'
  refute_output --partial 'started queue item old-ask'
  refute_output --partial 'started queue item agent-ask'
  refute_output --partial 'started queue item plain'
}


@test "ask floor: an old ask row and a fresh one are both promoted while every run unit is held" {
  full_fleet
  row game human new-ask "- [ ] fix(game): an old ask #requested since:$(date -d '-3 days' +%F) $T <!-- id:new-ask -->"
  verdict game human new-ask dispatch S 1 new-ask
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ -n "$(qitem queued new-ask)" ] || fail "the promote did not queue the ask row"
  refute_output --partial 'on the human floor'
  row game human next-ask "- [ ] fix(game): the next ask #requested since:$(date +%F) $T <!-- id:next-ask -->"
  verdict game human next-ask dispatch S 1 next-ask
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'promoted 1 row(s) ahead of the queue pass'
  [ -n "$(qitem queued next-ask)" ] || fail "the promote did not queue the next ask row"
}
