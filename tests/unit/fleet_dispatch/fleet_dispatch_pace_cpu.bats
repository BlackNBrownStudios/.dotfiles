#!/usr/bin/env bats
# fleet-dispatch's load pace on this machine: the 1-min load average against the cores busy now, read from
# /proc/stat samples over the CPUs it may run on. One of the tests/unit/fleet_dispatch/*.bats files, split
# so CI shards can spread them; the fixtures and setup they share are in common.bash beside it.

load 'common'

# Every sample below is taken over this set unless a test names another, as a pinned unit's would be.
export DISPATCH_CPUS_ALLOWED=0-3

# 2026-11-17 (ar-2851): the 0.9 pace held 150+ runnable items for an hour on a load average a spike
# and disk waits held up, with the CPU 66% idle. The pace reads the lower of load and the cores busy now,
# while the 15-min load is within the pace.
@test "the load pace judges the cores busy now: a high load average with an idle CPU holds no start, a busy CPU does" {
  two_items
  local c; c=$(nproc)
  echo '99.0 99.0 0.1 1/1 1' > "$DISPATCH_LOADAVG"
  echo "$(( $(date +%s) - 60 )) 0 0 0-3" > "$DISPATCH_CPU_SAMPLES"
  echo 'cpu  60 20 20 900 0 0 0 0 0 0' > "$DISPATCH_PROC_STAT"   # 100 of 1000 jiffies busy
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_success
  local busy; busy=$(awk -v c="$c" 'BEGIN { printf "%.1f", c * 0.1 }')
  jq -e --argjson b "$busy" '.could_start == 2 and .held == null and .load == $b and .load1 == 99 and .cpu_busy == $b' <<<"$output" >/dev/null ||
    fail "the pace did not read the $busy cores busy: $output"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_output --regexp "\(1-min load 99(\.0)?, 15-min 0\.1, [0-9.]+ cores busy; the pace reads the lower while the 15-min load is within it\)"
  # Every core busy: the CPU is at the pace too, so load holds and the reason names both readings.
  echo 'cpu  900 50 50 0 0 0 0 0 0 0' > "$DISPATCH_PROC_STAT"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.could_start, .held] | @tsv' <<<"$output")" "$(printf '0\tload %s.0 (1-min load 99.0, 15-min 0.1, %s.0 cores busy; the pace reads the lower while the 15-min load is within it) on %s cores is over the 0.7 pace' "$c" "$c" "$c")"
  # Waiting on its disks is busy too: a new session's git and installs would fight for them.
  echo 'cpu  60 20 20 100 800 0 0 0 0 0' > "$DISPATCH_PROC_STAT"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r .could_start <<<"$output")" 0
}

