#!/usr/bin/env bats
# .github/actions/fleet-bin/fleet-bin.sh: the key the fleet fronts are kept under in the LAN registry
# (ar-9054), held (whether it holds them, ar-11871), and a fetch that fails loudly when the registry has no exact copy or cannot be reached. No registry runs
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

@test "inputs and fronts list paths under the repo, the fifteen fronts by name" {
  run "$SUBJECT" inputs
  assert_success
  assert_line tests/rust-toolchain
  # The opt level is in it: without it a changed setting restores the old profile's fronts (ar-10772).
  assert_line tests/cargo-ci.env
  assert_line .local/src/fleet
  run "$SUBJECT" fronts
  assert_success
  assert_equal "${#lines[@]}" 15
  assert_line .local/src/target/release/agent-core
  assert_line .local/src/target/release/agent-land
  assert_line .local/src/target/release/agent-usage
  assert_line .local/src/target/release/agentctl-session-outcomes
  assert_line .local/src/target/release/day-log
  assert_line .local/src/target/release/fleet-bench
  assert_line .local/src/target/release/fleet-dispatch
  assert_line .local/src/target/release/fleet-forge
  assert_line .local/src/target/release/judge-eval
  assert_line .local/src/target/release/release-state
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
  chmod +x "$BATS_TEST_TMPDIR/bin/curl"
  export REGISTRY=registry.test:1 PASSWORD=x RUNNER_TEMP="$BATS_TEST_TMPDIR" PATH="$BATS_TEST_TMPDIR/bin:$PATH"
  run "$SUBJECT" fetch "$REPO" fleet-bench
  assert_failure 1
  assert_output --partial '::error::fleet-bin: the registry holds no fronts for'
  assert_output --partial "$(key)"
  refute_output --partial 'could not read'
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

# registry_stub <tag>...: a curl that answers tags/list with these tags (none: a 404, a registry with no
# repo yet), the manifest of any tag with $LAYER's digest, and its blob with $LAYER, or with $SERVE when
# set (a corrupt copy).
registry_stub() {
  mkdir -p "$BATS_TEST_TMPDIR/bin"
  {
    echo '#!/usr/bin/env bash'
    echo 'out= url=; while [ $# -gt 0 ]; do case $1 in -o) out=$2; shift ;; http*) url=$1 ;; esac; shift; done'
    echo 'case $url in'
    echo '  */manifests/*) printf "{\"layers\":[{\"digest\":\"sha256:%s\"}]}" "$(sha256sum "$LAYER" | cut -d" " -f1)" >"$out"; exit 0 ;;'
    echo '  */blobs/*) cp "${SERVE:-$LAYER}" "$out"; exit 0 ;;'
    echo '  */tags/list) ;;'
    echo '  *) echo "curl: (22) unexpected $url" >&2; exit 22 ;;'
    echo 'esac'
    if [ $# -eq 0 ]; then
      echo 'printf 404'
    else
      printf "printf '{\"tags\":[%s]}' >\"\$out\"; printf 200\n" "$(printf '"%s",' "$@" | sed 's/,$//')"
    fi
  } >"$BATS_TEST_TMPDIR/bin/curl"
  chmod +x "$BATS_TEST_TMPDIR/bin/curl"
  mkdir -p "$BATS_TEST_TMPDIR/layer/.local/src/target/release"
  echo front >"$BATS_TEST_TMPDIR/layer/.local/src/target/release/fleet-bench"
  tar -C "$BATS_TEST_TMPDIR/layer" -czf "$BATS_TEST_TMPDIR/layer.tgz" .local
  export LAYER="$BATS_TEST_TMPDIR/layer.tgz"
  export REGISTRY=registry.test:1 PASSWORD=x RUNNER_TEMP="$BATS_TEST_TMPDIR" PATH="$BATS_TEST_TMPDIR/bin:$PATH"
}

# tag_of <key>: the tag cargo-cache.sh saves a key with no restore-keys under (its h16 of each).
tag_of() { echo "$(printf '' | sha256sum | cut -c1-16)-20261228T153600Z-$(printf '%s' "$1" | sha256sum | cut -c1-16)"; }

@test "held says whether the registry holds HEAD's fronts whole, leaving the checkout as it was (ar-11871)" {
  local k other
  k=$(key)
  registry_stub "$(tag_of "$k")"
  run "$SUBJECT" held "$REPO"
  assert_success
  assert_output --partial "the registry holds the fronts for $(git -C "$REPO" rev-parse --short HEAD) ($k)"
  [ ! -e "$REPO/.local/src/target" ] || fail "held unpacked the fronts into the checkout"
  # A tag whose layer does not match its digest is no copy: fetch would fail on it too.
  echo corrupt >"$BATS_TEST_TMPDIR/corrupt"
  SERVE="$BATS_TEST_TMPDIR/corrupt" run "$SUBJECT" held "$REPO"
  assert_failure 1
  assert_output --partial "the copy for $k did not restore"
  # The tip a merge around the queue pushed: a crate edit moves the key past the stored copy.
  echo '// around the queue' >>"$REPO/.local/src/fleet/src/main.rs"
  commit around
  other=$(key)
  run "$SUBJECT" held "$REPO"
  assert_failure 1
  assert_output --partial "the registry holds no fronts for $(git -C "$REPO" rev-parse --short HEAD) ($other)"
  registry_stub
  run "$SUBJECT" held "$REPO"
  assert_failure 1
  assert_output --partial 'holds no fronts'
  run git -C "$REPO" status --porcelain
  assert_output ''
  run find "$RUNNER_TEMP" -maxdepth 1 -name 'fleet-bin-held.*'
  assert_output ''
}

@test "held tells a registry it cannot read from one with no copy, and a bad call is a usage error" {
  export REGISTRY=127.0.0.1:1 PASSWORD=x RUNNER_TEMP="$BATS_TEST_TMPDIR" RUNNER_NAME=seat-1
  run "$SUBJECT" held "$REPO"
  assert_failure 3
  assert_output --partial '::error::fleet-bin: runner seat-1 could not read the fronts of'
  assert_output --partial 'from the LAN registry 127.0.0.1:1'
  assert_output --partial 'curl: (7)'
  run find "$RUNNER_TEMP" -maxdepth 1 \( -name 'fleet-bin.*' -o -name 'cargo-cache.*' \)
  assert_output ''
  # An empty password is no answer either: a 1 would start a run that cannot save.
  PASSWORD='' run "$SUBJECT" held "$REPO"
  assert_failure 3
  assert_output --partial 'REGISTRY and PASSWORD must both be set'
  run "$SUBJECT" held
  assert_failure 2
  run "$SUBJECT" held "$REPO" extra
  assert_failure 2
}

# main_fronts_ok <workflow>: main-fronts.yml runs on each push to main, asks held of the pushed tip, and
# starts tests.yml on main on a miss (exit 1) alone; a registry it cannot read fails the job.
main_fronts_ok() {
  local wf=$1 case_body miss_arm
  { grep -qE '^  push:$' "$wf" && grep -qF 'branches: [main]' "$wf"; } || { echo "no push trigger on main"; return 1; }
  grep -qF '.github/actions/fleet-bin/fleet-bin.sh held . || rc=$?' "$wf" || { echo "does not ask held of the checkout"; return 1; }
  grep -qE '^  actions: write' "$wf" || { echo "no actions: write for the dispatch"; return 1; }
  case_body=$(sed -n '/case \$rc in/,/esac/p' "$wf")
  miss_arm=$(grep -A2 -E '^ +1\)$' <<<"$case_body")
  [[ $miss_arm == *'gh workflow run tests.yml --ref main'* ]] || { echo "a miss does not start tests.yml on main"; return 1; }
  grep -qE '^ +\*\) exit 1 ;;$' <<<"$case_body" || { echo "a dead registry does not fail the job"; return 1; }
  [ "$(grep -cE '^ +gh workflow run' "$wf")" -eq 1 ] || { echo "tests.yml is started outside the miss case"; return 1; }
}

@test "a push to main that left no fronts starts the tests.yml run that stores them (ar-11871)" {
  local wf="$BATS_TEST_DIRNAME/../../.github/workflows/main-fronts.yml"
  run main_fronts_ok "$wf"
  assert_success
  # The run it starts stores them: queue-bin-save runs on every tests.yml event but a pull request.
  grep -qE '^  workflow_dispatch:' "$BATS_TEST_DIRNAME/../../.github/workflows/tests.yml"
  # Negative controls: no dispatch on a miss, and a dead registry passed as a miss.
  sed '/gh workflow run tests.yml/d' "$wf" >"$BATS_TEST_TMPDIR/nodispatch.yml"
  run main_fronts_ok "$BATS_TEST_TMPDIR/nodispatch.yml"
  assert_failure
  assert_output 'a miss does not start tests.yml on main'
  sed 's/^\( *\)\*) exit 1 ;;$/\1*) ;;/' "$wf" >"$BATS_TEST_TMPDIR/deadok.yml"
  run main_fronts_ok "$BATS_TEST_TMPDIR/deadok.yml"
  assert_failure
  assert_output 'a dead registry does not fail the job'
}
