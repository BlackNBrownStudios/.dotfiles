#!/usr/bin/env bats
# tests/lint-native-symbols.py, the match behind tests/lint.sh rule 20: a Linux-only libc symbol declared with no
# cfg(target_os = "linux") on its item fails, since no macOS build links it (hc-2521: memfd_create in fleet's kept.rs
# held dotfiles-autopull on the mac-mini at 952c339d). Each case writes a small file, so the tree never decides one.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  LINT="$BATS_TEST_DIRNAME/../lint-native-symbols.py"
  SRC="$BATS_TEST_DIRNAME/../../.local/src/fleet/src"
  F="$BATS_TEST_TMPDIR/x.rs"
}

lint() { printf '%s\n' "$@" >"$F"; run python3 -I "$LINT" "$F"; }

@test "fleet's kept.rs declares memfd_create only under cfg(target_os = linux)" {
  run grep -B3 'fn memfd_create' "$SRC/kept.rs"
  assert_success
  assert_output --partial 'cfg(target_os = "linux")'
}

@test "the real tree declares no ungated Linux-only symbol" {
  run python3 -I "$LINT"
  assert_success
  assert_output ''
}

@test "the negative control: an ungated memfd_create fails, and gating it passes" {
  lint 'extern "C" {' '    fn memfd_create(n: i32) -> i32;' '}'
  assert_failure
  assert_output "$F:2: memfd_create"
  lint 'extern "C" {' '    #[cfg(target_os = "linux")]' '    fn memfd_create(n: i32) -> i32;' '}'
  assert_success
}

@test "a gate on the whole block passes, and a gate on an enclosing block does too" {
  lint '#[cfg(target_os = "linux")]' 'extern "C" {' '    fn inotify_init1(f: i32) -> i32;' '}'
  assert_success
  lint '#[cfg(target_os = "linux")]' '{' '    extern "C" {' '        fn mallopt(a: i32) -> i32;' '    }' '}'
  assert_success
}

@test "cfg(not(linux)) is no gate, a neighbour's gate is none, and a one-line block is read" {
  lint '#[cfg(not(target_os = "linux"))]' 'extern "C" {' '    fn memfd_create(n: i32) -> i32;' '}'
  assert_failure
  lint 'extern "C" {' '    #[cfg(target_os = "linux")]' '    fn inotify_init1(f: i32) -> i32;' '    fn memfd_create(n: i32) -> i32;' '}'
  assert_failure
  lint 'extern "C" { fn memfd_create(n: i32) -> i32; }'
  assert_failure
}

@test "--self-test passes" {
  run python3 -I "$LINT" --self-test
  assert_success
}
