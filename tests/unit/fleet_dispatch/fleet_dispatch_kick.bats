#!/usr/bin/env bats
# fleet-dispatch kick: the fast start-only path an event runs. It starts what is already queued under the
# pass's own gates and room, and does none of the pass's slow work. One of the tests/unit/fleet_dispatch/*.bats
# files; the fixtures and setup they share are in common.bash beside it.

load 'common'
bats_require_minimum_version 1.5.0
load 'fleet_dispatch_kick'


@test "kick starts a queued item on a detached session and leaves the pass's own work alone" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'started game-agent-1'
  assert_output --partial 'kick: started queue item'
  assert_called "wt new --server lab --detach -c $SANDBOX/repos/game"
  [ -n "$(qitem running mine)" ] || fail "the queued item is not running"
  # No reap, triage, judge or board fill: the board row stays a row, and nothing is published as a pass's outcome.
  assert_not_called 'judge called'
  assert_not_called 'fleet-triage triage'
  [ -z "$(qitem queued gm-1)$(qitem running gm-1)" ] || fail "kick filled the queue from the board"
  [ -z "$(outcome)" ] || fail "kick published an outcome: $(outcome)"
  [ ! -e "$FLEET_DISPATCH_DIR/.kick" ] || fail "kick left its mark on the lock"
}


@test "kick starts no more than the room" {
  two_items
  run_room 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  [ -n "$(qitem running fix-game)" ] || fail "the first item did not start"
  [ -n "$(qitem queued fix-app)" ] || fail "kick started past its room"
}


@test "kick over an empty queue starts nothing and promotes no board row" {
  game_ready
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: nothing queued to start'
  assert_not_called 'wt new'
  assert_not_called 'judge called'
  [ -z "$(ls "$AGENT_QUEUE_DIR/queued" "$AGENT_QUEUE_DIR/running" 2>/dev/null)" ] || fail "kick promoted a board row"
}


@test "kick stands down while a pass holds the lock, and starts nothing twice" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  mkdir -p "$FLEET_DISPATCH_DIR"
  run flock "$FLEET_DISPATCH_DIR/.lock" "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: a pass is in its start phase'
  assert_not_called 'wt new'
  [ -n "$(qitem queued mine)" ] || fail "kick moved the item while a pass held the lock"
}


@test "kick starts beside a pass outside its start phase, and never beside one whose mark names no live pass (ar-5069)" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  mkdir -p "$FLEET_DISPATCH_DIR"
  # negative control: a mark left by a killed pass names a pid that is no fleet-dispatch (this shell)
  echo "$$" > "$FLEET_DISPATCH_DIR/.beside-open"
  run flock "$FLEET_DISPATCH_DIR/.lock" "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: a pass is in its start phase'
  [ -n "$(qitem queued mine)" ] || fail "kick started beside a pass in its start phase"
  # One kick at a time beside a pass: a second stands down while the first holds .beside (ar-5773 /code-review high).
  run flock "$FLEET_DISPATCH_DIR/.beside" flock "$FLEET_DISPATCH_DIR/.lock" bash -c 'echo $$ > "$1/.beside-open"; exec "$2" kick' _ "$FLEET_DISPATCH_DIR" "$REPO_ROOT/.local/bin/fleet-dispatch"
  assert_success
  assert_output --partial 'kick: another kick is starting beside the pass'
  [ -n "$(qitem queued mine)" ] || fail "a second kick started beside the pass"
  # The holder's mark names a live fleet-dispatch: the kick itself, exec'd under the held lock.
  run flock "$FLEET_DISPATCH_DIR/.lock" bash -c 'echo $$ > "$1/.beside-open"; exec "$2" kick' _ "$FLEET_DISPATCH_DIR" "$REPO_ROOT/.local/bin/fleet-dispatch"
  assert_success
  assert_output --partial 'kick: started queue item'
  [ -n "$(qitem running mine)" ] || fail "kick did not start beside a pass outside its start phase"
  [ ! -e "$FLEET_DISPATCH_DIR/.kick" ] || fail "a kick that holds no lock left the lock's mark"
}


