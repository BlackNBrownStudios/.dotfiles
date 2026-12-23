#!/usr/bin/env bats
# fleet-bench's kept reads (kept.sh): kpi, rules and ledger, plain or --json, answer from their last run (ar-7988).
# A stub fleet-bench sources kept.sh over one cmd_kpi that counts its runs and prints $SANDBOX/kpi.src, so each
# case says how many times the read ran; setsid is a stub that logs each start and runs the refresh behind in the
# foreground, so the test reads its result with no wait; `step` runs kept_step, the sampler's refresh (ar-10065).
# The wiring in fleet-bench's main: consolidation_ledger.bats.
# Off the lease holder, kpi plain or --json is the holder's answer over ssh (kept_hop, ar-10106): holder_remote and
# fleet_host_run are stubs here, the holder named by $SANDBOX/holder and ssh refused while $SANDBOX/refused exists;
# fleet-lease held (kept_step) agrees, and says no holder is known while $SANDBOX/lease-unknown exists.
# shard-seconds: 12 (an estimate: fourteen stub cases, about 1 s a test)

bats_require_minimum_version 1.5.0

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init basic
  export BENCH_KEPT_MAX_S=86400 BENCH_KEPT_FRESH_S=600 BENCH_KEPT_WAIT_S=5   # BENCH_KEPT_KEEP_S and BENCH_KEPT_VERBS: kept.sh defaults
  export BENCH_KEPT_DIR="$SANDBOX/kept" KEPT_SRC="$SANDBOX/kpi.src" KEPT_RUNS="$SANDBOX/kpi.runs" KEPT_FAIL="$SANDBOX/kpi.fail"
  mkdir -p "$SANDBOX/kept-bin"
  SUBJECT="$SANDBOX/kept-bin/fleet-bench"
  cat > "$SUBJECT" <<EOF
#!/usr/bin/env bash
BENCH_BIN=\$(dirname "\$0")
say() { printf '%s\n' "\$*" >&2; }
. "$REPO_ROOT/.local/src/fleet-bench/kept.sh"
. "$REPO_ROOT/.local/lib/fleet-hosts.sh"   # fleet_ssh_why, the one reader of ssh's failure text
bench_store() { if [ "\$1" != holder-remote ]; then echo "\$1"; else [ -s "$SANDBOX/holder" ] && cat "$SANDBOX/holder"; fi; }
fleet_host_run() {
  echo "\$FLEET_SSH_TIMEOUT \$*" >> "$SANDBOX/hop.log"
  [ ! -e "$SANDBOX/refused" ] || { echo "kblack0610@192.0.2.1: Permission denied (publickey)." >&2; return 255; }
  echo "from \$1"
}
set -u
cmd_kpi() { echo "\$*" >> "\$KEPT_RUNS"; [ ! -e "\$KEPT_FAIL" ] || { echo broken; exit 3; }; cat "\$KEPT_SRC"; }
ledger_now() { echo ledger; }
if [ "\$1" = step ]; then kept_step; else verb=\$1; shift; kept "\$verb" "\$@"; fi
EOF
  printf '#!/usr/bin/env bash\necho "$*" >> "%s"\n[ "$1" != -f ] || shift\nexec "$@"\n' "$SANDBOX/setsid.log" > "$SANDBOX/bin/setsid"
  printf '#!/bin/sh\n[ "$1" = held ] || exit 9\n[ ! -e "%s/lease-unknown" ] || exit 2\n[ ! -s "%s/holder" ]\n' "$SANDBOX" "$SANDBOX" > "$SANDBOX/bin/lease-stub"
  export FLEET_LEASE=lease-stub
  chmod +x "$SUBJECT" "$SANDBOX/bin/setsid" "$SANDBOX/bin/lease-stub"
  echo one > "$KEPT_SRC"
}

runs() { grep -c '' "$KEPT_RUNS" 2>/dev/null || echo 0; }

