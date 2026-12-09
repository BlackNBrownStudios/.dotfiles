#!/usr/bin/env bats
# fleet-dispatch, a `run` pass against its floors: the human and trainee floors, the other-source pass, and the gates every start obeys.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them;
# the fixtures and setup they share are in common.bash beside it.
# shard-seconds: 655 (measured in PR run 47908558082, when main's table did not list it; tests/shard.sh reads it until main's table lists this file)
# One of two files, split so CI shards can spread them (the other is fleet_dispatch_run_floors_part2.bats): as one file it was
# a shard by itself (ar-5740). The setup and fixtures both use are in fleet_dispatch_run_floors.bash beside it.
# shard-seconds: 555 (measured, PR run 47917843970; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_floors'

@test "run starts nothing over the load pace" {
  game_ready
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'over the'
  assert_not_called 'wt new'
}

# 2026-11-10: four urgent from:human items sat 2h with 11 run units free, the only account 4 points over
# its weekly pace. The human's rule: limits never cut off their own work.
@test "human floor: an urgent item from the human starts on an account past its pace alone; a plain, an agent's and a high one do not" {
  project game beta "$SANDBOX/repos/game"
  acct alt:pace:/home/u/.claude-personal
  export DISPATCH_PER_PASS=3
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  agent-queue add --project game --slug lo --priority high "plain high" >/dev/null
  agent-queue add --project game --slug ag --priority urgent --from shepherd "agent urgent" >/dev/null
  # Negative control: nothing from the human is urgent, so the weekly pace holds every item.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'over its weekly pace'
  assert_not_called 'wt new'
  agent-queue add --project game --slug hu --priority urgent "human urgent" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item hu on the human floor, past the weekly pace'
  refute_output --partial 'started queue item lo'
  refute_output --partial 'started queue item ag'
  assert_called 'CLAUDE_CONFIG_DIR=/home/u/.claude-personal claude --model'
}

# 2026-11-18: the human's rule: what they asked for today starts as soon as a machine has room,
# whatever the spend pace. A #requested row's item (tag `requested`) is an ask for DISPATCH_ASK_FRESH_H.
@test "human floor: a fresh ask at high priority starts past the weekly pace; one asked past DISPATCH_ASK_FRESH_H waits" {
  project game beta "$SANDBOX/repos/game"
  acct alt:pace:/home/u/.claude-personal
  export DISPATCH_PER_PASS=3
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  agent-queue add --project game --slug old-ask --priority high --tags requested "old ask" >/dev/null
  agent-queue set old-ask "asked=$(date -d '-2 days' +%F)" >/dev/null
  # Negative control: an ask older than the window waits on the weekly pace like any high item.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'over its weekly pace'
  assert_not_called 'wt new'
  agent-queue add --project game --slug new-ask --priority high --tags requested "new ask" >/dev/null
  agent-queue set new-ask "asked=$(date +%F)" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item new-ask on the human floor, past the weekly pace'
  refute_output --partial 'started queue item old-ask'
  DISPATCH_ASK_FRESH_H=0 run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'on the human floor'
}

# ar-4912: every `--want` stamps #requested, so an agent's follow-up (asker=agent) is no fresh ask.
@test "human floor: a fresh ask an agent filed (asker=agent) waits on the weekly pace; the human's starts" {
  project game beta "$SANDBOX/repos/game"
  acct alt:pace:/home/u/.claude-personal
  export DISPATCH_PER_PASS=3
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  agent-queue add --project game --slug follow-up --priority high --tags requested "an agent's follow-up" >/dev/null
  agent-queue set follow-up "asked=$(date +%F)" asker=agent >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'over its weekly pace'
  assert_not_called 'wt new'
  agent-queue set follow-up asker=human >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item follow-up on the human floor, past the weekly pace'
}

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

@test "human floor: a phase of a plan that was superseded after it queued does not start (ar-3466)" {
  pace_shut
  plan_queued pa '- [ ] one'
  plan_queued pb '- [ ] one'
  sed -i '1a\\nSuperseded by #42' "$SANDBOX/pa.md"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item pb-p1 on the human floor'
  refute_output --partial 'started queue item pa-p1'
}

@test "human floor: a phase an after: or a tag holds does not start on it, nor one a machine filer queued" {
  pace_shut
  plan_queued pa '- [x] one\n- [ ] two\n- [ ] three'
  legacy_hold pa-p3 "after: pa-p2"   # waiting on pa-p2, as its line says (an (independent) line would clear this: phases-resolve, ar-7789)
  legacy_hold pa-p2 "tags: at:$(date -d tomorrow +%F)T09:00"
  plan_queued pm '- [ ] one' --from auto:plans --tags ui
  agent-queue set pm-p1 tags= >/dev/null
  plan_queued pb '- [ ] one'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item pb-p1 on the human floor'
  refute_output --partial 'started queue item pa-p'
  refute_output --partial 'started queue item pm-p1'
}

