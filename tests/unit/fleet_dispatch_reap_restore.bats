#!/usr/bin/env bats
# fleet-dispatch, reap: harness run ends, orphan rows, lost hosts, and record and restore of sessions.
# One of the tests/unit/fleet_dispatch*.bats files, split so CI shards can spread them;
# the fixtures and setup they share are in fleet_dispatch/common.bash.

load 'fleet_dispatch/common'

@test "reap: a green tier-3 PR's lander runs on claude, and a green PR waits for admission like a red one" {
  pr_item OPEN
  run cmd_reap
  agent-queue set fix-crash agent=codex tags=tier3 >/dev/null
  fix_ended 1111111111111111111111111111111111111111 PASS
  agent-queue add --project game --slug filler "filler" >/dev/null
  AGENT_QUEUE_CAP=1 run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .land_tries // ""] | join("|")')" "review|"
  grep -q 'fix-crash: PR o/game#12 green at 111111111111; land held by admission' "$FLEET_DISPATCH_DIR"/log.md || fail "hold not logged"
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

@test "reap: a trainee's green PR gets its lander past the admission cap" {
  pr_item OPEN
  run cmd_reap
  agent-queue set fix-crash trainee=gotrain:glm >/dev/null
  fix_ended 1111111111111111111111111111111111111111 PASS
  agent-queue add --project game --slug filler "filler" >/dev/null
  AGENT_QUEUE_CAP=1 run cmd_reap
  assert_output --partial 'land queue item fix-crash (PR o/game#12 green at 111111111111, try 1 of 2)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .pr_owner] | join("|")')" "queued|land"
}

@test "reap: a red PR in review waits for admission, and an item with no session recorded never reads as gone" {
  pr_item OPEN
  run cmd_reap
  fix_ended 1111111111111111111111111111111111111111 FAIL
  agent-queue add --project game --slug filler "filler" >/dev/null
  AGENT_QUEUE_CAP=1 run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_tries // ""] | join("|")')" "review|"
  AGENT_QUEUE_CAP=1 run cmd_reap
  assert_equal "$(grep -c 'fix-crash: PR o/game#12 red at 111111111111; fix-ci held by admission' "$FLEET_DISPATCH_DIR"/log.md)" 1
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

# 2026-11-10 audit: 4 of 24 Codex runs that asked stopped without `requeue --ask`; their items failed
# or sat in review, and the answer became a board row instead of restarting the work.
@test "reap: a gone session's item with a pending ask for it goes back to its board row behind that ask, with its open PR, and the next brief continues the PR" {
  pr_item OPEN
  agent-queue move fix-crash waiting >/dev/null
  agent-queue set fix-crash "note=pushed the fix, need a call on the API" >/dev/null
  id=$(agent-ask post --project game --task fix-crash --options 'a=keep it|b=drop it' 'keep the old API?')
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  assert_success
  assert_output --partial "returned queue item fix-crash to its board row behind ask $id (game-agent-1 ended)"
  # Its row waits on the ask (#ask/<id>/<options>); agent-ask start_held promotes it on the answer.
  assert_called "tag --add ask/$id/a/b fix crash"
  [ -z "$(ls "$AGENT_QUEUE_DIR"/queued/*-fix-crash.md 2>/dev/null)" ]
  it=$(agent-queue show fix-crash --json)
  assert_equal "$(jq -r '[.state, .end_reason, .tags, .pr] | join(" ")' <<<"$it")" "done returned ask:$id=a+b o/game#12"
  assert_equal "$(jq -r .note <<<"$it")" "session game-agent-1 ended on ask $id; its row waits until the human answers it; was: pushed the fix, need a call on the API"
  run item_brief "$it"
  assert_output --partial 'already opened o/game#12: check out its head branch (gh pr checkout 12 -R o/game)'
}

@test "reap: a gone session's item held only by the ask its ask: field names, with no PR, goes back to its row behind it; one with no row fails" {
  project game beta "$SANDBOX/repos/game"
  started_item p lab:game-agent-1 '' '' human waiting
  id=$(agent-ask post --project game --options 'yes=ship it|no=hold it' 'ship it?')
  agent-queue set p ask="$id" row=game:gm-4 >/dev/null
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show p --json | jq -r '[.state, .end_reason, .tags] | join(" ")')" "done returned ask:$id=yes+no"
  # no PR, so the brief names none: it once said "already opened null" (ar-1583)
  run item_brief "$(agent-queue show p --json)"
  refute_output --partial 'already opened'
  # Negative control: an item with no row has nowhere to wait, so the unclosed run fails.
  started_item q lab:game-agent-2
  agent-queue set q ask="$id" >/dev/null
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show q --json | jq -r '[.state, .status] | join(" ")')" "done failed"
}

@test "reap: an answered ask holds nothing, so the unclosed run still fails (negative control)" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash' '- [/] fix crash'
  started_item fix-crash lab:game-agent-1 run '' 'board:game:fix crash'
  id=$(agent-ask post --project game --task fix-crash --options 'a=yes|b=no' 'ship it?')
  AGENT_ASK_NO_RESUME=1 agent-ask answer "$id" a >/dev/null 2>&1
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
  refute_output --partial 'closed game: gm-7'
  : > "$FLEET_DISPATCH_DIR/orphans.tsv"; orphan_seen game gm-7 1
  printf '{"ts":"%s","action":"reopened"}\n' "$(date -d '+1 min' -Iseconds)" > "$NOTES_FIXTURE/log.jsonl"
  run cmd_reap
  assert_success
  refute_output --partial 'closed game: gm-7'
  touch "$NOTES_FIXTURE/log.fail"
  run cmd_reap
  assert_success
  refute_output --partial 'closed game: gm-7'
  grep -qF -- '- [/] fix y' "$NOTES_FIXTURE/rows.game.agent" || fail "a reopened or unread row was closed"
  # a reopen before the item finished is that item's own work: the close it lost is made now
  rm "$NOTES_FIXTURE/log.fail"
  printf '{"ts":"%s","action":"reopened"}\n' "$(date -d '-1 day' -Iseconds)" > "$NOTES_FIXTURE/log.jsonl"
  run cmd_reap
  assert_success
  assert_output --partial 'closed game: gm-7 (its item closed ok, the row close was lost)'
  grep -qF -- '- [x] fix y' "$NOTES_FIXTURE/rows.game.agent" || fail "row not closed"
  grep -qF -- '--agent done gm-7 --proof item:gm-7' "$NOTES_FIXTURE/calls.log" || fail "not closed on the item"
  ! grep -q gm-7 "$FLEET_DISPATCH_DIR/verdicts.jsonl" 2>/dev/null || fail "a lost close was judged failed"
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

@test "reap: an item with one PR per repo closes its row on its first PR's merge proof" {
  # NEGATIVE CONTROL: the whole list as one ref gave merge_proof "pr 9" and a two-sha commit, so no proof.
  landed_item MERGED 'o/game#12 o/tools#9'
  agent-queue set fix-crash "merged=$OID 1111111111111111111111111111111111111111" >/dev/null
  run cmd_reap
  assert_output --partial 'closed game: fix crash'
  run grep -F 'ptask game --agent done fix crash' "$NOTES_FIXTURE/calls.log"
  assert_output "notes --profile bnb ptask game --agent done fix crash --proof pr:o/game#12 commit:${OID:0:12}"
}

@test "reap: an item whose PR is in another of the project's repos proves its commit in that repo's checkout" {
  # NEGATIVE CONTROL: proved in the project's own checkout (game), the tools commit read
  # "evidence ... is not a commit in .../repos/game" and the row stayed started every pass (ar-965).
  landed_item MERGED 'o/tools#9'
  git init -q --bare "$SANDBOX/tools.git"
  git -c init.defaultBranch=main init -q "$SANDBOX/repos/tools"
  git -C "$SANDBOX/repos/tools" -c user.name=t -c user.email=t@t commit -q --allow-empty -m "tools fix (#9)"
  git -C "$SANDBOX/repos/tools" remote add origin "$SANDBOX/tools.git"
  git -C "$SANDBOX/repos/tools" push -q origin HEAD:main
  TOID=$(git -C "$SANDBOX/repos/tools" rev-parse HEAD)
  jq --arg d "$SANDBOX/repos/tools" '.trackers.tools = {repo: "tools"} | .paths[$d] = "tools"' "$DISPATCH_PROJECT_MAP" > "$SANDBOX/map.next"
  mv "$SANDBOX/map.next" "$DISPATCH_PROJECT_MAP"
  agent-queue set fix-crash "merged=$TOID" >/dev/null
  run cmd_reap
  assert_output --partial 'closed game: fix crash'
  run grep -F 'ptask game --agent done fix crash' "$NOTES_FIXTURE/calls.log"
  assert_output "notes --profile bnb ptask game --agent done fix crash --proof pr:o/tools#9 commit:${TOID:0:12}"
}

@test "reap: an item whose PR names a repo with no checkout leaves its row started" {
  landed_item MERGED 'o/tools#9'
  agent-queue set fix-crash "merged=$OID" >/dev/null
  run cmd_reap
  refute_output --partial 'closed game'
  grep -qF 'no merge proof: no checkout of the repo o/tools#9 names' "$FLEET_DISPATCH_DIR"/log.md || fail "no reason logged"
}

@test "reap: a done item's open PR keeps its row started past the orphan grace" {
  landed_item OPEN
  orphan_seen game 'fix crash' 73
  run cmd_reap
  assert_success
  refute_output --partial 'un-started'
  grep -qF -- '- [/] fix crash' "$NOTES_FIXTURE/rows.game.agent" || fail "row lost its start"
}

@test "reap: a done item's PR closed unmerged leaves the row to the orphan timer" {
  landed_item CLOSED
  orphan_seen game 'fix crash' 73
  run cmd_reap
  assert_output --partial 'un-started game: fix crash'
}

@test "reap: a bare pr: reads the project's checkout and counts a PR whose body has the item's stamp" {
  bare_pr $'Summary\r\nItem: fix-crash\r\nTask: gm-1'
  run cmd_reap
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR 12 merged)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .merged)" "$OID"
  grep -q "^gh pr view 12 .* in $SANDBOX/repos/game$" "$NOTES_FIXTURE/calls.log" || fail "not read from the project's checkout"
}

@test "reap: a bare pr: whose PR stamps another item, even one this slug prefixes, never closes the row" {
  bare_pr $'Summary\nItem: fix-crash-two'
  run cmd_reap
  assert_success
  refute_output --partial 'closed game'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '.merged // "none"')" none
}

