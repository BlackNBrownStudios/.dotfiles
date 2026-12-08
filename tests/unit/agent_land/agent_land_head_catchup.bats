#!/usr/bin/env bats
# agent-land: the head and catch-up steps: the PR head check, a base that moves on (merge-up, strictness, the picker, turn-taking with another landing in flight), --admin and --merge-commit.
# gh, git and notes are stubbed; every call lands in calls.log in order. The setup and fixtures are in common.bash beside it.
# shard-seconds: 62 (split from the old agent_land.bats and agent_land_part2.bats, pro rata to their measured seconds)

load 'common'

@test "run from a checkout that is not the PR's head: stops before the body or anything else, names the PR's worktree" {
  printf 'aaaaaaaabbbbbbbb\n' >"$NOTES_FIXTURE/head.oid"
  printf 'pr-42\n' >"$NOTES_FIXTURE/head.ref"
  printf '%s\n' 'worktree /srv/main' 'HEAD 0123456789abcdef' 'branch refs/heads/main' '' \
    'worktree /srv/wt/r-pr-42' 'HEAD aaaaaaaabbbbbbbb' 'branch refs/heads/pr-42' '' \
    'worktree /srv/wt/r-pr-420' 'HEAD cccccccc' 'branch refs/heads/pr-420' >"$NOTES_FIXTURE/worktree.list"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial "head failed: HEAD 01234567 is not the PR's head aaaaaaaa: run from the PR's checkout: /srv/wt/r-pr-42"
  run grep -c -- '--action land-failed' "$LOG"
  assert_output 0
  run grep -c 'git fetch\|pr edit\|pr checks\|pr merge\|^notes' <(not_recorded)
  assert_output 0
}

@test "a worktree list longer than the pipe buffer after the match: still names the PR's worktree, not a silent 141 (ar-6685)" {
  printf 'aaaaaaaabbbbbbbb\n' >"$NOTES_FIXTURE/head.oid"
  printf 'pr-42\n' >"$NOTES_FIXTURE/head.ref"
  {
    printf '%s\n' 'worktree /srv/wt/r-pr-42' 'HEAD aaaaaaaabbbbbbbb' 'branch refs/heads/pr-42' ''
    for i in $(seq 1 4000); do printf '%s\n' "worktree /srv/wt/pad-$i" 'HEAD cccccccc' "branch refs/heads/pad-$i" ''; done
  } >"$NOTES_FIXTURE/worktree.list"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial "run from the PR's checkout: /srv/wt/r-pr-42"
}

@test "head differs in the PR's own checkout (unpushed or unpulled): says push or pull, not run from here" {
  printf 'aaaaaaaabbbbbbbb\n' >"$NOTES_FIXTURE/head.oid"
  printf '%s\n' 'worktree /srv/here' 'HEAD 0123456789abcdef' 'branch refs/heads/pr-42' >"$NOTES_FIXTURE/worktree.list"
  printf '/srv/here\n' >"$NOTES_FIXTURE/toplevel"
  # origin's tip is the PR's head, not HEAD: unpushed, so no wait on the PR
  printf 'aaaaaaaabbbbbbbb\n' >"$NOTES_FIXTURE/remote.tip"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'though this checkout has pr-42: push your commits, or pull the branch'
  refute_output --partial "run from the PR's checkout"
  run grep -c "headRefOid -q" "$LOG"
  assert_output 0
}

@test "a fresh push the PR has not read yet: waits until it reads HEAD, then lands that head" {
  printf 'aaaaaaaabbbbbbbb\n' >"$NOTES_FIXTURE/head.oid"
  printf '0123456789abcdef\n' >"$NOTES_FIXTURE/remote.tip"
  printf '%s\n' aaaaaaaabbbbbbbb 0123456789abcdef >"$NOTES_FIXTURE/head.seq"
  AGENT_LAND_CHECKS_POLL=0 run "$LAND" 42 --item ship
  assert_success
  assert_line 'head: the PR read the pushed head 01234567 after 2 polls'
  assert_line 'landed #42'
  run grep -c '^git ls-remote origin refs/heads/pr-42$' "$LOG"
  assert_output 1
  run grep -c 'pr view 42 --json headRefOid -q .headRefOid' "$LOG"
  assert_output 2
  # The wait comes before the body is touched, and the merge pins the pushed head.
  [ "$(grep -n 'headRefOid -q' "$LOG" | tail -1 | cut -d: -f1)" -lt "$(grep -n 'pr edit' "$LOG" | cut -d: -f1)" ]
  run grep -c 'pr merge 42 --squash --match-head-commit 0123456789abcdef' "$LOG"
  assert_output 1
}

@test "a fresh push the PR never reads within the bound: stops at head, nothing edited or merged" {
  printf 'aaaaaaaabbbbbbbb\n' >"$NOTES_FIXTURE/head.oid"
  printf '0123456789abcdef\n' >"$NOTES_FIXTURE/remote.tip"
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=3 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial "head failed: HEAD 01234567 is origin's pr-42, but the PR still reads aaaaaaaa after 3 polls"
  run grep -c 'pr view 42 --json headRefOid -q .headRefOid' "$LOG"
  assert_output 3
  run grep -c 'pr edit\|pr checks\|pr merge\|^notes' <(not_recorded)
  assert_output 0
}

@test "a fresh push and gh cannot read the PR: names the gh error, not an empty head" {
  printf 'aaaaaaaabbbbbbbb\n' >"$NOTES_FIXTURE/head.oid"
  printf '0123456789abcdef\n' >"$NOTES_FIXTURE/remote.tip"
  touch "$NOTES_FIXTURE/head.fail"
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=2 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'but the PR still reads nothing (gh: gh: API rate limit exceeded (HTTP 403)) after 2 polls'
}

@test "head differs and ls-remote fails: the old diagnostics run, no wait and no silent exit" {
  printf 'aaaaaaaabbbbbbbb\n' >"$NOTES_FIXTURE/head.oid"
  touch "$NOTES_FIXTURE/remote.fail"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial "no checkout of pr-42 is listed"
  run grep -c "headRefOid -q" "$LOG"
  assert_output 0
}

@test "head differs and the PR's head is on a fork: points at gh pr checkout, never at a same-named local branch" {
  printf 'aaaaaaaabbbbbbbb\n' >"$NOTES_FIXTURE/head.oid"
  printf 'true\n' >"$NOTES_FIXTURE/head.cross"
  printf 'main\n' >"$NOTES_FIXTURE/head.ref"
  printf '%s\n' 'worktree /srv/main' 'HEAD 0123456789abcdef' 'branch refs/heads/main' >"$NOTES_FIXTURE/worktree.list"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'on a fork: gh pr checkout 42'
  refute_output --partial '/srv/main'
}

