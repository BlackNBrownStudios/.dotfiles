#!/usr/bin/env bats
# The second half of fleet_dispatch_run_floors.bats (see its header), split so CI shards can spread them (ar-5740).
# The setup and fixtures both use are in fleet_dispatch_run_floors.bash beside it.
# shard-seconds: 151 (measured, main run 45582720158; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_floors'

@test "sprint tag sync: a queued item loses sprint when its row leaves the sprint or it closes, gains sprint when it joins, and keeps tags if the board read fails" {
  full_fleet
  agent-queue add --project game --slug sp-left --priority urgent --tags "sprint foo" --from board:game:sp-left "left sprint" >/dev/null
  agent-queue add --project game --slug sp-closed --priority high --tags sprint --from board:game:sp-closed "sprint closed" >/dev/null
  agent-queue add --project game --slug sp-joined --priority urgent --from board:game:sp-joined "joined sprint" >/dev/null
  # sp-joined is in the open sprint; sp-left and sp-closed are not.
  jq -nc '[{project: "game", queued: false, tasks: [{id: "sp-joined", state: "open"}]}]' > "$NOTES_FIXTURE/board.sprints"
  assert_equal "$(qfield "$(qitem queued sp-closed)" tags)" "sprint"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'queue item sp-closed: removed sprint tag (game:sp-closed left the open sprint)'
  assert_output --partial 'queue item sp-left: removed sprint tag'
  assert_equal "$(qfield "$(qitem queued sp-joined)" tags)" "sprint"
  refute_output --partial 'started queue item sp-left'
  assert_equal "$(qfield "$(qitem queued sp-left)" tags)" "foo"
  assert_equal "$(qfield "$(qitem queued sp-closed)" tags)" ""
  # When the board read fails, sync_sprint_tags leaves existing sprint tags untouched.
  agent-queue set sp-closed tags=sprint >/dev/null
  stub notes 'exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(qfield "$(qitem queued sp-closed)" tags)" "sprint"
  # An empty read that exits 0 is a failed one too.
  stub notes 'exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'removed sprint tag'
  assert_equal "$(qfield "$(qitem queued sp-closed)" tags)" "sprint"
}

@test "starved: an approved plan's ready phase behind a full fleet is held like a plain high one, not starved" {
  full_fleet
  local old; old=$(date -u -d '-3 hours' +%Y-%m-%dT%H:%M:%SZ)
  queued_item p high "$old"
  run cmd_starved
  assert_success
  assert_output --partial 'held by a full fleet'
  plan_queued pa '- [ ] one'
  sed -i "s/^queued: .*/queued: $old/" "$AGENT_QUEUE_DIR"/queued/*-pa-p1.md
  run cmd_starved
  assert_success
  assert_output --partial 'held by a full fleet'
  # Negative control: under the target, the same old phase starves at once.
  fleet_state 0
  run cmd_starved
  assert_failure
  assert_output --partial 'pa-p1 (high'
}

@test "a floor start takes an account with room before a better-ranked one past its pace" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug hu --priority urgent "human urgent" >/dev/null
  acct alt:pace:/home/u/.claude-personal bnb:ok:/home/u/.claude-bnb
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item hu'
  assert_called 'CLAUDE_CONFIG_DIR=/home/u/.claude-bnb claude --model'
  assert_not_called 'CLAUDE_CONFIG_DIR=/home/u/.claude-personal claude'
}

# 2026-11-18: 34 Claude sessions past a target of 30 held every item while codex, go and ocfree sat
# idle with room: the target is Claude's budget, so another source's item waits on its own room only.
@test "other sources: past a full Claude pace target, an item routed to another source with room starts; a Claude-only one waits" {
  route_ready
  acct main:ok
  export ACCT_FLEET_CAP=6 DISPATCH_PER_PASS=3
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
  export ACCT_FLEET_CAP=6 DISPATCH_PER_PASS=3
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
