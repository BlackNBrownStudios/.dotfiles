#!/usr/bin/env bats
# fleet-bench bottleneck checks and table, stats, sessions and report (the bash scorecard is gone: hub-core scorecard is the page).
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.

load 'common'
bats_require_minimum_version 1.5.0

# four sessions stalled for 40, 30, 20 and 10 minutes and a fifth the human holds open (manual) stalled
# throughout, sampled every 10 minutes: 1.7 stalled session-hours, the held one in none of them
stalled_fixture() {
  local i b n
  for i in 0 1 2 3 4; do
    {
      for b in a b c d; do
        case "$b" in a) n=4 ;; b) n=3 ;; c) n=2 ;; d) n=1 ;; esac
        rowj "session_id: \"$b\", target: \"t/$b\", bucket: \"$([ "$i" -lt "$n" ] && echo STALLED || echo WORKING)\""
      done
      rowj "session_id: \"e\", target: \"t/e\", labels: [\"manual\"], bucket: \"$([ "$i" -lt 4 ] && echo STALLED || echo WORKING)\""
    } > "$SNAP"
    sample_at $((i * 600))
  done
}

# standing_fixture [n]: n+1 samples 10 minutes apart (default 6, an hour): t/a STALLED in all of them, t/b
# only in the last two, and t/e (held open by the human), t/p (paged to the human after a failed takeover)
# and t/f (fed by a failed source) STALLED throughout
standing_fixture() {
  local i n=${1:-6}
  for ((i = 0; i <= n; i++)); do
    { rowj 'session_id: "a", target: "t/a", bucket: "STALLED"'
      rowj "session_id: \"b\", target: \"t/b\", bucket: \"$([ "$i" -ge $((n - 1)) ] && echo STALLED || echo WORKING)\""
      rowj 'session_id: "e", target: "t/e", labels: ["manual"], bucket: "STALLED"'
      rowj 'session_id: "p", target: "t/p", takeover_paged: true, bucket: "STALLED"'
      rowj 'session_id: "f", target: "t/f", blind: true, bucket: "STALLED"'
    } > "$SNAP"
    sample_at $((i * 600))
  done
}

@test "bottleneck --check stalled: a session stalled now past stalled_session_hours_max trips it; held, paged and blind stalls are not the agent's (ar-8560)" {
  standing_fixture
  printf '%s\n' stalled_session_hours_max=0.5 > "$KPI_THRESHOLDS"
  BENCH_NOW=$((T0 + 3600 + 60)) run "$SUBJECT" bottleneck --check stalled
  assert_failure 1
  assert_output '1 session stalled now, unmoved past 0.5h: t/a 1h'
  # the sampler keeps the page, so the check can tell it from a plain stall
  assert_equal "$(jq -c 'select(.session_id == "p") | .paged' "$FLEET_BENCH_DIR/progress.jsonl" | sort -u)" true
  # NEGATIVE CONTROL: the same stall inside the bound passes quietly
  printf '%s\n' stalled_session_hours_max=1 > "$KPI_THRESHOLDS"
  BENCH_NOW=$((T0 + 3600 + 60)) run "$SUBJECT" bottleneck --check stalled
  assert_success
  assert_output ''
  printf '%s\n' stalled_session_hours_max=0.1 > "$KPI_THRESHOLDS"
  BENCH_NOW=$((T0 + 3600 + 60)) run "$SUBJECT" bottleneck --check stalled
  assert_failure 1
  assert_output '2 sessions stalled now, unmoved past 0.1h: t/a 1h, t/b 0.2h'
}

