#!/usr/bin/env bats
# agent-web-exit: agent-web.service's ExecStartPre and ExecStopPost append one JSON line per start and
# stop to the unit's record in the unit-exits store, a stop with the reason a planner left in the unit's
# stop-reason file (the machine's runtime dir, .local/lib/unit-stop-reason.sh).

setup() {
  bats_require_minimum_version 1.5.0
  load '../vendor/bats-support/load'
  load '../vendor/bats-assert/load'
  load '../helpers/sandbox'
  sandbox_init
  BIN="$REPO_ROOT/.local/bin/agent-web-exit"
  LOG="$HOME/.agent/unit-exits/agent-web.service.jsonl"
  REASON="$XDG_RUNTIME_DIR/unit-stop-reason/agent-web.service"
  unset SERVICE_RESULT EXIT_CODE EXIT_STATUS AGENT_WEB_EXITS AGENT_WEB_UNIT UNIT_STOP_REASON_DIR
}

# last <jq filter> -> the filter applied to the record's last line
last() { tail -n 1 "$LOG" | jq -c "$1"; }

# journal <message>...: a journalctl stub that prints each message as one `-o json` entry a second apart
# from 2026-12-28T18:21:28Z, and logs its arguments to $SANDBOX/journal.args.
journal() {
  local t=1798482088 m
  : >"$SANDBOX/journal.out"
  for m in "$@"; do
    jq -nc --arg m "$m" --arg t "${t}000000" '{__REALTIME_TIMESTAMP: $t, MESSAGE: $m}' >>"$SANDBOX/journal.out"
    t=$((t + 1))
  done
  printf '#!/bin/sh\nprintf "%%s\\n" "$*" >>"%s/journal.args"\ncat "%s/journal.out"\n' "$SANDBOX" "$SANDBOX" >"$SANDBOX/bin/journalctl"
  chmod +x "$SANDBOX/bin/journalctl"
}

@test "start appends one start line" {
  run "$BIN" start
  assert_success
  assert_equal "$(wc -l <"$LOG")" 1
  assert_equal "$(last '[.event, (.at | test("^[0-9-]+T[0-9:]+Z$")), .host]')" "[\"start\",true,\"$(uname -n | cut -d. -f1)\"]"
}

@test "a planned stop records systemd's result and the planner's reason, and removes the reason file" {
  mkdir -p "${REASON%/*}"
  printf 'autopull: new agent-web\nsecond line\n' >"$REASON"
  SERVICE_RESULT=success EXIT_CODE=killed EXIT_STATUS=TERM run "$BIN" stop
  assert_success
  assert_equal "$(last '[.event, .result, .code, .status, .reason]')" '["stop","success","killed","TERM","autopull: new agent-web"]'
  assert [ ! -e "$REASON" ]
}

@test "an unplanned kill -9 records result signal and a null reason" {
  SERVICE_RESULT=signal EXIT_CODE=killed EXIT_STATUS=KILL run "$BIN" stop
  assert_success
  assert_equal "$(last '[.result, .code, .status, .reason]')" '["signal","killed","KILL",null]'
}

@test "an OOM kill records result oom-kill" {
  SERVICE_RESULT=oom-kill EXIT_CODE=killed EXIT_STATUS=KILL run "$BIN" stop
  assert_success
  assert_equal "$(last '[.result, .reason]')" '["oom-kill",null]'
}

@test "a stop run outside systemd records nulls, and the next stop does not reuse a consumed reason" {
  mkdir -p "${REASON%/*}"
  echo 'fleet-lease: b does not hold the fleet lease' >"$REASON"
  "$BIN" stop
  run "$BIN" stop
  assert_success
  assert_equal "$(jq -c '[.result, .code, .status, .reason]' "$LOG")" \
    "$(printf '%s\n' '[null,null,null,"fleet-lease: b does not hold the fleet lease"]' '[null,null,null,null]')"
}

@test "another unit's reason file is not read" {
  mkdir -p "${REASON%/*}"
  echo 'autopull: new hub' >"${REASON%/*}/hub.service"
  run "$BIN" stop
  assert_equal "$(last .reason)" null
  assert [ -e "${REASON%/*}/hub.service" ]
}

@test "a reason older than REASON_SECS is a planned stop that never reached the unit: dropped unread" {
  mkdir -p "${REASON%/*}"
  echo 'fleet-lease: a does not hold the fleet lease' >"$REASON"
  touch -d "@$(( $(date +%s) - 301 ))" "$REASON"
  SERVICE_RESULT=oom-kill run "$BIN" stop
  assert_success
  assert_equal "$(last '[.result, .reason]')" '["oom-kill",null]'
  assert [ ! -e "$REASON" ]
}

@test "a start the unit's ExecCondition skipped is not recorded, and drops the reason file so a later crash is not labelled with it" {
  mkdir -p "${REASON%/*}"
  echo 'autopull: new agent-web' >"$REASON"
  SERVICE_RESULT=exec-condition run "$BIN" stop
  assert_success
  assert [ ! -e "$LOG" ]
  assert [ ! -e "$REASON" ]
  SERVICE_RESULT=signal EXIT_CODE=killed EXIT_STATUS=KILL run "$BIN" stop
  assert_equal "$(last '[.result, .reason]')" '["signal",null]'
}

