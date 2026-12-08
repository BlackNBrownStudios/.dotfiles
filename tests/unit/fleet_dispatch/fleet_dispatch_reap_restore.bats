#!/usr/bin/env bats
# fleet-dispatch, reap: harness run ends, orphan rows, lost hosts, and record and restore of sessions.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them; its fixtures are in common.bash. Its tests continue in fleet_dispatch_reap_rows.bats, fleet_dispatch_restore.bats and fleet_dispatch_reap_ended.bats (ar-6542, ar-6688).
# The fixtures and setup they share are in common.bash beside it.

load 'common'

@test "reap: a green tier-3 PR's lander runs on claude" {
  pr_item OPEN
  run cmd_reap
  agent-queue set fix-crash agent=codex tags=tier3 >/dev/null
  fix_ended 1111111111111111111111111111111111111111 PASS
  run cmd_reap
  assert_output --partial 'land queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .agent)" claude
}

@test "reap: a green PR's lander files the run unrated with cause land; a red PR's fix-ci files a redo with cause fix-ci (ar-4725)" {
  pr_item OPEN
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"; echo "{\"dispatch_model\":\"opus\"}"'
  run cmd_reap
  fix_ended 1111111111111111111111111111111111111111 PASS
  agent-queue set fix-crash lane_run=r-green >/dev/null
  run cmd_reap
  assert_output --partial 'land queue item fix-crash'
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 lane_run=r-red >/dev/null
  agent-queue move fix-crash review >/dev/null
  fix_ended 2222222222222222222222222222222222222222 FAIL
  run cmd_reap
  assert_output --partial 'fix-ci queue item fix-crash'
  run grep -F 'model-lane outcome' "$NOTES_FIXTURE/calls.log"
  assert_output $'model-lane outcome r-green unrated --cause land\nmodel-lane outcome r-red redo --cause fix-ci'
}

@test "reap: a red PR in review with no session recorded never reads as gone" {
  pr_item OPEN
  run cmd_reap
  fix_ended 1111111111111111111111111111111111111111 FAIL
  # no session recorded (a cloud run): settle_sessionless keeps it parked, never requeued
  sed -i '/^session: /d; /^sessions: /d' "$(qitem review fix-crash)"
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
}

# 2026-11-07: ar-255 sat waiting on its open PR, its lane got a new Claude, and reap read that one
# as the item's: back to running, and fleet-sessions held the new session STALLED on it.
@test "reap: a recycled lane is not the session of an item that records its own ids" {
  pr_item OPEN
  agent-queue move fix-crash waiting >/dev/null
  sed -i 's/^agent: claude$/agent: claude\nsessions: old-1/' "$AGENT_QUEUE_DIR"/waiting/*-fix-crash.md
  started_item mine lab:game-agent-2
  sed -i 's/^agent: claude$/agent: claude\nsessions: s2/' "$AGENT_QUEUE_DIR"/running/*-mine.md
  started_item lane lab:game-agent-3
  started_item away lab:game-agent-4
  sed -i 's/^agent: claude$/agent: claude\nsessions: s4/' "$AGENT_QUEUE_DIR"/running/*-away.md
  printf 'game-agent-%s\n' 1 2 3 4 > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'for x in 1:busy:new-1 2:idle:s2 3:busy:s3 4:busy:new-4; do IFS=: read -r n st id <<<"$x"; echo "{\"target\":\"lab/game-agent-$n:1\",\"status\":\"$st\",\"session_id\":\"$id\"}"; done
    echo "{\"target\":\"hub/dotfiles:5\",\"status\":\"waiting\",\"session_id\":\"s4\"}"'
  stub agent-ask 'printf "a1\tgame\t\tpending\tquestion\tq?\ta|b\t\t\t\tb\t2026-11-07\tgame-agent-2\t\t\ts2\n"'
  run cmd_reap
  assert_success
  [ -n "$(qitem waiting fix-crash)" ] || fail "a new Claude in the lane flipped the item back to running"
  # its own Claude, matched by id, stopped on an ask: waiting; no ids recorded: the lane decides
  [ -n "$(qitem waiting mine)" ] || fail "the item's own Claude on a pending ask did not read waiting"
  [ -n "$(qitem running lane)" ] || fail "an item with no ids lost its lane"
  [ -n "$(qitem waiting away)" ] || fail "the flip read the lane's busy Claude, not the item's own waiting one"
  # the panel's Claude rows hold no codex thread, so a codex item's ids say nothing and its lane still decides
  started_item cx lab:game-agent-5 '' '' human waiting
  sed -i 's/^agent: claude$/agent: codex\nsessions: thread-1/' "$AGENT_QUEUE_DIR"/waiting/*-cx.md
  printf 'game-agent-%s\n' 1 2 3 4 5 > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-5:1\",\"status\":\"waiting\",\"session_id\":\"c5\"}"'
  stub agent-ask 'exit 0'
  run cmd_reap
  [ -n "$(qitem waiting cx)" ] || fail "a codex item's thread ids flipped it to running"
  # a running item whose lane went to another Claude settles on its open PR: the passes above missed it once already
  agent-queue move fix-crash running >/dev/null
  DISPATCH_REAP_CONFIRM=0 run cmd_reap
  assert_output --partial 'review queue item fix-crash (PR o/game#12 open'
  # its own Claude back on the panel: running is left alone
  agent-queue move fix-crash running >/dev/null
  stub agent-panel 'echo "{\"target\":\"hub/dotfiles:3\",\"status\":\"busy\",\"session_id\":\"old-1\"}"'
  stub agent-ask 'exit 0'
  run cmd_reap
  [ -n "$(qitem running fix-crash)" ] || fail "reaped an item whose own Claude is live"
}

@test "reap: an item an older pass parked waiting on its open PR moves to review, and closes ok with merged: once the PR merges" {
  pr_item OPEN
  agent-queue move fix-crash waiting >/dev/null
  run cmd_reap
  assert_output --partial 'review queue item fix-crash (PR o/game#12 open'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  printf 'MERGED %s\n' "$OID" > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_success
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)
  assert_equal "$(qfield "$f" status) $(qfield "$f" merged)" "ok $OID"
}

# 2026-11-10 audit: 4 of 24 Codex runs that asked stopped with their item running; their items failed or
# sat in review, and the answer became a board row instead of restarting the work. A wait on the human
# lives on the item's board row, or in waiting/ when the row cannot carry it, never in queued/ (ar-7309).
@test "reap: a gone session's item with an open PR and a pending ask for it waits in waiting/, keeping its PR, and its brief continues the PR" {
  pr_item OPEN
  agent-queue set fix-crash "note=pushed the fix, need a call on the API" >/dev/null
  id=$(agent-ask post --project game --task fix-crash --options 'a=keep it|b=drop it' 'keep the old API?')
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  assert_output --partial "queue item fix-crash waiting on ask $id (game-agent-1 ended)"
  # A returned item would strand its open PR, so its row takes no gate.
  assert_not_called "tag --add ask/"
  it=$(agent-queue show fix-crash --json)
  assert_equal "$(jq -r '[.state, .pr] | join(" ")' <<<"$it")" "waiting o/game#12"
  assert_equal "$(jq -r .note <<<"$it")" "session game-agent-1 ended on ask $id; it waits in waiting/ until the human answers it; was: pushed the fix, need a call on the API"
  # The next pass leaves it parked on its ask, not in review/ on its open PR.
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" waiting
  # The answer queues it (agent-ask requeue_waiting, agent_ask_answer.bats), and the brief continues its PR.
  run item_brief "$(agent-queue show fix-crash --json)"
  assert_output --partial 'already opened o/game#12: check out its head branch (gh pr checkout 12 -R o/game)'
}

@test "reap: a gone session's item held by the ask its ask: field names, with no PR, goes back to its board row gated on it; with no row or a pushed branch it waits in waiting/" {
  project game beta "$SANDBOX/repos/game"
  started_item p lab:game-agent-1 '' '' human waiting
  id=$(agent-ask post --project game --options 'yes=ship it|no=hold it' 'ship it?')
  agent-queue set p ask="$id" row=game:gm-4 >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  assert_output --partial "queue item p returned to its board row behind ask $id (game-agent-1 ended)"
  assert_called "tag --add ask/$id/yes/no gm-4"
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-p.md)" end_reason)" returned
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*-p.md 2>/dev/null)" ] || fail "a wait on the human was left in queued/"
  # An item with no row has nothing to carry the gate, and one with a pushed branch has work a new item
  # would not start from: each waits in waiting/ on the ask.
  started_item q lab:game-agent-2
  agent-queue set q ask="$id" >/dev/null
  started_item b lab:game-agent-3
  agent-queue set b ask="$id" row=game:gm-8 branch=agent-3-fix >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  assert_output --partial "queue item q waiting on ask $id (game-agent-2 ended)"
  assert_output --partial "queue item b waiting on ask $id (game-agent-3 ended)"
  assert_equal "$(agent-queue show q --json | jq -r .state) $(agent-queue show b --json | jq -r .state)" "waiting waiting"
  assert_not_called "tag --add ask/"
}

# ar-7309: the items `requeue --ask` held in queued/ go where a wait on the human lives, once, in reap.
@test "reap: a queued item held on a pending ask goes back to its row gated on it, one with a PR waits in waiting/, an answered one stays queued" {
  project game beta "$SANDBOX/repos/game"
  id=$(agent-ask post --project game --options 'yes=ship it|no=hold it' 'ship it?')
  done_id=$(agent-ask post --project game --options 'yes=ship it|no=hold it' 'ship that?')
  agent-ask answer "$done_id" yes >/dev/null 2>&1
  for s in rowed prd answered; do agent-queue add --project game --slug "$s" "work $s" >/dev/null; done
  agent-queue set rowed row=game:gm-5 >/dev/null
  agent-queue set prd row=game:gm-6 pr=o/game#14 >/dev/null
  agent-queue set answered row=game:gm-7 >/dev/null
  sed -i "1a tags: ask:$id=yes+no" "$(qitem queued rowed)" "$(qitem queued prd)"
  sed -i "1a tags: ask:$done_id=yes+no" "$(qitem queued answered)"
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  assert_called "tag --add ask/$id/yes/no gm-5"
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-rowed.md)" end_reason)" returned
  assert_equal "$(agent-queue show prd --json | jq -r '[.state, .pr] | join(" ")')" "waiting o/game#14"
  # Negative control: an answered ask holds nothing, so dispatch starts that item as it is.
  [ -n "$(qitem queued answered)" ] || fail "an item its answered ask released left the queue"
  # agent-queue list joins each item's row (`notes board --json --id`, board_ids), a read; nothing else touches gm-7.
  if grep -v '^notes board --json' "$NOTES_FIXTURE/calls.log" | grep -qF gm-7; then fail "the answered item's row was touched"; fi
  grep -q "reap: queue item rowed returned to its board row behind ask $id" "$FLEET_DISPATCH_DIR"/log.md || fail "the sweep was not logged"
}

@test "reap: an answered ask holds nothing, so the unclosed run still fails (negative control)" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash' '- [/] fix crash'
  started_item fix-crash lab:game-agent-1 run '' 'board:game:fix crash'
  id=$(agent-ask post --project game --task fix-crash --options 'a=yes|b=no' 'ship it?')
  agent-ask answer "$id" a >/dev/null 2>&1
  run cmd_reap
  assert_success
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)" status)" failed
}

@test "reap: a gone session's item whose after: item is not done goes back to its board row behind it, not failed" {
  project game beta "$SANDBOX/repos/game"
  # after: is a list (ar-39): zero is done ok, so first alone still holds.
  agent-queue add --project game --slug zero "the zeroth part" >/dev/null
  agent-queue move zero done --status ok >/dev/null
  agent-queue add --project game --slug first "the first part" >/dev/null
  agent-queue set first row=game:gm-1 >/dev/null
  started_item second lab:game-agent-1
  agent-queue set second after=zero,first row=game:gm-2 >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  assert_output --partial 'returned queue item second (game-agent-1 ended; it waits after first)'
  assert_called 'tag --add after/gm-1 gm-2'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-second.md)" end_reason)" returned
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*-second.md 2>/dev/null)" ]
  # Negative control: once its after: item is done, the unclosed run is the run's own failure.
  rm "$AGENT_QUEUE_DIR"/done/*/*-second.md
  started_item second lab:game-agent-1
  agent-queue set second after=zero,first >/dev/null
  agent-queue move first done --status ok >/dev/null
  run cmd_reap
  assert_output --partial 'failed queue item second'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-second.md)" status)" failed
}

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
# fleet-dispatch reads it (CLAUDE_PROJECTS), and a model-lane run for it. claude is the baseline, so the map names no classifier for it.
claude_end_item() {
  local d="$HOME/.claude-x/projects/-game"
  mkdir -p "$d"
  CLAUDE_PROJECTS="$HOME/.claude*/projects"
  printf '%s\n' "${@:2}" > "$d/$1.jsonl"
  jq -n '{harnesses: {}}' > "$SANDBOX/harnesses.json"
  HARNESSES="$SANDBOX/harnesses.json"
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"'
  project game beta "$SANDBOX/repos/game"
  started_item cl lab:game-agent-1 run
  agent-queue set cl agent=claude lane_run=r-cl >/dev/null; agent-queue claim cl --sid "$1" >/dev/null
}

