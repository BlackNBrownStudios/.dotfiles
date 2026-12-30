#!/usr/bin/env bats
# dotfiles-autopull installs the binaries CI built for a commit (lib/ci-bins.sh), and a machine whose machine.env says
# DOTFILES_COMPILE=no never runs cargo: on 2026-12-30 each merge had the workstation compile what CI had just built.

bats_require_minimum_version 1.5.0

load 'dotfiles_autopull'

# ci_run <arch> <id of f>: gh serves run 7 for any commit, its fleet-bin artifact built from f's git id <id of f>
ci_run() {
  mkdir -p "$SANDBOX/artifact"
  printf '#!/bin/sh\necho "CI agent-queue"\n' >"$SANDBOX/artifact/agent-queue"
  printf '%s\nf %s\n' "$1" "$2" >"$SANDBOX/artifact/fleet-bin.ids"
  cat >"$SANDBOX/bin/gh" <<'STUB'
#!/bin/sh
printf 'gh %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
case "$*" in
  *'workflows/tests.yml/runs?'*) echo 7 ;;
  *'runs/7/artifacts?name=fleet-bin'*) echo 70 ;;
  'run download 7 '*) while [ "$1" != -D ]; do shift; done; mkdir -p "$2" && cp "$SANDBOX"/artifact/* "$2/" ;;
esac
STUB
  chmod +x "$SANDBOX/bin/gh"
}

f_at_main() { git -C "$SANDBOX/pub-up" rev-parse HEAD:f; }

compile_no() {
  export DOTFILES_MACHINE_ENV="$SANDBOX/machine.env"
  echo DOTFILES_COMPILE=no >"$DOTFILES_MACHINE_ENV"
}

@test "a pass installs CI's build of the merged commit and runs no cargo, with or without DOTFILES_COMPILE=no" {
  rust_tool fleet agent-queue 500 front
  touch "$SANDBOX/cargo.builds"
  merge pub v2
  ci_run "$(uname -m)" "$(f_at_main)"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line "~: installed agent-queue (CI's build)"
  assert_equal "$(cat "$PUB/f")" v2
  run "$PUB/.local/src/target/release/agent-queue"
  assert_output 'CI agent-queue'
  run ! grep -q '^cargo ' "$NOTES_FIXTURE/calls.log"
  # a later commit with the same inputs takes the kept copy: nothing is downloaded again
  : >"$NOTES_FIXTURE/calls.log"
  compile_no
  add_upstream pub other x
  run "$PULL" --now "$PUB"
  assert_success
  run ! grep -qE '^(cargo|gh run download) ' "$NOTES_FIXTURE/calls.log"
}

@test "with DOTFILES_COMPILE=no a commit CI has no build of moves the checkout, keeps the binary, says why and runs no cargo" {
  rust_tool fleet agent-queue 500 front
  touch "$SANDBOX/cargo.builds"
  compile_no
  merge pub v2
  ci_run "$(uname -m)" 0123456789012345678901234567890123456789
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --regexp '^~: agent-queue not updated to [0-9a-f]{8}, the binary on disk stays: run 7 built other inputs than [0-9a-f]{8} has, and this machine compiles nothing$'
  assert_equal "$(cat "$PUB/f")" v2
  [ ! -s "$PUB/.local/src/target/release/agent-queue" ]
  run ! grep -q '^cargo ' "$NOTES_FIXTURE/calls.log"

  # NEGATIVE CONTROL: the same miss on a machine that compiles builds it with cargo
  rm "$DOTFILES_MACHINE_ENV"
  merge pub v3
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: rebuilt agent-queue (cargo build --release)'
}

@test "a build for another architecture is never installed" {
  rust_tool fleet agent-queue 500 front
  compile_no
  merge pub v2
  ci_run sparc64 "$(f_at_main)"
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --partial 'the binary on disk stays: run 7 built other inputs'
  [ ! -s "$PUB/.local/src/target/release/agent-queue" ]
}

@test "the after round compiles nothing either with DOTFILES_COMPILE=no, and downloads nothing for a tool CI does not publish" {
  rust_tool agent-web agent-web 500
  rm "$PUB/.local/src/target/release/agent-web"
  touch "$SANDBOX/cargo.builds"
  compile_no
  ci_run "$(uname -m)" "$(f_at_main)"
  run "$PULL" --after-round
  assert_success
  assert_line --partial 'agent-web not updated to '
  assert_line --partial 'CI publishes no agent-web, and this machine compiles nothing'
  run ! grep -qE '^(cargo|gh) ' "$NOTES_FIXTURE/calls.log"
}
