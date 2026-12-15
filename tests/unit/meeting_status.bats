#!/usr/bin/env bats
# meeting-status (.local/src/meeting-status): the Swift EventKit helper is macOS-only, so CI runs its
# build.sh against a stub swiftc and reads the source for the output contract the bar parses (ar-8996).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SRC="$BATS_TEST_DIRNAME/../../.local/src/meeting-status"
  # A copy: build.sh writes the binary beside itself, and a test must not write into the checkout.
  T="$BATS_TEST_TMPDIR/ms"
  cp -r "$SRC" "$T"
  export HOME="$BATS_TEST_TMPDIR/home"
  mkdir -p "$HOME" "$BATS_TEST_TMPDIR/bin"
  export PATH="$BATS_TEST_TMPDIR/bin:$PATH"
}

@test "build.sh compiles the swift file with swiftc -O and links the binary into ~/.local/bin" {
  printf '#!/bin/sh\nprintf "%%s\\n" "$*" > "%s/swiftc.args"\nwhile [ $# -gt 0 ]; do [ "$1" = -o ] && : > "$2" && chmod +x "$2"; shift; done\n' "$BATS_TEST_TMPDIR" >"$BATS_TEST_TMPDIR/bin/swiftc"
  chmod +x "$BATS_TEST_TMPDIR/bin/swiftc"
  run bash "$T/build.sh"
  assert_success
  assert_output "built + linked: $HOME/.local/bin/meeting-status"
  run cat "$BATS_TEST_TMPDIR/swiftc.args"
  assert_output "-O $T/meeting-status.swift -o $T/meeting-status"
  run readlink "$HOME/.local/bin/meeting-status"
  assert_output "$T/meeting-status"
}

@test "a failed compile stops build.sh before anything is linked" {
  printf '#!/bin/sh\necho "swiftc: boom" >&2\nexit 1\n' >"$BATS_TEST_TMPDIR/bin/swiftc"
  chmod +x "$BATS_TEST_TMPDIR/bin/swiftc"
  run bash "$T/build.sh"
  assert_failure 1
  assert_output --partial 'swiftc: boom'
  assert [ ! -e "$HOME/.local/bin/meeting-status" ]
}

@test "the source still emits each line kind (ERR, TIMED, ALLDAY, NONE) and its no-access ERR; field layout is not run here" {
  for kind in ERR TIMED ALLDAY NONE; do
    run grep -F "emit(\"$kind" "$SRC/meeting-status.swift"
    assert_success
  done
  run grep -n 'no cal access' "$SRC/meeting-status.swift"
  assert_success
}
