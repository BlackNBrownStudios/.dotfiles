#!/usr/bin/env bats
# agent-land: the merge itself: the method (--merge-commit, a head that merges another history), --admin and who may pass it, a dry run, and the record of a PR already merged. The head check and the catch-up run in the scripted-calls harness: fleet's land/run/head/own.rs, land/run/base/catchup.rs and land/run/base/moves.rs.
# gh, git and notes are stubbed; every call lands in calls.log in order. The setup and fixtures are in common.bash beside it.

load 'common'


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


# land_method: the method the merge-method gate picks on this checkout.
land_method() { gate_alone '{"base":"main","pr":"42"}' merge-method; }


@test "an already MERGED PR is recorded from a checkout whose HEAD has its head: the head check is skipped" {
  printf 'MERGED\n' >"$NOTES_FIXTURE/state"
  printf 'aaaaaaaabbbbbbbb\n' >"$NOTES_FIXTURE/head.oid"
  run "$LAND" 42 --item ship
  assert_success
  assert_line 'landed #42'
}



@test "--merge-commit lands a head that merges foreign history with a merge commit, never a squash, so its parents stay reachable" {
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


@test "merge-method, real git: a catch-up merge under a merge-up of main lands as a merge commit (ar-7535)" {
  foreign_fixture
  run land_method
  assert_success
  assert_line "merge: ${CATCHUP:0:8} merges a history from outside origin/main onto it, so #42 lands as a merge commit, which keeps that parent, not a squash"
  assert_line 'method --merge'
}


@test "merge-method, real git: a PR's own commits merged up with main still squash (ar-7535)" {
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