# 2026-12-22 (ar-11107): the busy reading dips between build bursts, so starts went on while razer-laptop's
# 15-min load stayed over NodeLoadHigh's line: 39 sessions in 80 min. A 15-min load over the pace is no spike.
@test "a 15-min load over the pace is judged by the 1-min load, whatever the cores busy now read" {
  two_items
  export DISPATCH_START_LOAD=4
  local c a now; c=$(nproc); a=$(nproc --all); now=$(date +%s)
  echo "$(( now - 100 )) 0 0 0-3" > "$DISPATCH_CPU_SAMPLES"
  echo 'cpu  60 20 20 900 0 0 0 0 0 0' > "$DISPATCH_PROC_STAT"   # a tenth of the cores busy
  echo "$(( c * 2 )).00 $a.00 $a.00 1/1 1" > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_success
  jq -e --argjson l "$(( c * 2 ))" '.could_start == 0 and .load == $l and .load1 == $l and .cpu_busy != null' <<<"$output" >/dev/null ||
    fail "the pace read the busy cores under a 15-min load over it: $output"
  # No start is in the 1-min load as the busy reading would show it, so each counts whole.
  dispatch_started '-3 min' a
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.starting, .load_pending] | @tsv' <<<"$output")" $'1\t4.0'
  # The 1-min load back under the pace starts again, though the 15-min load is still over it.
  export DISPATCH_START_LOAD=0
  echo "0.10 $a.00 $a.00 1/1 1" > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  jq -e '.could_start == 2 and .load == 0.1' <<<"$output" >/dev/null || fail "a 1-min load under the pace held: $output"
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
  echo '99.0 99.0 0.1 1/1 1' > "$DISPATCH_LOADAVG"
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
  echo '99.0 99.0 0.1 1/1 1' > "$DISPATCH_LOADAVG"
  echo "$(( now - 100 )) 0 0 0-3" > "$DISPATCH_CPU_SAMPLES"   # a span of 100 s
  echo 'cpu  60 20 20 900 0 0 0 0 0 0' > "$DISPATCH_PROC_STAT"
  # starts 3 and 0 min ago, aged by their recorded second: 180 and 0 s
  dispatch_started '-3 min' a; dispatch_started now b
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_success
  # the start 3 min old is past the busy reading's 100 s (counts nothing); the new one counts whole, less the decay of
  # the second or two the run takes (age 1 of 100 s reads 3.96), so it is checked to within a few seconds, never to the digit.
  assert_equal "$(jq -r '.starting' <<<"$output")" 1
  jq -e '.load_pending <= 4.0 and .load_pending >= 3.5' <<<"$output" >/dev/null || fail "load_pending read $(jq -r .load_pending <<<"$output")"
  # negative control: the load average is the lower reading, so no start is shown yet and both count whole
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.starting, .load_pending] | @tsv' <<<"$output")" $'2\t8.0'
}

# ar-10092: a chain record notes could not read counted as no starts and no reap moves, so the load gate let starts
# through on a load its recent starts had not shown yet, and the feed read 0 moves.
@test "an unreadable chain record fails closed: pending_load errs, the load gate holds, stats reports it" {
  two_items
  export DISPATCH_START_LOAD=4
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  dispatch_started now a
  queue_moved '-5 min' b running queued
  # another step of a fleet-dispatch runner moved this one: not a reap move (#4915 review)
  jq -nc --arg ts "$(date -d '-4 min' --iso-8601=seconds)" '{ts: $ts, stage: "queue", action: "item-moved", from: "game", item: "c", to: "queued", why: "running -> queued: on ask x", by: "fleet-dispatch", text: "c"}' >> "$NOTES_FIXTURE/log.jsonl"
  mkdir -p "$FLEET_DISPATCH_DIR"
  touch "$NOTES_FIXTURE/log.fail"
  run pending_load 4
  assert_failure
  assert_output --partial "pending_load: the chain record (notes log --days 2 --json) could not be read"
  refute_output --partial "0 0.0"
  run load_why
  assert_output --partial "load unknown: the chain record (notes log --days 2 --json) could not be read"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_success
  jq -e '.could_start == 0 and (.held | startswith("load unknown: ")) and .held_kind == "machine" and .starting == null and .load_room == null' <<<"$output" >/dev/null ||
    fail "headroom did not hold on the unread record: $output"
  run dispatch_stats
  assert_success
  jq -e '.record_unreadable == 1 and (has("reaped_1h") | not) and (has("flapping_items") | not) and (has("flapping") | not)' <<<"$output" >/dev/null ||
    fail "stats did not report the unread record: $output"
  # negative control: the record reads, so the start counts and the reap move is one
  rm "$NOTES_FIXTURE/log.fail"
  run pending_load 4
  assert_success
  assert_output "1 4.0"
  run dispatch_stats
  assert_equal "$(jq -c '[.record_unreadable, .reaped_1h]' <<<"$output")" '[0,1]'
}

