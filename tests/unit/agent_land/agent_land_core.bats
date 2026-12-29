#!/usr/bin/env bats
# agent-land's usage: --help and an unknown flag. Which failed steps are recorded, the busy-queue and network retries, and the worktree lock are the crate's own tests (fleet src/land/).
# shard-seconds: 2 (an estimate, never measured)

load 'common'

@test "--help prints the usage and an unknown flag dies" {
  run --separate-stderr "$LAND" --help
  assert_failure 2
  assert_equal "${stderr_lines[0]}" 'agent-land - land a gated PR and record it in one call, so a green gate costs no model call.'
  run --separate-stderr "$LAND" 42 --bogus
  assert_failure 2
  assert_equal "$stderr" 'agent-land: unknown flag: --bogus'
}
