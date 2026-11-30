#!/usr/bin/env bats
# fleet-dispatch, what holds a pass: starved pools, headroom, the load pace, the conf and the tier3 gate.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in main.bash beside it.
# shard-seconds: 51 (estimated at 1.6 s a test, the rate its sibling files measured; tests/shard.sh reads it until main's table lists this file)

load 'main'

@test "run starts nothing when no account has room under its weekly pace" {
  game_ready
  acct main:pace
  refuses 'no account has room; main is the closest, 1 point over its weekly pace'
}

@test "dispatch reads room --json: no slack override, no prose parse, and starved asks once for both its reads" {
  run grep -nE 'CLAUDE_ACCT_PACE_SLACK_PCT|claude-acct room($|[^ ]| [^-])|#claude-acct: ' "$REPO_ROOT/.local/src/fleet-dispatch/fleet-dispatch" "$REPO_ROOT"/.local/src/fleet-dispatch/lib/*.sh
  assert_failure
  queued_item old high "$(date -u -d '-3 hours' +%Y-%m-%dT%H:%M:%SZ)"
  acct main:pace
  run cmd_starved
  assert_failure
  assert_equal "$(cat "$NOTES_FIXTURE/room.n")" 1
}

@test "starved names a board row gated on a cancelled ask, which no answer can release" {
  project game beta "$SANDBOX/repos/game"
  mkdir -p "$HOME/.agent/asks/game"
  printf 'id: dead1\nstatus: cancelled\nquestion: q?\n' > "$HOME/.agent/asks/game/dead1.md"
  printf 'id: live1\nstatus: pending\nquestion: q?\n' > "$HOME/.agent/asks/game/live1.md"
  # The queue holds no gated item (agent-queue add files it on its row), so a dead gate is a row's.
  row game agent gm-8 "- [ ] feat(game): kalshi p8 $T #ask/dead1 <!-- id:gm-8 -->"
  row game agent gm-9 "- [ ] feat(game): waits on the human $T #ask/live1 <!-- id:gm-9 -->"
  # A machine held by load still names the dead gate and fails.
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  run cmd_starved
  assert_failure
  assert_output --partial 'board rows gated on what can never clear:'
  assert_output --partial 'gm-8 (game, #ask/dead1: '
  refute_output --partial 'gm-9'
}

@test "starved names a board row gated #after a row that does not exist, and not one gated on an open row (ar-4017)" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] feat(game): the base $T <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] feat(game): waits on the base $T #after/gm-1 <!-- id:gm-2 -->"
  row game agent gm-3 "- [ ] feat(game): waits on a row nobody filed $T #after/gm-404 <!-- id:gm-3 -->"
  row game agent gm-5 "- [x] feat(game): a row that was dropped $T <!-- id:gm-5 dropped: stale -->"
  row game agent gm-4 "- [ ] feat(game): waits on a dropped row $T #after/gm-5 <!-- id:gm-4 -->"
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  run cmd_starved
  assert_failure
  assert_output --partial 'board rows gated on what can never clear:'
  assert_output --partial 'gm-3 (game, #after/gm-404: after gm-404: no board row has that id)'
  assert_output --partial 'gm-4 (game, #after/gm-5: after gm-5: that row was dropped'
  refute_output --partial 'gm-2 ('
}

@test "starved ends its evidence on the dead gate it trips on, after a dry trainee pool's line and the held-by-load line (ar-5747)" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-3 "- [ ] feat(game): waits on a mistyped ask gate $T #after/ask-Zz9 <!-- id:gm-3 -->"
  mkdir -p "$(dirname "$TRAINEE_DRY")"
  printf 'gotrain\t%s\n' "$(( $(date +%s) - DISPATCH_STARVED_MIN * 60 - 60 ))" > "$TRAINEE_DRY"
  # Held by load, the pass prints its held line too; triage files a red under the evidence's last
  # line (watch_red_lines), so that line is the dead row, not the held or the dry line.
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  run cmd_starved
  assert_failure
  assert_output --partial 'trainee pool dry since '
  assert_equal "${lines[-1]}" '  gm-3 (game, #after/ask-Zz9: after ask-Zz9: no board row has that id)'
  # Negative control: with the gate gone, the dry pool alone trips nothing.
  notes ptask game --agent tag --remove after/ask-Zz9 gm-3
  run cmd_starved
  assert_success
  refute_output --partial 'can never clear'
}

@test "run starts nothing when account usage cannot be read" {
  game_ready
  stub claude-acct 'exit 2'
  refuses 'account usage unreadable'
}

@test "the cleanup floor's fill reads and judges only cleanup rows of the cleanup projects; a plain fill judges them all" {
  export DISPATCH_CLEANUP_PROJECTS=game DISPATCH_PROFILES=bnb
  project game beta "$SANDBOX/repos/game"
  project app beta "$SANDBOX/repos/app"
  row game human 'new map' "- [ ] feat(game): a new map $T"
  row game human 'crash' "- [ ] fix(game): crash on load $T"
  row app human 'app crash' "- [ ] fix(app): crash on open $T"
  stub judge-stub 'printf "%s\n" "$@" > "$NOTES_FIXTURE/judge.prompt"; echo "{\"verdicts\":[]}"'
  DRY=0 JUDGE_RC='' fill_day 2 cleanup || true
  run cat "$NOTES_FIXTURE/judge.prompt"
  assert_output --partial '"key":"crash"'
  refute_output --partial '"key":"new map"'
  refute_output --partial '"key":"app crash"'
  # negative control: without the floor, the same fill judges every row
  rm -f "$NOTES_FIXTURE/judge.prompt"
  DRY=0 JUDGE_RC='' fill_day 2 || true
  run cat "$NOTES_FIXTURE/judge.prompt"
  assert_output --partial '"key":"new map"'
  assert_output --partial '"key":"app crash"'
}

@test "a starved pool that names no repos holds every item" {
  game_ready
  findings "$(finding starved pool:unity)"
  refuses 'finding firing: fix crash on load (starved pool:unity), every board row it holds waits'
  [ -z "$(agent-queue list --json 2>/dev/null)" ] || fail "a row the finding holds was queued"
  assert_equal "$(outcome)" BLOCKED
}

@test "headroom counts what could start now against each limit" {
  two_items
  export DISPATCH_PER_PASS=1 DISPATCH_TARGET_AWAY=6 DISPATCH_STARVED_MIN=45
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_success
  assert_equal "$(jq -r '[.could_start, .per_pass_limited, .runnable, .slots_free, .held] | @tsv' <<<"$output")" $'2\ttrue\t2\t6\t'
  # The dispatch step's bound in the pipeline snapshot; the hold's start is read live from `stopped`, never here
  assert_equal "$(jq -c '[.starved_min, has("held_since")]' <<<"$output")" '[45,false]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_output --partial 'could start now: 2 of 2 runnable (a pass starts up to 1, level mid)'
  assert_not_called 'wt new'
}

@test "headroom counts sessions started in the last few minutes against the load room, though the load has not moved" {
  two_items
  export DISPATCH_START_LOAD=1
  mkdir -p "$FLEET_DISPATCH_DIR"
  { printf -- '- %s started s1 on agents (hand) for app: queue item a\n' "$(date -d '-1 min' '+%Y-%m-%d %H:%M')"
    printf -- '- %s started s2 on agents (hand) for app: queue item b\n' "$(date -d '-2 min' '+%Y-%m-%d %H:%M')"
    printf -- '- %s started s3 on agents (hand) for app: queue item c\n' "$(date -d '-30 min' '+%Y-%m-%d %H:%M')"; } > "$FLEET_DISPATCH_DIR/log.md"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_success
  assert_equal "$(jq -r '[.starting, .load_pending, .load_room] | @tsv' <<<"$output")" "$(printf '2\t2.0\t%s' "$(awk -v c="$(nproc)" 'BEGIN { printf "%g", c * 0.7 - 0.1 - 2 }')")"
}

@test "a settle window that is not whole minutes stops dispatch with 78 before it counts a start (ar-3653)" {
  two_items
  grep -v '^WAKE_SETTLE_MIN=' "$REPO_ROOT/.config/claude-acct/pace.conf" > "$BATS_TEST_TMPDIR/pace.conf"
  echo 'WAKE_SETTLE_MIN=5.5' >> "$BATS_TEST_TMPDIR/pace.conf"
  CLAUDE_ACCT_PACE_CONF="$BATS_TEST_TMPDIR/pace.conf" run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$status" 78
  assert_output --partial 'WAKE_SETTLE_MIN is not a whole number'
  grep -v '^WAKE_SETTLE_MIN=' "$REPO_ROOT/.config/claude-acct/pace.conf" > "$BATS_TEST_TMPDIR/pace.conf"
  CLAUDE_ACCT_PACE_CONF="$BATS_TEST_TMPDIR/pace.conf" run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$status" 78
}

@test "a loop of hand starts is held once the starts not yet in the load fill the room, and an older start no longer counts" {
  two_items
  export DISPATCH_START_LOAD="$(nproc)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.could_start, .starting] | @tsv' <<<"$output")" $'2\t0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --item fix-app
  assert_success
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.could_start, .starting] | @tsv' <<<"$output")" $'0\t1'
  assert_equal "$(jq -r .held <<<"$output")" "load 0.10 plus $(nproc).0 for 1 started in the last 5 min on $(nproc) cores is over the 0.7 pace"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_output --partial "plus $(nproc).0 for 1 started in the last 5 min"
  # the start ages out of the window: the load average has had its minutes
  sed -i "s/^- [0-9-]* [0-9:]* started /- $(date -d '-6 min' '+%Y-%m-%d %H:%M') started /" "$FLEET_DISPATCH_DIR/log.md"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.could_start, .starting] | @tsv' <<<"$output")" $'1\t0'
}

@test "headroom is 0 and names what holds: a gate, or every run unit used" {
  two_items
  echo '99.0 99.0 99.0 1/1 1' > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r .could_start <<<"$output")" 0
  assert_equal "$(jq -r .held <<<"$output")" "load 99.0 on $(nproc) cores is over the 0.7 pace"
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  export DISPATCH_TARGET_AWAY=0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.could_start, .held] | @tsv' <<<"$output")" $'0\tpace target: 0 live sessions, the away target is 0'
}

# 2026-11-17 (ar-2851): the 0.9 pace held 150+ runnable items for an hour on a load average a spike
# and disk waits held up, with the CPU 66% idle. The pace reads the lower of load and the cores busy now.
@test "the load pace judges the cores busy now: a high load average with an idle CPU holds no start, a busy CPU does" {
  two_items
  local c; c=$(nproc)
  echo '99.0 99.0 99.0 1/1 1' > "$DISPATCH_LOADAVG"
  echo "$(( $(date +%s) - 60 )) 0 0" > "$DISPATCH_CPU_SAMPLES"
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
    echo "$t 0 0" > "$DISPATCH_CPU_SAMPLES"
    run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
    jq -e '.could_start == 0 and .cpu_busy == null' <<<"$output" >/dev/null || fail "a sample at $t read as busy: $output"
    assert_equal "$(jq -r .held <<<"$output")" "load 99.0 on $(nproc) cores is over the 0.7 pace"
  done
  # The newest sample old enough wins over an older one, and a younger one is passed over.
  printf '%s 0 0\n%s 50 500\n%s 99 990\n' $(( now - 200 )) $(( now - 60 )) $(( now - 5 )) > "$DISPATCH_CPU_SAMPLES"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  jq -e --argjson b "$(awk -v c="$(nproc)" 'BEGIN { printf "%.1f", c * 50 / 500 }')" '.cpu_busy == $b' <<<"$output" >/dev/null ||
    fail "the pace did not read the sample of 60 s ago: $output"
}

@test "the minute record keeps the CPU samples of the last five minutes for the load pace; a worker's keeps none" {
  local now; now=$(date +%s)
  printf '%s 0 0\n' $(( now - 400 )) $(( now - 200 )) $(( now - 100 )) > "$DISPATCH_CPU_SAMPLES"
  echo 'cpu  60 20 20 800 100 0 0 0 0 0' > "$DISPATCH_PROC_STAT"
  FLEET_LEASE_STUB_RC=1 run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_equal "$(wc -l < "$DISPATCH_CPU_SAMPLES")" 3
  assert_equal "$(head -n 1 "$DISPATCH_CPU_SAMPLES")" "$(( now - 200 )) 0 0"
  assert_equal "$(tail -n 1 "$DISPATCH_CPU_SAMPLES" | cut -d' ' -f2-)" '200 1000'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record --here
  assert_equal "$(wc -l < "$DISPATCH_CPU_SAMPLES")" 3
}

@test "headroom counts live sessions started by hand apart from run slots, and names the held kind" {
  two_items
  started_item run-one lab:lab-run-1 run
  started_item hand-one lab:lab-hand-1 hand
  printf 'lab-run-1\nlab-hand-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  export DISPATCH_TARGET_AWAY=1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.live_runs, .live_hand, .held_kind] | @tsv' <<<"$output")" $'1\t1\tslots'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_output --partial 'run units: 1/1 used, 0 free (heavy 2, light 1), 1 more started by hand'
  export DISPATCH_TARGET_AWAY=6
  echo '99.0 99.0 99.0 1/1 1' > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r .held_kind <<<"$output")" load
  # the load the gate judged: the pace reading plus the recent starts, never the reading alone
  assert_equal "$(jq -r '[.load_at_hold == ((.load + .load_pending) * 100 | round / 100), .load_at_hold > .load_cap] | @tsv' <<<"$output")" $'true\ttrue'
  echo '0.1 0.1 0.1 1/1 1' > "$DISPATCH_LOADAVG"
  stub fleet-assess '[ "$1" = --watch-probe ] && exit 1; [ "$1" = --github ] && echo "github: 4000/5000 REST calls left, resets 13:00"; exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.held, .held_kind, .load_at_hold] | @tsv' <<<"$output")" $'fleet-assess says HOLD\tassess\t'
}

@test "a run from a shell reads the DISPATCH_* tuning from the agentctl conf; the environment wins" {
  dispatch_conf NAME=fleet-dispatch DISPATCH_TARGET_AWAY=24 "DISPATCH_MAX_LOAD='1.5'" DISPATCH_PER_PASS=3
  two_items
  run env -u DISPATCH_TARGET_AWAY -u DISPATCH_MAX_LOAD -u DISPATCH_PER_PASS "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.max_live, .per_pass, .load_cap / '"$(nproc)"'] | @tsv' <<<"$output")" $'24\t3\t1.5'
  DISPATCH_TARGET_AWAY=2 run env -u DISPATCH_PER_PASS "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r .max_live <<<"$output")" 2
}

@test "a conf that lost a tuning key, or no conf, exits 78 naming each missing key; the fixture conf runs" {
  two_items
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_success
  sed 's/^DISPATCH_RED_FLOOR=/DISPATCH_RED_FLOR=/' "$REPO_ROOT/tests/fixtures/fleet-dispatch.conf" > "$DISPATCH_CONF"
  run env -u DISPATCH_RED_FLOOR "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_failure 78
  assert_output --partial "$DISPATCH_CONF does not set DISPATCH_RED_FLOOR (each a bare KEY=VALUE line, no trailing comment); that conf is the one home"
  sed 's/^DISPATCH_CHAIN_FLOOR=/DISPATCH_CHAIN_FLOO=/' "$REPO_ROOT/tests/fixtures/fleet-dispatch.conf" > "$DISPATCH_CONF"
  run env -u DISPATCH_CHAIN_FLOOR "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_failure 78
  assert_output --partial "$DISPATCH_CONF does not set DISPATCH_CHAIN_FLOOR (each a bare KEY=VALUE line"
  run env -u DISPATCH_PER_PASS DISPATCH_CONF="$SANDBOX/none.conf" "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_failure 78
  assert_output --partial "$SANDBOX/none.conf does not set DISPATCH_PER_PASS DISPATCH_ORPHAN_HOURS"
}

@test "a worker with no conf still answers the verbs it runs for the dispatcher; restore without --here still exits 78" {
  run env -u DISPATCH_PER_PASS DISPATCH_CONF="$SANDBOX/none.conf" "$REPO_ROOT/.local/bin/fleet-dispatch" kit
  assert_success
  refute_output --regexp 'does not set|unbound'
  run env -u DISPATCH_PER_PASS DISPATCH_CONF="$SANDBOX/none.conf" DISPATCH_HARNESSES="$SANDBOX/none.json" "$REPO_ROOT/.local/bin/fleet-dispatch" harness-ready nim
  assert_success
  assert_output "nim: no harness map at $SANDBOX/none.json"
  run env -u DISPATCH_PER_PASS DISPATCH_CONF="$SANDBOX/none.conf" "$REPO_ROOT/.local/bin/fleet-dispatch" restore --dry-run
  assert_failure 78
  assert_output --partial "does not set DISPATCH_PER_PASS"
}

@test "the fixture conf sets exactly DISPATCH_CONF_KEYS, and the code holds no default for any of them" {
  [ "$(code_keys | wc -l)" -gt 40 ]
  assert_equal "$(conf_keys "$REPO_ROOT/tests/fixtures/fleet-dispatch.conf")" "$(code_keys)"
  run grep -nE "^: \"\\\$\\{($(code_keys | paste -sd'|')):?=" "$REPO_ROOT/.local/src/fleet-dispatch/fleet-dispatch" "$REPO_ROOT"/.local/src/fleet-dispatch/lib/*.sh
  assert_output ''
}

@test "the private agentctl conf sets every one of DISPATCH_CONF_KEYS, so the live fleet never exits 78 on a key" {
  private_or_skip "the conf's keys are"
  conf="$PRIVATE/.config/agentctl/agents/fleet-dispatch.conf"
  [ -f "$conf" ]
  # Every key, not exactly them: the private conf lands first, so it may carry a key the public code
  # does not read yet.
  run comm -13 <(conf_keys "$conf") <(code_keys)
  assert_output ''
}

@test "the machine-mode level scales the start limits where they are read; mid is the conf's own" {
  dispatch_conf NAME=fleet-dispatch DISPATCH_TARGET_AWAY=24 "DISPATCH_MAX_LOAD='1.5'" DISPATCH_PER_PASS=3
  two_items
  run env -u DISPATCH_TARGET_AWAY -u DISPATCH_MAX_LOAD -u DISPATCH_PER_PASS "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.level, .per_pass, .load_cap / '"$(nproc)"'] | @tsv' <<<"$output")" $'mid\t3\t1.5'
  mkdir -p "$HOME/.agent"; echo MACHINE_MODE=full > "$HOME/.agent/machine-mode.env"
  run env -u DISPATCH_TARGET_AWAY -u DISPATCH_MAX_LOAD -u DISPATCH_PER_PASS "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  # Rounded: 1.65 x 28 cores / 28 reads 1.6500000000000001 in jq.
  assert_equal "$(jq -r '[.level, .per_pass, (.load_cap / '"$(nproc)"' * 100 | round / 100), .max_live] | @tsv' <<<"$output")" $'high\t6\t1.65\t24'
  # The exported DISPATCH_* a child reads stay the conf's.
  export DISPATCH_PER_PASS=3
  source "$REPO_ROOT/.local/bin/fleet-dispatch"
  assert_equal "$PER_PASS $DISPATCH_PER_PASS" "6 3"
}

@test "run starts nothing while the findings cannot be read" {
  game_ready
  stub fleet-bench 'exit 2'
  refuses 'findings unreadable'
  stub fleet-bench 'echo not json'
  refuses 'findings unreadable'
}

@test "run starts nothing while the GitHub budget is low or unreadable" {
  game_ready
  stub fleet-assess '[ "$1" = --github ] && echo "github: 10/5000 REST calls left, resets 13:00, LOW"; exit 0'
  refuses 'LOW'
  stub fleet-assess '[ "$1" = --github ] && echo "github: rate limit unreadable"; exit 0'
  refuses 'github budget unreadable'
  stub fleet-assess 'exit 0'
  refuses 'github budget unreadable'
}

@test "preempt: a parked runner session holds no run unit" {
  five_of_six_units
  assert_equal "$(live_units)" 5
  ledger game-agent-h1 park
  assert_equal "$(live_units)" 3
  rm "$HOME/.agent/parked/game-agent-h1"; mkdir -p "$HOME/.agent/parked"; : > "$HOME/.agent/parked/game-agent-l1:2"
  assert_equal "$(live_units)" 4
}

@test "plans_orphaned fails when the queue cannot be read: agent-queue exits 1, or prints what is not JSON" {
  stub agent-ask 'echo other-session'
  approved_plan orphan gone-session
  stub agent-queue 'exit 1'
  run plans_orphaned
  assert_failure
  stub agent-queue 'echo not json'
  run plans_orphaned
  assert_failure
}

@test "a live hand launch or restore holds none of the runner's slots; its own sessions do" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash' "- [ ] fix crash $T"
  started_item restored lab:restored resume
  started_item by-hand lab:by-hand hand
  # 2026-11-18: a session's own --running record, which writes no origin, is the human's: it holds
  # no slot.
  started_item legacy lab:legacy
  printf 'restored\nby-hand\nlegacy\ngame-agent-9\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  run live_runs
  assert_output ''
  run live_hand
  assert_equal "$(wc -l <<<"$output")" 3
  run cmd_candidates
  assert_equal "$(jq -r .key <<<"$output")" 'fix crash'

  started_item mine lab:game-agent-9 run wilds
  run live_runs
  assert_output 'game/wilds light'
}

@test "tier3 gate: a tier-3 agent-runtime row is promoted as a tier3 item that merges behind the red-fix gate, started on the board, no session" {
  pr_lane_ready
  row agent-runtime agent 'wt done never reaps' '- [ ] wt done never reaps (worktree.sh:213) #tier/3 #high'
  pr_lane_verdict 'wt done never reaps' wt

  fill
  assert_success
  assert_output --partial 'queued agent-runtime: gm-1'
  f=$(qitem queued gm-1)
  [ -n "$f" ] || fail "no tier3 item"
  assert_equal "$(qfield "$f" tags) $(qfield "$f" priority) $(qfield "$f" area)" 'tier3 high wt'
  assert_equal "$(qfield "$f" from)" 'board:agent-runtime:gm-1'
  [ "$(state_of 'wt done never reaps')" = '- [/]' ] || fail "row not started"
  run item_brief "$(agent-queue show gm-1 --json)"
  assert_output --partial 'wt done never reaps (worktree.sh:213)'
  assert_output --partial 'This is tier 3 (harness or tooling), and it merges only behind the red-fix gate'
  refute_output --partial -- '--pr-only'
  assert_not_called 'wt new'
  assert_not_called 'judge called'
}

@test "tier3 gate: a playground fix(ci) row is queued as a merging tier3 item; a release cut or an auth row stays with the human" {
  mkdir -p "$SANDBOX/repos/pg"
  project unity-core-playground beta "$SANDBOX/repos/pg"
  row unity-core-playground agent 'retry probe' '- [ ] fix(ci): retry the flaky runner probe #tier/3'
  row unity-core-playground agent 'cut it' '- [ ] chore(build): cut the release for v2 #tier/3'
  row unity-core-playground agent 'oauth' '- [ ] fix(build): refresh the oauth token on the runners #tier/3'
  pr_lane_verdict 'retry probe' ci true S unity-core-playground
  pr_lane_verdict 'cut it' release true S unity-core-playground
  pr_lane_verdict 'oauth' runners true S unity-core-playground

  run t3_rows ''
  assert_equal "$(jq -r '"\(.project) \(.key)"' <<<"$output" | paste -sd,)" 'unity-core-playground retry probe'
  DISPATCH_PER_PASS=5 fill
  assert_success
  assert_output --partial 'queued unity-core-playground:'
  run agent-queue list --json --state queued
  assert_equal "$(jq -r '"\(.project) \(.tags)"' <<<"$output" | paste -sd,)" 'unity-core-playground tier3'
  run item_brief "$(agent-queue list --json --state queued | jq -c 'select(.project == "unity-core-playground")')"
  assert_output --partial 'fix(ci): retry the flaky runner probe'
  assert_output --partial 'agent-land refuses a tier-3 PR without that line'
  refute_output --partial -- '--pr-only'
}

@test "tier3 gate: auth, migration and money word forms, every row of an off project, and an untagged gated row stay out; a tagged gated row is taken" {
  export DISPATCH_OFF_PROJECTS=finance
  mkdir -p "$SANDBOX/repos/pg" "$SANDBOX/repos/fin"
  project unity-core-playground beta "$SANDBOX/repos/pg"
  project finance beta "$SANDBOX/repos/fin"
  row unity-core-playground agent 'authn' '- [ ] fix(build): rotate the authentication keys on the runners #tier/3'
  row unity-core-playground agent 'schema' '- [ ] chore(ci): add a schema migration step #tier/3'
  row unity-core-playground agent 'pay' '- [ ] fix(ci): stub the payments test server #tier/3'
  row unity-core-playground agent 'skill' '- [ ] chore(ci): skill authoring lint step #tier/3'
  row finance agent 'recon' '- [ ] fix(ci): reconcile the March statement #tier/3'
  row unity-core-playground agent pg-1 '- [ ] fix(ci): the probe first <!-- id:pg-1 -->'
  row unity-core-playground agent pg-2 '- [ ] feat(tools): then its retry #after/pg-1 <!-- id:pg-2 -->'
  row unity-core-playground agent pg-3 '- [ ] feat(tools): then its timeout #tier/3 #after/pg-1 <!-- id:pg-3 -->'
  notes ptask unity-core-playground --agent done pg-1

  run t3_rows ''
  assert_equal "$(jq -r '"\(.key) \(.gated)"' <<<"$output" | sort | paste -sd,)" 'pg-3 true,skill null'
  run off_project finance
  assert_output 'no worker covers finance: it is on DISPATCH_OFF_PROJECTS, so its rows stay with the human'
}

@test "tier3 gate: a tier-3 row is never a day pick, even with a dispatch verdict: the tier-3 gate queues it" {
  pr_lane_ready
  echo '{"board": {"max_tier": 9, "lane": "agent", "untagged": true}}' > "$DISPATCH_WORKERS"
  row agent-runtime agent 'add the timer panel' '- [ ] feat(timer): add a timer panel #tier/3'
  verdict agent-runtime agent 'add the timer panel' dispatch S 3 timer
  pr_lane_verdict 'add the timer panel' timer

  run cmd_candidates
  assert_output ''
  run picks "$(all_open)" 5
  assert_output ''
  fill
  assert_equal "$(pr_lane_keys)" 'add the timer panel'
  assert_equal "$(ls "$AGENT_QUEUE_DIR/queued" | wc -l)" 1
}
