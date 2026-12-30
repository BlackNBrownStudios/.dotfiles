#!/usr/bin/env bats
# .github/actions/fleet-bin/fleet-bin.sh: the key the fleet fronts are kept under in the LAN registry
# (ar-9054), and a fetch that fails loudly when the registry has no exact copy or cannot be reached. No registry runs
# here: the dead one is a closed loopback port.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SUBJECT="$BATS_TEST_DIRNAME/../../.github/actions/fleet-bin/fleet-bin.sh"
  REPO="$BATS_TEST_TMPDIR/repo"
  git init -q -b main "$REPO"
  git -C "$REPO" config user.email t@t
  git -C "$REPO" config user.name t
  mkdir -p "$REPO/tests" "$REPO/.local/src/fleet/src" "$REPO/docs"
  echo 1.90 >"$REPO/tests/rust-toolchain"
  echo 'fn main() {}' >"$REPO/.local/src/fleet/src/main.rs"
  echo readme >"$REPO/docs/README.md"
  commit base
}

commit() { git -C "$REPO" add -A && git -C "$REPO" commit -q -m "$1"; }
key() { (cd "$REPO" && "$SUBJECT" key "$@"); }
base_key() { (cd "$REPO" && "$SUBJECT" base-key "$@"); }

@test "inputs list paths under the repo, sorted, one a line" {
  run "$SUBJECT" inputs
  assert_success
  assert_line tests/rust-toolchain
  # The opt level is in it: without it a changed setting restores the old profile's fronts (ar-10772).
  assert_line tests/cargo-ci.env
  assert_line .local/src/fleet
  assert_equal "$output" "$(LC_ALL=C sort -u <<<"$output")"
}

