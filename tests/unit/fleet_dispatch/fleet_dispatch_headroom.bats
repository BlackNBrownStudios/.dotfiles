#!/usr/bin/env bats
# fleet-dispatch, what holds a pass: headroom, the load pace, the conf and the tier3 gate.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in main.bash beside it.
# shard-seconds: 53 (estimated at 1.6 s a test, the rate its sibling files measured; tests/shard.sh reads it until main's table lists this file)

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
  # A gate on a board row (a wait on a row id, or a returned item's row) is the row's own, read here.
  row game agent gm-8 "- [ ] feat(game): kalshi p8 $T #ask/dead1 <!-- id:gm-8 -->"
  row game agent gm-9 "- [ ] feat(game): waits on the human $T #ask/live1 <!-- id:gm-9 -->"
  # A machine held by load still names the dead gate, as the pass's row-state record reads it, and fails.
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  kpi_bar 99; run row_state_write; assert_success
  run cmd_starved
  assert_failure
  assert_output --partial 'board rows gated on what can never clear, or that route did not move on two passes in a row:'
  assert_output --partial 'gm-8 (game, human): #ask/dead1 never clears: '
  refute_output --partial 'gm-9'
}

@test "a board row gated #after a row that does not exist or was dropped is route's ungate, not starved's at once; one on an open row is neither (ar-4017, ar-7842)" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] feat(game): the base $T <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] feat(game): waits on the base $T #after/gm-1 <!-- id:gm-2 -->"
  row game agent gm-3 "- [ ] feat(game): waits on a row nobody filed $T #after/gm-404 <!-- id:gm-3 -->"
  row game agent gm-5 "- [x] feat(game): a row that was dropped $T <!-- id:gm-5 dropped: stale -->"
  row game agent gm-4 "- [ ] feat(game): waits on a dropped row $T #after/gm-5 <!-- id:gm-4 -->"
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  kpi_bar 99; run row_state_write; assert_success
  run cmd_route --dry-run
  assert_line --regexp $'^ungate\tgame\tgm-3\t#after/gm-404 waits on a row dropped or never filed: '
  assert_line --regexp $'^ungate\tgame\tgm-4\t#after/gm-5 waits on a row dropped or never filed: '
  refute_output --partial 'gm-2'
  # route has a move for them, so starved does not page them on the first record
  run cmd_starved
  assert_success
  refute_output --partial 'gm-3 ('
  refute_output --partial 'gm-4 ('
  refute_output --partial 'gm-2 ('
}

@test "starved ends its evidence on the dead gate it trips on, after a dry trainee pool's line and the held-by-load line (ar-5747)" {
  project game beta "$SANDBOX/repos/game"
  # a date written as #after/ is dead with a fix its why names, so route has no move for it and it trips at once
  row game agent gm-3 "- [ ] feat(game): waits on a date written as a row $T #after/2026-11-23 <!-- id:gm-3 -->"
  mkdir -p "$(dirname "$TRAINEE_DRY")"
  printf 'gotrain\t%s\n' "$(( $(date +%s) - DISPATCH_STARVED_MIN * 60 - 60 ))" > "$TRAINEE_DRY"
  # Held by load, the pass prints its held line too; triage files a red under the evidence's last
  # line (fleet-bench's watch red lines), so that line is the dead row, not the held or the dry line.
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  kpi_bar 99; run row_state_write; assert_success
  run cmd_starved
  assert_failure
  assert_output --partial 'trainee pool dry since '
  assert_equal "${lines[-1]}" '  gm-3 (game, waits): #after/2026-11-23 never clears: after 2026-11-23: no board row has that id; a date is an at gate: #at/2026-11-23/HHMM'
  # Negative control: with the gate gone (and the next pass's record), the dry pool alone trips nothing.
  notes ptask game --owner agent tag --remove after/2026-11-23 gm-3
  run row_state_write; assert_success
  run cmd_starved
  assert_success
  refute_output --partial 'can never clear'
}

@test "run starts nothing when account usage cannot be read" {
  game_ready
  stub claude-acct 'exit 2'
  refuses 'account usage unreadable'
}

@test "a firing finding holds nothing: the row the fill promotes starts under a starved host" {
  game_ready
  findings "$(finding starved host)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1'
  refute_output --partial 'finding firing'
}

