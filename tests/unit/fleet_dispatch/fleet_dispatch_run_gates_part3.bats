#!/usr/bin/env bats
# A part of fleet_dispatch_run_gates.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 174 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'common'
load 'fleet_dispatch_run_gates'


@test "an item already queued in a client's work project is never started on another machine; the next item is (ar-6083)" {
  two_items
  jq '. + {clients: {acme: {profile: "acmework"}}} | .trackers.game.client = "acme"' "$DISPATCH_PROJECT_MAP" > "$SANDBOX/m" && mv "$SANDBOX/m" "$DISPATCH_PROJECT_MAP"
  export PROJECT_MACHINE_PROFILE=personal
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_output --partial "queue item fix-game is in game, a client's work project hidden on this machine: never started here"
  refute_output --partial 'would start queue item fix-game'
  assert_output --partial 'would start queue item fix-app: app oneshot low'
  assert_not_called 'wt new'
}


@test "run --dry-run names each held item and the one that would start while its head's project is held" {
  two_items
  cluster_red game
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_success
  assert_output --partial 'queue item fix-game waits: infra: k3s nodes red'
  assert_output --partial 'would start queue item fix-app: app oneshot low'
  assert_not_called 'wt new'
}


@test "a pass reads the gate again before each later round, and stops there still WORKED" {
  two_items
  # A round picks both before either launches, so the load the first start makes is seen by the next round:
  # with DISPATCH_LAUNCH_FAIL_RUN=1 the first round holds one pick (ar-4935).
  export DISPATCH_LAUNCH_FAIL_RUN=1
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; echo "99.0 99.0 99.0 1/1 1" > "$DISPATCH_LOADAVG"; echo "game-agent-1"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item fix-game'
  assert_output --partial 'the pass stops after 1 started'
  refute_output --partial 'started queue item fix-app'
  refute_output --partial 'under-used'
  assert_equal "$(outcome)" WORKED
  # The gate that stopped it settles nothing, yet the synced store names it: started 1, the gate's words (ar-9408).
  local steps; steps=$(tail -n 1 "$FLEET_DISPATCH_DIR/pass-steps.jsonl")
  assert_equal "$(jq -r '[.started, .stop.outcome] | @tsv' <<<"$steps")" $'1\tBLOCKED'
  assert_output --partial "$(jq -r .stop.why <<<"$steps"), the pass stops after 1 started"
  assert_equal "$(jq -c .pass "$FLEET_DISPATCH_DIR/headroom.json")" "$(jq -c '{started, stop}' <<<"$steps")"
}


@test "a pass starts every item the gates allow" {
  two_items
  agent-queue add --project app --slug fix-app-2 "fix the app again"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(grep -c 'started queue item fix-' <<<"$output")" 3
  refute_output --partial 'under-used'
  assert_equal "$(outcome)" WORKED
  # Nothing stopped it short, so the synced store names no stop (ar-9408).
  assert_equal "$(tail -n 1 "$FLEET_DISPATCH_DIR/pass-steps.jsonl" | jq -c '{started, stop}')" '{"started":3,"stop":null}'
}


@test "the load recent starts will add ends the pass, and a dry run stops at the same start" {
  two_items
  export DISPATCH_START_LOAD="$(nproc)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_equal "$(grep -c 'would start queue item' <<<"$output")" 1
  assert_output --partial 'for 1 started in the last 5 min on'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_equal "$(grep -c 'wt new' "$NOTES_FIXTURE/calls.log")" 1
  assert_output --partial 'the pass stops after 1 started'
}
