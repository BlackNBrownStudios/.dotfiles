#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split off fleet_dispatch_run_holds_part10.bats to keep each file under 220 s (ar-10489).

load 'fleet_dispatch_run_holds'

# ar-4935: room is the starts that fit a runnable item. A worker's free unit is no room for an item that stays here
# (cloud-ok, as red), so close_to_start_p90_s owes no start while this machine's units are full.
@test "room record: a worker's free unit is room only for an item it takes; an item that stays here on full units records room 0 (ar-4935)" {
  local f="$HOME/.local/state/agentctl/fleet-dispatch/room.jsonl"
  six_of_six_units
  # this machine's memory holds no session (0 above the 20% floor)
  export FLEET_HOST=holder-a
  printf 'MemTotal: 10485760 kB\nMemAvailable: 2621440 kB\n' > "$DISPATCH_MEMINFO"
  WORKER_MEM=$(mem_slots 2) worker '2.0 16 1 50' true
  agent-queue add --project game --slug stays-here --priority high --tags cloud-ok "stays here" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -s "$f" ] || fail "no room record: $output"
  assert_equal "$(tail -n 1 "$f" | jq -c '[.runnable, .room]')" '[1,0]'
  # NEGATIVE CONTROL: the same item with no cloud-ok tag goes to the worker, so one of its free units is room
  agent-queue add --project game --slug goes-out --priority high "goes out" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(tail -n 1 "$f" | jq -c '[.runnable, .room]')" '[2,1]'
}

@test "room record: each start uses up its place's units; two items that stay here take the one unit free here, not the worker's (ar-4935)" {
  local f="$HOME/.local/state/agentctl/fleet-dispatch/room.jsonl"
  six_of_six_units
  # this machine's memory holds 1 session and the worker 2: free units alone read room 3
  export FLEET_HOST=holder-a
  printf 'MemTotal: 10485760 kB\nMemAvailable: 3670016 kB\n' > "$DISPATCH_MEMINFO"
  WORKER_MEM=$(mem_slots 2) worker '2.0 16 1 50' true
  agent-queue add --project game --slug stays-a --priority high --tags cloud-ok "stays a" >/dev/null
  agent-queue add --project game --slug stays-b --priority high --tags cloud-ok "stays b" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -s "$f" ] || fail "no room record: $output"
  assert_equal "$(head -n 1 "$f" | jq -c '[.runnable, .room]')" '[2,1]'
}

@test "pass record: a start on the human floor writes started 1, floor true and paced true (ar-5022, ar-9852)" {
  project game beta "$SANDBOX/repos/game"
  room_on_floor
  stub wt 'echo "game-agent-1"'
  agent-queue add --project game --slug hu --priority urgent "human urgent" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(last_pass)" '{"outcome":"WORKED","gate":"","started":1,"floor":true,"paced":true}'
}

@test "pass record: a start with room under the pace writes floor false, the negative control of the floor start (ar-5022)" {
  game_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(last_pass)" '{"outcome":"WORKED","gate":"","started":1,"floor":false,"paced":false}'
}

@test "pass record: a start that failed writes FAILED with the gate 'a start failed' (ar-5022)" {
  game_ready
  stub wt 'exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_failure
  assert_equal "$(last_pass)" '{"outcome":"FAILED","gate":"a start failed","started":0,"floor":false,"paced":false}'
}

# ar-9861: room-fits counts free units, not the holds a pick then applies, so a read whose every runnable item was held
# recorded room the pass could not start, and close_to_start_p90_s counted closes waiting on it. The line's room is
# what the read's own picks readied (room_flush).
@test "room record: a read whose runnable item a hold keeps from starting records room 0; one it starts records its room (ar-9861)" {
  local f="$HOME/.local/state/agentctl/fleet-dispatch/room.jsonl"
  project game beta "$SANDBOX/repos/game"
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"   # over this machine's load pace, and no worker
  agent-queue add --project game --slug held-by-load --priority high "held by load" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -s "$f" ] || fail "no room record: $output"
  assert_not_called 'wt new'
  assert_equal "$(tail -n 1 "$f" | jq -c '[.runnable, .room, .held]')" '[1,0,"machine"]'   # the gate held it (ar-10368)
  # NEGATIVE CONTROL: under the load pace the same item starts, and the read that started it owed that start
  echo "1.00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_called 'wt new'
  assert_equal "$(tail -n 1 "$f" | jq -c '[.runnable, .room, .held]')" '[1,1,null]'
}

