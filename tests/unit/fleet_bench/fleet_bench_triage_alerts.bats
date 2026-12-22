#!/usr/bin/env bats
# fleet-bench, fleet-triage alerts: each firing alert is a row and a red of its own, its level, tries and close.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.
# shard-seconds: 9 (estimated at 0.9 s a test, the rate the old fleet_bench_reports.bats measured; tests/shard.sh reads it until main's table lists this file)

load 'common'
bats_require_minimum_version 1.5.0

@test "triage: a tripped watch whose manifest names a system loads fix-red and that system's skills" {
  log_triage_setup
  export BENCH_SKILLS_DIR="$SANDBOX/skills"
  mkdir -p "$BENCH_SKILLS_DIR"/{fix-red,ci-cost,k8s-ops,ci-failures}
  printf -- '---\nname: fix-red\nmetadata:\n  system: [any]\n---\n' > "$BENCH_SKILLS_DIR/fix-red/SKILL.md"
  printf -- '---\nname: ci-cost\nmetadata:\n  system: [ci]\n---\nsystem: [telemetry]\n' > "$BENCH_SKILLS_DIR/ci-cost/SKILL.md"
  printf -- '---\nname: ci-failures\nmetadata:\n  system: [ci, tests]\n---\n' > "$BENCH_SKILLS_DIR/ci-failures/SKILL.md"
  printf -- '---\nname: k8s-ops\nmetadata:\n  system: [telemetry]\n---\n' > "$BENCH_SKILLS_DIR/k8s-ops/SKILL.md"
  route 'watch.: (gate|plain) tripped' agent ci-cost 'read the slowest run'
  watch gate TRIP -25200 high
  watch plain TRIP -25200 high
  printf 'system: [ci]\n' >> "$TRIAGE_WATCHES/gate.yaml"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  # the route's own skill is not repeated, a skill naming the id only past its frontmatter is not listed
  assert_line --regexp '^check\(watch\): gate tripped .*; fix with ci-cost: read the slowest run; system ci: load fix-red and ci-failures #high'
  # negative control: a watch with no system: names none
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_line --regexp '^check\(watch\): plain tripped .*; fix with ci-cost: read the slowest run #high'
  refute_line --regexp '^check\(watch\): plain .*system'
}

# alert_setup: the aggregate Alertmanager watch tripped, its evidence one alert a line
alert_setup() {
  log_triage_setup
  : > "$TRIAGE_ROUTES"; route '^check\(alert\): ([^ ]+ [^ ]+) firing' agent fix-red 'fix this alert' -
  route '^check\(watch\): alertmanager-fleet tripped' agent fix-red 'fallback' -
  watch alertmanager-fleet TRIP -25200 high
  # the probe's `page:` line (its trip's level, watch-companion-loop) is not an alert row, nor its
  # `since:` lines (each row's firing start, alert_trip)
  local t=$((T0 - 25200))
  printf 'TRIP exit 1 (want 0)\nConvergenceDrift deskslim-1\nConvergenceDrift razer-laptop\nHomelabCronJobFailed nas/bark-archive\nTraderRunFailed trader-web walkforward\nsince: %s ConvergenceDrift deskslim-1\nsince: %s ConvergenceDrift razer-laptop\nsince: %s HomelabCronJobFailed nas/bark-archive\nsince: %s TraderRunFailed trader-web walkforward\nsystems: ConvergenceDrift=deploy HomelabCronJobFailed=deploy,ci TraderRunFailed=Bad!\npage: urgent\nfleet=fix firing: ConvergenceDrift deskslim-1; x\n' "$t" "$t" "$t" "$t" \
    > "$TRIAGE_WATCH_STATE/alertmanager-fleet.out"
}

@test "triage: each firing alert is a row and a red item of its own, and the aggregate watch files none" {
  alert_setup
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line --regexp '^check\(alert\): ConvergenceDrift deskslim-1 firing since [0-9-]+, alertmanager-fleet tripped since .*#high \(agent\)$'
  assert_line --regexp '^check\(alert\): ConvergenceDrift razer-laptop firing since [0-9-]+, '
  assert_line --regexp '^check\(alert\): HomelabCronJobFailed nas/bark-archive firing since [0-9-]+, '
  assert_line --regexp '^check\(alert\): TraderRunFailed trader-web/walkforward firing since [0-9-]+, '
  refute_output --partial 'check(watch): alertmanager-fleet'
  # one cause, so one item, for each of the four alerts
  run bash -c "'$SUBJECT_TRIAGE' triage --causes | grep -c '^red alert cause:'"
  assert_output 4
  export TRIAGE_FIX_CAP=1   # an alert red is outside the daily cap, bounded by the alerts firing
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial '4 queued as red fixes'
}

