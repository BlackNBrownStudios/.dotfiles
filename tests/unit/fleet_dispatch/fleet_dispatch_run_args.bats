#!/usr/bin/env bats
# fleet-dispatch run: the flags a pass reads, checked before the lease, the lock or any start (ar-7189).
# One of the tests/unit/fleet_dispatch/*.bats files; the fixtures and setup they share are in common.bash beside it.

load 'common'
bats_require_minimum_version 1.5.0

@test "cmd_run --help and -h print usage and return 0 before the lock, the reap or any start" {
  cmd_reap() { fail "cmd_reap ran: --help started a pass"; }
  local flag
  for flag in --help -h; do
    run cmd_run "$flag"
    assert_success
    assert_output --partial 'fleet-dispatch run [--dry-run]'
  done
  assert [ ! -e "$FLEET_DISPATCH_DIR/.lock" ]
  assert_not_called 'wt new'
}

@test "cmd_run with an unknown flag exits 2 with usage on stderr, ahead of the lock and the reap" {
  cmd_reap() { fail "cmd_reap ran: a bad flag started a pass"; }
  run --separate-stderr cmd_run --dryrun
  assert_failure 2
  [[ "$stderr" == *'unknown flag: --dryrun'* ]] || fail "stderr: $stderr"
  [[ "$stderr" == *'fleet-dispatch run [--dry-run]'* ]] || fail "no usage on stderr: $stderr"
  assert [ ! -e "$FLEET_DISPATCH_DIR/.lock" ]
}

@test "the fleet-dispatch run --help command line answers with usage, rc 0, and starts nothing" {
  game_ready
  agent-queue add --project game --slug mine "mine"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --help
  assert_success
  assert_output --partial 'fleet-dispatch run [--dry-run]'
  assert_not_called 'wt new'
  [ -z "$(qitem running mine)" ] || fail "run --help started the queued item"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run --nope
  assert_failure 2
  [ -z "$(qitem running mine)" ] || fail "run --nope started the queued item"
}

@test "--help lists every verb of the header, down to its last one" {
  run cmd_run --help
  assert_success
  assert_output --partial 'fleet-dispatch run-log'
}