# ar-10092: every gate of a pass read `notes log --days 2 --json` again, once a candidate; one command reads it once
# while the record file is unchanged.
@test "one command reads the chain record once for all its gates and stats reads, and again once the record changes" {
  two_items
  export DISPATCH_START_LOAD=4
  # the record file the share keys on is the one the notes stub's log prints
  export DISPATCH_NOTES_INGEST="$NOTES_FIXTURE/log.jsonl"; NOTES_INGEST=$DISPATCH_NOTES_INGEST
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  dispatch_started now a
  mkdir -p "$FLEET_DISPATCH_DIR"
  reads() { grep -c -- '^notes log --days 2 --json' "$NOTES_FIXTURE/calls.log" || true; }
  : > "$NOTES_FIXTURE/calls.log"
  # headroom reads pending_load itself and again through the gate's load_why
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_success
  assert_equal "$(jq -r .starting <<<"$output")" 1
  assert_equal "$(reads)" 1
  : > "$NOTES_FIXTURE/calls.log"
  # stats reads the hour's moves and the last run start
  run "$REPO_ROOT/.local/bin/fleet-dispatch" stats
  assert_success
  assert_equal "$(reads)" 1
  # In one command's share: a start it writes changes the record, so its next gate reads it afresh and counts it.
  : > "$NOTES_FIXTURE/calls.log"
  SCRATCH=$(mktemp -d "$BATS_TEST_TMPDIR/scratch.XXXXXX")
  run pending_load 4
  assert_output "1 4.0"
  run pending_load 4
  assert_equal "$(reads)" 1
  dispatch_event started game b --item b
  run pending_load 4
  assert_output "2 8.0"
  assert_equal "$(reads)" 2
  # A start another writer adds (a hand start, a worker's import) is read the same way.
  dispatch_started now c
  run pending_load 4
  assert_output "3 12.0"
  assert_equal "$(reads)" 3
  # Three record changes keep one copy, the newest, and no part file: a long kick never fills tmpfs /tmp.
  run bash -c 'ls "$1" | wc -l' _ "$SCRATCH"
  assert_output 1
  # A failed read is not kept: the next reader tries again and counts the starts once it reads.
  dispatch_started now d
  touch "$NOTES_FIXTURE/log.fail"
  run pending_load 4
  assert_failure
  rm "$NOTES_FIXTURE/log.fail"
  run pending_load 4
  assert_output "4 16.0"
  assert_equal "$(reads)" 5
  # A record file it cannot stat shows no change, so each reader reads it live rather than keep a copy.
  NOTES_INGEST=$NOTES_FIXTURE/no-such-record
  run pending_load 4
  run pending_load 4
  assert_output "4 16.0"
  assert_equal "$(reads)" 7
}

# #4915 review (ar-10092): stats counted any item-moved event whose writer began "fleet-dispatch" as reap's; reap now
# stamps its own writer, and agent-queue reads it once, so a plain move (or anything that move starts) names its own.
@test "reap's moves name REAP_BY as their writer, and a plain move does not" {
  two_items
  reap_move fix-game running >/dev/null
  agent-queue move fix-app running >/dev/null
  # the notes stub keeps only the flags it is given: a plain move passes no --by
  assert_equal "$(jq -rs '[.[] | select(.action == "item-moved") | "\(.item) \(.by // "-")"] | join(",")' "$NOTES_FIXTURE/log.jsonl")" \
    "fix-game fleet-dispatch-reap,fix-app -"
}

@test "record keeps CPU samples for the span pace reads them by" {
  local src="$BATS_TEST_DIRNAME/../../../.local/src" bash_span rust_span
  bash_span=$(grep -oP '\bCPU_SPAN_MAX=\K[0-9]+' "$src/fleet-dispatch/fleet-dispatch")
  rust_span=$(grep -oP '^const CPU_SPAN_MAX: i64 = \K[0-9]+' "$src/fleet/src/dispatch/record.rs")
  [ -n "$bash_span" ] && assert_equal "$rust_span" "$bash_span"
}
