#!/usr/bin/env bats
# The second part of fleet_dispatch_reap_restore.bats (see its header), split so CI shards can spread them: the whole file ran about 700 s on one core, past a pool shard's 10 min guard (PR run 47961421642, ar-8167).
# The fixtures and setup they share are in common.bash beside it.
# shard-seconds: 213 (measured, PR run 47961421642 and main run 47749452614; tests/shard.sh reads it until main's table lists this file)

load 'common'

@test "reap: a gone session's closed PR fails its item and hands the row back" {
  pr_item CLOSED
  run cmd_reap
  assert_output --partial 'failed queue item fix-crash (PR o/game#12 closed unmerged)'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)" status)" failed
  grep -qF -- '- [ ] fix crash' "$NOTES_FIXTURE/rows.game.agent" || fail "row still started"
}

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

@test "reap: a Codex run on a fleet worker that hit its usage limit is read on the worker, whose ~/.codex holds the rollout, and goes back to the queue" {
  codex_end_item th-lim '{"type":"task_complete","error":{"message":"x","codex_error_info":"usage_limit_exceeded"}}'
  worker '2.0 16 1 50'
  sed -i 's/^session: .*/&\nhost: razer-laptop/' "$(qitem running cx)"
  mkdir -p "$SANDBOX/worker"; mv "$HOME/.codex" "$SANDBOX/worker/codex"   # this machine has no rollout
  stub fleet-dispatch "echo \"fleet-dispatch \$*\" >> \"\$NOTES_FIXTURE/calls.log\"
DISPATCH_CODEX_SESSIONS='$SANDBOX/worker/codex/sessions' DISPATCH_HARNESSES='$HARNESSES' exec '$REPO_ROOT/.local/bin/fleet-dispatch' \"\$@\""
  run cmd_reap
  assert_output --partial 'requeued queue item cx (game-agent-1 ended: the plan'"'"'s usage limit)'
  assert_called 'fleet-dispatch item-end codex th-lim'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/queued/*-cx.md)" end_reason)" limit
}

@test "reap: a Codex run that hit its usage limit with its PR open goes back to the queue, not to review, and keeps the PR" {
  codex_end_item th-lim '{"type":"task_complete","error":{"message":"x","codex_error_info":"usage_limit_exceeded"}}'
  agent-queue set cx pr=o/game#12 >/dev/null
  gh_script 'echo OPEN'
  run cmd_reap
  assert_success
  assert_output --partial "requeued queue item cx (game-agent-1 ended: the plan's usage limit, with PR o/game#12 open)"
  it=$(agent-queue show cx --json)
  assert_equal "$(jq -r '[.state, .pr, .end_reason] | join(" ")' <<<"$it")" 'queued o/game#12 limit'
}

@test "reap: a Codex run its login refused (unauthorized) still fails: a requeue would only meet the same refusal (negative control)" {
  codex_end_item th-auth '{"type":"task_complete","error":{"codex_error_info":"unauthorized"}}'
  run cmd_reap
  assert_output --partial 'end_reason refused'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-cx.md)" status)" failed
}

@test "reap: a Codex run on a fleet worker in which codex named no thread ends refused, as agent-codex recorded, not on an older run's rollout" {
  # th-old is an earlier run's thread, its rollout a clean stop; this run's codex had no login on the worker.
  codex_end_item th-old '{"type":"task_complete","error":null}'
  worker '2.0 16 1 50'
  sed -i 's/^session: .*/&\nhost: razer-laptop/' "$(qitem running cx)"
  mkdir -p "$SANDBOX/worker"; mv "$HOME/.codex" "$SANDBOX/worker/codex"
  stub fleet-dispatch "echo \"fleet-dispatch \$*\" >> \"\$NOTES_FIXTURE/calls.log\"
DISPATCH_CODEX_SESSIONS='$SANDBOX/worker/codex/sessions' DISPATCH_HARNESSES='$HARNESSES' exec '$REPO_ROOT/.local/bin/fleet-dispatch' \"\$@\""
  agent-queue set cx end_reason=refused >/dev/null
  run cmd_reap
  assert_output --partial 'end_reason refused'
  assert_not_called 'fleet-dispatch item-end'
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-cx.md)
  assert_equal "$(qfield "$f" status) $(qfield "$f" end_reason)" 'failed refused'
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
  HARNESSES="$SANDBOX/harnesses.json"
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
  # and record-end writes what item-end says onto the item, the one record of why it ended
  claude_end_item cl-rec '{"type":"assistant","timestamp":"2026-11-24T09:01:00.000Z","isApiErrorMessage":true,"message":{"content":[{"type":"text","text":"API Error: 503 unavailable"}]}}'
  run cmd_record_end cl claude cl-rec
  assert_success
  assert_equal "$(qfield "$(qitem running cl)" end_reason)" provider
}