@test "reap: a Claude run whose transcript ends on an API Error line is a provider end, filed unrated; one that ends any other way says nothing (negative control)" {
  claude_end_item cl-prov '{"type":"user","timestamp":"2026-11-24T09:00:00.000Z","message":{"content":"go"}}' \
    '{"type":"assistant","timestamp":"2026-11-24T09:01:00.000Z","isApiErrorMessage":true,"message":{"content":[{"type":"text","text":"API Error: 529 overloaded"}]}}'
  run cmd_reap
  f=$(ls "$AGENT_QUEUE_DIR"/queued/*-cl.md)
  assert_equal "$(qfield "$f" end_reason)" provider
  run grep -F 'model-lane outcome' "$NOTES_FIXTURE/calls.log"
  assert_output 'model-lane outcome r-cl unrated --cause provider'
  rm -rf "$AGENT_QUEUE_DIR/queued"
  : > "$NOTES_FIXTURE/calls.log"
  # a later message makes the error not the last one: no cause, so no end_reason
  claude_end_item cl-fine '{"type":"assistant","timestamp":"2026-11-24T09:01:00.000Z","isApiErrorMessage":true,"message":{"content":[{"type":"text","text":"API Error: 529 overloaded"}]}}' \
    '{"type":"assistant","timestamp":"2026-11-24T09:05:00.000Z","message":{"content":[{"type":"text","text":"done"}]}}'
  run item_end "$(agent-queue show cl --json)"
  assert_success
  assert_output ''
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

@test "backfill-end: a failed close with no end_reason takes the one its harness's record says, and one with no record, or an end already, is left (negative controls)" {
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
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-nr.md)" end_reason)" ''
  run cmd_backfill_end 30
  assert_line 'backfill-end: 0 item(s) of the last 30d given an end_reason'
  run cmd_backfill_end soon
  assert_failure 2
}

# 2026-11-18: 11 sandboxed glm canaries on razer-laptop ended in two minutes, and the shared opencode log had
# rotated past them before anyone read it, so none could be called fault or weakness (ar-4133).
@test "run-log: the lines of the harness's opencode log the run claiming the session wrote, and none of another run's (negative control)" {
  jq -n --arg d "$SANDBOX/oc-h" '{harnesses: {h: {launcher: "opencode", sandbox: "fleet", config_dir: $d}}}' > "$SANDBOX/harnesses.json"
  HARNESSES="$SANDBOX/harnesses.json"
  mkdir -p "$SANDBOX/oc-h/run/data/opencode/log"
  cat > "$SANDBOX/oc-h/run/data/opencode/log/opencode.log" <<'LOG'
timestamp=2026-11-18T09:00:00.000Z level=INFO run=aa11 message="cli starting" args="[\"run\",\"--session\",\"ses_evala\",\"--title\",\"x\"]"
timestamp=2026-11-18T09:00:01.000Z level=INFO run=bb22 message="cli starting" args="[\"run\",\"--session\",\"ses_evalb\"]"
timestamp=2026-11-18T09:00:02.000Z level=ERROR run=aa11 message="provider error" cause="402 budget"
timestamp=2026-11-18T09:00:03.000Z level=INFO run=bb22 message="session.idle"
LOG
  run cmd_run_log h ses_evala
  assert_success
  assert_equal "${#lines[@]}" 2
  assert_line --index 1 --partial 'run=aa11 message="provider error"'
  refute_output --partial 'run=bb22'
  # A session id that is a prefix of another's claims no run of it.
  run cmd_run_log h ses_eval
  assert_output ''
  run cmd_run_log h ses_evala ses_evalb
  assert_equal "${#lines[@]}" 4
  # A start line with no run= field claims no run, so lines with none are not pulled in.
  printf '%s\n' 'level=INFO message="cli starting" args="[\"run\",\"--session\",\"ses_evalc\"]"' 'level=INFO message="no run here"' >> "$SANDBOX/oc-h/run/data/opencode/log/opencode.log"
  run cmd_run_log h ses_evalc
  assert_success
  assert_output ''
  # A harness with no run dir, or no log yet, prints nothing; an id that is not one is refused.
  run cmd_run_log nope ses_evala
  assert_success
  assert_output ''
  rm "$SANDBOX/oc-h/run/data/opencode/log/opencode.log"
  run cmd_run_log h ses_evala
  assert_success
  assert_output ''
  run cmd_run_log h 'ses;rm'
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

# 2026-11-26: 9 ocfree trainee runs ended on a provider refusal with no hold: ladder_back puts the item on claude, so the scan never read it (ar-4264).
@test "provider hold: a trainee run sent back on a provider end holds the trainee's source, so the floor start is refused; a claude run's own end holds nothing (negative control)" {
  jq -n '{harnesses: {go: {launcher: "opencode", source: "go", end_classifier: "opencode", provider_hold_min: 300, timeout_min: 120, models: {glm: "go (glm-5.3)"}}}}' > "$SANDBOX/harnesses.json"
  HARNESSES="$SANDBOX/harnesses.json"
  started_item tr lab:game-agent-1 run '' human queued
  # sessions is no settable field (agent-queue claim writes it), so the test writes the front-matter line itself.
  tr_sessions() { f=$(qitem queued tr); sed -i '/^sessions: /d' "$f"; sed -i "s/^agent: .*\$/&\nsessions: $1/" "$f"; }
  agent-queue set tr trainee=go:glm end_reason=provider >/dev/null; tr_sessions ses_evalt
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
  tr_sessions "ses_evalt 6943f7d6-0cd9-409e-83ca-054eab88f04a"
  provider_hold_scan
  run provider_hold_why go
  assert_failure
  # A claude run alone (no ladder session, a uuid one) after a trainee that claimed none holds nothing either.
  rm -f "$PROVIDER_ENDS"
  tr_sessions 6943f7d6-0cd9-409e-83ca-054eab88f04a
  provider_hold_scan
  run provider_hold_why go
  assert_failure
  # A direct run sent back on a provider end (direct_back, ladder_back) holds its source like a trainee's.
  rm -f "$PROVIDER_ENDS"
  agent-queue set tr trainee= direct=go:glm end_reason=provider >/dev/null; tr_sessions ses_evald
  provider_hold_scan
  run provider_hold_why go
  assert_success
  # A trainee item sent back on a non-provider end holds nothing.
  rm -f "$PROVIDER_ENDS"
  agent-queue set tr end_reason=timeout >/dev/null; tr_sessions ses_evalt
  provider_hold_scan
  run provider_hold_why go
  assert_failure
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

@test "reap: an opencode item whose sessions are in no database records no end_reason" {
  oc_end_item ses_evalx 'stop'
  sqlite3 "$OC_DB" "UPDATE session_message SET session_id = 'ses_elsewhere'"   # its session is in no database
  agent-queue claim oc --sid ses_nothere >/dev/null
  run cmd_reap
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-oc.md)" end_reason)" ''
}

@test "reap: a Claude item, and a Codex item whose rollout is missing, record no end_reason" {
  started_item cl lab:game-agent-2 run
  agent-queue set cl lane_run=r-cl >/dev/null
  codex_end_item th-none '{"type":"task_complete","error":null}'
  rm -f "$HOME"/.codex/sessions/2026/11/09/*   # the thread the item names has no rollout
  run cmd_reap
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-cl.md)" end_reason)" ''
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-cx.md)" end_reason)" ''
}

@test "reap: an item moved while reap reads its PR is left as it is, no note written" {
  pr_item OPEN
  # gh answers after a human requeued the item: the move reap planned is from a state it no longer has.
  gh_script 'agent-queue move fix-crash queued >/dev/null; cat "$NOTES_FIXTURE/pr.state"'
  run cmd_reap
  assert_success
  refute_output --partial 'waiting queue item'
  f=$(qitem queued fix-crash)
  [ -n "$f" ] || fail "the requeue was undone"
  assert_equal "$(qfield "$f" note)" ''
}

@test "reap: a PR gh cannot read leaves the item where it is" {
  pr_item OPEN
  : > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" running
}

@test "reap: an agent row started with no queue item is un-started only once it stays orphaned DISPATCH_ORPHAN_HOURS" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 '- [/] fix x <!-- id:gm-1 -->'
  run cmd_reap
  assert_success
  grep -qF -- '- [/] fix x' "$NOTES_FIXTURE/rows.game.agent" || fail "un-started on first sight"
  grep -qP '^bnb\tgame\tgm-1\t[0-9]+$' "$FLEET_DISPATCH_DIR/orphans.tsv" || fail "first sighting not recorded"
  : > "$FLEET_DISPATCH_DIR/orphans.tsv"; orphan_seen game gm-1 73
  run cmd_reap
  assert_output --partial 'un-started game: gm-1'
  grep -qF -- '- [ ] fix x' "$NOTES_FIXTURE/rows.game.agent" || fail "row still started"
  assert_equal "$(jq -r 'select(.key == "gm-1") | .verdict + ": " + .reason' "$FLEET_DISPATCH_DIR/verdicts.jsonl")" 'failed: started 72h with no queue item'
  ! grep -q gm-1 "$FLEET_DISPATCH_DIR/orphans.tsv" || fail "un-started row still tracked"
}

@test "reap: an orphan whose promote was cut before its add is un-started past the reap grace with no verdict; an item event since its open, a start by anyone else, or a record it cannot read leaves it to the timer (ar-6517)" {
  NOTES_INGEST="$SANDBOX/ingest.jsonl"
  project game beta "$SANDBOX/repos/game"
  row game agent gm-8 '- [/] fix z <!-- id:gm-8 -->'
  ev() { jq -cn --arg a "$1" --arg b "$2" --arg s "$3" '{action: $a, from: "game", id: "gm-8", by: $b, stage: $s}' >> "$NOTES_INGEST"; }
  # promoted once before: its item events precede the row's hand-back, so they do not count
  ev started fleet-dispatch backlog; ev item-added fleet-dispatch queue; ev unstarted fleet-dispatch backlog
  ev tagged fleet-dispatch backlog; ev started fleet-dispatch backlog
  run cmd_reap
  assert_success
  grep -qF -- '- [/] fix z' "$NOTES_FIXTURE/rows.game.agent" || fail "un-started on first sight"
  # an item filed after the start: its promote finished, so the row is the timer's
  cp "$NOTES_INGEST" "$SANDBOX/cut"; ev item-added fleet-dispatch queue
  : > "$FLEET_DISPATCH_DIR/orphans.tsv"; orphan_seen game gm-8 1
  run cmd_reap
  refute_output --partial 'un-started game: gm-8'
  # a start by a session, not by promote
  sed 's/"by":"fleet-dispatch","stage":"backlog"}$/"by":"s-1","stage":"backlog"}/' "$SANDBOX/cut" > "$NOTES_INGEST"
  run cmd_reap
  refute_output --partial 'un-started game: gm-8'
  # no record to read
  rm "$NOTES_INGEST"
  run cmd_reap
  refute_output --partial 'un-started game: gm-8'
  grep -qF -- '- [/] fix z' "$NOTES_FIXTURE/rows.game.agent" || fail "un-started without a cut promote"
  cp "$SANDBOX/cut" "$NOTES_INGEST"
  run cmd_reap
  assert_success
  assert_output --partial 'un-started game: gm-8 (its promote stopped before it filed an item)'
  grep -qF -- '- [ ] fix z' "$NOTES_FIXTURE/rows.game.agent" || fail "row still started"
  ! grep -q gm-8 "$FLEET_DISPATCH_DIR/verdicts.jsonl" 2>/dev/null || fail "a cut promote was judged failed"
  ! grep -q gm-8 "$FLEET_DISPATCH_DIR/orphans.tsv" || fail "un-started row still tracked"
}

@test "reap: an orphan whose newest item closed ok with no PR is closed on that item past the reap grace; a first sighting, a reopen since, or a log it cannot read, leaves it to the timer (ar-6517)" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-7 '- [/] fix y <!-- id:gm-7 -->'
  agent-queue add --project game --from board:game:gm-7 --slug gm-7 "fix y" >/dev/null
  echo "no open task matches" > "$NOTES_FIXTURE/ptask.done.fail"   # the move's own close is lost
  agent-queue move gm-7 done --status ok >/dev/null 2>&1
  rm "$NOTES_FIXTURE/ptask.done.fail"
  grep -qF -- '- [/] fix y' "$NOTES_FIXTURE/rows.game.agent" || fail "fixture: the move closed the row"
  # first sighting: a row a session started a moment ago keeps it while its item is filed
  run cmd_reap
  assert_success
  refute_output --partial 'settled game: gm-7'
  : > "$FLEET_DISPATCH_DIR/orphans.tsv"; orphan_seen game gm-7 1
  printf '{"ts":"%s","action":"reopened"}\n' "$(date -d '+1 min' -Iseconds)" > "$NOTES_FIXTURE/log.jsonl"
  run cmd_reap
  assert_success
  refute_output --partial 'settled game: gm-7'
  touch "$NOTES_FIXTURE/log.fail"
  run cmd_reap
  assert_success
  refute_output --partial 'settled game: gm-7'
  grep -qF -- '- [/] fix y' "$NOTES_FIXTURE/rows.game.agent" || fail "a reopened or unread row was closed"
  # a reopen before the item finished is that item's own work: the close it lost is made now
  rm "$NOTES_FIXTURE/log.fail"
  printf '{"ts":"%s","action":"reopened"}\n' "$(date -d '-1 day' -Iseconds)" > "$NOTES_FIXTURE/log.jsonl"
  run cmd_reap
  assert_success
  assert_output --partial 'settled game: gm-7 (closed)'
  grep -qF -- '- [x] fix y' "$NOTES_FIXTURE/rows.game.agent" || fail "row not closed"
  grep -qF -- '--agent done gm-7 --proof item:gm-7' "$NOTES_FIXTURE/calls.log" || fail "not closed on the item"
  ! grep -q gm-7 "$FLEET_DISPATCH_DIR/verdicts.jsonl" 2>/dev/null || fail "a lost close was judged failed"
}

@test "reap: an orphan parent whose item closed ok over open children is un-started past the reap grace, with no failed verdict (ar-6517)" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-5 '- [/] fix parent <!-- id:gm-5 run:1130 -->'
  agent-queue add --project game --from board:game:gm-5 --slug gm-5 "fix parent" >/dev/null
  echo 'error: gm-5 has 1 open child row(s) (gm-6); pass --children drop to close them with it, or --children <id> to move them under another row' > "$NOTES_FIXTURE/ptask.done.fail"
  agent-queue move gm-5 done --status ok >/dev/null 2>&1
  # as a move before this fix left it, or one on a worker whose notes did not sync
  printf 'gm-5\t- [/] fix parent <!-- id:gm-5 run:1130 -->\n' > "$NOTES_FIXTURE/rows.game.agent"
  : > "$NOTES_FIXTURE/log.jsonl"   # read, no reopen
  : > "$FLEET_DISPATCH_DIR/orphans.tsv"; orphan_seen game gm-5 1
  run cmd_reap
  assert_success
  assert_output --partial 'settled game: gm-5 (un-started, it closes with its open children (gm-6))'
  grep -qF -- '- [ ] fix parent' "$NOTES_FIXTURE/rows.game.agent" || fail "parent still started"
  ! grep -q gm-5 "$FLEET_DISPATCH_DIR/verdicts.jsonl" 2>/dev/null || fail "a waiting parent was judged failed"
}

@test "reap: orphan sweep reads every board profile and routes unstart to the row's profile" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-4 '- [/] outside dispatch <!-- id:gm-4 -->'
  jq -cn '{rows: [{profile: "extra", project: "game", lane: "agent", id: "gm-4", state: "doing"}]}' > "$SANDBOX/board.json"
  notes() {
    if [ "$*" = 'board --json' ]; then cat "$SANDBOX/board.json"
    else command notes "$@"; fi
  }
  run unstart_orphans
  assert_success
  grep -qP '^extra\tgame\tgm-4\t[0-9]+$' "$FLEET_DISPATCH_DIR/orphans.tsv" || fail "profile outside dispatch unseen"
  printf 'extra\tgame\tgm-4\t%s\n' "$(( $(date +%s) - 73 * 3600 ))" > "$FLEET_DISPATCH_DIR/orphans.tsv"
  run unstart_orphans
  assert_success
  assert_output --partial 'un-started game: gm-4'
  grep -qxF 'notes --profile extra ptask game --agent unstart gm-4' "$NOTES_FIXTURE/calls.log"
  [ ! -s "$FLEET_DISPATCH_DIR/orphans.tsv" ] || fail "settled orphan still tracked"
}

@test "reap: a started legacy row without an id keeps its text key" {
  row game agent 'legacy fix' '- [/] Legacy fix'
  orphan_seen game 'legacy fix' 73
  notes() {
    if [ "$*" = 'board --json' ]; then
      echo '{"rows":[{"profile":"bnb","project":"game","lane":"agent","id":null,"text":"Legacy fix","state":"doing"}]}'
    else command notes "$@"; fi
  }
  run unstart_orphans
  assert_success
  assert_output --partial 'un-started game: legacy fix'
  grep -qxF 'notes --profile bnb ptask game --agent unstart legacy fix' "$NOTES_FIXTURE/calls.log"
}

@test "reap: unreadable or malformed board preserves orphan sightings and changes no rows" {
  orphan_seen game gm-5 96
  cp "$FLEET_DISPATCH_DIR/orphans.tsv" "$SANDBOX/seen"
  notes() { return 1; }
  run unstart_orphans
  assert_success
  cmp "$SANDBOX/seen" "$FLEET_DISPATCH_DIR/orphans.tsv"
  notes() { echo '{"rows": []}'; return 1; }
  run unstart_orphans
  assert_success
  cmp "$SANDBOX/seen" "$FLEET_DISPATCH_DIR/orphans.tsv"
  notes() { echo '{"rows": null}'; }
  run unstart_orphans
  assert_success
  cmp "$SANDBOX/seen" "$FLEET_DISPATCH_DIR/orphans.tsv"
  ! grep -q ' unstart ' "$NOTES_FIXTURE/calls.log"
}

@test "reap: a done item's PR merged after its session closed it records merged: and closes the row on merge proof" {
  landed_item MERGED
  run cmd_reap
  assert_success
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .merged)" "$OID"
  run grep -F 'ptask game --agent done fix crash' "$NOTES_FIXTURE/calls.log"
  assert_output "notes --profile bnb ptask game --agent done fix crash --proof pr:o/game#12 commit:${OID:0:12}"
}

@test "reap: a done item with merged: recorded closes its row with no gh call" {
  landed_item MERGED
  agent-queue set fix-crash "merged=$OID" >/dev/null
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_output --partial 'closed game: fix crash'
  ! grep -q '^gh ' "$NOTES_FIXTURE/calls.log" || fail "read gh for a recorded merge"
}

@test "reap: a done item whose pr: gh says does not exist is said and left to the orphan timer; a repo with a checkout here, or any other failure, is the forge not answering (ar-4702)" {
  landed_item MERGED
  gh_script 'echo "GraphQL: Could not resolve to a PullRequest with the number of 12. (repository.pullRequest)" >&2; exit 1'
  run cmd_reap
  assert_success
  assert_output --partial 'land_orphan: fix-crash: the forge has no PR o/game#12, so no PR holds its row'
  refute_output --partial 'closed game: fix crash'
  # a repo no checkout here holds is missing too
  agent-queue set fix-crash pr=o/gone#12 >/dev/null
  gh_script 'echo "GraphQL: Could not resolve to a Repository with the name o/gone. (repository)" >&2; exit 1'
  run cmd_reap
  assert_output --partial 'land_orphan: fix-crash: the forge has no PR o/gone#12'
  # NEGATIVE CONTROLS: GitHub says the same of a repo the token cannot see, so one a checkout here has as
  # a remote is not missing; nor is a forge that did not answer.
  git -C "$SANDBOX/repos/game" remote add mirror https://github.com/O/Game.git
  agent-queue set fix-crash pr=o/game#12 >/dev/null
  gh_script 'echo "GraphQL: Could not resolve to a Repository with the name o/game. (repository)" >&2; exit 1'
  run cmd_reap
  assert_success
  refute_output --partial 'land_orphan:'
  gh_script 'echo "HTTP 502: Bad Gateway" >&2; exit 1'
  run cmd_reap
  assert_success
  refute_output --partial 'land_orphan:'
}
