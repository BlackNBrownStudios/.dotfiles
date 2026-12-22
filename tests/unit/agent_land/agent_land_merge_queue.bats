#!/usr/bin/env bats
# agent-land: a GitHub base with a merge queue (a ruleset's merge_queue rule): the merge enqueues the PR
# and waits for the queue to merge it or remove it (`agent-land store pr-merge` and pr-queue-wait, fleet src/land/queue.rs; plan toasty-spindle P4).
# The setup and fixtures are in common.bash beside it.
# shard-seconds: 6 (an estimate, never measured)

load 'common'

# queue_base: the base's ruleset has a merge_queue rule, the head lists its required gate, and the
# queue's reads go on top of common.bash's gh stub, which this wraps: queue.seq, the merge queue reads,
# one JSON pullRequest answer per read (pr-dequeue's read too), popped as read, then {"state":"MERGED"}; a dequeue
# mutation answers ok, or fails with queue.dequeue.err as gh's error; queue.runs, the
# merge_group runs ([] when absent), or queue.runs.err, gh's error for a failed run list read; queue.jobs, a run's failed job names as gh run view -q prints them; queue.jobs.err, gh's errors for failed gh run view reads, one a line, popped as read.
queue_base() {
  echo "${1:-$QUEUE_RULES}" >"$NOTES_FIXTURE/rules.json"
  echo "$GATE_LISTED" >"$NOTES_FIXTURE/checks.cancelled"
  mv "$NOTES_FIXTURE/gh.script" "$NOTES_FIXTURE/gh.main"
  gh_script <<'EOF'
case "$1 $2" in
'api graphql') printf 'gh %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
  case "$*" in *dequeuePullRequest*)
    if [ -s "$NOTES_FIXTURE/queue.dequeue.err" ]; then cat "$NOTES_FIXTURE/queue.dequeue.err" >&2; exit 1; fi
    echo '{"data":{"dequeuePullRequest":{"clientMutationId":null}}}'; exit 0 ;; esac
  q="$NOTES_FIXTURE/queue.seq" r='{"state":"MERGED"}'
  if [ -s "$q" ]; then r=$(head -1 "$q"); sed -i 1d "$q"; fi
  printf '{"data":{"repository":{"pullRequest":%s}}}\n' "$r"; exit 0 ;;
'run list') case "$*" in *merge_group*) printf 'gh %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
  if [ -s "$NOTES_FIXTURE/queue.runs.err" ]; then cat "$NOTES_FIXTURE/queue.runs.err" >&2; exit 1; fi
  cat "$NOTES_FIXTURE/queue.runs" 2>/dev/null || echo '[]'; exit 0 ;; esac ;;
'run view') printf 'gh %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
  e="$NOTES_FIXTURE/queue.jobs.err"
  if [ -s "$e" ]; then head -1 "$e" >&2; sed -i 1d "$e"; exit 1; fi
  cat "$NOTES_FIXTURE/queue.jobs" 2>/dev/null; exit 0 ;;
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

@test "a PR whose auto-merge GitHub cleared with no removal event never entered the queue, and the land says so, reading no merge_group run" {
  queue_base
  printf 'OPEN\n' >"$NOTES_FIXTURE/merged.state"
  cleared='{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":null,"timelineItems":{"nodes":[{"reason":"failed status checks","createdAt":"2020-01-01T00:00:00Z"}]}}'
  printf '%s\n' "$cleared" "$cleared" >"$NOTES_FIXTURE/queue.seq"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial "#42 never entered main's merge queue: GitHub cleared its auto-merge with no removal event and no merge_group run"
  refute_output --partial 'left main'
  run grep -c '^gh run view' "$LOG"
  assert_output 0
}

# ar-10351 (#6146): GitHub never enqueues a CONFLICTING PR, and its auto-merge stays set, so the wait must not sit out
# CHECKS_WAIT_TIMEOUT: it returns on the second read and says to merge the base in, reading no merge_group run.
# ar-10224 (#6095): it exits 3, the conflict exit, after one QUEUE_POLL, never 1, and records the stop as a conflict.
@test "a CONFLICTING PR with auto-merge requested was never enqueued: agent-land exits 3 at once and says merge main in (ar-10351, ar-10224)" {
  queue_base
  printf 'OPEN\n' >"$NOTES_FIXTURE/merged.state"
  conflicting='{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":{"enabledAt":"2026-12-08T00:00:00Z"},"mergeable":"CONFLICTING","timelineItems":{"nodes":[]}}'
  printf '%s\n' "$conflicting" "$conflicting" >"$NOTES_FIXTURE/queue.seq"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_failure 3
  assert_output --partial "#42 never entered main's merge queue: its head conflicts with main (mergeable CONFLICTING), and GitHub never enqueues a conflicting PR, though its auto-merge stays set; merge origin/main in, resolve, push, then re-run agent-land"
  refute_output --partial 'merge failed'
  refute_output --partial 'still in main'
  refute_output --partial 'fix the red'
  run grep -c '^gh run list.*merge_group' "$LOG"
  assert_output 0
  run grep -c '^sleep 30$' "$LOG"
  assert_output 1
  run grep -- '--action land-failed' "$LOG"
  assert_output --partial '--why conflict: #42 never entered'
}

