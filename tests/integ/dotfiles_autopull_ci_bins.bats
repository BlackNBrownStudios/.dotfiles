#!/usr/bin/env bats
# dotfiles-autopull installs the binaries CI built for a commit (lib/ci-bins.sh), and a machine whose machine.env says
# DOTFILES_COMPILE=no never runs cargo: on 2026-12-30 each merge had the workstation compile what CI had just built.

bats_require_minimum_version 1.5.0

load 'dotfiles_autopull'

# inputs: origin's main lists f as a file the Rust reads, so each merge of f is another deploy build
inputs() { add_upstream pub tests/rust-inputs.txt 'fleet f'; }

# ci_built <bin>: gh has CI's deploy build of origin's main, holding <bin>, from run 7 of the merge queue
ci_built() {
  local key
  key=$(. "$BATS_TEST_DIRNAME/../../.local/lib/crate-links.sh" && deploy_key "$SANDBOX/pub-up" HEAD)
  rm -rf "$SANDBOX/artifact" && mkdir -p "$SANDBOX/artifact/deploy-bin-$key"
  printf '#!/bin/sh\necho "CI %s"\n' "$1" >"$SANDBOX/artifact/deploy-bin-$key/$1"
}

# ci_run <head branch> <head repository id> [commit]: the run gh's artifacts came from, of f's first commit by default
ci_run() {
  jq -n --arg b "$1" --argjson r "$2" --arg c "${3:-$(git -C "$SANDBOX/pub-up" rev-list --max-parents=0 HEAD)}" '{artifacts: [{expired: false, workflow_run: {id: 7, head_sha: $c, repository_id: 1, head_repository_id: $r, head_branch: $b}}]}' >"$SANDBOX/artifacts.json"
}

