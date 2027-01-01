#!/usr/bin/env bats
# fleet-dispatch run: the flags a pass reads, checked before the lease, the lock or any start (ar-7189). Each flag's own
# reading is tested in Rust (fleet src/dispatch/pass.rs). Setup and fixtures: common.bash.

load 'common'
bats_require_minimum_version 1.5.0

@test "run --help prints usage with every verb, rc 0, and an unknown flag exits 2 with usage on stderr; neither takes the lock or starts an item" {
  local flag
  game_ready
  agent-queue add --project game --slug mine "mine"
  for flag in --help -h; do
    run "$REPO_ROOT/.local/bin/fleet-dispatch" run "$flag"
    assert_success
    assert_output --partial 'fleet-dispatch run [--dry-run]'
    assert_output --partial 'fleet-dispatch restore'   # the header's last verb
  done
  run --separate-stderr "$REPO_ROOT/.local/bin/fleet-dispatch" run --dryrun
  assert_failure 2
  [[ "$stderr" == *'unknown flag: --dryrun'* ]] || fail "stderr: $stderr"
  [[ "$stderr" == *'fleet-dispatch run [--dry-run]'* ]] || fail "no usage on stderr: $stderr"
  assert [ ! -e "$FLEET_DISPATCH_DIR/.lock" ]
  assert_not_called 'wt new'
  [ -n "$(qitem queued mine)" ] || fail "a run that only reads its flags moved the queued item"
}
