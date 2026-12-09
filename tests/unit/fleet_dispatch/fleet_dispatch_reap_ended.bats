#!/usr/bin/env bats
# fleet-dispatch, reap: items a worker or a lost host ended, partial lands and watch items, replays, peer hosts and requeues.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in common.bash beside it.
# shard-seconds: 74 (estimated from the 215 s its source file measured over 87 tests; tests/shard.sh reads it until main's table lists this file)

load 'common'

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

# 2026-12-07: razer-laptop held the lease and settled four live workstation hand sessions, whose items record
# Claude ids and no tmux session, by reading its own processes (ar-4935 P3).
@test "reap judges a worker's item with Claude ids and no tmux session by that worker's Claude: live keeps it, no answer leaves it, two misses in a row settle it" {
  project game beta "$SANDBOX/repos/game"
  worker '2.0 16 1 50'
  remote_item fix-crash
  sed -i 's/^session: .*/sessions: sid-x/' "$(qitem running fix-crash)"
  # the ssh stub runs the worker's command here, so this registry file is the worker's live Claude
  mkdir -p "$HOME/.claude/sessions"
  printf '{"pid":%s,"sessionId":"sid-x"}' "$$" > "$HOME/.claude/sessions/$$.json"
  stub agent-ask 'exit 0'
  export DISPATCH_REAP_CONFIRM=0   # a miss settles on the second reap
  run cmd_reap
  assert_success
  run cmd_reap
  [ -n "$(qitem running fix-crash)" ] || fail "settled an item whose Claude runs on its worker"
  grep -q 'host-claude-live' "$NOTES_FIXTURE/calls.log" || fail "the worker was not asked for its Claude"
  # miss, no answer, miss: a read that cannot tell clears the first miss, so only two in a row settle
  rm "$HOME/.claude/sessions/$$.json"
  run cmd_reap
  echo 255 > "$NOTES_FIXTURE/ssh.rc"
  run cmd_reap
  [ -n "$(qitem running fix-crash)" ] || fail "settled an item whose worker did not answer"
  rm "$NOTES_FIXTURE/ssh.rc"
  run cmd_reap
  [ -n "$(qitem running fix-crash)" ] || fail "settled on a miss that followed a read that could not tell"
  run cmd_reap
  assert_success
  [ -z "$(qitem running fix-crash)" ] || fail "kept an item whose Claude is gone on its worker"
}

