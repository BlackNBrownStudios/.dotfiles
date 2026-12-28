#!/usr/bin/env bats
# fleet-bench, the scorecard (lib/scorecard.sh): bottleneck checks, stats, sessions, the scorecard file and its sections (KPIs, breakdown, headline, trainee).
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.
# shard-seconds: 31 (estimated at 0.9 s a test, the rate the old fleet_bench_reports.bats measured; tests/shard.sh reads it until main's table lists this file)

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
  run bash -c 'source "$1"; BENCH_NOW=$2 window_stats $2 | jq -r "select(.target == \"t/h\") | [.minutes.HELD, .stalled_min, .stalled_now_min] | @tsv"' _ "$SUBJECT_SRC" $((T0 + 3600))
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
  run bash -c '. "$1/sentinel-watch.sh"; SENTINEL_QUARANTINE="$2" watch_quarantined "$3" fleet-bottleneck' _ "$BENCH_LIB_DIR" "$SANDBOX/wq" "$SANDBOX/wstate"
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
  run bash -c '. "$1/sentinel-watch.sh"; SENTINEL_QUARANTINE="$2" watch_quarantined "$3" fleet-bottleneck' _ "$BENCH_LIB_DIR" "$SANDBOX/wq" "$SANDBOX/wstate"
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
# about 24h on the Bottlenecks row and in --check. Four samples 10h apart (BENCH_GAP_CAP_MIN at 10h so each gap
# counts whole): t/w waits on the human and t/s is STALLED in all of them, so at 30h each run is 30h old, and
# the 24h window holds only the last three samples.
@test "bottleneck: a wait and a stall that began before the 24h window read their whole length in --check and on the Bottlenecks row, not BENCH_WINDOW_H (ar-9480)" {
  local i
  export BENCH_GAP_CAP_MIN=600 BENCH_WINDOW_H=24
  for ((i = 0; i <= 3; i++)); do
    { rowj 'session_id: "w", target: "t/w", bucket: "NEEDS"'
      rowj 'session_id: "s", target: "t/s", bucket: "STALLED"'
    } > "$SNAP"
    sample_at $((i * 36000))
  done
  printf '%s\n' waiting_session_hours_max=25 stalled_session_hours_max=25 > "$KPI_THRESHOLDS"
  BENCH_NOW=$((T0 + 108000 + 60)) run "$SUBJECT" bottleneck --check waiting
  assert_failure 1
  assert_output '1 session waiting on you now, unanswered past 25h: t/w 30h'
  BENCH_NOW=$((T0 + 108000 + 60)) run "$SUBJECT" bottleneck --check stalled
  assert_failure 1
  assert_output '1 session stalled now, unmoved past 25h: t/s 30h'
  BENCH_NOW=$((T0 + 108000 + 60)) run "$SUBJECT" bottleneck --json
  assert_success
  assert_equal "$(jq -r '.rows[] | select(.key == "waiting") | .detail' <<<"$output")" 't/w 20h (30h unbroken)'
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

@test "bottleneck --check pools: every pool whose mean wait a job is past pool_wait_mean_minutes_max is named, the longest mean first; volume alone does not trip (ar-5153, ask fk1NdO)" {
  stub_pools "unity 30.5 61" "macos 26 26" "light 150 7000" "heavy 0 0"
  printf '%s\n' pool_wait_mean_minutes_max=2 > "$KPI_THRESHOLDS"
  run "$SUBJECT" bottleneck --check pools
  assert_failure 1
  # one line, each pool with the jobs its hours sum and the workflow that waited most: a fix row's cause (ar-9454);
  # light's 150 job-hours are 7000 jobs at a 1.3m mean, inside the bound
  assert_output 'pool mean waits past 2m a job over the last 24h: macos 26h (26 jobs in 24h waited a mean 60m), unity 30.5h (61 jobs in 24h waited a mean 30m; most: o/r ci 2h)'
  # NEGATIVE CONTROL: the same waits at the bound pass quietly
  printf '%s\n' pool_wait_mean_minutes_max=60 > "$KPI_THRESHOLDS"
  run "$SUBJECT" bottleneck --check pools
  assert_success
  assert_output ''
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

@test "bottleneck: --json and the scorecard section read one set of rows (ar-5152)" {
  stalled_fixture
  BENCH_NOW=$((T0 + 2400 + 60)) run "$SUBJECT" bottleneck --json
  assert_success
  run jq -r '.rows[] | select(.key == "stalled") | [(.h * 10 | round), (.top | length), .detail] | @tsv' <<<"$output"
  assert_output "$(printf '17\t3\tt/a 0.7h, t/b 0.5h, t/c 0.3h')"
  BENCH_NOW=$((T0 + 2400 + 60)) run "$SUBJECT" bottleneck
  assert_line '| Sessions stalled | 1.7 | session-hours | t/a 0.7h, t/b 0.5h, t/c 0.3h |'
}

@test "negative control: without the cap the outage would count as 180 stalled minutes" {
  rowj 'bucket: "STALLED"' > "$SNAP"; sample_at 0
  rowj 'bucket: "WORKING"' > "$SNAP"; sample_at 10800
  run bash -c 'source "$1"; BENCH_GAP_CAP_MIN=999 window_stats $2 | jq .stalled_min' _ "$SUBJECT_SRC" $((T0 + 10800))
  assert_output 180
}

@test "nudges count each time the shepherd's nudge flag turns on" {
  rowj 'nudged: false' > "$SNAP"; sample_at 0
  rowj 'nudged: true' > "$SNAP"; sample_at 600
  rowj 'nudged: true' > "$SNAP"; sample_at 1200
  rowj 'nudged: false' > "$SNAP"; sample_at 1800
  rowj 'nudged: true' > "$SNAP"; sample_at 2400
  run bash -c 'source "$1"; window_stats $2 | jq .nudges' _ "$SUBJECT_SRC" $((T0 + 2400))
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

@test "scorecard writes the dated file and latest.md, joining session-outcomes by session_id" {
  export BENCH_SCORECARD_DIR="$HOME/lab/bench" BENCH_OUTCOMES_DIR="$HOME/.agent/outcomes"
  mkdir -p "$BENCH_OUTCOMES_DIR/game"
  echo '{"session_id":"a","prs_merged":1,"reverted_7d":0,"cost_usd":2.5}' > "$BENCH_OUTCOMES_DIR/game/2026-10.jsonl"
  echo '{"session_id":"a","prs_merged":3,"reverted_7d":1,"cost_usd":9.991}' >> "$BENCH_OUTCOMES_DIR/game/2026-10.jsonl"
  rowj 'phases_done: 1' > "$SNAP"; sample_at 0
  rowj 'phases_done: 2' > "$SNAP"; sample_at 600
  BENCH_NOW=$((T0 + 600)) run "$SUBJECT" scorecard
  assert_success
  day=$(date -d "@$((T0 + 600))" +%F)
  assert_output "$BENCH_SCORECARD_DIR/$day.md"
  cmp "$BENCH_SCORECARD_DIR/$day.md" "$BENCH_SCORECARD_DIR/latest.md"
  # The per-session join is fleet-bench sessions' row (day-log's Sessions table); the scorecard has no Sessions table.
  run grep -c '^| lab/game-agent-1:1 ' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output 0
  BENCH_NOW=$((T0 + 600)) run "$SUBJECT" sessions --json
  run jq -c '[.target, .phase, .ticked, .prs_merged, .reverts, .cost_usd]' <<<"$output"
  assert_output '["lab/game-agent-1:1","2/4",1,3,1,9.99]'
}

@test "scorecard: a rule's problem line keeps its = sign, and the counts become bullets" {
  export BENCH_SCORECARD_DIR="$HOME/lab/bench" RULES_REGISTER="$HOME/rules.jsonl"
  echo gone > "$HOME/r.md"
  jq -nc --arg s "$HOME/r.md" '{source: $s, anchor: "a=b left its source", kind: "invariant"}' > "$RULES_REGISTER"
  rowj 'phases_done: 1' > "$SNAP"; sample_at 0
  BENCH_NOW=$((T0 + 60)) run "$SUBJECT" scorecard
  assert_success
  run grep -E '^- (stale|rules):' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output "$(printf -- '- rules: 1\n- stale: r.md: a=b left its source')"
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

@test "scorecard carries the KPI table right after the headline, then the forecast, before the breakdown, the queue, the epics, the release windows, the models, the trainee line, the sources, the canary lanes, the task matrix, the sizes, the sections, the agent depth and the session time" {
  kpi_setup; kpi_fixture
  export BENCH_SCORECARD_DIR="$HOME/lab/bench"
  rowj 'phases_done: 1' > "$SNAP"; sample_at 0
  "$SUBJECT" scorecard
  run grep -e '^## [^V]' -e '^| revert_rate ' "$BENCH_SCORECARD_DIR/latest.md"
  assert_line --index 0 '## KPIs'
  assert_line --index 1 '| revert_rate | 0.25 | 0.2 | max 0.1 | past |'
  assert_line --index 2 '## Forecast'
  assert_line --index 3 '## Bottlenecks'
  assert_line --index 4 '## Where the time went'
  assert_line --index 5 '## Queue'
  assert_line --index 6 '## Epic ETAs'
  assert_line --index 7 '## Release windows'
  assert_line --index 8 '## Models'
  assert_line --index 9 '## Trainee'
  assert_line --index 10 '## Sources'
  assert_line --index 11 '## Canary lanes'
  assert_line --index 12 '## Task matrix'
  assert_line --index 13 '## Sizes and kinds'
  assert_line --index 14 '## Sections'
  assert_line --index 15 '## Agent depth'
  assert_line --index 16 '## Session time'
  refute_line '## Sessions'
}

@test "scorecard KPIs end with calls per passing wake and per wake, from agent-usage wakes" {
  kpi_setup; kpi_fixture
  export BENCH_SCORECARD_DIR="$HOME/lab/bench"
  rowj 'phases_done: 1' > "$SNAP"; sample_at 0
  echo '{"since":"24h","files":3,"rows":[{"trigger":"human","verdict":null,"wakes":4,"calls":40,"median":9,"p90":20,"cache_read_m":1},{"trigger":"background-task","verdict":"pass","wakes":231,"calls":2150,"median":6,"p90":14,"cache_read_m":2}],"all":{"wakes":235,"calls":2190,"median":6,"p90":17,"cache_read_m":3}}' > "$WAKES"
  "$SUBJECT" scorecard
  run sed -n '/^## KPIs/,/^## Bottlenecks/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output --partial '- calls per passing wake (24h): median 6 over 231 wakes, target 2 or fewer: past'
  assert_output --partial '- calls per wake, all (24h): median 6, p90 17 over 235 wakes'
}

@test "scorecard calls per wake: at target reads ok, no passing wake and an unreadable source say so" {
  kpi_setup; kpi_fixture
  export BENCH_SCORECARD_DIR="$HOME/lab/bench"
  rowj 'phases_done: 1' > "$SNAP"; sample_at 0
  echo '{"rows":[{"trigger":"background-task","verdict":"pass","wakes":5,"calls":10,"median":2,"p90":2,"cache_read_m":1}],"all":{"wakes":5,"calls":10,"median":2,"p90":2,"cache_read_m":1}}' > "$WAKES"
  run "$SUBJECT" scorecard; assert_success
  run grep 'calls per passing wake' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output '- calls per passing wake (24h): median 2 over 5 wakes, target 2 or fewer: ok'
  echo '{"rows":[],"all":{"wakes":0,"calls":0,"median":null,"p90":null,"cache_read_m":0}}' > "$WAKES"
  "$SUBJECT" scorecard
  run grep 'calls per' "$BENCH_SCORECARD_DIR/latest.md"
  assert_line --index 0 '- calls per passing wake (24h): - (no passing background-task wake)'
  assert_line --index 1 '- calls per wake, all (24h): -'
  rm "$WAKES"
  "$SUBJECT" scorecard
  run grep 'calls per' "$BENCH_SCORECARD_DIR/latest.md"
  assert_line --index 0 --partial '- calls per passing wake (24h): ? '
  assert_line --index 1 '- calls per wake, all (24h): ?'
}

@test "scorecard session time: hours per project, biggest first, human sessions the nightly saw this week" {
  kpi_setup
  export BENCH_SCORECARD_DIR="$HOME/lab/bench"
  rowj 'phases_done: 1' > "$SNAP"; sample_at 0
  mkdir -p "$BENCH_OUTCOMES_DIR/tools" "$BENCH_OUTCOMES_DIR/game" "$BENCH_OUTCOMES_DIR/idle" "$BENCH_OUTCOMES_DIR/_runner"
  local u='{work_min: 60, gate_min: 120, test_min: 30, jobs_min: 6, human_min: 12, parked_min: 18}'
  out_row tools "{session_id: \"t1\", project: \"tools\", updated_epoch: (\$t - 86400), time_use: $u}"
  out_row game "{session_id: \"g1\", project: \"game\", updated_epoch: (\$t - 86400), time_use: $u}"
  out_row game "{session_id: \"g2\", project: \"game\", updated_epoch: (\$t - 172800), time_use: $u}"
  # None of these count: too old, headless twice over, and a row from before the field.
  out_row game "{session_id: \"g3\", project: \"game\", updated_epoch: (\$t - 864000), time_use: $u}"
  out_row game "{session_id: \"r1\", project: \"game\", runner: true, updated_epoch: (\$t - 86400), time_use: $u}"
  out_row _runner "{session_id: \"r2\", project: \"_runner\", updated_epoch: (\$t - 86400), time_use: $u}"
  out_row idle '{session_id: "i1", project: "idle", updated_epoch: ($t - 86400), time_use: null}'
  "$SUBJECT" scorecard
  run bash -c "sed -n '/^## Session time/,/^## /p' \"\$1\" | grep '^| '" _ "$BENCH_SCORECARD_DIR/latest.md"
  assert_line --index 0 '| Project | Sessions | Work h | Gate h | Test h | Other jobs h | You h | Parked h |'
  assert_line --index 1 '| game | 2 | 2 | 4 | 1 | 0.2 | 0.4 | 0.6 |'
  assert_line --index 2 '| tools | 1 | 1 | 2 | 0.5 | 0.1 | 0.2 | 0.3 |'
  [ "${#lines[@]}" -eq 3 ]
}

@test "scorecard session time: says so when no row has it yet" {
  kpi_setup; kpi_fixture
  export BENCH_SCORECARD_DIR="$HOME/lab/bench"
  rowj 'phases_done: 1' > "$SNAP"; sample_at 0
  "$SUBJECT" scorecard
  run sed -n '/^## Session time/,/^## /p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output --partial '_No session has a time split from the nightly in this window yet._'
}

# --- the scorecard's breakdown

# stub_breakdown: prometheus answers the pool questions the scorecard asks
stub_breakdown() {
  stub_prom 'case "$*" in
  *topk*) echo "{\"status\":\"success\",\"data\":{\"result\":[]}}" ;;
  *queue_seconds_sum*) echo "{\"status\":\"success\",\"data\":{\"result\":[{\"metric\":{\"pool\":\"unity\"},\"value\":[1,\"300\"]},{\"metric\":{\"pool\":\"macos\"},\"value\":[1,\"0\"]}]}}" ;;
  *queue_seconds_count*) echo "{\"status\":\"success\",\"data\":{\"result\":[{\"metric\":{\"pool\":\"unity\"},\"value\":[1,\"600\"]}]}}" ;;
  *) exit 7 ;;
esac'
  stub_fleet_cost
}

