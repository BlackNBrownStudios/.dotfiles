#!/usr/bin/env bats
# agent-land: a GitHub base with a merge queue (a ruleset's merge_queue rule): the merge enqueues the PR
# and waits for the queue to merge it or remove it (pr_merge, pr_queue_wait; plan toasty-spindle P4).
# The setup and fixtures are in common.bash beside it.
# shard-seconds: 4 (an estimate, never measured)

load 'common'

QUEUE_RULES='[{"type":"required_status_checks","parameters":{"strict_required_status_checks_policy":false,"required_status_checks":[{"context":"gate"}]}},{"type":"merge_queue","parameters":{"merge_method":"SQUASH","grouping_strategy":"ALLGREEN","max_entries_to_merge":5}}]'
IN_QUEUE='{"state":"OPEN","isInMergeQueue":true,"autoMergeRequest":{"enabledAt":"2026-12-08T00:00:00Z"},"timelineItems":{"nodes":[]}}'
GATE_LISTED='[{"name":"gate","bucket":"pass","workflow":"shell tests"}]'
REMOVED='{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":null,"timelineItems":{"nodes":[{"reason":"failed status checks"}]}}'

@test "a base with a merge queue: the PR is enqueued pinned to HEAD with --auto, and the land waits for MERGED, one read a QUEUE_POLL" {
  echo "$QUEUE_RULES" >"$NOTES_FIXTURE/rules.json"
  echo "$GATE_LISTED" >"$NOTES_FIXTURE/checks.cancelled"
  printf '%s\n' "$IN_QUEUE" "$IN_QUEUE" >"$NOTES_FIXTURE/queue.seq"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'merge: #42 MERGED at 01234567'
  assert_line 'landed #42'
  run grep '^gh pr merge' "$LOG"
  assert_output 'gh pr merge 42 --squash --auto --match-head-commit 0123456789abcdef'
  run grep -c '^gh api graphql' "$LOG"
  assert_output 3
  run grep -c '^sleep 30$' "$LOG"
  assert_output 2
}

@test "a PR the merge queue removes fails at merge, naming the reason and the merge_group run's failed jobs, and nothing is recorded as landed" {
  echo "$QUEUE_RULES" >"$NOTES_FIXTURE/rules.json"
  echo "$GATE_LISTED" >"$NOTES_FIXTURE/checks.cancelled"
  printf 'OPEN\n' >"$NOTES_FIXTURE/merged.state"
  printf '%s\n' "$IN_QUEUE" "$REMOVED" >"$NOTES_FIXTURE/queue.seq"
  echo '[{"databaseId":7,"headBranch":"gh-readonly-queue/main/pr-41-aaaa","conclusion":"success"},{"databaseId":9,"headBranch":"gh-readonly-queue/main/pr-42-bbbb","conclusion":"failure"}]' >"$NOTES_FIXTURE/queue.runs"
  echo 'fast (unit, 3)' >"$NOTES_FIXTURE/queue.jobs"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial '#42 left main'"'"'s merge queue unmerged (failed status checks; run 9, failed: fast (unit, 3)): fix the red on the PR (fix-ci), push, then re-run'
  refute_line 'landed #42'
  run grep '^gh run view' "$LOG"
  assert_output --partial 'gh run view 9 '
}

@test "negative control: a base with no merge_queue rule merges directly, with no --auto and no queue read" {
  echo '[{"type":"required_status_checks","parameters":{"strict_required_status_checks_policy":false,"required_status_checks":[{"context":"gate"}]}}]' >"$NOTES_FIXTURE/rules.json"
  echo "$GATE_LISTED" >"$NOTES_FIXTURE/checks.cancelled"
  run "$LAND" 42 --item ship
  assert_success
  run grep '^gh pr merge' "$LOG"
  assert_output 'gh pr merge 42 --squash --match-head-commit 0123456789abcdef'
  run grep -c '^gh api graphql' "$LOG"
  assert_output 0
}

@test "negative control: --admin bypasses the queue, as GitHub lets an admin merge" {
  echo "$QUEUE_RULES" >"$NOTES_FIXTURE/rules.json"
  echo "$GATE_LISTED" >"$NOTES_FIXTURE/checks.cancelled"
  AGENT_CALLER_FAKE='{"kind":"human"}' run "$LAND" 42 --item ship --admin
  assert_success
  run grep '^gh pr merge' "$LOG"
  assert_output 'gh pr merge 42 --squash --admin --match-head-commit 0123456789abcdef'
  run grep -c '^gh api graphql' "$LOG"
  assert_output 0
}

@test "a fork PR on a base with a merge queue is never enqueued: it fails at merge, and no gh pr merge runs" {
  echo "$QUEUE_RULES" >"$NOTES_FIXTURE/rules.json"
  echo "$GATE_LISTED" >"$NOTES_FIXTURE/checks.cancelled"
  echo true >"$NOTES_FIXTURE/head.cross"
  run "$LAND" 42 --item ship
  assert_failure
  assert_output --partial "#42's head is on a fork, and the merge queue would run its code on the home pool"
  run grep -c '^gh pr merge' "$LOG"
  assert_output 0
}
