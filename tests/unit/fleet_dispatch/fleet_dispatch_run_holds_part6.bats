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

