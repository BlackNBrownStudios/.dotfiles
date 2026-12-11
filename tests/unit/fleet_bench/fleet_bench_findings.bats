#!/usr/bin/env bats
# fleet-bench, findings (lib/findings.sh): respond and loop with the loop_dark KPI, and the 2026-10-29 outage replay.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.
# shard-seconds: 30 (estimated at 0.9 s a test, the rate the old fleet_bench_reports.bats measured; tests/shard.sh reads it until main's table lists this file)

load 'common'
bats_require_minimum_version 1.5.0

# frow <rule> <scope> <episode offset> <epoch offset> <class>: one findings row, offsets from T0
frow() {
  mkdir -p "$FLEET_BENCH_DIR"
  jq -cn --argjson t "$T0" --arg r "$1" --arg s "$2" --argjson e "$3" --argjson n "$4" --arg c "$5" \
    '{epoch: ($t + $n), rule: $r, scope: $s, episode: ($t + $e), decision_class: $c,
      fact: "\($r) \($s) @\($t + $e)"}' >> "$FLEET_BENCH_DIR/findings.jsonl"
}

# Two episodes past the hour, both on the human's list: pool:other only paged, pool:mac paged and
# then a row filed 55 minutes in, recorded out of order. A third, shepherd-only, never reached the human.
loop_fixture() {
  frow starved pool:other -7200 -7200 shepherd; frow starved pool:other -7200 -3600 human; frow starved pool:other -7200 -600 human
  frow starved pool:mac -7200 -7200 shepherd; frow starved pool:mac -7200 -4000 human
  frow host-overload host:a -1800 -1800 shepherd; frow host-overload host:a -1800 -1200 shepherd
  BENCH_NOW=$((T0 - 3500)) "$SUBJECT" respond "starved pool:other @$((T0 - 7200))" shepherd paged
  BENCH_NOW=$((T0 - 3900)) "$SUBJECT" respond "starved pool:mac @$((T0 - 7200))" binks filed-row ar-9
  BENCH_NOW=$((T0 - 4000)) "$SUBJECT" respond "starved pool:mac @$((T0 - 7200))" shepherd paged
}

@test "respond records one row per act on a finding, and refuses a fact or an action it does not know" {
  kpi_setup
  run "$SUBJECT" respond 'starved pool:other @1700000000' binks asked ask-3
  assert_success
  run jq -c '[.epoch, .fact, .actor, .action, .ref]' "$FLEET_BENCH_DIR/responses.jsonl"
  assert_output "[$T0,\"starved pool:other @1700000000\",\"binks\",\"asked\",\"ask-3\"]"
  run "$SUBJECT" respond 'starved pool:other @1700000000' binks held
  assert_failure 2
  run "$SUBJECT" respond 'starved pool:other' binks asked
  assert_failure 2
  run wc -l < "$FLEET_BENCH_DIR/responses.jsonl"
  assert_output 1
}

@test "loop: an episode that reached the human with only pages is dark; one with a filed row is not" {
  kpi_setup; loop_fixture
  run "$SUBJECT" loop --json
  assert_success
  run jq -sc 'sort_by(.scope) | map([.scope, .dark, .open, .first_response_min, .human_at != null, .responses])' <<<"$output"
  assert_output '[["host:a",false,true,null,false,[]],["pool:mac",false,false,55,true,["paged","filed-row"]],["pool:other",true,true,null,true,["paged"]]]'
  run "$SUBJECT" loop
  assert_line --index 0 'loop, 7d: 3 episodes, 1 dark (1 still firing), first response after 55m median'
  assert_line --partial 'DARK   firing   starved pool:other'
  assert_line --partial '55m    cleared  starved pool:mac'
}

@test "loop --firing: one sentence per dark episode still firing, and nothing when none fires" {
  kpi_setup; loop_fixture
  run "$SUBJECT" loop --firing
  assert_success
  assert_output "Finding starved pool:other @$((T0 - 7200)) has been yours for 60m and still fires, with nothing done but a page. Run fleet-bench loop."
  BENCH_NOW=$((T0 - 3000)) "$SUBJECT" respond "starved pool:other @$((T0 - 7200))" binks asked ask-4
  run "$SUBJECT" loop --firing
  assert_success
  assert_output ''
}

@test "loop: no findings is a line, never an error; a bad flag is a usage error" {
  kpi_setup
  run "$SUBJECT" loop
  assert_success
  assert_output 'loop: no finding episodes in 7d'
  run "$SUBJECT" loop --text
  assert_failure 2
}