@test "reap: a row an active item names, and a human-lane row the human started by hand, are never orphans" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-2 '- [/] linked <!-- id:gm-2 -->'
  row game human 'mine' '- [/] the human is on it'
  started_item linked lab:game-agent-9 '' '' 'board:game:gm-2' queued
  sed -i 's/^lane: human$/lane: agent/' "$AGENT_QUEUE_DIR"/queued/*-linked.md
  orphan_seen game gm-2 96
  run cmd_reap
  assert_success
  grep -qF -- '- [/] linked' "$NOTES_FIXTURE/rows.game.agent" || fail "a linked row was un-started"
  grep -qF -- '- [/] the human is on it' "$NOTES_FIXTURE/rows.game.human" || fail "a human row was un-started"
  [ ! -s "$FLEET_DISPATCH_DIR/orphans.tsv" ] || fail "tracked: $(cat "$FLEET_DISPATCH_DIR/orphans.tsv")"
}

# NEGATIVE CONTROL: before ar-1260 the sweep read the agent lane only, so this human-sheet row, started by
# its item (run:) and left with none, sat in Next up for good (5 were un-started by hand on 2026-11-09).
@test "reap: a human-sheet row the fleet started is un-started once it stays orphaned DISPATCH_ORPHAN_HOURS (ar-1260)" {
  project game beta "$SANDBOX/repos/game"
  row game human gm-7 '- [/] fix y <!-- id:gm-7 run:1109 -->'
  run unstart_orphans
  assert_success
  grep -qF -- '- [/] fix y' "$NOTES_FIXTURE/rows.game.human" || fail "un-started on first sight"
  grep -qP '^bnb\tgame\tgm-7\t[0-9]+\thuman$' "$FLEET_DISPATCH_DIR/orphans.tsv" || fail "first sighting not recorded: $(cat "$FLEET_DISPATCH_DIR/orphans.tsv")"
  # An agent-lane sighting of the same key is another row's: it does not age this one.
  : > "$FLEET_DISPATCH_DIR/orphans.tsv"; orphan_seen game gm-7 73
  run unstart_orphans
  refute_output --partial 'un-started'
  grep -qP '^bnb\tgame\tgm-7\t[0-9]+\thuman$' "$FLEET_DISPATCH_DIR/orphans.tsv" || fail "human sighting lost"
  printf 'bnb\tgame\tgm-7\t%s\thuman\n' "$(( $(date +%s) - 73 * 3600 ))" > "$FLEET_DISPATCH_DIR/orphans.tsv"
  run unstart_orphans
  assert_success
  assert_output --partial 'un-started game: gm-7'
  grep -qF -- '- [ ] fix y' "$NOTES_FIXTURE/rows.game.human" || fail "row still started"
  grep -qxF 'notes --profile bnb ptask game unstart gm-7' "$NOTES_FIXTURE/calls.log" || fail "not un-started on the human sheet: $(cat "$NOTES_FIXTURE/calls.log")"
  assert_equal "$(jq -r 'select(.key == "gm-7") | .lane + " " + .verdict + ": " + .reason' "$FLEET_DISPATCH_DIR/verdicts.jsonl")" 'human failed: started 72h with no queue item'
  [ ! -s "$FLEET_DISPATCH_DIR/orphans.tsv" ] || fail "un-started row still tracked: $(cat "$FLEET_DISPATCH_DIR/orphans.tsv")"
}

@test "reap: a human-sheet row with no run: is the human's even when an ended item named it, and a live item holds a run: row (ar-1260)" {
  project game beta "$SANDBOX/repos/game"
  # The human flipped it by hand after a cancelled run: no run:, so it is theirs.
  row game human gm-7 '- [/] fix y <!-- id:gm-7 -->'
  started_item gone lab:game-agent-7 '' '' 'board:game:gm-7'
  cp "$NOTES_FIXTURE/rows.game.human" "$SANDBOX/rows.kept"
  agent-queue move gone done --status cancelled >/dev/null
  mv "$SANDBOX/rows.kept" "$NOTES_FIXTURE/rows.game.human"
  mkdir -p "$FLEET_DISPATCH_DIR"
  printf 'bnb\tgame\tgm-7\t%s\thuman\n' "$(( $(date +%s) - 73 * 3600 ))" > "$FLEET_DISPATCH_DIR/orphans.tsv"
  run unstart_orphans
  assert_success
  refute_output --partial 'un-started'
  grep -qF -- '- [/] fix y' "$NOTES_FIXTURE/rows.game.human" || fail "the human's own start was undone"
  [ ! -s "$FLEET_DISPATCH_DIR/orphans.tsv" ] || fail "tracked: $(cat "$FLEET_DISPATCH_DIR/orphans.tsv")"
  # A run: row a live item names keeps its start whatever its age.
  row game human gm-8 '- [/] fix z <!-- id:gm-8 run:1109 -->'
  started_item again lab:game-agent-8 '' '' 'board:game:gm-8' queued
  printf 'bnb\tgame\tgm-8\t%s\thuman\n' "$(( $(date +%s) - 73 * 3600 ))" > "$FLEET_DISPATCH_DIR/orphans.tsv"
  run unstart_orphans
  assert_success
  refute_output --partial 'un-started'
  grep -qF -- '- [/] fix z' "$NOTES_FIXTURE/rows.game.human" || fail "a linked row was un-started"
}

# NEGATIVE CONTROL for the column split: with tab as the separator, an empty marker took the brief's
# place, so this plan row lost its chain's hold.
@test "reap: an agent plan row with no marker keeps its brief, so its live chain holds it (ar-1260)" {
  project game beta "$SANDBOX/repos/game"
  printf '# pp\n\n## Phases\n\n- [ ] P1 one\n' > "$SANDBOX/pp.md"
  row game agent 'plan pp' '- [/] plan pp: run its open phases'
  jq -cn --arg d "$(plan_row_task "$SANDBOX/pp.md")" \
    '{rows: [{profile: "bnb", project: "game", lane: "agent", id: null, text: "plan pp", state: "doing", raw: "- [/] plan pp: run its open phases", details: [$d]}]}' > "$SANDBOX/board.json"
  notes() {
    if [ "$*" = 'board --json' ]; then cat "$SANDBOX/board.json"
    else command notes "$@"; fi
  }
  started_item pp-p1 lab:game-agent-9 '' '' auto:plan-row queued
  sed -i "s|^mode: oneshot\$|mode: oneshot\nplan: $SANDBOX/pp.md|" "$AGENT_QUEUE_DIR"/queued/*-pp-p1.md
  orphan_seen game 'plan pp' 96
  run unstart_orphans
  assert_success
  refute_output --partial 'un-started'
  grep -qF -- '- [/] plan pp' "$NOTES_FIXTURE/rows.game.agent" || fail "a plan row with a live chain was un-started"
}

@test "reap: a human-sheet row on a profile with automation off is never an orphan (ar-1260)" {
  project game beta "$SANDBOX/repos/game"
  row game human gm-7 '- [/] fix y <!-- id:gm-7 run:1109 -->'
  jq -cn --arg r '- [/] fix y <!-- id:gm-7 run:1109 -->' \
    '{rows: [{profile: "work", project: "game", lane: "human", id: "gm-7", state: "doing", automation: false, raw: $r}]}' > "$SANDBOX/board.json"
  notes() {
    if [ "$*" = 'board --json' ]; then cat "$SANDBOX/board.json"
    else command notes "$@"; fi
  }
  mkdir -p "$FLEET_DISPATCH_DIR"
  printf 'work\tgame\tgm-7\t%s\thuman\n' "$(( $(date +%s) - 73 * 3600 ))" > "$FLEET_DISPATCH_DIR/orphans.tsv"
  run unstart_orphans
  assert_success
  refute_output --partial 'un-started'
  grep -qF -- '- [/] fix y' "$NOTES_FIXTURE/rows.game.human" || fail "the human's tracker row was un-started"
  [ ! -s "$FLEET_DISPATCH_DIR/orphans.tsv" ] || fail "tracked: $(cat "$FLEET_DISPATCH_DIR/orphans.tsv")"
}

# NEGATIVE CONTROL: before ar-3262 no item named the plan row, so it was un-started past the grace
# while its chain still ran.
@test "reap: a started plan row keeps its start while an item of its plan's chain is active" {
  project game beta "$SANDBOX/repos/game"
  printf '# pp\n\n## Phases\n\n- [ ] P1 one\n' > "$SANDBOX/pp.md"
  row game agent gm-9 '- [/] plan pp: run its open phases <!-- id:gm-9 -->'
  jq -cn --arg d "$(plan_row_task "$SANDBOX/pp.md")" \
    '{rows: [{profile: "bnb", project: "game", lane: "agent", id: "gm-9", state: "doing", tags: [], details: [$d]}]}' > "$SANDBOX/board.json"
  notes() {
    if [ "$*" = 'board --json' ]; then cat "$SANDBOX/board.json"
    else command notes "$@"; fi
  }
  started_item pp-p1 lab:game-agent-9 '' '' auto:plan-row queued
  sed -i "s|^mode: oneshot\$|mode: oneshot\nplan: $SANDBOX/pp.md|" "$AGENT_QUEUE_DIR"/queued/*-pp-p1.md
  orphan_seen game gm-9 96
  run unstart_orphans
  assert_success
  refute_output --partial 'un-started'
  grep -qF -- '- [/] plan pp' "$NOTES_FIXTURE/rows.game.agent" || fail "a plan row with a live chain was un-started"
  [ ! -s "$FLEET_DISPATCH_DIR/orphans.tsv" ] || fail "tracked: $(cat "$FLEET_DISPATCH_DIR/orphans.tsv")"
  # The chain gone and the row still started, it is an orphan like any other.
  rm "$AGENT_QUEUE_DIR"/queued/*-pp-p1.md
  orphan_seen game gm-9 96
  run unstart_orphans
  assert_success
  assert_output --partial 'un-started game: gm-9'
}

@test "reap: a live item's started row keeps its start when the board's key for it is its text with tags (ar-206)" {
  # NEGATIVE CONTROL: rows() keyed by the list's text column (no id from the marker), the row read as an
  # orphan, was un-started past the grace with its session still up, as agent-29's was on 2026-10-28.
  project game beta "$SANDBOX/repos/game"
  # The real `ptask list` key is the row's text with its tags, not its id: rows() must read the id off the marker.
  row game agent 'fix(core): slots #tier/3 #size/m' '- [/] fix(core): slots #tier/3 #size/m #c1028 #low <!-- id:gm-4 run:1112 -->'
  started_item slots lab:game-agent-4 '' '' 'board:game:gm-4'
  sed -i 's/^lane: human$/lane: agent/' "$AGENT_QUEUE_DIR"/running/*-slots.md
  printf 'game-agent-4\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  # Both keys seen past the grace, so a reap that read the text key would un-start now, not just record it.
  orphan_seen game gm-4 96
  orphan_seen game 'fix(core): slots #tier/3 #size/m' 96
  run cmd_reap
  assert_success
  refute_output --partial 'un-started'
  grep -qF -- '- [/] fix(core): slots' "$NOTES_FIXTURE/rows.game.agent" || fail "a live item's tagged row was un-started"
  [ -n "$(qitem running slots)" ] || fail "the live item moved"
  [ ! -s "$FLEET_DISPATCH_DIR/orphans.tsv" ] || fail "tracked: $(cat "$FLEET_DISPATCH_DIR/orphans.tsv")"
}

@test "reap: a queue it cannot read un-starts no orphan" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-3 '- [/] fix y <!-- id:gm-3 -->'
  orphan_seen game gm-3 96
  stub agent-queue 'exit 1'
  run cmd_reap
  grep -qF -- '- [/] fix y' "$NOTES_FIXTURE/rows.game.agent" || fail "un-started blind"
  grep -q gm-3 "$FLEET_DISPATCH_DIR/orphans.tsv" || fail "first sighting lost"
}

@test "reap: a session several Claudes share says nothing about one item, so it never flips to waiting and a false waiting comes back" {
  started_item shared-1 hub:dotfiles
  started_item shared-2 hub:dotfiles '' '' human waiting
  started_item alone lab:game-agent-1
  printf 'dotfiles\n' > "$NOTES_FIXTURE/tmux.sessions.hub"
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'printf "%s\n" "{\"target\":\"hub/dotfiles:1\",\"status\":\"waiting\"}" "{\"target\":\"hub/dotfiles:2\",\"status\":\"busy\"}" "{\"target\":\"lab/game-agent-1:1\",\"status\":\"waiting\"}" "{\"target\":\"lab/game-agent-1:2\",\"status\":\"shell\"}"'
  stub agent-ask 'exit 0'
  run cmd_reap
  assert_success
  [ -n "$(qitem running shared-1)" ] || fail "a shared session flipped its item to waiting"
  [ -n "$(qitem running shared-2)" ] || fail "a false waiting on a shared session stayed"
  # Negative control: a shell window does not make a session shared, so its one Claude still counts.
  [ -n "$(qitem waiting alone)" ] || fail "a session with one Claude stopped reading as waiting"
}

@test "reap: a codex or opencode row beside a Claude is no second Claude, so the session is not shared (ar-4125)" {
  started_item alone lab:game-agent-1
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'printf "%s\n" "{\"target\":\"lab/game-agent-1:1\",\"harness\":\"claude\",\"status\":\"waiting\"}" "{\"target\":\"lab/game-agent-1:2\",\"harness\":\"codex\",\"status\":\"busy\"}"'
  stub agent-ask 'exit 0'
  run cmd_reap
  assert_success
  [ -n "$(qitem waiting alone)" ] || fail "a harness row beside the Claude made its session shared"
}

@test "record keeps each pane's session, window and cwd, with the conversation found under the pane" {
  record_setup
  world '10 1000' "$PANE1" "$PANE2"
  echo '{"pane":"lab/%2","session_id":"another-world","cwd":"/x"}' >> "$NOTES_FIXTURE/panel.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  assert_equal "$(jq -c '[.server, .instance]' "$RECORD")" '["hub","10 1000"]'
  assert_equal "$(jq -c '.panes[0]' "$RECORD")" '{"session":"dotfiles","window":"crash","cwd":"/work/tree","claude":"conv-1"}'
  assert_equal "$(jq -c '.panes[1]' "$RECORD")" '{"session":"dotfiles","window":"zsh","cwd":"/plain/dir","claude":""}'
  assert_not_called 'agent-notify'
}

@test "record: a codex, opencode or agy row in a pane is no Claude conversation, so restore never resumes it as one (ar-4125)" {
  record_setup
  world '10 1000' "$PANE1" "$PANE2"
  # agent-panel lists every harness; only the claude row's session id is a conversation to reopen
  printf '%s\n' '{"pane":"hub/%1","harness":"claude","session_id":"conv-1","cwd":"/work/tree"}' \
    '{"pane":"hub/%2","harness":"codex","session_id":"thread-9","cwd":"/plain/dir"}' > "$NOTES_FIXTURE/panel.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  assert_equal "$(jq -c '[.panes[].claude]' "$RECORD")" '["conv-1",""]'
  # negative control: the same pane as a claude row is recorded
  printf '%s\n' '{"pane":"hub/%2","harness":"claude","session_id":"conv-2","cwd":"/plain/dir"}' > "$NOTES_FIXTURE/panel.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_equal "$(jq -c '[.panes[].claude]' "$RECORD")" '["","conv-2"]'
}

@test "record keeps the last record when agent-panel fails, and still sees a server die" {
  record_setup
  world '10 1000' "$PANE1"
  "$REPO_ROOT/.local/bin/fleet-dispatch" record
  stub agent-panel 'exit 1'
  world '10 1000' "$PANE2"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_output --partial 'agent-panel failed'
  assert_equal "$(jq -r '.panes[0].claude' "$RECORD")" conv-1
  world ''
  "$REPO_ROOT/.local/bin/fleet-dispatch" record 2>/dev/null
  assert_called 'tmux hub server died 1 conversation(s)'
  [ -f "$LOST" ] || fail "record not kept as lost"
}

@test "record pages once when a server dies and keeps its last record for restore" {
  record_setup
  world '10 1000' "$PANE1"
  "$REPO_ROOT/.local/bin/fleet-dispatch" record
  world ''
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  assert_called 'agent-notify -p high -t tmux hub server died 1 conversation(s) were on it'
  [ -f "$LOST" ] && [ ! -f "$RECORD" ] || fail "record not kept as lost"
  "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_equal "$(grep -c 'agent-notify' "$NOTES_FIXTURE/calls.log")" 1
}

@test "a planned reboot (the session-snapshot marker, older than the boot) keeps the lost record and does not page" {
  record_setup
  : > "$HOME/.agent/maintenance"
  touch -d '-10 minutes' "$HOME/.agent/maintenance"
  export FLEET_BOOT_TIME=$(( $(date +%s) - 120 ))
  world '10 1000' "$PANE1"
  "$REPO_ROOT/.local/bin/fleet-dispatch" record
  world ''
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  [ -f "$LOST" ] || fail "record not kept as lost"
  ! grep -q 'agent-notify' "$NOTES_FIXTURE/calls.log" || fail "a planned reboot paged"
}

@test "a marker newer than the boot (down, no reboot yet) still pages a server death" {
  record_setup
  : > "$HOME/.agent/maintenance"
  export FLEET_BOOT_TIME=$(( $(date +%s) - 3600 ))
  world '10 1000' "$PANE1"
  "$REPO_ROOT/.local/bin/fleet-dispatch" record
  world ''
  "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_called 'agent-notify -p high -t tmux hub server died'
}

@test "record sees a server restarted between two records, and a later empty death keeps the lost record" {
  record_setup
  world '10 1000' "$PANE1"
  "$REPO_ROOT/.local/bin/fleet-dispatch" record
  world '11 2000' "$PANE2"
  "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_called 'tmux hub server died 1 conversation(s)'
  assert_equal "$(jq -r '.panes[0].claude' "$LOST")" conv-1
  assert_equal "$(jq -r .instance "$RECORD")" '11 2000'
  world ''
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_called 'tmux hub server died 0 conversation(s)'
  assert_equal "$(jq -r '.panes[0].claude' "$LOST")" conv-1
  [ ! -f "$RECORD" ] || fail "an empty record stayed"
}

@test "restore keeps a record that grew during its walk, so a rerun reopens the new death's conversations" {
  restore_setup
  lost_pane one "$SANDBOX/repos/game" conv-1
  # A death world_lost adds while the restore walks the record.
  stub tmx 'echo "tmx $*" >> "$NOTES_FIXTURE/calls.log"
    f="$FLEET_DISPATCH_DIR/panes/hub.lost.json"; jq ".panes += [{session: \"dotfiles\", window: \"two\", cwd: \"/x\", claude: \"conv-2\"}]" "$f" > "$f.n" && mv "$f.n" "$f"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_failure
  assert_output --partial 'hub: its record grew during the restore'
  assert_equal "$(jq -r '.panes[1].claude' "$FLEET_DISPATCH_DIR/panes/hub.lost.json")" conv-2
}

@test "restore reopens each conversation in its last mode and skips what must not come back" {
  restore_setup
  G="$SANDBOX/repos/game"
  lost_pane planned "$G" conv-plan
  lost_pane working "$G" conv-work
  lost_pane armed "$G" conv-armed
  lost_pane closed "$G" conv-closed
  lost_pane alive "$G" conv-alive
  lost_pane moved "$SANDBOX/no-such-dir" conv-moved
  lost_pane shell "$G" ''
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; echo "wt: not a worktree path" >&2; exit 1'
  transcript conv-plan '{"permissionMode":"bypassPermissions"}
{"type":"permission-mode","permissionMode":"plan"}'
  transcript conv-work '{"permissionMode":"bypassPermissions"}'
  : > "$HOME/.agent/spin-down/conv-armed.request"
  : > "$HOME/.agent/spin-down/conv-closed.fired"
  lost_pane otheracct "$G" conv-other
  mkdir -p "$HOME/.claude-work/sessions"
  printf '{"pid":%s,"sessionId":"conv-other"}' "$$" > "$HOME/.claude-work/sessions/$$.json"
  printf '{"pid":%s,"sessionId":"conv-alive"}' "$$" > "$HOME/.claude/sessions/$$.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_success
  assert_called 'tmx ensure hub'
  assert_called "-n planned -c $G ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --permission-mode plan --allow-dangerously-skip-permissions --resume conv-plan"
  assert_called "-n working -c $G ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --permission-mode bypassPermissions --resume conv-work"
  for skipped in conv-armed conv-closed conv-alive conv-other conv-moved; do assert_not_called "--resume $skipped"; done
  assert_output --partial 'hub:dotfiles:armed: wound down on purpose, skipped'
  assert_output --partial 'hub:dotfiles:closed: wound down on purpose, skipped'
  assert_output --partial 'hub:dotfiles:alive: already running, skipped'
  assert_output --partial 'hub:dotfiles:otheracct: already running, skipped'
  assert_output --partial 'hub:dotfiles:moved: '"$SANDBOX/no-such-dir"' is gone and wt could not put it back (wt: not a worktree path), skipped (claude --resume conv-moved)'
  assert_output --partial 'hub:dotfiles:shell: no conversation, not reopened'
  assert_output --partial 'hub: reopened 2, failed 0'
  [ -f "$FLEET_DISPATCH_DIR/panes/hub.restored.json" ] && [ ! -f "$FLEET_DISPATCH_DIR/panes/hub.lost.json" ] ||
    fail "a finished restore left its record"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_output --partial 'no lost server on record'
}

@test "restore puts a reaped worktree back with wt revive, on the branch its conversation last ran on, before the resume (ar-2902)" {
  restore_setup
  W="$SANDBOX/reaped-wt"
  lost_pane back "$W" conv-back
  transcript conv-back '{"gitBranch":"main","type":"user"}
{"type":"user","message":{"content":"quotes \"gitBranch\":\"decoy\""},"gitBranch":"agent-1-branch"}'
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; mkdir -p "$2"; echo "revived x on agent-1-branch"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore --dry-run
  assert_success
  assert_output --partial "would reopen conv-back in $W (gone: wt revive is tried first)"
  assert_not_called "wt revive"
  [ ! -d "$W" ] || fail "a dry run put the tree back"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_success
  assert_called "wt revive $W --branch agent-1-branch"
  assert_called "-n back -c $W "
  assert_called "--resume conv-back"
  assert_output --partial 'hub:dotfiles:back: revived x on agent-1-branch'
  assert_output --partial 'hub: reopened 1, failed 0'
}

@test "restore reopens a conversation that several queue items list, with the running one updated last (ar-2676)" {
  restore_setup
  G="$SANDBOX/repos/game"
  lost_pane working "$G" conv-two
  CLAUDE_CODE_SESSION_ID=conv-two agent-queue add --project game --running --slug hub-old "hub old" >/dev/null
  agent-queue add --project game --running --slug hub-new "hub new" >/dev/null
  agent-queue claim hub-new --sid conv-two >/dev/null
  touch -d '2 hours ago' "$(qitem running hub-old)"
  # A review item written last (a PR poller) still loses to a running one.
  agent-queue add --project game --running --slug hub-pr "hub pr" >/dev/null
  agent-queue claim hub-pr --sid conv-two >/dev/null
  agent-queue move hub-pr review >/dev/null
  touch "$(qitem review hub-pr)"
  # The ambiguity mine reports to every other caller stays.
  run agent-queue mine --sid conv-two
  assert_failure 2
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore --dry-run
  assert_success
  assert_output --partial "hub:dotfiles:working: would reopen conv-two in $G (bypassPermissions) for queue item hub-new, prompted to carry on"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_success
  assert_output --partial 'hub:dotfiles:working: reopened in bypassPermissions for queue item hub-new'
  assert_called 'AGENT_QUEUE_ITEM=hub-new'
  # A hand resume with no --item takes the same one instead of refusing.
  touch -d '3 hours ago' "$(qitem running hub-new)"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server hub --session dotfiles --window hand --cwd "$G" --resume conv-two
  assert_success
  assert_called 'AGENT_QUEUE_ITEM=hub-old'
}

@test "restore reopens a conversation with the queue item that lists it, and a joined window takes no session" {
  restore_setup
  G="$SANDBOX/repos/game"
  lost_pane working "$G" conv-item
  CLAUDE_CODE_SESSION_ID=conv-item agent-queue add --project game --running --slug hub-work "hub work" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_success
  assert_output --partial 'hub:dotfiles:working: reopened in bypassPermissions for queue item hub-work, prompted to carry on'
  # A running item's conversation gets the restore prompt as its first message, naming the item.
  assert_called "-n working -c $G AGENT_QUEUE_ITEM=hub-work ${LAUNCH_ENV}env -u CLAUDE_CONFIG_DIR claude --disallowedTools Workflow,ScheduleWakeup,Artifact --permission-mode bypassPermissions --resume conv-item fleet-dispatch\\ restore\\ reopened\\ this\\ session"
  assert_called 'Carry\ on\ with\ queue\ item\ hub-work\ from'
  f=$(qitem running hub-work)
  assert_equal "$(qfield "$f" origin)" resume
  assert_equal "$(qfield "$f" session)" ''
}

@test "restore tags each pane it reopens @fleet_restored with its record's time, joined window or new session, so its close timer runs on (ar-4141)" {
  restore_setup
  G="$SANDBOX/repos/game"
  lost_pane mine "$G" conv-human
  f="$FLEET_DISPATCH_DIR/panes/hub.lost.json"
  jq '.at = "2026-11-20T14:36:00-08:00"' "$f" > "$f.new" && mv "$f.new" "$f"
  at=$(date -d 2026-11-20T14:36:00-08:00 +%s)
  echo %42 > "$NOTES_FIXTURE/tmux.new_pane"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_success
  assert_called "tmux -L hub set-option -pq -t %42 @fleet_restored $at"
  # A session the server no longer has comes back as a new session, whose pane new-session -P names.
  : > "$NOTES_FIXTURE/tmux.sessions.hub"
  : > "$NOTES_FIXTURE/calls.log"
  tmux_script 'case " $* " in *" new-session "*) echo %43 ;; esac; STUB_FALLTHROUGH=1'
  lost_pane mine "$G" conv-human
  jq '.at = "2026-11-20T14:36:00-08:00"' "$f" > "$f.new" && mv "$f.new" "$f"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_success
  assert_called 'new-session -d -P -F #{pane_id} -s dotfiles'
  assert_called "tmux -L hub set-option -pq -t %43 @fleet_restored $at"
  # A hand resume tags nothing: the human just opened it, so its age floor stands (negative control).
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" start --project game --server hub --session other --cwd "$G" --resume conv-human
  assert_success
  assert_not_called '@fleet_restored'
}

@test "restore prompts no conversation whose item waits, nor one with no item" {
  restore_setup
  G="$SANDBOX/repos/game"
  lost_pane waiting "$G" conv-wait
  lost_pane mine "$G" conv-human
  CLAUDE_CODE_SESSION_ID=conv-wait agent-queue add --project game --running --slug hub-wait "hub wait" >/dev/null
  agent-queue move hub-wait waiting >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore --dry-run
  assert_success
  assert_output --partial "hub:dotfiles:waiting: would reopen conv-wait in $G (bypassPermissions) for queue item hub-wait"
  refute_output --partial 'prompted'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_success
  assert_called '--resume conv-wait'
  assert_called '--resume conv-human'
  assert_not_called 'restore\ reopened'
}

@test "restore keeps the record when a reopen fails, so a rerun finishes it" {
  restore_setup
  lost_pane one "$SANDBOX/repos/game" conv-1
  tmux_script 'case "$*" in *new-window*) exit 1 ;; *has-session*) exit 0 ;; esac'
  stub agent-notify 'echo "agent-notify $*" >> "$NOTES_FIXTURE/calls.log"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_failure
  assert_output --partial 'hub: reopened 0, failed 1'
  [ -f "$FLEET_DISPATCH_DIR/panes/hub.lost.json" ] || fail "lost the record"
  # A hand restore prints its failure to the one who ran it, and pages nothing.
  assert_not_called 'reopen failed'
  # In fleet-restore.service nobody reads the walk, so the failure pages (ar-3601).
  FLEET_RESTORE_PAGE=1 run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_failure
  assert_called 'agent-notify -p normal -t restore: a reopen failed on'
  assert_called '1 conversation(s) are still on lost pane records'
}

@test "a walk keeps the owed marker for a lost record it never read, and clears it once every record was walked (ar-3601)" {
  paced_restore 0
  # The walk read hub's record; a lab record that appeared while it ran was not in it.
  echo '{"server":"lab","panes":[{"session":"s","window":"w","cwd":"/x","claude":"c"}]}' > "$FLEET_DISPATCH_DIR/panes/lab.lost.json"
  echo '{"server":"hub","panes":[]}' > "$FLEET_DISPATCH_DIR/panes/hub.lost.json"
  RESTORE_OWED=() RESTORE_WALKED=("$FLEET_DISPATCH_DIR/panes/hub.lost.json")
  run restore_pace   # run: no hold makes agent-hold show exit 1, which bats -e would take for a failure
  assert_success
  [ -e "$FLEET_DISPATCH_DIR/panes/.restore-owed" ] || fail "a record the walk never read lost its retry"
  RESTORE_WALKED+=("$FLEET_DISPATCH_DIR/panes/lab.lost.json")
  run restore_pace
  assert_success
  [ ! -e "$FLEET_DISPATCH_DIR/panes/.restore-owed" ] || fail "the marker outlived a walk of every record"
}

@test "restore --dry-run says what it would do and touches nothing" {
  restore_setup
  lost_pane one "$SANDBOX/repos/game" conv-1
  transcript conv-1 '{"permissionMode":"plan"}'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore --dry-run
  assert_success
  assert_output --partial "would reopen conv-1 in $SANDBOX/repos/game (plan)"
  assert_not_called 'tmx ensure'
  assert_not_called '--resume'
  [ -f "$FLEET_DISPATCH_DIR/panes/hub.lost.json" ] || fail "a dry run consumed the record"
}

# 2026-11-19: a walk inside session-snapshot-up.service reopened 12 of 23 before its 600s start timeout
# killed up with dispatch held and agentctl paused (ar-3601). --defer walks nothing in its caller.
@test "restore --defer hands the walk to fleet-restore.service, owes it, and reopens nothing itself" {
  restore_setup
  local i
  for ((i = 1; i <= 23; i++)); do lost_pane "w$i" "$SANDBOX/repos/game" "conv-$i"; done
  stub systemctl 'echo "systemctl $*" >> "$NOTES_FIXTURE/calls.log"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore --defer
  assert_success
  assert_output --partial 'restore: handed 23 conversation(s) on 1 lost record(s) to fleet-restore.service'
  assert_called 'systemctl --user start --no-block fleet-restore.service'
  assert_not_called '--resume'
  assert_not_called 'tmx ensure'
  assert_equal "$(cat "$FLEET_DISPATCH_DIR/panes/.restore-owed")" 23
  [ -f "$FLEET_DISPATCH_DIR/panes/hub.lost.json" ] || fail "a handed-over walk consumed the record"
  # A unit that will not start is said, and owed still, so a hand restore finishes it.
  stub systemctl 'exit 1'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore --defer
  assert_failure 1
  assert_output --partial 'could not start fleet-restore.service; 23 conversation(s) still wait'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore --defer --server hub
  assert_failure 2
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore --defer --dry-run
  assert_failure 2
}

@test "restore --defer with no lost record starts no walk" {
  restore_setup
  stub systemctl 'echo "systemctl $*" >> "$NOTES_FIXTURE/calls.log"'
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore --defer
  assert_success
  assert_output --partial 'restore: no lost server on record'
  assert_not_called 'fleet-restore'
  [ ! -e "$FLEET_DISPATCH_DIR/panes/.restore-owed" ] || fail "nothing lost, yet a walk is owed"
}

@test "record on the lease holder runs on every other worker with --here, says nothing of one that does not answer, and fails on one that fails" {
  record_setup
  world '10 1000' "$PANE1"
  sandbox_fleet --self hp 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  assert_output 'hp: did its own'
  assert_called '192.0.2.40 PATH="$HOME/.local/bin:$PATH" LANG="${LANG:-C.UTF-8}" exec env '\''fleet-dispatch'\'' '\''record'\'' '\''--here'\'''
  assert_called 'idle-worker PATH='
  assert_not_called ' state PATH='
  [ -f "$RECORD" ] || fail "this machine's own record was not kept"
  # --here, the call a worker gets, asks no one.
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record --here
  assert_success
  assert_not_called 'ssh'
  # A machine that does not hold the fleet lease keeps its own record and asks no one: the holder fans out.
  : > "$NOTES_FIXTURE/calls.log"
  FLEET_LEASE_STUB_RC=1 run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  assert_not_called 'ssh'
  sandbox_fleet --self hp 4
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_failure
  assert_output --partial 'record: hp exited 4'
}

@test "record on the lease holder takes each worker's queue-item events into this record from that worker's cursor, and a worker that does not answer keeps its cursor (ar-4993)" {
  record_setup
  world '10 1000' "$PANE1"
  sandbox_fleet --self hp 0
  # hp reads its record for the awk call and does its own pane record for the rest; idle-worker is not reached.
  stub ssh 'echo "ssh $*" >> "$NOTES_FIXTURE/calls.log"; [[ "$*" == *192.0.2.40* ]] || exit 255
case "${@: -1}" in *awk*) eval "${@: -1}" ;; *) echo "did its own" ;; esac'
  export WORKER_RECORD_DIR="$SANDBOX/cursors"
  # What `notes ingest import` is told: the stub keeps its stdin and answers with the newest instant it saw.
  stub notes 'cat > "$NOTES_FIXTURE/imported.log"; echo 2026-11-23T12:05:00.000000000-08:00'
  mkdir -p "$HOME/.local/state/notes"
  printf '%s\n' '{"ts":"2026-11-23T12:00:00.000000000-08:00","item":"a"}' \
    '{"ts":"2026-11-23T12:05:00.000000000-08:00","item":"b"}' > "$HOME/.local/state/notes/ingest.jsonl"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  assert_equal "$(jq -r .item "$NOTES_FIXTURE/imported.log" | paste -sd,)" "a,b"
  assert_equal "$(cat "$WORKER_RECORD_DIR/hp")" "2026-11-23T12:05:00.000000000-08:00"
  [ ! -e "$WORKER_RECORD_DIR/idle-worker" ] || fail "a worker that did not answer got a cursor"
  # The next read starts at the cursor: the line before it is not asked for again.
  printf '%s\n' '{"ts":"2026-11-23T12:07:00.000000000-08:00","item":"c"}' >> "$HOME/.local/state/notes/ingest.jsonl"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  assert_equal "$(jq -r .item "$NOTES_FIXTURE/imported.log" | paste -sd,)" "b,c"
  # --here, the call a worker gets, reads nothing; neither does a machine without the lease.
  : > "$NOTES_FIXTURE/imported.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record --here
  FLEET_LEASE_STUB_RC=1 run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  [ ! -s "$NOTES_FIXTURE/imported.log" ] || fail "read a worker's record without the lease"
}

# ar-6548: a worker's close wakes only its own dispatch dir, where no kick runs; 18 of the 91 closes no kick read
# within 60 s on 2026-11-28 were razer-laptop's. The holder's minute record carries them to a wake here.
@test "record on the lease holder wakes a kick for a worker's close or add, once each, and never for a start (ar-6548)" {
  record_setup
  world '10 1000' "$PANE1"
  sandbox_fleet --self hp 0
  stub ssh '[[ "$*" == *192.0.2.40* ]] || exit 255
case "${@: -1}" in *awk*) eval "${@: -1}" ;; *) echo "did its own" ;; esac'
  export WORKER_RECORD_DIR="$SANDBOX/cursors"
  stub notes 'cat > /dev/null'   # no cursor: every read sees every line again, as the two-hour repeat does
  mkdir -p "$HOME/.local/state/notes"
  local f="$HOME/.local/state/notes/ingest.jsonl" wake="$FLEET_DISPATCH_DIR/.wake"
  # Negative control: a start on the worker frees no slot and adds nothing, so it wakes nothing.
  echo '{"ts":"2026-11-28T10:00:00.000000000-08:00","action":"item-moved","to":"running","stage":"queue","item":"a"}' > "$f"
  rm -f "$wake"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  [ ! -e "$wake" ] || fail "a worker's start woke a kick: $(cat "$wake")"
  echo '{"ts":"2026-11-28T10:01:00.000000000-08:00","action":"item-moved","to":"done","stage":"queue","item":"a"}' >> "$f"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  run cat "$wake"
  assert_output --regexp '^[0-9]+ record: hp closed or queued an item \(2026-11-28T10:01:00\.000000000-08:00\)$'
  # The next read sees the close again and wakes nothing for it.
  rm -f "$wake"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  [ ! -e "$wake" ] || fail "a repeated line woke a kick again: $(cat "$wake")"
  echo '{"ts":"2026-11-28T10:02:00.000000000-08:00","action":"item-added","to":"queued","stage":"queue","item":"b"}' >> "$f"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_success
  grep -qF '(2026-11-28T10:02:00.000000000-08:00)' "$wake" || fail "a worker's add woke no kick"
}

@test "restore reopens each worker's own sessions there with its flags, and a worker that does not answer is said, not failed" {
  restore_setup
  sandbox_fleet --self hp 0
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore --server hub --dry-run
  assert_success
  assert_called '192.0.2.40 PATH="$HOME/.local/bin:$PATH" LANG="${LANG:-C.UTF-8}" exec env '\''fleet-dispatch'\'' '\''restore'\'' '\''--here'\'' '\''--server'\'' '\''hub'\'' '\''--dry-run'\'''
  assert_not_called ' state PATH='
  assert_line 'hp: did its own'
  assert_output --partial 'restore: idle-worker did not answer; its own record stays there'
  : > "$NOTES_FIXTURE/calls.log"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore --here
  assert_success
  assert_not_called 'ssh'
  sandbox_fleet --self hp 1
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_failure
  assert_output --partial 'restore: hp exited 1'
}

@test "a server that dies again keeps the lost record a restore only part finished, and adds the new conversations once" {
  record_setup
  PANE3=$'%3\tdotfiles\tfresh\t/fresh/dir'
  echo '{"pane":"hub/%3","session_id":"conv-3","cwd":"/fresh"}' >> "$NOTES_FIXTURE/panel.json"
  world '10 1000' "$PANE1" "$PANE2"
  "$REPO_ROOT/.local/bin/fleet-dispatch" record
  sed -i 's|/work/tree|/moved/tree|' "$NOTES_FIXTURE/panel.json"
  world '11 2000' "$PANE1" "$PANE3" "$PANE2"
  "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_equal "$(jq -c '[.panes[].claude]' "$LOST")" '["conv-1",""]'
  world ''
  "$REPO_ROOT/.local/bin/fleet-dispatch" record
  assert_equal "$(jq -c '[.panes[].claude]' "$LOST")" '["","conv-1","conv-3"]'
  assert_equal "$(jq -r '.panes[] | select(.claude == "conv-1") | .cwd' "$LOST")" /moved/tree
  [ ! -f "$RECORD" ] || fail "the dead record stayed"
}

@test "reap settles a claude-lazer item whose claude exited, like claude's; an opencode one waits for its session to end" {
  project game beta "$SANDBOX/repos/game"
  started_item lazer lab:game-agent-1
  sed -i 's/^agent: claude/agent: claude-lazer/' "$AGENT_QUEUE_DIR"/running/*-lazer.md
  started_item oc lab:game-agent-2
  sed -i 's/^agent: claude/agent: opencode/' "$AGENT_QUEUE_DIR"/running/*-oc.md
  printf 'game-agent-%s\n' 1 2 > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-9:1\",\"status\":\"busy\",\"session_id\":\"s9\"}"'
  stub agent-ask 'exit 0'
  export DISPATCH_REAP_CONFIRM=0   # a miss settles on the second reap
  "$REPO_ROOT/.local/bin/fleet-dispatch" reap >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" reap
  assert_success
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-lazer.md 2>/dev/null)" ] || fail "a claude-lazer item whose claude exited stayed active"
  [ -n "$(qitem running oc)" ] || fail "an opencode run was settled while its session lives"
}

@test "reap settles a lazer-reserve item whose claude exited: its launcher is claude-lazer" {
  route_ready
  started_item routed lab:game-agent-1
  sed -i 's/^agent: claude/agent: lazer-reserve/' "$AGENT_QUEUE_DIR"/running/*-routed.md
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-9:1\",\"status\":\"busy\",\"session_id\":\"s9\"}"'
  stub agent-ask 'exit 0'
  export DISPATCH_REAP_CONFIRM=0   # a miss settles on the second reap
  "$REPO_ROOT/.local/bin/fleet-dispatch" reap >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" reap
  assert_success
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-routed.md 2>/dev/null)" ] || fail "a routed item whose claude exited stayed active"
}

@test "reap leaves an item alone while its worker does not answer, and settles it once the worker says the session is gone" {
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50'
  remote_item fix-crash
  echo 255 > "$NOTES_FIXTURE/ssh.rc"
  run cmd_reap
  assert_success
  [ -n "$(qitem running fix-crash)" ] || fail "reaped an item whose worker did not answer"
  # cannot-tell is live to every reader: its unit stays held on the worker.
  run live_runs
  assert_output 'game/ light razer-laptop'
  rm "$NOTES_FIXTURE/ssh.rc"
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  run cmd_reap
  [ -n "$(qitem running fix-crash)" ] || fail "reaped a live remote session"
  run live_runs
  assert_output 'game/ light razer-laptop'
  assert_equal "$(units_on '' <<<"$output") $(units_on razer-laptop <<<"$output")" '0 1'
  : > "$NOTES_FIXTURE/tmux.sessions.lab"
  run cmd_reap
  [ -z "$(qitem running fix-crash)" ] || fail "kept an item whose remote session is gone"
}

# ucp-162 merged its unity-core half on 2026-11-08, its session ended, and it sat in review for good.
@test "reap: a partial merge whose session is gone goes back to the queue for its final landing, keeping its row and after items open" {
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes >/dev/null
  legacy next "after: fix-crash" --project game 'next phase'
  run cmd_reap
  assert_success
  assert_output --partial 'requeued queue item fix-crash (game-agent-1 ended: its final landing, after o/game#12 merged as a partial)'
  it=$(agent-queue show fix-crash --json)
  assert_equal "$(jq -r '[.state, .partial, .merged] | join(" ")' <<<"$it")" "queued yes $OID"
  run item_brief "$it"
  assert_output --partial 'merged o/game#12 as a partial landing'
  refute_output --partial 'check out its head branch'
  run cmd_reap
  assert_success
  run agent-queue show next --json
  assert_equal "$(jq -r .hold <<<"$output")" 'after fix-crash'
  grep -qF -- '- [/] fix crash' "$NOTES_FIXTURE/rows.game.agent" || fail 'partial row closed'
  # Its requeued run also ends without the final landing: it parks in review, no loop.
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  assert_output --partial 'agent row for queue item fix-crash (on the game board)'
  assert_called 'notes --profile bnb ptask game --agent add chore(land): o/game#12 merged as a partial and two runs ended without the final landing'
  # ar-2897: parked, it is settled. NEGATIVE CONTROL: before reap_stuck every later pass logged it again
  # (526 lines in two days) and nothing ever filed a row.
  run cmd_reap
  run cmd_reap
  refute_output --partial 'fix-crash'
  assert_equal "$(grep -c 'its requeued run ended without it' "$FLEET_DISPATCH_DIR/log.md")" 1
  assert_equal "$(grep -c 'ptask game --agent add chore(land)' "$NOTES_FIXTURE/calls.log")" 1
}

# ar-5322: ucp-2350's partial parked in review on 2026-11-22 01:26 behind an after: item done at 09:12,
# and nothing moved it again.
@test "reap: a parked partial goes back once its after: item closes after it parked, and parks for good when that run ends without the landing" {
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes >/dev/null
  run cmd_reap
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  started_item gate '' '' '' auto:test queued
  agent-queue set fix-crash after=gate review=2026-01-01T00:00:00Z >/dev/null
  # NEGATIVE CONTROL: its after: item still open, it stays parked.
  run cmd_reap
  refute_output --partial 'requeued queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  # Only an ok close releases an after: hold (hold_for): a cancelled one would return the item to its row.
  agent-queue move gate done --status ok >/dev/null
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash (game-agent-1 ended: its final landing, after o/game#12 merged as a partial, now that gate closed)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .partial] | join(" ")')" 'queued yes'
  # That run also ends without the landing: it parks, and the closed gate does not send it back again.
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  run cmd_reap
  refute_output --partial 'requeued queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
}

# ar-5334: ar-5237's partial waited on validate-ar-5237-8f7334d4, and reap requeued it (a session with
# nothing to do), then filed a stuck row on its second end.
@test "reap: a partial whose final landing waits on a live validate item parks in review, with no requeue and no stuck row" {
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes >/dev/null
  started_item validate-fix-crash-11111111 '' '' '' auto:validate queued
  agent-queue set fix-crash validate=validate-fix-crash-11111111 >/dev/null
  run cmd_reap
  assert_success
  refute_output --partial 'requeued queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .partial] | join(" ")')" 'review yes'
  run cmd_reap
  refute_output --partial 'agent row for queue item fix-crash'
  assert_not_called 'ptask game --agent add chore(land)'
  assert_equal "$(grep -c 'validate-fix-crash-11111111 lands its final landing' "$FLEET_DISPATCH_DIR/log.md")" 1
  # NEGATIVE CONTROL: with no live validate item, an ended run goes back for its final landing as before.
  agent-queue cancel validate-fix-crash-11111111 --why test >/dev/null
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash (game-agent-1 ended: its final landing, after o/game#12 merged as a partial)'
}

# ar-6520: its partial (#3915) waited on ask KchbZD, and reap requeued it into a session with nothing to do;
# that run's end would have parked it in review with a stuck row.
@test "reap: a partial whose final landing waits on a pending ask waits on it, and the answer requeues it with the partial kept" {
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes >/dev/null
  id=$(agent-ask post --project game --task fix-crash --options 'a=exempt it|b=keep the cap' 'exempt the gaps?')
  run cmd_reap
  assert_success
  refute_output --partial 'requeued queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .partial] | join(" ")')" 'waiting yes'
  # Parked, it is settled: no second note, no stuck row.
  run cmd_reap
  refute_output --partial 'agent row for queue item fix-crash'
  assert_not_called 'ptask game --agent add chore(land)'
  assert_equal "$(grep -c "its final landing waits on ask $id" "$FLEET_DISPATCH_DIR/log.md")" 1
  ( unset AGENT_ASK_NO_RESUME; agent-ask answer "$id" a && agent-ask deliver --all ) >/dev/null 2>&1
  it=$(agent-queue show fix-crash --json)
  assert_equal "$(jq -r '[.state, .partial, .merged, .tags] | join(" ")' <<<"$it")" "queued yes $OID ask:$id=a+b"
  # NEGATIVE CONTROL: with the ask answered, an ended run goes back for its final landing as before.
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash (game-agent-1 ended: its final landing, after o/game#12 merged as a partial)'
}

# Review of ar-6520: reap visits a waiting item each pass, so an ask closed without an answer (cancelled,
# superseded) or answered before the move releases it there, not only through requeue_waiting.
@test "reap: a partial waiting on an ask that closes with no delivered answer goes back for its final landing on the next pass" {
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes >/dev/null
  id=$(agent-ask post --project game --task fix-crash --options 'a=exempt it|b=keep the cap' 'exempt the gaps?')
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" waiting
  agent-ask cancel "$id" test >/dev/null 2>&1
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash (game-agent-1 ended: its final landing, after o/game#12 merged as a partial)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .partial] | join(" ")')" 'queued yes'
}

# ar-2897: kblack0610/asset-library-hd#4, a repo gh does not know, logged "could not read PR" on every pass.
@test "reap: a gone item whose PR cannot be read is logged once, and goes to the agent board as a red once it has stood DISPATCH_ORPHAN_HOURS" {
  pr_item OPEN
  : > "$NOTES_FIXTURE/pr.state"   # gh cannot read the PR
  run cmd_reap
  refute_output --partial 'agent row'
  run cmd_reap
  assert_equal "$(grep -c 'could not read PR o/game#12' "$FLEET_DISPATCH_DIR/log.md")" 1
  assert_equal "$(grep -c 'session game-agent-1 gone' "$NOTES_FIXTURE/calls.log")" 0
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" running
  # it has stood DISPATCH_ORPHAN_HOURS: one #red agent row, no page, then nothing more
  sed -i "1s/^[0-9]*/$(( $(date +%s) - DISPATCH_ORPHAN_HOURS * 3600 ))/" "$FLEET_DISPATCH_DIR/stuck/fix-crash"
  run cmd_reap
  assert_output --partial 'agent row for queue item fix-crash (on the game board)'
  run cmd_reap
  refute_output --partial 'agent row'
  assert_equal "$(grep -c 'ptask game --agent add chore(review): reap has not read PR o/game#12.* (queue item fix-crash) #red #size/s' "$NOTES_FIXTURE/calls.log")" 1
  assert_equal "$(grep -c 'agent-notify' "$NOTES_FIXTURE/calls.log")" 0
  # read again, it settles as usual
  printf 'OPEN - 1111111111111111111111111111111111111111 PENDING\n' > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_output --partial 'review queue item fix-crash (PR o/game#12 open'
  [ ! -e "$FLEET_DISPATCH_DIR/stuck/fix-crash" ] || fail "a PR read again left its stuck marker"
}