@test "a merge_conflict removal (#5743) says merge origin/main in and re-run, never 'fix the red', reading no merge_group run" {
  queue_base
  printf 'OPEN\n' >"$NOTES_FIXTURE/merged.state"
  conflict='{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":null,"timelineItems":{"nodes":[{"reason":"merge_conflict"}]}}'
  printf '%s\n' "$IN_QUEUE" "$conflict" "$conflict" >"$NOTES_FIXTURE/queue.seq"
  echo '[{"databaseId":9,"headBranch":"gh-readonly-queue/main/pr-42-bbbb","status":"completed","conclusion":"failure"}]' >"$NOTES_FIXTURE/queue.runs"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_failure 3
  assert_output --partial "#42 left main's merge queue unmerged (merge_conflict): its head conflicts with main or an entry ahead of it in the queue, no red to fix; merge origin/main in (once that entry lands), resolve, push, then re-run agent-land"
  refute_output --partial 'fix the red'
  refute_output --partial 'fix-ci'
  refute_line 'landed #42'
  run grep -cE '^gh run (list.*merge_group|view)' "$LOG"
  assert_output 0
}

@test "negative control: a removal event with no reason, or one dated before the enqueue beside a merge_group run, still names the run's failed jobs, never 'never entered'" {
  queue_base
  printf 'OPEN\n' >"$NOTES_FIXTURE/merged.state"
  noreason='{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":null,"timelineItems":{"nodes":[{"reason":null}]}}'
  printf '%s\n' "$noreason" "$noreason" >"$NOTES_FIXTURE/queue.seq"
  echo '[{"databaseId":9,"headBranch":"gh-readonly-queue/main/pr-42-bbbb","conclusion":"failure"}]' >"$NOTES_FIXTURE/queue.runs"
  echo 'fast (unit, 3)' >"$NOTES_FIXTURE/queue.jobs"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial "#42 left main's merge queue unmerged (no reason given; run 9, failed: fast (unit, 3))"
  refute_output --partial 'never entered'
}

@test "negative control: a removal event dated before the enqueue, beside a merge_group run of this enqueue, still names the run's failed jobs" {
  queue_base
  printf 'OPEN\n' >"$NOTES_FIXTURE/merged.state"
  echo '[{"databaseId":9,"headBranch":"gh-readonly-queue/main/pr-42-bbbb","conclusion":"failure"}]' >"$NOTES_FIXTURE/queue.runs"
  echo 'fast (unit, 3)' >"$NOTES_FIXTURE/queue.jobs"
  fake_sleep
  old='{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":null,"timelineItems":{"nodes":[{"reason":"failed status checks","createdAt":"2020-01-01T00:00:00Z"}]}}'
  printf '%s\n' "$old" "$old" >"$NOTES_FIXTURE/queue.seq"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial "#42 left main's merge queue unmerged (no removal event since the enqueue; run 9, failed: fast (unit, 3))"
}

# The #5415 case (2026-12-12 00:08Z): the human emptied main's queue by hand while its merge_group run
# 48902357635 was still queued. The event's and run's times are dropped, since SINCE is this run's clock.
MANUAL='{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":null,"timelineItems":{"nodes":[{"reason":"manual","actor":{"login":"Kblack0610"}}]}}'

@test "a manual removal while the merge_group run is still queued (#5415, run 48902357635) reads as removed by hand, never 'fix the red'" {
  queue_base
  printf 'OPEN\n' >"$NOTES_FIXTURE/merged.state"
  printf '%s\n' "$IN_QUEUE" "$MANUAL" "$MANUAL" >"$NOTES_FIXTURE/queue.seq"
  echo '[{"databaseId":48902357635,"headBranch":"gh-readonly-queue/main/pr-42-4ae621094f4e0c1e76c6c2bec4b080841a1d7ef4","status":"queued","conclusion":""}]' >"$NOTES_FIXTURE/queue.runs"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial "#42 was removed from main's merge queue by hand (manual, by Kblack0610; run 48902357635 still queued): no red to fix"
  refute_output --partial 'fix the red'
  refute_output --partial 'left main'
  refute_line 'landed #42'
  run grep -c '^gh run view 48902357635 ' "$LOG"
  assert_output 1
}

