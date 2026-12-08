#!/usr/bin/env bats
# fleet-dispatch, a `run` pass against its gates and pacing: presence, committed rows, the gate read before each start, canaries in queue order and the canary top-up.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them;
# the fixtures and setup they share are in common.bash beside it.

load 'common'

@test "room gone by the start: BLOCKED names the closest account and how far past its pace, from room's own line" {
  game_ready
  # the away target's and the gate's asks find room; the start's ask, a moment later, finds none
  acct alt:ok:/home/u/.claude-personal
  mv "$NOTES_FIXTURE/acct.json" "$NOTES_FIXTURE/acct.0.json"
  cp "$NOTES_FIXTURE/acct.0.json" "$NOTES_FIXTURE/acct.1.json"
  acct "alt:pace:/home/u/.claude-personal:1 point over its weekly pace (15% used, 9% of its week gone, 5 points of slack)"
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'no account has room; alt is the closest, 1 point over its weekly pace (15% used, 9% of its week gone, 5 points of slack), and no queue item has a source with room'
  assert_equal "$(outcome)" BLOCKED
  assert_not_called 'wt new'
}

# 2026-11-18: a present trickle of 4 board starts an hour beside the spend-elastic pace target held a
# day of board work from draining while the human was here. A board item now starts under the same
# gates as any queue item, here or away.
@test "run while the human is here starts board items while the present pace target has room, and holds them when it has none" {
  game_ready
  row game human 'second row' "- [ ] second row #high $T"
  verdict game human 'second row' dispatch S 1 other
  stub fleet-presence 'echo "here 3 desktop"'
  export DISPATCH_PER_PASS=3 DISPATCH_TARGET_PRESENT=6 DISPATCH_TARGET_AWAY=50
  fleet_state 8
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'at 8 live sessions, the present pace target is 6, starting nothing'
  assert_not_called 'wt new'
  fleet_state 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(grep -c 'wt new' "$NOTES_FIXTURE/calls.log")" 2
  assert_equal "$(outcome)" WORKED
  refute grep -q 'present start' "$FLEET_DISPATCH_JOURNAL"
}

@test "run counts unreadable presence as here: the present pace target holds, not the away one" {
  game_ready
  export DISPATCH_TARGET_PRESENT=6 DISPATCH_TARGET_AWAY=50
  fleet_state 8
  stub fleet-presence 'exit 2'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'the present pace target is 6'
  assert_not_called 'wt new'
}

@test "run at or over DISPATCH_LOW_WATER, with the cleanup floor off, promotes no plain row, and 0 promotes one only for an empty queue" {
  game_ready
  export DISPATCH_PER_PASS=1 DISPATCH_LOW_WATER=2
  agent-queue add --project game --slug one "one"
  agent-queue add --project game --slug two "two"
  agent-queue add --project game --slug three "three"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  refute_output --partial 'low water'
  assert_not_called 'judge called'
  [ -z "$(qitem queued gm-1)" ] || fail "the board was read over the low water"
  export DISPATCH_LOW_WATER=0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -z "$(qitem queued gm-1)" ] || fail "low water 0 read the board with items runnable"
}

@test "run with the requested class at its min_live, or no min_live, promotes no requested row" {
  export DISPATCH_PER_PASS=1 DISPATCH_LOW_WATER=1
  class_floors 2 0
  project game beta "$SANDBOX/repos/game"
  row game human 'the ask' "- [ ] fix(game): the bench is throwable #requested $T"
  verdict game human 'the ask' dispatch S 1 bench
  agent-queue add --project game --slug r1 --tags requested "r1"
  agent-queue add --project game --slug r2 --tags requested "r2"
  agent-queue add --project game --slug r3 --tags requested "r3"
  agent-queue add --project game --slug r4 --tags requested "r4"
  agent-queue add --project game --slug r5 --tags requested "r5"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  # the pass starts r1, which leaves 4 runnable requested items: the minimum of 2 is met
  refute_output --partial "under its min_live"
  assert_not_called 'judge called'
  [ -z "$(qitem queued gm-1)" ] || fail "the floor read the board with the minimum met"
  class_floors 0 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -z "$(qitem queued gm-1)" ] || fail "min_live 0 read the board"
  # negative control: with the minimum over the runnable requested items the next pass promotes the same row
  class_floors 9 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --regexp 'requested is [0-9]+ under its min_live'
  [ -n "$(qitem queued gm-1)" ] || fail "under the floor the requested row was not promoted"
}