@test "kpi: loop_dark counts dark episodes still firing, and improve names it past loop_dark_max" {
  kpi_setup; loop_fixture
  echo loop_dark_max=0 >> "$KPI_THRESHOLDS"
  run "$SUBJECT" kpi
  assert_line '| loop_dark (now) | 1 | - | max 0 | past |'
  run "$SUBJECT_TRIAGE" improve --json
  assert_success
  assert_equal "$(jq -r .kpi <<<"$output")" loop_dark
}

@test "kpi: loop_dark reads only the dark episode still firing, the cleared one is left out" {
  kpi_setup; loop_fixture
  frow starved pool:old -200000 -200000 shepherd; frow starved pool:old -200000 -190000 human
  BENCH_NOW=$((T0 - 190000)) "$SUBJECT" respond "starved pool:old @$((T0 - 200000))" shepherd paged
  run "$SUBJECT" kpi --json
  assert_success
  assert_equal "$(jq -c '[.loop_dark["7d"], has("loop_dark_7d")]' <<<"$output")" '[1,false]'
}

eval_at() { BENCH_NOW="$(clock "$@")" "$SUBJECT" findings --run; }

# open_at <HH:MM> [next] -> "rule scope" per open finding, sorted
open_at() { BENCH_NOW="$(clock "$@")" "$SUBJECT" findings --json | jq -r '"\(.rule) \(.scope)"' | sort; }

fired() { eval_at "$@"; open_at "$@"; }

@test "findings: the pool signal first fires at 09:30, before anyone was looking" {
  use_fixture
  run fired 09:20
  refute_output --partial 'starved pool:unity'
  run fired 09:30
  assert_output --partial 'starved pool:unity'
}

@test "findings: throughput-drop first fires at 14:20, over five hours before the human found it" {
  use_fixture
  run fired 14:10
  refute_output --partial 'throughput-drop'
  run fired 14:20
  assert_output --partial 'throughput-drop unity-core-playground'
  run jq -r 'select(.rule == "throughput-drop") | .decision_class' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output human
}

# live_samples <n>: n WORKING samples for the project, 10 minutes apart, ending at 14:20
live_samples() {
  local k
  for ((k = 0; k < $1; k++)); do
    printf '{"epoch":%s,"project":"unity-core-playground","bucket":"WORKING"}\n' "$(( $(clock 14:20) - 600 * k ))"
  done > "$FLEET_BENCH_DIR/progress.jsonl"
}

@test "findings: under one live session in the window raises no throughput-drop, though 0.1 clears the ratio of a 24h average near 0" {
  use_fixture
  live_samples 1
  run fired 14:20
  refute_output --partial 'throughput-drop'
  refute_output --partial 'blind'
}

@test "findings: one session live for the whole window, less a missed sampler tick, still raises throughput-drop" {
  use_fixture
  live_samples 11
  run fired 14:20
  assert_output --partial 'throughput-drop unity-core-playground'
}

@test "findings: the quiet morning after raises no starved or throughput-drop" {
  use_fixture
  for t in 00:30 01:30 02:30 03:30 04:30 05:30; do
    run fired "$t" next
    refute_output --partial starved
    refute_output --partial throughput-drop
  done
}

@test "findings: a host over its mark on 3 samples fires, one short of that does not" {
  use_fixture
  run fired 16:50
  refute_output --partial 'host-overload mac-studio'
  run fired 17:00
  assert_output --partial 'host-overload mac-studio'
}

@test "findings: a gap inside the clear window is one episode, a recurrence after it is a new one" {
  use_fixture
  # The pool queue dropped under an hour at 10:40 and was back at 11:30.
  for t in 09:30 10:30 10:40 11:30 12:30 13:30 14:30 15:30 16:30; do eval_at "$t"; done
  run episode 'starved pool:unity'
  assert_output 1
  eval_at 21:20
  run episode 'starved pool:unity'
  assert_output 2
}

@test "findings: a starved pool names the repos whose jobs wait in it, and none when it cannot tell" {
  use_fixture
  eval_at 09:30
  run jq -c 'select(.scope == "pool:unity") | .repos' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output null
  rm "$FLEET_BENCH_DIR/findings.jsonl"
  { cat "$FX/prom.tsv"; printf 'cc:pool_waiting_repo\t%s\t%s\t%s\n' unity/unity-core-playground "$(clock 09:30)" 3 light/platform "$(clock 09:30)" 1; } > "$SANDBOX/prom.tsv"
  BENCH_PROM_TSV="$SANDBOX/prom.tsv" eval_at 09:30
  run jq -c 'select(.scope == "pool:unity") | .repos' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output '["unity-core-playground"]'
}