@test "a manual removal whose run was cancelled with the entry, no job of it failed, reads as removed by hand" {
  queue_base
  printf 'OPEN\n' >"$NOTES_FIXTURE/merged.state"
  printf '%s\n' "$MANUAL" "$MANUAL" >"$NOTES_FIXTURE/queue.seq"
  echo '[{"databaseId":9,"headBranch":"gh-readonly-queue/main/pr-42-bbbb","status":"completed","conclusion":"cancelled"}]' >"$NOTES_FIXTURE/queue.runs"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial "#42 was removed from main's merge queue by hand (manual, by Kblack0610; run 9 ended cancelled): no red to fix"
  refute_output --partial 'fix the red'
}

@test "negative control: a manual removal of a run that already ended failure is still that red, naming its failed jobs" {
  queue_base
  printf 'OPEN\n' >"$NOTES_FIXTURE/merged.state"
  printf '%s\n' "$MANUAL" "$MANUAL" >"$NOTES_FIXTURE/queue.seq"
  echo '[{"databaseId":9,"headBranch":"gh-readonly-queue/main/pr-42-bbbb","status":"completed","conclusion":"failure"}]' >"$NOTES_FIXTURE/queue.runs"
  echo 'fast (unit, 3)' >"$NOTES_FIXTURE/queue.jobs"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial "#42 left main's merge queue unmerged (manual; run 9, failed: fast (unit, 3)): fix the red on the PR (fix-ci), push, then re-run"
  refute_output --partial 'by hand'
}

@test "negative control: a manual removal while the run is in progress with a job already failed is that red, naming the job" {
  queue_base
  printf 'OPEN\n' >"$NOTES_FIXTURE/merged.state"
  printf '%s\n' "$MANUAL" "$MANUAL" >"$NOTES_FIXTURE/queue.seq"
  echo '[{"databaseId":9,"headBranch":"gh-readonly-queue/main/pr-42-bbbb","status":"in_progress","conclusion":""}]' >"$NOTES_FIXTURE/queue.runs"
  echo 'fast (unit, 3)' >"$NOTES_FIXTURE/queue.jobs"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial "#42 left main's merge queue unmerged (manual; run 9, failed: fast (unit, 3)): fix the red on the PR (fix-ci), push, then re-run"
  refute_output --partial 'by hand'
}

@test "a manual removal whose jobs read is lost to the network reads them again, then reads as removed by hand" {
  queue_base
  printf 'OPEN\n' >"$NOTES_FIXTURE/merged.state"
  printf '%s\n' "$MANUAL" "$MANUAL" "$MANUAL" >"$NOTES_FIXTURE/queue.seq"
  echo '[{"databaseId":9,"headBranch":"gh-readonly-queue/main/pr-42-bbbb","status":"queued","conclusion":""}]' >"$NOTES_FIXTURE/queue.runs"
  echo 'HTTP 502: Bad Gateway (https://api.github.com/repos/o/r/actions/runs/9)' >"$NOTES_FIXTURE/queue.jobs.err"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial "#42 was removed from main's merge queue by hand (manual, by Kblack0610; run 9 still queued): no red to fix"
  refute_output --partial 'fix the red'
  run grep -c '^gh run view 9 ' "$LOG"
  assert_output 2
}

@test "a manual removal whose jobs read fails (not the network's) says the read failed, never 'fix the red' or 'by hand'" {
  queue_base
  printf 'OPEN\n' >"$NOTES_FIXTURE/merged.state"
  printf '%s\n' "$MANUAL" "$MANUAL" >"$NOTES_FIXTURE/queue.seq"
  echo '[{"databaseId":9,"headBranch":"gh-readonly-queue/main/pr-42-bbbb","status":"queued","conclusion":""}]' >"$NOTES_FIXTURE/queue.runs"
  echo 'HTTP 403: Resource not accessible by integration' >"$NOTES_FIXTURE/queue.jobs.err"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial "could not be read (run 9's jobs: HTTP 403: Resource not accessible by integration)"
  refute_output --partial 'fix the red on the PR'
  refute_output --partial 'by hand'
}

@test "a date with neither -d nor -r (BSD or worse) still enqueues: SINCE needs no date, so an old removal event is not this entry's (ar-9118)" {
  queue_base
  # A date that understands neither -d nor -r: the enqueue time no longer comes from date.
  cat >"$SANDBOX/bin/date" <<'EOF'
#!/bin/sh
# Rejects -d and -r; anything else passes to the real date.
case "$*" in
  *-d*|*-r*) printf 'date: illegal option\n' >&2; exit 1 ;;
esac
/bin/date "$@"
EOF
  chmod +x "$SANDBOX/bin/date"
  printf 'OPEN\n' >"$NOTES_FIXTURE/merged.state"
  cleared='{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":null,"timelineItems":{"nodes":[{"reason":"failed status checks","createdAt":"2020-01-01T00:00:00Z"}]}}'
  printf '%s\n' "$cleared" "$cleared" >"$NOTES_FIXTURE/queue.seq"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial "#42 never entered main's merge queue: GitHub cleared its auto-merge with no removal event and no merge_group run"
  refute_output --partial 'failed status checks'
  run grep '^gh pr merge' "$LOG"
  assert_output 'gh pr merge 42 --squash --auto --match-head-commit 0123456789abcdef'
}