@test "reap: a merged PR whose forge reads no merge commit is logged once, and settles once the commit reads" {
  pr_item MERGED -
  run cmd_reap
  run cmd_reap
  assert_equal "$(grep -c 'merged with no merge commit its forge could read' "$FLEET_DISPATCH_DIR/log.md")" 1
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" running
  printf 'MERGED %s\n' "$OID" > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" done
  [ ! -e "$FLEET_DISPATCH_DIR/stuck/fix-crash" ] || fail "a settled item left its stuck marker"
}

@test "reap: a merged red watch item whose watch still trips waits in review, logs once, and closes ok once the watch reads OK (ar-5414)" {
  pr_item MERGED
  agent-queue set fix-crash "tags=red watch" "title=check(watch): spend tripped since 2026-11-20, expected: spend under cap" >/dev/null
  stub watch-companion-loop 'exit "$(cat "$NOTES_FIXTURE/watch.rc")"'
  echo 1 > "$NOTES_FIXTURE/watch.rc"
  : > "$NOTES_FIXTURE/calls.log"
  run cmd_reap
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  assert_equal "$(grep -c 'in review: PR o/game#12 merged, its watch still trips' "$FLEET_DISPATCH_DIR/log.md")" 1
  assert_equal "$(grep -c -- '--action reaped' "$NOTES_FIXTURE/calls.log")" 1
  [ -e "$FLEET_DISPATCH_DIR/stuck/fix-crash" ] || fail "the merge ended the watch's wait"
  # Once the watch reads OK, the next pass closes it ok and ends the wait.
  echo 0 > "$NOTES_FIXTURE/watch.rc"
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .status] | join("|")')" 'done|ok'
  [ ! -e "$FLEET_DISPATCH_DIR/stuck/fix-crash" ] || fail "a closed item left its stuck marker"
}

