#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split so CI shards can spread them (ar-5740, ar-8405).
# The setup and fixtures all of them use are in fleet_dispatch_run_holds.bash beside it.

load 'fleet_dispatch_run_holds'

@test "fleet_first: a canary goes to a worker that does not list its class too, since workers fill first (ar-7338)" {
  project game beta "$SANDBOX/repos/game"   # no board row: the canary is the only item
  worker '2.0 16 1 50' true '[other-only]'
  agent-queue add --project game --slug c --from canary --tags canary "Canary eval c: run fleet-bench canary start c" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=c"
}

@test "fleet_first: a plain item goes to a worker that lists canary, since workers fill first (ar-7338)" {
  project game beta "$SANDBOX/repos/game"   # no board row: the queue item is the only one
  worker '2.0 16 1 50' true '[canary]'
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-menu"
}

# 2026-12-03 to 12-05, razer-laptop holding the lease placed 211 of 580 starts on the workstation, its roomiest
# worker. The workstation goes last whatever host holds the lease (ar-7609); the test above is the negative control:
# a worker that is not the workstation still takes a plain item ahead of this machine.
@test "the workstation as a worker goes last: a plain item starts here while this machine has room (ar-7609)" {
  project game beta "$SANDBOX/repos/game"   # no board row: the queue item is the only one
  WORKER_LOCAL=1 worker '2.0 16 1 50'
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-menu"
  assert_not_called 'wt new --host'
}

@test "the workstation as a worker takes a plain item when this machine's pace holds it (ar-7609)" {
  project game beta "$SANDBOX/repos/game"
  stub fleet-assess '[ "$1" = --watch-probe ] && exit 1; [ "$1" = --github ] && echo "github: 4000/5000 REST calls left, resets 13:00"; exit 0'
  WORKER_LOCAL=1 worker '2.0 16 1 50'
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-menu"
}

@test "an item this machine cannot run goes to the workstation ahead of here: no checkout here, or its cluster login, a red's too (ar-7609, ar-4554)" {
  project game beta "$SANDBOX/repos/game"
  WORKER_LOCAL=1 worker '2.0 16 1 50'
  export FLEET_LEASE_TOOLS_HOLDER=razer-laptop
  agent-queue add --project game --slug fix-cl --priority high --tags needs:cluster "Fix the cluster job" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-cl"
  # A red that needs the login goes there as well: a red stays here, but here it can never start (ar-7312 sat 10h, ar-4554).
  agent-queue add --project game --slug red-cl --priority high --tags 'red alert cause:ab12 needs:cluster' "check(alert): forge firing" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=red-cl"
  unset FLEET_LEASE_TOOLS_HOLDER
  rm -rf "$SANDBOX/repos/game"
  agent-queue add --project game --slug fix-menu --priority high "Fix the menu sides" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: AGENT_QUEUE_ITEM=fix-menu"
}