@test "findings: a starved kind with no slots row reads the fleet's slots, and its own jobs never read labels" {
  use_fixture
  # ar-3729: a kind running no job read busy 0 of 6 as labels. Its busy share decides no bind now, and a
  # kind with no slots row of its own reads the fleet's (another pool, 6 of 6 taken) and says so.
  { grep -v '^cc:pool_busy	unity\|^cc:pool_slots	unity' "$FX/prom.tsv"
    printf 'cc:pool_busy\tunity\t%s\t0\n' "$(clock 09:30)"
    printf 'cc:pool_slots\theavy\t%s\t6\ncc:pool_busy\theavy\t%s\t6\n' "$(clock 09:30)" "$(clock 09:30)"; } > "$SANDBOX/prom.tsv"
  BENCH_PROM_TSV="$SANDBOX/prom.tsv" eval_at 09:30
  run jq -r 'select(.scope == "pool:unity") | "\(.bind) \(.conclusion)"' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output "capacity oldest job waited 1h06m with 6/6 slots busy in the fleet (the pool has no slots row): demand is over the pool's capacity"
  rm "$FLEET_BENCH_DIR/findings.jsonl"
  # No pool slots series: the rule is blind and says so, never a guess from the kind's jobs.
  grep -v '^cc:pool_slots	' "$FX/prom.tsv" > "$SANDBOX/noslots.tsv"
  BENCH_PROM_TSV="$SANDBOX/noslots.tsv" run fired 09:30
  assert_output --partial 'blind prom:cc:pool_slots'
}

@test "findings: the local gates pool (busy row, no slots) adds no taken slots to a starved pool" {
  use_fixture
  # ar-1836: cc:pool_busy{pool="gates"} counts running gates, which hold no pool slot. Summed in, 5/6 read 9/6.
  { cat "$FX/prom.tsv"; printf 'cc:pool_busy\tgates\t%s\t4\n' "$(clock 09:30)"; } > "$SANDBOX/prom.tsv"
  BENCH_PROM_TSV="$SANDBOX/prom.tsv" eval_at 09:30
  run jq -r 'select(.scope == "pool:unity") | "\(.bind) \(.conclusion)"' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output "capacity oldest job waited 1h06m with 5/6 slots busy: demand is over the pool's capacity"
  rm "$FLEET_BENCH_DIR/findings.jsonl"
  # The matching-slots wording prints the pool total too: 5 of 6, never the gates' 4 on top.
  { cat "$SANDBOX/prom.tsv"
    printf 'cc:pool_match_slots\tunity\t%s\t2\ncc:pool_match_busy\tunity\t%s\t2\ncc:pool_match_runners\tunity\t%s\t2\n' "$(clock 09:30)" "$(clock 09:30)" "$(clock 09:30)"
    printf 'cc:pool_match_labels\tunity/self-hosted,linux,unity-full\t%s\t1\n' "$(clock 09:30)"; } > "$SANDBOX/match.tsv"
  BENCH_PROM_TSV="$SANDBOX/match.tsv" eval_at 09:30
  run jq -r 'select(.scope == "pool:unity") | "\(.evidence.numbers.pool_busy)/\(.evidence.numbers.pool_slots)"' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output "5/6"
}

