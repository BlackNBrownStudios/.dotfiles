#!/usr/bin/env bats
# fleet-bench, fleet-triage alerts: each alert name that fires is one row and one red, each label a cause of its own; its level, tries and close.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.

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
  # these tests count readings; the clear hold has its own test
  export TRIAGE_CLEAR_HOLD=0
  : > "$TRIAGE_ROUTES"; route '^check\(alert\): ([^ ]+ [^ ]+) firing' agent fix-red 'fix this alert' -
  route '^check\(watch\): alertmanager-fleet tripped' agent fix-red 'fallback' -
  watch alertmanager-fleet TRIP -25200 high
  # the probe's `page:` line (its trip's level, watch-companion-loop) is not an alert row, nor its
  # `since:` lines (each row's firing start, live::alert_trip)
  local t=$((T0 - 25200))
  printf 'TRIP exit 1 (want 0)\nConvergenceDrift deskslim-1\nConvergenceDrift razer-laptop\nHomelabCronJobFailed nas/bark-archive\nTraderRunFailed trader-web walkforward\nsince: %s ConvergenceDrift deskslim-1\nsince: %s ConvergenceDrift razer-laptop\nsince: %s HomelabCronJobFailed nas/bark-archive\nsince: %s TraderRunFailed trader-web walkforward\nsystems: ConvergenceDrift=deploy HomelabCronJobFailed=deploy,ci TraderRunFailed=Bad!\npage: urgent\nfleet=fix firing: ConvergenceDrift deskslim-1; x\n' "$t" "$t" "$t" "$t" \
    > "$TRIAGE_WATCH_STATE/alertmanager-fleet.out"
}

# alert_list <name id>...: the alert watch's evidence lists these alerts, or reads OK when given none
alert_list() {
  if [ $# = 0 ]; then echo OK | tee "$TRIAGE_WATCH_STATE/alertmanager-fleet.state" > "$TRIAGE_WATCH_STATE/alertmanager-fleet.out"; return; fi
  echo TRIP > "$TRIAGE_WATCH_STATE/alertmanager-fleet.state"
  { echo 'TRIP exit 1 (want 0)'; printf '%s\n' "$@"; echo "fleet=fix firing: $1; x"; } > "$TRIAGE_WATCH_STATE/alertmanager-fleet.out"
}

# alert_pass <minutes after T0> [<triage arg>]: one triage pass then
alert_pass() {
  BENCH_NOW=$((T0 + $1 * 60)) run "$SUBJECT_TRIAGE" triage ${2:+"$2"}
  assert_success
}

# alert_seen <key>...: two passes read the watch before T0, and the last, 15 minutes before it, listed these alerts
alert_seen() {
  local k; { printf '%s\tpass\n' "$((T0 - 1800))"; for k in pass "$@"; do printf '%s\t%s\n' "$((T0 - 900))" "$k"; done; } > "$TRIAGE_ALERT_SEEN_FILE"
}

# alert_rows <n> <text>: n open rows on the board name it
alert_rows() { assert_equal "$(grep -c -- "$2" "$BOARD")" "$1"; }

@test "triage: each alert name that fires is one row and one red item, and the aggregate watch files none" {
  alert_setup
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_line --regexp '^check\(alert\): ConvergenceDrift deskslim-1 firing since [0-9-]+, alertmanager-fleet tripped since .*#high \(agent\)$'
  # its second host is a symptom of that row
  assert_line --regexp '^  symptom: check\(alert\): ConvergenceDrift razer-laptop firing since [0-9-]+, '
  assert_line --regexp '^check\(alert\): HomelabCronJobFailed nas/bark-archive firing since [0-9-]+, '
  assert_line --regexp '^check\(alert\): TraderRunFailed trader-web/walkforward firing since [0-9-]+, '
  refute_output --partial 'check(watch): alertmanager-fleet'
  # a cause for each of the four alerts, and an item for each of the three names
  run bash -c "'$SUBJECT_TRIAGE' triage --causes | grep -c '^red alert cause:'"
  assert_output 4
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial '3 queued as red fixes'
}

# 2026-12-07: ConvergenceDrift took 23 items in 7 days, one a host a firing, most closing as it cleared.
@test "triage: a pod alert on many pods of one workload and node files one row, from the probe's own evidence (ar-13352)" {
  alert_setup
  local am="$SANDBOX/am"; mkdir -p "$am"
  printf '#!/usr/bin/env bash\ncase "${!#}" in *Watchdog*) echo %s ;; *silenced=true*) echo "[]" ;; *) cat "%s/fleet.json" ;; esac\n' \
    "'[{\"labels\":{\"alertname\":\"Watchdog\"}}]'" "$am" > "$am/curl"
  chmod +x "$am/curl"
  jq -n '[("sp2xq-t4k9w", "wwb22-7hn5c", "mx2mv-dx8l5") | {labels: {alertname: "ArcRunnerPodPendingOnNode", severity: "warning",
      fleet: "fix", node: "msi-b550", pod: "forgejo-runner-\(.)"}}]' > "$am/fleet.json"
  { echo 'TRIP exit 1 (want 0)'
    PATH="$am:$PATH" SENTINEL_STATE="$am/none" "$BATS_TEST_DIRNAME/../../../.local/bin/alertmanager-fleet" --url https://am.example || [ $? = 1 ]
  } > "$TRIAGE_WATCH_STATE/alertmanager-fleet.out"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  assert_equal "$(grep '^check(alert): ' <<< "$output" | sed 's/ firing since .*//')" "check(alert): ArcRunnerPodPendingOnNode forgejo-runner/msi-b550"
}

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
  grep -q -- '--model opus --tags red alert cause:[0-9a-f]* cause:[0-9a-f]* cause retry:ar-1,ar-2 --raw ' "$PLOG"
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

