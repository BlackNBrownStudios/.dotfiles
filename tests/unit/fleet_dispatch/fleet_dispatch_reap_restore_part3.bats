#!/usr/bin/env bats
# The third part of fleet_dispatch_reap_restore.bats (see its header), split so CI shards can spread them: the whole file ran about 700 s on one core, past a pool shard's 10 min guard (PR run 47961421642, ar-8167).
# The fixtures and setup they share are in common.bash beside it.
# shard-seconds: 162 (measured, PR run 47961421642 and main run 47749452614; tests/shard.sh reads it until main's table lists this file)

load 'common'

# 2026-11-18: 11 sandboxed glm canaries on razer-laptop ended in two minutes, and the shared opencode log had
# rotated past them before anyone read it, so none could be called fault or weakness (ar-4133).
@test "run-log: the lines of the harness's opencode log the run claiming the session wrote, and none of another run's (negative control)" {
  jq -n --arg d "$SANDBOX/oc-h" '{harnesses: {h: {launcher: "opencode", sandbox: "fleet", config_dir: $d}}}' > "$SANDBOX/harnesses.json"
  HARNESSES="$SANDBOX/harnesses.json"
  run_log() { DISPATCH_HARNESSES="$HARNESSES" "$REPO_ROOT/.local/bin/fleet-dispatch" run-log "$@"; }
  mkdir -p "$SANDBOX/oc-h/run/data/opencode/log"
  cat > "$SANDBOX/oc-h/run/data/opencode/log/opencode.log" <<'LOG'
timestamp=2026-11-18T09:00:00.000Z level=INFO run=aa11 message="cli starting" args="[\"run\",\"--session\",\"ses_evala\",\"--title\",\"x\"]"
timestamp=2026-11-18T09:00:01.000Z level=INFO run=bb22 message="cli starting" args="[\"run\",\"--session\",\"ses_evalb\"]"
timestamp=2026-11-18T09:00:02.000Z level=ERROR run=aa11 message="provider error" cause="402 budget"
timestamp=2026-11-18T09:00:03.000Z level=INFO run=bb22 message="session.idle"
LOG
  run run_log h ses_evala
  assert_success
  assert_equal "${#lines[@]}" 2
  assert_line --index 1 --partial 'run=aa11 message="provider error"'
  refute_output --partial 'run=bb22'
  # A session id that is a prefix of another's claims no run of it.
  run run_log h ses_eval
  assert_output ''
  run run_log h ses_evala ses_evalb
  assert_equal "${#lines[@]}" 4
  # A start line with no run= field claims no run, so lines with none are not pulled in.
  printf '%s\n' 'level=INFO message="cli starting" args="[\"run\",\"--session\",\"ses_evalc\"]"' 'level=INFO message="no run here"' >> "$SANDBOX/oc-h/run/data/opencode/log/opencode.log"
  run run_log h ses_evalc
  assert_success
  assert_output ''
  # A harness with no run dir, or no log yet, prints nothing; an id that is not one is refused.
  run run_log nope ses_evala
  assert_success
  assert_output ''
  rm "$SANDBOX/oc-h/run/data/opencode/log/opencode.log"
  run run_log h ses_evala
  assert_success
  assert_output ''
  run run_log h 'ses;rm'
  assert_failure 2
}

# 2026-11-19: opencode-go's 5h budget ran out in one burst and 8 canary and trainee runs died at their first message (ar-3778).
@test "provider hold: a run that ended on a provider refusal holds its source until the harness's hold_min after its end; a source it does not name is open" {
  oc_end_item ses_evalh 'error|provider.rate-limit'
  harness_set() { jq "$@" "$HARNESSES" > "$SANDBOX/h.tmp" && mv "$SANDBOX/h.tmp" "$HARNESSES"; }
  harness_set '.harnesses.go.provider_hold_min = 300 | .harnesses.nim = {launcher: "opencode", source: "nim", end_classifier: "opencode", timeout_min: 120, models: {glm: "nim (glm)"}}'
  run cmd_reap
  run provider_hold_scan
  run provider_hold_why go
  assert_success
  assert_output --partial 'a run on go ended on a provider refusal, so it takes no start until'
  # The window is the harness's own: 300 minutes after the end, not the 60 of the default.
  until=$(awk -F'\t' '$2 == "go" { print $3 }' "$PROVIDER_ENDS")
  [ "$until" -gt $(( $(date +%s) + 290 * 60 )) ] || fail "the hold ends at $until, short of the 300 minutes the harness names"
  # One row a run, not a slug: a requeued item runs under a new session id and is read again.
  assert_equal "$(awk -F'\t' '$2 == "go" { print $1 }' "$PROVIDER_ENDS")" "oc@ses_evalh"
  run provider_hold_why nim
  assert_failure
  # The ledger already knows the run: a scan reads its end once.
  rm -f "$HOME/.local/share/opencode/opencode.db"
  provider_hold_scan
  run provider_hold_why go
  assert_success
}