@test "a stop oomd killed before its ExecStopPost ran is written by the next start, from the journal" {
  journal 'agent-web: board refresh slow: 2526ms' \
    'agent-web.service: systemd-oomd killed 77 process(es) in this unit.' \
    'agent-web.service: Main process exited, code=killed, status=9/KILL' \
    "agent-web.service: Failed with result 'signal'."
  "$BIN" start
  run "$BIN" start
  assert_success
  assert_equal "$(jq -c '.event' "$LOG" | tr '\n' ' ')" '"start" "stop" "start" '
  assert_equal "$(jq -c 'select(.event == "stop") | [.at, .result, .code, .status, .reason, .oomd_killed, .via]' "$LOG")" \
    '["2026-12-28T18:21:31Z","signal","killed","KILL",null,77,"journal"]'
  first=$(jq -rn 'first(inputs | select(.event == "start") | .at)' "$LOG")
  assert_equal "$(cat "$SANDBOX/journal.args")" "--user -u agent-web.service --since @$(jq -rn --arg a "$first" '$a | fromdate') -o json --output-fields=MESSAGE --no-pager -q"
}

@test "a stop that exited is read with its number, and only the last stop since the start is written" {
  journal 'agent-web.service: Main process exited, code=killed, status=9/KILL' \
    "agent-web.service: Failed with result 'signal'." \
    'agent-web.service: Main process exited, code=exited, status=1/FAILURE' \
    "agent-web.service: Failed with result 'exit-code'."
  "$BIN" start
  "$BIN" start
  assert_equal "$(jq -c 'select(.event == "stop") | [.result, .code, .status, .oomd_killed]' "$LOG")" '["exit-code","exited","1",null]'
}

@test "a loop of oomd kills read from the journal folds into one counted stop, as a recorded loop does" {
  journal 'agent-web.service: systemd-oomd killed 25 process(es) in this unit.' \
    "agent-web.service: Failed with result 'signal'."
  for _ in 1 2 3 4; do "$BIN" start; done
  assert_equal "$(jq -c '.event' "$LOG" | tr '\n' ' ')" '"start" "stop" "start" '
  assert_equal "$(jq -c 'select(.event == "stop") | [.count, .via, .oomd_killed]' "$LOG")" '[3,"journal",25]'
}

@test "a crash the journal holds no stop for stays a start after a start, the record's missed stop" {
  journal 'agent-web: listening on 0.0.0.0:8790'
  "$BIN" start
  "$BIN" start
  assert_equal "$(jq -c '.event' "$LOG" | tr '\n' ' ')" '"start" "start" '
}

@test "a recorded stop leaves the journal unread, and another host's start is not this host's" {
  journal "agent-web.service: Failed with result 'signal'."
  "$BIN" start
  SERVICE_RESULT=success EXIT_CODE=exited EXIT_STATUS=0 "$BIN" stop
  printf '%s\n' '{"at":"2026-12-28T18:00:00Z","host":"other","event":"start"}' >>"$LOG"
  "$BIN" start
  assert [ ! -e "$SANDBOX/journal.args" ]
  assert_equal "$(jq -c 'select(.via)' "$LOG")" ''
}

@test "a restart loop of 20 identical failures is one stop line with a count, dated from the first" {
  for _ in $(seq 1 20); do
    "$BIN" start
    SERVICE_RESULT=exit-code EXIT_CODE=exited EXIT_STATUS=1 "$BIN" stop
  done
  "$BIN" start
  assert_equal "$(jq -c '.event' "$LOG" | tr '\n' ' ')" '"start" "stop" "start" '
  assert_equal "$(jq -c 'select(.event == "stop") | [.result, .code, .status, .reason, .count, (.last | type)]' "$LOG")" \
    '["exit-code","exited","1",null,20,"string"]'
  assert_equal "$(ls -A "${LOG%/*}")" 'agent-web.service.jsonl'
}

@test "a different failure, or a stop that succeeded, starts a new line instead of folding" {
  "$BIN" start
  SERVICE_RESULT=exit-code EXIT_CODE=exited EXIT_STATUS=1 "$BIN" stop
  "$BIN" start
  SERVICE_RESULT=exit-code EXIT_CODE=exited EXIT_STATUS=2 "$BIN" stop
  "$BIN" start
  SERVICE_RESULT=success EXIT_CODE=killed EXIT_STATUS=TERM "$BIN" stop
  "$BIN" start
  SERVICE_RESULT=success EXIT_CODE=killed EXIT_STATUS=TERM "$BIN" stop
  assert_equal "$(wc -l <"$LOG")" 8
  assert_equal "$(jq -c 'select(.count)' "$LOG")" ''
}

@test "a record it cannot write never fails the unit: exit 0, the cause on stderr" {
  mkdir -p "$HOME/.agent"
  : >"$HOME/.agent/unit-exits"
  run --separate-stderr "$BIN" start
  assert_success
  assert_equal "$output" ""
  [[ "$stderr" == *"so this start is not recorded"* ]]
}

@test "the record keeps its last 500 lines" {
  mkdir -p "${LOG%/*}"
  for i in $(seq 1 500); do printf '{"n":%s}\n' "$i"; done >"$LOG"
  run "$BIN" start
  assert_success
  assert_equal "$(wc -l <"$LOG")" 500
  assert_equal "$(head -n 1 "$LOG")" '{"n":2}'
  assert_equal "$(last .event)" '"start"'
}

@test "negative control: an unknown verb writes nothing and exits 2" {
  run -2 "$BIN" restart
  assert_output --partial 'usage'
  assert [ ! -e "$LOG" ]
}