@test "committed rows: over the low water a pass still promotes an agent row whose gates cleared, with no verdict; a pending gate and a plain row do not" {
  # 2026-11-19: ar-2894 (#at/2026-11-18/1800) sat 10h past its time and #after/ rows past their closed
  # row, as no pass over the low water read the board for committed rows.
  export DISPATCH_PER_PASS=1 DISPATCH_LOW_WATER=1
  project game beta "$SANDBOX/repos/game"
  # at/0000 is past at any hour; at/2099-01-01/0000 is ahead at every hour.
  row game agent ga-1 "- [ ] check(game): re-measure at its hour $T #urgent #at/0000 <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] feat(game): years out $T #at/2099-01-01/0000 <!-- id:ga-2 -->"
  row game agent ga-3 "- [ ] feat(game): no gate at all $T <!-- id:ga-3 -->"
  verdict game agent ga-3 dispatch S 1 bench
  agent-queue add --project game --slug r1 "r1"
  agent-queue add --project game --slug r2 "r2"
  agent-queue add --project game --slug r3 "r3"
  agent-queue add --project game --slug r4 "r4"
  agent-queue add --project game --slug r5 "r5"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_not_called 'judge called'
  [ -n "$(qitem queued ga-1)" ] || fail "the committed row was not promoted over the low water"
  [ -z "$(qitem queued ga-2)" ] || fail "a row whose gate is still pending was promoted"
  [ -z "$(qitem queued ga-3)" ] || fail "a plain row was promoted over the low water"
}

@test "committed rows: a timed release row the human asked for is promoted with the default registry (ar-7792)" {
  # The release kind is on by default: /release never cuts (release-guard.py; the cut lanes cut), so
  # CD ships an approved release row with no ask. The next test turns the switch off.
  export DISPATCH_PER_PASS=2 DISPATCH_LOW_WATER=1
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [ ] release(steam): set the beta build live on default $T #urgent #requested #at/2026-01-01/0400 <!-- id:ga-1 -->"
  agent-queue add --project game --slug r1 "r1"
  agent-queue add --project game --slug r2 "r2"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  agent-queue show ga-1 >/dev/null 2>&1 || fail "a timed release row was not promoted with the default registry"
}

@test "committed rows: a timed row (#requested #at/) of a kind that is off stays on the board; its kind's switch holds it, not the gate" {
  # The release kind is on by default (ar-7792: /release never cuts, the cut lanes do), so the switch is
  # turned off in a sandbox copy. A plain check row with the same gate is the negative control.
  export DISPATCH_PER_PASS=2 DISPATCH_LOW_WATER=1
  jq '.release.enabled = false' "$DISPATCH_KINDS" > "$SANDBOX/kinds.json"; export DISPATCH_KINDS="$SANDBOX/kinds.json"
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [ ] release(steam): the cut $T #urgent #requested #at/2026-01-01/0400 <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] check(game): re-measure at its hour $T #urgent #requested #at/2026-01-01/0400 <!-- id:ga-2 -->"
  agent-queue add --project game --slug r1 "r1"
  agent-queue add --project game --slug r2 "r2"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  ! agent-queue show ga-1 >/dev/null 2>&1 || fail "a timed release row was promoted with its kind off"
  agent-queue show ga-2 >/dev/null 2>&1 || fail "the timed check row (negative control) was not promoted"
}