# 2026-12-13 (ar-9602): fleet-bottleneck tripped on a session waiting out the forgejo hold, which only the hold's end
# could move. Its own item's hold:<resource> tag, on a hold in force that grants the item none, samples it held.
@test "bottleneck --check stalled: a session parked on an active hold is HELD, not stalled; no hold tag, a granted item or a released hold still stalls (ar-9602)" {
  printf '%s\n' '{"slug":"ar-1","state":"running","tags":"tier3 hold:forgejo"}' \
    '{"slug":"ar-2","state":"running","tags":"hold:forgejo"}' '{"slug":"ar-3","state":"running","tags":"tier3"}' \
    '{"slug":"ar-4","state":"running","tags":"hold:forgejo"}' > "$SANDBOX/items.jsonl"
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$SANDBOX/items.jsonl" > "$SANDBOX/bin/items-stub"
  printf '#!/usr/bin/env bash\necho "$1 row-$1"\n' > "$SANDBOX/bin/names-stub"
  # agent-hold check <resource> --no-caller --for <names>: 1 while $SANDBOX/held/<resource> exists and grants no name (its lines)
  cat > "$SANDBOX/bin/hold-stub" <<STUB
#!/usr/bin/env bash
echo "\$*" >> "$SANDBOX/hold.args"
[ -e "$SANDBOX/held/\$1" ] || exit 0
r=\$1; shift 3
for n; do grep -qxF -- "\$n" "$SANDBOX/held/\$r" && exit 0; done
exit 1
STUB
  chmod +x "$SANDBOX/bin/items-stub" "$SANDBOX/bin/names-stub" "$SANDBOX/bin/hold-stub"
  export BENCH_ITEMS_CMD=items-stub BENCH_GRANT_NAMES_CMD=names-stub BENCH_HOLD_CHECK_CMD=hold-stub   # on PATH: the sandbox path has a space
  mkdir -p "$SANDBOX/held"; echo row-ar-2 > "$SANDBOX/held/forgejo"   # the hold grants ar-2 by its row
  # h runs ar-1 (held), g runs ar-2 (granted), n runs ar-3 (no hold tag) with ar-4 (held) only as an also item: each STALLED for an hour
  local i
  for i in 0 1 2 3 4 5 6; do
    { rowj 'session_id: "h", target: "t/h", bucket: "STALLED", item: {slug: "ar-1", is: "own", row: null}'
      rowj 'session_id: "g", target: "t/g", bucket: "STALLED", item: {slug: "ar-2", is: "own", row: null}'
      rowj 'session_id: "n", target: "t/n", bucket: "STALLED", item: {slug: "ar-3", is: "own", row: null, also: ["ar-4"]}'
    } > "$SNAP"
    sample_at $((i * 600))
  done
  printf '%s\n' stalled_session_hours_max=0.5 > "$KPI_THRESHOLDS"
  BENCH_NOW=$((T0 + 3600 + 60)) run "$SUBJECT" bottleneck --check stalled
  assert_failure 1
  assert_output --partial '2 sessions stalled now, unmoved past 0.5h: '
  assert_output --partial 't/g 1h'
  assert_output --partial 't/n 1h'
  refute_output --partial 't/h'
  assert_equal "$(jq -c 'select(.session_id == "h") | [.held, .hold]' "$FLEET_BENCH_DIR/progress.jsonl" | sort -u)" '[true,"forgejo"]'
  assert_equal "$(jq -c 'select(.session_id != "h") | [.held, .hold]' "$FLEET_BENCH_DIR/progress.jsonl" | sort -u)" '[false,null]'
  run jq -r 'select(.target == "t/h") | [.minutes.HELD, .stalled_min, .stalled_now_min] | @tsv' <<<"$(window_stats $((T0 + 3600)))"
  assert_output "$(printf '60\t0\t0')"
  # the check asked with the item's grant names, as a caller of no session
  grep -qxF 'forgejo --no-caller --for ar-1 row-ar-1' "$SANDBOX/hold.args"
  # NEGATIVE CONTROL: the hold released, the same session's stall counts again from the next sample
  rm "$SANDBOX/held/forgejo"
  for i in 7 8 9 10 11 12 13; do
    { rowj 'session_id: "h", target: "t/h", bucket: "STALLED", item: {slug: "ar-1", is: "own", row: null}'; } > "$SNAP"
    sample_at $((i * 600))
  done
  BENCH_NOW=$((T0 + 7800 + 60)) run "$SUBJECT" bottleneck --check stalled
  assert_failure 1
  assert_output '1 session stalled now, unmoved past 0.5h: t/h 1h'
}