@test "headroom counts what could start now against each limit" {
  two_items
  export ACCT_FLEET_CAP=6 DISPATCH_STARVED_MIN=45
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_success
  assert_equal "$(jq -r '[.could_start, .runnable, .slots_free, .held] | @tsv' <<<"$output")" $'2\t2\t6\t'
  # The dispatch step's bound in the pipeline snapshot; the hold's start is read live from `stopped`, never here
  assert_equal "$(jq -c '[.starved_min, has("held_since")]' <<<"$output")" '[45,false]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_output --partial 'could start now: 2 of 2 runnable (a pass starts what the gates allow, level mid)'
  assert_not_called 'wt new'
}

# The pass's own snapshot does count its holds: fleet_dispatch_run_gates_part5.bats, "a real pass leaves its headroom".
@test "headroom --live judges the room now: a stale pass-held.tsv holds no item (ar-11150)" {
  two_items
  export ACCT_FLEET_CAP=6
  mkdir -p "$HOME/.local/state/agentctl/dispatch"
  # The last pass held both for room, which is free now.
  printf 'fix-game\tunits\tmemory on razer-laptop\nfix-app\tpace\tpace\n' > "$HOME/.local/state/agentctl/dispatch/pass-held.tsv"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json --live
  assert_success
  assert_equal "$(jq -c '[.could_start, .runnable, .held, .held_by]' <<<"$output")" '[2,2,null,[]]'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --live
  assert_output --partial 'could start now: 2 of 2 runnable'
  # NEGATIVE CONTROL: a gate shut now still holds both, under its own id.
  acct main:pace
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json --live
  assert_equal "$(jq -c '[.could_start, ([.held_by[].n] | add)]' <<<"$output")" '[0,2]'
}

# The one per-item hold a live read judges: another source's room leaves the gate open past an item claude alone may run.
@test "headroom --live holds for room what claude alone may run, only while no account has room now (ar-11150)" {
  route_ready
  srcs reserve:ok:20
  export ACCT_FLEET_CAP=6
  mkdir -p "$FLEET_DISPATCH_DIR"
  printf '%s\tfix-menu\t{"claude_only":true}\n' "$(date +%F)" > "$FLEET_DISPATCH_DIR/lane-cache"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json --live
  assert_success
  assert_equal "$(jq -c '[.could_start, .runnable, .held, .held_by]' <<<"$output")" '[0,1,null,[{"kind":"room","cause":"room","n":1}]]'
  # A class under its min_live starts past a weekly pace, so its item is free on a pace refusal and held on a reserve one.
  class_floors 0 0 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json --live
  assert_equal "$(jq -c '[.could_start, .runnable, .held_by]' <<<"$output")" '[1,1,[]]'
  acct alt:reserve,pace:/home/u/.claude-personal
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json --live
  assert_equal "$(jq -c '[.could_start, .runnable, .held_by]' <<<"$output")" '[0,1,[{"kind":"room","cause":"room","n":1}]]'
  # NEGATIVE CONTROL: an account has room again.
  acct alt:ok:/home/u/.claude-personal
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json --live
  assert_equal "$(jq -c '[.could_start, .runnable, .held, .held_by]' <<<"$output")" '[1,1,null,[]]'
}

