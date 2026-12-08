#!/usr/bin/env bats
# fleet-dispatch headroom and hosts answer from the last pass's snapshot (kept_read) while it is under
# DISPATCH_KEPT_MIN old: a read now asks every session and every worker, over a minute on the lease holder at load 30
# (ar-7988). The sandbox turns kept reads off (DISPATCH_KEPT_MIN=0), so each case here turns them on. The hop off
# the holder: fleet_dispatch_starved_stats.bats.
# One of the tests/unit/fleet_dispatch/*.bats files; the fixtures and setup they share are in main.bash beside it.
# shard-seconds: 10 (an estimate: two real passes, about 2 s a test measured here, doubled for CI)

load 'main'

fd() { "$REPO_ROOT/.local/bin/fleet-dispatch" "$@"; }

@test "headroom answers from the last pass's headroom.json while it is under DISPATCH_KEPT_MIN old; --live and an older one read now" {
  two_items
  export DISPATCH_PER_PASS=0 DISPATCH_TARGET_AWAY=6
  fleet_state 5
  run fd headroom --json
  assert_equal "$(jq -r .could_start <<<"$output")" 1
  jq -c '.could_start = 7' <<<"$output" > "$FLEET_DISPATCH_DIR/headroom.json"
  export DISPATCH_KEPT_MIN=45
  run fd headroom --json
  assert_equal "$(jq -r .could_start <<<"$output")" 7
  run fd headroom
  assert_line --index 0 --partial 'could start now: 7 of 2 runnable'
  assert_output --partial 'kept:      from the pass at '
  assert_output --partial '; --live reads now'
  # The negative controls: --live, and a snapshot older than the bound, read now.
  run fd headroom --json --live
  assert_equal "$(jq -r .could_start <<<"$output")" 1
  run fd headroom --live
  refute_output --partial 'kept:'
  touch -d '-46 minutes' "$FLEET_DISPATCH_DIR/headroom.json"
  run fd headroom --json
  assert_equal "$(jq -r .could_start <<<"$output")" 1
}

@test "hosts answers from the last pass's hosts.json with the holder's row left out and no lease status read; --live reads now" {
  export FLEET_HOST=disp   # the dispatcher, so razer-laptop is a worker and not this machine
  route_ready
  acct main:ok
  worker '2.0 16 1 50'
  local snap="$HOME/.local/state/agentctl/dispatch/hosts.json"
  mkdir -p "${snap%/*}"
  run fd hosts --json
  assert_equal "$(jq -r .name <<<"$output")" razer-laptop
  jq -sc 'map(.why = "kept why") + [{name: "disp", holder: true}]' <<<"$output" > "$snap"
  export DISPATCH_KEPT_MIN=45 FLEET_LEASE_STUB_OUT='this machine (disp) holds the fleet lease'
  run fd hosts --json
  assert_success
  assert_equal "$(jq -sc 'map([.name, .why])' <<<"$output")" '[["razer-laptop","kept why"]]'
  run fd hosts
  assert_success
  assert_output --partial 'kept why'
  assert_output --partial 'kept:      from the pass at '
  refute_output --partial 'holds the fleet lease'
  # The negative control: --live reads the lease and the worker now.
  run fd hosts --live
  assert_success
  assert_output --partial 'this machine (disp) holds the fleet lease'
  refute_output --partial 'kept why'
  refute_output --partial 'kept:'
}