@test "findings: a starved pool reads its own slots, never the fleet's sum (hc-1457)" {
  use_fixture
  # 2026-12-01: unity read 22/640 busy, its 12 slots summed with forgejo's 177 and the personal sets'.
  { cat "$FX/prom.tsv"; printf 'cc:pool_slots\tforgejo\t%s\t177\ncc:pool_busy\tforgejo\t%s\t0\n' "$(clock 09:30)" "$(clock 09:30)"; } > "$SANDBOX/prom.tsv"
  BENCH_PROM_TSV="$SANDBOX/prom.tsv" eval_at 09:30
  run jq -r 'select(.scope == "pool:unity") | "\(.evidence.numbers.busy)/\(.evidence.numbers.slots) \(.conclusion)"' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output "5/6 oldest job waited 1h06m with 5/6 slots busy: demand is over the pool's capacity"
  rm "$FLEET_BENCH_DIR/findings.jsonl"
  # A waiting pool with no slots row of its own falls back to the fleet's, and says so.
  { cat "$SANDBOX/prom.tsv"
    printf 'cc:pool_oldest_wait_seconds\tunity-build\t%s\t7200\ncc:pool_waiting\tunity-build\t%s\t3\n' "$(clock 09:30)" "$(clock 09:30)"; } > "$SANDBOX/norow.tsv"
  BENCH_PROM_TSV="$SANDBOX/norow.tsv" eval_at 09:30
  run jq -r 'select(.scope == "pool:unity-build") | .conclusion' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output "oldest job waited 2h00m with 5/183 slots busy in the fleet (the pool has no slots row): demand is over the pool's capacity"
  rm "$FLEET_BENCH_DIR/findings.jsonl"
  # ar-3729: the pool has its slots row and none of its own jobs running, every slot taken by another kind.
  # Its share is not demand and not proven labels: the conclusion says the rest is unread, the bind stays capacity.
  { grep -v '^cc:pool_busy	unity' "$FX/prom.tsv"; printf 'cc:pool_busy\tunity\t%s\t0\n' "$(clock 09:30)"; } > "$SANDBOX/kinds.tsv"
  BENCH_PROM_TSV="$SANDBOX/kinds.tsv" eval_at 09:30
  run jq -r 'select(.scope == "pool:unity") | "\(.bind) \(.conclusion)"' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output "capacity oldest job waited 1h06m with 0/6 slots busy: its own jobs hold 0 of its 6 slots; jobs of other kinds may hold the rest, or labels bind, unread"
}

@test "findings: a starved pool says what binds it; pool other is always labels" {
  use_fixture
  eval_at 09:30
  run jq -r 'select(.scope == "pool:unity") | "\(.bind) \(.conclusion)"' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output "capacity oldest job waited 1h06m with 5/6 slots busy: demand is over the pool's capacity"
  rm "$FLEET_BENCH_DIR/findings.jsonl"
  # 2026-11-05: jobs pinned to one host carry no pool label, so the exporter files them under other.
  { cat "$FX/prom.tsv"
    printf 'cc:pool_oldest_wait_seconds\tother\t%s\t7200\ncc:pool_waiting\tother\t%s\t5\n' "$(clock 09:30)" "$(clock 09:30)"
    printf 'cc:pool_busy\tother\t%s\t2\ncc:pool_slots\tother\t%s\t2\n' "$(clock 09:30)" "$(clock 09:30)"; } > "$SANDBOX/prom.tsv"
  BENCH_PROM_TSV="$SANDBOX/prom.tsv" eval_at 09:30
  run jq -r 'select(.scope == "pool:other") | .bind' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output labels
  rm "$FLEET_BENCH_DIR/findings.jsonl"
  # Every slot the pin can use is busy: the conclusion names the pin, and the row stays for sweep-cancel.
  { cat "$SANDBOX/prom.tsv"
    printf 'cc:pool_match_slots\tother\t%s\t2\ncc:pool_match_busy\tother\t%s\t2\ncc:pool_match_runners\tother\t%s\t2\n' "$(clock 09:30)" "$(clock 09:30)" "$(clock 09:30)"
    printf 'cc:pool_match_labels\tother/host-razer-laptop\t%s\t1\n' "$(clock 09:30)"; } > "$SANDBOX/pinned.tsv"
  BENCH_PROM_TSV="$SANDBOX/pinned.tsv" eval_at 09:30
  run jq -r 'select(.scope == "pool:other") | "\(.bind) \(.conclusion)"' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output "labels oldest job waited 2h00m with 2/2 slots busy among those matching its labels (host-razer-laptop), 2/2 in the pool: the jobs are pinned to a host, so the slots of the pin bind, not the pool"
  rm "$FLEET_BENCH_DIR/findings.jsonl"
  # A pin that also asks for runner labels is still a pin.
  sed 's|other/host-razer-laptop|other/host-razer-laptop,linux,self-hosted|' "$SANDBOX/pinned.tsv" > "$SANDBOX/pinned-more.tsv"
  BENCH_PROM_TSV="$SANDBOX/pinned-more.tsv" eval_at 09:30
  run jq -r 'select(.scope == "pool:other") | .conclusion' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output --partial "the jobs are pinned to a host"
  rm "$FLEET_BENCH_DIR/findings.jsonl"
  # A free slot the pin can use is a fault again.
  { grep -v '^cc:pool_match_busy' "$SANDBOX/pinned.tsv"
    printf 'cc:pool_match_busy\tother\t%s\t1\n' "$(clock 09:30)"; } > "$SANDBOX/free.tsv"
  BENCH_PROM_TSV="$SANDBOX/free.tsv" eval_at 09:30
  run jq -r 'select(.scope == "pool:other") | .conclusion' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output --partial "admission or labels bind, not capacity"
  rm "$FLEET_BENCH_DIR/findings.jsonl"
  # A pool:other row with no host label keeps the general sentence.
  sed 's|other/host-razer-laptop|other/self-hosted,custom|' "$SANDBOX/pinned.tsv" > "$SANDBOX/unmapped.tsv"
  BENCH_PROM_TSV="$SANDBOX/unmapped.tsv" eval_at 09:30
  run jq -r 'select(.scope == "pool:other") | .conclusion' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output --partial "admission or labels bind, not capacity"
}

