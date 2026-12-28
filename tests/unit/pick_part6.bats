#!/usr/bin/env bats
# A part of pick.bats (see its header), split off pick_part3.bats to keep each file under 220 s (ar-10489).
# shard-seconds: 112 (main run 50370465881's per-test JUnit times for this test; tests/shard.sh reads it until main's table lists this file)

bats_require_minimum_version 1.5.0
load 'pick'

# A test runs agent-queue, never src/queue/hold.rs: #5705's hold.rs change picked no agent_queue file
# and went green while two agent_queue_holds.bats tests failed (ar-9382).
@test "a change the fleet crate compiles in picks the tests that run its fronts; a bash tool tree it only hashes does not" {
  local f
  PICK_CHANGED=.local/src/fleet/src/queue/hold.rs run --separate-stderr "$SUBJECT" integ HEAD
  assert_success
  # agent-ask, day-log, judge-eval and release-state too: queue adds methods to call::Call, which they use (crate_bins, impl_edges).
  # agent-usage and agent-core: burn reads queue items (usage/burn_sources.rs), and agent-core reaches usage.
  [[ "$stderr" == *"rebuilds .local/bin/agent-ask .local/bin/agent-core .local/bin/agent-land .local/bin/agent-queue .local/bin/agent-usage .local/bin/agentctl-session-outcomes .local/bin/claude-acct .local/bin/day-log .local/bin/dotfiles-deploy .local/bin/dotfiles-drift .local/bin/fleet-bench .local/bin/fleet-dispatch .local/bin/fleet-sessions .local/bin/fleet-shepherd .local/bin/judge-eval .local/bin/release-state .local/bin/skill-deploy,"* ]] || fail "stderr: $stderr"
  [[ "$stderr" == *"for 1 changed"* ]]
  for f in "$BATS_TEST_DIRNAME"/../integ/agent_queue/*.bats; do assert_line "integ/agent_queue/${f##*/}"; done
  # A path dependency (agent-core), an input fleet's build.rs embeds (board-keys.sh) and one its
  # dependency embeds (agent-core's priorities.json) rebuild the fronts too.
  for f in .local/src/agent-core/src/lib.rs .local/lib/board-keys.sh .config/priority/priorities.json; do
    PICK_CHANGED=$f run --separate-stderr "$SUBJECT" integ HEAD
    [[ "$stderr" == *"rebuilds .local/bin/agent-ask .local/bin/agent-core .local/bin/agent-land .local/bin/agent-queue"* ]] || fail "$f: stderr: $stderr"
    assert_line integ/agent_queue/agent_queue_holds.bats
  done
  PICK_CHANGED=.local/src/fleet-bench/fleet-bench run --separate-stderr "$SUBJECT" integ HEAD
  assert_success
  [[ "$stderr" != *rebuilds* ]] || fail "stderr: $stderr"
}
