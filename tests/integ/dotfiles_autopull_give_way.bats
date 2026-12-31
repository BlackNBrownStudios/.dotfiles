#!/usr/bin/env bats
# dotfiles-autopull, continued from dotfiles_autopull.bats: a pass whose pre-merge build finds a --bg pass waiting gives way (hc-2234), unless a caller waits on it in the foreground (after-deploy-7619).

bats_require_minimum_version 1.5.0

load 'dotfiles_autopull'

# staged_merge: a staged tool and a merge for the next pass to build.
staged_merge() {
  rust_tool fleet agent-queue 500 front
  touch "$SANDBOX/cargo.builds"
  merge pub v2
}

# wait_in_line: fd 7 holds the public checkout's waiting place, as a queued --bg request does; exec 7>&- frees it.
wait_in_line() {
  CACHE="$XDG_CACHE_HOME/dotfiles-autopull"
  mkdir -p "$CACHE"
  exec 7>>"$CACHE/waiting-$(basename "$PUB").lock" && flock -n 7
}

# bg_pass <args...>: the pass a --bg request runs once it holds the pass lock (its fork, under run_locked).
bg_pass() { DOTFILES_AUTOPULL_BG=1 DOTFILES_AUTOPULL_LOCKED=1 "$PULL" "$@"; }

@test "a pass whose pre-merge build finds another pass waiting gives way, and the next pass never does: it builds and moves (hc-2234)" {
  command -v setsid >/dev/null 2>&1 || skip 'no setsid here'
  staged_merge
  wait_in_line
  run bg_pass --now "$PUB"
  assert_success
  assert_line --index 0 --regexp '^~/\.dotfiles: a newer pass is waiting, so main stays at [0-9a-f]{8} and that pass moves it past [0-9a-f]{8}$'
  refute_output --partial 'rebuilt'
  assert_not_called 'built agent-queue'
  assert_equal "$(cat "$PUB/f")" v1
  # Still a pass waiting, but this one follows a pass that gave way: it builds the head and moves.
  run bg_pass --now "$PUB"
  assert_success
  assert_line --index 0 '~: rebuilt agent-queue (cargo build --release)'
  assert_line --index 1 --regexp '^~/\.dotfiles: fast-forwarded main '
  assert_equal "$(cat "$PUB/f")" v2
  # The first pass's backstop request queued behind the place; that pass pulled after it asked, so it runs none.
  exec 7>&-
  timeout 60 flock -x "$CACHE/bg.lock" true
  run grep -F "(background): done; pulled by the pass before it, which fetched after this request" "$CACHE/autopull.log"
  assert_success
  # Negative control: with no pass waiting, a moving pass builds and moves as it always did.
  merge pub v3
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --index 1 --regexp '^~/\.dotfiles: fast-forwarded main '
  assert_equal "$(cat "$PUB/f")" v3
}

@test "a pass that gave way to a waiter that dies before it pulls still gets its checkout moved, by its own backstop request (hc-2234, ar-10344)" {
  command -v setsid >/dev/null 2>&1 || skip 'no setsid here'
  staged_merge
  wait_in_line
  run bg_pass --now "$PUB"
  assert_line --index 0 --partial 'a newer pass is waiting'
  assert_equal "$(cat "$PUB/f")" v1
  # The waiter dies without taking the lock; the backstop request takes its place and runs the pass.
  exec 7>&-
  timeout 60 flock -x "$CACHE/bg.lock" true
  assert_equal "$(cat "$PUB/f")" v2
  run grep -E '\] --now .+ \(background\): done; ~/\.dotfiles: fast-forwarded main' "$CACHE/autopull.log"
  assert_success
}

@test "a foreground --now pass never gives way to a waiting pass: its caller waits on it, so it builds and moves (after-deploy-7619)" {
  command -v setsid >/dev/null 2>&1 || skip 'no setsid here'
  staged_merge
  wait_in_line
  run "$PULL" --now "$PUB"
  exec 7>&-
  assert_success
  refute_output --partial 'a newer pass is waiting'
  assert_line --index 0 '~: rebuilt agent-queue (cargo build --release)'
  assert_line --index 1 --regexp '^~/\.dotfiles: fast-forwarded main '
  assert_equal "$(cat "$PUB/f")" v2
  # Negative control: the same pass as a --bg request runs it gives way.
  merge pub v3
  wait_in_line
  run bg_pass --now "$PUB"
  exec 7>&-
  assert_line --index 0 --partial 'a newer pass is waiting'
  assert_equal "$(cat "$PUB/f")" v2
  # Its backstop request moves the checkout once the place is free.
  timeout 60 flock -x "$CACHE/bg.lock" true
  assert_equal "$(cat "$PUB/f")" v3
}
