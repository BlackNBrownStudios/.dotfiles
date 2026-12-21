#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split off fleet_dispatch_run_holds_part10.bats to keep each file under 220 s (ar-10489).
# shard-seconds: 104 (main run 50370465881's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_holds'

# ar-4935: room is the starts that fit a runnable item. A worker's free unit is no room for an item that stays here
# (cloud-ok, as stacked or red), so close_to_start_p90_s owes no start while this machine's units are full.
@test "room record: a worker's free unit is room only for an item it takes; an item that stays here on full units records room 0 (ar-4935)" {
  local f="$HOME/.local/state/agentctl/fleet-dispatch/room.jsonl"
  six_of_six_units
  # the pace has room for more, but this machine's memory holds no session (0 above the 20% floor)
  export ACCT_FLEET_CAP=10 FLEET_HOST=holder-a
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
  export ACCT_FLEET_CAP=10 FLEET_HOST=holder-a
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

# ar-9861: room_fits counts free units, not the holds a pick then applies, so a read whose every runnable item was held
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
  assert_equal "$(tail -n 1 "$f" | jq -c '[.runnable, .room]')" '[1,0]'
  # NEGATIVE CONTROL: under the load pace the same item starts, and the read that started it owed that start
  echo "1.00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_called 'wt new'
  assert_equal "$(tail -n 1 "$f" | jq -c '[.runnable, .room]')" '[1,1]'
}

# /code-review high on ar-9861: the room line waits for its read's picks, and only a timed pass arms pass_stopped, so a
# kick its unit stopped mid-start lost the read it had made. main's kick arm writes it on TERM, owing what fit.
@test "room record: a kick stopped by TERM in its start still writes its room read, owing what fit (ar-9861)" {
  local f="$HOME/.local/state/agentctl/fleet-dispatch/room.jsonl"
  project game beta "$SANDBOX/repos/game"
  echo "1.00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug stopped-kick --priority high "stopped in its start" >/dev/null
  # No .wake watch: a kick killed without its trap (the base) orphans it, holding run's output open.
  stub inotifywait 'exit 1'
  # A stub the kick's start calls TERMs the kick's main shell, as its unit's stop does (the walk of ar-8757's test).
  stub wt 'p=$PPID; top=; while [ "$p" -gt 1 ] && ! tr "\0" " " < /proc/$p/cmdline | grep -q bats-exec; do tr "\0" " " < /proc/$p/cmdline | grep -q "fleet-dispatch kick" && top=$p; p=$(awk "{print \$4}" /proc/$p/stat); done; kill -TERM "${top:?no kick found}"; echo game-agent-1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_failure 143
  [ -s "$f" ] || fail "the stopped kick wrote no room line: $output"
  assert_equal "$(tail -n 1 "$f" | jq -c '[.runnable, .room]')" '[1,1]'
}

# ar-9931: the test above aborted 1 run in 30 with 134 ("longjmp causes uninitialized stack frame"). Its TERM landed in
# round_watch's 1 s `read -t`, so main's kick trap ran inside the read; once the trap outlasted the tick, bash jumped back
# into the read. Here the TERM lands 0.3 s into the watch and the trap outlasts the tick every time, which aborted the old
# watch 6 runs in 6 (bash 5.2 and 5.3). A TERM that came early would only pass the old watch, never fail the new one.
@test "round_watch: a TERM while it waits on the watch runs the trap to its exit, never a longjmp abort (ar-9931)" {
  stub inotifywait 'sleep 0.3; kill -TERM $PPID; exit 1'
  run bash -c 'source "$1/.local/src/fleet-dispatch/lib/queue.sh"; DIR=$2; w=
    trap '\''x=$(sleep 1.2); y=$(echo 1); echo trap-done; exit 143'\'' TERM
    round_watch "$2/wake.fifo"; echo "returned $?"' _ "$REPO_ROOT" "$SANDBOX"
  assert_failure 143
  assert_output 'trap-done'
}
