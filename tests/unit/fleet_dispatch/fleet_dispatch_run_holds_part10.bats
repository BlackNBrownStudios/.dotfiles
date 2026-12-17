#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 162 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_holds'


@test "run places a light queue item on a fleet worker when this machine is over its load pace" {
  game_ready
  worker '2.0 16 1 50'
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'on razer-laptop'
  # The worker links its own account dirs first, so its pane opens on the prompt, not a first-run screen.
  local link wtnew
  link=$(grep -n "exec env 'claude-acct' 'link'" "$NOTES_FIXTURE/calls.log" | head -1 | cut -d: -f1)
  wtnew=$(grep -n '^wt new --host razer-laptop' "$NOTES_FIXTURE/calls.log" | head -1 | cut -d: -f1)
  [ -n "$link" ] && [ "$link" -lt "$wtnew" ] || fail "claude-acct link did not run on the worker before wt new (link=$link wt=$wtnew)"
  # Its trust prompt is answered on the worker, whose tmux holds the pane, not on this machine.
  grep -qF "exec env 'claude-acct' 'trust' 'lab' '=game-agent-1:' 'bypass permissions on'" "$NOTES_FIXTURE/calls.log" || fail "claude-acct trust did not run on the worker"
  ! grep -q '^claude-acct trust' "$NOTES_FIXTURE/calls.log" || fail "claude-acct trust ran on this machine for a worker pane"
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-menu"
  f=$(qitem running fix-menu)
  [ -n "$f" ] || fail "fix-menu is not running"
  assert_equal "$(qfield "$f" host) $(qfield "$f" session)" 'razer-laptop lab:game-agent-1'
  # Its @dispatch mark goes to the worker's tmux, not this machine's.
  assert_called 'ssh -n -T -o BatchMode=yes -o ConnectTimeout=5 -o ServerAliveInterval=5 -o ServerAliveCountMax=2 -p 22 kb@192.0.2.26 PATH="$HOME/.local/bin:$PATH" LANG="${LANG:-C.UTF-8}" exec env '\''tmux'\'' '\''-L'\'' '\''lab'\'' '\''set-option'\'''
  # The start reaches origin, then the worker's store pulls it and reads it running, so a close there
  # moves running to done instead of a stale queued copy (a rename/rename that stopped razer-laptop's
  # sync, ar-3439). The push is a full sync in the foreground: a --now one leaves its write to a sync
  # already waiting and returns before origin has it (cachyos-x8664-main, 2026-12-02).
  local push pull check prepush
  ! grep -qx 'store-sync --now' "$NOTES_FIXTURE/calls.log" || fail "the start pushed with a --now sync, which can return before origin has the move"
  # The item reaches origin before the pane opens, so the worker's session reads it from its first command
  # (ar-8035): the round's one full sync before its launches, none inside the launch (ar-8363).
  assert_output --regexp 'start: store push for fix-menu before their panes: [0-9]+s'
  prepush=$(awk -v l="$link" -v w="$wtnew" 'NR > l && NR < w && /^store-sync *$/ { print NR; exit }' "$NOTES_FIXTURE/calls.log")
  [ -z "$prepush" ] || fail "the launch ran its own sync between its account link and wt new; the round pushes for it (link=$link wt=$wtnew)"
  assert_equal "$(awk -v l="$link" 'NR < l && /^store-sync *$/' "$NOTES_FIXTURE/calls.log" | wc -l)" 1   # the round's push: this pass fills after its starts
  # The first bare sync after wt new is the round's push of its starts.
  assert_output --regexp 'start: store push for fix-menu after their starts: [0-9]+s'
  push=$(awk -v w="$wtnew" 'NR > w && /^store-sync *$/ { print NR; exit }' "$NOTES_FIXTURE/calls.log")
  pull=$(grep -n '^systemd-run --user --wait --quiet --collect store-sync$' "$NOTES_FIXTURE/calls.log" | head -1 | cut -d: -f1)
  check=$(grep -nF "exec env 'agent-queue' 'show' 'fix-menu'" "$NOTES_FIXTURE/calls.log" | head -1 | cut -d: -f1)
  [ -n "$push" ] && [ -n "$pull" ] && [ -n "$check" ] && [ "$wtnew" -lt "$push" ] && [ "$push" -lt "$pull" ] && [ "$pull" -lt "$check" ] ||
    fail "the start was not pushed, pulled on the worker and read back there in that order (wt=$wtnew push=$push pull=$pull check=$check)"
  refute_output --partial 'a close there before its next sync conflicts'
  # The start says each step's seconds, so a slow start names its slow step; the round's push and pull are not its steps (ar-8066).
  assert_output --regexp 'start steps for fix-menu on razer-laptop: lock [0-9]+s, load [0-9]+s, checks [0-9]+s, brief [0-9]+s, link [0-9]+s, wt [0-9]+s, record [0-9]+s, events [0-9]+s'
  refute_output --regexp 'start steps for fix-menu on razer-laptop: [a-z0-9, ]*(sync|pull)'
  assert_output --regexp 'start: store pull on razer-laptop for fix-menu: [0-9]+s'
}


