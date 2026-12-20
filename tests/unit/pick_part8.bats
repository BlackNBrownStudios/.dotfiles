#!/usr/bin/env bats
# A part of pick.bats (see its header): the second half of the fleet crate's module table, split off pick_part3.bats to keep each file under 220 s (ar-10489).
# shard-seconds: 96 (half of main run 50370465881's 191 s JUnit time for the whole table; tests/shard.sh reads it until main's table lists this file)

bats_require_minimum_version 1.5.0
load 'pick'

@test "a change to the fleet crate's lib.rs, build.rs or a dependency rebuilds every front; a sessions module only its own, shepherd::close every front acct reaches" {
  assert_fleet_fronts <<'EOF2'
.local/src/fleet/src/lib.rs|.local/bin/agent-ask .local/bin/agent-core .local/bin/agent-land .local/bin/agent-queue .local/bin/claude-acct .local/bin/fleet-bench .local/bin/fleet-dispatch .local/bin/fleet-forge .local/bin/fleet-sessions .local/bin/fleet-shepherd
.local/src/fleet/build.rs|.local/bin/agent-ask .local/bin/agent-core .local/bin/agent-land .local/bin/agent-queue .local/bin/claude-acct .local/bin/fleet-bench .local/bin/fleet-dispatch .local/bin/fleet-forge .local/bin/fleet-sessions .local/bin/fleet-shepherd
.local/src/fleet/src/bench/reds.rs .local/src/agent-core/src/lib.rs|.local/bin/agent-ask .local/bin/agent-core .local/bin/agent-land .local/bin/agent-queue .local/bin/claude-acct .local/bin/fleet-bench .local/bin/fleet-dispatch .local/bin/fleet-forge .local/bin/fleet-sessions .local/bin/fleet-shepherd
.local/src/fleet/src/sessions/git.rs|.local/bin/fleet-sessions
.local/src/fleet/src/shepherd/close.rs|.local/bin/agent-ask .local/bin/agent-land .local/bin/agent-queue .local/bin/claude-acct .local/bin/fleet-bench .local/bin/fleet-dispatch .local/bin/fleet-sessions .local/bin/fleet-shepherd
.local/src/fleet/src/core_cli/session.rs|.local/bin/agent-ask .local/bin/agent-core .local/bin/agent-land .local/bin/agent-queue .local/bin/claude-acct .local/bin/fleet-bench .local/bin/fleet-dispatch .local/bin/fleet-sessions .local/bin/fleet-shepherd
EOF2
}
