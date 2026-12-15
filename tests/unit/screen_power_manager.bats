#!/usr/bin/env bats
# screen_power_manager.sh (.local/src/systemd): xset off by day (05:00 to 22:59), on by night; xset and
# date are stubs, the hour comes from STUB_HOUR (ar-8996).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  SPM="$BATS_TEST_DIRNAME/../../.local/src/systemd/screen_power_manager/screen_power_manager.sh"
  BIN="$BATS_TEST_TMPDIR/bin"
  mkdir -p "$BIN"
  printf '#!/bin/sh\nprintf "xset %%s\\n" "$*" >> "%s/calls"\n' "$BATS_TEST_TMPDIR" >"$BIN/xset"
  printf '#!/bin/sh\n[ "$1" = +%%H ] && echo "$STUB_HOUR"\n' >"$BIN/date"
  chmod +x "$BIN/xset" "$BIN/date"
  export PATH="$BIN:$PATH"
}

@test "by day the screen saver and dpms go off" {
  for h in 05 12 22; do
    rm -f "$BATS_TEST_TMPDIR/calls"
    STUB_HOUR=$h run bash "$SPM"
    assert_success
    assert_output 'Screen saver and power saving features disabled'
    run cat "$BATS_TEST_TMPDIR/calls"
    assert_output $'xset s off\nxset -dpms'
  done
}

@test "by night they come on" {
  for h in 23 00 04; do
    rm -f "$BATS_TEST_TMPDIR/calls"
    STUB_HOUR=$h run bash "$SPM"
    assert_success
    assert_output 'Screen saver and power saving features enabled'
    run cat "$BATS_TEST_TMPDIR/calls"
    assert_output $'xset s on\nxset +dpms'
  done
}