@test "a failed merge_group run list read with no removal event never says 'never entered': it names the failed read, reading no run" {
  queue_base
  printf 'OPEN\n' >"$NOTES_FIXTURE/merged.state"
  cleared='{"state":"OPEN","isInMergeQueue":false,"autoMergeRequest":null,"timelineItems":{"nodes":[]}}'
  printf '%s\n' "$cleared" "$cleared" >"$NOTES_FIXTURE/queue.seq"
  echo 'HTTP 403: API rate limit exceeded' >"$NOTES_FIXTURE/queue.runs.err"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial "#42 is out of main's merge queue unmerged (no removal event since the enqueue), and its merge_group runs could not be read (HTTP 403: API rate limit exceeded)"
  refute_output --partial 'never entered'
  run grep -c '^gh run view' "$LOG"
  assert_output 0
}

@test "a failed merge_group run list read beside a removal event keeps the removal reason" {
  queue_base
  printf 'OPEN\n' >"$NOTES_FIXTURE/merged.state"
  printf '%s\n' "$REMOVED" "$REMOVED" >"$NOTES_FIXTURE/queue.seq"
  echo 'HTTP 403: API rate limit exceeded' >"$NOTES_FIXTURE/queue.runs.err"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial "#42 is out of main's merge queue unmerged (failed status checks), and its merge_group runs could not be read (HTTP 403: API rate limit exceeded)"
  refute_output --partial 'never entered'
}

@test "negative control: a merge_group run list read lost to the network is read again, never reported; the land waits on to MERGED" {
  queue_base
  printf '%s\n' "$REMOVED" "$REMOVED" >"$NOTES_FIXTURE/queue.seq"
  echo 'HTTP 502: Bad Gateway' >"$NOTES_FIXTURE/queue.runs.err"
  fake_sleep
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'merge: #42 MERGED at 01234567'
  refute_output --partial 'could not be read'
  run grep -c '^gh run list.*merge_group' "$LOG"
  assert_output 1
}

QUEUED_READ='{"id":"PR_kw42","isInMergeQueue":true}'

@test "a queued PR whose head conflicts with its moved base leaves the merge queue before exit 3, so the lander's push of the resolution is not refused (GH006, ar-9376)" {
  queue_base
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  : >"$NOTES_FIXTURE/tree.conflicts"
  printf '%s\n' "$QUEUED_READ" >"$NOTES_FIXTURE/queue.seq"
  run "$LAND" 42 --item ship
  assert_failure 3
  assert_line "fetch: took #42 out of main's merge queue, since GitHub refuses a push to a queued PR's head; the landing enqueues it again once its checks pass"
  assert_output --partial 'behind origin/main by 1 and merging it conflicts'
  run grep -c '^gh api graphql -f id=PR_kw42 .*dequeuePullRequest' "$LOG"
  assert_output 1
  run grep -c '^git merge -q\|^git push\|pr merge' "$LOG"
  assert_output 0
}

@test "a queued PR behind its base with no conflict is neither dequeued nor merged up: the queue tests the merged tree, and it lands through the queue (toasty-spindle P5)" {
  queue_base
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "fetch: origin/main moved on by 1; main's merge queue tests the head merged with it, so no merge-up"
  assert_line 'landed #42'
  run grep -c 'dequeuePullRequest\|^git merge -q\|^git push -q' "$LOG"
  assert_output 0
  run grep '^gh pr merge' "$LOG"
  assert_output 'gh pr merge 42 --squash --auto --match-head-commit 0123456789abcdef'
}

@test "a conflicting queued PR whose dequeue fails still exits 3 before any merge, naming the hand dequeue with the PR's node id" {
  queue_base
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  : >"$NOTES_FIXTURE/tree.conflicts"
  printf '%s\n' "$QUEUED_READ" "$QUEUED_READ" >"$NOTES_FIXTURE/queue.seq"
  echo 'HTTP 403: Resource not accessible by integration' >"$NOTES_FIXTURE/queue.dequeue.err"
  run "$LAND" 42 --item ship
  assert_failure 3
  assert_output --partial "dequeuePullRequest(input: {id: \"PR_kw42\"})"
  assert_output --partial "#42 is in main's merge queue, which refuses a push to its head, and the dequeue failed"
  assert_output --partial 'behind origin/main by 1 and merging it conflicts'
  run grep -c '^git merge -q\|^git push\|pr merge' "$LOG"
  assert_output 0
}

@test "negative control: a PR not in the merge queue is never dequeued; its conflict exits 3 as before" {
  queue_base
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  : >"$NOTES_FIXTURE/tree.conflicts"
  printf '%s\n' '{"id":"PR_kw42","isInMergeQueue":false}' >"$NOTES_FIXTURE/queue.seq"
  run "$LAND" 42 --item ship
  assert_failure 3
  assert_output --partial 'behind origin/main by 1 and merging it conflicts'
  refute_output --partial 'took #42 out'
  run grep -c 'dequeuePullRequest' "$LOG"
  assert_output 0
}

