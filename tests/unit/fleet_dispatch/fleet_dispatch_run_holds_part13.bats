#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split off fleet_dispatch_run_holds_part10.bats to keep each file under 220 s (ar-10489).

load 'fleet_dispatch_run_holds'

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