# ar-8969: claude-acct link exits 0, so a failed link is ssh's own exit; 255 is a worker that did not answer, which fleet-hosts or ssh already said.
@test "a start whose claude-acct link on the worker exits 255 says no first-run screen, and another exit says its number (ar-8969)" {
  game_ready
  worker '2.0 16 1 50'
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  sed -i '2i [ "${1:-}" != link ] || exit "$(cat "$NOTES_FIXTURE/link.rc")"' "$SANDBOX/bin/claude-acct"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  echo 255 > "$NOTES_FIXTURE/link.rc"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'on razer-laptop'
  refute_output --partial 'claude-acct link failed'
  # NEGATIVE CONTROL: another exit is still said, with its number and no first-run claim.
  agent-queue add --project game --slug fix-tabs --priority high "Fix the tab sides" >/dev/null
  echo 7 > "$NOTES_FIXTURE/link.rc"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'claude-acct link failed on razer-laptop (exit 7)'
}


@test "pass record: a held pass writes its gate, started 0 and no floor (ar-5022)" {
  local d="$HOME/.local/state/agentctl/fleet-dispatch"
  two_items
  acct "main:pace::5 points over its weekly pace (17% used, 7% of its week gone, 5 points of slack)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_equal "$(outcome)" BLOCKED
  [ "$(wc -l < "$d/passes.jsonl")" = 1 ] || fail "$(cat "$d/passes.jsonl")"
  assert_equal "$(last_pass)" '{"outcome":"BLOCKED","gate":"no account has room","started":0,"floor":false}'
  jq -e '.ts | test("^20[0-9]{2}-[0-9]{2}-[0-9]{2}T")' "$d/passes.jsonl" >/dev/null || fail "no ISO ts: $(cat "$d/passes.jsonl")"
  # NEGATIVE CONTROL: a dry run is no pass and writes no record
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  [ "$(wc -l < "$d/passes.jsonl")" = 1 ] || fail "a dry run wrote a record: $(cat "$d/passes.jsonl")"
}


@test "pass record: a pass at the pace target writes the gate 'at the pace target' (ar-5022)" {
  six_of_six_units
  export ACCT_FLEET_CAP=10
  fleet_state 10
  agent-queue add --project game --slug later-one --priority high "later one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(last_pass | jq -r '[.gate, .started, .floor] | @tsv')" "$(printf 'at the pace target\t0\tfalse')"
}


# ar-8065: each real room read leaves one room.jsonl line beside passes.jsonl, {ts, runnable, room, live, target, wake},
# which fleet-bench close_to_start_p90_s joins to the queue's closes and starts.
@test "room record: a pass writes the runnable items it saw, its room, live and the target; a held item is not runnable and a dry run writes none (ar-8065)" {
  local f="$HOME/.local/state/agentctl/fleet-dispatch/room.jsonl"
  six_of_six_units
  export ACCT_FLEET_CAP=10
  fleet_state 10
  agent-queue add --project game --slug later-one --priority high "later one" >/dev/null
  agent-queue add --project game --slug held-one --tags "at:2099-01-01T00:00" "held one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ -s "$f" ] || fail "no room record"
  assert_equal "$(tail -n 1 "$f" | jq -c '[.runnable, .room, .live >= .target, .wake, (.ts | test("^20[0-9]{2}-"))]')" '[1,0,true,null,true]'
  local n; n=$(wc -l < "$f")
  # NEGATIVE CONTROL: a dry run reads the room but writes no record
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_equal "$(wc -l < "$f")" "$n"
}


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


@test "pass record: a start on the human floor writes started 1 and floor true (ar-5022)" {
  project game beta "$SANDBOX/repos/game"
  room_on_floor
  stub wt 'echo "game-agent-1"'
  agent-queue add --project game --slug hu --priority urgent "human urgent" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(last_pass)" '{"outcome":"WORKED","gate":"","started":1,"floor":true}'
}


@test "pass record: a start with room under the pace writes floor false, the negative control of the floor start (ar-5022)" {
  game_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(last_pass)" '{"outcome":"WORKED","gate":"","started":1,"floor":false}'
}


@test "pass record: a start that failed writes FAILED with the gate 'a start failed' (ar-5022)" {
  game_ready
  stub wt 'exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_failure
  assert_equal "$(last_pass)" '{"outcome":"FAILED","gate":"a start failed","started":0,"floor":false}'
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