# 2026-12-09 (ar-8560): the check summed stalled session-hours over 24h, so a stall a fix ended kept it red
# for a day and any new stall tripped it again: fleet-bottleneck came back after seven merged fixes.
@test "bottleneck --check stalled: a fixed stall clears it on the next pass and it stays green pass after pass, whatever the window's sum (ar-8560)" {
  standing_fixture
  printf '%s\n' stalled_session_hours_max=0.5 > "$KPI_THRESHOLDS"
  BENCH_NOW=$((T0 + 3600 + 60)) run "$SUBJECT" bottleneck --check stalled
  assert_failure 1
  # the fault is fixed: t/a works again (t/b's stall is still under the bound)
  rowj 'session_id: "a", target: "t/a", bucket: "WORKING"' > "$SNAP"
  rowj 'session_id: "b", target: "t/b", bucket: "STALLED"' >> "$SNAP"
  sample_at 4200
  local i
  for i in 1 2 3; do
    BENCH_NOW=$((T0 + 4200 + i * 60)) run "$SUBJECT" bottleneck --check stalled
    assert_success
    assert_output ''
  done
  # the window still holds t/a's hour of stall: the scorecard's row keeps the KPI, the check does not
  BENCH_NOW=$((T0 + 4200 + 60)) run "$SUBJECT" bottleneck --json
  assert_equal "$(jq -r '.rows[] | select(.key == "stalled") | .top[0].target' <<<"$output")" t/a
  # a session that closed (gone from the newest sample) is no stall now either
  rowj 'session_id: "b", target: "t/b", bucket: "WORKING"' > "$SNAP"
  sample_at 4800
  printf '%s\n' stalled_session_hours_max=0 > "$KPI_THRESHOLDS"
  BENCH_NOW=$((T0 + 4800 + 60)) run "$SUBJECT" bottleneck --check stalled
  assert_success
}

@test "bottleneck --check stalled: a stale sampler, no bound or an unknown check exits 2, never a quiet pass (ar-5152)" {
  stalled_fixture
  printf '%s\n' stalled_session_hours_max=2 > "$KPI_THRESHOLDS"
  BENCH_NOW=$((T0 + 2400 + 1500)) run "$SUBJECT" bottleneck --check stalled
  assert_failure 2
  assert_output --partial 'older than 20 minutes'
  : > "$KPI_THRESHOLDS"
  BENCH_NOW=$((T0 + 2400 + 60)) run "$SUBJECT" bottleneck --check stalled
  assert_failure 2
  assert_output --partial 'no stalled_session_hours_max'
  BENCH_NOW=$((T0 + 2400 + 60)) run "$SUBJECT" bottleneck --check nonsense
  assert_failure 2
  assert_output --partial 'usage'
}