@test "reap: a red watch item whose recheck finds the Sentinel lock busy waits REAP_WATCH_WAIT_S, not the loop's 600 s, and closes on a later pass (ar-6530)" {
  pr_item MERGED
  agent-queue set fix-crash "tags=red watch" "title=check(watch): spend tripped since 2026-11-20, expected: spend under cap" >/dev/null
  stub watch-companion-loop 'echo "wait=${SENTINEL_LOCK_WAIT:-unset}" >> "$NOTES_FIXTURE/watch.waits"; exit "$(cat "$NOTES_FIXTURE/watch.rc")"'
  echo 75 > "$NOTES_FIXTURE/watch.rc"
  run cmd_reap
  assert_equal "$(cat "$NOTES_FIXTURE/watch.waits")" 'wait=30'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" running
  assert_equal "$(grep -c 'queue item fix-crash left in running for the next pass: its close found a lock busy' "$FLEET_DISPATCH_DIR/log.md")" 1
  [ ! -e "$FLEET_DISPATCH_DIR/stuck/fix-crash" ] || fail "a busy lock read as a watch that still trips"
  # NEGATIVE CONTROL: the lock free, the next pass's close is the recheck, and it closes ok.
  echo 0 > "$NOTES_FIXTURE/watch.rc"
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .status] | join("|")')" 'done|ok'
}