@test "this machine's own run units are what its measured memory holds under the pace target, less room for the lease singletons to double (ar-7433)" {
  two_items
  started_item run-one lab:lab-run-1 run
  printf 'lab-run-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  export ACCT_FLEET_CAP=6
  # 10 GiB, 4.5 available: 2.5 above the 20% floor holds 2 sessions of the 1 GiB guess (no session settled to measure).
  printf 'MemTotal: 10485760 kB\nMemAvailable: 4718592 kB\n' > "$DISPATCH_MEMINFO"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_success
  assert_equal "$(jq -r '[.max_live, .units_max, .live_runs, .slots_free, .could_start] | @tsv' <<<"$output")" $'6\t3\t1\t2\t2'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_output --partial "run units: 1/3 used (this machine's memory: 4.5 GiB available less the 20% floor (2.0): 2.5 GiB, 2 sessions of 1024 MiB), 2 free (heavy 2, light 1)"
  # The lease's singletons hold 1 GiB: that much more is kept for each to double, so one session fits.
  mkdir -p "$DISPATCH_CGROUP/user.slice/web.service"
  echo $(( 1024 * 1048576 )) > "$DISPATCH_CGROUP/user.slice/web.service/memory.current"
  : > "$DISPATCH_CGROUP/user.slice/web.service/memory.stat"
  stub fleet-lease '[ "$1" != units ] || echo web.service'
  stub systemctl '[ "$*" != "--user show -p ControlGroup --value web.service" ] || echo /user.slice/web.service'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.units_max, .slots_free] | @tsv' <<<"$output")" $'2\t1'
  assert_equal "$(jq -r .room_why <<<"$output")" '4.5 GiB available less the 20% floor (2.0), 1.0 kept for the lease singletons: 1.5 GiB, 1 session of 1024 MiB'
  # NEGATIVE CONTROL: room for 40 is the pace target's 5.
  printf 'MemTotal: 67108864 kB\nMemAvailable: 62914560 kB\n' > "$DISPATCH_MEMINFO"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.units_max, .slots_free] | @tsv' <<<"$output")" $'6\t5'
  # No room: the held reason names the memory.
  printf 'MemTotal: 10485760 kB\nMemAvailable: 2621440 kB\n' > "$DISPATCH_MEMINFO"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.could_start, .held_kind] | @tsv' <<<"$output")" $'0\tunits'
  assert_equal "$(jq -r .held <<<"$output")" "run units: every one of the 1 is used (this machine's memory: 2.5 GiB available less the 20% floor (2.0), 1.0 kept for the lease singletons: 0.0 GiB, 0 sessions of 1024 MiB), and no worker has one free"
  # A placed worker with room is room the pass starts into (pass_room): no hold, and could_start counts it.
  WORKER_MEM=$(mem_slots 2) worker '2.0 16 1 50' true
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.slots_free, .workers_free, .could_start, .held, .hosts["razer-laptop"]] | @tsv' <<<"$output")" $'0\t2\t2\t\t2'
}

@test "a worker's room keeps what its k3s pods book, on its agent cores; no k3s reads as before, and an unread cluster is the whole-machine check, named (ar-8155)" {
  project game beta "$SANDBOX/repos/game"
  # No k3s node by that name: 40% free over the 20% floor, load 2 of the 0.7 x 16 = 11.2 pace, open, and no booking named.
  echo '{"ms-a2": {"cpu": 30, "cpu_alloc": 32, "mem": 90000000000, "mem_alloc": 92000000000}}' > "$NOTES_FIXTURE/hub.booked"
  WORKER_MEM='mem 10485760 4194304 - - - 0' worker '2.0 16 1 40'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts --json
  assert_success
  assert_equal "$(jq -r '"\(.why)|\(.booked.cpu) \(.booked.mem_kb)|\(.booked_why)|\(.agent_cores)|\(.free)"' <<<"$output")" '|0 0||null|2'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  refute_output --partial 'pods book'
  refute_output --partial 'unread'
  # Its pods book 3 GiB and use none of it yet (no kubepods cgroup read): 4 GiB available less the 2 GiB floor and
  # the 3 GiB booked is under the floor.
  echo '{"razer-laptop": {"cpu": 1, "cpu_alloc": 16, "mem": 3221225472, "mem_alloc": 8589934592}}' > "$NOTES_FIXTURE/hub.booked"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial 'razer-laptop has room for 0 more sessions (4.0 GiB available less the 20% floor (2.0), the 3.0 its k3s pods book but do not use: 0.0 GiB, 0 sessions of 1024 MiB)'
  assert_output --partial 'its k3s pods book 1 cores and 3 GiB'
  # Its pods already hold 2.5 GiB of the 3 they book, which MemAvailable counts: only the 0.5 unused comes off, so one fits.
  WORKER_MEM='mem 10485760 4194304 2621440 - - 0' worker '2.0 16 1 40'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts --json
  assert_equal "$(jq -r '"\(.why)|\(.free)|\(.room_why)"' <<<"$output")" '|1|4.0 GiB available less the 20% floor (2.0), the 0.5 its k3s pods book but do not use: 1.5 GiB, 1 session of 1024 MiB'
  # The booked cores count as load on the pace: 2 + 10 is over 11.2, where 2 alone was not.
  echo '{"razer-laptop": {"cpu": 10, "cpu_alloc": 16, "mem": 0, "mem_alloc": 64000000000}}' > "$NOTES_FIXTURE/hub.booked"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial 'razer-laptop: load 2.0 plus the 10 cores its k3s pods book (hub booked), on 16 cores, is over the'
  # An unread cluster keeps the whole-machine check, which is open, and the line says why.
  echo 1 > "$NOTES_FIXTURE/hub.rc"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts --json
  assert_equal "$(jq -r .why <<<"$output")" ''
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts
  assert_output --partial "the cluster's pod bookings are unread (hub booked: http://prom.test did not answer (curl exit status: 7)), so its room is the whole-machine check"
  rm "$NOTES_FIXTURE/hub.rc" "$NOTES_FIXTURE/hub.booked"
  # The pace divides by the inventory's agent_cpus, not nproc: load 9 is under 0.7 x 16 but over 0.7 x 12.
  worker '9.0 16 1 90'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts --json
  assert_equal "$(jq -r .why <<<"$output")" ''
  WORKER_AGENT_CPUS=0-5,8-13 worker '9.0 16 1 90'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" hosts --json
  assert_equal "$(jq -r .agent_cores <<<"$output")" 12
  assert_output --partial 'razer-laptop: load 9.0 on 12 agent cores is over the'
  # room_share takes the same booking out: 2 + 4 of 11.2 leaves 46.
  export MAX_LOAD=0.7
  run room_share 100 2 16 4
  assert_output 46
  run dispatch_store cpuset-count 0-5,8-13
  assert_output 12
  run dispatch_store cpuset-count 'x'
  assert_output ''
}