@test "provider hold: a run that ended on its own, or on a timeout, holds nothing (negative control), and a hold past its window lifts" {
  oc_end_item ses_evals 'stop'
  run cmd_reap
  provider_hold_scan
  run provider_hold_why go
  assert_failure
  assert_equal "$(awk -F'\t' '{ print $2 " " $3 }' "$PROVIDER_ENDS")" "go 0"
  mkdir -p "${PROVIDER_ENDS%/*}"
  printf 'old-run\tgo\t%s\n' "$(( $(date +%s) - 60 ))" > "$PROVIDER_ENDS"
  run provider_hold_why go
  assert_failure
  printf 'old-run\tgo\t%s\n' "$(( $(date +%s) + 600 ))" > "$PROVIDER_ENDS"
  run provider_hold_why go
  assert_success
}

# 2026-11-26: 9 ocfree trainee runs ended on a provider refusal with no hold: a reject puts the item on claude, so the scan never read it (ar-4264).
@test "provider hold: a trainee run sent back on a provider end holds the trainee's source, so the floor start is refused; a claude run's own end holds nothing (negative control)" {
  jq -n '{harnesses: {go: {launcher: "opencode", source: "go", end_classifier: "opencode", provider_hold_min: 300, timeout_min: 120, models: {glm: "go (glm-5.3)"}}}}' > "$SANDBOX/harnesses.json"
  HARNESSES="$SANDBOX/harnesses.json"
  started_item tr lab:game-agent-1 run '' human queued
  # sessions is no settable field (agent-queue claim writes it), so the test writes the front-matter line itself.
  tr_sessions() { f=$(qitem queued tr); sed -i '/^sessions: /d' "$f"; sed -i "s/^agent: .*\$/&\nsessions: $1/" "$f"; }
  agent-queue set tr trainee=go:glm end_reason=provider "ladder_provider_end=$(date -u +%FT%TZ)" >/dev/null; tr_sessions ses_evalt
  provider_hold_scan
  run provider_hold_why go
  assert_success
  assert_output --partial 'a run on go ended on a provider refusal, so it takes no start until'
  until=$(awk -F'\t' '$2 == "go" { print $3 }' "$PROVIDER_ENDS")
  [ "$until" -gt $(( $(date +%s) + 290 * 60 )) ] || fail "the hold ends at $until, short of the 300 minutes the harness names"
  TRAINEE_CONF='{"candidates":[{"harness":"go","model":"glm"}]}' run ladder_open_why go
  assert_failure
  assert_output --partial 'go: a run on go ended on a provider refusal'
  # A claude run after the trainee (a second session) that ended on its own provider fault is not the trainee source's refusal.
  rm -f "$PROVIDER_ENDS"
  agent-queue set tr ladder_provider_end= >/dev/null; tr_sessions "ses_evalt 6943f7d6-0cd9-409e-83ca-054eab88f04a"
  provider_hold_scan
  run provider_hold_why go
  assert_failure
  # A claude run alone (no ladder session, a uuid one) after a trainee that claimed none holds nothing either.
  rm -f "$PROVIDER_ENDS"
  tr_sessions 6943f7d6-0cd9-409e-83ca-054eab88f04a
  provider_hold_scan
  run provider_hold_why go
  assert_failure
  # A direct run sent back on a provider end holds its source like a trainee's.
  rm -f "$PROVIDER_ENDS"
  agent-queue set tr trainee= direct=go:glm end_reason=provider "ladder_provider_end=$(date -u +%FT%TZ)" >/dev/null; tr_sessions ses_evald
  provider_hold_scan
  run provider_hold_why go
  assert_success
  # A trainee item sent back on a non-provider end holds nothing.
  rm -f "$PROVIDER_ENDS"
  agent-queue set tr direct= trainee=go:glm end_reason=timeout ladder_provider_end= >/dev/null; tr_sessions ses_evalt
  provider_hold_scan
  run provider_hold_why go
  assert_failure
}

