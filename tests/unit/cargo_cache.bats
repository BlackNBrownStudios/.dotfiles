#!/usr/bin/env bats
# .github/actions/cargo-cache/cargo-cache.sh: the cargo cache in the LAN registry (ar-5867). Which
# tag a restore takes, the paths the Actions cache reads too, and that a registry that does not
# answer is a miss for a restore but a failure for a save. No registry runs here: the dead one is a
# closed loopback port.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SUBJECT="$BATS_TEST_DIRNAME/../../.github/actions/cargo-cache/cargo-cache.sh"
}

h16() { printf '%s' "$1" | sha256sum | cut -c1-16; }

@test "pick takes the key's newest tag, else the newest under the restore-keys, else none" {
  local k=cargo-target-Linux-t-l1 p=cargo-target-Linux-t- K P O tags
  K=$(h16 "$k") P=$(h16 "$p") O=$(h16 cargo-target-Linux-t-l0)
  # A tag of the key under another prefix still is the key; a tag off the pattern is no cache.
  tags="$P-20261101T000000Z-$K
$P-20261102T000000Z-$O
0000000000000000-20261103T000000Z-$K
$P-20261104T000000Z-$O
latest
$P-20261105T000000Z-${K}0"
  run "$SUBJECT" pick "$k" "$p" <<<"$tags"
  assert_success
  assert_output "0000000000000000-20261103T000000Z-$K exact"
  # Negative control: with the key's tags gone it is a restore-keys match, the prefix's newest.
  run "$SUBJECT" pick "$k" "$p" < <(grep -v -- "-$K\$" <<<"$tags")
  assert_success
  assert_output "$P-20261104T000000Z-$O prefix"
  run "$SUBJECT" pick "$k" cargo-target-Linux-u- < <(grep -v -- "-$K\$" <<<"$tags")
  assert_success
  assert_output ''
  run "$SUBJECT" pick "$k" "$p" </dev/null
  assert_success
  assert_output ''
}

@test "pick with empty restore-keys takes the exact key or nothing (the fleet-bin fetch)" {
  local k=fleet-bin-abc K O
  K=$(h16 "$k") O=$(h16 fleet-bin-old)
  run "$SUBJECT" pick "$k" '' <<<"$(h16 '')-20261101T000000Z-$K"
  assert_success
  assert_output "$(h16 '')-20261101T000000Z-$K exact"
  # Negative control: an older key's tag under the same empty prefix is not taken.
  run "$SUBJECT" pick "$k" '' <<<"$(h16 '')-20261102T000000Z-$O"
  assert_success
  assert_output ''
}

@test "paths lists what the cache holds, and an unknown mode is a usage error" {
  run "$SUBJECT" paths
  assert_success
  assert_output $'.cargo-ci/registry\n.cargo-ci/git\n.local/src/target\n.local/src/*/target'
  # CACHE_PATHS replaces them, blank lines dropped.
  CACHE_PATHS=$'a/b\n\n  \nc' run "$SUBJECT" paths
  assert_success
  assert_output $'a/b\nc'
  run "$SUBJECT" fetch
  assert_failure 2
}

@test "a registry that does not answer is a miss with a warning for a restore, and fails a save" {
  export GITHUB_OUTPUT="$BATS_TEST_TMPDIR/out" REGISTRY=127.0.0.1:1 PASSWORD=x KEY=k RESTORE_KEYS=p
  export RUNNER_TEMP="$BATS_TEST_TMPDIR" GITHUB_WORKSPACE="$BATS_TEST_TMPDIR/ws"
  mkdir -p "$GITHUB_WORKSPACE/.cargo-ci/registry"
  for mode in restore lookup; do
    : >"$GITHUB_OUTPUT"
    run "$SUBJECT" "$mode"
    assert_success
    assert_output --partial '::warning::cargo cache: registry miss, listing http://127.0.0.1:1/'
    assert_regex "$(sed -n 1p "$GITHUB_OUTPUT")" '^cache-miss=listing http://127\.0\.0\.1:1/v2/kblab-ci/dotfiles/cargo-target failed: curl: '
    assert_equal "$(sed -n 2p "$GITHUB_OUTPUT")" cache-hit=false
  done
  run "$SUBJECT" save
  assert_failure 1
  assert_output --partial '::error::'
  # Nothing is left in RUNNER_TEMP but what the test made.
  run find "$RUNNER_TEMP" -maxdepth 1 -name 'cargo-cache.*'
  assert_output ''
}
