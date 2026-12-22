#!/usr/bin/env bats
# fleet-dispatch, a `run` pass against holds: held and idle machines, preemption, parked and busy sessions.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them;
# the fixtures and setup they share are in common.bash beside it.
# One of thirteen files (fleet_dispatch_run_holds.bats, then _part2 to _part13), split so CI shards can spread them: as one file it was
# a shard by itself (ar-5740, ar-8405, ar-8486). The setup and fixtures all use are in fleet_dispatch_run_holds.bash beside it.

load 'fleet_dispatch_run_holds'


# 2026-11-23: a failing cluster-janitor watch turned the k3s domain red and the machine-wide gate held every
# start, Unity included (ar-4889). Only a DISPATCH_CLUSTER_PROJECTS item waits on it now.
@test "a red or unreadable k3s cluster holds only cluster work: a home-config item waits and says why, a game item starts" {
  project game beta "$SANDBOX/repos/game"
  project home-config beta "$SANDBOX/repos/home-config"
  stub fleet-shepherd 'echo "infra: k3s nodes red"'
  agent-queue add --project home-config --slug fix-hc --priority high "fix the cluster janitor" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'cluster for home-config: fix-hc (infra: k3s nodes red, and this is cluster work (DISPATCH_CLUSTER_PROJECTS))'
  assert_not_called 'wt new'
  agent-queue add --project game --slug fix-game --priority low "fix the game" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item fix-game'
  refute_output --partial 'started queue item fix-hc'
  [ -n "$(qitem queued fix-hc)" ] || fail "the home-config item left the queue on a red cluster"
}


# ar-11032: the core-only policy is gone; an item it marked before the removal drops the stale mark on the next pass.
@test "an item still carrying a retired core-only outside hold has it cleared by the next pass, stamped outside_cleared" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug fix-old --priority high "fix the old mark" >/dev/null
  agent-queue set fix-old outside_hold="core-only: game starts core work only, and the row is not core" >/dev/null
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  run bash -c "agent-queue list --json --state queued 2>/dev/null | jq -c 'select(.slug == \"fix-old\") | [.outside_hold, (.outside_cleared != null)]'"
  assert_output '["",true]'
}

# ar-4554 (ask eUUTE6): hc-1103 waited 435m behind NotReady k3s nodes past the queued bound, which the
# node watch had already reported.
@test "an item another red holds records it as its outside hold, so it has no ready; once that red clears it is ready from then, with no hold either way" {
  project home-config beta "$SANDBOX/repos/home-config"
  stub fleet-shepherd 'echo "infra: k3s nodes red"'
  agent-queue add --project home-config --slug fix-hc --priority high "fix the cluster janitor" >/dev/null
  sed -i 's/^queued: .*/queued: 2026-01-01T00:00:00Z/' "$(qitem queued fix-hc)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  run bash -c "agent-queue list --json --state queued 2>/dev/null | jq -c 'select(.slug == \"fix-hc\") | [.outside_hold, .ready, .hold]'"
  assert_output '["cluster infra: k3s nodes red",null,null]'
  # Held now by this machine's load alone: the outside hold clears and ready starts at the clear.
  stub fleet-shepherd 'exit 0'
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  stub fleet-assess '[ "$1" = --watch-probe ] && exit 1; [ "$1" = --github ] && echo "github: 4000/5000 REST calls left, resets 13:00"; exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ -n "$(qitem queued fix-hc)" ] || fail "fix-hc started; this step needs it held by load"
  run bash -c "agent-queue list --json --state queued 2>/dev/null | jq -c 'select(.slug == \"fix-hc\") | [.outside_hold, (.ready == .outside_cleared and .ready > \"2026-01-01T00:00:00Z\"), .hold]'"
  assert_output '["",true,null]'
  # Marked again, stats holds it too, and once it starts before a pass clears the mark it is ready at its start.
  agent-queue set fix-hc outside_hold="cluster infra: k3s nodes red" >/dev/null
  run bash -c "agent-queue stats --json 2>/dev/null | jq -c '.sitting | [.runnable, .held_by.cluster]'"
  assert_output '[0,1]'
  agent-queue move fix-hc running >/dev/null
  run bash -c "agent-queue list --json --state running 2>/dev/null | jq -r 'select(.slug == \"fix-hc\") | .ready == .started'"
  assert_output true
}