# 2026-12-16: ar-10063's glm trainee ended on a provider refusal and a kick restarted the row on claude 3 minutes later,
# before any pass read it queued; the start cleared its end_reason, so no hold was written (ar-11966).
@test "provider hold: a trainee provider end holds its source after the row is re-run on claude, once, from its ladder_provider_end stamp" {
  jq -n '{harnesses: {go: {launcher: "opencode", source: "go", end_classifier: "opencode", provider_hold_min: 300, timeout_min: 120, models: {glm: "go (glm-5.3)"}}}}' > "$SANDBOX/harnesses.json"
  HARNESSES="$SANDBOX/harnesses.json"
  started_item tr lab:game-agent-1 run '' human queued
  ended=$(date -u -d '-10 minutes' +%FT%TZ)
  agent-queue set tr trainee=go:glm end_reason=provider "ladder_provider_end=$ended" >/dev/null
  # The re-run on claude: the start clears end_reason, and the claude session follows the trainee's.
  agent-queue move tr running >/dev/null
  f=$(qitem running tr); sed -i '/^sessions: /d' "$f"; sed -i 's/^agent: .*$/&\nsessions: ses_evalt 6943f7d6-0cd9-409e-83ca-054eab88f04a/' "$f"
  assert_equal "$(qfield "$f" end_reason)" ''
  : > "$FLEET_DISPATCH_JOURNAL"
  provider_hold_scan
  assert_equal "$(wc -l < "$PROVIDER_ENDS")" 1
  IFS=$'\t' read -r key src until < "$PROVIDER_ENDS"
  assert_equal "$key $src" "tr@$ended go"
  # Held from the end, not from the scan: 300 minutes after the stamp.
  assert_equal "$until" "$(( $(date -d "$ended" +%s) + 300 * 60 ))"
  grep -q "^provider hold: tr ended on a provider refusal, so go takes no start until" "$FLEET_DISPATCH_JOURNAL" || fail "no hold line: $(cat "$FLEET_DISPATCH_JOURNAL")"
  # A second pass reads the run once: one row, no second line.
  provider_hold_scan
  assert_equal "$(wc -l < "$PROVIDER_ENDS")" 1
  assert_equal "$(grep -c '^provider hold: ' "$FLEET_DISPATCH_JOURNAL")" 1
  run provider_hold_why go
  assert_success
}

@test "provider hold: a hold still standing survives a scan that reads no queue, and ladder_open_why turns the harness away" {
  mkdir -p "${PROVIDER_ENDS%/*}"
  printf 'gone-run\tgo\t%s\n' "$(( $(date +%s) + 600 ))" > "$PROVIDER_ENDS"
  jq -n '{harnesses: {go: {launcher: "opencode", source: "go", end_classifier: "opencode", timeout_min: 120, models: {glm: "go (glm-5.3)"}}}}' > "$SANDBOX/harnesses.json"
  HARNESSES="$SANDBOX/harnesses.json"
  stub agent-queue 'exit 1'
  provider_hold_scan
  run provider_hold_why go
  assert_success
  TRAINEE_CONF='{"candidates":[{"harness":"go","model":"glm"}]}' run ladder_open_why go
  assert_failure
  assert_output --partial 'go: a run on go ended on a provider refusal'
}

@test "reap: an opencode run that finished its turn and never closed is stopped, failed and still reported to model-lane (negative control)" {
  oc_end_item ses_evals 'stop'
  run cmd_reap
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-oc.md)
  assert_equal "$(qfield "$f" status) $(qfield "$f" end_reason)" 'failed stopped'
  run grep -F 'model-lane outcome' "$NOTES_FIXTURE/calls.log"
  assert_output 'model-lane outcome r-oc failed --why the run ended before it closed the item (end stopped) --cause close'
}