@test "an item already queued in a client's work project is never started on another machine; the next item is (ar-6083)" {
  two_items
  jq '. + {clients: {acme: {profile: "acmework"}}} | .trackers.game.client = "acme"' "$DISPATCH_PROJECT_MAP" > "$SANDBOX/m" && mv "$SANDBOX/m" "$DISPATCH_PROJECT_MAP"
  export PROJECT_MACHINE_PROFILE=personal
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_output --partial "queue item fix-game is in game, a client's work project hidden on this machine: never started here"
  refute_output --partial 'would start queue item fix-game'
  assert_output --partial 'would start queue item fix-app: app oneshot low'
  assert_not_called 'wt new'
}

@test "run --dry-run names each held item and the one that would start while its head's project is held" {
  two_items
  cluster_red game
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_output --partial 'queue item fix-game waits: infra: k3s nodes red'
  assert_output --partial 'would start queue item fix-app: app oneshot low'
  assert_not_called 'wt new'
}

@test "a pass reads the gate again before each later round, and stops there still WORKED" {
  two_items
  export DISPATCH_PER_PASS=3
  # A round picks both before either launches, so the load the first start makes is seen by the next round:
  # with DISPATCH_LAUNCH_FAIL_RUN=1 the first round holds one pick (ar-4935).
  export DISPATCH_LAUNCH_FAIL_RUN=1
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; echo "99.0 99.0 99.0 1/1 1" > "$DISPATCH_LOADAVG"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item fix-game'
  assert_output --partial 'the pass stops after 1 started'
  refute_output --partial 'started queue item fix-app'
  refute_output --partial 'under-used'
  assert_equal "$(outcome)" WORKED
}

@test "with no DISPATCH_PER_PASS a pass starts every item the gates allow" {
  two_items
  agent-queue add --project app --slug fix-app-2 "fix the app again"
  unset DISPATCH_PER_PASS
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(grep -c 'started queue item fix-' <<<"$output")" 3
  refute_output --partial 'under-used'
  assert_equal "$(outcome)" WORKED
}

@test "with no DISPATCH_PER_PASS the load recent starts will add still ends the pass, and a dry run stops at the same start" {
  two_items
  unset DISPATCH_PER_PASS
  export DISPATCH_START_LOAD="$(nproc)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_equal "$(grep -c 'would start queue item' <<<"$output")" 1
  assert_output --partial 'for 1 started in the last 5 min on'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(grep -c 'wt new' "$NOTES_FIXTURE/calls.log")" 1
  assert_output --partial 'the pass stops after 1 started'
}

@test "a pass a limit stopped while work waits and the gates are open says which limit, still WORKED" {
  two_items
  agent-queue add --project app --slug fix-app-2 "fix the app again"
  export DISPATCH_PER_PASS=1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'under-used: started 1, DISPATCH_PER_PASS is the limit while 2 runnable wait'
  grep -q 'under-used: started 1, DISPATCH_PER_PASS is the limit, 2 runnable left' "$FLEET_DISPATCH_JOURNAL" || fail "the log records it"
  assert_equal "$(outcome)" WORKED
}

# ar-1041: a start the sprint floor made earlier in the pass takes room off the queue's, so the queue's own room was under DISPATCH_PER_PASS and the message named the pace target.
@test "a pass whose sprint floor took part of DISPATCH_PER_PASS still names DISPATCH_PER_PASS as the limit" {
  two_items
  agent-queue add --project app --slug fix-app-2 "fix the app again"
  jq -nc '[{project: "game", queued: false, tasks: [{id: "sp-urg", state: "open"}]}]' > "$NOTES_FIXTURE/board.sprints"
  agent-queue add --project game --slug sp-urg --priority urgent --tags sprint --from board:game:sp-urg "sprint, urgent" >/dev/null
  export DISPATCH_PER_PASS=2 DISPATCH_SPRINT_FLOOR=1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item sp-urg on the sprint floor'
  assert_output --partial 'under-used: started 1, DISPATCH_PER_PASS is the limit while 2 runnable wait'
  refute_output --partial 'under-used: started 1, the '
  grep -q 'under-used: started 1, DISPATCH_PER_PASS is the limit, 2 runnable left' "$FLEET_DISPATCH_JOURNAL" || fail "the log records it"
}