# stub_fleet_cost [as_of]: the sampler's fleet-cost.json (sessions s1 $12.345 and nosample $5), and the
# hub Costs figures hub-figure prints from it: about $18, $3 API cash, $15 subscription burn
stub_fleet_cost() {
  jq -cn --argjson at "${1:-$((T0 + 3000))}" '{as_of_epoch: $at, total: {usd: 18.2, measured: 13.1, estimated: 5.1},
    by_session: [{sid: "s1", usd: 12.345}, {sid: "nosample", usd: 5}]}' > "$BENCH_FLEET_COST_FILE"
  printf '#!/usr/bin/env bash\ncase "$1" in costs_headline) echo 18 ;; costs_api_cash) echo 3 ;; costs_sub_burn) echo 15 ;; *) echo "?"; exit 1 ;; esac\n' \
    > "$SANDBOX/bin/fig-stub"
  chmod +x "$SANDBOX/bin/fig-stub"
  export BENCH_HUB_FIGURE_CMD=fig-stub
}

# scorecard_with_data: one session, a stall and a wait on you, runs on two branches, two merges
scorecard_with_data() {
  export BENCH_SCORECARD_DIR="$HOME/lab/bench" BENCH_OUTCOMES_DIR="$HOME/.agent/outcomes"
  export BENCH_RUNS_TSV="$SANDBOX/runs.tsv" BENCH_MERGES_TSV="$SANDBOX/merges.tsv"
  rowj 'session_id: "s1", target: "lab/game-agent-1:1", bucket: "WORKING"' > "$SNAP"; sample_at 0
  rowj 'session_id: "s1", target: "lab/game-agent-1:1", bucket: "STALLED"' > "$SNAP"; sample_at 600
  rowj 'session_id: "s1", target: "lab/game-agent-1:1", bucket: "NEEDS"' > "$SNAP"; sample_at 1200
  rowj 'session_id: "s1", target: "lab/game-agent-1:1", bucket: "WORKING"' > "$SNAP"; sample_at 1800
  { printf '%s\t%s\tfail\tEditMode\tw\tfeat/a\tgame\n' $((T0 + 3600)) $((T0 - 3600))
    printf '%s\t%s\tpass\tEditMode\tw\tfeat/a\tgame\n' $((T0 + 3600)) $((T0 + 0))
    printf '%s\t%s\ttimeout\tPlayMode\tw\tfeat/b\tgame\n' $((T0 + 3600)) $((T0 + 1800)); } > "$BENCH_RUNS_TSV"
  { printf 'game\t%s\n' $((T0 + 60)) $((T0 + 120)); echo '!other'; } > "$BENCH_MERGES_TSV"
  BENCH_NOW=$((T0 + 3600)) "$SUBJECT" scorecard >/dev/null
}