@test "negative control: a dequeue that fails because the queue let the PR go since the read is no failure; the conflict exits 3 as before" {
  queue_base
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  : >"$NOTES_FIXTURE/tree.conflicts"
  printf '%s\n' "$QUEUED_READ" '{"id":"PR_kw42","state":"OPEN","isInMergeQueue":false}' >"$NOTES_FIXTURE/queue.seq"
  echo 'GraphQL: Pull request is not in the merge queue' >"$NOTES_FIXTURE/queue.dequeue.err"
  run "$LAND" 42 --item ship
  assert_failure 3
  assert_line "fetch: #42 left main's merge queue on its own before the dequeue"
  assert_output --partial 'behind origin/main by 1 and merging it conflicts'
  refute_output --partial 'dequeue failed'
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

# ar-9179: a queue wait that timed out with the PR still queued is the queue's stall, not the PR's: the
# item carries the head and base tip it saw, so fleet-dispatch own_parked_pr counts no land try for it.
@test "a queue wait that times out stamps the item queue_stall with its head, base, base tip and time; no tip read stamps nothing" {
  source_untraced "$REPO_ROOT/.local/src/agent-land/agent-land"
  printf 'abcabcabcabcabca\n' >"$NOTES_FIXTURE/remote.tip"
  land_store queue-stall-stamp --item ship --base main --busy 75 --tries 1 -- 0123456789abcdef
  run jq -r .queue_stall < <(agent-queue show ship --json)
  assert_output --regexp '^0123456789abcdef main abcabcabcabcabca [0-9]{10}$'
  # NEGATIVE CONTROL: a tip read that fails stamps nothing, so the try counts as before
  agent-queue set ship queue_stall= >/dev/null
  touch "$NOTES_FIXTURE/remote.fail"
  land_store queue-stall-stamp --item ship --base main --busy 75 --tries 1 -- 0123456789abcdef
  assert_equal "$(agent-queue show ship --json | jq -r '.queue_stall // ""')" ''
}

# ar-9819: a checkout reaped under a running landing. A bash started in a deleted cwd prints its "shell-init: ...
# getcwd" warning. The gh stub is bash, as the fleet's gh wrapper is, and its `bash -c :` after the error is the
# wrapper's helpers, whose warnings came after gh's own error, so lastline named the warning (#5627's landing);
# the rm on PATH is a script, as Claude's rm-guard is, whose warning after a good read reached jq.
# reaped_run CMD...: CMD (pr_op, or queue_wait) run from a cwd deleted under it, with no -R (a landing with no
# --repo and no pr: on its item), in a subshell: the libs stay out of the test shell, whose bats-support fail
# the entry's would replace.
reaped_run() (
  mkdir -p "$BATS_TEST_TMPDIR/guard" && printf '#!/usr/bin/env bash\nexec /usr/bin/env -i PATH=/usr/bin:/bin rm "$@"\n' >"$BATS_TEST_TMPDIR/guard/rm"
  chmod +x "$BATS_TEST_TMPDIR/guard/rm" && PATH="$BATS_TEST_TMPDIR/guard:$PATH"
  source_untraced "$REPO_ROOT/.local/src/agent-land/agent-land"
  . "$REPO_ROOT/.local/lib/scratch.sh"
  pr=42 pr_ref=o/r#42 repo='' base=main R=() CHECKS_WAIT_TIMEOUT=${WAIT_S:-60} QUEUE_POLL=${POLL_S:-0} LAND_T0=$SECONDS SCRATCH=$BATS_TEST_TMPDIR
  mkdir "$BATS_TEST_TMPDIR/wt" && cd "$BATS_TEST_TMPDIR/wt" && rmdir "$BATS_TEST_TMPDIR/wt" || exit 9
  "$@" 3>/dev/null
)

# queue_wait HEAD SINCE: the store's queue wait with the landing's PR, as the merge runs it, given --handoff when HANDOFF is set; its progress (stdout) dropped.
queue_wait() { land_store pr-queue-wait --pr "$pr" --pr-ref "$pr_ref" --repo '' --base "$base" --wait "$CHECKS_WAIT_TIMEOUT" --poll "$QUEUE_POLL" --busy 75 --tries 1 ${HANDOFF:+--handoff} -- "$@" >/dev/null; }

@test "a queue read from a reaped worktree reads gh's own error: a network error is read again, a good read and the checks wait parse, any other error names gh's own, never the getcwd warning" {
  gh_script <<'STUB'
n=$(cat "$NOTES_FIXTURE/reads" 2>/dev/null || echo 0); echo $((n + 1)) >"$NOTES_FIXTURE/reads"
printf '%s %s %s\n' "${GH_REPO:-none}" "$1" "$2" >>"$NOTES_FIXTURE/gh_repo"
if [ "$n" = 0 ]; then cat "$NOTES_FIXTURE/read.err" >&2; bash -c :; exit 1; fi
case "$1 $2" in 'pr checks') echo 'gate	pass	1m	https://x'; bash -c :; exit 0 ;; esac
echo '{"data":{"repository":{"pullRequest":{"state":"MERGED"}}}}'
STUB
  echo 'Post "https://api.github.com/graphql": read tcp 10.0.0.2:4242->140.82.112.6:443: read: connection reset by peer' >"$NOTES_FIXTURE/read.err"
  # The read count goes first, before any run prints the output: the bug's own message ends in ": No such file
  # or directory", which tests/fail-before.sh reads as a missing file, so the check on base must fail on the count.
  reaped_run queue_wait 0123456789abcdef 2026-12-15T00:00:00Z >"$BATS_TEST_TMPDIR/out" 2>&1 || echo "exit $?" >>"$BATS_TEST_TMPDIR/out"
  assert_equal "$(cat "$NOTES_FIXTURE/reads")" 2
  run cat "$BATS_TEST_TMPDIR/out"
  refute_output --partial 'exit '
  refute_output --partial getcwd
  # with no -R the repo comes from the PR's URL, since / has no checkout for gh to read it from
  run cat "$NOTES_FIXTURE/gh_repo"
  assert_output $'o/r api graphql\no/r api graphql'
  # the checks wait runs gh through timeout, past gh(): it too reads from /
  echo 1 >"$NOTES_FIXTURE/reads"
  run reaped_run pr_op pr-checks-watch 60 60
  assert_success
  assert_output $'gate\tpass\t1m\thttps://x'
  # NEGATIVE CONTROL: an error that is not the network's still fails the wait, and names gh's own error.
  rm "$NOTES_FIXTURE/reads"
  echo 'HTTP 401: Bad credentials (https://api.github.com/graphql)' >"$NOTES_FIXTURE/read.err"
  run reaped_run queue_wait 0123456789abcdef 2026-12-15T00:00:00Z
  assert_failure 1
  assert_output "reading #42's merge queue entry: HTTP 401: Bad credentials (https://api.github.com/graphql)"
}

