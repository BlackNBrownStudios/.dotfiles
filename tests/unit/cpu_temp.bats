#!/usr/bin/env bats
# cpu-temp.sh: read_tctl, which the dispatch probe sources and which runs the one reader, `boot-cause tctl`. Fake
# hwmon and thermal trees under BOOT_CAUSE_HWMON and BOOT_CAUSE_THERMAL, never the real sysfs.

setup() {
  bats_require_minimum_version 1.5.0
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  ROOT="$(cd "$BATS_TEST_DIRNAME/../.." && pwd)"
  export BOOT_CAUSE_HWMON="$BATS_TEST_TMPDIR/hwmon" BOOT_CAUSE_THERMAL="$BATS_TEST_TMPDIR/thermal"
  mkdir -p "$BOOT_CAUSE_HWMON" "$BOOT_CAUSE_THERMAL"
  local fixture="$BATS_TEST_TMPDIR/local"
  mkdir -p "$fixture/lib" "$fixture/bin"
  cp "$ROOT/.local/lib/cpu-temp.sh" "$fixture/lib/"
  ln -s "$ROOT/.local/bin/boot-cause" "$fixture/bin/boot-cause"
  # shellcheck source=../../.local/lib/cpu-temp.sh
  . "$fixture/lib/cpu-temp.sh"
}

zone() { mkdir -p "$BOOT_CAUSE_THERMAL/thermal_zone$1"; echo "$2" > "$BOOT_CAUSE_THERMAL/thermal_zone$1/temp"; }

# Keep the asserted diagnostic out of bats' --print-output-on-failure regression verdict.
read_tctl_logged() { read_tctl 2>"$BATS_TEST_TMPDIR/read_tctl.stderr"; }

@test "missing boot-cause fails with a reason instead of a no-sensor dash" {
  rm "$BATS_TEST_TMPDIR/local/bin/boot-cause"
  run -127 read_tctl_logged
  assert_failure 127
  assert_output ''
  [[ "$(cat "$BATS_TEST_TMPDIR/read_tctl.stderr")" == *'boot-cause: No such file or directory'* ]]
}

@test "dangling boot-cause fails with a reason instead of a no-sensor dash" {
  ln -sfn "$BATS_TEST_TMPDIR/missing-build" "$BATS_TEST_TMPDIR/local/bin/boot-cause"
  run -127 read_tctl_logged
  assert_failure 127
  assert_output ''
  [[ "$(cat "$BATS_TEST_TMPDIR/read_tctl.stderr")" == *'boot-cause: No such file or directory'* ]]
}

@test "k10temp Tctl wins over a hotter thermal zone" {
  mkdir -p "$BOOT_CAUSE_HWMON/hwmon3"
  echo k10temp > "$BOOT_CAUSE_HWMON/hwmon3/name"; echo 72875 > "$BOOT_CAUSE_HWMON/hwmon3/temp1_input"
  zone 0 99000
  run read_tctl
  assert_output 72.9
}

@test "with no k10temp the hottest zone is read" {
  zone 0 41000; zone 1 63500
  run read_tctl
  assert_output 63.5
}

@test "nothing readable is -, the form fleet-assess's verdict takes" {
  zone 0 ''; zone 1 -273150; zone 2 0
  run read_tctl
  assert_success
  assert_equal "$output" -   # assert_output - would read stdin
}

@test "the throttle point defaults to 95 and an override stands" {
  assert_equal "$FLEET_HOT_TCTL" 95
  run env FLEET_HOT_TCTL=90 bash -c ". '$ROOT/.local/lib/cpu-temp.sh'; echo \$FLEET_HOT_TCTL"
  assert_output 90
}

@test "the critical mark defaults to 100, over the throttle point, and an override stands" {
  assert_equal "$FLEET_CRIT_TCTL" 100
  run env FLEET_CRIT_TCTL=98 bash -c ". '$ROOT/.local/lib/cpu-temp.sh'; echo \$FLEET_CRIT_TCTL"
  assert_output 98
}