@test "fronts are the fleet crate's [[bin]] names, and a Cargo.toml with none is an error, not an empty list" {
  local co="$BATS_TEST_TMPDIR/co" toml="$BATS_TEST_DIRNAME/../../.local/src/fleet/Cargo.toml" want
  want=$(python3 -I -c 'import sys, tomllib
for n in sorted(b["name"] for b in tomllib.load(open(sys.argv[1], "rb"))["bin"]):
    print(".local/src/target/release/" + n)' "$toml")
  run "$SUBJECT" fronts
  assert_success
  assert_output "$want"
  # A front added to the crate is listed with no other edit; the package name and a dependency are not.
  git init -q -b main "$co" && git -C "$co" config user.email t@t && git -C "$co" config user.name t
  mkdir -p "$co/.github/actions/fleet-bin" "$co/.local/src/fleet"
  cp "$SUBJECT" "$co/.github/actions/fleet-bin/"
  printf '[package]\nname = "fleet"\n\n[[bin]]\nname = "new-front"\npath = "a.rs"\n\n[[test]]\nname = "t"\n' >"$co/.local/src/fleet/Cargo.toml"
  git -C "$co" add -A && git -C "$co" commit -q -m fronts
  run "$co/.github/actions/fleet-bin/fleet-bin.sh" fronts
  assert_success
  assert_output .local/src/target/release/new-front
  printf '[package]\nname = "fleet"\n' >"$co/.local/src/fleet/Cargo.toml"
  git -C "$co" add -A && git -C "$co" commit -q -m none
  run "$co/.github/actions/fleet-bin/fleet-bin.sh" fronts
  assert_failure 1
  assert_output --partial 'no [[bin]] name read'
}

@test "fronts read the crate's Cargo.toml from HEAD, so main-fronts' sparse checkout of .github/actions lists them" {
  local co="$BATS_TEST_TMPDIR/sparse"
  git init -q -b main "$co"
  mkdir -p "$co/.github/actions/fleet-bin" "$co/.local/src/fleet"
  cp "$SUBJECT" "$co/.github/actions/fleet-bin/"
  printf '[package]\nname = "fleet"\n\n[[bin]]\nname = "new-front"\npath = "a.rs"\n' >"$co/.local/src/fleet/Cargo.toml"
  git -C "$co" add -A && git -C "$co" -c user.email=t@t -c user.name=t commit -q -m fronts
  rm "$co/.local/src/fleet/Cargo.toml"
  # The listed fronts are the check, so stderr is dropped: a base that reads the working tree fails on what it lists.
  run bash -c '"$1" fronts 2>/dev/null' _ "$co/.github/actions/fleet-bin/fleet-bin.sh"
  assert_output .local/src/target/release/new-front
  assert_success
}

@test "the key holds across a commit outside the inputs and moves on an input's change or arrival" {
  local k0 k1
  k0=$(key)
  [[ $k0 =~ ^fleet-bin-[0-9a-f]{32}$ ]]
  echo more >>"$REPO/docs/README.md"
  commit docs
  assert_equal "$(key)" "$k0"
  assert_equal "$(key HEAD~1)" "$k0"
  # Negative controls: a crate edit moves it, and so does an input that was missing before.
  echo '// x' >>"$REPO/.local/src/fleet/src/main.rs"
  commit crate
  k1=$(key)
  [ "$k1" != "$k0" ]
  mkdir -p "$REPO/.config/agent-panel"
  echo x >"$REPO/.config/agent-panel/a.conf"
  commit panel
  [ "$(key)" != "$k1" ]
  run key nosuchrev
  assert_failure 1
  assert_output --partial 'nosuchrev is not a commit'
}

@test "fetch from a registry that answers with no copy says the registry holds no fronts" {
  # A curl stub stands in for a registry with no repo yet: tags/list answers 404.
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  printf '#!/bin/sh\nprintf 404\n' >"$BATS_TEST_TMPDIR/bin/curl"
  printf '#!/bin/sh\necho "$1" >>"%s/slept"\n' "$BATS_TEST_TMPDIR" >"$BATS_TEST_TMPDIR/bin/sleep"
  chmod +x "$BATS_TEST_TMPDIR/bin/curl" "$BATS_TEST_TMPDIR/bin/sleep"
  export REGISTRY=registry.test:1 PASSWORD=x RUNNER_TEMP="$BATS_TEST_TMPDIR" PATH="$BATS_TEST_TMPDIR/bin:$PATH"
  run "$SUBJECT" fetch "$REPO" fleet-bench
  assert_failure 1
  assert_output --partial '::error::fleet-bin: the registry holds no fronts for'
  assert_output --partial "$(key)"
  refute_output --partial 'could not read'
  # bounded: it asked again for a key main-fronts.yml may still be saving, then gave up
  assert_equal "$(grep -c . "$BATS_TEST_TMPDIR/slept")" 15
}

@test "fetch for fail-before's merge base that misses names a whole rerun, not a dispatch on main" {
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  printf '#!/bin/sh\nprintf 404\n' >"$BATS_TEST_TMPDIR/bin/curl"
  printf '#!/bin/sh\nexit 0\n' >"$BATS_TEST_TMPDIR/bin/sleep"
  chmod +x "$BATS_TEST_TMPDIR/bin/curl" "$BATS_TEST_TMPDIR/bin/sleep"
  export REGISTRY=registry.test:1 PASSWORD=x RUNNER_TEMP="$BATS_TEST_TMPDIR" PATH="$BATS_TEST_TMPDIR/bin:$PATH"
  FLEET_BIN_MERGE_BASE=true GITHUB_RUN_ID=4242 run "$SUBJECT" fetch "$REPO" agent-queue
  assert_failure 1
  assert_output --partial '::error::fleet-bin: the registry holds no fronts for'
  assert_output --partial 'gh run rerun 4242'
  refute_output --partial 'starts tests.yml on main'
}

@test "the fail-before step passes merge-base to the action, which exports it to fleet-bin.sh" {
  grep -q 'FLEET_BIN_MERGE_BASE: ${{ inputs.merge-base }}' "$BATS_TEST_DIRNAME/../../.github/actions/fleet-bin/action.yml"
  run grep -A6 'uses: ./base/.github/actions/fleet-bin' "$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
  assert_output --partial 'merge-base: true'
}

@test "fetch waits for fronts main-fronts.yml is still saving, and takes them once they land" {
  local act="$BATS_TEST_TMPDIR/actions" n="$BATS_TEST_TMPDIR/asked"
  mkdir -p "$BATS_TEST_TMPDIR/bin" "$act/fleet-bin" "$act/cargo-cache" "$REPO/.local/src/target/release"
  cp "$SUBJECT" "$act/fleet-bin/"
  # The cache answers no copy twice, then a hit.
  printf '#!/bin/sh\necho x >>"%s"\n[ "$(grep -c x "%s")" -lt 3 ] || echo cache-hit=true >>"$GITHUB_OUTPUT"\n' "$n" "$n" >"$act/cargo-cache/cargo-cache.sh"
  printf '#!/bin/sh\nexit 0\n' >"$BATS_TEST_TMPDIR/bin/sleep"
  printf '#!/bin/sh\necho bench 1\n' >"$REPO/.local/src/target/release/fleet-bench"
  chmod +x "$act/cargo-cache/cargo-cache.sh" "$BATS_TEST_TMPDIR/bin/sleep" "$REPO/.local/src/target/release/fleet-bench"
  export REGISTRY=registry.test:1 PASSWORD=x RUNNER_TEMP="$BATS_TEST_TMPDIR" PATH="$BATS_TEST_TMPDIR/bin:$PATH"
  run "$act/fleet-bin/fleet-bin.sh" fetch "$REPO" fleet-bench
  assert_success
  assert_line 'bench 1'
  assert_equal "$(grep -c x "$n")" 3
}

@test "fetch from a registry it cannot reach names the runner and the cause, and a bad call is a usage error" {
  export REGISTRY=127.0.0.1:1 PASSWORD=x RUNNER_TEMP="$BATS_TEST_TMPDIR" RUNNER_NAME=seat-1
  run "$SUBJECT" fetch "$REPO" fleet-bench
  assert_failure 1
  assert_output --partial '::error::fleet-bin: runner seat-1 could not read the fronts for'
  assert_output --partial 'from the LAN registry 127.0.0.1:1: listing http://127.0.0.1:1/v2/kblab-ci/dotfiles/fleet-bin failed: curl: (7)'
  refute_output --partial 'holds no fronts'
  run find "$RUNNER_TEMP" -maxdepth 1 \( -name 'fleet-bin.*' -o -name 'cargo-cache.*' \)
  assert_output ''
  run "$SUBJECT" fetch "$REPO"
  assert_failure 2
  run "$SUBJECT" fetch
  assert_failure 2
  run "$SUBJECT" nope
  assert_failure 2
}

@test "base-key runs the rev's own fleet-bin.sh on the rev, and fails on a rev that has none (P199)" {
  run base_key HEAD
  assert_failure 1
  assert_output --partial 'has no fleet-bin.sh'
  mkdir -p "$REPO/.github/actions/fleet-bin"
  printf '#!/usr/bin/env bash\necho "own-$1-$(git rev-parse --short "$2")"\n' >"$REPO/.github/actions/fleet-bin/fleet-bin.sh"
  commit script
  run base_key HEAD
  assert_success
  assert_output "own-key-$(git -C "$REPO" rev-parse --short HEAD)"
  run base_key
  assert_failure 2
}

# main_fronts_ok <workflow>: main-fronts.yml runs on each push to main, and when the registry has no fronts
# for the pushed tip and no queue run tested it (a merge around the queue), it starts tests.yml on main,
# whose manual run saves them, and only then.
main_fronts_ok() {
  local wf=$1 step
  { grep -qE '^  push:$' "$wf" && grep -qF 'branches: [main]' "$wf"; } || { echo "no push trigger on main"; return 1; }
  grep -qE '^  actions: write' "$wf" || { echo "no actions: write for the dispatch"; return 1; }
  [ "$(grep -cE '^ +gh workflow run' "$wf")" -eq 1 ] || { echo "a merge around the queue does not start tests.yml on main"; return 1; }
  step=$(grep -B6 -E '^ +gh workflow run' "$wf")
  [[ $step == *"if: steps.bin.outputs.cache-hit != 'true' && steps.run.outputs.id == ''"* ]] || { echo "tests.yml is started outside a miss with no queue run"; return 1; }
  [[ $step == *'gh workflow run tests.yml --repo "$GITHUB_REPOSITORY" --ref main'* ]] || { echo "the dispatch is not tests.yml on main"; return 1; }
}

@test "a merge around the queue that left no fronts starts the tests.yml run that stores them (ar-11871)" {
  local wf="$BATS_TEST_DIRNAME/../../.github/workflows/main-fronts.yml"
  run main_fronts_ok "$wf"
  assert_success
  # The run it starts stores them: queue-bin-save saves on a manual run.
  grep -qE '^  workflow_dispatch:' "$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
  # Negative controls: no dispatch, and a dispatch on every miss, queue run or not.
  sed '/gh workflow run tests.yml/d' "$wf" >"$BATS_TEST_TMPDIR/nodispatch.yml"
  run main_fronts_ok "$BATS_TEST_TMPDIR/nodispatch.yml"
  assert_failure
  assert_output 'a merge around the queue does not start tests.yml on main'
  sed "s/ && steps.run.outputs.id == ''//" "$wf" >"$BATS_TEST_TMPDIR/always.yml"
  run main_fronts_ok "$BATS_TEST_TMPDIR/always.yml"
  assert_failure
  assert_output 'tests.yml is started outside a miss with no queue run'
}
