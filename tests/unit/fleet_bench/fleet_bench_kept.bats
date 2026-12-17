#!/usr/bin/env bats
# fleet-bench's kept reads (kept.sh): kpi, rules and ledger, plain or --json, answer from their last run (ar-7988).
# A stub fleet-bench sources kept.sh over one cmd_kpi that counts its runs and prints $SANDBOX/kpi.src, so each
# case says how many times the read ran; setsid is a stub that logs each start and runs the refresh behind in the
# foreground, so the test reads its result with no wait. The wiring in fleet-bench's main: consolidation_ledger.bats.
# shard-seconds: 10 (an estimate: nine stub cases, about 1 s a test)

setup() {
  load '../../vendor/bats-support/load'
  load '../../vendor/bats-assert/load'
  load '../../helpers/sandbox'
  sandbox_init basic
  export BENCH_KEPT_MAX_S=86400 BENCH_KEPT_FRESH_S=600 BENCH_KEPT_WAIT_S=5 BENCH_KEPT_KEEP_S=21600
  export BENCH_KEPT_DIR="$SANDBOX/kept" KEPT_SRC="$SANDBOX/kpi.src" KEPT_RUNS="$SANDBOX/kpi.runs" KEPT_FAIL="$SANDBOX/kpi.fail"
  mkdir -p "$SANDBOX/kept-bin"
  SUBJECT="$SANDBOX/kept-bin/fleet-bench"
  cat > "$SUBJECT" <<EOF
#!/usr/bin/env bash
BENCH_BIN=\$(dirname "\$0")
say() { printf '%s\n' "\$*" >&2; }
. "$REPO_ROOT/.local/src/fleet-bench/kept.sh"
cmd_kpi() { echo "\$*" >> "\$KEPT_RUNS"; [ ! -e "\$KEPT_FAIL" ] || { echo broken; return 3; }; cat "\$KEPT_SRC"; }
cmd_ledger() { echo "ledger \$*" >> "\$KEPT_RUNS"; echo ledger; }
cmd_rules() { echo "rules \$*" >> "\$KEPT_RUNS"; echo rules; }
[ "\$1" != step ] || { kept_step; exit; }
verb=\$1; shift; kept "\$verb" "\$@"
EOF
  printf '#!/usr/bin/env bash\necho "$*" >> "%s"\n[ "$1" != -f ] || shift\nexec "$@"\n' "$SANDBOX/setsid.log" > "$SANDBOX/bin/setsid"
  chmod +x "$SUBJECT" "$SANDBOX/bin/setsid"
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

# age_all <touch -d date>: every one of the six kept reads written, dated then
age_all() {
  local f
  for f in kpi kpi_json ledger ledger_json rules rules_json; do echo "$f" > "$BENCH_KEPT_DIR/$f.out"; touch -d "$1" "$BENCH_KEPT_DIR/$f.out"; done
}

@test "the sampler's step refreshes the oldest kept read past BENCH_KEPT_KEEP_S, one a pass, a read never kept first, and none while all are younger (ar-10065)" {
  mkdir -p "$BENCH_KEPT_DIR"
  age_all '-1 hour'
  rm "$BENCH_KEPT_DIR/rules_json.out"
  touch -d '-30 hours' "$BENCH_KEPT_DIR/ledger.out"
  run "$SUBJECT" step
  assert_success
  assert_equal "$(cat "$KEPT_RUNS")" 'rules --json'
  assert_equal "$(cat "$BENCH_KEPT_DIR/rules_json.out")" rules
  run "$SUBJECT" step
  assert_equal "$(cat "$KEPT_RUNS")" $'rules --json\nledger '
  assert_equal "$(cat "$BENCH_KEPT_DIR/ledger.out")" ledger
  run "$SUBJECT" step
  assert_success
  assert_equal "$(runs)" 2
  [ ! -e "$SANDBOX/setsid.log" ] || fail "the step detached its refresh: $(cat "$SANDBOX/setsid.log")"
}

@test "the sampler's step skips a read whose lock a refresh holds, says a failed refresh once, and keeps the last read; BENCH_KEPT_MAX_S=0 runs none" {
  mkdir -p "$BENCH_KEPT_DIR"
  age_all '-1 hour'
  touch -d '-7 hours' "$BENCH_KEPT_DIR/kpi.out"
  exec 8>"$BENCH_KEPT_DIR/kpi.out.lock"
  flock 8
  run "$SUBJECT" step
  exec 8>&-
  assert_success
  assert_equal "$(runs)" 0
  touch "$KEPT_FAIL"
  run "$SUBJECT" step
  assert_success
  assert_output --partial "kept: the refresh of fleet-bench kpi failed"
  assert_equal "$(cat "$BENCH_KEPT_DIR/kpi.out")" kpi
  assert_equal "$(cat "$BENCH_KEPT_DIR/kpi.out.err")" broken
  exec 8>"$BENCH_KEPT_DIR/kpi.out.lock"
  flock 8
  run "$SUBJECT" step
  exec 8>&-
  assert_success
  refute_output --partial "failed"
  assert_equal "$(runs)" 1
  BENCH_KEPT_MAX_S=0 run "$SUBJECT" step
  assert_equal "$(runs)" 1
}
