#!/usr/bin/env bats
# lazy.nvim rewrites .config/nvim/lazy-lock.json on every install, update or
# self-update. bdb78ac8a ignored it but left it tracked, so each run dirtied the
# main checkout (the dirty-mains watch, ar-4528) and PRs committed stale copies.
# git check-ignore answers "not ignored" for a tracked path, so this fails if the
# lock is ever tracked again or loses its ignore line.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
}

@test "lazy-lock.json is ignored and untracked" {
  cd "$REPO_ROOT"
  run git rev-parse --git-dir
  assert_success
  run git check-ignore -q -- .config/nvim/lazy-lock.json
  assert_success
}