# ar-10568: a `gh api graphql` read is no read to the gh wrapper, so its rate-limit wait never covered the queue
# read, and #6320 and #6339 failed their landings on a secondary limit while still queued (2026-12-18).
@test "a queue read GitHub answers with a GraphQL rate limit waits and reads again: the next read's MERGED returns 0 (ar-10568)" {
  gh_script <<'STUB'
n=$(cat "$NOTES_FIXTURE/reads" 2>/dev/null || echo 0); echo $((n + 1)) >"$NOTES_FIXTURE/reads"
if [ "$n" = 0 ]; then
  echo '{"data":null,"errors":[{"type":"RATE_LIMITED","message":"API rate limit already exceeded for user ID 4242."}]}'
  echo 'GraphQL: API rate limit already exceeded for user ID 4242.' >&2; exit 1
fi
echo '{"data":{"repository":{"pullRequest":{"state":"MERGED"}}}}'
STUB
  run reaped_run queue_wait 0123456789abcdef 2026-12-15T00:00:00Z
  assert_success
  assert_equal "$(cat "$NOTES_FIXTURE/reads")" 2
  # A wait whose last read is still rate limited at the deadline says so, never "still in the merge queue", and stamps no
  # queue stall: the PR's state is unread (code-review finding).
  gh_script <<'STUB'
echo 'GraphQL: API rate limit already exceeded for user ID 4242.' >&2; exit 1
STUB
  WAIT_S=1 run reaped_run queue_wait 0123456789abcdef 2026-12-15T00:00:00Z
  assert_failure 1
  assert_output "GitHub rate limited #42's last merge queue read, 1s into the wait, so its state is unread: re-run agent-land to wait again, or read its merge_group run"
}