@test "breakdown: bottlenecks rank the hours lost, biggest first, with the branches behind the failures" {
  stub_breakdown
  scorecard_with_data
  run sed -n '/^## Bottlenecks/,/^## Where/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_line --index 4 '| Pool queue: unity | 300 | job-hours | 600 jobs in 24h waited a mean 30m |'
  assert_line --index 5 '| Local runs not passed | 2.5 | editor-hours | of 3.5h on all local runs |'
  assert_output --partial '| Sessions stalled | 0.2 | session-hours | lab/game-agent-1:1 0.2h |'
  refute_output --partial 'macos'
  assert_output --partial '| feat/a | 1 | 2 |'
  assert_output --partial '| feat/b | 1 | 0.5 |'
}

@test "breakdown: where the time went has spend, editor-hours and merges per project, and unknowns stay unknown" {
  stub_breakdown
  scorecard_with_data
  run sed -n '/^## Where/,/^## Queue/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output --partial 'Agent spend over 24h: about $18 (API cash $3, subscription burn $15), the hub Costs figure; $6 of it on sessions no sample saw, the gateway and helper calls.'
  assert_output --partial '| game | 1 | 0.2 | 0.2 | 0.2 | $12.35 | 3.5 | 2.5 | 2 |'
  # Per session the cost is fleet-bench sessions' row, which day-log's Sessions table reads.
  BENCH_NOW=$((T0 + 3600)) run "$SUBJECT" sessions --json
  assert_output --partial '"cost_24h":12.35'
}