@test "reap: a stuck item whose agent board refuses the row says so on stderr, pages nobody, and files it once the board takes it" {
  pr_item OPEN
  : > "$NOTES_FIXTURE/pr.state"
  touch "$NOTES_FIXTURE/refuse.game"
  run cmd_reap
  printf '%s 0\n%s\n' "$(( $(date +%s) - DISPATCH_ORPHAN_HOURS * 3600 ))" "$(sed -n 2p "$FLEET_DISPATCH_DIR/stuck/fix-crash")" > "$FLEET_DISPATCH_DIR/stuck/fix-crash"
  run cmd_reap
  assert_output --partial 'agent row for queue item fix-crash (not filed: the game board did not take the row (notes exit 1))'
  assert_output --partial 'fleet-dispatch: the game board did not take the row (notes exit 1): chore(review): reap has not read PR o/game#12'
  # NEGATIVE CONTROL: a refused row is not marked filed, so the next pass tries again
  run cmd_reap
  assert_output --partial 'not filed: the game board did not take the row'
  rm "$NOTES_FIXTURE/refuse.game"
  run cmd_reap
  assert_output --partial 'agent row for queue item fix-crash (on the game board)'
  run cmd_reap
  refute_output --partial 'agent row'
  assert_equal "$(grep -c 'agent-notify' "$NOTES_FIXTURE/calls.log")" 0
}

# ar-2897: make-logical-possum-p4b's row failed merge proof on every pass: home-config has no origin, only forgejo.
@test "reap: a Forgejo checkout with only its forgejo remote closes the row on merge proof there" {
  fj_item merged success
  git -C "$SANDBOX/repos/game" remote remove origin
  run cmd_reap
  assert_success
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
  grep -q 'evidence commit .* is an ancestor of forgejo/main' "$FLEET_DISPATCH_DIR/log.md" || fail "not proven on forgejo/main"
}

# ar-2897: fix-ci-ghw's merged: held its PR ref, so merge proof refused it on every pass.
@test "reap: a done item whose merged: is not a commit has it re-read from its forge, and its row closes; agent-queue refuses such a value" {
  pr_item MERGED
  run agent-queue set fix-crash merged=o/game#12
  assert_failure
  assert_output --partial 'merged is the merge commit sha of each PR in pr:'
  agent-queue set fix-crash "merged=$OID" >/dev/null
  agent-queue move fix-crash done --status ok >/dev/null
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)
  sed -i 's|^merged: .*|merged: o/game#12|' "$f"   # as the item held it, written before the check
  run close_row fix-crash
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
  assert_equal "$(qfield "$f" merged)" "$OID"
}

# lost_host_item -- fix-crash runs on razer-laptop, which does not answer: its Claude session sid-a
# last pushed feat/fix at abc123 and left a status note. DISPATCH_HOST_DEAD is 600s.
lost_host_item() {
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50'
  remote_item fix-crash
  sed -i 's/^session: .*/&\nsessions: sid-a/' "$(qitem running fix-crash)"
  agent-queue set fix-crash branch=feat/fix@abc123 'note=patched the parser, tests next' >/dev/null
  echo 255 > "$NOTES_FIXTURE/ssh.rc"
  export DISPATCH_HOST_DEAD=600
  stub store-sync-age 'exit 0'   # this machine reached the store: its own link is up
  MISS="$FLEET_DISPATCH_DIR/host-miss/razer-laptop"
}

@test "reap re-queues the items of a host unanswered for DISPATCH_HOST_DEAD from their pushed branch, and the new brief says where the run was" {
  lost_host_item
  run cmd_reap
  assert_success
  [ -n "$(qitem running fix-crash)" ] || fail "one miss re-queued the item"
  [ -s "$MISS" ] || fail "no mark for the host that did not answer"
  # The first miss was 700s ago and the last one a pass ago: unanswered on every reap since.
  echo $(( $(date +%s) - 700 )) > "$MISS"
  touch -d '-100 seconds' "$MISS"
  run cmd_reap
  assert_success
  assert_output --partial 'requeued queue item fix-crash (its host razer-laptop is lost)'
  it=$(agent-queue show fix-crash --json)
  assert_equal "$(jq -r '[.state, .salvage, .lost] | join("|")' <<<"$it")" 'queued|feat/fix@abc123|razer-laptop sid-a'
  [[ "$(jq -r .note <<<"$it")" == "session game-agent-1 lost with its host razer-laptop, unanswered for 600s; requeued from feat/fix@abc123; was: patched the parser, tests next" ]] || fail "note: $(jq -r .note <<<"$it")"
  grep -q 'host razer-laptop lost, queue item fix-crash requeued from feat/fix@abc123' "$FLEET_DISPATCH_DIR/log.md" || fail 'no log line for the lost host'
  run item_brief "$it"
  assert_output --partial 'left its unfinished work on branch feat/fix at abc123 on origin'
  assert_output --partial 'An earlier run of this item on razer-laptop was lost when that machine stopped answering: anything it had not pushed is gone with it. Its last note: patched the parser, tests next'
}

@test "reap: a host that answers between misses clears its mark, and a gap longer than DISPATCH_HOST_DEAD starts the count again" {
  lost_host_item
  run cmd_reap
  [ -s "$MISS" ] || fail "no mark for the host that did not answer"
  # It answers, its session alive: the mark goes.
  rm "$NOTES_FIXTURE/ssh.rc"
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  run cmd_reap
  [ ! -e "$MISS" ] || fail "a host that answered kept its mark"
  [ -n "$(qitem running fix-crash)" ] || fail "re-queued an item whose host answered"
  # Unanswered again, but the last miss before this one is older than the window: no reap saw it
  # down in between, so the count starts over instead of re-queueing.
  echo 255 > "$NOTES_FIXTURE/ssh.rc"
  echo $(( $(date +%s) - 2000 )) > "$MISS"
  touch -d '-1000 seconds' "$MISS"
  run cmd_reap
  assert_success
  [ -n "$(qitem running fix-crash)" ] || fail "a gap in the misses re-queued the item"
  [ "$(cat "$MISS")" -gt $(( $(date +%s) - 60 )) ] || fail "the count did not start over"
}