@test "headroom counts sessions started in the last few minutes against the load room, though the load has not moved" {
  two_items
  export DISPATCH_START_LOAD=1
  dispatch_started '-1 min' a; dispatch_started '-2 min' b; dispatch_started '-30 min' c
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
  jq -c --arg ts "$(date -d '-6 min' --iso-8601=seconds)" 'if .stage == "dispatch" and .action == "started" then .ts = $ts else . end' \
    "$NOTES_FIXTURE/log.jsonl" > "$SANDBOX/log.new" && mv "$SANDBOX/log.new" "$NOTES_FIXTURE/log.jsonl"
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
  export ACCT_FLEET_CAP=0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.could_start, .held] | @tsv' <<<"$output")" $'0\tpace target: 0 live sessions, the pace target is 0'
}

@test "headroom counts live sessions started by hand apart from run slots, and names the held kind" {
  two_items
  started_item run-one lab:lab-run-1 run
  started_item hand-one lab:lab-hand-1 hand
  printf 'lab-run-1\nlab-hand-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  export ACCT_FLEET_CAP=1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  # held_kind is the gates.tsv id of the held words: pace for the pace target, units for the run units
  assert_equal "$(jq -r '[.live_runs, .live_hand, .held_kind == (.held | if startswith("pace target") then "pace" elif startswith("run units") then "units" else "-" end)] | @tsv' <<<"$output")" $'1\t1\ttrue'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom
  assert_output --partial 'run units: 1/1 used, 0 free (heavy 2, light 1), 0 more free on the workers, 1 more started by hand'
  export ACCT_FLEET_CAP=6
  echo '99.0 99.0 99.0 1/1 1' > "$DISPATCH_LOADAVG"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r .held_kind <<<"$output")" machine
  # the load the gate judged: the pace reading plus the recent starts, never the reading alone
  assert_equal "$(jq -r '[.load_at_hold == ((.load + .load_pending) * 100 | round / 100), .load_at_hold > .load_cap] | @tsv' <<<"$output")" $'true\ttrue'
  echo '0.1 0.1 0.1 1/1 1' > "$DISPATCH_LOADAVG"
  stub fleet-assess '[ "$1" = --watch-probe ] && exit 1; [ "$1" = --github ] && echo "github: 4000/5000 REST calls left, resets 13:00"; exit 0'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.held, .held_kind, .load_at_hold] | @tsv' <<<"$output")" $'fleet-assess says HOLD\tmachine\t'
}

@test "a run from a shell reads the DISPATCH_* tuning from the agentctl conf; the environment wins" {
  dispatch_conf NAME=fleet-dispatch "DISPATCH_MAX_LOAD='1.5'"
  two_items
  run env -u DISPATCH_MAX_LOAD "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '.load_cap / '"$(nproc)"'' <<<"$output")" 1.5
  DISPATCH_MAX_LOAD=2 run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '.load_cap / '"$(nproc)"'' <<<"$output")" 2
}