@test "breakdown negative controls: a stale fleet-cost file prices no session, and an unreadable hub figure says so" {
  stub_breakdown
  stub_fleet_cost $((T0 + 3600 - 7201))   # past four of the 30-minute sampler's tries
  scorecard_with_data
  run sed -n '/^## Where/,/^## Queue/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output --partial 'Agent spend over 24h: about $18 (API cash $3, subscription burn $15), the hub Costs figure.'
  refute_output --partial 'no sample saw'
  assert_output --partial '| game | 1 | 0.2 | 0.2 | 0.2 | - |'
  BENCH_HUB_FIGURE_CMD=false BENCH_NOW=$((T0 + 3600)) "$SUBJECT" scorecard >/dev/null
  run grep '^Agent spend' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output 'Agent spend: the hub Costs figure is unreadable.'
}

@test "breakdown: a window other than 24h prices its sessions from the fleet cost of its own range, not the 24h file" {
  stub_breakdown
  printf '#!/usr/bin/env bash\necho "$*" >> "%s/fc-args"\necho %s\n' "$SANDBOX" "'{\"by_session\":[{\"sid\":\"s1\",\"usd\":7.5}]}'" > "$SANDBOX/bin/fc-stub"
  chmod +x "$SANDBOX/bin/fc-stub"
  BENCH_WINDOW_H=48 BENCH_FLEET_COST_CMD=fc-stub scorecard_with_data
  run sed -n '/^## Where/,/^## Queue/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output --partial '| game | 1 | 0.2 | 0.2 | 0.2 | $7.5 |'
  run cat "$SANDBOX/fc-args"
  assert_output --partial "--since $(date -d "@$((T0 + 3600 - 48 * 3600))" -Iseconds) --before $(date -d "@$((T0 + 3600))" -Iseconds)"
}

@test "breakdown: a project with unreadable merges shows a question mark, never zero" {
  stub_breakdown
  scorecard_with_data
  { printf 'game\t%s\n' $((T0 + 60)); echo '!game'; } > "$BENCH_MERGES_TSV"
  BENCH_NOW=$((T0 + 3600)) "$SUBJECT" scorecard >/dev/null
  run grep '^| game ' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output --partial '| ? |'
}

@test "breakdown: prometheus down is written down, and the rest of the scorecard still lands" {
  stub_prom 'exit 7'
  scorecard_with_data
  run cat "$BENCH_SCORECARD_DIR/latest.md"
  assert_output --partial '| Pool queues | ? | job-hours | prometheus unreadable |'
  assert_output --partial 'Agent spend: the hub Costs figure is unreadable.'
  assert_output --partial '| Local runs not passed | 2.5 |'
  assert_output --partial '## ETA accuracy'
}