@test "a pass's own earlier start counts against the load room too" {
  two_items
  export DISPATCH_START_LOAD="$(nproc)" DISPATCH_PER_PASS=2
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(grep -c 'wt new' "$NOTES_FIXTURE/calls.log")" 1
  assert_output --partial 'for 1 started in the last 5 min on'
  assert_output --partial 'the pass stops after 1 started'
}

@test "run publishes NOOP when a gate stops it or no row qualifies" {
  game_ready
  # The low-water top-up promotes rows whatever holds starts; at 0 it stays out of this case.
  export DISPATCH_LOW_WATER=0
  echo '30.00 30.00 30.00 1/1 1' > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(outcome)" NOOP
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  rm -f "$HOME/.local/state/agentctl/fleet-dispatch/last-outcome"
  stub fleet-presence 'echo "away 45 tmux"'
  : > "$NOTES_FIXTURE/rows.game.human"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'no row qualifies'
  assert_equal "$(outcome)" NOOP
}

@test "run publishes BLOCKED when a gate leaves a queue item waiting, the human's dispatch hold included, so its Stopped line and runner row show it" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug fix-game --priority high "fix the game" >/dev/null
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'queue item fix-game waits'
  assert_equal "$(outcome)" BLOCKED
  stub agent-hold '[ "$2" = dispatch ] || exit 0; echo "held: dispatch since 2026-11-12T09:04:57-0800 by dotfiles: until the queue is set up"; exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'held (agent-hold dispatch) by dotfiles: until the queue is set up'
  assert_equal "$(outcome)" BLOCKED
  DISPATCH_STARVED_MIN=0 run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_failure
  assert_line --index 0 --regexp '^Dispatch stopped [0-9]+s: held by dotfiles: until the queue is set up\. Clears with agent-hold release dispatch\.$'
  assert_line 'Dispatch held since 2026-11-12T09:04:57-0800 by dotfiles: until the queue is set up. Clears with agent-hold release dispatch.'
  assert_not_called 'wt new'
}

@test "a dry run publishes nothing, past a gate or at one" {
  game_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_equal "$(outcome)" ''
  stub fleet-presence 'echo "here 0 tmux"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_equal "$(outcome)" ''
}

@test "tier3 gate: a tier-3 row is pulled by the day fill, and its item starts behind the red-fix gate on the account room names" {
  pr_lane_ready
  row agent-runtime agent 'fix it' '- [ ] fix it #tier/3'
  pr_lane_verdict 'fix it' hooks
  acct alt:ok:/acct/alt
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "app-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'CLAUDE_CONFIG_DIR=/acct/alt claude'
  assert_called '/one-shot fix it'
  assert_not_called '--pr-only'
  [ -n "$(qitem running gm-1)" ] || fail "tier3 item not started"
}

@test "a run start logs its model-lane pick and stamps lane_run on the item, at the dispatch floor" {
  game_ready
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"
    case "$1" in classify) echo "{\"lane\":\"sonnet\",\"by\":\"rule\",\"model\":\"sonnet\",\"dispatch_model\":\"sonnet\"}" ;; log) echo run-7 ;; esac'
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1: game: fix-menu'
  assert_called 'model-lane classify Fix the menu sides --floor sonnet'
  assert_not_called 'model-lane classify Fix the menu sides --floor sonnet --size'
  assert_not_called '--kind'   # a bare row has no kind, and a verdict with no class logs none
  assert_called 'claude --model sonnet'
  assert_called 'model-lane log --item fix-menu --task Fix the menu sides --lane sonnet --by rule --picked sonnet --ran sonnet'
  assert_not_called '--class'
  f=$(qitem running fix-menu)
  assert_equal "$(qfield "$f" model) $(qfield "$f" lane_run)" 'sonnet run-7'
}

@test "a queue item still waits on every other gate, and a dry run names it and starts nothing" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  stub agent-hold '[ "$2" = dispatch ] || exit 0; echo "held: dispatch since 2026-11-12T09:04:57-0800 by binks: load"; exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'held (agent-hold dispatch) by binks: load, queue item mine waits'
  stub agent-hold 'exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_output --partial 'would start queue item mine: game oneshot high'
  assert_not_called 'wt new'
  [ -n "$(qitem queued mine)" ] || fail "dry run moved the item"
}

