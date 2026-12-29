#!/usr/bin/env bats
# fleet-dispatch serve-events: what the queue asked dispatch for (fleet src/queue/events.rs), run on the write by
# fleet-dispatch-events.path and by a timed pass as the resync (serve_events, lib/pass.sh; ar-11080, ar-11126).
# Before it, agent-queue ran fleet-dispatch itself, a call up a layer.
# shard-seconds: 30 (three kicks, the serves and a pass, against fleet_dispatch_kick.bats's times; tests/shard.sh reads it until main's table lists this file)

load 'common'
bats_require_minimum_version 1.5.0
load 'fleet_dispatch_kick'

# asked_add <slug>: the human's own add, whose item the queue asks a start for.
asked_add() {
  AGENT_CALLER_FAKE='{"kind":"human"}' AGENT_QUEUE_START=1 agent-queue add --project game --priority urgent --slug "$1" "$1" >&2
  [ -e "$AGENT_QUEUE_DIR/events/$1.start" ] || fail "the add asked for no start"
}
kick() { run "$REPO_ROOT/.local/bin/fleet-dispatch" kick; }
serve() { run "$REPO_ROOT/.local/bin/fleet-dispatch" serve-events; }   # what fleet-dispatch-events.path runs on a write
no_events() { [ -z "$(ls -A "$AGENT_QUEUE_DIR/events" 2>/dev/null)" ] || fail "an event was left: $(ls -A "$AGENT_QUEUE_DIR/events")"; }

@test "serve-events starts an item the queue asked for, with no run unit free and beside a pass in its start phase, once (ar-11080)" {
  game_ready
  run_room 0
  asked_add mine
  # NEGATIVE CONTROL: an item no start was asked for waits on the room.
  agent-queue add --project game --slug other "other" >/dev/null
  mkdir -p "$FLEET_DISPATCH_DIR"
  run flock "$FLEET_DISPATCH_DIR/.lock" "$REPO_ROOT/.local/bin/fleet-dispatch" serve-events
  assert_success
  [ -n "$(qitem running mine)" ] || fail "the asked item did not start: $output"
  # No human opened it, so its session gets no human's trust (caller.rs reads origin hand as theirs).
  assert_equal "$(qfield "$(qitem running mine)" origin)" run
  [ -n "$(qitem queued other)" ] || fail "an item nobody asked for started with no run unit free"
  no_events
  : > "$NOTES_FIXTURE/calls.log"
  serve
  assert_success
  assert_not_called 'wt new'
}

@test "a start asked under the dispatch hold is dropped, its item left queued for a pass, and one that fails is not asked again (ar-11080)" {
  game_ready
  asked_add mine
  stub agent-hold 'case "$2" in runners*) exit 0 ;; esac; exit 1'   # the kick's own read of the switch; the queue reads the checkout's agent-hold
  AGENT_CALLER_FAKE='{"kind":"human"}' "$REPO_ROOT/.local/bin/agent-hold" set dispatch --by human --until released "a test hold" >/dev/null
  serve
  assert_success
  assert_not_called 'wt new'
  [ -n "$(qitem queued mine)" ] || fail "a start asked under the hold moved the item"
  no_events
  assert_output --partial 'dispatch is held'
  AGENT_CALLER_FAKE='{"kind":"human"}' "$REPO_ROOT/.local/bin/agent-hold" release dispatch --by human >/dev/null
  stub agent-hold 'exit 0'
  run_room 0
  agent-queue drop mine --why "not now" >/dev/null
  asked_add late
  stub wt 'exit 1'
  serve
  assert_success
  [ -n "$(qitem queued late)" ] || fail "a failed start did not leave its item queued"
  grep -q 'start --item late asked by agent-queue failed' "$FLEET_DISPATCH_JOURNAL" || fail "the failed start left no line"
  no_events
}

@test "serve-events and a timed pass pull the rows after a row whose item closed ok, and queue-only starts none of them (ar-11080)" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [/] feat(game): the map first <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] feat(game): then its doors $T #high #after/ga-1 <!-- id:ga-2 -->"
  run_room 0   # no room, so a pick starts nothing
  mkdir -p "$AGENT_QUEUE_DIR/events"
  printf 'pull\tga-1\tqueue-only\n' > "$AGENT_QUEUE_DIR/events/ga-1.pull"
  serve
  assert_success
  [ -n "$(qitem queued ga-2)" ] || fail "the row after ga-1 was not queued: $output"
  assert_not_called 'wt new'
  no_events
  # The same pull without queue-only starts the high row, with no run unit free.
  row game agent ga-3 "- [ ] feat(game): then its roof $T #high #after/ga-1 <!-- id:ga-3 -->"
  printf 'pull\tga-1\n' > "$AGENT_QUEUE_DIR/events/ga-1.pull"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -n "$(qitem running ga-3)" ] || fail "the pass did not serve the pull: $output"
  no_events
}