# 2026-12-28 (ar-11648): the 2026-12-23 full pause (agent-hold runners) held the shepherd 4.4 days, and
# fleet-bottleneck sat TRIP on its stale sampler with no fault. A sampler stale under a runners hold reads
# held: the probe still exits 2, but its reading says the hold blinds it, which every watch reader takes as
# a warning (watch_quarantined, as a quarantine is) and triage files no red for.
@test "bottleneck --check stalled: a sampler stale under a runners hold reads held, not red; with no hold it stays a red (ar-11648)" {
  stalled_fixture
  printf '%s\n' stalled_session_hours_max=2 > "$KPI_THRESHOLDS"
  # agent-hold check <resource> --no-caller: 1 and its held: line, since the time in $SANDBOX/held/<resource>, while that file exists
  cat > "$SANDBOX/bin/hold-stub" <<STUB
#!/usr/bin/env bash
echo "\$*" >> "$SANDBOX/hold.args"
[ -e "$SANDBOX/held/\$1" ] || exit 0
echo "held: \$1 since \$(cat "$SANDBOX/held/\$1") by human: full pause"
exit 1
STUB
  chmod +x "$SANDBOX/bin/hold-stub"
  export BENCH_HOLD_CHECK_CMD=hold-stub   # on PATH: the sandbox path has a space
  # the hold began 10 minutes after the newest sample (T0 + 2400), while the sampler was still fresh
  local since; since="$(date -d "@$((T0 + 3000))" +%FT%T%z)"
  mkdir -p "$SANDBOX/held" "$SANDBOX/wstate" "$SANDBOX/wq"; echo "$since" > "$SANDBOX/held/runners"
  BENCH_NOW=$((T0 + 2400 + 1500)) run --separate-stderr "$SUBJECT" bottleneck --check stalled
  assert_failure 2
  [[ "$stderr" == *'older than 20 minutes, while a runners hold stops the sampler'* ]]
  [[ "$stderr" == *$'\nsource held: held: runners since '"$since"$' by human: full pause\npage: low'* ]]
  grep -qxF 'runners --no-caller' "$SANDBOX/hold.args"
  # the reading as watch-companion-loop records it (the TRIP line, then the probe's output): it reads held
  printf TRIP > "$SANDBOX/wstate/fleet-bottleneck.state"
  printf 'TRIP exit 2 (want 0)\n%s\n' "$stderr" > "$SANDBOX/wstate/fleet-bottleneck.out"
  run bash -c '. "$1/sentinel-watch.sh"; SENTINEL_QUARANTINE="$2" watch_quarantined "$3" fleet-bottleneck' _ "$REPO_ROOT/.local/lib" "$SANDBOX/wq" "$SANDBOX/wstate"
  assert_success
  # NEGATIVE CONTROL: a hold set after the sampler had already gone stale (past the newest sample plus 20
  # minutes) did not stop it, so the dead sampler stays a red
  date -d "@$((T0 + 3700))" +%FT%T%z > "$SANDBOX/held/runners"
  BENCH_NOW=$((T0 + 2400 + 1500)) run --separate-stderr "$SUBJECT" bottleneck --check stalled
  assert_failure 2
  [[ "$stderr" != *'source held:'* ]]
  # NEGATIVE CONTROL: the hold released, the same stale sampler is a red again
  rm "$SANDBOX/held/runners"
  BENCH_NOW=$((T0 + 2400 + 1500)) run --separate-stderr "$SUBJECT" bottleneck --check stalled
  assert_failure 2
  [[ "$stderr" == *'older than 20 minutes' ]]
  [[ "$stderr" != *'source held:'* ]]
  printf 'TRIP exit 2 (want 0)\n%s\n' "$stderr" > "$SANDBOX/wstate/fleet-bottleneck.out"
  run bash -c '. "$1/sentinel-watch.sh"; SENTINEL_QUARANTINE="$2" watch_quarantined "$3" fleet-bottleneck' _ "$REPO_ROOT/.local/lib" "$SANDBOX/wq" "$SANDBOX/wstate"
  assert_failure 1
}

# 2026-12-12 (ar-9452): Sessions waiting on you read 483.7 session-hours over 24h with no bound, check or watch.
# waiting_fixture: seven samples 10 minutes apart: t/w waits on the human (NEEDS) in all of them, t/x only in
# the last two, t/h (held open by the human) throughout, and t/s is STALLED throughout, which is no wait.
waiting_fixture() {
  local i
  for ((i = 0; i <= 6; i++)); do
    { rowj 'session_id: "w", target: "t/w", bucket: "NEEDS"'
      rowj "session_id: \"x\", target: \"t/x\", bucket: \"$([ "$i" -ge 5 ] && echo NEEDS || echo WORKING)\""
      rowj 'session_id: "h", target: "t/h", labels: ["manual"], bucket: "NEEDS"'
      rowj 'session_id: "s", target: "t/s", bucket: "STALLED"'
    } > "$SNAP"
    sample_at $((i * 600))
  done
}

@test "bottleneck --check waiting: a session waiting on you now past waiting_session_hours_max trips it, naming each; a held session and a stall do not; an answered wait clears it (ar-9452)" {
  waiting_fixture
  printf '%s\n' waiting_session_hours_max=0.5 > "$KPI_THRESHOLDS"
  BENCH_NOW=$((T0 + 3600 + 60)) run "$SUBJECT" bottleneck --check waiting
  assert_failure 1
  assert_output '1 session waiting on you now, unanswered past 0.5h: t/w 1h'
  printf '%s\n' waiting_session_hours_max=0.1 > "$KPI_THRESHOLDS"
  BENCH_NOW=$((T0 + 3600 + 60)) run "$SUBJECT" bottleneck --check waiting
  assert_failure 1
  assert_output '2 sessions waiting on you now, unanswered past 0.1h: t/w 1h, t/x 0.2h'
  # NEGATIVE CONTROL: the same wait inside the bound passes quietly
  printf '%s\n' waiting_session_hours_max=1 > "$KPI_THRESHOLDS"
  BENCH_NOW=$((T0 + 3600 + 60)) run "$SUBJECT" bottleneck --check waiting
  assert_success
  assert_output ''
  # the human answers t/w: it works again, and the next pass is clear while the window's sum keeps the row
  printf '%s\n' waiting_session_hours_max=0.5 > "$KPI_THRESHOLDS"
  rowj 'session_id: "w", target: "t/w", bucket: "WORKING"' > "$SNAP"
  sample_at 4200
  BENCH_NOW=$((T0 + 4200 + 60)) run "$SUBJECT" bottleneck --check waiting
  assert_success
  assert_output ''
  BENCH_NOW=$((T0 + 4200 + 60)) run "$SUBJECT" bottleneck --json
  assert_equal "$(jq -r '.rows[] | select(.key == "waiting") | .top[0].target' <<<"$output")" t/w
}

