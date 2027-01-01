#!/usr/bin/env bats
# fleet-assess end to end: the probes' exits and lines through the Rust front, on a stubbed load, Tctl and hold
# set. The verdict, rows, gate, textfile, GitHub and fleet lines are unit tests in fleet/src/assess/tests.rs.

setup() {
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init basic
  sandbox_split_tool fleet-assess
  # The front reads holds through the agent-hold beside it, $SANDBOX/bin here.
  sandbox_share_built "$REPO_ROOT/.local/bin/agent-hold" "$SANDBOX/bin/agent-hold"
  # No sensor unless a test makes one: a hot CI runner must not flip the probe tests to a critical HOLD.
  export BOOT_CAUSE_HWMON="$BATS_TEST_TMPDIR/hwmon" BOOT_CAUSE_THERMAL="$BATS_TEST_TMPDIR/thermal"
}

# hwmon_tctl <millidegrees> -- a k10temp hwmon under BOOT_CAUSE_HWMON reading that Tctl.
hwmon_tctl() {
  mkdir -p "$BOOT_CAUSE_HWMON/hwmon0"
  echo k10temp > "$BOOT_CAUSE_HWMON/hwmon0/name"
  echo "$1" > "$BOOT_CAUSE_HWMON/hwmon0/temp1_input"
}

@test "embedded temperature reader holds on a hot sensor without a boot-cause executable" {
  [ ! -e "$SANDBOX/bin/boot-cause" ]
  hwmon_tctl 105000
  run "$SANDBOX/bin/fleet-assess" --watch-probe
  assert_failure 1
  assert_output --partial 'HOLD tctl 105.0 C >= 100 C critical'
}

@test "embedded temperature reader holds on a hot sensor with a dangling boot-cause link" {
  ln -s "$BATS_TEST_TMPDIR/missing-build" "$SANDBOX/bin/boot-cause"
  hwmon_tctl 105000
  run "$SANDBOX/bin/fleet-assess" --watch-probe
  assert_failure 1
  assert_output --partial 'HOLD tctl 105.0 C >= 100 C critical'
}

@test "--watch-probe exits 1 on HOLD and 0 on OK" {
  FLEET_HOLD_LOAD_X=0 run "$SANDBOX/bin/fleet-assess" --watch-probe
  assert_failure 1
  assert_output --partial 'HOLD'
  FLEET_HOLD_LOAD_X=1000 FLEET_HOLD_MEM_PCT=0 FLEET_HOLD_STALL_PCT=1000 FLEET_HOT_TCTL=1000 FLEET_CRIT_TCTL=1000 \
    run "$SANDBOX/bin/fleet-assess" --watch-probe
  assert_success
}

@test "--watch-probe between the marks: OK with only dispatch, mac-desktop and resource holds, HOLD with a unity (load) hold (ar-2605)" {
  export AGENT_HOLD_DIR="$BATS_TEST_TMPDIR/holds"
  local hold="$REPO_ROOT/.local/bin/agent-hold"
  "$hold" set dispatch --by t "maintenance" >/dev/null
  "$hold" claim mac-desktop --by t "store form" >/dev/null
  # any name: the kind decides, not a list of names
  "$hold" set unity-ram --by t --kind resource "bad RAM until a memtest" >/dev/null
  local between="FLEET_HOLD_LOAD_X=1000 FLEET_HOLD_MEM_PCT=0 FLEET_HOLD_STALL_PCT=1000 FLEET_HOT_TCTL=1000 FLEET_CRIT_TCTL=1000 FLEET_CLEAR_LOAD_X=0"
  run env $between "$SANDBOX/bin/fleet-assess" --watch-probe
  assert_success
  assert_output --partial 'OK'
  "$hold" set unity --by t "96 C" >/dev/null
  run env $between "$SANDBOX/bin/fleet-assess" --watch-probe
  assert_failure 1
  assert_output --partial 'HOLD held'
}

@test "--thermal-probe between the marks: a tripped watch stays tripped, and dispatch's --watch-probe does not" {
  export AGENT_HOLD_DIR="$BATS_TEST_TMPDIR/holds" SENTINEL_STATE="$BATS_TEST_TMPDIR/watch"
  mkdir -p "$AGENT_HOLD_DIR" "$SENTINEL_STATE"
  local between="FLEET_HOLD_LOAD_X=1000 FLEET_HOLD_MEM_PCT=0 FLEET_HOLD_STALL_PCT=1000 FLEET_HOT_TCTL=1000 FLEET_CRIT_TCTL=1000 FLEET_CLEAR_LOAD_X=0"
  run env $between "$SANDBOX/bin/fleet-assess" --thermal-probe
  assert_success
  echo OK > "$SENTINEL_STATE/fleet-thermal.state"
  run env $between "$SANDBOX/bin/fleet-assess" --thermal-probe
  assert_success
  printf TRIP > "$SENTINEL_STATE/fleet-thermal.state"
  run env $between "$SANDBOX/bin/fleet-assess" --thermal-probe
  assert_failure 1
  assert_output --partial 'HOLD held'
  run env $between "$SANDBOX/bin/fleet-assess" --watch-probe
  assert_success
}