@test "head differs and no worktree has the PR's branch: says so instead of naming a path" {
  printf 'aaaaaaaabbbbbbbb\n' >"$NOTES_FIXTURE/head.oid"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial "no checkout of pr-42 is listed"
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "an already MERGED PR is recorded from a checkout whose HEAD has its head: the head check is skipped" {
  printf 'MERGED\n' >"$NOTES_FIXTURE/state"
  printf 'aaaaaaaabbbbbbbb\n' >"$NOTES_FIXTURE/head.oid"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'landed #42'
}

@test "behind main before the checks: merged in and pushed, then the gate runs on that head" {
  printf '2\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'fetch: merged origin/main (2 behind) into the head and pushed it'
  assert_line 'landed #42'
  [ "$(grep -n '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG" | cut -d: -f1)" -lt "$(grep -n 'pr checks' "$LOG" | head -1 | cut -d: -f1)" ]
}

@test "no strict checks, behind main before the checks and none of it can affect a test the head's run picks: no catch-up head is pushed, the head's own run is the gate (ar-6492)" {
  pick_fixture
  printf '2\n0\n' >"$NOTES_FIXTURE/behind.seq"
  printf '%s\n' unit/b.bats >"$PICKDIR/theirs.unit"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "fetch: origin/main moved on by 2 and none of it can affect a test the head's own run picks; pushing no catch-up head (no strict checks on main)"
  assert_line 'landed #42'
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 0
  run grep -c 'pr checks 42 --watch' "$LOG"
  assert_output 1
}

# no_merge_up: the head landed with no merge of the base and no push (dotfiles#3778 pushed three, ar-7348)
no_merge_up() {
  assert_success
  assert_line 'landed #42'
  refute_output --partial 'merging it up and re-checking'
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$\|^git merge -q --no-edit origin/main$' "$LOG"
  assert_output 0
}

# A cancelled check (a ci-front label moved the pool run to a hosted one) and the newer run of its workflow, queued on the head
SUPERSEDED='[{"name":"Checks","bucket":"cancel","workflow":"Checks","event":"pull_request","completedAt":"2026-11-27T18:00:00Z","link":"https://github.com/o/r/actions/runs/1/job/2"}]'
QUEUED_RUN='[{"databaseId":3,"status":"queued","conclusion":"","workflowName":"Checks","event":"pull_request","createdAt":"2026-11-27T18:01:00Z","startedAt":""}]'

@test "re-run after a checks timeout with the head's run pending, behind main by a clean move moved_misses_pick clears: no merge-up, no push, the green head lands behind it (ar-7348)" {
  pick_fixture
  printf '%s\n' unit/b.bats >"$PICKDIR/theirs.unit"
  echo live >"$NOTES_FIXTURE/checks.live"
  touch "$NOTES_FIXTURE/base.ahead" "$NOTES_FIXTURE/head.single"
  : >"$NOTES_FIXTURE/behind.seq"
  printf '2\n' >"$NOTES_FIXTURE/behind"
  run "$LAND" 42 --item ship
  assert_line "fetch: the head's own checks are pending or green; waiting on them before any merge of origin/main"
  assert_line "fetch: origin/main moved on by 2 and none of it can affect a test the head's own run picked; landing that green head behind it (no strict checks on main)"
  no_merge_up
}

@test "behind main before the checks with a cancelled check whose newer run is queued on the head: that run is waited on, nothing pushed, and the green head lands behind a move that picks its tests (ar-7348)" {
  touch "$NOTES_FIXTURE/base.ahead" "$NOTES_FIXTURE/head.single"
  echo stale >"$NOTES_FIXTURE/checks.live"
  echo "$SUPERSEDED" >"$NOTES_FIXTURE/checks.stale"
  echo "$QUEUED_RUN" >"$NOTES_FIXTURE/runs.open"
  printf '2\n' >"$NOTES_FIXTURE/behind"
  run "$LAND" 42 --item ship
  assert_line "fetch: the head's own run is still to come (Checks failed or cancelled, and a newer run of its workflow is open on the head); waiting on it before any merge of origin/main"
  assert_line 'fetch: origin/main moved on by 2 during the checks; landing that green head behind it (no strict checks on main)'
  no_merge_up
}

@test "behind main before the checks with no check listed yet but a run open on the head: waited on, nothing pushed (ar-7348)" {
  touch "$NOTES_FIXTURE/base.ahead" "$NOTES_FIXTURE/head.single"
  echo 1 >"$NOTES_FIXTURE/runs.queued"
  printf '2\n' >"$NOTES_FIXTURE/behind"
  run "$LAND" 42 --item ship
  assert_line "fetch: the head's own run is still to come (no check listed yet, but a run is open on the head); waiting on it before any merge of origin/main"
  no_merge_up
}

@test "behind main before the checks with two cancelled checks and a newer run for only one: merged up before the gate, as before (ar-7348)" {
  touch "$NOTES_FIXTURE/base.ahead" "$NOTES_FIXTURE/head.single"
  echo stale >"$NOTES_FIXTURE/checks.live"
  jq -c '. + [.[0] | .name = "gate guard" | .workflow = "gate guard"]' <<<"$SUPERSEDED" >"$NOTES_FIXTURE/checks.stale"
  echo "$QUEUED_RUN" >"$NOTES_FIXTURE/runs.open"
  printf '2\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_success
  refute_line --partial "waiting on it before any merge"
  assert_line 'fetch: merged origin/main (2 behind) into the head and pushed it'
}

@test "behind main before the checks with a cancelled check and no newer run of its workflow on the head: merged up before the gate, as before (ar-7348)" {
  touch "$NOTES_FIXTURE/base.ahead" "$NOTES_FIXTURE/head.single"
  echo stale >"$NOTES_FIXTURE/checks.live"
  echo "$SUPERSEDED" >"$NOTES_FIXTURE/checks.stale"
  printf '2\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_success
  refute_line --partial "waiting on it before any merge"
  assert_line 'fetch: merged origin/main (2 behind) into the head and pushed it'
}

@test "no strict checks, behind main before the checks and none of it can affect a picked test but it changes a file the head changes: merged up before the gate (ar-6492)" {
  pick_fixture
  printf '2\n0\n' >"$NOTES_FIXTURE/behind.seq"
  printf '%s\n' unit/b.bats >"$PICKDIR/theirs.unit"
  printf '%s\n' .local/bin/agent-land >"$NOTES_FIXTURE/base.files"
  printf '%s\n' .local/bin/agent-land >"$NOTES_FIXTURE/head.files"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'fetch: merged origin/main (2 behind) into the head and pushed it'
}

@test "no strict checks, the base misses the pick before and after the checks: nothing is pushed and the green head lands behind it (ar-6492)" {
  pick_fixture
  printf '2\n2\n' >"$NOTES_FIXTURE/behind.seq"
  printf '%s\n' unit/b.bats >"$PICKDIR/theirs.unit"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "fetch: origin/main moved on by 2 and none of it can affect a test the head's own run picked; landing that green head behind it (no strict checks on main)"
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 0
}

@test "no strict checks, behind main before the checks with a red head and none of it can affect a picked test: no merge-up, the red is reported and nothing merged (ar-7175)" {
  pick_fixture
  echo stale >"$NOTES_FIXTURE/checks.live"
  printf '2\n0\n' >"$NOTES_FIXTURE/behind.seq"
  printf '%s\n' unit/b.bats >"$PICKDIR/theirs.unit"
  echo true >"$NOTES_FIXTURE/checks.red"
  printf 'Checks\tfail\t1m\n' >"$NOTES_FIXTURE/checks.seq"
  echo Checks >"$NOTES_FIXTURE/checks.failed"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_line "fetch: origin/main moved on by 2 and none of it can affect a test the head's own run picks; pushing no catch-up head (no strict checks on main)"
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$\|^git merge -q --no-edit origin/main$\|pr merge' "$LOG"
  assert_output 0
}

@test "no strict checks, behind main before the checks with a red head and its new files pick only a broad test: merged up, since the red may be main's and the move its fix (ar-7175)" {
  pick_fixture
  echo stale >"$NOTES_FIXTURE/checks.live"
  echo true >"$NOTES_FIXTURE/checks.red"
  printf '2\n0\n' >"$NOTES_FIXTURE/behind.seq"
  printf '%s\n' unit/smoke.bats >"$PICKDIR/theirs.unit"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'fetch: merged origin/main (2 behind) into the head and pushed it'
}

@test "no strict checks, behind main before the checks with a green head and its new files pick only a broad test: no catch-up head is pushed (ar-7175)" {
  pick_fixture
  printf '2\n0\n' >"$NOTES_FIXTURE/behind.seq"
  printf '%s\n' unit/smoke.bats >"$PICKDIR/theirs.unit"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "fetch: origin/main moved on by 2 and none of it can affect a test the head's own run picks; pushing no catch-up head (no strict checks on main)"
}

@test "no strict checks, behind main before the checks with a red head and its new files pick a test the head's run picks: merged up before the gate, as before (ar-7175)" {
  pick_fixture
  echo stale >"$NOTES_FIXTURE/checks.live"
  echo true >"$NOTES_FIXTURE/checks.red"
  printf '2\n0\n' >"$NOTES_FIXTURE/behind.seq"
  printf '%s\n' unit/a.bats >"$PICKDIR/theirs.unit"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'fetch: merged origin/main (2 behind) into the head and pushed it'
}

@test "a strict base is merged up before the checks, whatever the pick says (ar-6492)" {
  pick_fixture
  printf '2\n0\n' >"$NOTES_FIXTURE/behind.seq"
  printf '%s\n' unit/b.bats >"$PICKDIR/theirs.unit"
  echo '{"required_status_checks":{"strict":true}}' >"$NOTES_FIXTURE/protection.json"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'fetch: merged origin/main (2 behind) into the head and pushed it'
}

@test "no strict checks, behind main before the checks and its new files pick a test the head's run picks: merged up before the gate, as before (ar-6492)" {
  pick_fixture
  printf '2\n0\n' >"$NOTES_FIXTURE/behind.seq"
  printf '%s\n' unit/a.bats >"$PICKDIR/theirs.unit"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'fetch: merged origin/main (2 behind) into the head and pushed it'
}

@test "behind main before the checks, but the head's own run is pending or green: it is waited on first, and the base merged up only after it (ar-5865)" {
  own_lines_move
  echo live >"$NOTES_FIXTURE/checks.live"
  touch "$NOTES_FIXTURE/base.ahead" "$NOTES_FIXTURE/head.single"
  printf '2\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_success
  assert_line "fetch: the head's own checks are pending or green; waiting on them before any merge of origin/main"
  assert_line 'landed #42'
  [ "$(grep -n 'pr checks 42 --watch' "$LOG" | head -1 | cut -d: -f1)" -lt "$(grep -n '^git merge -q --no-edit .*origin/main$' "$LOG" | head -1 | cut -d: -f1)" ]
  second_wait
}

@test "a merged-up head whose run is pending, re-run after a checks timeout: that run is the re-check, so the green head lands behind the moved base (ar-5865)" {
  echo live >"$NOTES_FIXTURE/checks.live"
  touch "$NOTES_FIXTURE/base.ahead"
  printf '3\n' >"$NOTES_FIXTURE/behind"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'fetch: origin/main moved on by 3 during the checks on the merged-up head; landing that green head behind it (no strict checks on main)'
  assert_line 'landed #42'
  run grep -c '^git merge -q --no-edit .*origin/main$' "$LOG"
  assert_output 0
}

@test "behind main before the checks with the head's run pending, but the base conflicts: exit 3 before any wait, as before (ar-5865)" {
  echo live >"$NOTES_FIXTURE/checks.live"
  touch "$NOTES_FIXTURE/base.ahead"
  printf '2\n' >"$NOTES_FIXTURE/behind"
  touch "$NOTES_FIXTURE/tree.conflicts"
  run "$LAND" 42 --item ship
  assert_failure 3
  assert_output --partial 'merging it conflicts'
  run grep -c 'pr checks 42 --watch\|pr merge' "$LOG"
  assert_output 0
}

@test "behind main before the checks with a failed check on the head: merged up before the gate, as with no checks (ar-5865)" {
  echo stale >"$NOTES_FIXTURE/checks.live"
  touch "$NOTES_FIXTURE/base.ahead"
  printf '2\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_success
  refute_line --partial "the head's own checks are pending or green"
  [ "$(grep -n '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG" | cut -d: -f1)" -lt "$(grep -n 'pr checks 42 --watch' "$LOG" | head -1 | cut -d: -f1)" ]
}

@test "behind main before the checks and the merge conflicts: exit 3, no checks, no merge" {
  printf '2\n' >"$NOTES_FIXTURE/behind"
  touch "$NOTES_FIXTURE/merge.conflicts"
  run "$LAND" 42 --item ship
  assert_failure 3
  assert_output --partial 'merging it conflicts'
  run grep -c 'pr checks\|pr merge' "$LOG"
  assert_output 0
}

@test "behind after a green gate, base with no protection or rulesets, a move on the head's own lines: merged in, pushed, and that head lands only once its own checks pass" {
  own_lines_move
  printf '0\n1\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_line 'fetch: merged origin/main (1 behind) into the head and pushed it'
  second_wait
  # one read of each, the policy the checks wait takes (required_unlisted); the catch-up reads none more
  run grep -c '^gh api repos/o/r/rules/branches/main$\|^gh api repos/o/r/branches/main/protection$' "$LOG"
  assert_output 2
  # The merge, then submodule_follow from the pre-merge head (rev-parse's stub answer), then the push.
  local m d p
  m=$(grep -n '^git merge -q --no-edit .*origin/main$' "$LOG" | cut -d: -f1)
  d=$(grep -n '^git -C /nowhere diff --raw -z --no-abbrev --no-renames --diff-filter=M 0123456789abcdef HEAD$' "$LOG" | cut -d: -f1)
  p=$(grep -n '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG" | cut -d: -f1)
  [ "$m" -lt "$d" ] && [ "$d" -lt "$p" ]
  run grep -A1 '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_line --index 1 'git rev-parse HEAD'
  run grep -c 'pr merge 42 --squash --match-head-commit 0123456789abcdef' "$LOG"
  assert_output 1
}

@test "a watch that loses its API connection watches again and merges on green (binks #1531)" {
  printf '%s\n' 'Post "https://api.github.com/graphql": read tcp 10.0.0.1:1->10.0.0.2:443: read: connection reset by peer' green >"$NOTES_FIXTURE/checks.seq"
  AGENT_LAND_CHECKS_POLL=0 run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'checks: lost the connection to the API (1 of 5 retries), reading again'
  run grep -c 'pr checks 42 --watch' "$LOG"
  assert_output 2
  run grep -c 'pr merge 42' "$LOG"
  assert_output 1
}

@test "a watch that keeps losing its API connection stops at checks and never merges" {
  for _ in 1 2 3 4 5 6; do echo 'Post "https://api.github.com/graphql": read: connection reset by peer'; done >"$NOTES_FIXTURE/checks.seq"
  AGENT_LAND_CHECKS_POLL=0 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'lost the connection to the API 6 times'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "a red watch whose table names a check after a transport error stops at checks, not retried" {
  printf '%s\n' 'retry on HTTP 503	fail	1m' >"$NOTES_FIXTURE/checks.seq"
  echo 'retry on HTTP 503' >"$NOTES_FIXTURE/checks.failed"
  AGENT_LAND_CHECKS_POLL=0 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'checks failed: retry on HTTP 503'
  refute_output --partial 'lost the connection'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "a merged-up head whose own checks go red is never merged (dotfiles #1504)" {
  own_lines_move
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  printf '%s\n' green 'Checks	fail	1m' >"$NOTES_FIXTURE/checks.seq"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'fetch: merged origin/main (1 behind) into the head and pushed it'
  run grep -c 'pr checks 42 --watch' "$LOG"
  assert_output 2
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "no strict checks and the base moves on during the gate's checks: that green head lands behind it, no merge-up and no second run (ar-6934)" {
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_line 'fetch: origin/main moved on by 1 during the checks; landing that green head behind it (no strict checks on main)'
  moved_again 0 1
  run grep -c '^git merge -q --no-edit .*origin/main$' "$LOG"
  assert_output 0
}

@test "no strict checks and the base moves on again by a commit that changes a file the head changes: merged up and re-checked, never landed behind it (#2962, #2963)" {
  printf '0\n1\n3\n0\n' >"$NOTES_FIXTURE/behind.seq"
  printf '%s\n' .local/bin/agent-land tests/unit/agent_land.bats README.md >"$NOTES_FIXTURE/base.files"
  printf '%s\n' .local/bin/agent-land tests/unit/agent_land.bats docs/x.md >"$NOTES_FIXTURE/head.files"
  run "$LAND" 42 --item ship
  assert_line 'fetch: origin/main moved on by 3 during the checks on the merged-up head, but it changes files the head changes (.local/bin/agent-land, tests/unit/agent_land.bats); merging it up and re-checking'
  refute_output --partial 'landing that green head behind it'
  moved_again 2 3
  [ "$(grep -n '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG" | tail -1 | cut -d: -f1)" -lt "$(grep -n 'pr checks' "$LOG" | tail -1 | cut -d: -f1)" ]
  [ "$(grep -n 'pr checks' "$LOG" | tail -1 | cut -d: -f1)" -lt "$(grep -n 'gh pr merge 42' "$LOG" | cut -d: -f1)" ]
}

@test "the base moves on by a commit on a file the head changes, far from the head's lines: that green head lands behind it, no re-run (ar-6682)" {
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  printf '%s\n' .local/bin/fleet-dispatch >"$NOTES_FIXTURE/base.files"
  printf '%s\n' .local/bin/fleet-dispatch >"$NOTES_FIXTURE/head.files"
  printf '%s\n' '@@ -7000,2 +7000,3 @@ fn' >"$NOTES_FIXTURE/hunks.base"
  printf '%s\n' '@@ -120 +120 @@ fn' '@@ -300,0 +301,4 @@ fn' >"$NOTES_FIXTURE/hunks.head"
  run "$LAND" 42 --item ship
  assert_line 'fetch: origin/main moved on by 1 during the checks; landing that green head behind it (no strict checks on main)'
  moved_again 0 1
}

@test "the base moves on again by a hunk within HUNK_NEAR lines of the head's own: merged up and re-checked (ar-6682)" {
  printf '0\n1\n3\n0\n' >"$NOTES_FIXTURE/behind.seq"
  printf '%s\n' .local/bin/fleet-dispatch >"$NOTES_FIXTURE/base.files"
  printf '%s\n' .local/bin/fleet-dispatch >"$NOTES_FIXTURE/head.files"
  printf '%s\n' '@@ -165,2 +165,3 @@ fn' >"$NOTES_FIXTURE/hunks.base"
  printf '%s\n' '@@ -120 +120 @@ fn' '@@ -170,0 +171,4 @@ fn' >"$NOTES_FIXTURE/hunks.head"
  run "$LAND" 42 --item ship
  assert_line 'fetch: origin/main moved on by 3 during the checks on the merged-up head, but it changes files the head changes (.local/bin/fleet-dispatch); merging it up and re-checking'
  refute_output --partial 'landing that green head behind it'
  moved_again 2 3
}

@test "two shared files, one near and one far: only the near one is named (ar-6682)" {
  printf '0\n1\n3\n0\n' >"$NOTES_FIXTURE/behind.seq"
  printf '%s\n' .local/bin/fleet-dispatch .local/bin/agent-queue >"$NOTES_FIXTURE/base.files"
  printf '%s\n' .local/bin/fleet-dispatch .local/bin/agent-queue >"$NOTES_FIXTURE/head.files"
  printf '%s\n' '@@ -7000 +7000 @@' >"$NOTES_FIXTURE/hunks.base.fleet-dispatch"
  printf '%s\n' '@@ -100 +100 @@' >"$NOTES_FIXTURE/hunks.head.fleet-dispatch"
  printf '%s\n' '@@ -100 +100 @@' >"$NOTES_FIXTURE/hunks.base.agent-queue"
  printf '%s\n' '@@ -97,0 +98,3 @@' >"$NOTES_FIXTURE/hunks.head.agent-queue"
  run "$LAND" 42 --item ship
  assert_line 'fetch: origin/main moved on by 3 during the checks on the merged-up head, but it changes files the head changes (.local/bin/agent-queue); merging it up and re-checking'
  moved_again 2 3
}

@test "hunks exactly HUNK_NEAR lines apart are near: merged up and re-checked (ar-6682)" {
  printf '%s\n' .local/bin/fleet-dispatch >"$NOTES_FIXTURE/base.files"
  printf '%s\n' .local/bin/fleet-dispatch >"$NOTES_FIXTURE/head.files"
  printf '%s\n' '@@ -105 +105 @@' >"$NOTES_FIXTURE/hunks.base"
  printf '%s\n' '@@ -100 +100 @@' >"$NOTES_FIXTURE/hunks.head"
  printf '0\n1\n3\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_output --partial 'merging it up and re-checking'
}

@test "hunks HUNK_NEAR + 1 lines apart are far: that green head lands behind the move (ar-6682)" {
  printf '%s\n' .local/bin/fleet-dispatch >"$NOTES_FIXTURE/base.files"
  printf '%s\n' .local/bin/fleet-dispatch >"$NOTES_FIXTURE/head.files"
  printf '%s\n' '@@ -106 +106 @@' >"$NOTES_FIXTURE/hunks.base"
  printf '%s\n' '@@ -100 +100 @@' >"$NOTES_FIXTURE/hunks.head"
  printf '0\n1\n3\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_output --partial 'landing that green head behind it'
}

@test "a shared file with no readable hunk (a binary, a failed diff) is near: merged up and re-checked (ar-6682)" {
  printf '0\n1\n3\n0\n' >"$NOTES_FIXTURE/behind.seq"
  printf '%s\n' assets/logo.png >"$NOTES_FIXTURE/base.files"
  printf '%s\n' assets/logo.png >"$NOTES_FIXTURE/head.files"
  run "$LAND" 42 --item ship
  assert_line 'fetch: origin/main moved on by 3 during the checks on the merged-up head, but it changes files the head changes (assets/logo.png); merging it up and re-checking'
}

@test "the base moves on again by a commit on the head's files and the re-checked head goes red: never merged" {
  printf '0\n1\n3\n' >"$NOTES_FIXTURE/behind.seq"
  printf '%s\n' green green 'Checks	fail	1m' >"$NOTES_FIXTURE/checks.seq"
  printf '%s\n' .local/bin/agent-land >"$NOTES_FIXTURE/base.files"
  printf '%s\n' .local/bin/agent-land >"$NOTES_FIXTURE/head.files"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'merging it up and re-checking'
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 2
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "the base keeps changing the head's files past CATCHUP_OVERLAP_WAITS runs: exits 3, never merged, never behind it" {
  printf '0\n1\n3\n3\n3\n' >"$NOTES_FIXTURE/behind.seq"
  printf '%s\n' .local/bin/agent-land >"$NOTES_FIXTURE/base.files"
  printf '%s\n' .local/bin/agent-land >"$NOTES_FIXTURE/head.files"
  run "$LAND" 42 --item ship
  assert_failure 3
  assert_output --partial 'agent-land: origin/main moved on by 3 after 3 checks runs, and it changes files the head changes (.local/bin/agent-land): merge it, push and re-run once it settles'
  refute_output --partial 'landing that green head behind it'
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 3
  run grep -c 'pr checks 42 --watch' "$LOG"
  assert_output 4
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "the base moves on by files the head does not change: the green head lands behind it" {
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  printf '%s\n' README.md >"$NOTES_FIXTURE/base.files"
  printf '%s\n' .local/bin/agent-land >"$NOTES_FIXTURE/head.files"
  run "$LAND" 42 --item ship
  assert_line 'fetch: origin/main moved on by 1 during the checks; landing that green head behind it (no strict checks on main)'
  moved_again 0 1
}

# pick_fixture: a checkout whose tests/pick.sh answers from files, so the head's pick (mine.<tier>) and
# the base's new files' pick (theirs.<tier>, read when PICK_CHANGED is set) are named by the case.
# pick.fail: the picker exits 1; picked.yes: a test file the base added is picked by the head's changes; theirs.full: the base's pick is the whole tier ("(full: ...)" on stderr).
pick_fixture() {
  local top="$SANDBOX/pickrepo" t
  mkdir -p "$top/tests"
  cat >"$top/tests/pick.sh" <<'EOS'
#!/usr/bin/env bash
d=$(dirname "$0")
[ ! -f "$d/pick.fail" ] || exit 1
# The base's side is the call whose PICK_CHANGED is the base's files (base.files, else diff.status).
if [ -n "${PICK_CHANGED+x}" ] && [ "$PICK_CHANGED" = "$(cat "$NOTES_FIXTURE/base.files" 2>/dev/null || cat "$NOTES_FIXTURE/diff.status" 2>/dev/null)" ]; then
  [ ! -f "$d/theirs.full" ] || echo "$1: all 9 files (full: the change touches the test harness)" >&2
  cat "$d/theirs.$1" 2>/dev/null
else cat "$d/mine.$1" 2>/dev/null; fi
exit 0
EOS
  chmod +x "$top/tests/pick.sh"
  printf '%s\n' '# broad' 'unit/smoke.bats # the harness' >"$top/tests/broad.txt"
  for t in unit integ rust ui notes; do : >"$top/tests/mine.$t"; : >"$top/tests/theirs.$t"; done
  # test_picked: a base test file reaches the head's changed files when picked.yes exists
  mkdir -p "$top/.local/lib"
  printf '%s\n' 'test_picked() { [ -f "'"$top"'/tests/picked.yes" ]; }' >"$top/.local/lib/test-pick.sh"
  printf '%s\n' unit/a.bats >"$top/tests/mine.unit"
  printf '%s\n' "$top" >"$NOTES_FIXTURE/toplevel"
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  printf 'x\n' >"$NOTES_FIXTURE/diff.status"
  PICKDIR="$top/tests"
}

@test "main moves on during the gate's checks and its new files pick no test the head's run picked: that green head lands behind it, no merge-up, no second run (ar-6019)" {
  pick_fixture
  printf '%s\n' unit/b.bats >"$PICKDIR/theirs.unit"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'fetch: origin/main moved on by 1 and none of it can affect a test the head'"'"'s own run picked; landing that green head behind it (no strict checks on main)'
  assert_line 'landed #42'
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 0
  run grep -c 'pr checks 42 --watch' "$LOG"
  assert_output 1
}

@test "main's new files pick a test the head's run picked: no miss, and the green head lands behind it all the same (ar-6934)" {
  pick_fixture
  printf '%s\n' unit/a.bats >"$PICKDIR/theirs.unit"
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'none of it can affect'
  assert_line 'fetch: origin/main moved on by 1 during the checks; landing that green head behind it (no strict checks on main)'
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 0
}

@test "main's new files pick no test the head's run picked, but change a file the head changes: merged up and re-run, not landed behind" {
  pick_fixture
  printf '%s\n' unit/b.bats >"$PICKDIR/theirs.unit"
  printf '%s\n' docs/x.md >"$NOTES_FIXTURE/base.files"
  # A second file, so the head's list is not the base's, which is how the stub picker tells the sides.
  printf '%s\n' docs/x.md docs/y.md >"$NOTES_FIXTURE/head.files"
  run "$LAND" 42 --item ship
  assert_line 'fetch: origin/main moved on by 1 and none of it can affect a test the head'"'"'s own run picked, but it changes files the head changes (docs/x.md); merging it up and re-checking'
  refute_output --partial 'landing that green head behind it'
  moved_again 1 2
}

@test "main's new files pick only the broad set, which every head runs: they do not count as shared" {
  pick_fixture
  printf '%s\n' unit/smoke.bats >"$PICKDIR/theirs.unit"
  printf '%s\n' unit/smoke.bats >>"$PICKDIR/mine.unit"
  run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'none of it can affect'
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 0
}

@test "main's new files send the picker to the whole tier (the harness): no miss, and the green head lands behind it all the same (ar-6934)" {
  pick_fixture
  : >"$PICKDIR/theirs.full"
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'none of it can affect'
  assert_line 'fetch: origin/main moved on by 1 during the checks; landing that green head behind it (no strict checks on main)'
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 0
}

@test "a picker that fails: no miss, and the green head lands behind it all the same (ar-6934)" {
  pick_fixture
  : >"$PICKDIR/pick.fail"
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'none of it can affect'
  assert_line 'fetch: origin/main moved on by 1 during the checks; landing that green head behind it (no strict checks on main)'
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 0
}

@test "main's new files pick a integ-tier entry the head's run ran: no miss, and the green head lands behind it all the same (ar-6934)" {
  pick_fixture
  printf '%s\n' integ/x >"$PICKDIR/mine.integ"
  printf '%s\n' integ/x >"$PICKDIR/theirs.integ"
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'none of it can affect'
  assert_line 'fetch: origin/main moved on by 1 during the checks; landing that green head behind it (no strict checks on main)'
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 0
}

@test "main's new files pick a rust-tier entry the head's run ran: no miss, and the green head lands behind it all the same (ar-6934)" {
  pick_fixture
  printf '%s\n' rust/x >"$PICKDIR/mine.rust"
  printf '%s\n' rust/x >"$PICKDIR/theirs.rust"
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'none of it can affect'
  assert_line 'fetch: origin/main moved on by 1 during the checks; landing that green head behind it (no strict checks on main)'
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 0
}

@test "main's new files pick a ui-tier entry the head's run ran: no miss, and the green head lands behind it all the same (ar-6934)" {
  pick_fixture
  printf '%s\n' ui/x >"$PICKDIR/mine.ui"
  printf '%s\n' ui/x >"$PICKDIR/theirs.ui"
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'none of it can affect'
  assert_line 'fetch: origin/main moved on by 1 during the checks; landing that green head behind it (no strict checks on main)'
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 0
}

@test "main touches the gate's own machinery (CI files, lint, the notes binary): no miss whatever the pick says, and the green head lands behind it (ar-6934)" {
  pick_fixture
  printf '%s\n' .local/src/notes-cli/src/main.rs >"$NOTES_FIXTURE/diff.status"
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'none of it can affect'
  assert_line 'fetch: origin/main moved on by 1 during the checks; landing that green head behind it (no strict checks on main)'
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 0
}

@test "main adds a test file the head's changed files reach: no miss though the picker never saw the file, and the green head lands behind it (ar-6934)" {
  pick_fixture
  printf '%s\n' tests/unit/new_thing.bats >"$NOTES_FIXTURE/diff.status"
  : >"$PICKDIR/picked.yes"
  run "$LAND" 42 --item ship
  assert_success
  refute_output --partial 'none of it can affect'
  assert_line 'fetch: origin/main moved on by 1 during the checks; landing that green head behind it (no strict checks on main)'
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 0
}

@test "main adds a test file the head's changed files do not reach: the green head lands behind it" {
  pick_fixture
  printf '%s\n' tests/unit/new_thing.bats >"$NOTES_FIXTURE/diff.status"
  run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'none of it can affect'
}

@test "main's new commits change no file at all: the green head lands behind them" {
  pick_fixture
  : >"$NOTES_FIXTURE/diff.status"
  run "$LAND" 42 --item ship
  assert_success
  assert_output --partial 'none of it can affect'
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 0
}

@test "a strict base never lands a head behind it, whatever the pick says" {
  pick_fixture
  printf '%s\n' unit/b.bats >"$PICKDIR/theirs.unit"
  echo '[{"type":"required_status_checks","parameters":{"strict_required_status_checks_policy":true}}]' >"$NOTES_FIXTURE/rules.json"
  run "$LAND" 42 --item ship
  refute_output --partial 'none of it can affect'
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 1
}

@test "main's new files miss the pick but merging them conflicts: the merge-up runs and exits 3" {
  pick_fixture
  printf '%s\n' unit/b.bats >"$PICKDIR/theirs.unit"
  : >"$NOTES_FIXTURE/tree.conflicts"
  run "$LAND" 42 --item ship
  assert_failure 3
  refute_output --partial 'none of it can affect'
}

@test "a pushed head that reports no checks, after the gate's head ran green, is never merged" {
  own_lines_move
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  printf 'green\n' >"$NOTES_FIXTURE/checks.seq"
  printf "no checks reported on the 'x' branch\n" >"$NOTES_FIXTURE/checks.out"
  AGENT_LAND_CHECKS_POLL=0 AGENT_LAND_CHECKS_TRIES=2 run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial "though the gate's head ran green"
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "the base moves on again into a conflict: no green head behind it, the merge-up conflicts and exits 3" {
  printf '0\n1\n1\n' >"$NOTES_FIXTURE/behind.seq"
  : >"$NOTES_FIXTURE/tree.conflicts"
  run "$LAND" 42 --item ship
  assert_failure 3
  refute_output --partial 'landing that green head behind it'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "merged up before the gate, then the base moves on: no merge-up after the gate, the green head lands behind it (ar-6934)" {
  printf '2\n1\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_output --partial 'landing that green head behind it'
  moved_again 1 1
}

@test "--merge-commit lands a train with a merge commit, never a squash, so its member heads stay reachable" {
  run "$LAND" 42 --item ship --merge-commit
  assert_success
  assert_line 'landed #42'
  run grep -c 'pr merge 42 --merge --match-head-commit 0123456789abcdef' "$LOG"
  assert_output 1
  run grep -c 'pr merge 42 --squash' "$LOG"
  assert_output 0
}

@test "--admin passes gh's --admin to the merge, after the checks" {
  AGENT_CALLER_FAKE='{"kind":"human"}' run "$LAND" 42 --item ship --admin
  assert_success
  assert_line 'landed #42'
  run grep -c 'pr merge 42 --squash --admin --match-head-commit 0123456789abcdef' "$LOG"
  assert_output 1
  [ "$(grep -n 'pr checks' "$LOG" | tail -1 | cut -d: -f1)" -lt "$(grep -n 'gh pr merge 42' "$LOG" | cut -d: -f1)" ]
}

@test "--admin is refused for an item dispatch started and for a headless run, before any merge (ar-6083)" {
  "$SANDBOX/bin/agent-queue" set ship origin=run >/dev/null
  run "$LAND" 42 --item ship --admin
  assert_failure
  assert_output --partial "--admin is the human's: queue item ship is origin run"
  run grep -c 'pr merge' "$LOG"
  assert_output 0
  "$SANDBOX/bin/agent-queue" set ship origin=hand >/dev/null
  AGENT_CALLER_FAKE='{"kind":"machine","claude":true,"headless":true}' run "$LAND" 42 --item ship --admin
  assert_failure
  assert_output --partial "caller kind machine"
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "--admin through an item with no origin is refused when the caller is a session, not the human (ar-6083, ar-6691)" {
  # ship carries no origin, as an item a session files itself with --running does; the caller is the session on launcher.
  item launcher
  "$SANDBOX/bin/agent-queue" set launcher origin=run >/dev/null
  AGENT_CALLER_FAKE='{"kind":"session","item":"launcher","claude":true}' run "$LAND" 42 --item ship --admin
  assert_failure
  assert_output --partial "caller kind session"
  run grep -c 'pr merge' "$LOG"
  assert_output 0
}

@test "without --admin the merge carries no --admin" {
  run "$LAND" 42 --item ship
  assert_success
  run grep -c -- '--admin' "$LOG"
  assert_output 0
}

@test "a GitHub head that merges another history onto the base lands with --merge, not a squash (ar-7535)" {
  printf 'cafe2222cafe2222\n' >"$NOTES_FIXTURE/merges"
  : >"$NOTES_FIXTURE/off.base.cafe2222cafe2222^2"
  run "$LAND" 42 --item ship
  assert_success
  assert_line --partial 'merge: cafe2222 merges a history from outside origin/main'
  run grep -c 'pr merge 42 --merge --match-head-commit 0123456789abcdef' "$LOG"
  assert_output 1
}

# foreign_fixture: real git, no stubs. A PR branch cut from main merges a mirror's main (its own root,
# like GitHub's main before the catch-up), then main moves on and the branch merges it up, so the
# catch-up merge sits under a merge-up. HEAD is that merge-up.
foreign_fixture() {
  export PATH="${PATH#"$SANDBOX/bin:"}"
  export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.com GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.com
  local w="$SANDBOX/fwork"
  git init -q --bare -b main "$SANDBOX/f.git"
  git clone -q "$SANDBOX/f.git" "$w" 2>/dev/null
  cd "$w"
  git commit -q --allow-empty -m base && git push -q origin main
  git checkout -q --orphan mirror && git commit -q --allow-empty -m mirror-work
  git checkout -q -b pr origin/main
  git merge -q --no-edit --allow-unrelated-histories mirror
  CATCHUP=$(git rev-parse HEAD)
  git checkout -q main && git commit -q --allow-empty -m moved && git push -q origin main
  git checkout -q pr && git merge -q --no-edit origin/main
}

# land_method: the method foreign_merge picks on this checkout, from the shipped libs.
land_method() {
  . "$REPO_ROOT/.local/src/agent-land/lib/core.sh"
  . "$REPO_ROOT/.local/src/agent-land/lib/gates.sh"
  remote=origin base=main pr=42 method=--squash
  foreign_merge
  echo "method $method"
}

@test "foreign_merge, real git: a catch-up merge under a merge-up of main lands as a merge commit (ar-7535)" {
  foreign_fixture
  run land_method
  assert_success
  assert_line "merge: ${CATCHUP:0:8} merges a history from outside origin/main onto it, so #42 lands as a merge commit, which keeps that parent, not a squash"
  assert_line 'method --merge'
}

@test "foreign_merge, real git: a PR's own commits merged up with main still squash (ar-7535)" {
  foreign_fixture
  git reset -q --hard origin/main~1
  git commit -q --allow-empty -m own-work
  git merge -q --no-edit origin/main
  run land_method
  assert_success
  assert_output 'method --squash'
}

@test "--merge-commit --dry-run names the merge-commit method" {
  run "$LAND" 42 --item ship --merge-commit --dry-run
  assert_success
  assert_output --partial 'gh pr merge 42 --merge --match-head-commit'
}

@test "the base moves on again, branch protection with strict checks: merged up again, and that head lands once its checks pass" {
  printf '0\n1\n1\n' >"$NOTES_FIXTURE/behind.seq"
  echo '{"required_status_checks":{"strict":true,"contexts":["Checks"]}}' >"$NOTES_FIXTURE/protection.json"
  for _ in 1 2 3; do echo '[{"name":"Checks","bucket":"pass","workflow":"Checks"}]'; done >"$NOTES_FIXTURE/checks.cancelled"
  run "$LAND" 42 --item ship
  moved_again 2 3
}

@test "the base moves on again, a ruleset with a strict checks policy: merged up again, and that head lands once its checks pass" {
  printf '0\n1\n1\n' >"$NOTES_FIXTURE/behind.seq"
  echo '[{"type":"deletion"},{"type":"required_status_checks","parameters":{"strict_required_status_checks_policy":true}}]' >"$NOTES_FIXTURE/rules.json"
  run "$LAND" 42 --item ship
  moved_again 2 3
  # a strict ruleset is enough: protection is not read
  run grep -c 'branches/main/protection' "$LOG"
  assert_output 0
}

@test "the base moves on, required checks that are not strict: the green head lands behind it" {
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  echo '[{"type":"required_status_checks","parameters":{"strict_required_status_checks_policy":false}}]' >"$NOTES_FIXTURE/rules.json"
  echo '{"required_status_checks":{"strict":false,"contexts":["Checks"]}}' >"$NOTES_FIXTURE/protection.json"
  for _ in 1 2 3; do echo '[{"name":"Checks","bucket":"pass","workflow":"Checks"}]'; done >"$NOTES_FIXTURE/checks.cancelled"
  run "$LAND" 42 --item ship
  assert_output --partial 'landing that green head behind it'
  moved_again 0 1
}

@test "the base moves on again, protection that cannot be read (not a 404): counted strict, merged up again" {
  printf '0\n1\n1\n' >"$NOTES_FIXTURE/behind.seq"
  echo 'gh: Must have admin rights to Repository. (HTTP 403)' >"$NOTES_FIXTURE/protection.err"
  run "$LAND" 42 --item ship
  moved_again 2 3
}

@test "the base moves on again, rulesets that cannot be read: counted strict, merged up again" {
  printf '0\n1\n1\n' >"$NOTES_FIXTURE/behind.seq"
  touch "$NOTES_FIXTURE/rules.fail"
  run "$LAND" 42 --item ship
  moved_again 2 3
}

@test "strictness is read once per landing, however many catch-up pushes it takes" {
  printf '0\n1\n1\n0\n' >"$NOTES_FIXTURE/behind.seq"
  echo '{"required_status_checks":{"strict":true}}' >"$NOTES_FIXTURE/protection.json"
  run "$LAND" 42 --item ship
  assert_success
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 2
  run grep -c 'pr checks 42 --watch' "$LOG"
  assert_output 3
  run grep -c 'branches/main/protection' "$LOG"
  assert_output 1
}

@test "a pushed catch-up head is merged only once GitHub reads that head with a known mergeable" {
  own_lines_move
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  printf '%s\n' 'fedcba9876543210 MERGEABLE' '0123456789abcdef UNKNOWN' >"$NOTES_FIXTURE/mergeable.seq"
  AGENT_LAND_CHECKS_POLL=0 run "$LAND" 42 --item ship
  assert_success
  run grep -c 'pr view 42 --json headRefOid,mergeable' "$LOG"
  assert_output 3
  # the merge comes after the last poll
  [ "$(grep -n 'headRefOid,mergeable' "$LOG" | tail -1 | cut -d: -f1)" -lt "$(grep -n 'gh pr merge 42' "$LOG" | cut -d: -f1)" ]
}

@test "behind after a green gate: the catch-up pushes to the PR's head branch, whatever the local branch tracks" {
  own_lines_move
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  printf 'feat/x\n' >"$NOTES_FIXTURE/head.ref"
  printf '%s\n' 'worktree /srv/here' 'HEAD 0123456789abcdef' 'branch refs/heads/agent-11' >"$NOTES_FIXTURE/worktree.list"
  run "$LAND" 42 --item ship
  assert_success
  run grep '^git push' "$LOG"
  assert_output 'git push -q origin HEAD:refs/heads/feat/x'
}

@test "behind after a green gate with a fork head: names the push to run, nothing pushed or merged" {
  own_lines_move
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  printf 'true\n' >"$NOTES_FIXTURE/head.cross"
  run "$LAND" 42 --item ship
  assert_failure
  assert_output --partial 'on a fork'
  run grep -c '^git push\|pr merge' "$LOG"
  assert_output 0
}

@test "behind after a green gate with a conflicting merge: aborted, exit 3, nothing pushed or merged" {
  own_lines_move
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  : >"$NOTES_FIXTURE/merge.conflicts"
  run "$LAND" 42 --item ship
  assert_failure 3
  assert_output --partial 'behind origin/main by 1 and merging it conflicts'
  run grep -c '^git merge --abort$' "$LOG"
  assert_output 1
  run grep -c 'git push\|pr merge\|^notes' <(not_recorded)
  assert_output 0
}

# Turn-taking with another landing in flight on the base (ar-7346): #50 is an open PR whose checks are
# pending. in_flight <answers>: open.seq gets #50 as the first <answers> reads of the open PRs, then none.
IN_FLIGHT='[{"number":50,"isDraft":false,"headRefOid":"5050505050505050","statusCheckRollup":[{"__typename":"CheckRun","status":"IN_PROGRESS"}]}]'
in_flight() {
  : >"$NOTES_FIXTURE/open.seq"
  for _ in $(seq 1 "$1"); do printf '%s\n' "$IN_FLIGHT" >>"$NOTES_FIXTURE/open.seq"; done
}
# marked <rev>: <rev>'s commit is a merge-up catch_up pushed for a near overlap (LANDING_TRAILER)
marked() { printf '%s\n' 'Merge origin/main into pr-x' '' 'Landing: agent-land' >"$NOTES_FIXTURE/msg.$1"; }
strict_base() { echo '{"required_status_checks":{"strict":true}}' >"$NOTES_FIXTURE/protection.json"; }
# no_turn_wait: nothing waited on another landing
no_turn_wait() {
  refute_output --partial 'lands first'
  run grep -c '^sleep ' "$LOG"
  assert_output 0
}

@test "strict base, behind after a green gate, another PR up to date with its checks pending: waits for it to land, then merges up once and lands (ar-7346)" {
  fake_sleep
  strict_base
  in_flight 1
  # before: current; after: 1 behind; after the wait #50 has landed, 2 behind; the merged-up head's run: current
  printf '0\n1\n2\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_line 'fetch: #50, up to date with origin/main with its checks pending, lands first; waiting for it before this merge-up'
  assert_line 'fetch: merged origin/main (2 behind) into the head and pushed it'
  second_wait
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 1
  run grep -c '^sleep 10$' "$LOG"
  assert_output 1
  [ "$(grep -n '^sleep 10$' "$LOG" | cut -d: -f1)" -lt "$(grep -n '^git merge -q --no-edit .*origin/main$' "$LOG" | cut -d: -f1)" ]
}

@test "strict base, the PR with checks pending is itself behind the base: its run is stale already, so no wait, merged up (ar-7346)" {
  fake_sleep
  strict_base
  in_flight 1
  : >"$NOTES_FIXTURE/behind.5050505050505050"
  printf '0\n1\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_line 'fetch: merged origin/main (1 behind) into the head and pushed it'
  second_wait
  no_turn_wait
}

@test "strict base, only this PR and a draft have checks pending: no wait (ar-7346)" {
  fake_sleep
  strict_base
  printf '%s\n' '[{"number":42,"isDraft":false,"headRefOid":"0123456789abcdef","statusCheckRollup":[{"__typename":"CheckRun","status":"QUEUED"}]},{"number":51,"isDraft":true,"headRefOid":"5151515151515151","statusCheckRollup":[{"__typename":"StatusContext","state":"PENDING"}]}]' >"$NOTES_FIXTURE/open.seq"
  printf '0\n1\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  second_wait
  no_turn_wait
}

@test "strict base, an up-to-date PR pushed seconds ago with no check registered yet: in flight, waited for (ar-7346)" {
  fake_sleep
  strict_base
  printf '%s\n' '[{"number":50,"isDraft":false,"headRefOid":"5050505050505050","statusCheckRollup":[]}]' >"$NOTES_FIXTURE/open.seq"
  printf '0\n1\n2\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_line 'fetch: #50, up to date with origin/main with its checks pending, lands first; waiting for it before this merge-up'
  second_wait
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 1
}

@test "strict base, an up-to-date PR whose only open status is EXPECTED (posted by nobody yet, maybe a person): no wait (ar-7346)" {
  fake_sleep
  strict_base
  printf '%s\n' '[{"number":50,"isDraft":false,"headRefOid":"5050505050505050","statusCheckRollup":[{"__typename":"StatusContext","state":"EXPECTED"},{"__typename":"CheckRun","status":"COMPLETED"}]}]' >"$NOTES_FIXTURE/open.seq"
  printf '0\n1\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  second_wait
  no_turn_wait
}

@test "no strict checks, an overlap merge-up carries the landing trailer, so other landers yield to its run (ar-7346)" {
  printf '0\n1\n0\n' >"$NOTES_FIXTURE/behind.seq"
  own_lines_move
  run "$LAND" 42 --item ship
  moved_again 1 2
  run grep -c '^git merge -q --no-edit -m Merge origin/main into pr-42 -m Landing: agent-land origin/main$' "$LOG"
  assert_output 1
}

@test "no strict checks, the base moves on during the checks while a merged-up head sharing a file is in its run: waits for it, then lands behind the move with no merge-up (ar-7346)" {
  fake_sleep
  in_flight 1
  marked 5050505050505050
  printf '%s\n' .local/bin/fleet-dispatch >"$NOTES_FIXTURE/head.files"
  printf '%s\n' .local/bin/fleet-dispatch docs/y.md >"$NOTES_FIXTURE/own.5050505050505050"
  printf '%s\n' README.md >"$NOTES_FIXTURE/base.files"
  printf '0\n1\n2\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_line 'fetch: #50, a merged-up head in its checks that changes files this head changes (.local/bin/fleet-dispatch), lands first; waiting for it before this land'
  assert_line 'fetch: origin/main moved on by 2 during the checks; landing that green head behind it (no strict checks on main)'
  moved_again 0 1
  run grep -c '^git merge -q' "$LOG"
  assert_output 0
  [ "$(grep -n '^sleep 10$' "$LOG" | cut -d: -f1)" -lt "$(grep -n 'gh pr merge 42' "$LOG" | cut -d: -f1)" ]
}

@test "no strict checks, this head is itself a marked merge-up and green: it lands without waiting on another marked run (#3511, ar-7346)" {
  fake_sleep
  in_flight 1
  marked 5050505050505050
  marked HEAD
  printf '%s\n' .local/bin/fleet-dispatch >"$NOTES_FIXTURE/head.files"
  printf '%s\n' .local/bin/fleet-dispatch >"$NOTES_FIXTURE/own.5050505050505050"
  printf '%s\n' README.md >"$NOTES_FIXTURE/base.files"
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  moved_again 0 1
  no_turn_wait
}

@test "no strict checks, the run in flight is no marked merge-up: no wait (ar-7346)" {
  fake_sleep
  in_flight 1
  printf '%s\n' .local/bin/fleet-dispatch >"$NOTES_FIXTURE/head.files"
  printf '%s\n' .local/bin/fleet-dispatch >"$NOTES_FIXTURE/own.5050505050505050"
  printf '%s\n' README.md >"$NOTES_FIXTURE/base.files"
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  moved_again 0 1
  no_turn_wait
}

@test "no strict checks, a marked run in flight that shares no file with this head: no wait (ar-7346)" {
  fake_sleep
  in_flight 1
  marked 5050505050505050
  printf '%s\n' .local/bin/fleet-dispatch >"$NOTES_FIXTURE/head.files"
  printf '%s\n' .local/bin/agent-land >"$NOTES_FIXTURE/own.5050505050505050"
  printf '%s\n' README.md >"$NOTES_FIXTURE/base.files"
  printf '0\n1\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  moved_again 0 1
  no_turn_wait
}

@test "the read of the open PRs fails: no wait, the landing goes on as before (ar-7346)" {
  fake_sleep
  strict_base
  printf 'ERR\n' >"$NOTES_FIXTURE/open.seq"
  printf '0\n1\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_line 'fetch: merged origin/main (1 behind) into the head and pushed it'
  second_wait
  no_turn_wait
}