@test "breakdown: agent depth reads the nightly's activity, top spender first" {
  scorecard_with_data
  mkdir -p "$BENCH_OUTCOMES_DIR/game"
  jq -cn '{session_id: "s1", prs_merged: 2, edits: 3, hard_errors: {tool_errors: 5},
    activity: {tool_calls: 50, edit_calls: 2, test_runs: 12, ci_polls: 4, api_messages: 60, tokens: 4000000, tokens_after_last_edit: 1000000}}' > "$BENCH_OUTCOMES_DIR/game/2026-10.jsonl"
  BENCH_NOW=$((T0 + 3600)) "$SUBJECT" scorecard >/dev/null
  run grep '^| lab/game-agent-1:1 | 12 ' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output '| lab/game-agent-1:1 | 12 | 6 | 4 | 50 | 10% | 60 | 4 | 25% |'
}

@test "breakdown: no edit call prints '-' in Spent after last edit, whatever the registry edits says" {
  scorecard_with_data
  mkdir -p "$BENCH_OUTCOMES_DIR/game"
  jq -cn '{session_id: "s1", prs_merged: 2, edits: 3, hard_errors: {tool_errors: 5},
    activity: {tool_calls: 50, edit_calls: 0, test_runs: 12, ci_polls: 4, api_messages: 60, tokens: 4000000, tokens_after_last_edit: 1000000}}' > "$BENCH_OUTCOMES_DIR/game/2026-10.jsonl"
  BENCH_NOW=$((T0 + 3600)) "$SUBJECT" scorecard >/dev/null
  run grep '^| lab/game-agent-1:1 | 12 ' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output '| lab/game-agent-1:1 | 12 | 6 | 4 | 50 | 10% | 60 | 4 | - |'
}

@test "breakdown: a session the nightly has not seen is not reported as idle" {
  scorecard_with_data
  run grep -c 'has been through the nightly yet' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output 1
}

@test "breakdown: outcomes past the kernel's one-argument limit still join to the sessions" {
  scorecard_with_data
  mkdir -p "$BENCH_OUTCOMES_DIR/game"
  jq -cn 'range(4000) | {session_id: "pad-\(.)", prs_merged: 1, reverted_7d: 0, cost_usd: 1.5, edits: 1, activity: {tool_calls: 1, test_runs: 1, ci_polls: 1, api_messages: 1, tokens: 1, tokens_after_last_edit: 1}}' > "$BENCH_OUTCOMES_DIR/game/2026-09.jsonl"
  jq -cn '{session_id: "s1", prs_merged: 7}' > "$BENCH_OUTCOMES_DIR/game/2026-10.jsonl"
  BENCH_NOW=$((T0 + 3600)) run "$SUBJECT" sessions --json
  assert_success
  assert_output --partial '"prs_merged":7'
}

@test "headline: a median ratio prints rounded" {
  rowj 'bucket: "WORKING"' > "$SNAP"; sample_at 0
  printf '{"done_epoch":%s,"ratio":1.3900000000000001}\n' "$T0" > "$FLEET_BENCH_DIR/scores.jsonl"
  BENCH_NOW=$T0 run "$SUBJECT" headline
  assert_output --partial 'median 1.39x of predicted'
}

@test "scorecard KPIs carry the nightly token-usage row, and say so when there is none" {
  kpi_setup; kpi_fixture
  export BENCH_SCORECARD_DIR="$HOME/lab/bench"
  rowj 'phases_done: 1' > "$SNAP"; sample_at 0
  "$SUBJECT" scorecard
  run sed -n '/^## KPIs/,/^## Bottlenecks/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output --partial '- tokens: ? (`tokens-stub` unreadable)'
  echo 'tokens 2026-10-28: 3.3B context over 28,337 responses' > "$TOKLINE"
  "$SUBJECT" scorecard
  run sed -n '/^## KPIs/,/^## Bottlenecks/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output --partial '- tokens 2026-10-28: 3.3B context over 28,337 responses'
}

@test "scorecard KPIs carry the comms snapshot row, and say so when there is none" {
  kpi_setup; kpi_fixture
  export BENCH_SCORECARD_DIR="$HOME/lab/bench"
  rowj 'phases_done: 1' > "$SNAP"; sample_at 0
  "$SUBJECT" scorecard
  run sed -n '/^## KPIs/,/^## Bottlenecks/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output --partial '- comms: ? (`comms-stub line` unreadable)'
  echo 'comms 2026-11-05: 7d 44% of 1,949 messages meet the standard' > "$COMMSLINE"
  "$SUBJECT" scorecard
  run sed -n '/^## KPIs/,/^## Bottlenecks/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output --partial '- comms 2026-11-05: 7d 44% of 1,949 messages meet the standard'
}

@test "scorecard KPIs carry what moved this week, and say so when day-log has none" {
  kpi_setup; kpi_fixture
  export BENCH_SCORECARD_DIR="$HOME/lab/bench"
  rowj 'phases_done: 1' > "$SNAP"; sample_at 0
  "$SUBJECT" scorecard
  run sed -n '/^## KPIs/,/^## Bottlenecks/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output --partial '- week: ? (`week-stub` unreadable)'
  echo 'week to 2026-10-27 (7 of 7 days): 14 merged (+7)' > "$WEEKLINE"
  "$SUBJECT" scorecard
  run sed -n '/^## KPIs/,/^## Bottlenecks/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output --partial '- week to 2026-10-27 (7 of 7 days): 14 merged (+7)'
}