@test "reap: an item on a lost host with an open PR is requeued without salvage, its brief continuing the PR" {
  lost_host_item
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"; echo "{\"dispatch_model\":\"opus\"}"'
  agent-queue set fix-crash pr=o/game#12 lane_run=r-lost >/dev/null
  printf "OPEN -\n" > "$NOTES_FIXTURE/pr.state"
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; cat "$NOTES_FIXTURE/pr.state"'
  run cmd_reap
  echo $(( $(date +%s) - 700 )) > "$MISS"
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash (its host razer-laptop is lost)'
  it=$(agent-queue show fix-crash --json)
  assert_equal "$(jq -r '[.state, .salvage // "-", .lost] | join("|")' <<<"$it")" 'queued|-|razer-laptop sid-a'
  # The run went with the machine: counted by its cause, never scored (ar-4725).
  assert_called 'model-lane outcome r-lost unrated --cause lost'
  run item_brief "$it"
  assert_output --partial 'already opened o/game#12'
  refute_output --partial 'left its unfinished work on branch'
}

@test "reap: a review item on a lost host stays parked in review" {
  lost_host_item
  agent-queue move fix-crash review >/dev/null
  sed -i 's/^session: .*/&\nhost: razer-laptop/' "$(qitem review fix-crash)"
  run cmd_reap
  echo $(( $(date +%s) - 700 )) > "$MISS"
  run cmd_reap
  assert_success
  refute_output --partial 'requeued queue item fix-crash'
  [ -n "$(qitem review fix-crash)" ] || fail "a parked review item was requeued for its lost host"
}

@test "reap counts no miss for a worker while this machine itself has not reached the store: the fault may be here" {
  lost_host_item
  stub store-sync-age 'exit 1'
  mkdir -p "${MISS%/*}"; echo $(( $(date +%s) - 700 )) > "$MISS"; touch -d '-100 seconds' "$MISS"
  run cmd_reap
  assert_success
  refute_output --partial 'requeued queue item fix-crash'
  [ -n "$(qitem running fix-crash)" ] || fail "a dispatcher cut off re-queued a worker's item"
  grep -q 'this machine has not synced the store in 30 minutes either' "$FLEET_DISPATCH_DIR/log.md" || fail 'no log line for the missing witness'
}

# paced_restore <n> -- n lost conversations, each listed by a running queue item, so each reopen is
# a wake (the restore prompt); agent-hold is the real one in the sandbox.
paced_restore() {
  restore_setup
  G="$SANDBOX/repos/game"
  export AGENT_HOLD_DIR="$SANDBOX/holds"
  LOST="$FLEET_DISPATCH_DIR/panes/hub.lost.json"; mkdir -p "${LOST%/*}"
  stub agent-hold "exec '$REPO_ROOT/.local/bin/agent-hold' \"\$@\""
  stub systemctl 'echo "systemctl $*" >> "$NOTES_FIXTURE/calls.log"'
  # A server restore starts must not hold the restore lock: it would block every later walk.
  stub tmx 'echo "tmx $*" >> "$NOTES_FIXTURE/calls.log"; ! ls -l /proc/$$/fd | grep -q restore.lock || echo "tmx holds the restore lock" >> "$NOTES_FIXTURE/calls.log"'
  local i
  for ((i = 1; i <= $1; i++)); do
    lost_pane "w$i" "$G" "conv-$i"
    CLAUDE_CODE_SESSION_ID="conv-$i" agent-queue add --project game --running --slug "item-$i" "item $i" >/dev/null
  done
}

@test "restore wakes a batch of 3, holds the rest under the restore hold, and the next walk on room wakes them (2026-11-17)" {
  paced_restore 5
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_success
  assert_equal "$(grep -c 'restore\\ reopened' "$NOTES_FIXTURE/calls.log")" 3
  assert_output --partial 'hub:dotfiles:w4: waits for a wake batch (queue item item-4)'
  assert_output --partial 'hub: 2 wait for a wake batch'
  assert_output --partial 'restore: 2 wait for a wake batch of at most 3'
  assert_not_called 'holds the restore lock'
  run agent-hold show restore
  assert_output --partial 'kind: load'
  assert_output --partial 'roster: conv-4,conv-5'
  assert_equal "$(cat "$FLEET_DISPATCH_DIR/panes/.restore-owed")" 2
  [ -f "$LOST" ] || fail "a restore with wakes owed consumed its record"
  # The budget is spent: a walk inside the settle window wakes nothing more.
  printf '{"pid":%s,"sessionId":"conv-%s"}' "$$" 1 > "$HOME/.claude/sessions/1.json"
  printf '{"pid":%s,"sessionId":"conv-%s"}' "$$" 2 > "$HOME/.claude/sessions/2.json"
  printf '{"pid":%s,"sessionId":"conv-%s"}' "$$" 3 > "$HOME/.claude/sessions/3.json"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_output --partial 'restore: 2 wait for a wake batch'
  assert_equal "$(grep -c 'restore\\ reopened' "$NOTES_FIXTURE/calls.log")" 3
  # One wake ages out: the next walk wakes one, and the hold's roster follows what still waits.
  sed -i '1s/^[0-9]*/1/' "$XDG_STATE_HOME/wake-pace/wakes"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_output --partial 'restore: 1 wait for a wake batch'
  run agent-hold show restore
  assert_output --partial 'roster: conv-5'
  printf '{"pid":%s,"sessionId":"conv-%s"}' "$$" 4 > "$HOME/.claude/sessions/4.json"
  # The settle window passes: the next walk wakes the last one, lifts its hold and consumes the record.
  sed -i 's/^[0-9]*/1/' "$XDG_STATE_HOME/wake-pace/wakes"
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_success
  assert_output --partial 'released the restore hold'
  assert_called '--resume conv-5'
  assert_equal "$(grep -c 'restore\\ reopened' "$NOTES_FIXTURE/calls.log")" 5
  run agent-hold show restore
  assert_failure
  [ ! -e "$FLEET_DISPATCH_DIR/panes/.restore-owed" ] || fail "the owed marker outlived the restore"
  [ -f "$FLEET_DISPATCH_DIR/panes/hub.restored.json" ] && [ ! -f "$LOST" ] || fail "a finished restore left its record"
}

@test "restore leaves a restore hold it did not set where it is" {
  paced_restore 1
  agent-hold set restore --by someone "their own pause" >/dev/null
  run "$REPO_ROOT/.local/bin/fleet-dispatch" restore
  assert_success
  run agent-hold show restore
  assert_output --partial 'by: someone'
}

@test "the minute record starts the next batch only while wakes are owed and the budget has room" {
  paced_restore 0
  stub fleet-assess '[ -e "$NOTES_FIXTURE/hot" ] && exit 1; exit 0'
  run restore_tick
  assert_not_called 'fleet-restore'
  echo 2 > "$FLEET_DISPATCH_DIR/panes/.restore-owed"
  touch "$NOTES_FIXTURE/hot"
  run restore_tick
  assert_not_called 'fleet-restore'
  rm "$NOTES_FIXTURE/hot"
  run restore_tick
  assert_called 'systemctl --user start --no-block fleet-restore.service'
}

@test "a dotfiles PR a worker landed is pulled into the stowed checkout here, once, though the read repeats the line for two hours (ar-2453)" {
  local pub="$SANDBOX/dot" priv="$SANDBOX/dot-private" seen="$SANDBOX/razer.pulled" d
  for d in "$pub" "$priv"; do git init -q "$d"; done
  git -C "$pub" remote add origin git@github.com:Me/.dotfiles.git
  git -C "$priv" remote add origin https://github.com/Me/.dotfiles-private
  stub autopull 'echo "autopull $*" >> "$NOTES_FIXTURE/calls.log"; [ ! -e "$NOTES_FIXTURE/down" ]'
  export DOTFILES_DIR=$pub DOTFILES_PRIVATE=$priv DOTFILES_AUTOPULL="$SANDBOX/bin/autopull"
  unset INVOCATION_ID
  local done_priv='{"ts":"2026-11-23T21:03:17-08:00","action":"done","pr":"me/.dotfiles-private#1312"}'
  local set_pub='{"ts":"2026-11-23T21:04:00-08:00","action":"item-set","pr":"Me/.dotfiles#4"}'
  local other='{"ts":"2026-11-23T21:05:00-08:00","action":"done","pr":"Me/home-config#9 1080"}'
  # A failed start is said and leaves the refs unrecorded, so the next read tries again.
  touch "$NOTES_FIXTURE/down"
  run worker_pull_live razer "$done_priv"$'\n'"$set_pub"$'\n'"$other" "$seen"
  assert_success
  assert_output --partial "record: razer: dotfiles-autopull --now $priv failed to start"
  rm "$NOTES_FIXTURE/down"; : > "$NOTES_FIXTURE/calls.log"
  run worker_pull_live razer "$done_priv"$'\n'"$set_pub"$'\n'"$other" "$seen"
  assert_success
  assert_called "autopull --now $priv --bg"
  # An item-set naming a PR pulls nothing, nor does a repo with no stowed checkout.
  assert_not_called "autopull --now $pub --bg"
  # The next read carries the same lines (the import cursor sits two hours back): no second pull,
  # while a new public landing pulls the public checkout alone.
  : > "$NOTES_FIXTURE/calls.log"
  run worker_pull_live razer "$done_priv"$'\n'"$other" "$seen"
  assert_not_called 'autopull'
  run worker_pull_live razer "$done_priv"$'\n''{"ts":"2026-11-23T22:00:00-08:00","action":"done","pr":"Me/.dotfiles#5"}' "$seen"
  assert_called "autopull --now $pub --bg"
  assert_not_called "autopull --now $priv --bg"
  # Under a unit the pull starts in a scope that unloads if a stop kills systemd-run before the
  # manager attaches it, so a lost start leaves no failed run-p*.scope for triage (ar-6516).
  stub systemd-run 'echo "systemd-run $*" >> "$NOTES_FIXTURE/calls.log"'
  : > "$NOTES_FIXTURE/calls.log"
  INVOCATION_ID=abc run worker_pull_live razer '{"ts":"2026-11-23T22:30:00-08:00","action":"done","pr":"Me/.dotfiles#6"}' "$seen"
  assert_success
  assert_called "systemd-run --user --scope --quiet --collect $SANDBOX/bin/autopull --now $pub --bg"
}

# settle_fixture -- asks and stubs for the settle_answered_gates tests: agent-ask show reads the ask
# file, agent-hold logs each call and `show` succeeds only for a hold named in $HELD.
settle_fixture() {
  project game beta "$SANDBOX/repos/game"
  local d="$HOME/.agent/asks/game"
  mkdir -p "$d"
  # ask <id> <status> <by> <kind> <judge_type> <answer>
  ask() { printf 'id: %s\nstatus: %s\nanswered_by: %s\nkind: %s\njudge_type: %s\nanswer: %s\nquestion: q?\n' "$@" > "$d/$1.md"; }
  ask hold1 answered human question proceed_or_hold 'a: keep it held until I say #now'
  ask skip1 answered human question credential_or_account 'b: skip it for now'
  ask mint1 answered human question credential_or_account 'b: mint a new key'
  ask appr1 answered human approval '' 'b: not yet'
  ask judge1 answered judge question credential_or_account 'b: skip it'
  # a pick as agent-ask stores it: the bare slug, its meaning in option_notes (gbLMPs, ar-4665)
  ask slug1 answered human question human_physical_action 'b'
  printf 'options: a|b\noption_notes: I wore it, run the check|skip the live check for now\n' >> "$d/slug1.md"
  ask slug2 answered human question proceed_or_hold 'B (human: the new board first)'
  printf 'options: a|b\noption_notes: go ahead|wait for the new board, do not drop it\n' >> "$d/slug2.md"
  ask gone1 cancelled '' question credential_or_account ''
  printf 'closed_reason: superseded by #later\n' >> "$d/gone1.md"
  ask gone2 cancelled '' question credential_or_account ''
  printf 'closed_reason: joined hold1: the same question\n' >> "$d/gone2.md"
  ask gone3 cancelled '' question credential_or_account ''
  printf 'closed_reason: joined nope99: the same question\n' >> "$d/gone3.md"
  printf 'context: %s\n' 'Re-posed by fleet-dispatch: ask old1 was cancelled (stale) before anyone answered it.' >> "$d/gone3.md"
  ask gone4 cancelled '' question credential_or_account ''
  printf 'closed_reason: duplicate of hold1: the human answered "b: keep it held" on row gm-1 after this was asked\n' >> "$d/gone4.md"
  ask gate1 cancelled '' gate '' ''
  printf 'options: approve|hold\noption_notes: \nclosed_reason: stale\n' >> "$d/gate1.md"
  # post writes a pending ask rep<N> from its flags and prints its id, as the real one does
  stub agent-ask 'case $1 in
show) cat "$HOME"/.agent/asks/*/"$2".md ;;
answer-names) sed -n "/^answer: /{s///;s/[ :].*//;s/.*/\\L&/;p;q;}" "$HOME"/.agent/asks/*/"$2".md ;;
cancel) echo "agent-ask $*" >> "$NOTES_FIXTURE/calls.log" ;;
post) printf "agent-ask" >> "$NOTES_FIXTURE/calls.log"; printf " %q" "$@" >> "$NOTES_FIXTURE/calls.log"; echo >> "$NOTES_FIXTURE/calls.log"
  n=$(( $(cat "$NOTES_FIXTURE/posts" 2>/dev/null || echo 0) + 1 )); echo "$n" > "$NOTES_FIXTURE/posts"
  printf "id: rep%s\nstatus: pending\nkind: question\nquestion: q?\n" "$n" > "$HOME/.agent/asks/game/rep$n.md"; echo "rep$n" ;;
esac'
  stub agent-hold 'echo "agent-hold $*" >> "$NOTES_FIXTURE/calls.log"; [ "$1" != show ] || [[ " ${HELD:-} " == *" $2 "* ]]'
}

@test "reap: one reap at a time, so a reap beside a running one poses no cancelled ask again (ar-4798)" {
  settle_fixture
  row game agent gm-4 "- [ ] feat(game): cancelled ask $T #ask/gone1/a <!-- id:gm-4 -->"
  mkdir -p "$FLEET_DISPATCH_DIR"
  REAP_WAIT_S=0 run flock "$FLEET_DISPATCH_DIR/.reap" "$REPO_ROOT/.local/bin/fleet-dispatch" reap
  assert_success
  assert_output --partial 'so this one stood down'
  ! grep -qs '^agent-ask post ' "$NOTES_FIXTURE/calls.log" || fail "a reap beside a running one posed the ask"
  # NEGATIVE CONTROL: with no reap running, it reaps, and that reap poses the cancelled ask
  run "$REPO_ROOT/.local/bin/fleet-dispatch" reap
  refute_output --partial 'stood down'
  grep -qs '^agent-ask post ' "$NOTES_FIXTURE/calls.log" || fail "the unlocked reap posed no ask, so the lock proved nothing"
}

@test "reap settles a row whose #ask/ gate the human answered another way: a skip drops it, any other answer holds it, a cancel asks again" {
  settle_fixture
  row game agent gm-1 "- [ ] feat(game): xbox p3 $T #ask/hold1/b <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] feat(game): posthog counts $T #ask/skip1/a <!-- id:gm-2 -->"
  row game agent gm-3 "- [ ] feat(game): judge answered $T #ask/judge1/a <!-- id:gm-3 -->"
  row game agent gm-4 "- [ ] feat(game): cancelled ask $T #ask/gone1/a <!-- id:gm-4 -->"
  row game agent gm-9 "- [ ] feat(game): joined ask $T #ask/gone2/a <!-- id:gm-9 -->"
  row game agent gm-10 "- [ ] feat(game): joined, no option $T #ask/gone2 <!-- id:gm-10 -->"
  row game agent gm-11 "- [ ] feat(game): joined a missing ask $T #ask/gone3/a <!-- id:gm-11 -->"
  row game agent gm-14 "- [ ] feat(game): duplicate ask $T #ask/gone4/a <!-- id:gm-14 -->"
  row game agent gm-12 "- [ ] feat(game): same cancelled ask $T #ask/gone1/b <!-- id:gm-12 -->"
  row game agent gm-13 "- [ ] feat(game): cancelled gate $T #ask/gate1/approve <!-- id:gm-13 -->"
  row game agent gm-5 "- [ ] feat(game): still waits $T #ask/hold1/a <!-- id:gm-5 -->"
  row game agent gm-6 "- [ ] feat(game): use the old key $T #ask/mint1/a <!-- id:gm-6 -->"
  row game agent gm-7 "- [ ] feat(game): approved launch $T #ask/appr1/a <!-- id:gm-7 -->"
  row game agent gm-15 "- [ ] check(deploy): live check $T #ask/slug1/a <!-- id:gm-15 -->"
  row game agent gm-16 "- [ ] feat(game): new board $T #ask/slug2/a <!-- id:gm-16 -->"
  row game human hm-1 "- [ ] feat(game): the human's own row $T #ask/skip1/a <!-- id:hm-1 -->"
  run settle_answered_gates
  assert_success
  local rows; rows=$(cut -f2 "$NOTES_FIXTURE/rows.game.agent")
  # held: the hold set first, then the gate swapped for #hold/row-<row id>, which the human releases;
  # a typed question answered with another path that is not a skip is held too, never dropped
  grep -q '^- \[ \] feat(game): xbox p3 .*#hold/row-gm-1 <!-- id:gm-1 -->' <<<"$rows"
  grep -q '^- \[ \] feat(game): use the old key .*#hold/row-gm-6 <!-- id:gm-6 -->' <<<"$rows"
  grep -q '^- \[ \] feat(game): approved launch .*#hold/row-gm-7 <!-- id:gm-7 -->' <<<"$rows"
  [[ $rows != *'#ask/hold1/b'* && $rows != *'#ask/mint1/a'* && $rows != *'#ask/appr1/a'* ]]
  grep -q '^agent-hold set row-gm-1 --kind resource --by fleet-dispatch the human answered "a: keep it held until I say now" to ask hold1' "$NOTES_FIXTURE/calls.log"
  # dropped, with the answer as its why
  grep -q '^- \[x\] feat(game): posthog counts .*dropped: the human answered "b: skip it for now" to ask skip1, and #ask/skip1/a waited on another answer' <<<"$rows"
  # a pick stored as its slug is read by its option's meaning: one that opens with a skip drops, the meaning
  # in its why; one with a skip word further in ("do not drop it"), picked with a note, is held as typed.
  # NEGATIVE CONTROL: before ar-4665 gm-15 read "b", matched no skip, and took #hold/row-gm-15.
  grep -q '^- \[x\] check(deploy): live check .*dropped: the human answered "b: skip the live check for now" to ask slug1' <<<"$rows"
  grep -q '^- \[ \] feat(game): new board .*#hold/row-gm-16 <!-- id:gm-16 -->' <<<"$rows"
  grep -q '^agent-hold set row-gm-16 --kind resource --by fleet-dispatch the human answered "B (human: the new board first)" to ask slug2' "$NOTES_FIXTURE/calls.log"
  ! grep -q '^agent-hold set row-gm-15 ' "$NOTES_FIXTURE/calls.log"
  # a cancelled ask (nobody decided) is posed again and the row gated on the new one, option kept; one
  # that joined another moves the gate to it. NEGATIVE CONTROL: before ar-4646 both rows took #hold/row-<id>.
  grep -q '^- \[ \] feat(game): cancelled ask .*#ask/rep1/a <!-- id:gm-4 -->' <<<"$rows"
  grep -q '^- \[ \] feat(game): joined ask .*#ask/hold1/a <!-- id:gm-9 -->' <<<"$rows"
  grep -q '^- \[ \] feat(game): joined, no option .*#ask/hold1 <!-- id:gm-10 -->' <<<"$rows"
  # expire's cancel as a duplicate of an answered ask is followed the same way (ar-4703)
  grep -q '^- \[ \] feat(game): duplicate ask .*#ask/hold1/a <!-- id:gm-14 -->' <<<"$rows"
  grep -q 'moved game row gm-14 from #ask/gone4/a to ask hold1: ask gone4 was cancelled as a duplicate of it' "$FLEET_DISPATCH_DIR/log.md"
  # gone3 is itself a re-post: cancelled again, it stays dead for dead_holds, never posed a third time
  grep -q '^- \[ \] feat(game): joined a missing ask .*#ask/gone3/a <!-- id:gm-11 -->' <<<"$rows"
  run grep -E '^agent-hold set row-gm-(4|11) ' "$NOTES_FIXTURE/calls.log"
  assert_failure
  # one new ask per cancelled one, however many rows wait on it; a gate's default options keep a meaning
  grep -q '^- \[ \] feat(game): same cancelled ask .*#ask/rep1/b <!-- id:gm-12 -->' <<<"$rows"
  grep -q '^- \[ \] feat(game): cancelled gate .*#ask/rep2/approve <!-- id:gm-13 -->' <<<"$rows"
  assert_equal "$(grep -c '^agent-ask post ' "$NOTES_FIXTURE/calls.log")" 2
  grep -qF -- '--kind gate --project game --profile bnb --options approve=as\ the\ asker\ offered\ it\|hold=as\ the\ asker\ offered\ it' "$NOTES_FIXTURE/calls.log"
  grep -qF 'agent-ask post --kind question --project game --profile bnb --context Re-posed\ by\ fleet-dispatch:\ ask\ gone1\ was\ cancelled\ \(superseded\ by\ later\)' "$NOTES_FIXTURE/calls.log"
  grep -q 'posed cancelled ask gone1 again as rep1: game row gm-4 waits on it' "$FLEET_DISPATCH_DIR/log.md"
  # a judge's answer settles like the human's: a skip drops it, worded as the judge's
  grep -q '^- \[x\] feat(game): judge answered .*dropped: the judge answered "b: skip it" to ask judge1' <<<"$rows"
  # a gate the answer releases and a human-sheet row are left alone
  grep -q '^- \[ \] feat(game): still waits .*#ask/hold1/a' <<<"$rows"
  cut -f2 "$NOTES_FIXTURE/rows.game.human" | grep -q '^- \[ \] feat(game): the human'
  grep -q 'held game row gm-1 until agent-hold release row-gm-1' "$FLEET_DISPATCH_DIR/log.md"
  grep -q 'dropped game row gm-2' "$FLEET_DISPATCH_DIR/log.md"
  # settled once: the next reap finds no dead gate to act on
  : > "$NOTES_FIXTURE/calls.log"
  run settle_answered_gates
  assert_success
  run grep -E 'agent-hold set|agent-ask post|ptask game --agent (drop|tag)' "$NOTES_FIXTURE/calls.log"
  assert_failure
}

