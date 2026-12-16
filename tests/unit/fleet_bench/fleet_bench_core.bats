#!/usr/bin/env bats
# fleet-bench, shared readers (lib/core.sh): the with_reads cache and par_go section order.
# One of the tests/unit/fleet_bench/*.bats files; the setup and fixtures they share are in common.bash.
# shard-seconds: 3 (estimated at 0.9 s a test, the rate the old fleet_bench_reports.bats measured; tests/shard.sh reads it until main's table lists this file)

load 'common'

@test "read cache: under with_reads each distinct command runs once, a failed read is tried again, and outside one it always runs" {
  source "$SUBJECT_SRC"
  n="$SANDBOX/calls"
  counted() { echo "$*" >> "$n"; [ "$1" != fail ] || { [ -e "$n.failed" ] && echo ok-now && return 0; : > "$n.failed"; return 3; }; echo "out $*"; }
  reads() {
    bench_read counted a b; bench_read counted a b; bench_read counted "a b"
    bench_read counted fail; echo "rc $?"; bench_read counted fail; echo "rc $?"
    echo "cache $BENCH_READ_CACHE" > "$SANDBOX/dir"
  }
  run with_reads reads
  assert_success
  assert_output "$(printf 'out a b\nout a b\nout a b\nrc 3\nok-now\nrc 0')"
  run cat "$n"
  assert_output "$(printf 'a b\na b\nfail\nfail')"
  [ ! -e "$(cut -d' ' -f2 "$SANDBOX/dir")" ]
  : > "$n"
  bench_read counted a >/dev/null; bench_read counted a >/dev/null
  [ "$(wc -l < "$n")" -eq 2 ]
}

@test "read cache: bench_read --once keeps a failure for the scope, status and all, and a new scope runs it again (ar-9142)" {
  source "$SUBJECT_SRC"
  n="$SANDBOX/calls"
  counted() { echo "$*" >> "$n"; echo partial; return 4; }
  reads() { bench_read --once counted x; echo "rc $?"; bench_read --once counted x; echo "rc $?"; }
  run with_reads reads
  assert_output "$(printf 'partial\nrc 4\npartial\nrc 4')"
  run cat "$n"
  assert_output 'x'
  # a later fleet-bench call is a new scope: it tries the read again
  run with_reads reads
  [ "$(wc -l < "$n")" -eq 2 ]
  # a plain read of the same line that succeeds clears the kept failure
  : > "$n"
  ok() { echo "$*" >> "$n"; [ -e "$n.second" ] || { : > "$n.second"; return 4; }; echo fine; }
  reads() { bench_read --once ok y >/dev/null; bench_read ok y; bench_read --once ok y; echo "rc $?"; }
  run with_reads reads
  assert_output "$(printf 'fine\nfine\nrc 0')"
  [ "$(wc -l < "$n")" -eq 2 ]
}

@test "queue views: in a chain count every view but a --keys, --date or older one is cut from one listing by list_files' rule (ar-9440)" {
  source "$SUBJECT_SRC"
  local today d3 d8 d10
  today=$(date +%F) d3=$(date -d '3 days ago' +%F) d8=$(date -d '8 days ago' +%F) d10=$(date -d '10 days ago' +%F)
  n="$SANDBOX/calls"
  {
    jq -cn '{slug: "q", state: "queued", file: "/q/queued/q.md"}'
    jq -cn '{slug: "r", state: "running", file: "/q/running/r.md"}'
    for p in "d0 $today" "d3 $d3" "d8 $d8"; do jq -cn --arg s "${p% *}" --arg d "${p#* }" '{slug: $s, state: "done", file: "/q/done/\($d)/\($s).md"}'; done
  } > "$SANDBOX/listing"
  # the shared listing serves the fixture; any other list says it ran on its own
  cat > "$SANDBOX/bin/agent-queue" <<EOF
#!/usr/bin/env bash
echo "\$*" >> "$n"
if [ "\$*" = "list --json --cached --state all --since $d8" ]; then cat "$SANDBOX/listing"; else jq -cn --arg s "own \$*" '{slug: \$s}'; fi
EOF
  chmod +x "$SANDBOX/bin/agent-queue"
  slugs() { bench_read queue_view "$@" | jq -r .slug | paste -sd' '; }
  views() {
    slugs --state active; slugs --state all; slugs --state done --brief --since "$d3"; slugs --state all --since "$d8"
    slugs --state done --since "$d10"; slugs --state done --keys slug --since "$d3"; slugs --state done --date "$d3"
  }
  BENCH_QUEUE_SINCE=$d8 run with_reads views
  assert_success
  assert_output "$(printf '%s\n' 'q r' 'q r d0' 'd0 d3' 'q r d0 d3 d8' "own list --json --cached --state done --since $d10" "own list --json --cached --state done --keys slug --since $d3" "own list --json --cached --state done --date $d3")"
  run cat "$n"
  assert_output "$(printf '%s\n' "list --json --cached --state all --since $d8" "list --json --cached --state done --since $d10" "list --json --cached --state done --keys slug --since $d3" "list --json --cached --state done --date $d3")"
  # NEGATIVE CONTROL: outside a chain count each view lists on its own
  : > "$n"
  run with_reads views
  [ "$(grep -c -- '--state all --since' "$n")" -eq 1 ] && [ "$(wc -l < "$n")" -eq 7 ]
  # a done item with no file fails the read rather than drop out of every window
  jq -cn '{slug: "x", state: "done"}' >> "$SANDBOX/listing"
  BENCH_QUEUE_SINCE=$d8 run with_reads bench_read queue_view --state all
  assert_failure
  # chain_share lists back to the oldest day the reds and the done links read
  show() { echo "$BENCH_QUEUE_SINCE"; }
  REDS_DAYS=7 CHAIN_DAYS=7 run chain_share "$T0" show
  assert_output "$(date -d "@$((T0 - 8 * 86400))" +%F)"
  REDS_DAYS=12 run chain_share "$T0" show
  assert_output "$(date -d "@$((T0 - 12 * 86400))" +%F)"
}

