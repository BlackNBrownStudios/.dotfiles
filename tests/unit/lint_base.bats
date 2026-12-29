#!/usr/bin/env bats
# tests/lint.sh --base: the base the counting rules (5 on) hold a change to. A branch that merged origin/main
# has a second parent like CI's PR merge commit, and reading it as one blamed main's lines on the branch
# (#6770 at 178d1245f, ar-11536).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  W="$BATS_TEST_TMPDIR/repo"
  mkdir -p "$W/tests"
  # A fixture copy in $W, never the repo's own lint.sh (prepush_hook.bats, ar-11461).
  f=lint.sh
  cp "$BATS_TEST_DIRNAME/../$f" "$W/tests/$f"
  g() { git -C "$W" -c user.name=t -c user.email=t@t "$@"; }
  g init -q -b main
  g commit -q --allow-empty -m fork
  FORK=$(g rev-parse HEAD)
  g checkout -q -b branch
  g commit -q --allow-empty -m 'branch work'
  OLD_HEAD=$(g rev-parse HEAD)
  g checkout -q main
  g commit -q --allow-empty -m 'main moves on'
  MAIN=$(g rev-parse HEAD)
  g update-ref refs/remotes/origin/main "$MAIN"
  unset LINT_BASE GITHUB_EVENT_NAME
}

@test "a branch that merged origin/main counts against the merge base, not its old head" {
  g checkout -q branch
  g merge -q --no-edit origin/main
  run "$W/tests/lint.sh" --base
  assert_success
  assert_output "$MAIN"
  refute_output "$OLD_HEAD"
}

@test "on a pull_request run, HEAD is GitHub's PR merge and its first parent is the base tip" {
  g checkout -q main
  g merge -q --no-ff --no-edit branch
  GITHUB_EVENT_NAME=pull_request run "$W/tests/lint.sh" --base
  assert_success
  assert_output "$MAIN"
}

@test "a plain branch counts against its fork point; LINT_BASE wins over both" {
  g checkout -q branch
  run "$W/tests/lint.sh" --base
  assert_output "$FORK"
  LINT_BASE=abc123 run "$W/tests/lint.sh" --base
  assert_output abc123
}
