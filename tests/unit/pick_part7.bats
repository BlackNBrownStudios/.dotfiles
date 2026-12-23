#!/usr/bin/env bats
# A part of pick.bats (see its header): the first half of the fleet crate's module table, split off pick_part3.bats to keep each file under 220 s (ar-10489).
# shard-seconds: 96 (half of main run 50370465881's 191 s JUnit time for the whole table; tests/shard.sh reads it until main's table lists this file)

bats_require_minimum_version 1.5.0
load 'pick'

@test "a change to the fleet crate's own modules rebuilds only the fronts whose module closure reaches it: bench, ask, acct, forge (bench reaches sessions and dispatch since P247, agent-ask dispatch::resume since ar-11088, agent-core sessions::pr_ci and acct through it since ar-11091; agent-queue links agent-ask's side of its ask port, agent-land dispatch's holds and validate verbs since P119, and dispatch acct since P232, so each front that links dispatch)" {
  assert_fleet_fronts <<'EOF2'
.local/src/fleet/src/bench/reds.rs|.local/bin/fleet-bench
.local/src/fleet/src/ask/due.rs|.local/bin/agent-ask .local/bin/agent-core .local/bin/agent-land .local/bin/agent-queue .local/bin/agentctl-session-outcomes .local/bin/fleet-bench .local/bin/fleet-dispatch .local/bin/fleet-sessions .local/bin/fleet-shepherd
.local/src/fleet/src/bin/agent-ask.rs|.local/bin/agent-ask
.local/src/fleet/src/acct/core.rs|.local/bin/agent-ask .local/bin/agent-core .local/bin/agent-land .local/bin/agent-queue .local/bin/agentctl-session-outcomes .local/bin/claude-acct .local/bin/fleet-bench .local/bin/fleet-dispatch .local/bin/fleet-sessions .local/bin/fleet-shepherd
.local/src/fleet/src/forge.rs|.local/bin/agent-ask .local/bin/agent-core .local/bin/agent-land .local/bin/agent-queue .local/bin/agentctl-session-outcomes .local/bin/fleet-bench .local/bin/fleet-dispatch .local/bin/fleet-forge .local/bin/fleet-sessions .local/bin/fleet-shepherd
.local/src/fleet/src/dispatch/cli.rs|.local/bin/agent-ask .local/bin/agent-core .local/bin/agent-land .local/bin/agent-queue .local/bin/agentctl-session-outcomes .local/bin/fleet-bench .local/bin/fleet-dispatch .local/bin/fleet-sessions .local/bin/fleet-shepherd
EOF2
}
