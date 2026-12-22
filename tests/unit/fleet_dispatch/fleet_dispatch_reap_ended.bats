#!/usr/bin/env bats
# fleet-dispatch, reap: items a worker or a lost host ended, partial lands and watch items, replays, peer hosts and requeues.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in common.bash beside it.
# shard-seconds: 156 (main run 48349454627's per-test JUnit times for these tests, after the ar-8486 split, plus about 21 for the four ar-11266 ones; tests/shard.sh reads it until main's table lists this file)

load 'common'
load 'fleet_dispatch_reap_ended'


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
  # ar-9811: it parks in review, where its after: item or the rest of its PRs release it, and asks only once it
  # has sat DISPATCH_ORPHAN_HOURS unreleased: then it files no row, asks keyed by its cause and waits on that ask
  # in queued/, held by its ask: tag until the answer releases it (ar-10131).
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  refute_output --partial '(ask '
  sed -i "1s/^[0-9]*/$(( $(date +%s) - DISPATCH_ORPHAN_HOURS * 3600 ))/" "$FLEET_DISPATCH_DIR/stuck/fix-crash"
  run cmd_reap
  local id; id=$(agent-queue show fix-crash --json | jq -r .ask)
  assert_output --partial "queue item fix-crash (ask $id, queued on ask $id)"
  assert_not_called 'ptask game --owner agent add'
  grep -q 'o/game#12 merged as a partial and two runs ended without the final landing' "$HOME"/.agent/asks/*/"$id".md || fail "ask $id lacks the cause"
  # ar-2897: parked, it is settled. NEGATIVE CONTROL: before reap_stuck every later pass logged it again
  # (526 lines in two days) and nothing ever filed a row.
  run cmd_reap
  refute_output --partial 'fix-crash'
  run cmd_reap
  refute_output --partial 'fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" queued
  assert_equal "$(grep -c 'its requeued run ended without it' "$FLEET_DISPATCH_JOURNAL")" 1
  assert_equal "$(cat "$HOME"/.agent/asks/*/*.md | grep -c '^blocker: fleet-dispatch/game:')" 1
}


# ar-11266: hc-1630 moved itself to queued on hp-victus at 20:29:28Z on 2026-12-18; razer-laptop, whose origin did not
# have that move yet, closed it failed at 20:32:33Z, and the merge kept the close.
@test "reap leaves an item its session moved to queued in its worker's clone, not yet on origin, and logs why (ar-11266)" {
  gone_remote_item
  worker_clone queued
  run cmd_reap
  assert_success
  refute_output --partial 'failed queue item fix-crash'
  [ -n "$(qitem running fix-crash)" ] || fail "reap moved an item its session had moved on its worker: $output"
  grep -qF "queue item fix-crash left for the next pass: its worker's clone says queued, not running" "$FLEET_DISPATCH_JOURNAL" || fail 'no log line saying why it was left'
  # Its worker stops answering agent-queue: the move already seen still stands.
  stub timeout 'case " $* " in *" agent-queue show "*) exit 124 ;; esac; exec /usr/bin/timeout "$@"'
  run cmd_reap
  assert_success
  [ -n "$(qitem running fix-crash)" ] || fail "a worker that stopped answering undid the hold: $output"
}


@test "reap leaves an item whose PR closed when its session moved it to queued in its worker's clone (ar-11266)" {
  gone_remote_item
  gh_script 'echo "CLOSED -"'
  agent-queue set fix-crash pr=o/game#12 >/dev/null
  worker_clone queued
  run cmd_reap
  assert_success
  refute_output --partial 'failed queue item fix-crash'
  [ -n "$(qitem running fix-crash)" ] || fail "reap moved an item its session had moved on its worker: $output"
  grep -qF "its worker's clone says queued, not running" "$FLEET_DISPATCH_JOURNAL" || fail 'no log line saying why it was left'
}


@test "negative control: reap fails an item its worker's clone still says is running (ar-11266)" {
  gone_remote_item
  worker_clone
  run cmd_reap
  assert_success
  assert_output --partial 'failed queue item fix-crash'
  assert_called "'agent-queue' 'show' 'fix-crash'"   # the worker was asked
  [ -z "$(qitem running fix-crash)" ] || fail "kept a gone run its worker also reads as running"
}


@test "negative control: reap fails an item whose worker's queued copy is from before this run, or whose worker never answers (ar-11266)" {
  gone_remote_item
  worker_clone queued
  sed -i '/^requeued:/d' "$(ls "$WORKER_QUEUE"/queued/*-fix-crash.md)"   # as queued before its start, a clone that never pulled the start
  run cmd_reap
  assert_success
  assert_output --partial 'failed queue item fix-crash'
  remote_item fix-two
  stub timeout 'case " $* " in *" agent-queue show "*) exit 124 ;; esac; exec /usr/bin/timeout "$@"'
  run cmd_reap
  assert_success
  assert_output --partial 'failed queue item fix-two'
}