@test "findings: a starved pool reports the slots that match the waiting jobs, not the pool's total" {
  use_fixture
  # 2026-11-05: 8/10 unity slots busy, but the jobs wanted self-hosted,linux,unity-full, which only 2 matched.
  { cat "$FX/prom.tsv"
    printf 'cc:pool_match_slots\tunity\t%s\t2\ncc:pool_match_busy\tunity\t%s\t2\ncc:pool_match_runners\tunity\t%s\t2\n' "$(clock 09:30)" "$(clock 09:30)" "$(clock 09:30)"
    printf 'cc:pool_match_labels\tunity/self-hosted,linux,unity-full\t%s\t1\n' "$(clock 09:30)"; } > "$SANDBOX/prom.tsv"
  BENCH_PROM_TSV="$SANDBOX/prom.tsv" eval_at 09:30
  run jq -r 'select(.scope == "pool:unity") | "\(.bind) \(.conclusion)"' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output "capacity oldest job waited 1h06m with 2/2 slots busy among those matching its labels (self-hosted,linux,unity-full), 5/6 in the pool: demand is over the matching slots' capacity"
  rm "$FLEET_BENCH_DIR/findings.jsonl"
  # Matching slots sit idle: the labels or admission bind, whatever the pool total says.
  { cat "$FX/prom.tsv"
    printf 'cc:pool_match_slots\tunity\t%s\t4\ncc:pool_match_busy\tunity\t%s\t1\n' "$(clock 09:30)" "$(clock 09:30)"; } > "$SANDBOX/prom.tsv"
  BENCH_PROM_TSV="$SANDBOX/prom.tsv" eval_at 09:30
  run jq -r 'select(.scope == "pool:unity") | .bind' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output labels
  rm "$FLEET_BENCH_DIR/findings.jsonl"
  # No runner has the labels at all.
  { cat "$FX/prom.tsv"
    printf 'cc:pool_match_slots\tunity\t%s\t0\ncc:pool_match_busy\tunity\t%s\t0\ncc:pool_match_runners\tunity\t%s\t0\n' "$(clock 09:30)" "$(clock 09:30)" "$(clock 09:30)"; } > "$SANDBOX/prom.tsv"
  BENCH_PROM_TSV="$SANDBOX/prom.tsv" eval_at 09:30
  run jq -r 'select(.scope == "pool:unity") | .bind' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output labels
  rm "$FLEET_BENCH_DIR/findings.jsonl"
  # The runners that have them are all down: admission (host health), not labels.
  { cat "$FX/prom.tsv"
    printf 'cc:pool_match_slots\tunity\t%s\t0\ncc:pool_match_busy\tunity\t%s\t0\ncc:pool_match_runners\tunity\t%s\t2\n' "$(clock 09:30)" "$(clock 09:30)" "$(clock 09:30)"; } > "$SANDBOX/prom.tsv"
  BENCH_PROM_TSV="$SANDBOX/prom.tsv" eval_at 09:30
  run jq -r 'select(.scope == "pool:unity") | .bind' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output admission
}