@test "bottleneck --check waiting: no bound or a stale sampler exits 2, never a quiet pass (ar-9452)" {
  waiting_fixture
  : > "$KPI_THRESHOLDS"
  BENCH_NOW=$((T0 + 3600 + 60)) run "$SUBJECT" bottleneck --check waiting
  assert_failure 2
  assert_output --partial 'no waiting_session_hours_max'
  printf '%s\n' waiting_session_hours_max=0.5 > "$KPI_THRESHOLDS"
  BENCH_NOW=$((T0 + 3600 + 1500)) run "$SUBJECT" bottleneck --check waiting
  assert_failure 2
  assert_output --partial 'older than 20 minutes'
}

# 2026-12-12 (ar-9480): window_stats read only the 24h window, so a wait or stall that began before it read as
# about 24h on the Bottlenecks row and in --check. The log holds a sample every 20 minutes, stamped as
# the sampler stamps them, and the last one is taken here: t/w waits on the human and t/s is STALLED in all of
# them, so at 30h each run is 30h old, and the 24h window holds only the samples from 6h20 on.
@test "bottleneck: a wait and a stall that began before the 24h window read their whole length in --check and on the Bottlenecks row, not BENCH_WINDOW_H (ar-9480)" {
  local log="$FLEET_BENCH_DIR/progress.jsonl"
  { rowj 'session_id: "w", target: "t/w", bucket: "NEEDS"'
    rowj 'session_id: "s", target: "t/s", bucket: "STALLED"'
  } > "$SNAP"
  sample_at 0
  jq -c 'range(1; 90) as $i | .epoch += $i * 1200
    | if .bucket == "NEEDS" then .waiting_run_s = $i * 1200 else .stalled_run_s = $i * 1200 end' "$log" | jq -sc 'sort_by(.epoch)[]' >> "$log.new"
  cat "$log.new" >> "$log"
  sample_at 108000
  printf '%s\n' waiting_session_hours_max=25 stalled_session_hours_max=25 > "$KPI_THRESHOLDS"
  BENCH_NOW=$((T0 + 108000 + 60)) run "$SUBJECT" bottleneck --check waiting
  assert_failure 1
  assert_output '1 session waiting on you now, unanswered past 25h: t/w 30h'
  BENCH_NOW=$((T0 + 108000 + 60)) run "$SUBJECT" bottleneck --check stalled
  assert_failure 1
  assert_output '1 session stalled now, unmoved past 25h: t/s 30h'
  BENCH_NOW=$((T0 + 108000 + 60)) run "$SUBJECT" bottleneck --json
  assert_success
  assert_equal "$(jq -r '.rows[] | select(.key == "waiting") | .detail' <<<"$output")" 't/w 23.7h (30h unbroken)'
  assert_equal "$(jq -r '.rows[] | select(.key == "stalled") | .top[0].now_h' <<<"$output")" 30
  # NEGATIVE CONTROL: a bound past the whole run passes quietly
  printf '%s\n' waiting_session_hours_max=31 > "$KPI_THRESHOLDS"
  BENCH_NOW=$((T0 + 108000 + 60)) run "$SUBJECT" bottleneck --check waiting
  assert_success
  assert_output ''
}