@test "reap moves an #after/ gate on a row sent to the human sheet to the sheet row, in either lane and across projects and profiles, and leaves every other gate (ar-3172, ar-4768)" {
  project game beta "$SANDBOX/repos/game"
  row game agent gm-1 "- [ ] feat(game): the base $T <!-- id:gm-1 -->"
  row game human hm-1 "- [ ] feat(game): a copy of an open row (agent row gm-1) <!-- id:hm-1 -->"
  row game agent gm-2 "- [ ] feat(game): waits on an open row $T #after/gm-1 <!-- id:gm-2 -->"
  row game agent gm-5 "- [x] feat(game): pin bump $T <!-- id:gm-5 dropped: on the game sheet: dispatch skipped it (waits) -->"
  row game human hm-5 "- [ ] feat(game): pin bump (agent row gm-5) <!-- id:hm-5 -->"
  row game agent gm-4 "- [ ] feat(game): play tests $T #after/gm-5 <!-- id:gm-4 -->"
  row game human hm-7 "- [ ] feat(game): rolled augments (agent row gm-7) <!-- id:hm-7 -->"
  row game human hm-8 "- [ ] feat(game): augments in the bag #after/gm-7 (agent row gm-8) <!-- id:hm-8 -->"
  row game agent gm-3 "- [ ] feat(game): waits on a row nobody filed $T #after/gm-404 <!-- id:gm-3 -->"
  # a gate on another project's row follows it to that project's sheet (apo-181 on ucp-2631, ar-4768)
  row app human ap-9 "- [ ] feat(app): store upload (agent row ap-8) <!-- id:ap-9 -->"
  row game agent gm-10 "- [ ] feat(game): waits on app's ap-8 $T #after/ap-8 <!-- id:gm-10 -->"
  # and across profiles: the copy sits on the dropped row's profile, the gated row keeps its own (ar-1298 on ucp-1443, ar-3172)
  echo personal > "$NOTES_FIXTURE/profile.tools"
  row game human hm-14 "- [ ] feat(game): per-game tags (agent row gm-13) <!-- id:hm-14 -->"
  row tools agent tl-1 "- [ ] feat(tools): backfill versions $T #after/gm-13 <!-- id:tl-1 -->"
  # a copy the human already closed is not where the work went
  row game human hm-11 "- [x] feat(game): closed copy (agent row gm-11) <!-- id:hm-11 -->"
  row game agent gm-12 "- [ ] feat(game): waits on gm-11 $T #after/gm-11 <!-- id:gm-12 -->"
  run follow_moved_gates
  assert_success
  local agent human; agent=$(cut -f2 "$NOTES_FIXTURE/rows.game.agent") human=$(cut -f2 "$NOTES_FIXTURE/rows.game.human")
  # dropped onto the sheet (agent lane), and gone from the board with its copy there (human lane)
  grep -q '^- \[ \] feat(game): play tests .*#after/hm-5 <!-- id:gm-4 -->' <<<"$agent"
  grep -q '^- \[ \] feat(game): augments in the bag (agent row gm-8) #after/hm-7 <!-- id:hm-8 -->' <<<"$human"
  [[ $agent != *'#after/gm-5'* && $human != *'#after/gm-7'* ]]
  # an open gate stays though a copy names it; a dead one with no copy stays for dead_holds
  grep -q '^- \[ \] feat(game): waits on an open row .*#after/gm-1 <!-- id:gm-2 -->' <<<"$agent"
  grep -q '^- \[ \] feat(game): waits on a row nobody filed .*#after/gm-404 <!-- id:gm-3 -->' <<<"$agent"
  # NEGATIVE CONTROL: before ar-4768 the copy had to sit on the gated row's own project, so this stayed #after/ap-8
  grep -q '^- \[ \] feat(game): waits on app.s ap-8 .*#after/ap-9 <!-- id:gm-10 -->' <<<"$agent"
  [[ $agent != *'#after/ap-8'* ]]
  grep -q '^- \[ \] feat(game): waits on gm-11 .*#after/gm-11 <!-- id:gm-12 -->' <<<"$agent"
  # NEGATIVE CONTROL: before this the copy had to sit on the gated row's own profile, so tl-1 stayed #after/gm-13
  grep -q '^- \[ \] feat(tools): backfill versions .*#after/hm-14 <!-- id:tl-1 -->' <<<"$(cut -f2 "$NOTES_FIXTURE/rows.tools.agent")"
  grep -qxF 'notes --profile personal ptask tools --agent tag --remove after/gm-13 --add after/hm-14 tl-1' "$NOTES_FIXTURE/calls.log"
  run cmd_starved
  assert_output --partial 'gm-3 (game, #after/gm-404: '
  refute_output --partial 'gm-4 ('
  refute_output --partial 'hm-8 ('
  refute_output --partial 'tl-1 ('
}

@test "reap follows a dead #after/ gate to the copy its drop names, by id, though the copy is aimed past the open release (ar-4825)" {
  project game beta "$SANDBOX/repos/game"
  echo v2.0.0 > "$NOTES_FIXTURE/later.version"
  row game agent gm-20 "- [x] feat(game): pin bump $T <!-- id:gm-20 dropped: on the game sheet as hm-20: dispatch skipped it (waits) -->"
  row game human hm-20 "- [ ] feat(game): pin bump #v2.0.0 (agent row gm-20) <!-- id:hm-20 -->"
  row game agent gm-21 "- [ ] feat(game): play tests $T #after/gm-20 <!-- id:gm-21 -->"
  # a copy the drop names that the human closed is not where the work went, and no text search overrides it
  row game agent gm-24 "- [x] feat(game): shaders $T <!-- id:gm-24 dropped: on the game sheet as hm-24: dispatch skipped it (stage) -->"
  row game human hm-24 "- [x] feat(game): shaders (agent row gm-24) <!-- id:hm-24 -->"
  row game human hm-25 "- [ ] feat(game): shaders again (agent row gm-24) <!-- id:hm-25 -->"
  row game agent gm-25 "- [ ] feat(game): waits on shaders $T #after/gm-24 <!-- id:gm-25 -->"
  # NEGATIVE CONTROL: a drop that names no copy is found only by the open board's text, which lists no v2.0.0 row
  row game agent gm-22 "- [x] feat(game): old drop $T <!-- id:gm-22 dropped: on the game sheet: dispatch skipped it (waits) -->"
  row game human hm-22 "- [ ] feat(game): old drop #v2.0.0 (agent row gm-22) <!-- id:hm-22 -->"
  row game agent gm-23 "- [ ] feat(game): waits on the old drop $T #after/gm-22 <!-- id:gm-23 -->"
  # NEGATIVE CONTROL: a failed --id read moves no gate that pass, not even by the text search
  echo 'board locked' > "$NOTES_FIXTURE/board.id.fail"
  run follow_moved_gates
  assert_success
  run grep -c '#after/hm-' "$NOTES_FIXTURE/rows.game.agent"
  assert_output 0
  rm "$NOTES_FIXTURE/board.id.fail"
  run follow_moved_gates
  assert_success
  local agent; agent=$(cut -f2 "$NOTES_FIXTURE/rows.game.agent")
  grep -q '^- \[ \] feat(game): play tests .*#after/hm-20 <!-- id:gm-21 -->' <<<"$agent"
  grep -q 'moved game row gm-21 from #after/gm-20 to #after/hm-20: row gm-20 went there' "$FLEET_DISPATCH_DIR/log.md"
  grep -q '^- \[ \] feat(game): waits on shaders .*#after/gm-24 <!-- id:gm-25 -->' <<<"$agent"
  grep -q '^- \[ \] feat(game): waits on the old drop .*#after/gm-22 <!-- id:gm-23 -->' <<<"$agent"
}

@test "file_row says the new row's id, which skip_exits writes into the drop that follow_moved_gates reads (ar-4825)" {
  np() { printf -- '- [ ] feat(game): pin bump (agent row gm-20) <!-- id:hm-20 -->\n'; }
  run file_row human '{"project": "game"}' "feat(game): pin bump (agent row gm-20)"
  assert_output 'on the game sheet as hm-20'
  # an id on a later line the filer prints (a twin it names) is not the new row's
  np() { printf -- '- [ ] feat(game): pin bump (agent row gm-20) <!-- id:hm-20 -->\n  twin of <!-- id:hm-9 -->\n'; }
  run file_row human '{"project": "game"}' "feat(game): pin bump (agent row gm-20)"
  assert_output 'on the game sheet as hm-20'
  np() { printf -- '- [ ] feat(game): pin bump (agent row gm-20)\n  twin of <!-- id:hm-9 -->\n'; }
  run file_row human '{"project": "game"}' "feat(game): pin bump (agent row gm-20)"
  assert_output 'on the game sheet'
  # NEGATIVE CONTROL: a filer that prints no row names no id
  np() { :; }
  run file_row human '{"project": "game"}' "feat(game): pin bump (agent row gm-20)"
  assert_output 'on the game sheet'
}

@test "reap settle: a cancelled ask on a row whose done item's PR merged closes the row on merge proof, with no hold and no new ask" {
  landed_item MERGED
  settle_fixture
  printf 'fix crash\t- [ ] fix crash #ask/gone1/a\n' > "$NOTES_FIXTURE/rows.game.agent"
  run settle_answered_gates
  assert_success
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
  run grep -F 'ptask game --agent done fix crash' "$NOTES_FIXTURE/calls.log"
  assert_output "notes --profile bnb ptask game --agent done fix crash --proof pr:o/game#12 commit:${OID:0:12}"
  run grep -E '^agent-(hold set|ask post) ' "$NOTES_FIXTURE/calls.log"
  assert_failure
}

@test "reap settle: a cancelled ask whose done item's PR closed unmerged is asked again, and one whose forge does not answer waits" {
  # NEGATIVE CONTROL: a done item is not done work until its PR merged; the row is not closed.
  landed_item CLOSED
  settle_fixture
  printf 'fix crash\t- [ ] fix crash #ask/gone1/a <!-- id:fix-crash -->\n' > "$NOTES_FIXTURE/rows.game.agent"
  agent-queue list --json --state done --since 3650d | jq -e 'select(.slug == "fix-crash")' >/dev/null
  # the board row id is fix-crash here, so point the item at it
  f=$(grep -rl '^slug: fix-crash' "$AGENT_QUEUE_DIR/done"); sed -i 's/^from: .*/from: board:game:fix-crash/' "$f"
  : > "$NOTES_FIXTURE/pr.state"   # the forge does not answer: nothing changes this pass
  run settle_answered_gates
  assert_success
  run grep -E '^agent-(hold set|ask post) |--agent (done|tag)' "$NOTES_FIXTURE/calls.log"
  assert_failure
  printf 'CLOSED -\n' > "$NOTES_FIXTURE/pr.state"
  run settle_answered_gates
  assert_success
  grep -q '^fix crash.- \[ \] fix crash #ask/rep1/a <!-- id:fix-crash -->' "$NOTES_FIXTURE/rows.game.agent"
  run grep -E '^agent-hold set |--agent done' "$NOTES_FIXTURE/calls.log"
  assert_failure
}