# 2026-12-07: ConvergenceDrift took 23 items in 7 days, one a host a firing, most closing as it cleared.
@test "triage: an alert that came back after two closes on any host is one loop: one owner for its name, its other hosts nothing" {
  alert_setup
  local older old
  older=$(date -u -d "@$((T0 - 180000))" +%FT%TZ); old=$(date -u -d "@$((T0 - 90000))" +%FT%TZ)
  # item <slug> <queued> <host> [extra tags] [state]: a ConvergenceDrift item of that host, closed ok as it cleared
  item() { jq -cn --arg slug "$1" --arg q "$2" --arg t "check(alert): ConvergenceDrift $3 firing" --arg tags "red alert${4:+ $4}" --arg st "${5:-done}" \
    '{slug: $slug, title: $t, tags: $tags, state: $st, status: "ok", queued: $q, finished: (if $st == "done" then $q else null end)}' >> "$ITEMS"; }
  item ar-1 "$older" deskslim-1; item ar-2 "$old" razer-laptop
  run "$SUBJECT_TRIAGE" triage
  assert_success
  # both hosts came back after the family's two closes: one owner between them, on the escalation model
  run grep -c 'ConvergenceDrift' "$PLOG"
  assert_output 1
  grep -q -- '--model opus --tags red alert cause:[0-9a-f]* cause retry:ar-1,ar-2 --raw ' "$PLOG"
  # NEGATIVE CONTROL: the alerts with no earlier close get their own first item
  grep -q 'HomelabCronJobFailed' "$PLOG"
  grep -q 'TraderRunFailed' "$PLOG"
  # its brief, given an alert key, lists the family's closes, every host
  run "$SUBJECT_TRIAGE" triage --backs x $((T0 - 25200)) 'check(alert): ConvergenceDrift razer-laptop firing'
  assert_output "$(printf 'ar-1\t-\t%s\nar-2\t-\t%s' "$older" "$old")"
  # while that owner is open, no host of the family gets an item
  : > "$PLOG"; item ar-3 "$(date -u -d "@$((T0 - 3600))" +%FT%TZ)" deskslim-1 cause queued
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c 'ConvergenceDrift' "$PLOG"
  assert_output 0
  grep -q 'HomelabCronJobFailed' "$PLOG"
}

# 2026-12-18 (ar-10125): other cronjobs' closes made each new HomelabCronJobFailed a loop, spent behind an ask.
@test "triage: closes of an alert's other labels that are not firing now do not make its red a loop" {
  alert_setup
  local older old
  older=$(date -u -d "@$((T0 - 180000))" +%FT%TZ); old=$(date -u -d "@$((T0 - 90000))" +%FT%TZ)
  # item <slug> <queued> <label> [extra tags]: a HomelabCronJobFailed item of that cronjob, closed ok as it cleared
  item() { jq -cn --arg slug "$1" --arg q "$2" --arg t "check(alert): HomelabCronJobFailed $3 firing" --arg tags "red alert${4:+ $4}" \
    '{slug: $slug, title: $t, tags: $tags, state: "done", status: "ok", queued: $q, finished: $q}' >> "$ITEMS"; }
  # two other cronjobs closed and held, and the owner of their loop closed too
  item ar-1 "$older" nas/immich-scenery; item ar-2 "$old" nas/convergence-check; item ar-3 "$old" nas/immich-scenery cause
  run "$SUBJECT_TRIAGE" triage
  assert_success
  # bark-archive gets its own first item: not a loop, not spent
  run grep 'HomelabCronJobFailed' "$PLOG"
  assert_success
  refute_output --partial ' cause retry:'
  # NEGATIVE CONTROL: two closes of bark-archive itself are a loop, and it gets an owner of its own
  : > "$PLOG"; item ar-4 "$older" nas/bark-archive; item ar-5 "$old" nas/bark-archive
  run "$SUBJECT_TRIAGE" triage
  assert_success
  grep -q -- 'cause retry:ar-4,ar-5 --raw ' "$PLOG"
}

