#!/usr/bin/env bats
# agent-land: a GitHub base with a merge queue (a ruleset's merge_queue rule): the merge enqueues the PR
# and waits for the queue to merge it or remove it (pr_merge, pr_queue_wait; plan toasty-spindle P4).
# The setup and fixtures are in common.bash beside it.
# shard-seconds: 6 (an estimate, never measured)

load 'common'

# queue_base: the base's ruleset has a merge_queue rule, the head lists its required gate, and the
# queue's reads go on top of common.bash's gh stub, which this wraps: queue.seq, the merge queue reads,
# one JSON pullRequest answer per read, popped as read, then {"state":"MERGED"}; queue.runs, the
# merge_group runs ([] when absent); queue.jobs, a run's failed job names as gh run view -q prints them.
queue_base() {
  echo "${1:-$QUEUE_RULES}" >"$NOTES_FIXTURE/rules.json"
  echo "$GATE_LISTED" >"$NOTES_FIXTURE/checks.cancelled"
  mv "$NOTES_FIXTURE/gh.script" "$NOTES_FIXTURE/gh.main"
  gh_script <<'EOF'
case "$1 $2" in
'api graphql') printf 'gh %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
  q="$NOTES_FIXTURE/queue.seq" r='{"state":"MERGED"}'
  if [ -s "$q" ]; then r=$(head -1 "$q"); sed -i 1d "$q"; fi
  printf '{"data":{"repository":{"pullRequest":%s}}}\n' "$r"; exit 0 ;;
'run list') case "$*" in *merge_group*) printf 'gh %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"; cat "$NOTES_FIXTURE/queue.runs" 2>/dev/null || echo '[]'; exit 0 ;; esac ;;
'run view') printf 'gh %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"; cat "$NOTES_FIXTURE/queue.jobs" 2>/dev/null; exit 0 ;;
esac
. "$NOTES_FIXTURE/gh.main"
EOF
}

QUEUE_RULES='[{"type":"required_status_checks","parameters":{"strict_required_status_checks_policy":false,"required_status_checks":[{"context":"gate"}]}},{"type":"merge_queue","parameters":{"merge_method":"SQUASH","grouping_strategy":"ALLGREEN","max_entries_to_merge":5}}]'
IN_QUEUE='{"state":"OPEN","isInMergeQueue":true,"autoMergeRequest":{"enabledAt":"2026-12-08T00:00:00Z"},"timelineItems":{"nodes":[]}}'
GATE_RULE='[{"type":"required_status_checks","parameters":{"strict_required_status_checks_policy":false,"required_status_checks":[{"context":"gate"}]}}]'
GATE_LISTED='[{"name":"gate","bucket":"pass","workflow":"shell tests"}]'
REMOVED='{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":null,"timelineItems":{"nodes":[{"reason":"failed status checks"}]}}'

@test "a base with a merge queue: the PR is enqueued pinned to HEAD with --auto, and the land waits for MERGED, one read a QUEUE_POLL" {
  queue_base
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
  queue_base
  printf 'OPEN\n' >"$NOTES_FIXTURE/merged.state"
  printf '%s\n' "$IN_QUEUE" "$REMOVED" "$REMOVED" >"$NOTES_FIXTURE/queue.seq"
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

@test "negative control: one read in the gap between enqueue and isInMergeQueue is not a removal; the land waits on to MERGED" {
  queue_base
  printf '%s\n' "$REMOVED" "$IN_QUEUE" >"$NOTES_FIXTURE/queue.seq"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'merge: #42 MERGED at 01234567'
  run grep -c '^gh run list.*merge_group' "$LOG"
  assert_output 0
}

@test "a PR that must land as a merge commit is never enqueued, since the queue squashes every PR" {
  queue_base
  run "$LAND" 42 --item ship --merge-commit
  assert_failure
  assert_output --partial "#42 must land as a merge commit, and main's merge queue squashes every PR"
  run grep -c '^gh pr merge' "$LOG"
  assert_output 0
}

@test "negative control: a base with no merge_queue rule merges directly, with no --auto and no queue read" {
  queue_base "$GATE_RULE"
  run "$LAND" 42 --item ship
  assert_success
  run grep '^gh pr merge' "$LOG"
  assert_output 'gh pr merge 42 --squash --match-head-commit 0123456789abcdef'
  run grep -c '^gh api graphql' "$LOG"
  assert_output 0
}

@test "negative control: --admin bypasses the queue, as GitHub lets an admin merge" {
  queue_base
  AGENT_CALLER_FAKE='{"kind":"human"}' run "$LAND" 42 --item ship --admin
  assert_success
  run grep '^gh pr merge' "$LOG"
  assert_output 'gh pr merge 42 --squash --admin --match-head-commit 0123456789abcdef'
  run grep -c '^gh api graphql' "$LOG"
  assert_output 0
}

@test "a fork PR on a base with a merge queue is never enqueued: it fails at merge, and no gh pr merge runs" {
  queue_base
  echo true >"$NOTES_FIXTURE/head.cross"
  run "$LAND" 42 --item ship
  assert_failure
  assert_output --partial "#42's head is on a fork, and the merge queue would run its code on the home pool"
  run grep -c '^gh pr merge' "$LOG"
  assert_output 0
}

@test "a queue base, behind main before the checks: no merge-up and no push, the queue tests the merged tree; the PR's own checks still pass first, then it is enqueued (toasty-spindle P5)" {
  queue_base
  printf '2\n0\n' >"$NOTES_FIXTURE/behind.seq"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_success
  assert_line "fetch: origin/main moved on by 2; main's merge queue tests the head merged with it, so no merge-up"
  assert_line 'landed #42'
  run grep -c '^git merge -q\|^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 0
  [ "$(grep -n 'pr checks 42$' "$LOG" | head -1 | cut -d: -f1)" -lt "$(grep -n '^gh pr merge' "$LOG" | cut -d: -f1)" ]
}

@test "negative control: the same behind head on a base with no merge_queue rule is merged up and pushed before the checks" {
  queue_base "$GATE_RULE"
  printf '2\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'fetch: merged origin/main (2 behind) into the head and pushed it'
  refute_output --partial 'merge queue tests the head'
}

@test "a queue base, behind main and merging it conflicts: exit 3 before the checks, nothing merged, pushed or enqueued (toasty-spindle P5)" {
  queue_base
  printf '2\n' >"$NOTES_FIXTURE/behind.seq"
  : >"$NOTES_FIXTURE/tree.conflicts"
  run "$LAND" 42 --item ship
  assert_failure 3
  assert_output --partial 'agent-land: behind origin/main by 2 and merging it conflicts: resolve the merge and re-run'
  run grep -c '^git merge -q\|^git push -q\|pr checks 42$\|^gh pr merge' "$LOG"
  assert_output 0
}

@test "a queue base whose merge with main turns into a conflict during the checks: exit 3 after them, never enqueued (toasty-spindle P5)" {
  queue_base
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  : >"$NOTES_FIXTURE/tree.conflicts"
  run "$LAND" 42 --item ship
  assert_failure 3
  assert_output --partial 'agent-land: behind origin/main by 1 and merging it conflicts: resolve the merge and re-run'
  run grep -c 'pr checks 42$' "$LOG"
  refute_output 0
  run grep -c '^git merge -q\|^git push -q\|^gh pr merge' "$LOG"
  assert_output 0
}
