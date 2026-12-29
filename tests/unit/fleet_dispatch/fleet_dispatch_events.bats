#!/usr/bin/env bats
# serve_events (fleet-dispatch lib/pass.sh): what the queue asked dispatch for (fleet src/queue/events.rs), run by a kick
# and by a timed pass (ar-11080). Before it, agent-queue ran fleet-dispatch itself, a call up a layer.
# shard-seconds: 30 (four kicks and a pass, against fleet_dispatch_kick.bats's times; tests/shard.sh reads it until main's table lists this file)

load 'common'
bats_require_minimum_version 1.5.0
load 'fleet_dispatch_kick'

# asked_add <slug>: the human's own add, whose item the queue asks a start for.
asked_add() {
  AGENT_CALLER_FAKE='{"kind":"human"}' AGENT_QUEUE_START=1 agent-queue add --project game --priority urgent --slug "$1" "$1" >&2
  [ -e "$AGENT_QUEUE_DIR/events/$1.start" ] || fail "the add asked for no start"
}
kick() { run "$REPO_ROOT/.local/bin/fleet-dispatch" kick; }
no_events() { [ -z "$(ls -A "$AGENT_QUEUE_DIR/events" 2>/dev/null)" ] || fail "an event was left: $(ls -A "$AGENT_QUEUE_DIR/events")"; }

@test "a kick starts an item the queue asked for, at the pace target and beside a pass in its start phase, once (ar-11080)" {
  game_ready
  export ACCT_FLEET_CAP=6
  fleet_state 6
  asked_add mine
  # NEGATIVE CONTROL: an item no start was asked for waits on the room.
  agent-queue add --project game --slug other "other" >/dev/null
  mkdir -p "$FLEET_DISPATCH_DIR"
  run flock "$FLEET_DISPATCH_DIR/.lock" "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: a pass is in its start phase'
  [ -n "$(qitem running mine)" ] || fail "the asked item did not start: $output"
  [ -n "$(qitem queued other)" ] || fail "an item nobody asked for started past the pace target"
  no_events
  : > "$NOTES_FIXTURE/calls.log"
  kick
  assert_success
  assert_not_called 'wt new'
}

@test "a start asked under the dispatch hold is dropped, its item left queued for a pass, and one that fails is not asked again (ar-11080)" {
  game_ready
  asked_add mine
  stub agent-hold 'case "$2" in runners*) exit 0 ;; esac; exit 1'   # the kick's own read of the switch; the queue reads the checkout's agent-hold
  AGENT_CALLER_FAKE='{"kind":"human"}' "$REPO_ROOT/.local/bin/agent-hold" set dispatch --by human --until released "a test hold" >/dev/null
  kick
  assert_success
  assert_not_called 'wt new'
  [ -n "$(qitem queued mine)" ] || fail "a start asked under the hold moved the item"
  no_events
  assert_output --partial 'dispatch is held'
  AGENT_CALLER_FAKE='{"kind":"human"}' "$REPO_ROOT/.local/bin/agent-hold" release dispatch --by human >/dev/null
  stub agent-hold 'exit 0'
  export ACCT_FLEET_CAP=6
  fleet_state 6
  agent-queue drop mine --why "not now" >/dev/null
  asked_add late
  stub wt 'exit 1'
  kick
  assert_success
  [ -n "$(qitem queued late)" ] || fail "a failed start did not leave its item queued"
  grep -q 'start --item late asked by agent-queue failed' "$FLEET_DISPATCH_JOURNAL" || fail "the failed start left no line"
  no_events
}

@test "a kick and a timed pass pull the rows after a row whose item closed ok, and queue-only starts none of them (ar-11080)" {
  project game beta "$SANDBOX/repos/game"
  row game agent ga-1 "- [/] feat(game): the map first <!-- id:ga-1 -->"
  row game agent ga-2 "- [ ] feat(game): then its doors $T #high #after/ga-1 <!-- id:ga-2 -->"
  export ACCT_FLEET_CAP=6
  fleet_state 6   # no room, so the kick's own pick starts nothing
  mkdir -p "$AGENT_QUEUE_DIR/events"
  printf 'pull\tga-1\tqueue-only\n' > "$AGENT_QUEUE_DIR/events/ga-1.pull"
  kick
  assert_success
  [ -n "$(qitem queued ga-2)" ] || fail "the row after ga-1 was not queued: $output"
  assert_not_called 'wt new'
  no_events
  # The same pull without queue-only starts the high row, at the pace target.
  row game agent ga-3 "- [ ] feat(game): then its roof $T #high #after/ga-1 <!-- id:ga-3 -->"
  printf 'pull\tga-1\n' > "$AGENT_QUEUE_DIR/events/ga-1.pull"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  [ -n "$(qitem running ga-3)" ] || fail "the pass did not serve the pull: $output"
  no_events
}
