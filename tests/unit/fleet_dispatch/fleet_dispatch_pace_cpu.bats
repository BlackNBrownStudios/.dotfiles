#!/usr/bin/env bats
# fleet-dispatch's load pace on this machine: the 1-min load average against the cores busy now, read from
# /proc/stat samples over the CPUs it may run on. One of the tests/unit/fleet_dispatch/*.bats files, split
# so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.

load 'common'

# Every sample below is taken over this set unless a test names another, as a pinned unit's would be.
export DISPATCH_CPUS_ALLOWED=0-3

# 2026-11-17 (ar-2851): the 0.9 pace held 150+ runnable items for an hour on a load average a spike
# and disk waits held up, with the CPU 66% idle. The pace reads the lower of load and the cores busy now.
@test "the load pace judges the cores busy now: a high load average with an idle CPU holds no start, a busy CPU does" {
  two_items
  local c; c=$(nproc)
  echo '99.0 99.0 99.0 1/1 1' > "$DISPATCH_LOADAVG"
  echo "$(( $(date +%s) - 60 )) 0 0 0-3" > "$DISPATCH_CPU_SAMPLES"
  echo 'cpu  60 20 20 900 0 0 0 0 0 0' > "$DISPATCH_PROC_STAT"   # 100 of 1000 jiffies busy
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_success
  local busy; busy=$(awk -v c="$c" 'BEGIN { printf "%.1f", c * 0.1 }')
  jq -e --argjson b "$busy" '.could_start == 2 and .held == null and .load == $b and .load1 == 99 and .cpu_busy == $b' <<<"$output" >/dev/null ||
    fail "the pace did not read the $busy cores busy: $output"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_output --regexp "\(1-min load 99(\.0)?, [0-9.]+ cores busy; the pace reads the lower\)"
  # Every core busy: the CPU is at the pace too, so load holds and the reason names both readings.
  echo 'cpu  900 50 50 0 0 0 0 0 0 0' > "$DISPATCH_PROC_STAT"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.could_start, .held] | @tsv' <<<"$output")" "$(printf '0\tload %s.0 (1-min load 99.0, %s.0 cores busy; the pace reads the lower) on %s cores is over the 0.7 pace' "$c" "$c" "$c")"
  # Waiting on its disks is busy too: a new session's git and installs would fight for them.
  echo 'cpu  60 20 20 100 800 0 0 0 0 0' > "$DISPATCH_PROC_STAT"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r .could_start <<<"$output")" 0
}

@test "the load pace reads load average alone when no CPU sample is from the last minutes, or one is too young to read" {
  two_items
  echo '99.0 99.0 99.0 1/1 1' > "$DISPATCH_LOADAVG"
  echo 'cpu  60 20 20 900 0 0 0 0 0 0' > "$DISPATCH_PROC_STAT"
  local now; now=$(date +%s)
  for t in $(( now - 400 )) $(( now - 5 )); do
    echo "$t 0 0 0-3" > "$DISPATCH_CPU_SAMPLES"
    run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
    jq -e '.could_start == 0 and .cpu_busy == null' <<<"$output" >/dev/null || fail "a sample at $t read as busy: $output"
    assert_equal "$(jq -r .held <<<"$output")" "load 99.0 on $(nproc) cores is over the 0.7 pace"
  done
  # The newest sample old enough wins over an older one, and a younger one is passed over.
  printf '%s 0 0 0-3\n%s 50 500 0-3\n%s 99 990 0-3\n' $(( now - 200 )) $(( now - 60 )) $(( now - 5 )) > "$DISPATCH_CPU_SAMPLES"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  jq -e --argjson b "$(awk -v c="$(nproc)" 'BEGIN { printf "%.1f", c * 50 / 500 }')" '.cpu_busy == $b' <<<"$output" >/dev/null ||
    fail "the pace did not read the sample of 60 s ago: $output"
}

@test "the minute record keeps the CPU samples of the last five minutes for the load pace; a worker's keeps none" {
  local now; now=$(date +%s)
  printf '%s 0 0 0-3\n' $(( now - 400 )) $(( now - 200 )) $(( now - 100 )) > "$DISPATCH_CPU_SAMPLES"
  echo 'cpu  60 20 20 800 100 0 0 0 0 0' > "$DISPATCH_PROC_STAT"
  FLEET_LEASE_STUB_RC=1 run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_equal "$(wc -l < "$DISPATCH_CPU_SAMPLES")" 3
  assert_equal "$(head -n 1 "$DISPATCH_CPU_SAMPLES")" "$(( now - 200 )) 0 0 0-3"
  assert_equal "$(tail -n 1 "$DISPATCH_CPU_SAMPLES" | cut -d' ' -f2-)" '200 1000 0-3'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record --here
  assert_equal "$(wc -l < "$DISPATCH_CPU_SAMPLES")" 3
}