@test "a conf that lost a tuning key, or no conf, exits 78 naming each missing key; the fixture conf runs" {
  two_items
  run "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_success
  sed 's/^DISPATCH_FIX_TRIES=/DISPATCH_FIX_TRIE=/' "$REPO_ROOT/tests/fixtures/fleet-dispatch.conf" > "$DISPATCH_CONF"
  run env -u DISPATCH_FIX_TRIES "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_failure 78
  assert_output --partial "$DISPATCH_CONF does not set DISPATCH_FIX_TRIES (each a bare KEY=VALUE line, no trailing comment); that conf is the one home"
  sed 's/^DISPATCH_SKIP_TTL_HOURS=/DISPATCH_SKIP_TTL_HOUR=/' "$REPO_ROOT/tests/fixtures/fleet-dispatch.conf" > "$DISPATCH_CONF"
  run env -u DISPATCH_SKIP_TTL_HOURS "$REPO_ROOT/.local/bin/fleet-dispatch" run --dry-run
  assert_failure 78
  assert_output --partial "$DISPATCH_CONF does not set DISPATCH_SKIP_TTL_HOURS (each a bare KEY=VALUE line"
  run env DISPATCH_CONF="$SANDBOX/none.conf" "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_failure 78
  assert_output --partial "$SANDBOX/none.conf does not set DISPATCH_ORPHAN_HOURS DISPATCH_ORPHAN_ROW_HOURS"
}

@test "a worker with no conf still answers the verbs it runs for the dispatcher; restore without --here still exits 78" {
  run env DISPATCH_CONF="$SANDBOX/none.conf" "$REPO_ROOT/.local/bin/fleet-dispatch" kit
  assert_success
  refute_output --regexp 'does not set|unbound'
  run env DISPATCH_CONF="$SANDBOX/none.conf" DISPATCH_HARNESSES="$SANDBOX/none.json" "$REPO_ROOT/.local/bin/fleet-dispatch" harness-ready nim
  assert_success
  assert_output "nim: no harness map at $SANDBOX/none.json"
  run env DISPATCH_CONF="$SANDBOX/none.conf" "$REPO_ROOT/.local/bin/fleet-dispatch" restore --dry-run
  assert_failure 78
  assert_output --partial "does not set DISPATCH_ORPHAN_HOURS"
}

@test "the fixture conf sets exactly DISPATCH_CONF_KEYS, and the code holds no default for any of them" {
  [ "$(code_keys | wc -l)" -gt 30 ]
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
  dispatch_conf NAME=fleet-dispatch "DISPATCH_MAX_LOAD='1.5'"
  two_items
  run env -u DISPATCH_MAX_LOAD "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  assert_equal "$(jq -r '[.level, .load_cap / '"$(nproc)"'] | @tsv' <<<"$output")" $'mid\t1.5'
  mkdir -p "$HOME/.agent"; echo MACHINE_MODE=full > "$HOME/.agent/machine-mode.env"
  run env -u DISPATCH_MAX_LOAD "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  # full runs mid, as open does (the human, 2026-12-08: "on high at all times")
  assert_equal "$(jq -r '[.level, .load_cap / '"$(nproc)"'] | @tsv' <<<"$output")" $'mid\t1.5'
  echo MACHINE_MODE=reserved > "$HOME/.agent/machine-mode.env"
  run env -u DISPATCH_MAX_LOAD "$REPO_ROOT/.local/bin/fleet-dispatch" headroom --json
  # Rounded: 0.9 x N cores / N can read 0.9000000000000001 in jq.
  assert_equal "$(jq -r '[.level, (.load_cap / '"$(nproc)"' * 100 | round / 100)] | @tsv' <<<"$output")" $'low\t0.9'
}

@test "unreadable findings hold nothing: the pass starts" {
  game_ready
  stub fleet-bench 'echo "fleet-bench $*" >> "$NOTES_FIXTURE/calls.log"; exit 2'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started game-agent-1'
  refute_output --partial 'findings unreadable'
  assert_not_called 'fleet-bench findings'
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

@test "live units: a run recorded under this machine's own name (placed here while a peer held the lease) is this machine's" {
  five_of_six_units
  FLEET_HOST=ws
  sed -i '/^mode:/a host: ws' "$AGENT_QUEUE_DIR"/running/*-h1.md
  assert_equal "$(live_units)" 5
  sed -i 's/^host: ws$/host: other-peer/' "$AGENT_QUEUE_DIR"/running/*-h1.md
  assert_equal "$(live_units)" 3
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
  fill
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
  notes ptask unity-core-playground --owner agent done pg-1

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