@test "a real pass leaves its headroom for stats; a dry pass, or one older than three passes, gives none" {
  two_items
  export DISPATCH_PER_PASS=1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  [ ! -e "$FLEET_DISPATCH_DIR/headroom.json" ] || fail "a dry pass wrote the snapshot"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(jq -r '[.could_start, .runnable] | @tsv' "$FLEET_DISPATCH_DIR/headroom.json")" $'1\t1'
  run dispatch_stats
  assert_equal "$(jq -r .could_start <<<"$output")" 1
  assert_equal "$(jq -c '[.room_live_runs, .room_max_live, .room_live_hand, .room_held_slots, .room_held_load, .room_total_live, .room_load_at_hold]' <<<"$output")" '[0,25,0,0,0,0,null]'
  # stats --room is the slot count alone (ar-1737): the same number, with no queue or board read behind it
  run dispatch_stats --room
  assert_equal "$output" '{"room_max_live":25}'
  touch -d '-46 minutes' "$FLEET_DISPATCH_DIR/headroom.json"
  run dispatch_stats
  assert_equal "$(jq -c '[.could_start, .room_max_live]' <<<"$output")" '[null,null]'
  run dispatch_stats --room
  assert_equal "$output" '{}'
  run dispatch_stats --rooms
  assert_failure 2
}

@test "stats --kick joins each kick start to its wake: p95 of wake-to-start, starts that started nothing left out (ar-6878)" {
  local d="$AGENTCTL_STATE_DIR/fleet-dispatch-kick" now i
  mkdir -p "$d"
  now=$(date +%s)
  : > "$d/activity.log"
  # ten starts that waited 10, 20, ... 100 s, a kick that started nothing 500 s after its wake, a start older than the window, a line with no wake
  for i in 1 2 3 4 5 6 7 8 9 10; do
    printf '[%s] outcome=WORKED kick: started queue item q%s on the run floor [wake %s item-added q%s]\n' \
      "$(date -d "@$(( now - 3600 + i * 10 ))" --iso-8601=seconds)" "$i" "$(( now - 3600 ))" "$i" >> "$d/activity.log"
  done
  printf '[%s] outcome=NOOP kick: at the pace target (5 of 3 live), starting nothing [wake %s item-added x]\n' \
    "$(date -d "@$(( now - 3000 ))" --iso-8601=seconds)" "$(( now - 3500 ))" >> "$d/activity.log"
  printf '[%s] outcome=WORKED kick: started queue item old [wake %s item-added old]\n' \
    "$(date -d "@$(( now - 9 * 86400 ))" --iso-8601=seconds)" "$(( now - 9 * 86400 - 400 ))" >> "$d/activity.log"
  printf '[%s] outcome=WORKED started queue item nowake on the run floor\n' "$(date -d "@$(( now - 100 ))" --iso-8601=seconds)" >> "$d/activity.log"
  run dispatch_stats --kick 7
  assert_success
  # wakes counts distinct wake epochs in the window; coverage is the whole log's span, so its 9-day-old wake fills 7 days and not 30
  assert_equal "$(jq -c '[.starts, .p50_s, .p95_s, .max_s, .over_60s, .wakes, .full_window]' <<<"$output")" '[10,50,100,100,4,2,true]'
  run dispatch_stats --kick 30
  assert_equal "$(jq -c '[.starts, .full_window]' <<<"$output")" '[11,false]'
  run dispatch_stats --kick 7 7
  assert_failure 2
  run dispatch_stats --kick x
  assert_failure 2
  rm "$d/activity.log"
  run dispatch_stats --kick
  assert_failure 1
}

@test "negative control: a fleet worker over its own load pace gets no session, and the pass says why" {
  game_ready
  worker '64.0 16 1 50'
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'over the'
  assert_not_called 'wt new'
  [ -n "$(qitem queued fix-menu)" ] || fail "fix-menu left the queue"
}