@test "a kick during a pass's reap and triage starts beside it, and the pass counts that start against its own room (ar-6547)" {
  two_items
  run_room 1
  export REPO_ROOT
  memory_moves
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; memory-moves -1; case "$*" in *repos/app*) echo app-agent-1 ;; *) echo game-agent-1 ;; esac'
  # The pass's triage runs a kick, as a wake during its reap and triage would.
  stub fleet-triage '[ "${1:-}" = triage ] || exit 0
[ -e "$FLEET_DISPATCH_DIR/.beside-open" ] && echo open > "$NOTES_FIXTURE/triage-mark"
"$REPO_ROOT/.local/bin/fleet-dispatch" kick > "$NOTES_FIXTURE/triage-kick" 2>&1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ "$(cat "$NOTES_FIXTURE/triage-mark" 2>/dev/null)" = open ] || fail "the pass did not open the window before its starts"
  run cat "$NOTES_FIXTURE/triage-kick"
  assert_output --partial 'kick: started queue item'
  [ -n "$(qitem running fix-game)" ] || fail "the kick during the pass's triage did not start"
  # The kick's start took the one session of memory, which the pass reads after it.
  [ -n "$(qitem queued fix-app)" ] || fail "the pass started past the memory the kick's start took"
  [ ! -e "$FLEET_DISPATCH_DIR/.beside-open" ] || fail "the pass left its window open"
}


# ar-7894: a close during a pass's starts woke a kick that stood down ("a pass is in its start phase"), and
# the pass had read its room before the close, so nothing read it until the next writer or pass.
@test "a wake that lands during a pass's starts starts a kick once the pass opens its window again (ar-7894)" {
  two_items
  mkdir -p "$FLEET_DISPATCH_DIR"; echo "1 item-added before" > "$FLEET_DISPATCH_DIR/.wake"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run   # negative control: no wake during the starts
  assert_success
  assert_called 'wt new'
  assert_not_called 'agentctl start fleet-dispatch-kick --no-block'
  agent-queue add --project game --slug fix-more "fix more"
  # The start writes a wake, as a close landing during the pass's starts would.
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; touch -d "+1 second" "$FLEET_DISPATCH_DIR/.wake"; echo "game-agent-1"'
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'wt new'
  assert_output --partial 'dispatch_kick_start: a wake landed while this pass was starting ('   # the words are the reap's close
  assert_called 'agentctl start fleet-dispatch-kick --no-block'
}


# ar-5747: a pass that found a kick still starting beside the last pass stood down before its reap, and its exits
# still wrote the row state, so the rows of items cancelled meanwhile read unowned on pass after pass.
@test "a pass beside a kick still starting from the last pass reaps and triages, and only its starts wait on the kick (ar-5747)" {
  two_items
  export KICK_WAIT_S=0
  stub fleet-triage 'echo "fleet-triage $*" >> "$NOTES_FIXTURE/calls.log"'
  # A started row whose item was cancelled as done: the reap drops it.
  local d; d=$(date +%F)
  row game agent 'fix crash' '- [/] fix crash'
  started_item fix-crash lab:game-agent-9 run '' 'board:game:fix crash' "done/$d"
  sed -i "s/^owner: human/owner: agent/; /^---$/i status: cancelled\nfinished: ${d}T10:00:00Z\ncancel_why: already fixed by #12\ncancel_as: done" \
    "$AGENT_QUEUE_DIR/done/$d/20261103-100000-fix-crash.md"
  mkdir -p "$FLEET_DISPATCH_DIR"
  run flock "$FLEET_DISPATCH_DIR/.beside" "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'dropped game: fix crash (queue item fix-crash cancelled'
  assert_called 'fleet-triage triage'
  # NEGATIVE CONTROL: its starts still wait on the kick, and stand down past KICK_WAIT_S.
  assert_output --partial 'a kick is still starting beside this pass'
  assert_not_called 'wt new'
  [ -n "$(qitem queued fix-game)" ] || fail "the pass started beside a kick still holding .beside"
}


@test "a pass whose window a kick still holds past KICK_WAIT_S starts nothing (ar-6547)" {
  two_items
  export KICK_WAIT_S=0
  # The triage stub takes .beside and hands it to a child that lives until the pass ends, as a slow kick would.
  stub fleet-triage '[ "${1:-}" = triage ] || exit 0
exec 9>"$FLEET_DISPATCH_DIR/.beside"; flock 9
tail --pid="$(cat "$FLEET_DISPATCH_DIR/.beside-open")" -f /dev/null >/dev/null 2>&1 3>&- &'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'a kick is still starting beside this pass'
  assert_not_called 'wt new'
  [ -n "$(qitem queued fix-game)" ] || fail "the pass started while a kick held .beside"
}


