#!/usr/bin/env bats
# A part of fleet_dispatch_run_gates.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 149 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'common'


# 2026-12-24: the runners hold skipped every fleet-dispatch fire, the reap with it, so the sessions the pause ended read
# Running for 12 hours. fleet-dispatch now runs under it (HOLD_SELF=yes) and only settles them (ar-11644).
@test "a pass under a runners hold settles ended sessions and starts nothing: no promote, judge or start (ar-11644)" {
  game_ready
  started_item gone lab:game-agent-1
  stub agent-hold '[ "$2" = runners ] || exit 0; echo "held: runners since 2026-12-24T08:00:00-0800 by human: pause"; exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'paused (held: runners): settled ended sessions, starting nothing'
  assert_equal "$(outcome)" NOOP
  assert_not_called 'wt new'
  assert_not_called 'judge called'
  [ -n "$(qitem queued gone)" ] || fail "the ended session's item did not go back to the queue: $(ls -R "$AGENT_QUEUE_DIR")"
  assert_equal "$(find "$AGENT_QUEUE_DIR/queued" -name '*.md' | wc -l)" 1
  # Its early return clears its stop work (stop_work), so a paused pass is no stopped one (ar-11638 review).
  refute_output --partial 'pass stopped after '
  [ ! -s "$FLEET_DISPATCH_DIR/pass-steps.jsonl" ] || assert_equal "$(jq -r .stopped "$FLEET_DISPATCH_DIR/pass-steps.jsonl" | sort -u)" false
  # Negative control: released, the same pass promotes and starts.
  stub agent-hold 'exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'wt new'
}