@test "findings: a pool whose labels a scale set holds counts its running and Pending runner pods, so a capacity bind is no 0/0 labels fault" {
  use_fixture
  # ar-8796, 2026-12-10: arc-unity-test read 0/0 matching slots with 5 runner pods running and 5 Pending on node room and trees.
  { cat "$FX/prom.tsv"
    printf 'cc:pool_match_slots\tunity\t%s\t0\ncc:pool_match_busy\tunity\t%s\t0\ncc:pool_match_runners\tunity\t%s\t0\n' "$(clock 09:30)" "$(clock 09:30)" "$(clock 09:30)"
    printf 'cc:pool_match_pods\tunity\t%s\t5\ncc:pool_match_pending\tunity\t%s\t5\n' "$(clock 09:30)" "$(clock 09:30)"
    printf 'cc:pool_match_labels\tunity/arc-unity-test\t%s\t1\ncc:pool_match_sets\tunity/arc-unity-test\t%s\t1\n' "$(clock 09:30)" "$(clock 09:30)"; } > "$SANDBOX/prom.tsv"
  BENCH_PROM_TSV="$SANDBOX/prom.tsv" eval_at 09:30
  run jq -r 'select(.scope == "pool:unity") | "\(.bind) \(.evidence.numbers.pods) \(.evidence.numbers.pending) \(.conclusion)"' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output "capacity 5 5 oldest job waited 1h06m for arc-unity-test: 5 runner pods placed, 5 Pending for node room (cpu, memory or a tree): the nodes' capacity binds, not admission or labels"
  rm "$FLEET_BENCH_DIR/findings.jsonl"
  # Every pod placed and none Pending: the set's own max binds, not node room.
  sed 's/^\(cc:pool_match_pending\tunity\t[0-9]*\t\)5$/\10/' "$SANDBOX/prom.tsv" > "$SANDBOX/atmax.tsv"
  BENCH_PROM_TSV="$SANDBOX/atmax.tsv" eval_at 09:30
  run jq -r 'select(.scope == "pool:unity") | "\(.bind) \(.conclusion)"' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output "capacity oldest job waited 1h06m for arc-unity-test: 5 runner pods placed, none Pending: demand is over the set's maxRunners, not admission or labels"
  rm "$FLEET_BENCH_DIR/findings.jsonl"
  # The set has no pod at all, running or Pending: nothing runs its jobs, so labels or admission still bind.
  sed 's/^\(cc:pool_match_pods\tunity\t[0-9]*\t\)5$/\10/; s/^\(cc:pool_match_pending\tunity\t[0-9]*\t\)5$/\10/' "$SANDBOX/prom.tsv" > "$SANDBOX/nopods.tsv"
  BENCH_PROM_TSV="$SANDBOX/nopods.tsv" eval_at 09:30
  run jq -r 'select(.scope == "pool:unity") | .bind' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output labels
}

@test "findings: full matching slots with most runners that fit withheld or offline read admission, not demand" {
  use_fixture
  # ar-3132, 2026-11-18: a playground gate waited 4h41m with 3 of about 13 Unity runners admitted, all busy.
  { cat "$FX/prom.tsv"
    printf 'cc:pool_match_slots\tunity\t%s\t3\ncc:pool_match_busy\tunity\t%s\t3\ncc:pool_match_runners\tunity\t%s\t13\n' "$(clock 09:30)" "$(clock 09:30)" "$(clock 09:30)"
    printf 'cc:pool_match_labels\tunity/unity,unity-gate\t%s\t1\n' "$(clock 09:30)"; } > "$SANDBOX/prom.tsv"
  BENCH_PROM_TSV="$SANDBOX/prom.tsv" eval_at 09:30
  run jq -r 'select(.scope == "pool:unity") | "\(.bind) \(.evidence.numbers.runners) \(.conclusion)"' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output "admission 13 oldest job waited 1h06m with 3/3 slots busy among those matching its labels (unity,unity-gate), 5/6 in the pool: only 3 of the 13 runners with its labels take jobs, the rest parked or offline: admission or host health binds, not demand"
  rm "$FLEET_BENCH_DIR/findings.jsonl"
  # One pinned slot out of 13 (the workstation under machine-mode) is still demand over capacity.
  sed 's/^\(cc:pool_match_slots\tunity\t[0-9]*\t\)3$/\112/; s/^\(cc:pool_match_busy\tunity\t[0-9]*\t\)3$/\112/' "$SANDBOX/prom.tsv" > "$SANDBOX/most.tsv"
  BENCH_PROM_TSV="$SANDBOX/most.tsv" eval_at 09:30
  run jq -r 'select(.scope == "pool:unity") | .bind' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output capacity
}