@test "scorecard Trainee section: per pair runs, approved, rejected and landed from the lane-trainee runs; the pool and the floor from fleet-dispatch trainee-pool; unreadable reads ?" {
  kpi_setup; kpi_fixture
  export BENCH_SCORECARD_DIR="$HOME/lab/bench"
  export BENCH_OUTCOMES_DIR="$HOME/.agent/outcomes" BENCH_LANE_LOG="$SANDBOX/runs.jsonl" ITEMS="$SANDBOX/done.jsonl"
  export BENCH_DONE_ITEMS_CMD=done-stub
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$ITEMS" > "$SANDBOX/bin/done-stub"
  chmod +x "$SANDBOX/bin/done-stub"
  {
    echo '{"slug":"a","model":"glm","agent":"opencode-go","status":"ok","pr":"o/r#1","lane_run":"r1","review_fix":"small","outcome":"landed"}'
    echo '{"slug":"b","model":"glm","agent":"opencode-go","status":"failed","lane_run":"r2","outcome":"failed"}'
  } > "$ITEMS"
  now_iso=$(date -u -d "@$T0" +%FT%T+00:00)
  {
    echo "{\"id\":\"r1\",\"ts\":\"$now_iso\",\"lane\":\"trainee\",\"ran\":\"glm\",\"harness\":\"opencode-go\",\"outcome\":\"ok\"}"
    echo "{\"id\":\"r2\",\"ts\":\"$now_iso\",\"lane\":\"trainee\",\"ran\":\"glm\",\"harness\":\"opencode-go\",\"outcome\":\"redo\"}"
    echo "{\"id\":\"r3\",\"ts\":\"$now_iso\",\"lane\":\"trainee\",\"ran\":\"beam\",\"harness\":\"ocfree\",\"outcome\":\"failed\"}"
    echo "{\"id\":\"r4\",\"ts\":\"$now_iso\",\"lane\":\"opus\",\"ran\":\"opus\",\"outcome\":\"ok\"}"
  } > "$BENCH_LANE_LOG"
  printf '#!/usr/bin/env bash\necho %s\n' "'{\"rows\":9,\"eligible\":0,\"floor\":{\"state\":\"shut\",\"why\":\"k3s nodes red, and the gateway is not ready\"},\"refused\":[{\"count\":4,\"why\":\"it carries no #pts/N\"}]}'" > "$SANDBOX/bin/pool-stub"
  chmod +x "$SANDBOX/bin/pool-stub"
  export BENCH_TRAINEE_CMD=pool-stub BENCH_PROMOTE_CMD=true   # model-lane score --dry gives no trainee line
  rowj 'phases_done: 1' > "$SNAP"; sample_at 0
  BENCH_NOW=$T0 "$SUBJECT" scorecard
  run sed -n '/^## Trainee/,/^## Sources/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output --partial '- Pool: 0 of 9 open agent-board rows, most turned away: it carries no #pts/N (4)'
  assert_output --partial '- Floor now: shut, k3s nodes red, and the gateway is not ready'
  assert_output --partial '| opencode:glm | 2 | 1 | 1 | 1 | 0 | 1 |'
  assert_output --partial '| ocfree:beam | 1 | 0 | 0 | 0 | 0 | 0 |'
  refute_output --partial 'opus'
  assert_output --partial '- Nearest to promotion: no trainee pair waits on a promotion bar'
  # a pool the dispatcher cannot read says so, and the pair table still prints
  BENCH_TRAINEE_CMD=false BENCH_NOW=$T0 "$SUBJECT" scorecard
  run sed -n '/^## Trainee/,/^## Sources/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output --partial '- Pool and floor: ? (fleet-dispatch trainee-pool unreadable)'
  assert_output --partial '| opencode:glm | 2 | 1 | 1 | 1 | 0 | 1 |'
}