# stub_pools <name hours jobs>...: Prometheus answers the finished-job wait queries with those pools'
# job-hours and job counts, and the top-workflow query with o/r's ci at 7200s (2h) on the first pool
stub_pools() {
  local h="" n="" w="" a p x y
  for a in "$@"; do
    read -r p x y <<<"$a"
    h+="{\"metric\":{\"pool\":\"$p\"},\"value\":[1,\"$x\"]},"
    n+="{\"metric\":{\"pool\":\"$p\"},\"value\":[1,\"$y\"]},"
  done
  [ $# = 0 ] || w="{\"metric\":{\"pool\":\"${1%% *}\",\"repo\":\"o/r\",\"workflow\":\"ci\"},\"value\":[1,\"7200\"]}"
  stub_prom "case \"\$*\" in
  *topk*) echo '{\"status\":\"success\",\"data\":{\"result\":[$w]}}' ;;
  *queue_seconds_sum*) echo '{\"status\":\"success\",\"data\":{\"result\":[${h%,}]}}' ;;
  *queue_seconds_count*) echo '{\"status\":\"success\",\"data\":{\"result\":[${n%,}]}}' ;;
  *) exit 7 ;;
esac"
}

@test "bottleneck --check pools: GitHub's runners' waits are pool github-hosted, never the kind they carry (ar-9841)" {
  stub_pools "github-hosted 561.2 11724" "personal 154.5 7085"
  printf '%s\n' pool_wait_mean_minutes_max=2 > "$KPI_THRESHOLDS"
  run "$SUBJECT" bottleneck --check pools
  assert_failure 1
  assert_output --partial 'github-hosted 561.2h (11724 jobs'
  refute_output --partial 'personal'
  # every pool query, hours, jobs and top workflow, moves hosted="true" series to that pool
  run grep -c 'queue_seconds' "$SANDBOX/curl.log"
  assert_output 3
  run grep -c 'label_replace(.*"pool", "github-hosted", "hosted", "true")' "$SANDBOX/curl.log"
  assert_output 3
}

@test "bottleneck --check pools: no bound or an unreadable Prometheus exits 2, never a quiet pass (ar-5153)" {
  stub_pools "unity 30.5 61"
  : > "$KPI_THRESHOLDS"
  run "$SUBJECT" bottleneck --check pools
  assert_failure 2
  assert_output --partial 'no pool_wait_mean_minutes_max'
  printf '%s\n' pool_wait_mean_minutes_max=2 > "$KPI_THRESHOLDS"
  stub_prom 'exit 22'
  run "$SUBJECT" bottleneck --check pools
  assert_failure 2
  assert_output --partial 'pool query failed'
}

@test "bottleneck --check pools: an empty finished-job list is no wait, exit 0, while a real wait still trips (ar-9658)" {
  printf '%s\n' pool_wait_mean_minutes_max=2 > "$KPI_THRESHOLDS"
  # the exporter restarted or the pool sat idle 24h: Prometheus answers, with no series
  stub_pools
  run "$SUBJECT" bottleneck --check pools
  assert_success
  assert_output ''
  # NEGATIVE CONTROL: the same check on a real wait past the bound still trips
  stub_pools "unity 30.5 61"
  run "$SUBJECT" bottleneck --check pools
  assert_failure 1
  assert_output --partial 'unity 30.5h'
}

@test "bottleneck --json: an empty finished-job list has no pool row, not an unreadable one (ar-9658)" {
  stub_pools
  run "$SUBJECT" bottleneck --json
  assert_success
  run jq -c '[.rows[] | select(.key | startswith("pool"))]' <<<"$output"
  assert_output '[]'
}

@test "bottleneck --check with no name runs the stall, wait and pool checks, each its line, the worst exit code (ar-5153, ar-9452)" {
  standing_fixture
  stub_pools "unity 30.5 61"
  printf '%s\n' stalled_session_hours_max=0.5 waiting_session_hours_max=0.5 pool_wait_mean_minutes_max=2 > "$KPI_THRESHOLDS"
  BENCH_NOW=$((T0 + 3600 + 60)) run "$SUBJECT" bottleneck --check
  assert_failure 1
  assert_line '1 session stalled now, unmoved past 0.5h: t/a 1h'
  assert_line 'pool mean waits past 2m a job over the last 24h: unity 30.5h (61 jobs in 24h waited a mean 30m; most: o/r ci 2h)'
  # one check unreadable beats the other tripping
  printf '%s\n' stalled_session_hours_max=0.5 > "$KPI_THRESHOLDS"
  BENCH_NOW=$((T0 + 3600 + 60)) run "$SUBJECT" bottleneck --check
  assert_failure 2
}