# ar-10109: #5930 (ar-9054) failed its merge_group run on two pod-killed shards during a validate pass while
# ar-9054 sat in waiting/ on an unrelated ask; nobody re-landed it for 24h until pr-blocked. Such an author now
# waits queued/ on an ask: hold (ar-10131), which dispatch starts nothing on, so it is the same case.
@test "a validate pass whose merge_group run goes red with the author item held on an ask queues a land-step item to re-land the PR (ar-10109, ar-10131)" {
  queue_base
  printf 'OPEN\n' >"$NOTES_FIXTURE/merged.state"
  printf '.local/lib/judge.sh\n' >"$NOTES_FIXTURE/files"
  item crit
  fm crit 'sessions: s-author' 'validate: validate-crit-01234567'
  id=$(agent-ask post --project dotfiles --task crit 'an unrelated question?')
  agent-queue set crit "tags=ask:$id" >/dev/null
  agent-queue move crit queued >/dev/null
  case "$(agent-queue show crit --json | jq -r '.hold // "" | tostring')" in "ask:$id"*) ;; *) fail "the ask: tag holds nothing" ;; esac
  vitem validate-crit-01234567 crit 'sessions: s-validator'
  printf '%s\n' "$IN_QUEUE" "$REMOVED" "$REMOVED" >"$NOTES_FIXTURE/queue.seq"
  echo '[{"databaseId":9,"headBranch":"gh-readonly-queue/main/pr-42-bbbb","conclusion":"failure"}]' >"$NOTES_FIXTURE/queue.runs"
  echo 'fast (unit, 3)' >"$NOTES_FIXTURE/queue.jobs"
  fake_sleep
  CLAUDE_CODE_SESSION_ID=s-validator AGENT_QUEUE_ITEM=validate-crit-01234567 run "$LAND" 42 --item crit --verdict pass --note 'read the diff'
  assert_failure 1
  assert_line 'validate: posted review pass on 01234567 for validate-crit-01234567'
  assert_line 'validate: crit is held on an ask, so queued land-crit-01234567 to re-land o/r#42'
  assert_output --partial '#42 left main'"'"'s merge queue unmerged (failed status checks; run 9, failed: fast (unit, 3))'
  # The author item stays held on its unrelated ask, and land-crit-01234567 owns o/r#42 as a land step.
  assert_equal "$(agent-queue show crit --json | jq -r .state)" queued
  run agent-queue show land-crit-01234567 --json
  assert_success
  assert_equal "$(jq -r '[.state, .priority, .from] | join("|")' <<<"$output")" 'queued|high|auto:validate'
  run agent-queue owner-check --self crit --land-steps --pr o/r#42
  assert_failure 3
  assert_output --regexp $'^o/r#42\tland-crit-01234567\tqueued\t'
  # A queue run that reads merged while the PR still reads OPEN fails after the store's pr-merge and goes through the same
  # handoff; land-crit-01234567 already exists, so it is not duplicated.
  echo "$GATE_LISTED" >"$NOTES_FIXTURE/checks.cancelled"
  printf '%s\n' "$IN_QUEUE" >"$NOTES_FIXTURE/queue.seq"
  CLAUDE_CODE_SESSION_ID=s-validator AGENT_QUEUE_ITEM=validate-crit-01234567 run "$LAND" 42 --item crit --verdict pass --note 'read the diff'
  assert_failure 1
  assert_output --partial '#42 reads OPEN, not MERGED'
  assert_line 'validate: land-crit-01234567 already exists, so no second re-land item was queued for o/r#42'
  # NEGATIVE CONTROL: when the author item is in review/ (not held on an ask), fleet-dispatch reap owns it once
  # the validate item closes, so no separate land-step item is queued.
  agent-queue drop land-crit-01234567 --why test >/dev/null
  agent-queue move crit review >/dev/null
  echo "$GATE_LISTED" >"$NOTES_FIXTURE/checks.cancelled"
  printf '%s\n' "$IN_QUEUE" "$REMOVED" "$REMOVED" >"$NOTES_FIXTURE/queue.seq"
  CLAUDE_CODE_SESSION_ID=s-validator AGENT_QUEUE_ITEM=validate-crit-01234567 run "$LAND" 42 --item crit --verdict pass --note 'read the diff'
  assert_failure 1
  refute_output --partial 'queued land-crit-01234567'
  run agent-queue show land-crit-01234567 --json
  assert_equal "$(jq -r .state <<<"$output")" done
  # NEGATIVE CONTROL: a PR closed while in the merge queue queues no re-land item even when the author is held on an ask.
  agent-queue move crit queued >/dev/null
  echo "$GATE_LISTED" >"$NOTES_FIXTURE/checks.cancelled"
  printf '%s\n' '{"state":"CLOSED"}' >"$NOTES_FIXTURE/queue.seq"
  CLAUDE_CODE_SESSION_ID=s-validator AGENT_QUEUE_ITEM=validate-crit-01234567 run "$LAND" 42 --item crit --verdict pass --note 'read the diff'
  assert_failure 1
  assert_output --partial '#42 was closed while in main'"'"'s merge queue'
  refute_output --partial 'queued land-crit-01234567'
}

# --- the queue wait's handoff (ar-11357): #6812's landing failed twice at the 3600 s cap, its session holding the item ---

# queued_reads N: the next N reads of the merge queue find the PR queued, and the one after them MERGED.
queued_reads() { local i; for ((i = 0; i < $1; i++)); do echo "$IN_QUEUE"; done >"$NOTES_FIXTURE/queue.seq"; }