@test "scorecard Trainee section: each of the last 7 UTC days reads the items a free agent landed, else that day's floor causes from trainee-floor.jsonl (ar-10582)" {
  kpi_setup; kpi_fixture
  export BENCH_SCORECARD_DIR="$HOME/lab/bench"
  export BENCH_OUTCOMES_DIR="$HOME/.agent/outcomes" BENCH_LANE_LOG="$SANDBOX/runs.jsonl" ITEMS="$SANDBOX/done.jsonl" BENCH_TRAINEE_FLOOR_LOG="$SANDBOX/trainee-floor.jsonl"
  export BENCH_DONE_ITEMS_CMD=done-stub BENCH_TRAINEE_CMD=false BENCH_PROMOTE_CMD=true
  printf '#!/usr/bin/env bash\ncat "%s"\n' "$ITEMS" > "$SANDBOX/bin/done-stub"
  chmod +x "$SANDBOX/bin/done-stub"
  d0=$(date -u -d "@$T0" +%F) d1=$(date -u -d "@$(( T0 - 86400 ))" +%F) d2=$(date -u -d "@$(( T0 - 2 * 86400 ))" +%F) d7=$(date -u -d "@$(( T0 - 7 * 86400 ))" +%F)
  # landed today: two trainee runs; d1 landed only Claude's redo of a rejected trainee row, which keeps its trainee field; d7 is out of the window
  {
    echo "{\"slug\":\"a\",\"outcome\":\"landed\",\"finished\":\"${d0}T01:00:00Z\",\"agent\":\"nim\",\"trainee\":\"nim:nemotron\",\"lane_run\":\"r1\"}"
    echo "{\"slug\":\"b\",\"outcome\":\"landed\",\"finished\":\"${d0}T02:00:00Z\",\"lane_run\":\"r1\"}"
    echo "{\"slug\":\"c\",\"outcome\":\"landed\",\"finished\":\"${d1}T02:00:00Z\",\"agent\":\"claude\",\"trainee\":\"agy:carbon\",\"lane_run\":\"r2\"}"
    echo "{\"slug\":\"e\",\"outcome\":\"failed\",\"finished\":\"${d2}T02:00:00Z\",\"trainee\":\"nim:nemotron\"}"
  } > "$ITEMS"
  printf '%s\n' '{"id":"r1","lane":"trainee"}' '{"id":"r2","lane":"opus"}' > "$BENCH_LANE_LOG"
  {
    echo "{\"ts\":\"${d1}T03:00:00Z\",\"host\":\"workstation\",\"why\":\"shut, k3s nodes red\"}"
    echo "{\"ts\":\"${d1}T05:00:00Z\",\"host\":\"razer-laptop\",\"why\":\"shut, k3s nodes red\"}"
    echo "{\"ts\":\"${d1}T07:00:00Z\",\"host\":\"workstation\",\"why\":\"shut, k3s nodes red\"}"
    echo "{\"ts\":\"${d0}T03:00:00Z\",\"host\":\"workstation\",\"why\":\"gotrain has a slot, and no queued or board row is one it takes\"}"
    echo "{\"ts\":\"${d7}T03:00:00Z\",\"host\":\"workstation\",\"why\":\"out of the window\"}"
  } > "$BENCH_TRAINEE_FLOOR_LOG"
  rowj 'phases_done: 1' > "$SNAP"; sample_at 0
  BENCH_NOW=$T0 "$SUBJECT" scorecard
  run sed -n '/^## Trainee/,/^## Sources/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_line "  - $d0: 2 landed"
  assert_line "  - $d1: 0 landed; shut, k3s nodes red (workstation); shut, k3s nodes red (razer-laptop)"
  assert_line "  - $d2: 0 landed; no floor cause recorded"
  refute_output --partial 'gotrain has a slot'
  refute_output --partial 'out of the window'
  refute_output --partial "$d7"
  [ "$(grep -c '^  - 20' <<<"$output")" = 7 ]
  # an unreadable queue says so
  BENCH_DONE_ITEMS_CMD=false BENCH_NOW=$T0 "$SUBJECT" scorecard
  run sed -n '/^## Trainee/,/^## Sources/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output --partial "- Last 7 days: ? (the queue's done items unreadable)"
}

@test "scorecard Trainee section: the oldest of the 7 days counts an item filed under the day before that finished on it (ar-11531)" {
  kpi_setup; kpi_fixture
  export BENCH_SCORECARD_DIR="$HOME/lab/bench"
  export BENCH_OUTCOMES_DIR="$HOME/.agent/outcomes" BENCH_LANE_LOG="$SANDBOX/runs.jsonl" ITEMS="$SANDBOX/done.jsonl" BENCH_TRAINEE_FLOOR_LOG="$SANDBOX/trainee-floor.jsonl"
  export BENCH_DONE_ITEMS_CMD=done-stub BENCH_TRAINEE_CMD=false BENCH_PROMOTE_CMD=true
  # the stub reads --since as the queue does: by the done/<date> an item is filed under
  printf '#!/usr/bin/env bash\nwhile [ $# -gt 0 ]; do [ "$1" = --since ] && s=$2; shift; done\njq -c --arg s "$s" %s "%s"\n' "'select(.filed >= \$s)'" "$ITEMS" > "$SANDBOX/bin/done-stub"
  chmod +x "$SANDBOX/bin/done-stub"
  d6=$(date -u -d "@$(( T0 - 6 * 86400 ))" +%F) d7=$(date -u -d "@$(( T0 - 7 * 86400 ))" +%F)
  {
    echo "{\"slug\":\"a\",\"filed\":\"$d7\",\"outcome\":\"landed\",\"finished\":\"${d6}T03:00:00Z\",\"agent\":\"nim\",\"lane_run\":\"r1\"}"
    echo "{\"slug\":\"b\",\"filed\":\"$d6\",\"outcome\":\"landed\",\"finished\":\"${d6}T09:00:00Z\",\"agent\":\"nim\",\"lane_run\":\"r1\"}"
    echo "{\"slug\":\"c\",\"filed\":\"$d7\",\"outcome\":\"landed\",\"finished\":\"${d7}T22:00:00Z\",\"agent\":\"nim\",\"lane_run\":\"r1\"}"
  } > "$ITEMS"
  echo '{"id":"r1","lane":"trainee"}' > "$BENCH_LANE_LOG"
  : > "$BENCH_TRAINEE_FLOOR_LOG"
  rowj 'phases_done: 1' > "$SNAP"; sample_at 0
  BENCH_NOW=$T0 "$SUBJECT" scorecard
  run sed -n '/^## Trainee/,/^## Sources/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_line "  - $d6: 2 landed"
  refute_output --partial "$d7"
}