@test "bottleneck: --json and the table read one set of rows (ar-5152)" {
  stalled_fixture
  BENCH_NOW=$((T0 + 2400 + 60)) run "$SUBJECT" bottleneck --json
  assert_success
  run jq -r '.rows[] | select(.key == "stalled") | [(.h * 10 | round), (.top | length), .detail] | @tsv' <<<"$output"
  assert_output "$(printf '17\t3\tt/a 0.7h, t/b 0.5h, t/c 0.3h')"
  BENCH_NOW=$((T0 + 2400 + 60)) run "$SUBJECT" bottleneck
  assert_line '| Sessions stalled | 1.7 | session-hours | t/a 0.7h, t/b 0.5h, t/c 0.3h |'
}

@test "nudges count each time the shepherd's nudge flag turns on" {
  rowj 'nudged: false' > "$SNAP"; sample_at 0
  rowj 'nudged: true' > "$SNAP"; sample_at 600
  rowj 'nudged: true' > "$SNAP"; sample_at 1200
  rowj 'nudged: false' > "$SNAP"; sample_at 1800
  rowj 'nudged: true' > "$SNAP"; sample_at 2400
  run jq .nudges <<<"$(window_stats $((T0 + 2400)))"
  assert_output 2
}

@test "stats: a session's whole life, past the 24h window, with escalations and its merged PRs" {
  rowj 'bucket: "WORKING", escalated: false' > "$SNAP"; sample_at 0
  rowj 'bucket: "NEEDS", escalated: true' > "$SNAP"; sample_at 600
  rowj 'bucket: "WORKING", escalated: true' > "$SNAP"; sample_at 1200
  rowj 'bucket: "WORKING", escalated: false' > "$SNAP"; sample_at 1800
  rowj 'bucket: "STALLED", escalated: true' > "$SNAP"; sample_at 2400
  printf '%s\n' \
    '{"repo":"o/r","number":5,"session_id":"a","merged_epoch":1793160100,"additions":10,"deletions":2,"ci_runs":3,"ci_red":1}' \
    '{"repo":"o/r","number":6,"session_id":"a","merged_epoch":1793160200,"additions":5,"deletions":0,"ci_runs":1,"ci_red":0}' \
    '{"repo":"o/r","number":7,"session_id":"z","merged_epoch":1793160300,"additions":1,"deletions":1,"ci_runs":1,"ci_red":0}' \
    >> "$FLEET_BENCH_DIR/pr-ci.jsonl"
  BENCH_NOW=$((T0 + 30 * 86400)) run "$SUBJECT" stats --json
  assert_success
  run jq -sc 'map({session_id, minutes, escalations, sampled,
                   merged})' <<<"$output"
  assert_output '[{"session_id":"a","minutes":{"NEEDS":10,"WORKING":30},"escalations":2,"sampled":null,"merged":{"prs":2,"lines_added":15,"lines_deleted":2,"ci_runs":4,"ci_reds":1}},{"session_id":"z","minutes":null,"escalations":null,"sampled":false,"merged":{"prs":1,"lines_added":1,"lines_deleted":1,"ci_runs":1,"ci_reds":0}}]'
  BENCH_NOW=$((T0 + 30 * 86400)) run "$SUBJECT" stats --json --since $((T0 + 250))
  assert_output --partial '"session_id":"z"'
  refute_output --partial '"number":5'
  run "$SUBJECT" stats
  assert_failure 2
}


@test "sessions --json is the scorecard's rows as data, with the plan name day-log shows" {
  export BENCH_OUTCOMES_DIR="$HOME/.agent/outcomes"
  mkdir -p "$BENCH_OUTCOMES_DIR/game"
  echo '{"session_id":"a","prs_merged":3,"reverted_7d":1,"cost_usd":9.991}' > "$BENCH_OUTCOMES_DIR/game/2026-10.jsonl"
  rowj 'phases_done: 1, plan_file: "/x/plans/glad-otter.md"' > "$SNAP"; sample_at 0
  rowj 'phases_done: 2, plan_file: "/x/plans/glad-otter.md"' > "$SNAP"; sample_at 600
  BENCH_NOW=$((T0 + 600)) run "$SUBJECT" sessions --json
  assert_success
  run jq -c '{target, plan, phase, working_h, prs_merged, reverts, cost_usd}' <<<"$output"
  assert_output '{"target":"lab/game-agent-1:1","plan":"glad-otter","phase":"2/4","working_h":0.1,"prs_merged":3,"reverts":1,"cost_usd":9.99}'
  run "$SUBJECT" sessions
  assert_failure 2
}