# ar-11042: a judge that failed ends the pass FAILED, but after its queue pass: the picks were known, so an item they held
# is no start the room owed. The fault's rc uncapped the line and it read room 1.
@test "room record: a held item is no room owed when the pass then fails on its judge (ar-11042)" {
  local f="$HOME/.local/state/agentctl/fleet-dispatch/room.jsonl"
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash' "- [ ] fix crash $T"
  echo 'not the schema object' > "$NOTES_FIXTURE/judge.out"
  project home-config beta "$SANDBOX/repos/home-config"; mkdir -p "$SANDBOX/repos/home-config"
  k3s_nodes 1   # holds cluster work at its pick, past every gate
  agent-queue add --project home-config --slug fix-hc --priority high "fix the cluster janitor" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'could not judge the new rows'
  assert_equal "$(outcome)" FAILED
  assert_not_called 'wt new'
  assert_equal "$(tail -n 1 "$f" | jq -c '[.runnable, .room, .held]')" '[1,0,"cluster"]'   # the pick's hold, named (ar-10368)
}

# /code-review high on ar-9861: the room line waits for its read's picks, and only a timed pass arms pass_stopped, so a
# kick its unit stopped mid-start lost the read it had made. main's kick arm writes it on TERM, owing what fit.
@test "room record: a kick stopped by TERM in its start still writes its room read, owing what fit (ar-9861)" {
  local f="$HOME/.local/state/agentctl/fleet-dispatch/room.jsonl"
  project game beta "$SANDBOX/repos/game"
  echo "1.00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug stopped-kick --priority high "stopped in its start" >/dev/null
  # A stub the kick's start calls TERMs the kick's main shell, as its unit's stop does (the walk of ar-8757's test).
  stub wt 'p=$PPID; top=; while [ "$p" -gt 1 ] && ! tr "\0" " " < /proc/$p/cmdline | grep -q bats-exec; do tr "\0" " " < /proc/$p/cmdline | grep -q "fleet-dispatch kick" && top=$p; p=$(awk "{print \$4}" /proc/$p/stat); done; kill -TERM "${top:?no kick found}"; echo game-agent-1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_failure 143
  [ -s "$f" ] || fail "the stopped kick wrote no room line: $output"
  assert_equal "$(tail -n 1 "$f" | jq -c '[.runnable, .room]')" '[1,1]'
}

# ar-11333: a kick held the merge queue's "fast tier (unit 4/55)" to its deadline: `wait -n` missed a launch that ended
# as it was asked, and waited on the .wake watch alone. The miss is bash's own race (1 round in 189 to 4398 here), so no
# single run shows it; what holds is that nothing left in fleet-dispatch's bash waits by `wait -n`. round_wait is
# kicklaunch.rs's now, which reaps each launch beside the wake watch (roundnext.rs tests a child ended before the call).
@test "nothing in fleet-dispatch's bash waits by wait -n (ar-11333)" {
  run grep -rnE '^[^#]*\bwait +-[a-z]*n' "$REPO_ROOT/.local/src/fleet-dispatch" --include='*.sh' --include=fleet-dispatch
  assert_failure 1
}

# ar-12890: every start of a multi-pick round paid the whole pick phase (p90 23 s) before its first launch. A local pick
# now launches as it is placed. The pick's account read (`room --json`, which only a pick makes: a start carries
# START_ORIGIN) is slowed, and each launch and each read's end is stamped.
slow_picks() {
  sed -i '2i if [ "$1 ${2:-}" = "room --json" ] \&\& [ -z "${START_ORIGIN:-}" ]; then command -p sleep 3; echo "pick-read-end $(date +%s.%N)" >> "$NOTES_FIXTURE/stamps.log"; fi' "$SANDBOX/bin/claude-acct"
  stub wt 'echo "wt $* :: $WT_NEW_CMD" >> "$NOTES_FIXTURE/calls.log"; echo "wt-new $(date +%s.%N)" >> "$NOTES_FIXTURE/stamps.log"; echo "game-agent-1"'
}

@test "a local pick launches once it is placed, before the round's next pick ends (ar-12890)" {
  run_room 2
  game_ready
  : > "$NOTES_FIXTURE/rows.game.human"
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  agent-queue add --project game --slug fix-sound --priority high "Fix the sound" >/dev/null
  slow_picks
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-menu"
  assert_called "wt new --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-sound"
  local first last
  first=$(awk '$1 == "wt-new" { print $2; exit }' "$NOTES_FIXTURE/stamps.log")
  last=$(awk '$1 == "pick-read-end" { t = $2 } END { print t }' "$NOTES_FIXTURE/stamps.log")
  [ -n "$first" ] && [ -n "$last" ] || fail "no stamps: $(cat "$NOTES_FIXTURE/stamps.log")"
  awk -v a="$first" -v b="$last" 'BEGIN { exit !(a < b) }' || fail "the first launch ($first) came after the last pick's read ended ($last)"
}

@test "a pass a gate holds launches nothing, however slow its picks (ar-12890)" {
  run_room 2
  game_ready
  : > "$NOTES_FIXTURE/rows.game.human"
  echo "$(( $(nproc) * 20 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  agent-queue add --project game --slug fix-sound --priority high "Fix the sound" >/dev/null
  slow_picks
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_not_called 'wt new'
  ! grep -q '^wt-new' "$NOTES_FIXTURE/stamps.log" 2>/dev/null || fail "a gated pass launched"
}