# ucp-162 merged its unity-core half on 2026-11-08, its session ended, and it sat in review for good.
@test "reap: a partial merge whose session is gone goes back to the queue for its final landing, keeping its row and after items open" {
  pr_item MERGED
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"; echo "{\"dispatch_model\":\"opus\"}"'
  agent-queue set fix-crash "merged=$OID" partial=yes lane_run=r-part >/dev/null
  legacy next "after: fix-crash" --project game 'next phase'
  run cmd_reap
  assert_success
  assert_output --partial 'requeued queue item fix-crash (game-agent-1 ended: its final landing, after o/game#12 merged as a partial)'
  # Its PR merged and it goes back only for the other repo's landing: the run redid nothing (ar-7426, hc-1418).
  # NEGATIVE CONTROL: with no cause this filed `model-lane outcome r-part redo --cause requeue`.
  assert_called 'model-lane outcome r-part unrated --cause partial'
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
  assert_equal "$(grep -c 'its requeued run ended without it' "$FLEET_DISPATCH_JOURNAL")" 1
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
  stub model-lane 'echo "model-lane $*" >> "$NOTES_FIXTURE/calls.log"; echo "{\"dispatch_model\":\"opus\"}"'
  agent-queue set fix-crash lane_run=r-parked >/dev/null
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash (game-agent-1 ended: its final landing, after o/game#12 merged as a partial, now that gate closed)'
  # The parked run ended without the final landing: its requeue stays rated.
  assert_called 'model-lane outcome r-parked redo --cause requeue'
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
  assert_equal "$(grep -c 'validate-fix-crash-11111111 lands its final landing' "$FLEET_DISPATCH_JOURNAL")" 1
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
  assert_equal "$(grep -c "its final landing waits on ask $id" "$FLEET_DISPATCH_JOURNAL")" 1
  ( SETTINGS_OVERRIDES=/dev/null; agent-ask answer "$id" a && agent-ask deliver --all ) >/dev/null 2>&1
  it=$(agent-queue show fix-crash --json)
  assert_equal "$(jq -r '[.state, .partial, .merged, .tags] | join(" ")' <<<"$it")" "queued yes $OID ask:$id=a+b"
  # NEGATIVE CONTROL: with the ask answered, an ended run goes back for its final landing as before.
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash (game-agent-1 ended: its final landing, after o/game#12 merged as a partial)'
}

# ar-7078: ar-6900 was requeued for its final landing, waited on ask MiA7JX, and the first run the answer
# started parked in review as its second: the `was:` of its note still held the requeue.
@test "reap: a partial's first run after an ask's answer goes back for its final landing; only the note's head counts" {
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes >/dev/null
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash (game-agent-1 ended: its final landing'
  id=$(agent-ask post --project game --task fix-crash --options 'a=exempt it|b=keep the cap' 'exempt the gaps?')
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" waiting
  # NEGATIVE CONTROL: the requeue is still in the note, behind the ask's; a whole-note match read it as this run's.
  [[ "$(agent-queue show fix-crash --json | jq -r .note)" == *"was: "*"ended: its final landing"* ]] || fail 'the requeue left the note'
  ( SETTINGS_OVERRIDES=/dev/null; agent-ask answer "$id" a && agent-ask deliver --all ) >/dev/null 2>&1
  agent-queue move fix-crash running --if queued >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash (game-agent-1 ended: its final landing'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" queued
  assert_not_called 'ptask game --agent add chore(land)'
}

# ar-7078: ar-4985 parked in review on 2026-11-24 01:46 with .dotfiles#3343 open; it merged at 03:02 and the
# item sat a week, its note still reading "requeued".
@test "reap: a parked partial says so in its note, and goes back once the rest of its PRs merged after it parked" {
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes 'pr=o/game#12 o/game#13' open_pr=o/game#13 landed_by=s1=o/game#12 >/dev/null
  run cmd_reap
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  run cmd_reap
  it=$(agent-queue show fix-crash --json)
  assert_equal "$(jq -r .state <<<"$it")" review
  run note_head "$it"
  assert_output 'session game-agent-1 ended again without its final landing; parked in review until its after: item or the rest of its PRs land'
  agent-queue set fix-crash review=2026-01-01T00:00:00Z >/dev/null
  # NEGATIVE CONTROLS: its PR still open, merged before it parked, or every PR already landed: it stays parked,
  # and the park note is written once.
  echo 'OPEN -' > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  echo 'MERGED 2025-12-01T00:00:00Z' > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  agent-queue set fix-crash 'landed_by=s1=o/game#12 s2=O/game#13' >/dev/null
  echo 'MERGED 2026-06-01T00:00:00Z' > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  refute_output --partial 'requeued queue item fix-crash'
  it=$(agent-queue show fix-crash --json)
  assert_equal "$(jq -r .state <<<"$it")" review
  [[ "$(jq -r .note <<<"$it")" != *"ended again"*"ended again"* ]] || fail 'the park note was written twice'
  agent-queue set fix-crash landed_by=s1=o/game#12 >/dev/null
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash (game-agent-1 ended: its final landing, after o/game#12 o/game#13 merged as a partial, now that o/game#13 merged)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .partial] | join(" ")')" 'queued yes'
  # That run also ends without the landing: it parks again, and the merge it acted on does not send it back.
  agent-queue move fix-crash running >/dev/null
  agent-queue set fix-crash session=lab:game-agent-1 >/dev/null
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  run cmd_reap
  refute_output --partial 'requeued queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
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
  assert_equal "$(grep -c 'could not read PR o/game#12' "$FLEET_DISPATCH_JOURNAL")" 1
  assert_equal "$(grep -c 'session game-agent-1 gone' "$NOTES_FIXTURE/calls.log")" 0
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" running
  # it has stood DISPATCH_ORPHAN_HOURS: one #red agent row, no page, then nothing more
  sed -i "1s/^[0-9]*/$(( $(date +%s) - DISPATCH_ORPHAN_HOURS * 3600 ))/" "$FLEET_DISPATCH_DIR/stuck/fix-crash"
  run cmd_reap
  assert_output --partial 'agent row for queue item fix-crash (on the game board)'
  run cmd_reap
  refute_output --partial 'agent row'
  assert_equal "$(grep -c 'ptask game --agent add chore(review): reap has not read PR o/game#12.* (queue item fix-crash) #red #size/s --origin fleet-dispatch --why runtime-fault$' "$NOTES_FIXTURE/calls.log")" 1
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
  assert_equal "$(grep -c 'merged with no merge commit its forge could read' "$FLEET_DISPATCH_JOURNAL")" 1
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
  assert_equal "$(grep -c 'in review: PR o/game#12 merged, its watch still trips' "$FLEET_DISPATCH_JOURNAL")" 1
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
  assert_equal "$(grep -c 'queue item fix-crash left in running for the next pass: its close found a lock busy' "$FLEET_DISPATCH_JOURNAL")" 1
  [ ! -e "$FLEET_DISPATCH_DIR/stuck/fix-crash" ] || fail "a busy lock read as a watch that still trips"
  # NEGATIVE CONTROL: the lock free, the next pass's close is the recheck, and it closes ok.
  echo 0 > "$NOTES_FIXTURE/watch.rc"
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .status] | join("|")')" 'done|ok'
}

@test "reap: a stuck item whose agent board refuses the row says so on stderr, pages nobody, and files it once the board takes it" {
  pr_item OPEN
  : > "$NOTES_FIXTURE/pr.state"
  printf '6\ngame takes a session row only as an evidenced fault\n' > "$NOTES_FIXTURE/refuse.game"
  run cmd_reap
  printf '%s 0\n%s\n' "$(( $(date +%s) - DISPATCH_ORPHAN_HOURS * 3600 ))" "$(sed -n 2p "$FLEET_DISPATCH_DIR/stuck/fix-crash")" > "$FLEET_DISPATCH_DIR/stuck/fix-crash"
  run cmd_reap
  assert_output --partial 'agent row for queue item fix-crash (not filed: the game board did not take the row (notes exit 6))'
  # notes' own reason rides on the line, since exit 6 is the gate or the daily cap and only it tells which (ar-7558)
  assert_output --partial 'fleet-dispatch: the game board did not take the row (notes exit 6: game takes a session row only as an evidenced fault): chore(review): reap has not read PR o/game#12'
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
  grep -q 'evidence commit .* is an ancestor of forgejo/main' "$FLEET_DISPATCH_JOURNAL" || fail "not proven on forgejo/main"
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
  grep -q 'host razer-laptop lost, queue item fix-crash requeued from feat/fix@abc123' "$FLEET_DISPATCH_JOURNAL" || fail 'no log line for the lost host'
  run item_brief "$it"
  assert_output --partial 'left its unfinished work on branch feat/fix at abc123 on origin'
  assert_output --partial 'An earlier run of this item on razer-laptop was lost when that machine stopped answering: anything it had not pushed is gone with it. Its last note: patched the parser, tests next'
}

# fleet-home-resilience P7, end to end (ar-6908): the killed worker's item is picked up by a node that
# answers. The two reaps above and the brief are each proven alone; this runs the pass that follows them.
@test "a killed worker's item is started again by the next pass on a node that answers, from its pushed branch, never on the lost host" {
  lost_host_item
  run cmd_reap
  assert_success
  [ -n "$(qitem running fix-crash)" ] || fail "one miss re-queued the item"
  echo $(( $(date +%s) - 700 )) > "$MISS"
  touch -d '-100 seconds' "$MISS"
  run cmd_reap
  assert_output --partial 'requeued queue item fix-crash (its host razer-laptop is lost)'
  [ -n "$(qitem queued fix-crash)" ] || fail "the lost host's item is not back in the queue"
  : > "$NOTES_FIXTURE/calls.log"
  # The start's brief is the last shell word of the command wt opens the pane with (printf %q'd there).
  stub wt 'echo "wt $*" >> "$NOTES_FIXTURE/calls.log"; eval "set -- $WT_NEW_CMD"; printf "%s\n" "${@: -1}" > "$NOTES_FIXTURE/brief.txt"; echo "game-agent-1"'
  # The worker still does not answer (ssh 255), so no probe lists it: the pass has only this machine.
  run "$REPO_ROOT/.local/bin/fleet-dispatch" run
  assert_success
  assert_output --partial 'started queue item fix-crash'
  assert_not_called 'wt new --host razer-laptop'
  f=$(qitem running fix-crash)
  [ -n "$f" ] || fail "fix-crash did not start again"
  [ "$(qfield "$f" host)" != razer-laptop ] || fail "the item went back to the lost host"
  # The new session is told to start from the pushed branch and what the lost run last said.
  run cat "$NOTES_FIXTURE/brief.txt"
  assert_output --partial 'left its unfinished work on branch feat/fix at abc123 on origin'
  assert_output --partial 'Its last note: patched the parser, tests next'
  # The lost run's session stays named on the item: the Stop hook's fence for a host that wakes up.
  assert_equal "$(agent-queue show fix-crash --json | jq -r .lost)" 'razer-laptop sid-a'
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
  grep -q 'this machine has not synced the store in 30 minutes either' "$FLEET_DISPATCH_JOURNAL" || fail 'no log line for the missing witness'
}

@test "a dotfiles PR landed on any host is pulled on every roster host, the lease holder and each peer, once, and a peer that does not answer is tried until it does (ar-2453, ar-8165)" {
  local pub="$SANDBOX/dot" priv="$SANDBOX/dot-private" dir="$SANDBOX/cursors" d
  for d in "$pub" "$priv"; do git init -q "$d"; done
  git -C "$pub" remote add origin git@github.com:Me/.dotfiles.git
  git -C "$priv" remote add origin https://github.com/Me/.dotfiles-private
  mkdir -p "$dir"
  # This machine is `state`; hp answers over ssh (its calls log under $SANDBOX/hp); idle-worker does not (255).
  sandbox_fleet --self hp
  stub autopull 'echo "autopull $*" >> "$NOTES_FIXTURE/calls.log"; [ ! -e "$NOTES_FIXTURE/down" ]'
  stub dotfiles-autopull 'echo "dotfiles-autopull $*" >> "$NOTES_FIXTURE/calls.log"'
  # fleet-dispatch resolved PUB and PRIV from the lib when the harness sourced it, before this test ran.
  PUB=$pub PRIV=$priv NOTES_INGEST="$SANDBOX/ingest.jsonl"
  export DOTFILES_AUTOPULL="$SANDBOX/bin/autopull"
  unset INVOCATION_ID
  echo '{"ts":"2026-11-23T20:00:00-08:00","action":"done","pr":"Me/.dotfiles#3"}' > "$NOTES_INGEST"
  # The first read starts at the end of the record: what landed before it pulls nothing.
  run pull_live "$dir"
  assert_success
  assert_not_called "autopull --now $SANDBOX/dot"
  # A landing this machine merged (razer-laptop holding the lease) or one imported from a worker: the
  # record holds both, and the read pulls the checkout here and on every peer.
  printf '%s\n' '{"ts":"2026-11-23T21:03:17-08:00","action":"done","pr":"me/.dotfiles-private#1312"}' \
    '{"ts":"2026-11-23T21:04:00-08:00","action":"item-set","pr":"Me/.dotfiles#4"}' \
    '{"ts":"2026-11-23T21:05:00-08:00","action":"done","pr":"Me/home-config#9 1080"}' >> "$NOTES_INGEST"
  run pull_live "$dir"
  assert_success
  refute_output --partial 'failed to start'
  assert_called "autopull --now $priv --bg"
  NOTES_FIXTURE="$SANDBOX/hp" assert_called "dotfiles-autopull --now $HOME/.dotfiles-private --bg"
  # An item-set naming a PR pulls nothing, nor does a repo with no stowed checkout.
  assert_not_called "autopull --now $pub --bg"
  NOTES_FIXTURE="$SANDBOX/hp" assert_not_called "--now $HOME/.dotfiles "
  assert_equal "$(cat "$dir/pull.pending")" 'idle-worker priv'
  # The next read with nothing new pulls nothing that started, and asks idle-worker again.
  : > "$NOTES_FIXTURE/calls.log"; : > "$SANDBOX/hp/calls.log"
  run pull_live "$dir"
  assert_not_called "autopull --now $SANDBOX/dot"
  assert_called 'idle-worker'
  NOTES_FIXTURE="$SANDBOX/hp" assert_not_called 'dotfiles-autopull'
  # A failed start here is said and stays pending; a host gone from the roster is dropped.
  sandbox_fleet --self hp
  sed -i '/idle-worker/,/fleet_place/d' "$FLEET_INVENTORY"
  touch "$NOTES_FIXTURE/down"
  echo '{"ts":"2026-11-23T22:00:00-08:00","action":"done","pr":"Me/.dotfiles#5"}' >> "$NOTES_INGEST"
  run pull_live "$dir"
  assert_output --partial "record: dotfiles-autopull of pub on state failed to start (rc 1); the next read tries again"
  NOTES_FIXTURE="$SANDBOX/hp" assert_called "dotfiles-autopull --now $HOME/.dotfiles --bg"
  assert_equal "$(cat "$dir/pull.pending")" 'state pub 1'
  # A new landing for a pair already pending keeps its count; one that keeps failing is said and dropped.
  echo '{"ts":"2026-11-23T22:01:00-08:00","action":"done","pr":"Me/.dotfiles#55"}' >> "$NOTES_INGEST"
  run pull_live "$dir"
  assert_equal "$(cat "$dir/pull.pending")" 'state pub 2'
  run pull_live "$dir"
  assert_output --partial "record: dotfiles-autopull of pub on state failed to start 3 times (rc 1); dropped; run there: dotfiles-autopull --now ~/.dotfiles"
  [ ! -s "$dir/pull.pending" ] || fail "a pair past its tries stayed pending: $(cat "$dir/pull.pending")"
  echo 'state pub 1' > "$dir/pull.pending"
  rm "$NOTES_FIXTURE/down"; : > "$NOTES_FIXTURE/calls.log"
  run pull_live "$dir"
  assert_called "autopull --now $pub --bg"
  [ ! -s "$dir/pull.pending" ] || fail "a started pull stayed pending: $(cat "$dir/pull.pending")"
  # A line still being appended is read once it is whole.
  : > "$NOTES_FIXTURE/calls.log"
  printf '%s' '{"ts":"2026-11-23T22:20:00-08:00","action":"done","pr":"Me/.dot' >> "$NOTES_INGEST"
  run pull_live "$dir"
  assert_not_called "autopull --now $SANDBOX/dot"
  # A line jq cannot read drops no done line after it.
  printf '%s\n' 'files-private#7"}' 'not json {' '{"ts":"2026-11-23T22:21:00-08:00","action":"done","pr":"Me/.dotfiles#8"}' >> "$NOTES_INGEST"
  run pull_live "$dir"
  assert_called "autopull --now $priv --bg"
  assert_called "autopull --now $pub --bg"
  # Under a unit the pull here starts in a scope that unloads if a stop kills systemd-run before the
  # manager attaches it, so a lost start leaves no failed run-p*.scope for triage (ar-6516).
  # The scope outlives the unit, so it keeps no TMPDIR inside the unit's RuntimeDirectory, which systemd
  # removes on the stop (fleet-state's TMPDIR=%t/fleet-state failed every rustc of the pass, ar-8416).
  stub systemd-run 'echo "systemd-run $*" >> "$NOTES_FIXTURE/calls.log"; echo "scope TMPDIR=${TMPDIR-unset} RUNTIME_DIRECTORY=${RUNTIME_DIRECTORY-unset}" >> "$NOTES_FIXTURE/calls.log"'
  # Exported as globals, as systemd hands them over: unset on a prefix assignment drops only that
  # layer and shows the sandbox's TMPDIR beneath it.
  mkdir -p "$SANDBOX/run/other" "$SANDBOX/run/fleet-state" "$SANDBOX/tmp/own"
  local sandbox_tmp=$TMPDIR
  export RUNTIME_DIRECTORY="$SANDBOX/run/other:$SANDBOX/run/fleet-state" TMPDIR="$SANDBOX/run/fleet-state"
  : > "$NOTES_FIXTURE/calls.log"
  echo '{"ts":"2026-11-23T22:30:00-08:00","action":"done","pr":"Me/.dotfiles#6"}' >> "$NOTES_INGEST"
  INVOCATION_ID=abc run pull_live "$dir"
  assert_success
  assert_called "systemd-run --user --scope --quiet --collect $SANDBOX/bin/autopull --now $pub --bg"
  assert_called "scope TMPDIR=unset RUNTIME_DIRECTORY=unset"
  # A TMPDIR of the unit's own choosing outside its runtime dir stays.
  export RUNTIME_DIRECTORY="$SANDBOX/run/fleet-state" TMPDIR="$SANDBOX/tmp/own"
  : > "$NOTES_FIXTURE/calls.log"
  echo '{"ts":"2026-11-23T22:31:00-08:00","action":"done","pr":"Me/.dotfiles#9"}' >> "$NOTES_INGEST"
  INVOCATION_ID=abc run pull_live "$dir"
  assert_success
  assert_called "scope TMPDIR=$SANDBOX/tmp/own RUNTIME_DIRECTORY=unset"
  unset RUNTIME_DIRECTORY
  export TMPDIR=$sandbox_tmp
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
  grep -q 'closed game-agent-landed: the headless run of queue item landed left its run (done)' "$FLEET_DISPATCH_JOURNAL"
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

@test "reap reads a peer host's item from origin first: one its session closed ok there is not failed here (ar-4091)" {
  gone_remote_item
  : > "$NOTES_FIXTURE/origin-close"
  run cmd_reap
  assert_success
  # An origin read (`fresh`): a clean `--now` fetches nothing (ar-6542), and a full sync waits on the backup push (ar-8263).
  grep -qx 'store-sync fresh' "$NOTES_FIXTURE/calls.log" || fail "reap did not read origin in the foreground before settling"
  # The agent store alone: reap reads the queue, so a notes remote that is down holds no item.
  ! grep -q -- '--store notes' "$NOTES_FIXTURE/calls.log" || fail "reap read the notes store"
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
  grep -q 'queue item fix-crash left for the next pass' "$FLEET_DISPATCH_JOURNAL" || fail 'no log line for the skipped item'
  rm "$NOTES_FIXTURE/origin-down"
  run cmd_reap
  [ -z "$(qitem running fix-crash)" ] || fail "kept an item whose remote session is gone once origin answered"
}

@test "reap counts a store that could not be read at origin as not fresh, so it settles no peer host's item" {
  gone_remote_item
  stub store-sync 'exit 1'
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

@test "reap: a requeued item of the human's keeps add's guards: a low one waits and says so" {
  stub fleet-dispatch 'echo "fleet-dispatch $*" >> "$NOTES_FIXTURE/calls.log"'
  pr_item MERGED
  agent-queue set fix-crash "merged=$OID" partial=yes from=human priority=low >/dev/null
  run cmd_reap
  assert_success
  assert_not_called 'start --item fix-crash'
  assert_output --partial 'fix-crash is low priority, so a dispatch pass starts it in its turn'
}

@test "reap: a human item requeued after a usage limit is not hand-started into the same limit (negative control)" {
  stub fleet-dispatch 'echo "fleet-dispatch $*" >> "$NOTES_FIXTURE/calls.log"'
  codex_end_item th-lim '{"type":"task_complete","error":{"message":"x","codex_error_info":"usage_limit_exceeded"}}'
  agent-queue set cx from=human >/dev/null
  run cmd_reap
  assert_output --partial 'requeued queue item cx'
  assert_not_called 'start --item cx'
}