@test "reap: an opencode run killed mid-work is a cut, or a timeout once the launcher's timeout has run; a provider fault is provider; a request the provider rejects is stopped" {
  local reason
  for spec in 'tool-calls|-|600|cut' 'tool-calls|-|7100|timeout' '-|aborted|600|cut' 'error|provider.rate-limit|60|provider' 'error|provider.error|60|provider' 'error|provider.internal|60|provider' 'error|provider.transport|60|provider' 'error|provider.go-limit|60|provider' 'error|provider.invalid-request|60|stopped' 'error|provider.invalid-output|60|stopped' 'error|provider.unheard-of|60|stopped'; do
    IFS='|' read -r finish etype secs reason <<<"$spec"
    rm -rf "$AGENT_QUEUE_DIR/done" "$AGENT_QUEUE_DIR/queued"
    oc_end_item ses_evalk "$finish|$etype" "$secs"
    run cmd_reap
    # A provider refusal goes back to the queue behind its source's hold (settle_provider, ar-3463); the rest fail.
    assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-oc.md "$AGENT_QUEUE_DIR"/queued/*-oc.md 2>/dev/null)" end_reason)" "$reason"
  done
}

@test "reap: an opencode item whose newest session never got a model reply reads its older session" {
  oc_end_item ses_evalo 'error|provider.auth'
  sqlite3 "$OC_DB" "INSERT INTO session_message VALUES ('m9', 'ses_evalnew', 'user', 1, 1794200100000, 1794200100000, '{}')"
  agent-queue claim oc --sid ses_evalnew >/dev/null
  run cmd_reap
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-oc.md)" end_reason)" refused
}

# 2026-12-22: 3% of the reads of a running lane's DB hit a writer's lock, and the run's end reason was lost (ar-11237).
@test "reap: an opencode DB a writer holds locked is waited for, and the run's end reason is kept" {
  local real
  real=$(command -v sqlite3)
  oc_end_item ses_evall 'error|provider.auth'
  # A writer holds the DB until it reads COMMIT from its fifo.
  mkfifo "$SANDBOX/writer" "$SANDBOX/held"
  "$real" "$OC_DB" < "$SANDBOX/writer" > "$SANDBOX/held" 3>&- &
  exec 8> "$SANDBOX/writer"
  printf 'BEGIN EXCLUSIVE;\n.print held\n' >&8
  read -r -t 20 < "$SANDBOX/held"
  # NEGATIVE CONTROL: a read that does not wait is refused.
  run "$real" -readonly "$OC_DB" 'SELECT count(*) FROM session_message'
  assert_failure
  assert_output --partial 'database is locked'
  # The writer commits only once the reader under test has opened the DB and then sleeps in its busy wait, or
  # is gone for want of one. No event tells that a process went to sleep, so its state is read until it
  # does; the reader's own timeout bounds the loop.
  stub sqlite3 "[ ! -e '$SANDBOX/read' ] || exec '$real' \"\$@\"
    : > '$SANDBOX/read'
    exec 9< <(inotifywait -t 20 -e open '$OC_DB' 2>&1)
    grep -qm1 'Watches established' <&9
    '$real' \"\$@\" & pid=\$!
    cat <&9 > /dev/null
    while read -r l < /proc/\$pid/stat && [[ \$l != *') S '* ]]; do :; done 2>/dev/null
    echo 'COMMIT;' 1<> '$SANDBOX/writer'
    wait \$pid"
  run cmd_reap
  exec 8>&-
  [ -e "$SANDBOX/read" ] || fail 'the reap never read the DB'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-oc.md)" end_reason)" refused
}

@test "reap: an opencode item whose sessions are in no database close failed with end_reason stopped, the read found nothing (ar-8380)" {
  oc_end_item ses_evalx 'stop'
  sqlite3 "$OC_DB" "UPDATE session_message SET session_id = 'ses_elsewhere'"   # its session is in no database
  agent-queue claim oc --sid ses_nothere >/dev/null
  run cmd_reap
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-oc.md)" end_reason)" stopped
}

@test "reap: a Claude item, and a Codex item whose rollout is missing, close failed with end_reason stopped, the read found nothing (ar-8380)" {
  started_item cl lab:game-agent-2 run
  agent-queue set cl lane_run=r-cl >/dev/null
  codex_end_item th-none '{"type":"task_complete","error":null}'
  rm -f "$HOME"/.codex/sessions/2026/11/09/*   # the thread the item names has no rollout
  run cmd_reap
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-cl.md)" end_reason)" stopped
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-cx.md)" end_reason)" stopped
}

