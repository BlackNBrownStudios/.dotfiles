#!/usr/bin/env bats
# The second part of fleet_dispatch_reap_restore.bats (see its header), split so CI shards can spread them: the whole file ran about 700 s on one core, past a pool shard's 10 min guard (PR run 47961421642, ar-8167).
# The fixtures and setup they share are in common.bash beside it.

load 'common'

@test "reap: a Codex run that hit its usage limit goes back to the queue with end_reason limit and model-lane files it unrated, the limit its cause" {
  codex_end_item th-lim '{"type":"task_complete","error":{"message":"x","codex_error_info":"usage_limit_exceeded"}}'
  run cmd_reap
  assert_output --partial 'requeued queue item cx (game-agent-1 ended: the plan'"'"'s usage limit)'
  [ -z "$(ls "$AGENT_QUEUE_DIR"/done/*/*-cx.md 2>/dev/null)" ] || fail "a limit end is not a failure"
  f=$(ls "$AGENT_QUEUE_DIR"/queued/*-cx.md)
  assert_equal "$(qfield "$f" end_reason) $(qfield "$f" session)" 'limit '
  assert_equal "$(qfield "$f" note)" "session game-agent-1 ended: the plan's usage limit; requeued (end_reason: limit)"
  run grep -F 'model-lane outcome' "$NOTES_FIXTURE/calls.log"
  assert_output 'model-lane outcome r-cx unrated --cause limit'
}

@test "reap: a Codex run its login refused (unauthorized) still fails: a requeue would only meet the same refusal (negative control)" {
  codex_end_item th-auth '{"type":"task_complete","error":{"codex_error_info":"unauthorized"}}'
  run cmd_reap
  assert_output --partial 'end_reason refused'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-cx.md)" status)" failed
}

@test "reap: a Codex run that ended its turn clean and never closed is stopped, still failed, and still reported to model-lane (negative control)" {
  codex_end_item th-stop '{"type":"task_complete","error":null}'
  run cmd_reap
  assert_output --partial 'end_reason stopped'
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-cx.md)
  assert_equal "$(qfield "$f" status) $(qfield "$f" end_reason)" 'failed stopped'
  run grep -F 'model-lane outcome' "$NOTES_FIXTURE/calls.log"
  assert_output 'model-lane outcome r-cx failed --why the run ended before it closed the item (end stopped) --cause close'
}

@test "reap: a Codex rollout cut mid-turn is a cut, or a timeout once the launcher's timeout has run; a provider error is provider; neither rates the model" {
  codex_end_item th-cut 'null' 600
  run cmd_reap
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-cx.md)" end_reason)" cut
  rm -rf "$AGENT_QUEUE_DIR/done"
  codex_end_item th-tmo 'null' 7100
  run cmd_reap
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-cx.md)" end_reason)" timeout
  rm -rf "$AGENT_QUEUE_DIR/done"
  # A provider end goes back to the queue (ar-3463).
  codex_end_item th-prov '{"type":"task_complete","error":{"codex_error_info":"server_overloaded"}}'
  run cmd_reap
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/queued/*-cx.md)" end_reason)" provider
  rm -rf "$AGENT_QUEUE_DIR/queued"
  # a variant that carries data is an object keyed by the variant
  codex_end_item th-obj '{"type":"task_complete","error":{"codex_error_info":{"http_connection_failed":{"http_status_code":502}}}}'
  run cmd_reap
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/queued/*-cx.md)" end_reason)" provider
  run grep -F 'model-lane outcome' "$NOTES_FIXTURE/calls.log"
  # only the timeout rated: it is the run's own length; the rest are counted by their end
  assert_output $'model-lane outcome r-cx unrated --cause cut\nmodel-lane outcome r-cx failed --why the run ended before it closed the item (end timeout) --cause close\nmodel-lane outcome r-cx unrated --cause provider\nmodel-lane outcome r-cx unrated --cause provider'
}

# ar-3463: ar-2991 and ar-2992 failed at the Go 5-hour limit on 2026-11-18, though nothing about either item was wrong.
@test "reap: an opencode run's last assistant row is classified: a quota end is provider, unrated and requeued behind its source's hold, DISPATCH_FIX_TRIES times; a key refusal is refused" {
  oc_end_item ses_evalq 'error|provider.quota'
  run cmd_reap
  assert_output --partial 'requeued queue item oc (game-agent-1 ended: a provider refusal, try 1 of 2: its source waits out the provider hold)'
  [ -z "$(ls "$AGENT_QUEUE_DIR"/done/*/*-oc.md 2>/dev/null)" ] || fail "a provider end is not a failure"
  f=$(ls "$AGENT_QUEUE_DIR"/queued/*-oc.md)
  assert_equal "$(qfield "$f" end_reason) $(qfield "$f" provider_tries)" 'provider 1'
  run grep -F 'model-lane outcome' "$NOTES_FIXTURE/calls.log"
  assert_output 'model-lane outcome r-oc unrated --cause provider'
  # The requeued run holds its source, so the next start waits out the window instead of meeting the same refusal.
  provider_hold_scan
  run provider_hold_why go
  assert_success
  # At the cap the same end fails: a provider that refuses every run does not loop.
  rm -f "$f"
  oc_end_item ses_evalq2 'error|provider.quota'
  agent-queue set oc provider_tries=2 >/dev/null
  run cmd_reap
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-oc.md)
  assert_equal "$(qfield "$f" status) $(qfield "$f" end_reason)" 'failed provider'
  rm -rf "$AGENT_QUEUE_DIR/done"
  oc_end_item ses_evala 'error|provider.auth'
  run cmd_reap
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-oc.md)
  assert_equal "$(qfield "$f" status) $(qfield "$f" end_reason)" 'failed refused'
}

# claude_end_item <session> <transcript line>... -- a plain claude item on a gone session with no PR, its transcript where
# fleet-dispatch reads it (CLAUDE_PROJECTS), and a model-lane run for it. Its map's claude entry states only a ready, as the real
# one does (ar-6693), so the classifier comes from claude's profile.
claude_end_item() {
  local d="$HOME/.claude-x/projects/-game"
  mkdir -p "$d"
  CLAUDE_PROJECTS="$HOME/.claude*/projects"
  printf '%s\n' "${@:2}" > "$d/$1.jsonl"
  jq -n '{harnesses: {claude: {ready: {signal: "pane-text", text: {bypassPermissions: "bypass permissions on"}}}}}' > "$SANDBOX/harnesses.json"
  export DISPATCH_HARNESSES="$SANDBOX/harnesses.json"; HARNESSES=$DISPATCH_HARNESSES
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"'
  project game beta "$SANDBOX/repos/game"
  started_item cl lab:game-agent-1 run
  agent-queue set cl agent=claude lane_run=r-cl >/dev/null; agent-queue claim cl --sid "$1" >/dev/null
}

@test "reap: a Claude run whose transcript ends on an API Error line is a provider end, filed unrated; one that ends any other way is stopped, and one with no transcript says nothing (negative controls)" {
  claude_end_item cl-prov '{"type":"user","timestamp":"2026-11-24T09:00:00.000Z","message":{"content":"go"}}' \
    '{"type":"assistant","timestamp":"2026-11-24T09:01:00.000Z","isApiErrorMessage":true,"message":{"content":[{"type":"text","text":"API Error: 529 overloaded"}]}}'
  run cmd_reap
  f=$(ls "$AGENT_QUEUE_DIR"/queued/*-cl.md)
  assert_equal "$(qfield "$f" end_reason)" provider
  run grep -F 'model-lane outcome' "$NOTES_FIXTURE/calls.log"
  assert_output 'model-lane outcome r-cl unrated --cause provider'
  rm -rf "$AGENT_QUEUE_DIR/queued"
  : > "$NOTES_FIXTURE/calls.log"
  # a later message makes the error not the last one: the run stopped on its own, as codex, opencode and agy say
  claude_end_item cl-fine '{"type":"assistant","timestamp":"2026-11-24T09:01:00.000Z","isApiErrorMessage":true,"message":{"content":[{"type":"text","text":"API Error: 529 overloaded"}]}}' \
    '{"type":"assistant","timestamp":"2026-11-24T09:05:00.000Z","message":{"content":[{"type":"text","text":"done"}]}}'
  run item_end "$(agent-queue show cl --json)"
  assert_success
  assert_output stopped
  # no transcript of its sessions on this machine is no record, so no reason (2026-12-08: 32 reaps of runs whose
  # transcript was on razer-laptop)
  rm -f "$HOME/.claude-x/projects/-game/cl-fine.jsonl"
  run item_end "$(agent-queue show cl --json)"
  assert_success
  assert_output ''
  # a host: naming this machine is read here, not asked of a worker
  export FLEET_HOST=here-box
  agent-queue set cl host=here-box >/dev/null
  printf '%s\n' '{"type":"assistant","timestamp":"2026-11-24T09:05:00.000Z","message":{"content":[{"type":"text","text":"done"}]}}' > "$HOME/.claude-x/projects/-game/cl-fine.jsonl"
  run item_end "$(agent-queue show cl --json)"
  assert_success
  assert_output stopped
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

# 2026-11-26: 9 ocfree trainee runs ended on a provider refusal with no hold: a reject puts the item on claude, so the scan never read it (ar-4264).
@test "provider hold: a trainee run sent back on a provider end holds the trainee's source, so the floor start is refused; a claude run's own end holds nothing (negative control)" {
  jq -n '{harnesses: {go: {launcher: "opencode", source: "go", end_classifier: "opencode", provider_hold_min: 300, timeout_min: 120, models: {glm: "go (glm-5.3)"}}}}' > "$SANDBOX/harnesses.json"
  export DISPATCH_HARNESSES="$SANDBOX/harnesses.json"; HARNESSES=$DISPATCH_HARNESSES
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
  # A trainee item sent back on a non-provider end holds nothing.
  rm -f "$PROVIDER_ENDS"
  agent-queue set tr end_reason=timeout >/dev/null; tr_sessions ses_evalt
  provider_hold_scan
  run provider_hold_why go
  assert_failure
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