# kept_files -> the kept dir's files but the locks, sorted, on one line
kept_files() { find "$BENCH_KEPT_DIR" -type f ! -name '*.lock' -printf '%f\n' | sort | tr '\n' ' '; }

@test "a read under BENCH_KEPT_FRESH_S old is the answer, with no run; --live runs now and keeps what it read" {
  run "$SUBJECT" kpi
  assert_success
  assert_output one
  echo two > "$KEPT_SRC"
  run "$SUBJECT" kpi
  assert_output one
  assert_equal "$(runs)" 1
  run "$SUBJECT" kpi --live
  assert_output two
  assert_equal "$(runs)" 2
  run "$SUBJECT" kpi
  assert_output two
  assert_equal "$(runs)" 2
}

@test "past BENCH_KEPT_FRESH_S the kept read is still the answer and one refresh runs behind; past BENCH_KEPT_MAX_S the read runs now" {
  "$SUBJECT" kpi >/dev/null
  echo two > "$KEPT_SRC"
  touch -d '-11 minutes' "$BENCH_KEPT_DIR/kpi.out"
  run "$SUBJECT" kpi
  assert_output one
  assert_equal "$(runs)" 2
  assert_equal "$(cat "$BENCH_KEPT_DIR/kpi.out")" two
  assert_equal "$(grep -c '' "$SANDBOX/setsid.log")" 1
  echo three > "$KEPT_SRC"
  touch -d '-2 days' "$BENCH_KEPT_DIR/kpi.out"
  run "$SUBJECT" kpi
  assert_output three
  assert_equal "$(runs)" 3
}

@test "a run that fails prints its output and status and keeps nothing, so the next read runs again" {
  touch "$KEPT_FAIL"
  run "$SUBJECT" kpi --json
  assert_failure 3
  assert_output broken
  [ ! -e "$BENCH_KEPT_DIR/kpi_json.out" ] || fail "a failed run was kept: $(cat "$BENCH_KEPT_DIR/kpi_json.out")"
  [ -z "$(kept_files)" ] || fail "a temp file was left behind: $(kept_files)"
  rm "$KEPT_FAIL"
  run "$SUBJECT" kpi --json
  assert_success
  assert_output one
  assert_equal "$(runs)" 2
}

@test "the plain and --json reads are kept apart; any other option, and BENCH_KEPT_MAX_S=0, run now and keep nothing" {
  "$SUBJECT" kpi >/dev/null
  echo two > "$KEPT_SRC"
  run "$SUBJECT" kpi --json
  assert_output two
  run "$SUBJECT" kpi --check
  assert_output two
  run "$SUBJECT" kpi --json --at 2026-12-01
  assert_output two
  assert_equal "$(cat "$KEPT_RUNS")" $'\n--json\n--check\n--json --at 2026-12-01'
  assert_equal "$(kept_files)" 'kpi.out kpi_json.out '
  BENCH_KEPT_MAX_S=0 run "$SUBJECT" kpi
  assert_output two
  assert_equal "$(runs)" 5
}

@test "past BENCH_KEPT_FRESH_S no refresh starts while one holds the lock; the kept read is still the answer" {
  "$SUBJECT" kpi >/dev/null
  echo two > "$KEPT_SRC"
  touch -d '-11 minutes' "$BENCH_KEPT_DIR/kpi.out"
  exec 8>"$BENCH_KEPT_DIR/kpi.out.lock"
  flock 8
  run "$SUBJECT" kpi
  exec 8>&-
  assert_output one
  assert_equal "$(runs)" 1
  [ ! -e "$SANDBOX/setsid.log" ] || fail "a refresh started under the lock: $(cat "$SANDBOX/setsid.log")"
}

@test "a refresh behind that fails keeps the last read as the answer and leaves its output in .err; the next run that works removes it" {
  "$SUBJECT" kpi >/dev/null
  touch -d '-11 minutes' "$BENCH_KEPT_DIR/kpi.out"
  touch "$KEPT_FAIL"
  run "$SUBJECT" kpi
  assert_output one
  assert_equal "$(cat "$BENCH_KEPT_DIR/kpi.out.err")" broken
  assert_equal "$(kept_files)" 'kpi.out kpi.out.err '
  rm "$KEPT_FAIL"
  run "$SUBJECT" kpi --live
  assert_output one
  assert_equal "$(kept_files)" 'kpi.out '
}