@test "triage: a loop whose promote fails is said, and its one owner is queued on the next pass" {
  alert_setup
  local older old ok="$SANDBOX/promote-ok"
  older=$(date -u -d "@$((T0 - 180000))" +%FT%TZ); old=$(date -u -d "@$((T0 - 90000))" +%FT%TZ)
  for a in "ar-1 $older deskslim-1" "ar-2 $old razer-laptop"; do
    set -- $a
    jq -cn --arg slug "$1" --arg q "$2" --arg t "check(alert): ConvergenceDrift $3 firing" \
      '{slug: $slug, title: $t, tags: "red alert", state: "done", status: "ok", queued: $q, finished: $q}' >> "$ITEMS"
  done
  cp "$SANDBOX/bin/promote-stub" "$ok"
  printf '#!/usr/bin/env bash\n[[ "$*" != *ConvergenceDrift* ]] || { echo "row gone" >&2; exit 1; }\necho "$*" >> %q\n' "$PLOG" > "$SANDBOX/bin/promote-stub"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial 'could not queue check(alert): ConvergenceDrift deskslim-1'
  run grep -c 'ConvergenceDrift' "$PLOG"
  assert_output 0
  cp "$ok" "$SANDBOX/bin/promote-stub"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -c 'ConvergenceDrift' "$PLOG"
  assert_output 1
  grep -q -- ' cause retry:ar-1,ar-2 --raw ' "$PLOG"
}