@test "findings: the live reader asks hub ci for the match rows, with the wait a job must have had" {
  # The label join is hub_core::ci's (its Rust test pool_match_counts_the_runners_that_fit...); this seam
  # only passes finding_pool_wait_s and keeps the rows.
  cat > "$SANDBOX/bin/ci-match-stub" <<'SH'
#!/bin/bash
printf 'wait=%s\n' "$1" >> "$SANDBOX/ci-match.args"
printf 'cc:pool_match_slots\tunity\t2\ncc:pool_match_busy\tunity\t1\ncc:pool_match_runners\tunity\t4\n'
printf 'cc:pool_match_labels\tunity/linux,self-hosted,unity-full\t1\n'
SH
  chmod +x "$SANDBOX/bin/ci-match-stub"
  export SANDBOX BENCH_CI_MATCH_CMD=ci-match-stub   # on PATH: the sandbox path has a space
  source "$SUBJECT_SRC"
  run prom_match_rows
  assert_success
  assert_line "cc:pool_match_slots	unity	2"
  assert_line "cc:pool_match_busy	unity	1"
  assert_line "cc:pool_match_runners	unity	4"
  assert_line "cc:pool_match_labels	unity/linux,self-hosted,unity-full	1"
  refute_line --partial cc:pool_match_unread
  run cat "$SANDBOX/ci-match.args"
  assert_output "wait=3600"
  # ar-4653: a hub that cannot read Prometheus is one unread row, never an empty answer that reads
  # as a match of nothing; the read above printed no such row.
  printf '#!/bin/bash\necho "hub ci: did not answer" >&2\nexit 1\n' > "$SANDBOX/bin/ci-match-stub"
  run prom_match_rows
  assert_success
  assert_output "cc:pool_match_unread	-	1"
}

@test "findings: a pool whose own slots are 0 is off, never demand over the fleet's capacity, and never reaches the human" {
  use_fixture
  # ar-7201, 2026-12-01: arc-unity-build maxRunners 0 on purpose read 0/580 slots busy, demand over capacity.
  { grep -v '^cc:pool_slots	unity	' "$FX/prom.tsv"
    printf 'cc:pool_slots\tunity\t%s\t0\ncc:pool_slots\tunity\t%s\t0\n' "$(clock 09:30)" "$(clock 10:30)"; } > "$SANDBOX/off.tsv"
  BENCH_PROM_TSV="$SANDBOX/off.tsv" eval_at 09:30
  run jq -r 'select(.scope == "pool:unity") | "\(.bind) \(.decision_class) \(.evidence.numbers.slots) \(.conclusion)"' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output "off report 0 pool off, 37 jobs queued: its scale set max is 0, so none can start; switched off, not short of capacity"
  # Past the hour it stays a report: nothing in an off pool is the human's to fix.
  BENCH_PROM_TSV="$SANDBOX/off.tsv" eval_at 10:30
  run jq -r 'select(.scope == "pool:unity") | .decision_class' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output "report
report"
  # Negative control: the same pool with slots is the capacity finding again.
  rm "$FLEET_BENCH_DIR/findings.jsonl"
  eval_at 09:30
  run jq -r 'select(.scope == "pool:unity") | .bind' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output capacity
}

@test "findings: a starved pool whose label match went unread says so, and falls back to the pool's slots" {
  use_fixture
  { cat "$FX/prom.tsv"; printf 'cc:pool_match_unread\t-\t%s\t1\n' "$(clock 09:30)"; } > "$SANDBOX/prom.tsv"
  BENCH_PROM_TSV="$SANDBOX/prom.tsv" eval_at 09:30
  run jq -r 'select(.scope == "pool:unity") | "\(.evidence.numbers.match_unread) \(.conclusion)"' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output "1 oldest job waited 1h06m with 5/6 slots busy (the slots matching its labels unread): demand is over the pool's capacity"
  # Negative control: read and matching nothing is not unread.
  rm "$FLEET_BENCH_DIR/findings.jsonl"
  eval_at 09:30
  run jq -r 'select(.scope == "pool:unity") | .conclusion' "$FLEET_BENCH_DIR/findings.jsonl"
  refute_output --partial unread
}

@test "findings: starved goes to the human once it has lasted the hour, and keeps its fact" {
  use_fixture
  eval_at 09:30; eval_at 10:30
  run jq -r 'select(.scope == "pool:unity") | "\(.decision_class) \(.fact)"' "$FLEET_BENCH_DIR/findings.jsonl"
  assert_line --index 0 "shepherd starved pool:unity @$(clock 09:30)"
  assert_line --index 1 "human starved pool:unity @$(clock 09:30)"
}

@test "findings: the human row sorts first, and the text view shows conclusion and cost" {
  use_fixture
  eval_at 09:30; eval_at 14:30
  BENCH_NOW=$(clock 14:30) run "$SUBJECT" findings
  assert_success
  assert_line --index 0 --partial human
  assert_output --partial 'jobs waiting'
  assert_output --partial 'merges behind in 2h'
}