@test "--live runs now under a lock another read holds, with no wait; a kept read dated ahead of now is no answer" {
  "$SUBJECT" kpi >/dev/null
  echo two > "$KEPT_SRC"
  exec 8>"$BENCH_KEPT_DIR/kpi.out.lock"
  flock 8
  BENCH_KEPT_WAIT_S=60 run timeout 20 "$SUBJECT" kpi --live   # timeout: a guard, so a wait fails the case, not the run
  exec 8>&-
  assert_success
  assert_output two
  echo three > "$KEPT_SRC"
  touch -d '+1 hour' "$BENCH_KEPT_DIR/kpi.out"
  run "$SUBJECT" kpi
  assert_output three
}

@test "kept_step refreshes the read tried longest ago once past BENCH_KEPT_KEEP_S or never kept, one a pass, in the foreground" {
  run "$SUBJECT" step   # kept.sh's own defaults, under set -u: kpi is the first verb
  assert_success
  assert_output 'kept: kpi refreshed'
  assert_equal "$(cat "$KEPT_RUNS")" ''
  export BENCH_KEPT_VERBS=kpi
  "$SUBJECT" step
  assert_equal "$(cat "$KEPT_RUNS")" $'\n--json'
  assert_equal "$(kept_files)" 'kpi.out kpi_json.out '
  run "$SUBJECT" step
  assert_output ''
  assert_equal "$(runs)" 2
  echo two > "$KEPT_SRC"
  touch -d '-7 hours' "$BENCH_KEPT_DIR/kpi.out"
  touch -d '-8 hours' "$BENCH_KEPT_DIR/kpi_json.out"
  "$SUBJECT" step
  assert_equal "$(cat "$BENCH_KEPT_DIR/kpi_json.out")" two
  assert_equal "$(cat "$BENCH_KEPT_DIR/kpi.out")" one
  [ ! -e "$SANDBOX/setsid.log" ] || fail "the step ran a refresh behind: $(cat "$SANDBOX/setsid.log")"
  BENCH_KEPT_MAX_S=0 run "$SUBJECT" step
  assert_output ''
  assert_equal "$(runs)" 3
}

@test "kept_step: a failed refresh (the read exits) keeps the last read and the step goes on, counts as a try so the next pass takes another, and none runs under the lock" {
  export BENCH_KEPT_VERBS=kpi
  "$SUBJECT" step >/dev/null; "$SUBJECT" step >/dev/null
  touch -d '-8 hours' "$BENCH_KEPT_DIR/kpi.out"
  touch -d '-7 hours' "$BENCH_KEPT_DIR/kpi_json.out"
  touch "$KEPT_FAIL"
  run "$SUBJECT" step
  assert_success
  assert_output --partial 'kept: the kpi refresh failed'
  assert_equal "$(cat "$BENCH_KEPT_DIR/kpi.out")" one
  assert_equal "$(cat "$BENCH_KEPT_DIR/kpi.out.err")" broken
  rm "$KEPT_FAIL"
  run "$SUBJECT" step
  assert_output 'kept: kpi --json refreshed'
  touch -d '-7 hours' "$BENCH_KEPT_DIR/kpi_json.out"
  exec 8>"$BENCH_KEPT_DIR/kpi_json.out.lock"
  flock 8
  run "$SUBJECT" step
  exec 8>&-
  assert_success
  assert_output --partial 'is being read now'
  assert_equal "$(runs)" 4
}

hops() { grep -c '' "$SANDBOX/hop.log" 2>/dev/null || echo 0; }

