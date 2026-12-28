#!/usr/bin/env bats
# A part of fleet_dispatch_run_floors.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 30 (estimated: one test of three passes; tests/shard.sh reads it until main's table lists this file)

load 'fleet_dispatch_run_floors'


# 2026-12-23: verify-ar-10956-9 sat queued 8h at 11 live sessions against a pace target of 8, so a landed epic
# waited behind live sessions and landed_unverified held at 10 (ar-11573).
@test "verify floor: a check(epics) verify item starts past a full pace target, one at a time, and load still holds it" {
  full_fleet
  verify_item() { agent-queue add --project game --slug "$1" --tags "verify needs:lease" --priority high --from auto:epics "check(epics): verify $1" </dev/null >/dev/null; }
  verify_item verify-gm-5-3
  agent-queue add --project game --slug plain-hi --priority high "a plain item" >/dev/null
  # An epic's plan chain phase (take_epic.rs) is from auto:epics too, but no verify: the floor leaves it queued.
  agent-queue add --project game --slug chain-p1 --priority high --from auto:epics "an epic chain phase" </dev/null >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item verify-gm-5-3 on the verify floor, past the pace target: the check of a landed epic'
  refute_output --partial 'started queue item plain-hi'
  refute_output --partial 'started queue item chain-p1'
  [ -n "$(qitem running verify-gm-5-3)" ] || fail "the verify item did not start: $output"
  [ -n "$(qitem queued plain-hi)" ] || fail "the plain item left the queue past a full target"
  # While it runs (its session live on the lab server, so the reap leaves it), a second verify waits for it.
  echo game-agent-1 >> "$NOTES_FIXTURE/tmux.sessions.lab"
  verify_item verify-gm-6-2
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_output --partial 'verify floor: 1 epic verify item(s) wait: verify-gm-5-3 runs'
  refute_output --partial 'started queue item verify-gm-6-2'
  # The first gone, the floor still obeys load: nothing starts on a machine over its load gate.
  agent-queue drop verify-gm-5-3 >/dev/null
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  refute_output --partial 'started queue item verify-gm-6-2'
  assert_output --partial 'verify floor: 1 epic verify item(s) wait: '
  [ -n "$(qitem queued verify-gm-6-2)" ] || fail "the verify item left the queue over the load gate: $output"
}