setup_gh() {
  ci_run gh-readonly-queue/main/pr-1-abc 1
  cat >"$SANDBOX/bin/gh" <<'STUB'
#!/bin/bash
printf 'gh %s\n' "$*" >>"$NOTES_FIXTURE/calls.log"
case "$*" in
  'api repos/'*'/actions/artifacts?name=deploy-bin-'*)
    name=${2#*name=} name=${name%%&*}
    [ ! -d "$SANDBOX/artifact/$name" ] || jq -r "$4" "$SANDBOX/artifacts.json" ;;
  'run download 7 '*)
    while [ $# -gt 0 ]; do case $1 in -n) name=$2 ;; -D) dir=$2 ;; esac; shift; done
    mkdir -p "$dir" && cp "$SANDBOX/artifact/$name"/* "$dir/" ;;
esac
STUB
  chmod +x "$SANDBOX/bin/gh"
}

compile_no() {
  export DOTFILES_MACHINE_ENV="$SANDBOX/machine.env"
  echo DOTFILES_COMPILE=no >"$DOTFILES_MACHINE_ENV"
}

@test "a pass installs CI's build of the merged commit and runs no cargo, and asks once for each build" {
  rust_tool fleet agent-queue 500 front
  inputs
  setup_gh
  merge pub v2
  ci_built agent-queue
  run "$PULL" --now "$PUB"
  assert_success
  assert_line "~: installed agent-queue (CI's build)"
  assert_equal "$(cat "$PUB/f")" v2
  run "$PUB/.local/src/target/release/agent-queue"
  assert_output 'CI agent-queue'
  run ! grep -q '^cargo ' "$NOTES_FIXTURE/calls.log"
  # a later commit with the same Rust takes the kept build: gh is not asked
  : >"$NOTES_FIXTURE/calls.log"
  add_upstream pub other x
  run "$PULL" --now "$PUB"
  assert_success
  assert_equal "$(cat "$PUB/other")" x
  run grep -E '^(cargo|gh (api|run)) ' "$NOTES_FIXTURE/calls.log"
  refute_output
}

@test "with DOTFILES_COMPILE=no and no build yet the checkout stays on its old head, and moves once CI has one" {
  rust_tool fleet agent-queue 500 front
  inputs
  setup_gh
  compile_no
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --regexp "main stays at [0-9a-f]{8} until CI's build of [0-9a-f]{8} can be installed \\(CI has no build of it yet\\)\$"
  assert_equal "$(cat "$PUB/f")" v1
  run ! grep -q '^cargo ' "$NOTES_FIXTURE/calls.log"
  ci_built agent-queue
  run "$PULL" --now "$PUB"
  assert_success
  assert_equal "$(cat "$PUB/f")" v2
  run "$PUB/.local/src/target/release/agent-queue"
  assert_output 'CI agent-queue'
}

# NEGATIVE CONTROL of the hold: a machine that compiles builds it and moves
@test "a machine that compiles builds with cargo what CI has not built, and moves" {
  rust_tool fleet agent-queue 500 front
  touch "$SANDBOX/cargo.builds"
  inputs
  setup_gh
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_success
  assert_line '~: rebuilt agent-queue (cargo build --release)'
  assert_equal "$(cat "$PUB/f")" v2
  # the log says why it was not CI's
  run grep -rhF 'cargo builds agent-queue at' "$XDG_CACHE_HOME/dotfiles-autopull/autopull.log"
  assert_output --partial 'CI has no build of it yet'
}

@test "an artifact by the right name from a pull request's run, or a fork's branch named main, or a queue run thrown out, is not installed" {
  rust_tool fleet agent-queue 500 front
  inputs
  setup_gh
  compile_no
  merge pub v2
  ci_built agent-queue
  ci_run fix/x 1
  run "$PULL" --now "$PUB"
  assert_line --partial 'CI has no build of it yet'
  ci_run main 2
  run "$PULL" --now "$PUB"
  assert_line --partial 'CI has no build of it yet'
  # a queue run of a pull request that never reached main
  ci_run gh-readonly-queue/main/pr-2-abc 1 "$(git -C "$PUB" commit-tree -m thrown-out 'HEAD^{tree}')"
  run "$PULL" --now "$PUB"
  assert_line --partial 'CI has no build of it yet'
  assert_equal "$(cat "$PUB/f")" v1
  run ! grep -q '^gh run download ' "$NOTES_FIXTURE/calls.log"
}

@test "CI's build in place of cargo's drops cargo's stamp, so a return to the old Rust is built again" {
  rust_tool fleet agent-queue 500 front
  touch "$SANDBOX/cargo.builds"
  inputs
  setup_gh
  merge pub v2
  "$PULL" --now "$PUB"
  merge pub v3
  ci_built agent-queue
  run "$PULL" --now "$PUB"
  assert_line "~: installed agent-queue (CI's build)"
  merge pub v2
  run "$PULL" --now "$PUB"
  assert_line '~: rebuilt agent-queue (cargo build --release)'
}

# no_load <ldd line>: ldd here answers it for CI's build
no_load() {
  printf '#!/bin/sh\ncat <<"E"\n%s\nE\n' "$1" >"$SANDBOX/bin/ldd"
  chmod +x "$SANDBOX/bin/ldd"
}

@test "a build that does not load here is not installed or downloaded again, and is once what it lacks is there" {
  rust_tool fleet agent-queue 500 front
  inputs
  setup_gh
  compile_no
  merge pub v2
  ci_built agent-queue
  no_load "agent-queue: /usr/lib/libc.so.6: version \`GLIBC_2.99' not found (required by agent-queue)"
  run "$PULL" --now "$PUB"
  assert_line --partial "CI's build does not load on this machine: GLIBC_2.99' not found"
  assert_equal "$(cat "$PUB/f")" v1
  : >"$NOTES_FIXTURE/calls.log"
  no_load '        libssl.so.3 => not found'
  run "$PULL" --now "$PUB"
  assert_line --partial "CI's build does not load on this machine: libssl.so.3 => not found"
  no_load '        libssl.so.3 => /usr/lib/libssl.so.3 (0x00007f)'
  run "$PULL" --now "$PUB"
  assert_line "~: installed agent-queue (CI's build)"
  assert_equal "$(cat "$PUB/f")" v2
  run ! grep -q '^gh run download ' "$NOTES_FIXTURE/calls.log"
}

@test "with DOTFILES_COMPILE=no a build that lacks a staged tool holds the checkout and names the tool" {
  rust_tool fleet agent-queue 500 front
  inputs
  setup_gh
  compile_no
  merge pub v2
  ci_built other-tool
  run "$PULL" --now "$PUB"
  assert_line --regexp "main stays at .* \\(CI's build has no agent-queue\\)\$"
  assert_equal "$(cat "$PUB/f")" v1
}

@test "with DOTFILES_COMPILE=no a local file a restore would clear does not let the checkout move without CI's build" {
  rust_tool fleet agent-queue 500 front
  inputs
  setup_gh
  compile_no
  merge pub v2
  echo v2 >"$PUB/f" # already the upstream's bytes, so the merge restores it and goes through
  local head
  head=$(head_of "$PUB")
  run "$PULL" --now "$PUB"
  assert_success
  assert_line --partial "until CI's build of"
  assert_equal "$(head_of "$PUB")" "$head"
  # NEGATIVE CONTROL: with the build there it moves
  ci_built agent-queue
  run "$PULL" --now "$PUB"
  assert_success
  assert_equal "$(head_of "$PUB")" "$(head_of "$SANDBOX/pub-up")"
}