@test "outcomes: the newest string session's line, in session order, cut to keep; a store the binary cannot read fails the reader" {
  source "$SUBJECT_SRC"
  export BENCH_OUTCOMES_DIR="$SANDBOX/outcomes"
  mkdir -p "$BENCH_OUTCOMES_DIR/a" "$BENCH_OUTCOMES_DIR/b"
  printf '%s\n' '{"session_id":"s2","n":1,"cost_usd":1}' '{"n":0}' '{"session_id":"s1","n":1,"cost_usd":2}' > "$BENCH_OUTCOMES_DIR/a/2026-10.jsonl"
  printf '%s\n' '{"session_id":"s2","n":2,"cost_usd":3,"prs":[1]}' '{"session_id":7,"n":7}' '{"session_id":"7","n":8}' > "$BENCH_OUTCOMES_DIR/b/2026-10.jsonl"
  run outcomes_newest
  assert_output "$(printf '%s\n' '{"session_id":"7","n":8}' '{"session_id":"s1","n":1,"cost_usd":2}' '{"session_id":"s2","n":2,"cost_usd":3,"prs":[1]}')"
  run outcomes_newest "" '{session_id, n}'
  assert_output "$(printf '%s\n' '{"session_id":"7","n":8}' '{"session_id":"s1","n":1}' '{"session_id":"s2","n":2}')"
  printf '%s\n' '{"session_id":"s2"}' > "$SANDBOX/rows"
  run outcomes_newest "$SANDBOX/rows" '.n'
  assert_output "2"
  run outcomes_by_session '.prs // []'
  assert_output '{"7":[],"s1":[],"s2":[1]}'
  mkdir -p "$BENCH_OUTCOMES_DIR/c"
  printf '%s\n' '{"session_id":' > "$BENCH_OUTCOMES_DIR/c/2026-10.jsonl"
  run outcomes_newest "" '.n'
  assert_failure
  assert_output --partial "c/2026-10.jsonl: line 1: not JSON"
  run outcomes_by_session '.'
  assert_failure
  rm -r "$BENCH_OUTCOMES_DIR"/*
  run outcomes_newest
  assert_success
  assert_output ""
  run outcomes_by_session '.'
  assert_output '{}'
}

@test "read cache: with_reads nested joins the open cache and gives the caller its traps back" {
  source "$SUBJECT_SRC"
  inner() { echo "$BENCH_READ_CACHE"; }
  outer() { echo "$BENCH_READ_CACHE"; with_reads inner; }
  run with_reads outer
  assert_success
  [ "${lines[0]}" = "${lines[1]}" ]
  trap 'echo mine' TERM
  with_reads true
  run trap -p TERM
  assert_output "trap -- 'echo mine' SIGTERM"
  trap - TERM
}

@test "concurrent sections: par_go output prints in the caller's order, whichever section ends first" {
  source "$SUBJECT_SRC"
  mkfifo "$SANDBOX/gate"
  first() { read -r _ < "$SANDBOX/gate"; echo first; }
  second() { echo go > "$SANDBOX/gate"; echo second; }
  both() {
    local PAR PAR_PIDS s
    par_open; par_go 1 first; par_go 2 second; par_wait
    for s in 1 2; do cat "$PAR/$s"; done
  }
  run with_reads both
  assert_success
  assert_output "$(printf 'first\nsecond')"
}