@test "a close during a pass's starts gets its slot in the same pass (ar-7893)" {
  close_during_starts
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'a wake landed during the pass'\''s starts (1796000000 test: a session closed): 1 more fit'
  [ -n "$(qitem running fix-game)" ] || fail "the pass did not start its first item"
  [ -n "$(qitem running fix-app)" ] || fail "the slot the close freed waited for the next pass"
  refute_output --partial 'dispatch_kick_start'   # the re-read noted the wake it served, so the reopen starts no kick
}


@test "a pass reads its room again only when a wake landed during its starts (ar-7893 negative control)" {
  close_during_starts
  NO_WAKE=1 run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ -e "$NOTES_FIXTURE/closed" ] || fail "the fixture closed no session during the starts"
  [ -n "$(qitem running fix-game)" ] || fail "the pass did not start its first item"
  [ -n "$(qitem queued fix-app)" ] || fail "the pass read its room again with no wake"
  refute_output --partial 'a wake landed during the pass'\''s starts'
}


# ar-6560: the line names the bound that held: the run units in use and the memory left, not the session count.
@test "a kick with no run unit free starts nothing and names the units held and this machine's memory (ar-6560)" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  started_item big-one lab:lab-big-1 run '' human running
  started_item big-two lab:lab-big-2 run '' human running
  sed -i '/^started:/a weight: heavy' "$AGENT_QUEUE_DIR"/running/*-big-*.md
  [ "$(grep -l '^weight: heavy' "$AGENT_QUEUE_DIR"/running/*-big-*.md | wc -l)" = 2 ] || fail "the fixture items are not heavy"
  printf 'lab-big-1\nlab-big-2\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  run_room 0
  fleet_state 2
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: run units full (4 held by this runner'\''s sessions, this machine'\''s memory room 0; '
  assert_output --partial 'sessions live), starting nothing'
  assert_not_called 'wt new'
  # Negative control: one unit free and the item starts.
  run_room 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  refute_output --partial 'run units full'
  [ -n "$(qitem running mine)" ] || fail "a free unit did not start the item"
}


@test "kick waits on the dispatch hold and on the load gate, as a pass does" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  stub agent-hold 'case "$2" in runners*) exit 0 ;; esac; exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: held (agent-hold dispatch)'
  assert_not_called 'wt new'
  # A green PR's land is finished work, so the green reap still starts under the hold (ar-13075).
  stub systemd-run 'echo "systemd-run $*" >> "$NOTES_FIXTURE/calls.log"'
  touch "$FLEET_DISPATCH_DIR/.green"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_called 'unit=fleet-dispatch-reap'
  [ ! -e "$FLEET_DISPATCH_DIR/.green" ] || fail "the held kick left the green marker unread"
  assert_not_called 'wt new'
  # 2026-12-28: #7148's review sat 69 min unstarted behind this hold. A validate item starts under it; a runners hold or load keeps it (ar-13080).
  review_item
  run_room 5
  stub agent-hold 'echo "held: $2 since 2026-12-28T08:00:00-0800 by agent-1: a full line"; exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_output --partial 'kick: held (agent-hold dispatch)'
  stub agent-hold '[ "$2" = dispatch ] || exit 0; echo "held: $2 since 2026-12-28T08:00:00-0800 by agent-1: a full line"; exit 1'
  local restore="$NOTES_FIXTURE/systemctl.show.fleet-restore.service.ActiveState"
  echo activating > "$restore"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  rm "$restore"
  local load; load=$(cat "$DISPATCH_LOADAVG")
  echo '30.00 30.00 30.00 1/1 1' > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_not_called 'wt new'
  echo "$load" > "$DISPATCH_LOADAVG"
  # headroom counts the one it may start, and still names the hold.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json --live
  assert_equal "$(jq -r '[.could_start, .runnable, .held_kind] | @tsv' <<<"$output")" $'1\t2\thold'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'the validate items start past the dispatch hold'
  [ -n "$(qitem running review)" ] || fail "the review did not start under the dispatch hold: $output"
  [ -n "$(qitem queued mine)" ] || fail "a plain item started under the dispatch hold"
  : > "$NOTES_FIXTURE/calls.log"
  stub agent-hold 'exit 0'
  echo '30.00 30.00 30.00 1/1 1' > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_not_called 'wt new'
  [ -n "$(qitem queued mine)" ] || fail "kick started an item past the load gate"
  # The negative control: with the load down it starts.
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_called 'wt new'
  [ -n "$(qitem running mine)" ] || fail "the item did not start with the gates open"
}


# ar-10368: room_flush caps a read's room at the picks it readied, so a read whose every pick a hold kept wrote room 0 with
# nothing to say why, and close_to_start_p90_s counted the closes it ended as unserved (430 of 1166 on 2026-12-22).
@test "kick room read: a read whose every pick the gate kept names the hold; one that readies a pick names none (ar-10368)" {
  local f="$HOME/.local/state/agentctl/fleet-dispatch/room.jsonl"
  game_ready
  agent-queue add --project game --slug mine "mine"
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"   # over the machine-wide gate's load pace (run_queue)
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_not_called 'wt new'
  [ -s "$f" ] || fail "no room record: $output"
  assert_equal "$(tail -n 1 "$f" | jq -c '[.runnable, .room, .held]')" '[1,0,"machine"]'   # pace.rs gate_id
  # NEGATIVE CONTROL: under the load pace the same item starts, and the read that readied it names no hold
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_called 'wt new'
  assert_equal "$(tail -n 1 "$f" | jq -c '[.runnable, .room, .held]')" '[1,1,null]'
}


@test "kick on a machine that does not hold the fleet lease stands down and writes nothing" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  local holds='fleet-lease: fleet-dispatch is a singleton and other holds the fleet lease until 12:00, so state skips it'
  FLEET_LEASE_STUB_RC=1 FLEET_LEASE_STUB_OUT=$holds run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output "fleet-dispatch: kick: ${holds#fleet-lease: }"
  assert_not_called 'wt new'
  [ -n "$(qitem queued mine)" ] || fail "a stood-down kick moved the item"
  [ ! -e "$FLEET_DISPATCH_DIR/.lock" ] || fail "a stood-down kick took the pass lock"
}


# agentctl reads a unit that declares no outcome as STALLED, and a kick must not publish fleet-dispatch's:
# run as its own unit it declares its own (dispatch-event-wake).
@test "a kick run as the fleet-dispatch-kick unit publishes its outcome under that name, never fleet-dispatch's" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  AGENTCTL_NAME=fleet-dispatch-kick run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  [ -s "$HOME/.local/state/agentctl/fleet-dispatch-kick/last-outcome" ] || fail "the kick unit declared no outcome"
  [ -z "$(outcome)" ] || fail "kick published fleet-dispatch's outcome: $(outcome)"
}


# 2026-11-26/27 (ar-4387): kicks started items through a standing hold, and the Stopped line counted on.
@test "a kick that starts an item ends the pass's standing hold without publishing the pass's outcome; one that starts nothing leaves it" {
  local d="$HOME/.local/state/agentctl/fleet-dispatch"
  game_ready
  mkdir -p "$d"; echo "$(( $(date +%s) - 3 * 3600 - 30 ))" > "$d/held_since"; printf 'no account has room; alt is the closest, 4 points over its weekly pace' > "$d/held_why"
  # Negative control: a kick with nothing to start leaves the hold and its duration.
  AGENTCTL_NAME=fleet-dispatch-kick run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_output --partial 'kick: nothing queued to start'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_failure
  assert_output --partial 'Dispatch stopped 3h00m: no account has room'
  agent-queue add --project game --slug mine "mine"
  AGENTCTL_NAME=fleet-dispatch-kick run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_output --partial 'kick: started queue item'
  [ ! -e "$d/held_since" ] || fail "a kick's start left the pass's hold standing"
  [ ! -e "$d/held_why" ] || fail "a kick's start left held_why"
  [ -z "$(outcome)" ] || fail "kick published fleet-dispatch's outcome: $(outcome)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_success
  assert_output ''
}