@test "findings: each rule reads its threshold from kpi-thresholds" {
  use_fixture
  printf 'finding_pool_wait_s=9999999\nfinding_merge_ratio=0\nfinding_host_load_per_core=9999\n' > "$KPI_THRESHOLDS"
  run fired 17:00
  assert_output ''
  printf 'finding_host_load_per_core=0.01\n' > "$KPI_THRESHOLDS"
  rm -f "$FLEET_BENCH_DIR/findings.jsonl"
  run fired 17:00
  assert_output --partial 'host-overload hp-victus'
}

@test "findings: prometheus unreadable is one blind finding and no healthy read" {
  use_fixture
  export BENCH_PROM_TSV=/dev/null
  eval_at 17:00
  BENCH_NOW=$(clock 17:00) run "$SUBJECT" findings
  assert_output --partial 'blind'
  refute_output --partial 'none open'
  run open_at 17:00
  assert_line 'blind prom'
  refute_output --partial starved
  refute_output --partial host-overload
}

@test "findings: a missing series is blind by name and the other rules still run" {
  use_fixture
  grep -v '^cc:pool_slots' "$FX/prom.tsv" > "$SANDBOX/prom.tsv"
  export BENCH_PROM_TSV="$SANDBOX/prom.tsv"
  run fired 17:00
  assert_line 'blind prom:cc:pool_slots'
  assert_line 'host-overload mac-studio'
}

@test "findings: unreadable merges are blind and turn throughput-drop off for that project only" {
  use_fixture
  { cat "$FX/merges.tsv"; echo '!unity-core-playground'; } > "$SANDBOX/merges.tsv"
  export BENCH_MERGES_TSV="$SANDBOX/merges.tsv"
  run fired 15:00
  assert_line 'blind merges:unity-core-playground'
  refute_output --partial throughput-drop
  assert_line 'starved pool:unity'
}

@test "findings: an evaluation that fails leaves a row, because no rows is what healthy looks like" {
  use_fixture
  printf 'not json\n' > "$FLEET_BENCH_DIR/progress.jsonl"
  run fired 15:00
  assert_line 'blind findings'
  refute_line --partial starved
}

@test "findings: a store nobody has evaluated lately is not an all clear" {
  use_fixture
  BENCH_NOW=$(clock 15:00) run "$SUBJECT" findings
  assert_output --partial 'no evaluation since ever'
  eval_at 00:30 next
  BENCH_NOW=$(clock 00:40 next) run "$SUBJECT" findings
  assert_output 'findings: none open'
  BENCH_NOW=$(clock 02:00 next) run "$SUBJECT" findings
  assert_output --partial 'no evaluation since'
}

@test "findings: sample evaluates on both paths and a blind one still publishes WORKED" {
  row a lab/game-agent-1:1 0 4 > "$SNAP"
  run sample_at 0
  assert_success
  run jq -r .scope "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output prom
  run outcome
  assert_output --partial WORKED
  : > "$SNAP"
  run sample_at 600
  assert_success
  run jq -r .epoch "$FLEET_BENCH_DIR/findings.jsonl"
  assert_line "$((T0 + 600))"
}

@test "findings: a bad flag is a usage error" {
  run "$SUBJECT" findings --nope
  assert_failure 2
}

# --- the live readers, with a stubbed curl and a local remote standing in for the services

@test "findings: the live reader asks prometheus for the moment it is judging" {
  stub_prom 'echo "{\"status\":\"success\",\"data\":{\"result\":[{\"metric\":{\"__name__\":\"cc:host_load1\",\"host\":\"h\"},\"value\":[1,\"99\"]},{\"metric\":{\"__name__\":\"cc:host_cores\",\"host\":\"h\"},\"value\":[1,\"4\"]}]}}"'
  BENCH_NOW=$T0 run "$SUBJECT" findings --run
  assert_success
  run grep -c "time=$((T0 - 1200))" "$SANDBOX/curl.log"
  assert_output 2   # the finding metrics, and the repos waiting in each pool
  run grep -c "time=$T0\$" "$SANDBOX/curl.log"
  assert_output 2   # and for the newest sample alone: nothing more, the match rows come from hub ci
  BENCH_NOW=$T0 run "$SUBJECT" findings --json
  assert_output --partial '"host-overload"'
  refute_output --partial '"scope":"prom"'
}

@test "findings: a dead prometheus through the live reader is blind" {
  stub_prom 'exit 7'
  BENCH_NOW=$T0 "$SUBJECT" findings --run
  run jq -r .scope "$FLEET_BENCH_DIR/findings.jsonl"
  assert_output prom
}