@test "report lists the outcome of every runner that calls fleet-bench, under its own name" {
  rowj 'phases_done: 1' > "$SNAP"
  AGENTCTL_NAME=fleet-bench BENCH_NOW=$T0 run "$SUBJECT" sample
  assert_success
  run "$SUBJECT" report
  assert_output --partial 'fleet-bench last outcome: WORKED'
  assert_output --partial 'briefing last outcome: none recorded'
  refute_output --partial 'fleet-bench-nightly'
}

# stub_pool_waits: prometheus answers the pool questions bottleneck asks: unity 300 job-hours over 600
# jobs, macos none, no top workflow
stub_pool_waits() {
  stub_prom 'case "$*" in
  *topk*) echo "{\"status\":\"success\",\"data\":{\"result\":[]}}" ;;
  *queue_seconds_sum*) echo "{\"status\":\"success\",\"data\":{\"result\":[{\"metric\":{\"pool\":\"unity\"},\"value\":[1,\"300\"]},{\"metric\":{\"pool\":\"macos\"},\"value\":[1,\"0\"]}]}}" ;;
  *queue_seconds_count*) echo "{\"status\":\"success\",\"data\":{\"result\":[{\"metric\":{\"pool\":\"unity\"},\"value\":[1,\"600\"]}]}}" ;;
  *) exit 7 ;;
esac'
}

# losses_fixture: one session that stalls and waits on you, and local runs on two branches
losses_fixture() {
  export BENCH_RUNS_TSV="$SANDBOX/runs.tsv"
  rowj 'session_id: "s1", target: "lab/game-agent-1:1", bucket: "WORKING"' > "$SNAP"; sample_at 0
  rowj 'session_id: "s1", target: "lab/game-agent-1:1", bucket: "STALLED"' > "$SNAP"; sample_at 600
  rowj 'session_id: "s1", target: "lab/game-agent-1:1", bucket: "NEEDS"' > "$SNAP"; sample_at 1200
  rowj 'session_id: "s1", target: "lab/game-agent-1:1", bucket: "WORKING"' > "$SNAP"; sample_at 1800
  { printf '%s\t%s\tfail\tEditMode\tw\tfeat/a\tgame\n' $((T0 + 3600)) $((T0 - 3600))
    printf '%s\t%s\tpass\tEditMode\tw\tfeat/a\tgame\n' $((T0 + 3600)) $((T0 + 0))
    printf '%s\t%s\ttimeout\tPlayMode\tw\tfeat/b\tgame\n' $((T0 + 3600)) $((T0 + 1800)); } > "$BENCH_RUNS_TSV"
}

@test "bottleneck: the table ranks the hours lost, biggest first, with the branches behind the failures" {
  stub_pool_waits
  losses_fixture
  BENCH_NOW=$((T0 + 3600)) run "$SUBJECT" bottleneck
  assert_success
  assert_line --index 4 '| Pool queue: unity | 300 | job-hours | 600 jobs in 24h waited a mean 30m |'
  assert_line --index 5 '| Local runs not passed | 2.5 | editor-hours | of 3.5h on all local runs |'
  assert_output --partial '| Sessions stalled | 0.2 | session-hours | lab/game-agent-1:1 0.2h |'
  refute_output --partial 'macos'
  assert_output --partial '| feat/a | 1 | 2 |'
  assert_output --partial '| feat/b | 1 | 0.5 |'
}

@test "bottleneck: prometheus down is written down, and the other rows still print" {
  stub_prom 'exit 7'
  losses_fixture
  BENCH_NOW=$((T0 + 3600)) run "$SUBJECT" bottleneck
  assert_success
  assert_output --partial '| Pool queues | ? | job-hours | prometheus unreadable |'
  assert_output --partial '| Local runs not passed | 2.5 |'
}
