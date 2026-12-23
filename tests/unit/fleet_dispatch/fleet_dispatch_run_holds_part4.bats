#!/usr/bin/env bats
# A part of fleet_dispatch_run_holds.bats (see its header), split so CI shards can spread them (ar-5740, ar-8405).
# The setup and fixtures all of them use are in fleet_dispatch_run_holds.bash beside it.
# shard-seconds: 374 (the sum of its tests' times in main run 48312435948, split off a file the table weighed higher; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_holds'

# 2026-12-01 (ar-7272): two NotReady k3s nodes held every home-config item from 15:00 to 16:46 while starved
# pools held the Unity ones, and the pass named only the Unity items.
@test "a held pass leads with the cause that held the most items and tallies each cause" {
  local hc1='{"slug":"hc-1","project":"home-config"}' hc2='{"slug":"hc-2","project":"home-config"}' db='{"slug":"db-1","project":"game"}'
  HOST_PROBE=()
  place_host() { return 1; }
  fleet-shepherd() { echo "infra: k3s nodes red"; }
  own_checkout_why() { [ "$(jq -r .project <<<"$1")" != game ] || echo "this machine has no checkout of x"; }
  TARGET=4 DRY=0 UNITS_FREE=4
  # No checkout holds the first item, the cluster the next two: the cluster leads, counts first.
  pick_item "$db"$'\n'"$hc1"$'\n'"$hc2" && fail "an item was picked"
  assert_equal "$PICK_WHY" "cluster for home-config: 2 on infra: k3s nodes red in home-config, 1 on no checkout here in game; db-1 (this machine has no checkout of x, and no fleet worker with one takes it now), hc-1 (infra: k3s nodes red, and this is cluster work (DISPATCH_CLUSTER_PROJECTS)), hc-2 (infra: k3s nodes red, and this is cluster work (DISPATCH_CLUSTER_PROJECTS)), no item waits on run units or machine pace"
  hold_for 90 "$PICK_WHY"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stopped
  assert_output --partial "Clears when fleet-shepherd infra reads the k3s cluster green"
  # Negative control: one cause alone gets no tally, as before.
  pick_item "$hc1"$'\n'"$hc2" && fail "an item was picked"
  assert_equal "$PICK_WHY" "cluster for home-config: hc-1 (infra: k3s nodes red, and this is cluster work (DISPATCH_CLUSTER_PROJECTS)), hc-2 (infra: k3s nodes red, and this is cluster work (DISPATCH_CLUSTER_PROJECTS)), no item waits on run units or machine pace"
}

# ar-9741: can-we-right-merry-moler-p2 was OOM-killed twice on hp-victus (oom_killed, ar-9026) and needed a hand start
# elsewhere. An item settle_item marked `oom:` goes to another worker with room, or to none.
@test "placement skips the worker an item's run was OOM-killed on, not one it was lost on to a reboot" {
  export FLEET_HOSTS_JSON=$'{"name":"hp-victus","place":true,"local":false,"repos":["REPO"]}\n{"name":"razer-laptop","place":true,"local":false,"repos":["REPO"]}'
  FLEET_HOSTS_JSON=${FLEET_HOSTS_JSON//REPO/$SANDBOX/repos/game}
  project game beta "$SANDBOX/repos/game"
  HOST_PROBE=([hp-victus]="0.5 16 1 50" [razer-laptop]="0.5 16 1 50")
  HOST_KIT=([hp-victus]=claude [razer-laptop]=claude) HOST_ROOM=([hp-victus]='9 0 50 1 room' [razer-laptop]='5 0 30 1 room') HOST_TAKEN=()
  ACCT_RC=0 ACCT_ROWS='{"accounts":[],"sources":[]}'
  run place_host '{"slug":"fix-crash","project":"game","lost":"hp-victus sid-a","oom":"hp-victus"}'
  assert_success
  assert_output razer-laptop
  # negative control: a run lost to a reboot leaves no oom:, and the roomier hp-victus takes it again
  run place_host '{"slug":"fix-crash","project":"game","lost":"hp-victus sid-a"}'
  assert_success
  assert_output hp-victus
  # oom: is a list (one host each OOM kill): a run killed on both workers is placed on neither
  run place_host '{"slug":"fix-crash","project":"game","oom":"razer-laptop hp-victus"}'
  assert_failure
  HOST_KIT[razer-laptop]=''
  run place_host '{"slug":"fix-crash","project":"game","oom":"hp-victus"}'
  assert_failure
}

# ar-9741 review of #5894: the lease holder's own start (pick_item) took an item OOM-killed on this machine,
# for the worker it was killed on can hold the lease later.
@test "the lease holder does not start here an item OOM-killed on this machine, and a worker with room takes it" {
  export FLEET_HOST=hp-victus
  HOST_PROBE=()
  place_host() { return 1; }
  TARGET=4 DRY=0 UNITS_FREE=4
  pick_item '{"slug":"fix-crash","project":"game","lost":"hp-victus sid-a","oom":"hp-victus"}' && fail "it started here, where its run was OOM-killed"
  assert_equal "$PICK_WHY" "oom-killed here: fix-crash (its run was OOM-killed on hp-victus, and no other fleet worker takes it (agent-queue set fix-crash oom= clears it)), no item waits on run units or machine pace"
  assert_equal "$PICK_FULL" 0
  # A worker with room takes it.
  place_host() { [ -z "${2:-}" ] && echo razer-laptop; }
  pick_item '{"slug":"fix-crash","project":"game","oom":"hp-victus"}' || fail "no worker took it: $PICK_WHY"
  assert_equal "$PLACE_HOST" razer-laptop
  # Negative control: a run OOM-killed on another worker starts here as any other.
  place_host() { return 1; }
  pick_item '{"slug":"fix-crash","project":"game","oom":"razer-laptop"}' || fail "an item OOM-killed elsewhere waited: $PICK_WHY"
  assert_equal "$(jq -r .slug <<<"$PICKED")|$PLACE_HOST" 'fix-crash|'
  # oom: is a list: this machine anywhere in it holds the start here.
  pick_item '{"slug":"fix-crash","project":"game","oom":"razer-laptop hp-victus"}' && fail "it started here, second in its oom: list"
  pick_item '{"slug":"fix-crash","project":"game","oom":"hp-victus-2"}' || fail "a host whose name starts with this one's held it: $PICK_WHY"
  assert_equal "$(jq -r .slug <<<"$PICKED")|$PLACE_HOST" 'fix-crash|'
}