@test "triage: a loop whose first host cannot be queued gets its owner on the next host, not none" {
  alert_setup
  local older old
  older=$(date -u -d "@$((T0 - 180000))" +%FT%TZ); old=$(date -u -d "@$((T0 - 90000))" +%FT%TZ)
  for a in "ar-1 $older deskslim-1" "ar-2 $old razer-laptop"; do
    set -- $a
    jq -cn --arg slug "$1" --arg q "$2" --arg t "check(alert): ConvergenceDrift $3 firing" \
      '{slug: $slug, title: $t, tags: "red alert", state: "done", status: "ok", queued: $q, finished: $q}' >> "$ITEMS"
  done
  # deskslim-1's promote fails (its row gone), razer-laptop's goes through
  printf '#!/usr/bin/env bash\n[[ "$*" != *deskslim-1* ]] || { echo "row gone" >&2; exit 1; }\necho "$*" >> %q\n' "$PLOG" > "$SANDBOX/bin/promote-stub"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial 'could not queue check(alert): ConvergenceDrift deskslim-1'
  run grep -c 'ConvergenceDrift razer-laptop' "$PLOG"
  assert_output 1
  grep -q -- 'cause retry:ar-1,ar-2 --raw ' "$PLOG"
}

@test "triage: each alert's red loads its rule's system skills, else the watch's system" {
  alert_setup
  export BENCH_SKILLS_DIR="$SANDBOX/skills"
  mkdir -p "$BENCH_SKILLS_DIR"/{fix-red,k8s-ops,ci-failures,sentinel}
  printf -- '---\nname: fix-red\nmetadata:\n  system: [any]\n---\n' > "$BENCH_SKILLS_DIR/fix-red/SKILL.md"
  printf -- '---\nname: k8s-ops\nmetadata:\n  system: [deploy]\n---\n' > "$BENCH_SKILLS_DIR/k8s-ops/SKILL.md"
  printf -- '---\nname: ci-failures\nmetadata:\n  system: [ci]\n---\n' > "$BENCH_SKILLS_DIR/ci-failures/SKILL.md"
  printf -- '---\nname: sentinel\nmetadata:\n  system: [telemetry]\n---\n' > "$BENCH_SKILLS_DIR/sentinel/SKILL.md"
  printf 'system: telemetry\n' >> "$TRIAGE_WATCHES/alertmanager-fleet.yaml"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line --regexp '^check\(alert\): ConvergenceDrift deskslim-1 firing since [0-9-]+, .*; fix with fix-red: fix this alert; system deploy: load fix-red and k8s-ops #high'
  # a label naming two ids loads both systems' skills
  assert_line --regexp '^check\(alert\): HomelabCronJobFailed nas/bark-archive firing since [0-9-]+, .*; system ci deploy: load fix-red and ci-failures, k8s-ops #high'
  # an id that is not lowercase is dropped, so that alert falls back to the watch's own system
  assert_line --regexp '^check\(alert\): TraderRunFailed trader-web/walkforward firing since [0-9-]+, .*; system telemetry: load fix-red and sentinel #high'
  # negative control: no systems line and no watch system names none
  sed -i '/^systems: /d' "$TRIAGE_WATCH_STATE/alertmanager-fleet.out"; sed -i '/^system:/d' "$TRIAGE_WATCHES/alertmanager-fleet.yaml"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line --regexp '^check\(alert\): ConvergenceDrift deskslim-1 firing since [0-9-]+, '
  refute_line --regexp '^check\(alert\): .*system'
}

