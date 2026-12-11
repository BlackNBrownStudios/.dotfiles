#!/usr/bin/env bats
# agent-land: the head and catch-up steps: the PR head check, a base that moves on (merge-up, strictness, the picker, turn-taking with another landing in flight), --admin and --merge-commit.
# gh, git and notes are stubbed; every call lands in calls.log in order. The setup and fixtures are in common.bash beside it.
# shard-seconds: 167 (main run 48349454627's per-test JUnit times for these tests, after the ar-8486 split; tests/shard.sh reads it until main's table lists this file)

load 'common'
load 'agent_land_head_catchup'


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


@test "behind main before the checks and pre-push refuses the merged-up head: the failing check and its error are printed, not only git's last line (ar-8482)" {
  printf '2\n0\n' >"$NOTES_FIXTURE/behind.seq"
  printf '%s\n' 'pre-push: cargo check' "error[E0432]: unresolved import \`crate::forge\`" ' --> src/lib.rs:3:5' \
    "error: failed to push some refs to 'git@github.com:o/r.git'" >"$NOTES_FIXTURE/push.fail"
  run "$LAND" 42 --item ship
  assert_failure 1
  assert_output --partial 'pre-push: cargo check'
  assert_output --partial 'error[E0432]: unresolved import `crate::forge`'
  assert_output --partial 'agent-land: push failed: error[E0432]: unresolved import `crate::forge`'
  refute_output --partial 'push failed: error: failed to push some refs'
  run grep -c 'pr merge' "$LOG"
  assert_output 0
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
  run grep -c 'pr checks 42$' "$LOG"
  assert_output 1
}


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
  [ "$(grep -n 'pr checks 42$' "$LOG" | head -1 | cut -d: -f1)" -lt "$(grep -n '^git merge -q --no-edit .*origin/main$' "$LOG" | head -1 | cut -d: -f1)" ]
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
  run grep -c 'pr checks 42$\|pr merge' "$LOG"
  assert_output 0
}


@test "behind main before the checks with a failed check on the head: merged up before the gate, as with no checks (ar-5865)" {
  echo stale >"$NOTES_FIXTURE/checks.live"
  touch "$NOTES_FIXTURE/base.ahead"
  printf '2\n0\n' >"$NOTES_FIXTURE/behind.seq"
  run "$LAND" 42 --item ship
  assert_success
  refute_line --partial "the head's own checks are pending or green"
  [ "$(grep -n '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG" | cut -d: -f1)" -lt "$(grep -n 'pr checks 42$' "$LOG" | head -1 | cut -d: -f1)" ]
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
  run grep -c 'pr checks 42$' "$LOG"
  assert_output 2
  run grep -c 'pr merge 42' "$LOG"
  assert_output 1
}