# 2026-12-31: TraderWatchBotBlind fired on 16 bots and opened 16 sessions for one cause already fixed (ar-13569).
@test "triage: one alert firing on 16 labels files one row and one item with each label's cause, and a label that starts later joins both" {
  alert_setup
  local id
  # blind <n>: the alert fires on bots 1 to n
  blind() {
    local b; echo 'TRIP exit 1 (want 0)'
    for b in $(seq "$1"); do printf 'TraderWatchBotBlind bot-%s\nsince: %s TraderWatchBotBlind bot-%s\n' "$b" "$((T0 - 7200))" "$b"; done
  }
  blind 16 > "$TRIAGE_WATCH_STATE/alertmanager-fleet.out"
  run bash -c "'$SUBJECT_TRIAGE' triage --causes | grep -c '^red alert cause:'"
  assert_output 16
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial '1 queued as red fixes'
  alert_rows 1 TraderWatchBotBlind
  assert_equal "$(wc -l < "$PLOG")" 1
  assert_equal "$(sed 's/ --raw .*//' "$PLOG" | grep -o ' cause:[0-9a-f]*' | sort -u | wc -l)" 16
  # the item is in hand when a 17th bot goes blind: the open row takes its symptom and nothing is queued
  id=$(grep TraderWatchBotBlind "$BOARD" | sed -E 's/.*<!-- id:([^ ]+) .*/\1/')
  sed -i '/TraderWatchBotBlind/s/- \[ \]/- [\/]/' "$BOARD"
  jq -cn --arg s "$id" --arg q "$(date -u -d "@$((T0 - 600))" +%FT%TZ)" \
    '{slug: $s, title: "check(alert): TraderWatchBotBlind bot-1 firing", tags: "red alert", state: "running", row: "agent-runtime:\($s)", queued: $q}' >> "$ITEMS"
  : > "$PLOG"; : > "$NLOG"; blind 17 > "$TRIAGE_WATCH_STATE/alertmanager-fleet.out"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  alert_rows 1 TraderWatchBotBlind
  [ ! -s "$PLOG" ]
  grep -q -- "edit $id .*--detail check(alert): TraderWatchBotBlind bot-17 firing" "$NLOG"
}

