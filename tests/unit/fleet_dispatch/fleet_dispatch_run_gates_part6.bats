#!/usr/bin/env bats
# A part of fleet_dispatch_run_gates.bats (see its header), split so each part fits one shard (ar-8486).

load 'common'


# 2026-12-24: the runners hold skipped every fleet-dispatch fire, the reap with it, so the sessions the pause ended read
# Running for 12 hours. fleet-dispatch now runs under it (HOLD_SELF=yes) and only settles them (ar-11644).
@test "a pass under a runners hold settles ended sessions and starts nothing: no promote, judge or start (ar-11644)" {
  game_ready
  started_item gone lab:game-agent-1
  review_item
  stub agent-hold '[ "$2" = runners ] || exit 0; echo "held: runners since 2026-12-24T08:00:00-0800 by human: pause"; exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'paused (held: runners): settled ended sessions, starting nothing'
  assert_equal "$(outcome)" NOOP
  assert_not_called 'wt new'
  assert_not_called 'judge called'
  [ -n "$(qitem queued gone)" ] || fail "the ended session's item did not go back to the queue: $(ls -R "$AGENT_QUEUE_DIR")"
  assert_equal "$(find "$AGENT_QUEUE_DIR/queued" -name '*.md' | wc -l)" 2
  [ -n "$(qitem queued review)" ] || fail "a validate item started under the runners hold"
  # A paused pass returns before any stop is recorded, so it is no stopped one (ar-11638 review).
  refute_output --partial 'pass stopped after '
  [ ! -s "$FLEET_DISPATCH_DIR/pass-steps.jsonl" ] || assert_equal "$(jq -r .stopped "$FLEET_DISPATCH_DIR/pass-steps.jsonl" | sort -u)" false
  # Under the dispatch hold alone a pass starts the validate item and leaves the plain one (ar-13080).
  stub agent-hold '[ "$2" = dispatch ] || exit 0; echo "held: $2 since 2026-12-28T08:00:00-0800 by agent-1: a full line"; exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  [ -n "$(qitem running review)" ] || fail "the review did not start under the dispatch hold: $output"
  [ -n "$(qitem queued gone)" ] || fail "a plain item started under the dispatch hold"
  : > "$NOTES_FIXTURE/calls.log"
  # Negative control: released, the same pass promotes and starts.
  stub agent-hold 'exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_called 'wt new'
}
