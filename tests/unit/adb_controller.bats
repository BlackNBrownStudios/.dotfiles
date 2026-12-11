#!/usr/bin/env bats
# adb_controller.sh (.local/src/adb-controller): the fzf menu over one adb device. adb and fzf are stubs:
# adb answers `devices` and getprop from a fixture and logs every call, fzf picks the menu row named in
# $PICKS, so no device and no terminal are needed (ar-8996).

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ADBC="$(cd "$BATS_TEST_DIRNAME/../.." && pwd -P)/.local/src/adb-controller/adb_controller.sh"
  BARE="$BATS_TEST_TMPDIR/bare"   # the basics the script runs and nothing else: a host adb or fzf never answers
  FULL="$BATS_TEST_TMPDIR/full"   # the basics plus stub adb and fzf
  LOG="$BATS_TEST_TMPDIR/adb.log"
  mkdir -p "$BARE" "$FULL"
  # A new external command in the script or base_functions.sh must be added to this list too.
  for t in env bash dirname readlink grep awk wc cut tr cat sort sed head tail mv; do
    ln -s "$(command -v "$t")" "$BARE/$t"
    ln -s "$(command -v "$t")" "$FULL/$t"
  done
  cat >"$FULL/adb" <<STUB
#!/bin/sh
echo "adb \$*" >> "$LOG"
case "\$*" in
  devices) printf 'List of devices attached\n'; printf '%s\\n' "\$DEVICES" ;;
  *getprop\ ro.product.model) echo Pixel7 ;;
  *getprop\ ro.build.version.release) echo 14 ;;
  *dumpsys*) printf '  level: 90\n  status: 2\n' ;;
  *df\ -h*) printf 'Filesystem Size Used\n/dev/x 10G 1G\n' ;;
esac
exit 0
STUB
  # fzf: drain stdin, then answer with the device STUB_DEVICE for the device picker (told apart by its
  # prompt) and for the menu the next row of $PICKS (a tab-delimited key and label), quit once it is empty.
  PICKS="$BATS_TEST_TMPDIR/picks"
  cat >"$FULL/fzf" <<STUB
#!/bin/sh
cat >/dev/null
case "\$*" in
  *"Select device"*) printf '%s\tpicked\n' "\${STUB_DEVICE:-SER2}" ;;
  *) k=\$(head -1 "$PICKS" 2>/dev/null); tail -n +2 "$PICKS" > "$PICKS.n" 2>/dev/null; mv "$PICKS.n" "$PICKS" 2>/dev/null
     printf '%s\tx\n' "\${k:-quit}" ;;
esac
STUB
  chmod +x "$FULL/adb" "$FULL/fzf"
  export DEVICES=$'SER1\tdevice'
}

adbc() { PATH="$FULL" "$BASH" "$ADBC" "$@"; }

@test "--help prints the menu actions and exits 0 without touching adb" {
  run adbc --help
  assert_success
  assert_output --partial 'Usage: adb-ctrl [options]'
  assert_output --partial 'Wireless ADB'
  assert [ ! -s "$LOG" ]
}

@test "an unknown option prints the help and exits 1; --serial with no value fails" {
  run adbc --wat
  assert_failure 1
  assert_output --partial 'Unknown option: --wat'
  assert_output --partial 'Usage: adb-ctrl'
  run adbc --serial
  assert_failure
  assert_output --partial '--serial requires a device ID'
}

@test "without fzf it says so and exits 1" {
  PATH="$BARE" run "$BASH" "$ADBC"
  assert_failure 1
  assert_output --partial 'fzf is required but not found'
}

@test "without adb it says how to install it and exits 1" {
  ln -s "$FULL/fzf" "$BARE/fzf"
  PATH="$BARE" run "$BASH" "$ADBC"
  assert_failure 1
  assert_output --partial 'ADB not found'
}

@test "no authorized device exits 1 with the USB debugging hint" {
  DEVICES='' run adbc
  assert_failure 1
  assert_output --partial 'No authorized ADB devices connected'
}

@test "one device is picked without asking, shown by model, and Quit ends the menu" {
  run adbc
  assert_success
  assert_output --partial 'Auto-selected: Pixel7 (SER1)'
  assert_output --partial 'Goodbye!'
}

@test "--serial must name a connected device" {
  run adbc --serial SER9
  assert_failure 1
  assert_output --partial 'Specified device not found: SER9'
  run adbc --serial SER1
  assert_success
  assert_output --partial 'Goodbye!'
}

@test "with two devices the picker's choice is the one the menu drives" {
  DEVICES=$'SER1\tdevice\nSER2\tdevice' STUB_DEVICE=SER2 run adbc
  assert_success
  assert_output --partial 'Selected: picked'
  run grep -c -- '-s SER2 shell getprop ro.product.model' "$LOG"
  assert_success
}

@test "the Device Info row reaches adb for the selected device" {
  printf 'info\n' >"$PICKS"
  run adbc <<<''
  assert_success
  assert_output --partial 'Model:      Pixel7'
  assert_output --partial 'Serial:     SER1'
  run grep -- 'adb -s SER1 shell df -h /data' "$LOG"
  assert_success
}