# rerun_item <status> -- a later run of fix-crash under the same slug, ended <status> with no PR and
# finished after the landed one, so agent-queue show reads it, not the item that landed.
rerun_item() {
  local f; f=$(grep -rl '^slug: fix-crash' "$AGENT_QUEUE_DIR/done" | head -1)
  sed -e 's/^status: .*/status: '"$1"'/' -e '/^pr: /d' -e '/^merged: /d' -e 's/^outcome: .*/outcome: '"$1"'/' -e 's/^finished: .*/finished: 2099-01-01T00:00:00Z/' "$f" > "${f%/*}/20991231-000000-fix-crash.md"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.status, .pr // ""] | join("|")')" "$1|"
}

@test "reap settle: a cancelled ask closes the row from the item that landed, though a later run reused its slug (ar-4678)" {
  # NEGATIVE CONTROL: before ar-4678 the slug read the rerun, which has no PR, and the ask was posed again (rep1).
  landed_item MERGED
  settle_fixture
  rerun_item failed
  printf 'fix crash\t- [ ] fix crash #ask/gone1/a\n' > "$NOTES_FIXTURE/rows.game.agent"
  run settle_answered_gates
  assert_success
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
  run grep -E '^agent-(hold set|ask post) ' "$NOTES_FIXTURE/calls.log"
  assert_failure
  # merged: went on the record that landed, never on the rerun the slug reads
  assert_equal "$(agent-queue show fix-crash --json | jq -r '.merged // ""')" ''
}

@test "reap: an ended item leaves a row a newer item works: no un-start and no failure counted twice (ar-4678)" {
  # 2026-11-21: one failed item un-started ar-4041 under its rerun three times, and asked about it after "2 failures".
  pr_item OPEN
  mkdir -p "$FLEET_DISPATCH_DIR"
  agent-queue move fix-crash done --status failed >/dev/null
  run settle_row fix-crash
  assert_output --partial 'un-started game: fix crash (queue item fix-crash ended failed)'   # control: its own row
  assert_equal "$(grep -c '"verdict":"failed"' "$VERDICTS")" 1
  printf 'fix crash\t- [/] fix crash\n' > "$NOTES_FIXTURE/rows.game.agent"   # the rerun started it again
  started_item fix-crash-2 lab:game-agent-2 run '' 'board:game:fix crash'
  agent-queue set fix-crash-2 lane=agent >/dev/null
  run settle_row fix-crash
  assert_success
  assert_output ''
  grep -qF -- '- [/] fix crash' "$NOTES_FIXTURE/rows.game.agent" || fail "un-started the row a newer item works"
  assert_equal "$(grep -c '"verdict":"failed"' "$VERDICTS")" 1
}

@test "reap: an item that ended returned with its row gated records no failure; one with no gate on its row still does (ar-5955)" {
  # NEGATIVE CONTROL: before ar-5955 each return counted as a failed run; two asked "start again after 2 runs failed?" and every
  # answered retry started another session on the same blocked row. A return that left no gate would refill at once, so it counts.
  pr_item OPEN
  mkdir -p "$FLEET_DISPATCH_DIR"
  agent-queue move fix-crash done --status cancelled >/dev/null
  local f; f=$(grep -rl '^slug: fix-crash' "$AGENT_QUEUE_DIR/done" | head -1)
  sed -i '0,/^status: /s//end_reason: returned\n&/' "$f"
  assert_equal "$(agent-queue show fix-crash --json | jq -r .end_reason)" returned
  printf 'fix crash\t- [/] fix crash #at/2099-01-01/0900\n' > "$NOTES_FIXTURE/rows.game.agent"
  run settle_row fix-crash
  assert_success
  assert_output --partial 'un-started game: fix crash (queue item fix-crash ended cancelled, returned)'
  ! grep -qs '"verdict":"failed"' "$VERDICTS" || fail "a returned item with a gated row was recorded failed"
  printf 'fix crash\t- [/] fix crash\n' > "$NOTES_FIXTURE/rows.game.agent"
  run settle_row fix-crash
  assert_equal "$(grep -c '"verdict":"failed"' "$VERDICTS")" 1
}

@test "reap settle: a hold already set is kept, and a failed retag releases only the hold it set" {
  settle_fixture
  row game agent gm-1 "- [ ] feat(game): held by a person $T #ask/hold1/b <!-- id:gm-1 -->"
  row game agent gm-2 "- [ ] feat(game): fresh hold $T #ask/mint1/a <!-- id:gm-2 -->"
  mv "$SANDBOX/bin/notes" "$SANDBOX/bin/notes.real"
  stub notes '[[ " $* " == *" --agent tag "* ]] && exit 1; exec notes.real "$@"'
  HELD=row-gm-1 run settle_answered_gates
  assert_success
  assert_output --partial 'could not retag game row gm-1 from #ask/hold1/b to #hold/row-gm-1'
  run grep -E '^agent-hold (set|release) row-gm-1' "$NOTES_FIXTURE/calls.log"
  assert_failure
  grep -q '^agent-hold set row-gm-2 ' "$NOTES_FIXTURE/calls.log"
  grep -q '^agent-hold release row-gm-2$' "$NOTES_FIXTURE/calls.log"
  # both rows keep their gate, so the next reap tries again
  grep -q '#ask/hold1/b <!-- id:gm-1 -->' "$NOTES_FIXTURE/rows.game.agent"
  grep -q '#ask/mint1/a <!-- id:gm-2 -->' "$NOTES_FIXTURE/rows.game.agent"
}

@test "reap settle: a re-post whose retag failed is kept, and the next pass gates the row on it instead of asking again" {
  settle_fixture
  row game agent gm-4 "- [ ] feat(game): cancelled ask $T #ask/gone1/a <!-- id:gm-4 -->"
  mv "$SANDBOX/bin/notes" "$SANDBOX/bin/notes.real"
  stub notes '[[ " $* " == *" --agent tag "* ]] && exit 1; exec notes.real "$@"'
  run settle_answered_gates
  assert_success
  assert_output --partial 'could not retag game row gm-4 from #ask/gone1/a to #ask/rep1'
  run grep -E '^agent-ask cancel ' "$NOTES_FIXTURE/calls.log"
  assert_failure
  mv "$SANDBOX/bin/notes.real" "$SANDBOX/bin/notes"
  run settle_answered_gates
  assert_success
  grep -q '#ask/rep1/a <!-- id:gm-4 -->' "$NOTES_FIXTURE/rows.game.agent"
  assert_equal "$(grep -c '^agent-ask post ' "$NOTES_FIXTURE/calls.log")" 1
}

# A headless gateway run's pane opens its transcript after its tail (gateway_launch); reap closes it
# by the record cmd_start left in $DIR/replay, since a move to queued drops the item's session.
@test "reap closes a headless run's replay once its item leaves review, keeps it in review on its session, and settles a running item whose replay opened" {
  project game beta "$SANDBOX/repos/game"
  printf '%s\n' '{"harnesses": {"paid": {"launcher": "opencode", "sandbox": "pub"}}}' > "$SANDBOX/harnesses.json"
  HARNESSES="$SANDBOX/harnesses.json"
  stub tmux-close 'echo "tmux-close $*" >> "$NOTES_FIXTURE/calls.log"'
  stub agent-panel 'exit 0'
  stub agent-ask 'exit 0'
  # landed: done, replay open. parked: in review on it. requeued: back in queued/, so no session.
  # ended: its session is gone, so no mark either. taken: done, its session live but not the replay (no mark).
  # opened: still running, its replay open: the tail did not move it.
  # old: an older run of parked whose replay is still open, since parked was requeued and restarted.
  mkdir -p "$FLEET_DISPATCH_DIR/replay"
  rec() { echo "$FLEET_DISPATCH_DIR/replay/${1%%:*}@game-agent-${1#*:}"; }
  for s in landed parked requeued ended taken opened; do
    started_item "$s" "lab:game-agent-$s"
    printf 'lab\tgame-agent-%s\t\n' "$s" > "$(rec "$s:$s")"
    case $s in taken | ended) ;; *) printf "%s\n" "$s" > "$NOTES_FIXTURE/tmux.option.game-agent-$s.@headless" ;; esac
  done
  sed -i 's/^agent: claude/agent: paid/' "$AGENT_QUEUE_DIR"/running/*.md
  agent-queue move landed done --status ok >/dev/null
  agent-queue move taken done --status ok >/dev/null
  agent-queue move parked review >/dev/null
  agent-queue move requeued queued >/dev/null
  printf 'lab\tgame-agent-old\t\n' > "$(rec parked:old)"; echo parked > "$NOTES_FIXTURE/tmux.option.game-agent-old.@headless"
  printf 'game-agent-%s\n' landed parked requeued taken opened old > "$NOTES_FIXTURE/tmux.sessions.lab"
  run cmd_reap
  assert_success
  for s in landed:landed requeued:requeued opened:opened parked:old; do
    assert_called "tmux-close -L lab session game-agent-${s#*:}"
    [ ! -e "$(rec "$s")" ] || fail "the record of $s outlived its close"
  done
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-opened.md)" status)" failed
  grep -q 'closed game-agent-landed: the headless run of queue item landed left its run (done)' "$FLEET_DISPATCH_DIR/log.md"
  # NEGATIVE CONTROL: a close by the record alone would kill a session another run now holds.
  for s in parked taken ended; do assert_not_called "tmux-close -L lab session game-agent-$s"; done
  [ -n "$(qitem review parked)" ] || fail "a replay in review moved its item"
  [ -e "$(rec parked:parked)" ] && [ -e "$(rec taken:taken)" ] || fail "a kept replay lost its record"
  [ ! -e "$(rec ended:ended)" ] || fail "a gone session kept its record"
  # An item waiting on its replay's session (an ask from the run) keeps it too.
  started_item asked lab:game-agent-asked '' '' human waiting
  printf 'lab\tgame-agent-asked\t\n' > "$(rec asked:asked)"; echo asked > "$NOTES_FIXTURE/tmux.option.game-agent-asked.@headless"
  echo game-agent-asked >> "$NOTES_FIXTURE/tmux.sessions.lab"
  run reap_replays
  assert_not_called "tmux-close -L lab session game-agent-asked"
  # A Claude item's open session is never read as a replay, whatever its tmux options say.
  started_item live lab:game-agent-live
  echo game-agent-live >> "$NOTES_FIXTURE/tmux.sessions.lab"
  echo live > "$NOTES_FIXTURE/tmux.option.game-agent-live.@headless"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-live:1\",\"status\":\"busy\",\"session_id\":\"sl\"}"'
  run cmd_reap
  [ -n "$(qitem running live)" ] || fail "a Claude item was settled by a replay mark"
}

# gone_remote_item -- fix-crash runs on razer-laptop, which answers: its tmux session is gone, as after
# the session closed its item there. This machine's store still reads the item running; the stubbed
# store-sync takes the close from origin ($NOTES_FIXTURE/origin-close, as razer-laptop's ok close) when it runs.
gone_remote_item() {
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50'
  remote_item fix-crash
  : > "$NOTES_FIXTURE/tmux.sessions.lab"
  # agent-queue syncs in the background (--bg) on every read and write; only the reap's own foreground sync reads origin here.
  stub store-sync 'echo "store-sync $*" >> "$NOTES_FIXTURE/calls.log"; case " $* " in *" --bg "*) exit 0 ;; esac
[ ! -e "$NOTES_FIXTURE/origin-down" ] || exit 1
[ -e "$NOTES_FIXTURE/origin-close" ] || exit 0
# the flag goes first: agent-queue syncs after a write, which would run this stub again
rm "$NOTES_FIXTURE/origin-close"; agent-queue set fix-crash "pr=o/game#12" "merged=abc123" >/dev/null && agent-queue move fix-crash done --status ok >/dev/null'
}

@test "reap reads a peer host's item from origin first: one its session closed ok there is not failed here (ar-4091)" {
  gone_remote_item
  : > "$NOTES_FIXTURE/origin-close"
  run cmd_reap
  assert_success
  grep -qx 'store-sync --now' "$NOTES_FIXTURE/calls.log" || fail "reap did not sync in the foreground before settling"
  refute_output --partial 'failed queue item fix-crash'
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)
  assert_equal "$(qfield "$f" status)" ok
  assert_equal "$(qfield "$f" merged)" abc123
}

@test "reap leaves a peer host's item running while this store cannot reach origin, and fails it once it can" {
  gone_remote_item
  : > "$NOTES_FIXTURE/origin-down"
  run cmd_reap
  assert_success
  [ -n "$(qitem running fix-crash)" ] || fail "settled a peer host's item from a store that could not read origin"
  grep -q 'queue item fix-crash left for the next pass' "$FLEET_DISPATCH_DIR/log.md" || fail 'no log line for the skipped item'
  rm "$NOTES_FIXTURE/origin-down"
  run cmd_reap
  [ -z "$(qitem running fix-crash)" ] || fail "kept an item whose remote session is gone once origin answered"
}

@test "reap counts a store whose sync reached no origin as not fresh, whatever store-sync exits" {
  gone_remote_item
  stub store-sync-age 'exit 1'
  run cmd_reap
  [ -n "$(qitem running fix-crash)" ] || fail "settled a peer host's item with no COMPLETE sync"
}

# ar-4452: ar-4025 started at once, was requeued after a partial landing, then waited on load behind agent items.
@test "reap: a requeued item of the human's goes back through agent-queue start" {
  stub fleet-dispatch 'echo "fleet-dispatch $*" >> "$NOTES_FIXTURE/calls.log"'
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes from=human >/dev/null
  run cmd_reap
  assert_success
  assert_output --partial 'requeued queue item fix-crash'
  assert_called 'fleet-dispatch start --item fix-crash'
}

@test "reap: the same requeue of an item an agent filed starts nothing (negative control)" {
  stub fleet-dispatch 'echo "fleet-dispatch $*" >> "$NOTES_FIXTURE/calls.log"'
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes from=auto:filer >/dev/null
  run cmd_reap
  assert_success
  assert_output --partial 'requeued queue item fix-crash'
  assert_not_called 'start --item fix-crash'
}

@test "reap: a requeued item of the human's keeps add's guards: a low one waits and says so in the dispatch log" {
  stub fleet-dispatch 'echo "fleet-dispatch $*" >> "$NOTES_FIXTURE/calls.log"'
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes from=human priority=low >/dev/null
  run cmd_reap
  assert_success
  assert_not_called 'start --item fix-crash'
  grep -qF 'start now: fix-crash is low priority' "$FLEET_DISPATCH_DIR"/log.md || fail "wait not logged"
}

@test "reap: a human item requeued after a usage limit is not hand-started into the same limit (negative control)" {
  stub fleet-dispatch 'echo "fleet-dispatch $*" >> "$NOTES_FIXTURE/calls.log"'
  codex_end_item th-lim '{"type":"task_complete","error":{"message":"x","codex_error_info":"usage_limit_exceeded"}}'
  agent-queue set cx from=human >/dev/null
  run cmd_reap
  assert_output --partial 'requeued queue item cx'
  assert_not_called 'start --item cx'
}