@test "pr-queue-wait exits 6 on a PR still queued past its --handoff, as the checks wait hands off, and 1 at its cap with no --handoff (ar-11357)" {
  queue_base
  clock_sleep
  queued_reads 9
  HANDOFF=1 WAIT_S=60 POLL_S=30 run reaped_run queue_wait 0123456789abcdef 2026-12-15T00:00:00Z
  assert_failure 6
  # assert_line: the stand-in sleep is a sh script, which warns of the deleted cwd (reaped_run) before the verdict.
  assert_line "#42 is not merged by main's queue after 60s, past the handoff"
  # NEGATIVE CONTROL: the same wait with no --handoff runs to its cap and fails there.
  echo 0 >"$NOTES_FIXTURE/clock"
  WAIT_S=120 POLL_S=30 run reaped_run queue_wait 0123456789abcdef 2026-12-15T00:00:00Z
  assert_failure 1
  assert_output --partial "still in main's merge queue"
}

@test "a dispatched landing whose merge queue wait passes HANDOFF_AFTER hands its item off awaiting the PR, leaves the PR queued and exits 6 (ar-11357)" {
  queue_base
  item ship
  handoff_stub 0
  clock_sleep
  queued_reads 9
  AGENT_QUEUE_ITEM=ship AGENT_LAND_HANDOFF_AFTER=60 run "$LAND" 42 --item ship
  assert_failure 6
  assert_output --partial 'ship: handed off (1 of 2) to wait on o/r#42 in review'
  assert_output --partial 'is handed off, end this session now (/wind-down, not auto)'
  refute_line 'landed #42'
  run grep -c -- '--await o/r#42' "$SANDBOX/handoff.log"
  assert_output 1
  run cat "$HOME/.agent/handoffs/ship-land-o-r-42.md"
  assert_output --partial 'agent-land 42 --item ship'
  run grep '^gh pr merge' "$LOG"
  assert_output 'gh pr merge 42 --squash --auto --match-head-commit 0123456789abcdef'
  run grep -c dequeuePullRequest "$LOG"
  assert_output 0
  # No stall stamp: it would keep the item parked until the base moves (queue_stall_held).
  assert_equal "$(agent-queue show ship --json | jq -r '.queue_stall // ""')" ''
  # Reap reads this and starts no lander on the queued PR (headless_land).
  assert_equal "$(agent-queue show ship --json | jq -r '.merge_queued // ""')" 0123456789abcdef
}

@test "a queue wait whose handoff is refused is asked once and waits on to the same cap, never enqueuing the PR again (ar-11357)" {
  queue_base
  item ship
  handoff_stub 2
  clock_sleep
  queued_reads 4
  AGENT_QUEUE_ITEM=ship AGENT_LAND_HANDOFF_AFTER=60 run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'wait: not handed off (agent-queue: ship has handed off 2 times'
  assert_line 'landed #42'
  run grep -c . "$SANDBOX/handoff.log"
  assert_output 1
  run grep -c '^gh pr merge' "$LOG"
  assert_output 1
}

@test "a refused handoff's queue wait still fails at CHECKS_WAIT_TIMEOUT counted from the enqueue (ar-11357)" {
  queue_base
  item ship
  handoff_stub 2
  clock_sleep
  queued_reads 20
  AGENT_QUEUE_ITEM=ship AGENT_LAND_HANDOFF_AFTER=60 AGENT_LAND_CHECKS_WAIT_TIMEOUT=120 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial "still in main's merge queue"
  assert_equal "$(cat "$NOTES_FIXTURE/clock")" 120
  run grep -c '^gh pr merge' "$LOG"
  assert_output 1
}

@test "a hand session's queue wait runs past HANDOFF_AFTER with no handoff (ar-11357)" {
  queue_base
  item ship
  handoff_stub 0
  clock_sleep
  queued_reads 4
  AGENT_LAND_HANDOFF_AFTER=60 run "$LAND" 42 --item ship
  assert_success
  assert_line 'landed #42'
  [ ! -e "$SANDBOX/handoff.log" ]
}

# partial: is stamped only after the merge, so reap would close an item handed off here as landed in full.
@test "a dispatched --partial landing's queue wait runs past HANDOFF_AFTER with no handoff (ar-11357)" {
  queue_base
  item ship
  handoff_stub 0
  clock_sleep
  queued_reads 4
  AGENT_QUEUE_ITEM=ship AGENT_LAND_HANDOFF_AFTER=60 run "$LAND" 42 --item ship --partial
  assert_success
  assert_equal "$(agent-queue show ship --json | jq -r '.partial // ""')" yes
  [ ! -e "$SANDBOX/handoff.log" ]
}

# Reap gives a partial item's final landing to a new session, so a handoff here would cost one just to record the merge.
@test "the final landing of a partial: yes item waits out its queue wait with no handoff (ar-11357)" {
  queue_base
  item ship
  agent-queue set ship partial=yes
  handoff_stub 0
  clock_sleep
  queued_reads 4
  AGENT_QUEUE_ITEM=ship AGENT_LAND_HANDOFF_AFTER=60 run "$LAND" 42 --item ship
  assert_success
  assert_line 'landed #42'
  [ ! -e "$SANDBOX/handoff.log" ]
}