# 2026-11-30: ConvergenceDrift fired on five hosts at 05:05Z from a merge an hour old; its tries were
# counted over the 7-day window, so earlier firings' fixes spent it, and triage asked the human two hours in.
@test "triage: an alert's tries count from its firing's since line, so a fresh firing gets an owner, not an ask" {
  alert_setup
  local o="$TRIAGE_WATCH_STATE/alertmanager-fleet.out" cause before this
  printf 'TRIP exit 1 (want 0)\nConvergenceDrift deskslim-1\nsince: %s ConvergenceDrift deskslim-1\nfleet=fix firing: x\n' "$((T0 - 3600))" > "$o"
  cause=$("$SUBJECT_TRIAGE" triage --causes | awk -F'\t' '/ConvergenceDrift deskslim-1/ { sub(/.*cause:/, "", $1); print $1 }')
  [ -n "$cause" ]
  before=$(date -u -d "@$((T0 - 90000))" +%FT%TZ); this=$(date -u -d "@$((T0 - 1800))" +%FT%TZ)
  for s in ar-1 ar-2 ar-3; do
    jq -cn --arg t "red alert cause:$cause" --arg s "$s" --arg q "$before" \
      '{slug: $s, tags: $t, state: "done", status: "failed", queued: $q, pr: null, merged: null}' >> "$ITEMS"
  done
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial '1 queued as red fixes'
  refute_output --partial 'for the human'
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red alert cause:$cause --raw "
  # a try this firing is the retry's, not the earlier firings'
  : > "$PLOG"
  jq -cn --arg t "red alert cause:$cause" --arg q "$this" \
    '{slug: "ar-4", tags: $t, state: "done", status: "failed", queued: $q, pr: null, merged: null}' >> "$ITEMS"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red alert cause:$cause retry:ar-4 --raw "
  # NEGATIVE CONTROL: no since line, so no firing start: no item, and no ask that the earlier firings'
  # tries would have spent it into
  : > "$PLOG"; sed -i '/^since: /d' "$o"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial 'has no firing start in alertmanager-fleet'
  refute_output --partial 'queued as red fixes'
  refute_output --partial 'for the human'
  [ ! -s "$PLOG" ]
}

# 2026-12-22 (ar-10954): a job that runs every 10 days lost its failed fix from the 7 days read before the run that failed it.
@test "triage: an alert that fires on past the TRIAGE_FIX_DAYS window counts its older tries until a window past the last one's hold, and a new firing start does not end a fix's hold to its CronJob's run" {
  alert_setup
  local o="$TRIAGE_WATCH_STATE/alertmanager-fleet.out" cause
  at() { date -u -d "@$((T0 + $1))" +%FT%TZ; }
  fire() { printf 'TRIP exit 1 (want 0)\nHomelabCronJobFailed nas/rollover\nsince: %s HomelabCronJobFailed nas/rollover\n' "$((T0 + $1))" > "$o"; }
  # one fix, closed ok $1 from now, its CronJob's run at $2
  fix() {
    jq -cn --arg t "red alert cause:$cause" --arg q "$(at $(($1 - 600)))" --arg f "$(at "$1")" --arg p "$(at "$2")" \
      '{slug: "ar-1", tags: $t, state: "done", status: "ok", queued: $q, finished: $f, pr: "o/r#5", merged: "abc", proves_at: $p, proves_run: $p}' > "$ITEMS"
  }
  # the queue's own --since cut, which items-stub leaves out
  cat > "$SANDBOX/bin/items-stub" <<EOS
#!/usr/bin/env bash
echo "\$*" >> "$SANDBOX/items.log"
jq -c --arg d "\$2" 'select(.state != "done" or .finished[0:10] >= \$d)' "$ITEMS"
EOS
  fire -950400
  cause=$("$SUBJECT_TRIAGE" triage --causes | awk -F'\t' '/HomelabCronJobFailed/ { sub(/.*cause:/, "", $1); print $1 }')
  [ -n "$cause" ]
  # the run is past and the alert still fires: the next item is that fix's retry
  fix -864000 -7200
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red alert cause:$cause retry:ar-1 --raw "
  # a second alert firing past the window shares the one read, whichever comes first
  : > "$PLOG"; : > "$SANDBOX/items.log"
  printf 'HomelabCronJobFailed nas/mirror\nsince: %s HomelabCronJobFailed nas/mirror\n' "$((T0 - 700000))" >> "$o"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c '^--agent .*--tags red alert cause:' "$PLOG"
  assert_output 2
  run grep -cxF -- "--since $(date -d "@$((T0 - 35 * 86400))" +%F)" "$SANDBOX/items.log"
  assert_output 1
  run grep -cE -- "--since ($(date -d "@$((T0 - 950400))" +%F)|$(date -d "@$((T0 - 700000))" +%F))" "$SANDBOX/items.log"
  assert_output 0
  # a window past that run its tries have aged out: a fresh first item, never a red with nothing queued or asked
  : > "$PLOG"; fire -950400; fix -864000 -700000
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red alert cause:$cause --raw "
  # an Alertmanager restart two days after the close gives the alert a new start: the fix is still held to its job's run
  : > "$PLOG"; fire -7200; fix -180000 432000
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial 'has a fix its probe cannot read yet: no row'
  [ ! -s "$PLOG" ]
}