@test "off the lease holder, kpi plain and --json are the holder's answer over ssh, never this machine's read (ar-10106)" {
  # NEGATIVE CONTROL: no other machine holds the lease, so the read runs here
  run "$SUBJECT" kpi
  assert_output one
  assert_equal "$(hops)" 0
  echo holder > "$SANDBOX/holder"
  run "$SUBJECT" kpi
  assert_success
  assert_output 'from holder'
  run "$SUBJECT" kpi --json --live
  assert_output 'from holder'
  assert_equal "$(hops)" 2
  run cat "$SANDBOX/hop.log"
  assert_line --index 0 '3 holder env BENCH_HOLDER_HOP=1 fleet-bench kpi'
  assert_line --index 1 '3 holder env BENCH_HOLDER_HOP=1 fleet-bench kpi --json --live'
  assert_equal "$(runs)" 1
  assert_equal "$(kept_files)" 'kpi.out '
}

@test "off the lease holder, a probe, the holder's own hop and a verb off BENCH_HOP_VERBS run here (ar-10106)" {
  echo holder > "$SANDBOX/holder"
  run "$SUBJECT" kpi --check
  assert_output --partial one
  run env BENCH_HOLDER_HOP=1 "$SUBJECT" kpi
  assert_output one
  run "$SUBJECT" ledger
  assert_output ledger
  assert_equal "$(hops)" 0
}

@test "off the lease holder, or with none known, kept_step keeps ledger and rules and never kpi (ar-10317)" {
  echo holder > "$SANDBOX/holder"
  run "$SUBJECT" step
  assert_success
  assert_output 'kept: ledger refreshed'
  "$SUBJECT" step; "$SUBJECT" step; "$SUBJECT" step
  assert_equal "$(kept_files)" 'ledger.out ledger_json.out rules.out rules_json.out '
  run "$SUBJECT" step
  assert_output ''
  assert_equal "$(runs)" 0
  assert_equal "$(hops)" 0
  rm "$SANDBOX/holder"
  touch "$SANDBOX/lease-unknown"
  run "$SUBJECT" step
  assert_output ''
  # NEGATIVE CONTROL: on the holder the same step keeps kpi
  rm "$SANDBOX/lease-unknown"
  run "$SUBJECT" step
  assert_output 'kept: kpi refreshed'
  assert_equal "$(runs)" 1
}

@test "a holder that refuses ssh makes kpi unreadable with the reason, and no local read runs (ar-10106)" {
  echo holder > "$SANDBOX/holder"
  touch "$SANDBOX/refused"
  printf '#!/bin/sh\nexit 0\n' >"$SANDBOX/bin/ssh-add" && chmod +x "$SANDBOX/bin/ssh-add"
  run --separate-stderr "$SUBJECT" kpi
  assert_failure 2
  assert_output "unreadable: kpi answers on the fleet lease holder, and holder refuses this machine's ssh login (authorize this machine's key there: home-config authorized_keys_extra) (rc 255)"
  # --json: the line is on stderr, so a reader of stdout parses nothing it did not ask for
  run --separate-stderr "$SUBJECT" kpi --json
  assert_failure 2
  assert_output ''
  [[ $stderr == *"unreadable: kpi answers on the fleet lease holder"* ]]
  assert_equal "$(runs)" 0
}

@test "an option of the binary's own goes to a build of this checkout, and never to one that is older" {
  export SPLIT_BIN="$SANDBOX/split"
  mkdir -p "$SPLIT_BIN"
  printf '#!/bin/sh\necho "$*" >> "%s/split.log"\n[ "$1" != --version ] || exit $(cat "%s/skew")\necho "native $*"\n' "$SANDBOX" "$SANDBOX" > "$SPLIT_BIN/fleet-bench"
  chmod +x "$SPLIT_BIN/fleet-bench"
  echo 0 > "$SANDBOX/skew"
  run -0 "$SUBJECT" ledger --check
  assert_output "native ledger --check"
  echo 3 > "$SANDBOX/skew"
  : > "$SANDBOX/split.log"
  run -3 "$SUBJECT" ledger --check
  assert_equal "$(cat "$SANDBOX/split.log")" --version
}