# Plan vast-soaring-prism P3: the canary floor that started canaries past a full pace target is gone;
# a canary is a cleanup-class item (classes.json) and starts in queue order like any other.
@test "canary: a fleet past its pace target starts no canary; with room it starts in queue order, on no floor" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_TARGET_AWAY=6 DISPATCH_RED_FLOOR=0 DISPATCH_PER_PASS=3
  fleet_state 8
  agent-queue add --project game --slug ca1 --priority high --from canary --tags canary "check(canary): a 2026w47" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'at 8 live sessions, the away pace target is 6, starting nothing'
  assert_not_called 'wt new'
  [ -n "$(qitem queued ca1)" ] || fail "ca1 left the queue past a full target"
  # Positive control: with room, the same canary starts as a plain queue item.
  fleet_state 5
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item ca1'
  refute_output --partial 'canary floor'
}

# 2026-11-18: the weekly retro filed 149 canaries at once, and the queue counts every one of them (ar-3029).
@test "canary top-up: a pass queues the canaries DISPATCH_CANARY_KEEP lacks as dispatch's pull; a met keep, a held dispatch and a dry run ask for none" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_TARGET_AWAY=6 DISPATCH_RED_FLOOR=0 DISPATCH_PER_PASS=3 DISPATCH_CANARY_KEEP=3
  fleet_state 8
  stub fleet-triage "[ \"\$1\" = canary ] || exit 0; echo \"\$*\" >> '$SANDBOX/bench.calls'; echo 'canary: 2 queued for 2026w47'"
  agent-queue add --project game --slug ca1 --priority high --from canary --tags canary "check(canary): a 2026w47" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(cat "$SANDBOX/bench.calls")" 'canary queue --max 2'
  assert_output --partial 'canary top-up (keep 3, 1 queued, 2 wanted): canary: 2 queued for 2026w47'
  # Negative controls: a keep met by queued items, a held dispatch and a dry run ask for nothing.
  rm "$SANDBOX/bench.calls"
  agent-queue add --project game --slug ca2 --priority high --from canary --tags canary "check(canary): b 2026w47" >/dev/null
  agent-queue add --project game --slug ca3 --priority high --from canary --tags canary "check(canary): c 2026w47" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ ! -e "$SANDBOX/bench.calls" ] || fail "a met keep asked: $(cat "$SANDBOX/bench.calls")"
  agent-queue move ca3 done --status ok >/dev/null
  stub agent-hold '[ "$2" = dispatch ] && exit 1; exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ ! -e "$SANDBOX/bench.calls" ] || fail "a held dispatch asked: $(cat "$SANDBOX/bench.calls")"
  stub agent-hold 'exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  [ ! -e "$SANDBOX/bench.calls" ] || fail "a dry run asked: $(cat "$SANDBOX/bench.calls")"
  DISPATCH_CANARY_KEEP=0 run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ ! -e "$SANDBOX/bench.calls" ] || fail "a keep of 0 asked: $(cat "$SANDBOX/bench.calls")"
  # Positive control: the same pass with dispatch free and no dry run asks for the one missing.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(cat "$SANDBOX/bench.calls")" 'canary queue --max 1'
}