@test "item_end: a harness only a profile names is classified by its profile's end_classifier, and one no profile names says nothing" {
  claude_end_item qk-1 '{"type":"assistant","timestamp":"2026-11-24T09:01:00.000Z","isApiErrorMessage":true,"message":{"content":[{"type":"text","text":"API Error: 529 overloaded"}]}}'
  jq '.run_types.quokka = {kind: "harness", harnesses: ["quokka-h"], default: false, item_match: "", liveness: "none", process_match: "", ready_probe: null, judged_by: "end_classifier", end_classifier: "claude", outside_ends: []}' \
    "$REPO_ROOT/.config/fleet-dispatch/run-types.json" > "$SANDBOX/run-types.json"
  export DISPATCH_RUN_TYPES="$SANDBOX/run-types.json"
  agent-queue set cl agent=quokka-h >/dev/null
  run item_end "$(agent-queue show cl --json)"
  assert_success
  assert_output provider
  # the same item on a harness no profile names reads as no classifier (negative control)
  agent-queue set cl agent=nobody-h >/dev/null
  run item_end "$(agent-queue show cl --json)"
  assert_success
  assert_output ''
}

@test "backfill-end: a failed close that named no end takes the one its harness's record says over the default stopped, and one with no record keeps stopped (negative control)" {
  claude_end_item cl-bf '{"type":"assistant","timestamp":"2026-11-24T09:01:00.000Z","isApiErrorMessage":true,"message":{"content":[{"type":"text","text":"API Error: 529 overloaded"}]}}'
  started_item nr lab:game-agent-2 run
  agent-queue claim nr --sid cl-none >/dev/null
  agent-queue move cl done --status failed >/dev/null
  agent-queue move nr done --status failed >/dev/null
  run cmd_backfill_end 30
  assert_success
  assert_line 'cl end_reason=provider'
  assert_line 'backfill-end: 1 item(s) of the last 30d given an end_reason'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-cl.md)" end_reason)" provider
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-nr.md)" end_reason)" stopped
  run cmd_backfill_end 30
  assert_line 'backfill-end: 0 item(s) of the last 30d given an end_reason'
  run cmd_backfill_end soon
  assert_failure 2
}

# ar-9955: a failed item closed before ar-9764 has no end_reason, and no harness record to read one from; the rollup
# files it as "fail with no reason recorded" until backfill-end gives it the default every failed close now records.
@test "backfill-end: a legacy failed item with no end_reason and no harness record gets stopped, and a landed one is left alone (negative control)" {
  started_item lg lab:game-agent-4 run
  agent-queue claim lg --sid cl-none >/dev/null
  agent-queue move lg done --status failed >/dev/null
  sed -i '/^end_reason: /d' "$AGENT_QUEUE_DIR"/done/*/*-lg.md
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-lg.md)" end_reason)" ''
  started_item ok1 lab:game-agent-5 run
  agent-queue move ok1 done --status ok --why "no PR needed" >/dev/null
  run cmd_backfill_end 30
  assert_success
  assert_line 'lg end_reason=stopped'
  assert_line 'backfill-end: 1 item(s) of the last 30d given an end_reason'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-lg.md)" end_reason)" stopped
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-ok1.md)" end_reason)" ''
}

# ar-8502: set --file writes the failed run's own file, so its end lands on it and never on the later run.
@test "backfill-end: a failed close whose slug a later item took gets its own end, and the later run none (negative control)" {
  claude_end_item cl-old '{"type":"assistant","timestamp":"2026-11-24T09:01:00.000Z","isApiErrorMessage":true,"message":{"content":[{"type":"text","text":"API Error: 529 overloaded"}]}}'
  agent-queue move cl done --status failed >/dev/null
  started_item cl lab:game-agent-3 run
  agent-queue move cl done --status ok >/dev/null
  run cmd_backfill_end 30
  assert_success
  assert_line 'cl end_reason=provider'
  assert_line 'backfill-end: 1 item(s) of the last 30d given an end_reason'
  refute_line --partial 'left as they are'
  local f n=0
  for f in "$AGENT_QUEUE_DIR"/done/*/*-cl*.md; do
    n=$((n + 1))
    case "$(qfield "$f" status)" in
      failed) assert_equal "$(qfield "$f" end_reason)" provider ;;
      *) assert_equal "$(qfield "$f" end_reason)" '' ;;
    esac
  done
  assert_equal "$n" 2
}