@test "scorecard: the nearest pair to promotion skips a class whose kind no trainee is offered" {
  kpi_setup; kpi_fixture
  export BENCH_SCORECARD_DIR="$HOME/lab/bench"
  # dispatch's own rule (kinds::kind_ok) reads this registry: check is human_only, fix is open
  echo '{"fix":{"enabled":true},"check":{"human_only":true,"enabled":true}}' > "$SANDBOX/kinds.json"
  export BENCH_KINDS="$SANDBOX/kinds.json" BENCH_PROMOTE_CMD=promote-stub
  # a barred class at 2 held bars does not beat the open class at 3
  printf '#!/usr/bin/env bash\necho "trainee check/- agy:neon: stays: landed 1 < 5; rated 0 < 10"\necho "trainee fix/s agy:neon: stays: landed 3 < 5; rated 4 < 10; CI runs on its PRs 2 < 10"\n' > "$SANDBOX/bin/promote-stub"
  chmod +x "$SANDBOX/bin/promote-stub"
  rowj 'phases_done: 1' > "$SNAP"; sample_at 0
  BENCH_NOW=$T0 "$SUBJECT" scorecard
  run sed -n '/^## Trainee/,/^## Sources/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output --partial '- Nearest to promotion: agy:neon fix/s, held by: landed 3 < 5; rated 4 < 10; CI runs on its PRs 2 < 10'
  # negative control: with the kind open again, the 2-bar check class is the nearest
  echo '{"fix":{"enabled":true},"check":{"enabled":true}}' > "$SANDBOX/kinds.json"
  BENCH_NOW=$T0 "$SUBJECT" scorecard
  run sed -n '/^## Trainee/,/^## Sources/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output --partial '- Nearest to promotion: agy:neon check/-, held by: landed 1 < 5; rated 0 < 10'
  # only a barred class: no feedable pair waits, and the line is no "?"
  echo '{"fix":{"enabled":true},"check":{"human_only":true,"enabled":true}}' > "$SANDBOX/kinds.json"
  printf '#!/usr/bin/env bash\necho "trainee check/- agy:neon: stays: landed 1 < 5; rated 0 < 10"\n' > "$SANDBOX/bin/promote-stub"
  BENCH_NOW=$T0 "$SUBJECT" scorecard
  run sed -n '/^## Trainee/,/^## Sources/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output --partial '- Nearest to promotion: no feedable pair waits'
  refute_output --partial 'agy:neon check/-, held by'
}

@test "scorecard: the Trainee section names the bars that hold the pair nearest to promotion" {
  kpi_setup; kpi_fixture
  export BENCH_SCORECARD_DIR="$HOME/lab/bench"
  cat > "$SANDBOX/bin/promote-stub" <<'STUB'
#!/usr/bin/env bash
cat <<'OUT'
opus feat/- claude:sonnet: stays: landed 1 < 5
trainee nim:nemotron: 63 runs, 14 approved, 22 rejected, 3 failed, 24 unrated; latest rejects: a / b
trainee chore/s nim:nemotron: stays: landed 0 < 5; rated 2 < 10; CI runs on its PRs 0 < 10
trainee fix/s nim:nemotron: stays: bad rate 0.462 > claude 0.074; CI runs on its PRs 6 < 10
trainee feat/s agy:hydrogen: stays: landed 1 < 5; landed rate 1 (low end 0.21) < claude 0.81 (low end 0.60) - 0.05; rated 2 < 10
trainee fix/m nim:nemotron: promoted 2026-12-01T00:00:00+00:00
trainee opencode-go:glm: stays: no classed trainee work yet
OUT
STUB
  chmod +x "$SANDBOX/bin/promote-stub"
  export BENCH_PROMOTE_CMD=promote-stub
  rowj 'phases_done: 1' > "$SNAP"; sample_at 0
  BENCH_NOW=$T0 "$SUBJECT" scorecard
  run sed -n '/^## Trainee/,/^## Sources/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output --partial '- Nearest to promotion: nim:nemotron fix/s, held by: bad rate 0.462 > claude 0.074; CI runs on its PRs 6 < 10'
  # a pair that clears every bar is the nearest, and the line says the next score promotes it
  printf '#!/usr/bin/env bash\necho "trainee fix/s nim:nemotron: would promote (all bars clear)"\necho "trainee feat/s agy:hydrogen: stays: landed 1 < 5"\n' > "$SANDBOX/bin/promote-stub"
  BENCH_NOW=$T0 "$SUBJECT" scorecard
  run sed -n '/^## Trainee/,/^## Sources/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output --partial '- Nearest to promotion: nim:nemotron fix/s clears every bar, so the next `model-lane score` promotes it'
  # a harness refusal is no bar: a pair failing two bars is nearer than a refused pair
  printf '#!/usr/bin/env bash\necho "trainee fix/s ocfree:x: stays: ocfree reports no end_reason (harnesses.json), so its ends cannot be told"\necho "trainee feat/s agy:hydrogen: stays: landed 1 < 5; rated 2 < 10"\n' > "$SANDBOX/bin/promote-stub"
  BENCH_NOW=$T0 "$SUBJECT" scorecard
  run sed -n '/^## Trainee/,/^## Sources/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output --partial '- Nearest to promotion: agy:hydrogen feat/s, held by: landed 1 < 5; rated 2 < 10'
  printf '#!/usr/bin/env bash\necho "trainee fix/s ocfree:x: stays: ocfree reports no end_reason (harnesses.json), so its ends cannot be told"\n' > "$SANDBOX/bin/promote-stub"
  BENCH_NOW=$T0 "$SUBJECT" scorecard
  run sed -n '/^## Trainee/,/^## Sources/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output --partial '- Nearest to promotion: none; every pair with classed work is refused (ocfree:x: ocfree reports no end_reason'
  # verdict lines in a shape the parser does not know read ?, never "no pair"
  printf '#!/usr/bin/env bash\necho "trainee fix agy:hydrogen: stays: landed 1 < 5"\necho "trainee agy:hydrogen: stays: no classed trainee work yet"\n' > "$SANDBOX/bin/promote-stub"
  BENCH_NOW=$T0 "$SUBJECT" scorecard
  run sed -n '/^## Trainee/,/^## Sources/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output --partial '- Nearest to promotion: ? (model-lane score --dry trainee lines unreadable)'
  # a verdict model-lane cannot give says so
  BENCH_PROMOTE_CMD=false BENCH_NOW=$T0 "$SUBJECT" scorecard
  run sed -n '/^## Trainee/,/^## Sources/p' "$BENCH_SCORECARD_DIR/latest.md"
  assert_output --partial '- Nearest to promotion: ? (model-lane score --dry unreadable)'
}