# 2026-11-30 (ar-7003): agent work is pinned to a cpuset (20 of the workstation's 32 CPUs). The whole-machine
# busy share scaled by nproc read that cpuset at its limit as about half busy, so starts went on while
# it queued and NodeLoadHigh fired. The pace sums the CPUs this process may run on.
@test "the load pace reads the busy share of the CPUs it may run on, not the whole machine's" {
  two_items
  local c now; c=$(nproc); now=$(date +%s)
  echo '99.0 99.0 99.0 1/1 1' > "$DISPATCH_LOADAVG"
  # cpu2 and cpu3 fully busy, cpu0 and cpu1 idle: the aggregate line reads half busy.
  printf '%s\n' 'cpu  2000 0 0 2000 0 0 0 0 0 0' 'cpu0 0 0 0 1000 0 0 0 0 0 0' 'cpu1 0 0 0 1000 0 0 0 0 0 0' \
    'cpu2 1000 0 0 0 0 0 0 0 0 0' 'cpu3 1000 0 0 0 0 0 0 0 0 0' > "$DISPATCH_PROC_STAT"
  echo "$(( now - 60 )) 0 0 2-3" > "$DISPATCH_CPU_SAMPLES"
  DISPATCH_CPUS_ALLOWED=2-3 run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_success
  jq -e --argjson b "$c" '.could_start == 0 and .cpu_busy == $b' <<<"$output" >/dev/null ||
    fail "the pace did not read every one of the $c cores it may run on as busy: $output"
  # Every CPU allowed reads the whole machine's share, as an unpinned process did before.
  echo "$(( now - 60 )) 0 0 0,1-3" > "$DISPATCH_CPU_SAMPLES"
  DISPATCH_CPUS_ALLOWED=0,1-3 run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_success
  jq -e --argjson b "$(awk -v c="$c" 'BEGIN { printf "%.1f", c * 0.5 }')" '.cpu_busy == $b' <<<"$output" >/dev/null ||
    fail "the pace did not read half of $c cores busy over every CPU: $output"
}

@test "the load pace reads no CPU busy from a sample over another CPU set, an untagged one, or a set /proc/stat lacks" {
  two_items
  local now; now=$(date +%s)
  echo '99.0 99.0 99.0 1/1 1' > "$DISPATCH_LOADAVG"
  printf '%s\n' 'cpu  2000 0 0 2000 0 0 0 0 0 0' 'cpu0 0 0 0 1000 0 0 0 0 0 0' 'cpu1 0 0 0 1000 0 0 0 0 0 0' \
    'cpu2 1000 0 0 0 0 0 0 0 0 0' 'cpu3 1000 0 0 0 0 0 0 0 0 0' > "$DISPATCH_PROC_STAT"
  # A pinned timer's sample read from an unpinned shell, and a line written before samples named their set.
  for s in "$(( now - 60 )) 0 0 2-3" "$(( now - 60 )) 0 0"; do
    echo "$s" > "$DISPATCH_CPU_SAMPLES"
    run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
    assert_success
    jq -e '.cpu_busy == null and .could_start == 0' <<<"$output" >/dev/null || fail "the sample '$s' read as busy: $output"
  done
  # A set with no cpuN line in the stat reads nothing, never the whole machine's share.
  echo "$(( now - 60 )) 0 0 8-9" > "$DISPATCH_CPU_SAMPLES"
  DISPATCH_CPUS_ALLOWED=8-9 run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_success
  jq -e '.cpu_busy == null' <<<"$output" >/dev/null || fail "a set /proc/stat lacks read as busy: $output"
}

@test "with no CPU set given the load pace reads this process's Cpus_allowed_list" {
  two_items
  local set; set=$(awk '$1 == "Cpus_allowed_list:" { print $2 }' /proc/self/status)
  echo '99.0 99.0 99.0 1/1 1' > "$DISPATCH_LOADAVG"
  cp /proc/stat "$DISPATCH_PROC_STAT"
  echo "$(( $(date +%s) - 60 )) 0 0 $set" > "$DISPATCH_CPU_SAMPLES"
  DISPATCH_CPUS_ALLOWED='' run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_success
  jq -e '.cpu_busy != null' <<<"$output" >/dev/null || fail "the default set $set read no sample: $output"
}

# 2026-12-01 (ar-7228): a start counted whole for the settle window on top of the busy reading that held it
# already, and the load gate capped starts at 28 of 35 on a machine whose sessions burn about 0.6 cores.
@test "a start adds load only until the busy reading shows it: age over the sample's span, nothing once older" {
  two_items
  export DISPATCH_START_LOAD=4
  local c now; c=$(nproc); now=$(date +%s)
  echo '99.0 99.0 99.0 1/1 1' > "$DISPATCH_LOADAVG"
  echo "$(( now - 100 )) 0 0 0-3" > "$DISPATCH_CPU_SAMPLES"   # a span of 100 s
  echo 'cpu  60 20 20 900 0 0 0 0 0 0' > "$DISPATCH_PROC_STAT"
  mkdir -p "$FLEET_DISPATCH_DIR"
  # starts 3 and 0 min ago: the logged minute is the least age (59 s less), so ages are taken as 121 and 0 s
  { printf -- '- %s started s1 on agents (hand) for app: queue item a\n' "$(date -d '-3 min' '+%Y-%m-%d %H:%M')"
    printf -- '- %s started s2 on agents (hand) for app: queue item b\n' "$(date '+%Y-%m-%d %H:%M')"; } > "$FLEET_DISPATCH_DIR/log.md"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_success
  # the start 3 min old is in the busy reading's 100 s (counts nothing); the one this minute counts whole
  # A run that crosses into the next minute makes that start a second or two old (age 1 of 100 s reads 3.96), so the
  # load is checked as whole to within a few seconds' decay, never to the digit (CI read 3.9 on 2026-12-02).
  assert_equal "$(jq -r '.starting' <<<"$output")" 1
  jq -e '.load_pending <= 4.0 and .load_pending >= 3.5' <<<"$output" >/dev/null || fail "load_pending read $(jq -r .load_pending <<<"$output")"
  # negative control: the load average is the lower reading, so no start is shown yet and both count whole
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.starting, .load_pending] | @tsv' <<<"$output")" $'2\t8.0'
}