# Plan floors-obey-load P1 (the human, 2026-12-08): the red, chain, plan load and sprint floors started
# their items past load, memory and the weekly pace; now those items only start first, through the same gates.
@test "floors obey load: over DISPATCH_MAX_LOAD a red, an open sprint's urgent row and an approved plan phase all wait; under it the red starts before a plain item" {
  project game beta "$SANDBOX/repos/game"
  acct alt:ok:/home/u/.claude-personal
  export DISPATCH_MAX_LOAD=1 DISPATCH_PER_PASS=1
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  jq -nc '[{project: "game", queued: false, tasks: [{id: "sp-urg", state: "open"}]}]' > "$NOTES_FIXTURE/board.sprints"
  agent-queue add --project game --slug p --priority high "plain p" >/dev/null
  agent-queue add --project game --slug sp-urg --priority urgent --tags sprint --from board:game:sp-urg "sprint, urgent" >/dev/null
  plan_queued pa '- [ ] one'
  agent-queue add --project game --slug r --tags 'red cause:ab12' "fix r" >/dev/null
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'over the'
  refute_output --partial 'started queue item'
  assert_not_called 'wt new'
  # Negative control: the load under the line, the red goes first and the plain item waits for the next start.
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(grep -o 'started queue item [a-z0-9-]*' <<<"$output" | head -n 1)" 'started queue item r'
  refute_output --partial 'started queue item p '
}

@test "floors obey load: a critical CPU temperature holds a red like any start, and the skip names its temperature" {
  red_held_machine
  stub fleet-assess '[ "$1" = --watch-probe ] && { echo "HOLD tctl 105.0 C >= 100 C critical (load 0.5/24, tctl 105.0 C, mem 60% free, stall 0%)"; exit 1; }; [ "$1" = --github ] && echo "github: 4000/5000 REST calls left, resets 13:00"; exit 0'
  agent-queue add --project game --slug r --tags 'red cause:ab12' "fix r" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'fleet-assess says HOLD tctl 105.0 C >= 100 C critical'
  assert_not_called 'wt new'
}

@test "floors obey load: agent-hold and an account in its reserve hold a red" {
  red_held_machine
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  stub fleet-assess '[ "$1" = --github ] && echo "github: 4000/5000 REST calls left, resets 13:00"; exit 0'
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

@test "starved: held by load names the human's urgent items and approved plan phases that wait on it" {
  project game beta "$SANDBOX/repos/game"
  acct alt:ok:/home/u/.claude-personal   # room: a load hold, not an account one
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  local old; old=$(date -u -d '-3 hours' +%Y-%m-%dT%H:%M:%SZ)
  queued_item mine urgent "$old"
  plan_queued pa '- [ ] one'
  sed -i "s/^queued: .*/queued: $old/" "$AGENT_QUEUE_DIR"/queued/*-pa-p1.md
  run cmd_starved
  assert_failure
  assert_output --partial "and the human's urgent items wait on it:"
  assert_output --partial 'mine (urgent from the human'
  assert_output --partial 'pa-p1 (a ready phase of a plan the human approved'
  # With none of the human's left, load holding the rest is no starvation.
  agent-queue move mine done --status cancelled --why test >/dev/null
  agent-queue move pa-p1 done --status cancelled --why test >/dev/null
  queued_item plain high "$old"
  run cmd_starved
  assert_output --partial 'so nothing is starved'
}

@test "sprint top-up: an urgent sprint row still on the board is queued ahead of the queue pass, and a full pace target holds its start" {
  full_fleet
  row game human sp-1 "- [ ] fix(game): boss soft-locks #urgent $T <!-- id:sp-1 -->"
  verdict game human sp-1 dispatch S 1 boss
  # The top-up queues up to DISPATCH_LOW_WATER at a full fleet; one queued item already meets that low water,
  # so the low-water fill (which promotes any row whatever holds starts) takes nothing.
  export DISPATCH_LOW_WATER=1
  queued_item filler low "$(date -u +%FT%TZ)"
  # Negative control: no open sprint, so the row stays on the board behind the full target.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ -z "$(qitem queued sp-1)" ] || fail "the row was queued with no sprint open"
  jq -nc '[{project: "game", queued: false, tasks: [{id: "sp-1", state: "open"}]}]' > "$NOTES_FIXTURE/board.sprints"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'queued 1 dispatchable row(s) of the open sprint ahead of the queue pass'
  [ -n "$(qitem queued sp-1)" ] || fail "the open sprint's row was not queued"
  refute_output --partial 'started queue item sp-1'
}

# 2026-12-08: razer-laptop held 7 to 10 run units against its holder cap of 6 for 245 of 1283 min, the floors' starts passing the cap.
@test "holder cap: at this machine's cap an item places on a worker or waits, and a red no worker may run waits too (ar-7433 P6)" {
  project game beta "$SANDBOX/repos/game"
  acct main:ok
  export FLEET_HOST=holder-a DISPATCH_HOLDER_MAX_LIVE="holder-a:0" DISPATCH_PER_PASS=3
  agent-queue add --project game --slug hi --priority high "plain high" >/dev/null
  # No worker takes it, so it waits rather than start here past the cap.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'started queue item hi'
  assert_not_called 'wt new'
  # A worker with a free unit takes it.
  worker '2.0 16 1 50' true
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item hi on razer-laptop'
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=hi"
  # A red stays on this machine (host_agent), and no floor starts it past the cap.
  agent-queue add --project game --slug r1 --tags 'red cause:a' "fix r1" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'started queue item r1'
}
