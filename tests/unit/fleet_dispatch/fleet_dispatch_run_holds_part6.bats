#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split so CI shards can spread them (ar-5740, ar-8405).
# The setup and fixtures all of them use are in fleet_dispatch_run_holds.bash beside it.
# shard-seconds: 168 (main run 48349454627's per-test JUnit times for these tests, after the ar-8486 split; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_holds'


@test "a pass past held queue items that starts no board row either is BLOCKED by the hold, never NOOP" {
  held_game_app_row
  # No row qualifies: the hold still names the pass.
  : > "$NOTES_FIXTURE/rows.app.human"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'cluster for game: fix-game (infra: k3s nodes red'
  assert_not_called 'wt new'
  assert_equal "$(outcome)" BLOCKED
}


@test "run publishes BLOCKED when a hold keeps every queue item" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug fix-game "fix the game" >/dev/null
  cluster_red game
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'no item waits on run units or machine pace'
  assert_equal "$(outcome)" BLOCKED
  # the pass records the item it held by its gate id, which headroom counts as held_by (ar-10156)
  assert_equal "$(cut -f1,2 "$HOME/.local/state/agentctl/dispatch/pass-held.tsv" | sort -u)" $'fix-game\tcluster'
}


@test "an urgent heavy item that does not fit holds the free unit: a lower light item does not take it (ar-1348)" {
  five_of_six_units
  agent-queue add --project game --slug big-urgent --priority urgent --weight heavy "big urgent"
  agent-queue add --project game --slug small-high --priority high --weight light "small high"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'wait for urgent big-urgent'
  assert_not_called 'wt new'
  assert_equal "$(outcome)" NOOP
  [ -n "$(qitem queued small-high)" ] || fail "the light item started past the urgent heavy one"
  [ -n "$(qitem queued big-urgent)" ] || fail "the urgent heavy item left the queue"
}


@test "an urgent heavy item that can never fit the run units holds nothing back" {
  project game beta "$SANDBOX/repos/game"
  export ACCT_FLEET_CAP=1
  agent-queue add --project game --slug big-urgent --priority urgent --weight heavy "big urgent"
  agent-queue add --project game --slug small-high --priority high --weight light "small high"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ -n "$(qitem running small-high)" ] || fail "the light item waited for an urgent item that cannot fit"
}


@test "preempt: at 6 of 6 units an urgent item parks the low runner session and starts in the same pass" {
  six_of_six_units
  assert_equal "$(live_units)" 6
  agent-queue add --project game --slug now-one --priority urgent "now one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'claude-acct park lab/game-agent-l2 --why preempt --for now-one'
  assert_not_called 'claude-acct park lab/game-agent-l1'
  [ -n "$(qitem running now-one)" ] || fail "the urgent item did not start after the park"
  assert_equal "$(outcome)" WORKED
  grep -q 'preempted l2 (lab/game-agent-l2) for urgent now-one' "$FLEET_DISPATCH_JOURNAL" || fail "no preempted log line"
  [ -f "$FLEET_DISPATCH_DIR/preempted/l2" ] || fail "no preempt marker for l2: the rest window reads it (ar-3470)"
}


@test "preempt: at the pace target with run units free, an urgent item still parks a runner session and starts; a high one waits" {
  six_of_six_units
  export ACCT_FLEET_CAP=10
  fleet_state 10
  agent-queue add --project game --slug later-one --priority high "later one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'at 10 live sessions, the pace target is 10, starting nothing'
  assert_not_called 'claude-acct park'
  agent-queue add --project game --slug now-one --priority urgent "now one" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'claude-acct park lab/game-agent-l2 --why preempt --for now-one'
  [ -n "$(qitem running now-one)" ] || fail "the urgent item waited behind the pace target"
  [ -n "$(qitem queued later-one)" ] || fail "the high item started past the pace target"
}


@test "preempt: a heavy urgent item among light sessions parks one a pass, lowest priority first, and starts once two are free" {
  project game beta "$SANDBOX/repos/game"
  export ACCT_FLEET_CAP=2
  started_item l1 lab:game-agent-l1 run area-l1
  started_item l2 lab:game-agent-l2 run area-l2
  sed -i 's/^priority: high/priority: low/' "$AGENT_QUEUE_DIR"/running/*-l1.md
  printf 'game-agent-l1\ngame-agent-l2\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  park_stub
  agent-queue add --project game --slug big-now --priority urgent --weight heavy "big now" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'claude-acct park lab/game-agent-l1 --why preempt --for big-now'
  assert_not_called 'claude-acct park lab/game-agent-l2'
  [ -n "$(qitem queued big-now)" ] || fail "the heavy item started in one freed unit"
  # The next pass resumes nothing while big-now waits, parks l2 and starts it.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_not_called 'claude-acct unpark'
  assert_called 'claude-acct park lab/game-agent-l2 --why preempt --for big-now'
  [ -n "$(qitem running big-now)" ] || fail "the heavy item did not start once two units were free"
}


@test "preempt: a busy victim is not parked, nothing starts, and the next pass tries it again" {
  six_of_six_units
  agent-queue add --project game --slug now-one --priority urgent "now one" >/dev/null
  touch "$NOTES_FIXTURE/park.refuse"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'preempt waits: l2: busy mid-turn'
  refute_output --partial 'no runner session to park'
  assert_not_called 'wt new'
  assert_equal "$(outcome)" NOOP
  [ -n "$(qitem queued now-one)" ] || fail "the urgent item left the queue"
  # one park a pass: each victim in line was tried once, the low one first
  assert_equal "$(grep -c 'claude-acct park' "$NOTES_FIXTURE/calls.log")" 4
  rm -f "$NOTES_FIXTURE/park.refuse"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ -n "$(qitem running now-one)" ] || fail "the urgent item did not start once the victim's turn ended"
}