@test "triage: an alert row files at the trip's level, not the watch's fixed severity" {
  alert_setup
  printf 'normal' > "$TRIAGE_WATCH_STATE/alertmanager-fleet.level"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line --regexp '^check\(alert\): ConvergenceDrift deskslim-1 firing since [0-9-]+, .*#normal \(agent\)$'
  refute_output --partial '#high'
  # negative control: a level word outside the four is no level, so the manifest's high stands
  printf 'bogus' > "$TRIAGE_WATCH_STATE/alertmanager-fleet.level"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_line --regexp '^check\(alert\): ConvergenceDrift deskslim-1 firing since [0-9-]+, .*#high \(agent\)$'
}

@test "triage: a trip's level sets the row's priority, not its patience, which stays the manifest's severity" {
  log_triage_setup
  # 20 minutes in: past the 15m a high watch waits, short of the 30m a normal one does
  watch paged TRIP -1200 high
  printf 'low' > "$TRIAGE_WATCH_STATE/paged.level"
  watch quiet TRIP -1200 normal
  printf 'high' > "$TRIAGE_WATCH_STATE/quiet.level"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line --regexp '^check\(watch\): paged tripped since .*#low'
  refute_output --partial 'check(watch): quiet'
}

@test "triage: a cleared alert's row closes while the others stay" {
  alert_setup
  board_row ' ' 'check(alert): NodeDown windows-media-ci firing, x #high'
  board_row ' ' 'check(alert): ConvergenceDrift razer-laptop firing, x #high'
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_output --partial 'retire: check(alert): nodedown windows-media-ci firing'
  refute_output --partial 'retire: check(alert): convergencedrift razer-laptop'
  assert_line --regexp '^check\(alert\): ConvergenceDrift deskslim-1 firing since [0-9-]+, '
}

@test "triage: evidence that lists no alert leaves the aggregate watch's own row" {
  alert_setup
  printf 'TRIP exit 1 (want 0)\nalertmanager.example unreachable\n' > "$TRIAGE_WATCH_STATE/alertmanager-fleet.out"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line --regexp '^check\(watch\): alertmanager-fleet tripped since '
  refute_output --partial 'check(alert)'
}

@test "triage: an open alert row stays when the alert watch is unreadable (ERROR or paused), and closes when it is OK" {
  alert_setup
  board_row ' ' 'check(alert): NodeDown windows-media-ci firing, x #high'
  printf 'ERROR exit 2\nalertmanager.example unreachable\n' > "$TRIAGE_WATCH_STATE/alertmanager-fleet.out"
  echo ERROR > "$TRIAGE_WATCH_STATE/alertmanager-fleet.state"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'retire: check(alert)'
  # a paused watch reads nothing either
  echo TRIP > "$TRIAGE_WATCH_STATE/alertmanager-fleet.state"; : > "$TRIAGE_WATCHES/alertmanager-fleet.yaml.paused"
  run "$SUBJECT_TRIAGE" triage --dry-run
  refute_output --partial 'retire: check(alert)'
  # OK says nothing fires: the row closes
  rm "$TRIAGE_WATCHES/alertmanager-fleet.yaml.paused"; echo OK > "$TRIAGE_WATCH_STATE/alertmanager-fleet.state"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_output --partial 'retire: check(alert): nodedown windows-media-ci firing'
}

@test "triage --coverage: the alert watch needs a check(alert) line as well as its watch line" {
  coverage_setup
  printf 'name: alertmanager-fleet\n' > "$TRIAGE_WATCHES/alertmanager-fleet.yaml"
  route '^check\(watch\): alertmanager-fleet tripped' agent fix-red 'fallback' -
  run "$SUBJECT_TRIAGE" triage --coverage
  assert_failure
  assert_output 'alert alertmanager-fleet'
  route '^check\(alert\): ([^ ]+ [^ ]+) firing' agent fix-red 'fix this alert' -
  run "$SUBJECT_TRIAGE" triage --coverage
  assert_success
}
