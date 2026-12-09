#!/usr/bin/env bats
# A part of fleet_dispatch_run_floors.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 164 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_floors'


# Review of #2589: the requested floor promotes week-old #requested rows, so a fresh ask is measured
# from the row's own created date (the feed's `since`), which promote stamps as `asked:`, never `queued`.
@test "human floor: a #requested row promote moves carries its row's date as asked:, which fresh_ask reads" {
  export DISPATCH_PER_PASS=1 DISPATCH_LOW_WATER=1
  class_floors 5 0
  project game beta "$SANDBOX/repos/game"
  row game human 'the ask' "- [ ] fix(game): the bench is throwable #requested $T <!-- since:$(date -d '-7 days' +%F) -->"
  verdict game human 'the ask' dispatch S 1 bench
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  local f; f=$(qitem queued gm-1 || qitem running gm-1 || true)
  [ -n "$f" ] || fail "the requested row was not promoted: $output"
  grep -q "^asked: $(date -d '-7 days' +%F)$" "$f" || fail "the item has no asked: from its row: $(cat "$f")"
}


@test "human floor: it lifts the pace reason alone: the reserve, the 5h window and committed burn still refuse, and so does load" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug hu --priority urgent "human urgent" >/dev/null
  for r in pace,five_hour pace,committed reserve,pace; do
    acct "alt:$r:/home/u/.claude-personal"
    run "$REPO_ROOT/.local/bin/fleet-dispatch" run
    assert_output --partial 'no account has room; alt is the closest'
    assert_not_called 'wt new'
  done
  acct alt:pace:/home/u/.claude-personal
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'is over the'
  assert_not_called 'wt new'
}


# Plan vast-soaring-prism P3: the plan floor that started a ready phase past a full pace target is gone.
@test "human floor: a ready phase of an approved plan starts past the weekly pace; past a full pace target it waits" {
  full_fleet
  plan_queued pa '- [ ] one'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'at 8 live sessions, the pace target is 6, starting nothing'
  assert_not_called 'wt new'
  [ -n "$(qitem queued pa-p1)" ] || fail "pa-p1 left the queue past a full target"
  # Positive control: room under the target and the weekly pace shut, the human floor takes it.
  pace_shut
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item pa-p1 on the human floor, past the weekly pace: a ready phase of a plan the human approved'
  assert_called 'CLAUDE_CONFIG_DIR=/home/u/.claude-personal claude --model'
  assert_equal "$(outcome)" WORKED
}


@test "human floor: one phase of a plan a pass: a second ready phase of the same plan waits, another plan's starts" {
  pace_shut
  plan_queued pa '- [ ] one (independent)\n- [ ] two (independent)'
  plan_queued pb '- [ ] one'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item pa-p1 on the human floor'
  assert_output --partial 'started queue item pb-p1 on the human floor'
  refute_output --partial 'started queue item pa-p2'
}
