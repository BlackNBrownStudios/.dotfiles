#!/usr/bin/env bats
# A part of fleet_dispatch_kick.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-9351).
# shard-seconds: 73 (main run 49034096808's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)
load 'common'
bats_require_minimum_version 1.5.0
load 'fleet_dispatch_kick'


@test "a pass reads its room again only when a wake landed during its starts (ar-7893 negative control)" {
  close_during_starts
  NO_WAKE=1 run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ -e "$NOTES_FIXTURE/closed" ] || fail "the fixture closed no session during the starts"
  [ -n "$(qitem running fix-game)" ] || fail "the pass did not start its first item"
  [ -n "$(qitem queued fix-app)" ] || fail "the pass read its room again with no wake"
  refute_output --partial 'a wake landed during the pass'\''s starts'
}


@test "kick at the pace target starts nothing" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  export ACCT_FLEET_CAP=6
  fleet_state 6
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: at the pace target (6 of 6 live), starting nothing'
  assert_not_called 'wt new'
}


# ar-6560: 21 to 23 of 25 sessions live and a close's kick started nothing, logged as "at the pace target". The
# sessions were under the target; the run units were not (a heavy session holds 2), and the line named the wrong bound.
@test "a kick with sessions under the pace target but every run unit held says the run units, not the pace target (ar-6560)" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  started_item big-one lab:lab-big-1 run '' human running
  started_item big-two lab:lab-big-2 run '' human running
  sed -i '/^started:/a weight: heavy' "$AGENT_QUEUE_DIR"/running/*-big-*.md
  [ "$(grep -l '^weight: heavy' "$AGENT_QUEUE_DIR"/running/*-big-*.md | wc -l)" = 2 ] || fail "the fixture items are not heavy"
  printf 'lab-big-1\nlab-big-2\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  export ACCT_FLEET_CAP=4
  fleet_state 2
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: run units full (4 of 4 held by this runner'\''s sessions, this machine'\''s memory room '
  assert_output --partial '; 2 of 4 sessions live), starting nothing'
  refute_output --partial 'at the pace target'
  assert_not_called 'wt new'
  # Negative control: one unit free and the item starts.
  export ACCT_FLEET_CAP=5
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  refute_output --partial 'run units full'
  [ -n "$(qitem running mine)" ] || fail "a free unit under the target did not start the item"
}


@test "kick waits on the dispatch hold and on the load gate, as a pass does" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  stub agent-hold 'exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: held (agent-hold dispatch)'
  assert_not_called 'wt new'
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


@test "a burst of kicks counts the sessions the last one started, so the stale fleet state does not let them past the pace target" {
  two_items
  export ACCT_FLEET_CAP=6
  fleet_state 5 1   # five live sessions, written a minute ago: a gap of one, whatever starts after
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  [ -n "$(qitem running fix-game)" ] || fail "the first kick did not start"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" kick
  assert_success
  assert_output --partial 'kick: at the pace target (6 of 6 live), starting nothing'
  [ -n "$(qitem queued fix-app)" ] || fail "the second kick started past the pace target"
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
