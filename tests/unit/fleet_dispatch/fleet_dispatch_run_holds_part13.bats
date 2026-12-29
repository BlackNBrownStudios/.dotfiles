#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split off fleet_dispatch_run_holds_part10.bats to keep each file under 220 s (ar-10489).
# shard-seconds: 104 (main run 50370465881's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_holds'

# ar-4935: room is the starts that fit a runnable item. A worker's free unit is no room for an item that stays here
# (cloud-ok, as stacked or red), so close_to_start_p90_s owes no start while this machine's units are full.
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
  stub fleet-shepherd 'echo "infra: k3s nodes red"'   # holds cluster work at its pick, past every gate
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
  # No .wake watch: a kick killed without its trap (the base) orphans it, holding run's output open.
  stub inotifywait 'exit 1'
  # A stub the kick's start calls TERMs the kick's main shell, as its unit's stop does (the walk of ar-8757's test).
  stub wt 'p=$PPID; top=; while [ "$p" -gt 1 ] && ! tr "\0" " " < /proc/$p/cmdline | grep -q bats-exec; do tr "\0" " " < /proc/$p/cmdline | grep -q "fleet-dispatch kick" && top=$p; p=$(awk "{print \$4}" /proc/$p/stat); done; kill -TERM "${top:?no kick found}"; echo game-agent-1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_failure 143
  [ -s "$f" ] || fail "the stopped kick wrote no room line: $output"
  assert_equal "$(tail -n 1 "$f" | jq -c '[.runnable, .room]')" '[1,1]'
}

# ar-9931: the test above aborted 1 run in 30 with 134 ("longjmp causes uninitialized stack frame"): its TERM landed in a
# `read -t` of the wait's own, so main's kick trap ran inside the read, and once the trap outlasted the tick bash jumped
# back into it. Here the TERM lands with the wait on its op and the trap outlasts a second.
@test "round_next: a TERM while it waits runs the trap to its exit, never a longjmp abort (ar-9931)" {
  run timeout 60 bash -c 'source "$1/.local/src/fleet-dispatch/lib/queue.sh"; DIR=$2 d=$2 served=
    dispatch_store() { kill -TERM "$3"; exec tail -f /dev/null --pid="$3"; }
    trap '\''x=$(sleep 1.2); y=$(echo 1); echo trap-done; exit 143'\'' TERM
    round_next 1; echo "returned $?"' _ "$REPO_ROOT" "$SANDBOX"
  assert_failure 143
  assert_output 'trap-done'
}

# ar-11333: a kick held the merge queue's "fast tier (unit 4/55)" to its deadline: `wait -n` missed a launch that ended
# as it was asked, and waited on the .wake watch alone. The miss is bash's own race (1 round in 189 to 4398 here), so no
# single run shows it; what holds is that nothing in fleet-dispatch waits by `wait -n`, and that round_wait reads each
# launch's rc, ended before it asks or after.
@test "round_wait: each launch's rc is read beside the wake watch, ended before the wait or after, and never by wait -n (ar-11333)" {
  run grep -rnE '^[^#]*\bwait +-[a-z]*n' "$REPO_ROOT/.local/src/fleet-dispatch" --include='*.sh' --include=fleet-dispatch
  assert_failure 1
  run timeout 60 bash -c 'source "$1/.local/src/fleet-dispatch/lib/queue.sh"; d=$2 DIR=$2 served= serve=1 rcs=()
    dispatch_store() { "$REPO/.local/bin/fleet-dispatch" store "$@"; }
    kick_serves() { :; }; say() { echo "said: $*"; }; declare -A left=(); REPO=$1
    mkfifo "$d/go"
    (exit 3) & left[$!]=0; wait $!
    (read -r _ <"$d/go"; exit 4) & left[$!]=1
    (exit 5) & left[$!]=2
    (echo >"$d/go") &
    round_wait; echo "rcs ${rcs[*]}, left ${#left[@]}, serve $serve"' _ "$REPO_ROOT" "$SANDBOX"
  assert_success
  assert_output 'rcs 3 4 5, left 0, serve 1'
}
