#!/usr/bin/env bats
# Cargo output never enters the repo, the shared .local/src/target that no crate's .gitignore covers
# included (#6803 committed 80 MB of prebuilt tools from it).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
}

@test "git ignores the shared cargo target dir and a crate's own" {
  local p
  for p in .local/src/target/release/agent-land .local/src/fleet/target/release/agent-land; do
    run git -C "$REPO_ROOT" check-ignore -q --no-index "$p"
    assert_success
  done
}

@test "a crate's source is not ignored" {
  run git -C "$REPO_ROOT" check-ignore -q --no-index .local/src/fleet/src/main.rs
  assert_failure 1
}
