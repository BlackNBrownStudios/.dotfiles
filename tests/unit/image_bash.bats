#!/usr/bin/env bats
# The test image runs bash 5.3 like every fleet machine (tests/Dockerfile, stage bash). Bash 5.2 drops a
# TERM trap that fires between two command substitutions of one command, failing with "unexpected EOF
# while looking for matching )", which took fleet_dispatch_run_part10.bats out of the merge queue (ar-11808).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
}

@test "a TERM trap that fires between two command substitutions runs and exits 143" {
  run bash -c 'trap '\''echo handled; exit 143'\'' TERM; echo "$(kill -TERM $$; echo a)" "$(echo c)"'
  assert_equal "$status" 143
  assert_line handled
  refute_output --partial 'unexpected EOF'
}
