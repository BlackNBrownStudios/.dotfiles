#!/usr/bin/env bats
# A part of agent_land_head_catchup.bats (see its header), split so each part fits one pool shard, under tests/shard.sh's SHARD_POOL_SECONDS (ar-8486).
# shard-seconds: 167 (main run 48349454627's per-test JUnit times for these tests; tests/shard.sh reads it until main's table lists this file)

load 'common'
load 'agent_land_head_catchup'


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
  run grep -c 'pr checks 42$' "$LOG"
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
  run grep -c 'pr checks 42$' "$LOG"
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


@test "main moves on during the gate's checks and its new files pick no test the head's run picked: that green head lands behind it, no merge-up, no second run (ar-6019)" {
  pick_fixture
  printf '%s\n' unit/b.bats >"$PICKDIR/theirs.unit"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'fetch: origin/main moved on by 1 and none of it can affect a test the head'"'"'s own run picked; landing that green head behind it (no strict checks on main)'
  assert_line 'landed #42'
  run grep -c '^git push -q origin HEAD:refs/heads/pr-42$' "$LOG"
  assert_output 0
  run grep -c 'pr checks 42$' "$LOG"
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