@test "an event written while a kick round runs is served beside it by fleet-dispatch-events.path, and the kick leaves events alone (ar-11126)" {
  # The trigger: a write to the queue's events dir starts the serve-events runner, a unit of its own, so the
  # running kick unit (fleet-dispatch-kick.path stops watching while it is active) does not hold it.
  local u="$REPO_ROOT/.config/systemd/user" pid
  game_ready
  run_room 1
  agent-queue add --project game --slug slow "slow" >/dev/null
  # The kick's round holds in its launch of slow: in says it is there, go lets it end.
  mkfifo "$SANDBOX/in" "$SANDBOX/go"
  wt_counted "if [ \"\$k\" = 1 ]; then echo in > '$SANDBOX/in'; cat '$SANDBOX/go' >/dev/null; fi; echo \"game-agent-\$k\""
  "$REPO_ROOT/.local/bin/fleet-dispatch" kick > "$SANDBOX/kick.out" 2>&1 3>&- &
  pid=$!
  timeout 30 cat "$SANDBOX/in" >/dev/null || { kill "$pid"; fail "the kick never launched slow: $(cat "$SANDBOX/kick.out")"; }
  asked_add mine
  serve
  assert_success
  local served=0; [ -n "$(qitem running mine)" ] && served=1
  kill -0 "$pid" 2>/dev/null || fail "the kick's round ended before the serve: $(cat "$SANDBOX/kick.out")"
  timeout 10 bash -c ': > "$1"' _ "$SANDBOX/go" || true
  wait "$pid" || fail "the kick failed: $(cat "$SANDBOX/kick.out")"
  [ "$served" = 1 ] || fail "the asked item was not started beside the kick's round: $output"
  no_events
  # NEGATIVE CONTROL: the kick itself serves no event, so one owner serves them; its own pick has no room for this one.
  run_room 0
  asked_add late
  kick
  assert_success
  [ -e "$AGENT_QUEUE_DIR/events/late.start" ] || fail "the kick took an event the events unit owns"
  [ -n "$(qitem queued late)" ] || fail "the kick started the asked item: $output"
  # Last, so on a base without the unit the case fails on the kick's serve (the bug), not on a missing file.
  grep -qxF 'PathChanged=%h/.agent/queue/events' "$u/fleet-dispatch-events.path" || fail "fleet-dispatch-events.path does not watch the queue's events dir"
  grep -qxF 'Unit=agentctl@fleet-dispatch-events.service' "$u/fleet-dispatch-events.path"
  [ "$(readlink "$u/default.target.wants/fleet-dispatch-events.path")" = ../fleet-dispatch-events.path ] || fail "the .path is not wanted by default.target"
}

@test "the events unit's stop starts it again only for an event written after its run began, on a run that exited 0 (ar-11126)" {
  # fleet-dispatch-events.path drops a write while the unit runs; serve-events reads until none is left, so this
  # covers one written after its last read. Its ExecStartPre marks the run (dispatch_events_mark).
  export AGENTCTL_INBOX="$SANDBOX/inbox"
  stub agentctl 'echo "agentctl $*" >> "$NOTES_FIXTURE/calls.log"'
  hook() { EXIT_CODE=exited EXIT_STATUS=${2:-0} bash -c '. "$1/.local/lib/dispatch-wake.sh"; "$2"' _ "$REPO_ROOT" "$1"; }
  mkdir -p "$AGENT_QUEUE_DIR/events"
  printf 'start\told\n' > "$AGENT_QUEUE_DIR/events/old.start"
  touch -d '-1 minute' "$AGENT_QUEUE_DIR/events/old.start"
  hook dispatch_events_mark
  # Negative control: an event the run could not take is older than its mark, so the stop starts nothing.
  run hook dispatch_events_rewake
  assert_success
  assert_not_called 'agentctl start fleet-dispatch-events --no-block'
  printf 'start\tnew\n' > "$AGENT_QUEUE_DIR/events/new.start"
  touch -d '+1 minute' "$AGENT_QUEUE_DIR/events/new.start"
  # Negative control: a start ExecCondition skipped exits non-zero, so it never starts itself in a loop.
  hook dispatch_events_mark
  run hook dispatch_events_rewake 1
  assert_success
  assert_not_called 'agentctl start fleet-dispatch-events --no-block'
  # Negative control: each stop removes the mark, so a later stop with no ExecStartPre (a skipped start whose
  # EXIT_* read exited 0) starts nothing.
  run hook dispatch_events_rewake
  assert_success
  assert_not_called 'agentctl start fleet-dispatch-events --no-block'
  hook dispatch_events_mark
  run hook dispatch_events_rewake
  assert_success
  assert_output --partial 'dispatch_events_rewake: new.start was written after the last read'
  assert_called 'agentctl start fleet-dispatch-events --no-block'
}