@test "triage: a fix still proving on one label of an alert does not hold its other labels" {
  alert_setup
  local proving other
  printf 'TRIP exit 1 (want 0)\nHomelabCronJobFailed nas/rollover\nHomelabCronJobFailed nas/mirror\nsince: %s HomelabCronJobFailed nas/rollover\nsince: %s HomelabCronJobFailed nas/mirror\n' \
    "$((T0 - 7200))" "$((T0 - 7200))" > "$TRIAGE_WATCH_STATE/alertmanager-fleet.out"
  cause() { "$SUBJECT_TRIAGE" triage --causes | awk -F'\t' -v l="$1" 'index($0, l) { sub(/.*cause:/, "", $1); print $1 }'; }
  at() { date -u -d "@$((T0 + $1))" +%FT%TZ; }
  proving=$(cause nas/rollover); other=$(cause nas/mirror)
  [ -n "$proving" ] && [ -n "$other" ] && [ "$proving" != "$other" ]
  jq -cn --arg t "red alert cause:$proving" --arg q "$(at -4200)" --arg f "$(at -3600)" --arg p "$(at 86400)" \
    '{slug: "ar-1", tags: $t, state: "done", status: "ok", queued: $q, finished: $f, pr: "o/r#5", merged: "abc", proves_at: $p, proves_run: $p}' > "$ITEMS"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run cat "$PLOG"
  assert_output --regexp "^--agent --project agent-runtime --tags red alert cause:$other --raw .*nas/mirror"
  assert_equal "${#lines[@]}" 1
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
  # a second label firing past the window shares the one read, whichever comes first, and the one item
  : > "$PLOG"; : > "$SANDBOX/items.log"
  printf 'HomelabCronJobFailed nas/mirror\nsince: %s HomelabCronJobFailed nas/mirror\n' "$((T0 - 700000))" >> "$o"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  run grep -cE '^--agent .*--tags red alert cause:[0-9a-f]+ cause:[0-9a-f]+ retry:ar-1 --raw ' "$PLOG"
  assert_output 1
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

# ar-11998: triage cut a key to 60 characters in its log lines, so a longer alert's lost "firing", fleet-bench's log
# reader no longer took it for a key, and the "Failed" in HomelabCronJobFailed filed a fix(logs) red about the red.
@test "triage: a red's key longer than 60 characters is said whole in each line that names it" {
  alert_setup
  local o="$TRIAGE_WATCH_STATE/alertmanager-fleet.out" cause key='check(alert): HomelabCronJobFailed nas/trader-kalshi-demo-drill firing'
  [ "${#key}" -gt 60 ]
  printf 'TRIP exit 1 (want 0)\nHomelabCronJobFailed nas/trader-kalshi-demo-drill\nsince: %s HomelabCronJobFailed nas/trader-kalshi-demo-drill\n' "$((T0 - 7200))" > "$o"
  cause=$("$SUBJECT_TRIAGE" triage --causes | awk -F'\t' '/trader-kalshi/ { sub(/.*cause:/, "", $1); print $1 }')
  [ -n "$cause" ]
  # a fix merged and proving at the job's next run
  at() { date -u -d "@$((T0 + $1))" +%FT%TZ; }
  jq -cn --arg t "red alert cause:$cause" --arg q "$(at -4200)" --arg f "$(at -3600)" --arg p "$(at 86400)" \
    '{slug: "ar-1", tags: $t, state: "done", status: "ok", queued: $q, finished: $f, pr: "o/r#5", merged: "abc", proves_at: $p, proves_run: $p}' > "$ITEMS"
  run "$SUBJECT_TRIAGE" triage
  assert_success
  assert_output --partial "triage: $cause ($key) has a fix its probe cannot read yet: no row"
  # no fix, and the board holds the row back: the pass says the whole key has no row
  : > "$ITEMS"
  printf '#!/usr/bin/env bash\nif [ "$5" = add ] && [[ "$6" == *"trader-kalshi"* ]]; then echo "inboxed earlier: #from/fleet-bench $6"; exit 4; fi\nexec notes "$@"\n' > "$SANDBOX/bin/notes-held"
  chmod +x "$SANDBOX/bin/notes-held"
  BENCH_NOTES_CMD=notes-held run "$SUBJECT_TRIAGE" triage
  assert_output --partial "triage: $key has no open board row, so no red item yet"
  # notes' own reply names the row, so it is said whole too: here the key ends past its 100th character
  assert_output --partial "held, notes says 'inboxed earlier: #from/fleet-bench $key"
}

@test "triage: a cleared alert's row closes while the others stay" {
  alert_setup
  board_row ' ' 'check(alert): NodeDown windows-media-ci firing, x #high'
  board_row ' ' 'check(alert): ConvergenceDrift razer-laptop firing, x #high'
  alert_seen 'check(alert): nodedown windows-media-ci firing'
  # just gone: it may be its series that went, so the row waits for the third reading without it
  alert_pass 0
  alert_pass 15
  alert_rows 1 'NodeDown windows-media-ci'
  alert_pass 30 --dry-run
  assert_output --partial 'retire: check(alert): nodedown windows-media-ci firing'
  refute_output --partial 'retire: check(alert): convergencedrift razer-laptop'
  assert_line --regexp '^check\(alert\): ConvergenceDrift deskslim-1 firing since [0-9-]+, '
  alert_pass 30
  alert_rows 0 'NodeDown windows-media-ci'
  alert_rows 1 'ConvergenceDrift razer-laptop'
}

# ar-13569: a cleared alert's item still opened a session, which found nothing to fix.
@test "triage: a cleared alert's started row closes with its item dropped when no run started it, and stays otherwise" {
  local key='check(alert): nodedown windows-media-ci firing'
  # cleared <item state> [DROP_RC]: the alert's row is started on an item in that state, and it clears for three readings
  cleared() {
    alert_setup; rm -f "$DROPLOG" "$BOARD"
    board_row / 'check(alert): NodeDown windows-media-ci firing, x #high <!-- id:ar-7001 -->'
    jq -cn --arg st "$1" --arg q "$(date -u -d "@$((T0 - 3600))" +%FT%TZ)" \
      '{slug: "ar-7001", title: "check(alert): NodeDown windows-media-ci firing", tags: "red alert", state: $st, row: "agent-runtime:ar-7001", queued: $q}' > "$ITEMS"
    alert_seen "$key"
    export DROP_RC=${2:-0}
    alert_pass 0; alert_pass 15
    alert_rows 1 'NodeDown windows-media-ci'; [ ! -e "$DROPLOG" ]
    alert_pass 30
  }
  cleared queued
  alert_rows 0 'NodeDown windows-media-ci'
  assert_equal "$(cat "$DROPLOG")" "ar-7001 --as moot --if queued --why $key cleared before the item started"
  # a run has it: its session closes it
  cleared running
  alert_rows 1 'NodeDown windows-media-ci'
  [ ! -e "$DROPLOG" ]
  # a run started it between the read and the drop, so the queue refused: the row stays with its item
  cleared queued 3
  assert_output --partial "retire: $key stays open: its item ar-7001"
  alert_rows 1 'NodeDown windows-media-ci'
}

@test "triage: an alert row stays while HomeMetricsMissing fires, and settles from its end (ar-11297)" {
  alert_setup
  board_row ' ' 'check(alert): ForgejoJobQueuedTooLong lint firing, x #high'
  alert_seen 'check(alert): forgejojobqueuedtoolong lint firing'
  # the series are gone and the alert built on them with them, minutes before the alert that says so
  alert_list 'ConvergenceDrift deskslim-1'
  alert_pass 0
  alert_list 'HomeMetricsMissing home-k3s' 'ConvergenceDrift deskslim-1'
  for m in 15 30 45 60; do alert_pass "$m"; alert_rows 1 'ForgejoJobQueuedTooLong lint'; done
  # it clears before the alerts it hid are back: their absence still says nothing
  alert_list
  alert_pass 75
  alert_rows 1 'ForgejoJobQueuedTooLong lint'
  alert_rows 1 'HomeMetricsMissing home-k3s'
  # the alert is back, so its row was never closed; its later clear starts the wait anew
  alert_list 'ForgejoJobQueuedTooLong lint'
  alert_pass 90
  alert_list
  # three clear readings, but under TRIAGE_ALERT_BLIND_HOLD (90m) after the last blind one at 60
  for m in 105 120 135; do alert_pass "$m"; alert_rows 1 'ForgejoJobQueuedTooLong lint'; done
  alert_pass 150
  alert_rows 0 'ForgejoJobQueuedTooLong lint'
  # negative control: with no alert named blind, a row is closed while HomeMetricsMissing fires
  board_row ' ' 'check(alert): ForgejoJobQueuedTooLong build firing, x #high <!-- id:ar-901 -->'
  alert_list 'HomeMetricsMissing home-k3s'
  alert_pass 165
  alert_rows 1 'ForgejoJobQueuedTooLong build'
  alert_seen; export TRIAGE_ALERT_BLIND=NoSuchAlert
  alert_pass 0
  alert_rows 0 'ForgejoJobQueuedTooLong build'
}

@test "triage: an alert row stays while a silenced HomeMetricsMissing is on, with the watch OK and no red filed (ar-11354)" {
  alert_setup
  board_row ' ' 'check(alert): ForgejoJobQueuedTooLong lint firing, x #high'
  alert_seen 'check(alert): forgejojobqueuedtoolong lint firing'
  # the probe reads OK (a silenced alert never trips it) and leaves the silenced name beside the state
  alert_list
  printf 'HomeMetricsMissing\n' > "$TRIAGE_WATCH_STATE/alertmanager-fleet.silenced"
  for m in 0 15 30; do alert_pass "$m"; alert_rows 1 'ForgejoJobQueuedTooLong lint'; done
  alert_rows 0 'HomeMetricsMissing'
  assert_equal "$(cat "$TRIAGE_WATCH_STATE/alertmanager-fleet.state")" OK
  # the silence ends: the last blind reading (30) holds the row for TRIAGE_ALERT_BLIND_HOLD (90m), then it closes
  rm "$TRIAGE_WATCH_STATE/alertmanager-fleet.silenced"
  for m in 45 60 75 90 105; do alert_pass "$m"; alert_rows 1 'ForgejoJobQueuedTooLong lint'; done
  alert_pass 125
  alert_rows 0 'ForgejoJobQueuedTooLong lint'
}

@test "triage: a cause group's row led by a cleared unit stays while its alert member's series are gone (ar-11297)" {
  alert_setup
  board_row ' ' 'fix(unit): agentctl@gc.service failed: exit-code <!-- id:ar-7001 -->'
  printf '{"rows":[{"id":"ar-7001","details":["check(alert): ForgejoJobQueuedTooLong lint firing"]}]}\n' > "$BOARD.feed"
  alert_seen
  alert_list 'HomeMetricsMissing home-k3s'
  alert_pass 0 --dry-run
  refute_output --partial 'retire: fix(unit): agentctl@gc'
  # negative control: a watch that reads OK a third time says the member cleared, so the row closes
  alert_list
  alert_pass 0 --dry-run
  assert_output --partial 'retire: fix(unit): agentctl@gc'
}

@test "triage: a dry run records no alert reading, and passes in a burst keep the cleared alert's row (the count is settle.rs's tests)" {
  alert_setup
  board_row ' ' 'check(alert): NodeDown windows-media-ci firing, x #high'
  alert_pass 0 --dry-run
  [ ! -e "$TRIAGE_ALERT_SEEN_FILE" ]
  # passes minutes apart may read the same evidence: one reading
  alert_pass 0; alert_pass 5; alert_pass 10
  alert_rows 1 'NodeDown windows-media-ci'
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
  # one more reading without its alert closes it, were the watch read
  alert_seen
  printf 'ERROR exit 2\nalertmanager.example unreachable\n' > "$TRIAGE_WATCH_STATE/alertmanager-fleet.out"
  echo ERROR > "$TRIAGE_WATCH_STATE/alertmanager-fleet.state"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_success
  refute_output --partial 'retire: check(alert)'
  # a paused watch reads nothing either
  echo TRIP > "$TRIAGE_WATCH_STATE/alertmanager-fleet.state"; : > "$TRIAGE_WATCHES/alertmanager-fleet.yaml.paused"
  run "$SUBJECT_TRIAGE" triage --dry-run
  refute_output --partial 'retire: check(alert)'
  rm "$TRIAGE_WATCHES/alertmanager-fleet.yaml.paused"; echo OK > "$TRIAGE_WATCH_STATE/alertmanager-fleet.state"
  # an OK held over a probe that could not read, or left by a loop that stopped polling, is old evidence
  printf '%s' "$T0" > "$TRIAGE_WATCH_STATE/alertmanager-fleet.unknown"
  run "$SUBJECT_TRIAGE" triage --dry-run
  refute_output --partial 'retire: check(alert)'
  rm "$TRIAGE_WATCH_STATE/alertmanager-fleet.unknown"; printf '%s' $((T0 - 30 * 86400)) > "$TRIAGE_WATCH_STATE/alertmanager-fleet.lastrun"
  run "$SUBJECT_TRIAGE" triage --dry-run
  refute_output --partial 'retire: check(alert)'
  # a fresh OK says nothing fires: the row closes
  printf '%s' "$T0" > "$TRIAGE_WATCH_STATE/alertmanager-fleet.lastrun"
  run "$SUBJECT_TRIAGE" triage --dry-run
  assert_output --partial 'retire: check(alert): nodedown windows-media-ci firing'
}

@test "triage --coverage: the alert watch needs a check(alert) line as well as its watch line" {
  coverage_setup
  printf 'name: alertmanager-fleet\nseverity: high\n' > "$TRIAGE_WATCHES/alertmanager-fleet.yaml"
  route '^check\(watch\): alertmanager-fleet tripped' agent fix-red 'fallback' -
  run "$SUBJECT_TRIAGE" triage --coverage
  assert_failure
  assert_output 'alert alertmanager-fleet'
  route '^check\(alert\): ([^ ]+ [^ ]+) firing' agent fix-red 'fix this alert' -
  run "$SUBJECT_TRIAGE" triage --coverage
  assert_success
}

@test "triage: a cleared alert's row stays on clear readings under TRIAGE_CLEAR_HOLD and closes past it (ar-11671)" {
  alert_setup
  export TRIAGE_CLEAR_HOLD=3600
  board_row ' ' 'check(alert): NodeDown windows-media-ci firing, x #high'
  alert_list 'NodeDown windows-media-ci'
  alert_pass 0
  alert_list
  # three clear readings, under the hour since the alert was last listed
  for m in 15 30 45 60; do alert_pass "$m"; alert_rows 1 'NodeDown windows-media-ci'; done
  # clear since the reading at 15, past the hold at 75: it closes
  alert_pass 75
  alert_rows 0 'NodeDown windows-media-ci'
}
