#!/usr/bin/env bats
# tests/rust-changed.sh --deps: direct crate picks, transitive reverse workspace dependents, and
# fail-open on Rust CI harness files or unreadable manifests.

bats_require_minimum_version 1.5.0

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  REPO="$(cd "$BATS_TEST_DIRNAME/../.." && pwd -P)"
}

@test "non-Rust paths print nothing under --deps" {
  run bash -c 'printf "%s\n" README.md docs/foo.md .local/bin/other | "$1/tests/rust-changed.sh" --deps' _ "$REPO"
  assert_success
  assert_output ''
}

@test "a leaf crate picks only itself under --deps" {
  run bash -c 'printf "%s\n" .local/src/notes-cli/src/main.rs | "$1/tests/rust-changed.sh" --deps' _ "$REPO"
  assert_success
  assert_output '.local/src/notes-cli'
}

@test "a shared crate picks itself and its transitive reverse workspace dependents" {
  run bash -c 'printf "%s\n" .local/src/timebox-core/src/lib.rs | "$1/tests/rust-changed.sh" --deps' _ "$REPO"
  assert_success
  assert_output $'.local/src/timebox\n.local/src/timebox-core'

  run bash -c 'printf "%s\n" .local/src/hub-core/src/lib.rs | "$1/tests/rust-changed.sh" --deps' _ "$REPO"
  assert_success
  assert_line '.local/src/hub-core'
  assert_line '.local/src/agent-web'
  assert_line '.local/src/hub-tui'
  assert_line '.local/src/kblab'
  refute_line '.local/src/fleet'
  refute_line '.local/src/notes-cli'
  refute_line '.local/src/timebox'
}

@test "a Rust CI harness file fails open to every tracked crate under --deps" {
  local want
  want=$("$REPO/tests/rust-crates.sh")
  for f in tests/rust.sh tests/Dockerfile tests/cargo-ci.env .github/workflows/tests.yml tests/agent-web/phone/render.mjs; do
    run bash -c 'printf "%s\n" "$2" | "$1/tests/rust-changed.sh" --deps' _ "$REPO" "$f"
    assert_success
    assert_output "$want"
  done
}

@test "without --deps, only direct crates are returned" {
  run bash -c 'printf "%s\n" .local/src/timebox-core/src/lib.rs | "$1/tests/rust-changed.sh"' _ "$REPO"
  assert_success
  assert_output '.local/src/timebox-core'
}

@test "negative control: an unreadable crate Cargo.toml exits non-zero under --deps so CI fails open" {
  local w="$BATS_TEST_TMPDIR/w"
  mkdir -p "$w/tests" "$w/.local/src/a" "$w/.local/src/b"
  cp "$REPO/tests/rust-changed.sh" "$w/tests/"
  printf '#!/usr/bin/env bash\nprintf ".local/src/a\\n.local/src/b\\n"\n' >"$w/tests/rust-crates.sh"
  chmod +x "$w/tests/rust-crates.sh"
  : >"$w/tests/rust-inputs.txt"
  printf '[package]\nname = "a"\n' >"$w/.local/src/a/Cargo.toml"
  # .local/src/b/Cargo.toml is missing on purpose.
  run bash -c 'printf ".local/src/a/src/lib.rs\n" | "$1/tests/rust-changed.sh" --deps' _ "$w"
  assert_failure
  assert_output --partial 'cannot read .local/src/b/Cargo.toml'
}