# 2026-12-04: every pass asked for canaries no lane could queue (no source, a spent quota, the week queued), about 20s a pass for nothing (ar-7459).
@test "canary top-up: a top-up that queued nothing is not asked again in its week for DISPATCH_CANARY_IDLE_MIN; a new week or the time passing asks again" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_TARGET_AWAY=6 DISPATCH_RED_FLOOR=0 DISPATCH_PER_PASS=3 DISPATCH_CANARY_KEEP=3 DISPATCH_CANARY_IDLE_MIN=60
  fleet_state 8
  stub fleet-triage "[ \"\$1\" = canary ] || exit 0; echo \"\$*\" >> '$SANDBOX/bench.calls'; echo 'canary: codex/sol not queued, no source'"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(cat "$SANDBOX/bench.calls")" 'canary queue --max 3'
  rm "$SANDBOX/bench.calls"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ ! -e "$SANDBOX/bench.calls" ] || fail "an idle top-up asked again within the hour: $(cat "$SANDBOX/bench.calls")"
  # Positive controls: the idle stamp of an earlier week, or one older than the cadence, asks again.
  echo "2000w01 $(date +%s)" > "$FLEET_DISPATCH_DIR/canary-idle"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(cat "$SANDBOX/bench.calls")" 'canary queue --max 3'
  rm "$SANDBOX/bench.calls"
  echo "$(date +%Gw%V) $(( $(date +%s) - 3601 ))" > "$FLEET_DISPATCH_DIR/canary-idle"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(cat "$SANDBOX/bench.calls")" 'canary queue --max 3'
  # A top-up that queued one clears the stamp, so the next pass asks again.
  rm "$SANDBOX/bench.calls"
  stub fleet-triage "[ \"\$1\" = canary ] || exit 0; echo \"\$*\" >> '$SANDBOX/bench.calls'; echo 'canary: 1 queued for 2026w47'"
  echo "2000w01 0" > "$FLEET_DISPATCH_DIR/canary-idle"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ ! -e "$FLEET_DISPATCH_DIR/canary-idle" ] || fail "a top-up that queued kept the idle stamp"
  # A top-up that failed is not stamped: the next pass asks again.
  stub fleet-triage "[ \"\$1\" = canary ] || exit 0; echo \"\$*\" >> '$SANDBOX/bench.calls'; echo 'canary: the queue is unreadable, so no lane is topped up'; exit 1"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ ! -e "$FLEET_DISPATCH_DIR/canary-idle" ] || fail "a failed top-up wrote the idle stamp: $(cat "$FLEET_DISPATCH_DIR/canary-idle")"
}

# backfill_ready: game (set to backfill) and app each with a row the judge reads as dispatch.
backfill_ready() {
  game_ready
  project app beta "$SANDBOX/repos/app"
  row app human 'fix app crash' "- [ ] fix app crash #high $T"
  verdict app human 'fix app crash' dispatch
  export DISPATCH_BACKFILL_PROJECTS=game
}

@test "backfill: a #dispatch/backfill project's rows wait while another board has a row that qualifies, and go once none has" {
  backfill_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_output --partial 'would queue: app (beta) human'
  refute_output --partial 'would queue: game'
  assert_output --partial 'backfill: game wait, since other boards have rows that qualify'
  # app's board done: the pass opens the backfill projects and takes game's row
  : > "$NOTES_FIXTURE/rows.app.human"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_output --partial 'backfill: no other board has a row that qualifies, so the backfill projects (game) are read'
  assert_output --partial 'would queue: game (beta) human, fleet, fix crash on load'
  # negative control: with game on, its row goes beside app's (room for both) with no backfill step
  row app human 'fix app crash' "- [ ] fix app crash #high $T"
  DISPATCH_BACKFILL_PROJECTS='' DISPATCH_LOW_WATER=5 run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_output --partial 'would queue: game'
  refute_output --partial 'backfill:'
}

@test "backfill: a pass a gate stops never opens the backfill projects, nor does the low-water top-up after it" {
  backfill_ready
  : > "$NOTES_FIXTURE/rows.app.human"
  echo '30.00 30.00 30.00 1/1 1' > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(outcome)" NOOP
  refute_output --partial 'backfill: no other board'
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" "$AGENT_QUEUE_DIR/running" 2>/dev/null)" ] || fail "a gated pass queued a backfill row"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  refute_output --partial 'backfill: no other board'
  refute_output --partial 'would queue: game'
}

@test "backfill: a judge stopped on its budget, with another board's row unjudged, never opens the backfill projects" {
  game_ready
  project app beta "$SANDBOX/repos/app"
  row app human 'fix app crash' "- [ ] fix app crash #high $T"
  export DISPATCH_BACKFILL_PROJECTS=game
  stub judge-stub 'exit 75'
  # A real run: a dry run calls no judge.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'judge stopped at its budget'
  assert_output --partial 'backfill: game wait, since the judge stopped on its budget'
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" "$AGENT_QUEUE_DIR/running" 2>/dev/null)" ] || fail "a budget stop queued a backfill row"
}