@test "--thermal-probe under the low mark clears a tripped watch" {
  export AGENT_HOLD_DIR="$BATS_TEST_TMPDIR/holds" SENTINEL_STATE="$BATS_TEST_TMPDIR/watch"
  mkdir -p "$AGENT_HOLD_DIR" "$SENTINEL_STATE"
  printf TRIP > "$SENTINEL_STATE/fleet-thermal.state"
  run env FLEET_HOLD_LOAD_X=1000 FLEET_HOLD_MEM_PCT=0 FLEET_HOLD_STALL_PCT=1000 FLEET_HOT_TCTL=1000 FLEET_CRIT_TCTL=1000 FLEET_CLEAR_LOAD_X=1000 FLEET_CLEAR_MEM_PCT=0 FLEET_CLEAR_STALL_PCT=1000 "$SANDBOX/bin/fleet-assess" --thermal-probe
  assert_success
  assert_output --partial 'CLEAR'
}

@test "--thermal-probe: a stubbed hwmon at 105000 holds at an idle load and pages urgent naming the Tctl" {
  export AGENT_HOLD_DIR="$BATS_TEST_TMPDIR/holds" SENTINEL_STATE="$BATS_TEST_TMPDIR/watch" FLEET_LOADAVG="$BATS_TEST_TMPDIR/loadavg"
  mkdir -p "$AGENT_HOLD_DIR" "$SENTINEL_STATE"
  echo "0.10 0.10 0.10 1/1 1" > "$FLEET_LOADAVG"
  hwmon_tctl 105000
  run env FLEET_HOLD_MEM_PCT=0 FLEET_HOLD_STALL_PCT=1000 FLEET_HOST=tuf-b550 "$SANDBOX/bin/fleet-assess" --thermal-probe
  assert_failure 1
  assert_line --partial 'HOLD tctl 105.0 C >= 100 C critical'
  assert_line 'page: urgent'
  assert_line 'reason: tuf-b550 CPU at 105.0 C, at or over the 100 C critical mark (near its thermal shutdown)'
  # Dispatch's gate holds on it too, with no page line.
  run env FLEET_HOLD_MEM_PCT=0 FLEET_HOLD_STALL_PCT=1000 "$SANDBOX/bin/fleet-assess" --watch-probe
  assert_failure 1
  refute_output --partial 'page:'
  # Negative control: the same host at 99 C is OK.
  hwmon_tctl 99000
  run env FLEET_HOLD_MEM_PCT=0 FLEET_HOLD_STALL_PCT=1000 "$SANDBOX/bin/fleet-assess" --thermal-probe
  assert_success
}

@test "--thermal-probe: a HOLD carries its page: level, an OK and dispatch's --watch-probe carry none" {
  export AGENT_HOLD_DIR="$BATS_TEST_TMPDIR/holds" SENTINEL_STATE="$BATS_TEST_TMPDIR/watch" FLEET_LOADAVG="$BATS_TEST_TMPDIR/loadavg"
  mkdir -p "$AGENT_HOLD_DIR" "$SENTINEL_STATE"
  # load1 is the HOLD (FLEET_HOLD_LOAD_X), load5 the extreme mark: nproc differs per runner, so the marks are set relative to it.
  local n; n="$(nproc)"
  echo "$(( n * 2 )) $(( n * 4 )) 1.00 1/1 1" > "$FLEET_LOADAVG"
  run env FLEET_HOLD_LOAD_X=1.75 "$SANDBOX/bin/fleet-assess" --thermal-probe
  assert_failure 1
  assert_line 'page: urgent'
  assert_line --partial 'reason: 5-min load 4.0x cores'
  run env FLEET_HOLD_LOAD_X=1.75 FLEET_EXTREME_LOAD_X=5 "$SANDBOX/bin/fleet-assess" --thermal-probe
  assert_failure 1
  assert_line 'page: low'
  refute_output --partial 'reason:'
  run env FLEET_HOLD_LOAD_X=1.75 "$SANDBOX/bin/fleet-assess" --watch-probe
  assert_failure 1
  refute_output --partial 'page:'
  echo "0.00 $(( n * 4 )) 1.00 1/1 1" > "$FLEET_LOADAVG"
  run env FLEET_HOLD_MEM_PCT=0 FLEET_HOLD_STALL_PCT=1000 FLEET_HOT_TCTL=1000 FLEET_CRIT_TCTL=1000 "$SANDBOX/bin/fleet-assess" --thermal-probe
  assert_success
  refute_output --partial 'page:'
}

@test "textfile: with no dir it writes into the one the machine's node_exporter reads, a k3s node's included" {
  local ws="$BATS_TEST_TMPDIR/node_exporter/textfile" k3s="$BATS_TEST_TMPDIR/node-exporter-textfile"
  unset PROM_TEXTFILE_DIR
  export PROM_TEXTFILE_DIRS="$ws:$k3s"
  run "$SANDBOX/bin/fleet-assess" --textfile
  assert_success
  [ ! -e "$ws" ] && [ ! -e "$k3s" ]
  mkdir -p "$k3s"
  run "$SANDBOX/bin/fleet-assess" --textfile
  assert_success
  run grep -c '^# TYPE fleet_local_gate_finished ' "$k3s/fleet_local.prom"
  assert_output 1
}
