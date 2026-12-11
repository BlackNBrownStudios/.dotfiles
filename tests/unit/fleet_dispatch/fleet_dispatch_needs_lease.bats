#!/usr/bin/env bats
# fleet-dispatch, `needs:lease`: an item whose proof reads the fleet lease holder's live dispatch state starts only on that holder (ar-8906).
# The setup and fixtures are fleet_dispatch_run_harness.bash's; the sandbox's fleet-lease stub makes this machine the fleet lease holder.
# shard-seconds: 30 (estimated: two tests, each a few starts and passes; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_harness'

HOLDER_ONLY="(needs:lease), which only this machine, the fleet lease holder, answers locally"

# 2026-12-10: verify-ar-8419-3 ran on hp-victus; its proof (fleet-dispatch headroom --live, stats, claude-acct room --json)
# hopped to the lease holder over ssh, where a worker holds no key: 'Permission denied (publickey,password)' (ar-8906).
@test "needs:lease: a start on a worker is refused naming the tag and the holder, a pass keeps it off every worker, and the holder starts it" {
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50'
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug proof-pace --tags needs:lease --priority high "Prove the pace floors on live headroom" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item proof-pace --host razer-laptop
  assert_failure
  assert_output --partial "start: proof-pace stays queued: its proof reads the fleet lease holder's live dispatch state $HOLDER_ONLY"
  assert_not_called 'wt new'
  [ -n "$(qitem queued proof-pace)" ] || fail "the refused hand start moved the item: $output"
  # A pass with no room here places it on no worker, and names why it waits.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item proof-pace'
  assert_output --partial "$HOLDER_ONLY"
  assert_not_called 'wt new'
  [ -n "$(qitem queued proof-pace)" ] || fail "the pass moved the item off the holder: $output"
  # On the holder the same item starts.
  echo "0.10 0.10 0.10 1/1 1" > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item proof-pace
  assert_success
  refute_output --partial 'stays queued'
  assert_called 'AGENT_QUEUE_ITEM=proof-pace'
  assert_not_called 'wt new --host razer-laptop'
  [ -n "$(qitem running proof-pace)" ] || fail "the start on the holder left the item queued: $output"
}


@test "needs:lease negative control: the same item without the tag starts on the worker, by hand and from a pass" {
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50'
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  agent-queue add --project game --slug proof-hand --priority high "Prove the pace floors on live headroom" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item proof-hand --host razer-laptop
  assert_success
  refute_output --partial 'needs:lease'
  assert_called "wt new --host razer-laptop --server lab --detach -c $SANDBOX/repos/game :: "
  agent-queue add --project game --slug proof-pass --priority high "Prove the stats rollup" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'started queue item proof-pass on razer-laptop'
}
