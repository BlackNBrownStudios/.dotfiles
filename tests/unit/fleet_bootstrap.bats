#!/usr/bin/env bats
# fleet-bootstrap: pull, build agent-core, hand over to dotfiles-autopull --now. git, cargo and the
# autopull are stubs that log their argv to $LOG; a host with no binary and one with a broken binary
# take the same path, because the build runs either way.

load '../vendor/bats-support/load'
load '../vendor/bats-assert/load'

setup() {
  export HOME="$BATS_TEST_TMPDIR/home" LOG="$BATS_TEST_TMPDIR/log"
  R="$HOME/.dotfiles" STUBS="$BATS_TEST_TMPDIR/stubs"
  mkdir -p "$R/.git" "$R/.local/src" "$R/.local/bin" "$STUBS"
  for t in git cargo; do
    printf '#!/bin/sh\necho "%s $*" >>"$LOG"\n[ -z "$FAIL_%s" ]\n' "$t" "$t" >"$STUBS/$t"
  done
  printf '#!/bin/sh\necho "autopull $*" >>"$LOG"\n' >"$R/.local/bin/dotfiles-autopull"
  chmod +x "$STUBS"/* "$R/.local/bin/dotfiles-autopull"
  BOOT="$BATS_TEST_DIRNAME/../../.local/bin/fleet-bootstrap"
}

@test "no binary: pulls, builds agent-core, hands over to dotfiles-autopull --now" {
  PATH="$STUBS:$PATH" run "$BOOT"
  assert_success
  assert_equal "$(cat "$LOG")" "git -C $R pull --ff-only
cargo build --release -p fleet --features front --bin agent-core
autopull --now $R"
}

@test "a broken binary on disk is rebuilt the same way" {
  mkdir -p "$R/.local/src/target/release"
  printf '#!/bin/sh\nexit 1\n' >"$R/.local/src/target/release/agent-core"
  chmod +x "$R/.local/src/target/release/agent-core"
  PATH="$STUBS:$PATH" run "$BOOT" "$R"
  assert_success
  assert_equal "$(sed -n 2p "$LOG")" "cargo build --release -p fleet --features front --bin agent-core"
  assert_equal "$(tail -n1 "$LOG")" "autopull --now $R"
}

@test "a failed pull still builds and hands over" {
  FAIL_git=1 PATH="$STUBS:$PATH" run "$BOOT"
  assert_success
  assert_output --partial "pull failed"
  assert_equal "$(tail -n1 "$LOG")" "autopull --now $R"
}

@test "a failed build stops before the hand-over" {
  FAIL_cargo=1 PATH="$STUBS:$PATH" run "$BOOT"
  assert_failure
  run grep -c autopull "$LOG"
  assert_output 0
}

@test "no cargo says to install rustup, and a non-checkout is refused" {
  rm "$STUBS/cargo"
  PATH="$STUBS" run "$BASH" "$BOOT"
  assert_failure
  assert_output --partial "install rustup"
  PATH="$STUBS" run "$BASH" "$BOOT" "$BATS_TEST_TMPDIR"
  assert_failure
  assert_output --partial "not a dotfiles checkout"
}

@test "a tree with no .git skips the pull, builds agent-core and stops: the installer builds the rest" {
  rmdir "$R/.git"
  PATH="$STUBS:$PATH" run "$BOOT"
  assert_success
  assert_equal "$(cat "$LOG")" "cargo build --release -p fleet --features front --bin agent-core"
}
