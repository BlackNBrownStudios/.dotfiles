#!/usr/bin/env bats
# fleet-dispatch, reap: settling an item by its session, its live panes, its misses and its closing.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in common.bash beside it.
# shard-seconds: 158 (main run 48349454627's per-test JUnit times for these tests, after the ar-8486 split; tests/shard.sh reads it until main's table lists this file)

load 'common'


@test "reap fails a board item whose session ended without closing it, un-starts its row, records failed" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash' '- [/] fix crash'
  started_item fix-crash lab:game-agent-1 run '' 'board:game:fix crash'
  run cmd_reap
  assert_success
  grep -qF -- '- [ ] fix crash' "$NOTES_FIXTURE/rows.game.human" || fail "row still started"
  assert_equal "$(jq -r .verdict "$FLEET_DISPATCH_DIR/verdicts.jsonl")" failed
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)" status)" failed
}


@test "reap leaves an item started again during its pass to the new session: the ended one does not fail it (ar-8374)" {
  project game beta "$SANDBOX/repos/game"
  started_item redo lab:game-agent-1
  started_item gone lab:game-agent-3
  printf 'game-agent-2\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  # The pass reads its list, then dispatch requeues redo and starts it on game-agent-2 before the loop reaches it.
  eval "listed_$(declare -f item_sessions)"
  item_sessions() {
    local snap; snap=$(listed_item_sessions)
    sed -i 's/^session: .*/session: lab:game-agent-2/; s/^started: .*/started: 2026-11-03T10:05:00Z/' "$(qitem running redo)"
    printf '%s\n' "$snap"
  }
  run cmd_reap
  assert_success
  refute_output --partial 'failed queue item redo'
  [ -n "$(qitem running redo)" ] || fail "the re-dispatched item left running"
  assert_equal "$(qfield "$(qitem running redo)" note)" ''
  grep -qF 'queue item redo left: it was started again during this pass' "$FLEET_DISPATCH_JOURNAL" || fail "no log line: $(cat "$FLEET_DISPATCH_JOURNAL")"
  # Negative control: an item still on its ended session fails as before.
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-gone.md)" status)" failed
}


@test "reap leaves a board item its session closed ok, and its row, alone" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash' '- [x] fix crash'
  started_item fix-crash lab:game-agent-1 run '' 'board:game:fix crash'
  agent-queue move fix-crash done --status ok >/dev/null
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  run cmd_reap
  assert_not_called 'start'
  # Closed, it holds no slot even while the human reuses its tmux session.
  run live_runs
  assert_output ''
}


@test "reap leaves a live session's item running while it neither waits nor asks" {
  project game beta "$SANDBOX/repos/game"
  started_item fix-crash lab:game-agent-1 run
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-1:1\",\"status\":\"busy\"}"'
  stub agent-ask 'exit 0'
  run cmd_reap
  assert_success
  [ -n "$(qitem running fix-crash)" ] || fail "moved a working session's item"
  # 2026-11-04: the weight field after state read as "runningheavy", and every pass re-moved every live item.
  ! grep -q reaped "$FLEET_DISPATCH_JOURNAL" 2>/dev/null || fail "reaped an item already in its state: $(cat "$FLEET_DISPATCH_JOURNAL")"
  assert_not_called 'start'
}


# 2026-11-03: a plan item sat in running/ at its plan, and the Overview's "Waiting for you" was empty.
@test "reap moves an item to waiting while its session waits on the human or stopped on a pending ask, and back after" {
  project game beta "$SANDBOX/repos/game"
  started_item p lab:game-agent-1
  started_item q lab:game-agent-2
  started_item r lab:game-agent-3
  started_item s lab:game-agent-4
  printf 'game-agent-%s\n' 1 2 3 4 > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'for x in 1:waiting 2:idle 3:busy 4:shell; do echo "{\"target\":\"lab/game-agent-${x%:*}:1\",\"status\":\"${x#*:}\"}"; done'
  stub agent-ask 'for n in 2 3 4; do printf "a$n\tgame\t\tpending\tquestion\tq?\ta|b\t\t\t\tb\t2026-11-03\tgame-agent-$n\n"; done'
  run cmd_reap
  assert_success
  [ -n "$(qitem waiting p)" ] || fail "the session at its plan is not waiting"
  [ -n "$(qitem waiting q)" ] || fail "the session stopped on a pending ask is not waiting"
  # carrying on past its ask: busy, or in a shell (agent-panel's own working pair, so a gate never flaps)
  [ -n "$(qitem running r)" ] && [ -n "$(qitem running s)" ] || fail "a session still working past its ask moved to waiting"

  stub agent-panel 'printf "%s\n" "{\"target\":\"lab/game-agent-1:1\",\"status\":\"busy\"}" "{\"target\":\"lab/game-agent-2:1\",\"status\":\"idle\"}"'
  stub agent-ask 'exit 0'
  run cmd_reap
  [ -n "$(qitem running p)" ] && [ -n "$(qitem running q)" ] || fail "an answered session stayed waiting"
}


@test "reap leaves a live session's item in review while it works at its PR, and moves it to waiting only when it asks the human" {
  project game beta "$SANDBOX/repos/game"
  started_item v lab:game-agent-1 '' '' human review
  started_item w lab:game-agent-2 '' '' human review
  sed -i "s/^started: .*/&\nreview: 2026-11-03T11:00:00Z/" "$AGENT_QUEUE_DIR"/review/*-w.md
  printf 'game-agent-%s\n' 1 2 > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'for x in 1:idle 2:waiting; do echo "{\"target\":\"lab/game-agent-${x%:*}:1\",\"status\":\"${x#*:}\"}"; done'
  stub agent-ask 'exit 0'
  run cmd_reap
  assert_success
  [ -n "$(qitem review v)" ] || fail "a session idle at its PR left review"
  [ -n "$(qitem waiting w)" ] || fail "a session on a PR that asks the human is not waiting"
  stub agent-panel 'for x in 1:idle 2:idle; do echo "{\"target\":\"lab/game-agent-${x%:*}:1\",\"status\":\"${x#*:}\"}"; done'
  run cmd_reap
  assert_success
  [ -n "$(qitem review w)" ] || fail "an answered session on a PR did not go back to review"
}


# 2026-11-21 (ar-4406): an ask a past Claude left pending on a recycled lane moved each agy trainee's
# item review -> waiting, so reap_replays kept its replay open for hours and no batch review saw its diff.
@test "reap never moves a headless harness's item to waiting on a stale ask from its lane, and puts a stuck one back in review" {
  project game beta "$SANDBOX/repos/game"
  jq -n '{harnesses: {agy: {launcher: "agy", headless: true, timeout_min: 30, models: {flash: "flash"}}}}' > "$SANDBOX/harnesses.json"
  HARNESSES="$SANDBOX/harnesses.json"
  started_item t lab:game-agent-1 run '' human review
  started_item u lab:game-agent-2 run '' human waiting
  sed -i 's/^agent: claude$/agent: agy/' "$AGENT_QUEUE_DIR"/review/*-t.md "$AGENT_QUEUE_DIR"/waiting/*-u.md
  sed -i "s/^started: .*/&\nreview: 2026-11-03T11:00:00Z/" "$AGENT_QUEUE_DIR"/waiting/*-u.md
  printf 'game-agent-%s\n' 1 2 > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'exit 0'
  stub agent-ask 'for n in 1 2; do printf "a$n\tgame\t\tpending\tquestion\tq?\ta|b\t\t\t\tb\t2026-11-02\tgame-agent-$n\t\t\told-sid-$n\n"; done'
  run cmd_reap
  assert_success
  [ -n "$(qitem review t)" ] || fail "a headless item left review on another session's ask"
  [ -n "$(qitem review u)" ] || fail "a headless item stuck in waiting did not go back to review"
}


# 2026-11-05: about a fifth of running items were dead: a shell kept the tmux session after claude
# exited, or a hub-window item had no session of its own, and reap read both as live forever.
@test "reap settles an item whose claude exited though its tmux session lives; a parked pane, a live Codex run and a fresh start are kept" {
  project game beta "$SANDBOX/repos/game"
  started_item gone lab:game-agent-1
  started_item parked lab:game-agent-2
  started_item codex lab:game-agent-3
  sed -i 's/^agent: claude/agent: codex/' "$AGENT_QUEUE_DIR"/running/*-codex.md
  started_item fresh lab:game-agent-4
  sed -i "s/^started: .*/started: $(date -u +%FT%TZ)/" "$AGENT_QUEUE_DIR"/running/*-fresh.md
  started_item kept lab:game-agent-5
  printf 'game-agent-%s\n' 1 2 3 4 5 > "$NOTES_FIXTURE/tmux.sessions.lab"
  mkdir -p "$HOME/.agent/parked"; : > "$HOME/.agent/parked/game-agent-2:1"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-5:1\",\"status\":\"busy\",\"session_id\":\"s5\"}"'
  stub agent-ask 'exit 0'
  codex_run codex   # its Codex run is live (process_gone has its own test)
  export DISPATCH_REAP_CONFIRM=0   # the second witness has its own test
  run cmd_reap
  run cmd_reap
  assert_success
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-gone.md 2>/dev/null)" ] || fail "an item whose claude exited stayed active"
  for k in parked codex fresh kept; do [ -n "$(qitem running "$k")" ] || fail "reaped $k"; done
}


# ar-7078: fleet-shepherd's budget park of ar-5774 in dotfiles-agent-52 (2026-11-25) held it running with no
# Claude until the human requeued it on 11-30, and its ledger also covered ar-6522, a later item in that lane.
@test "reap: a park ledger holds only the Claude it names, and a budget park lapses after DISPATCH_ORPHAN_HOURS" {
  project game beta "$SANDBOX/repos/game"
  local n
  for n in 1 2 3 4; do started_item "p$n" "lab:game-agent-$n"; sed -i "s/^session: .*/&\nsessions: sid-$n/" "$(qitem running "p$n")"; done
  printf 'game-agent-%s\n' 1 2 3 4 > "$NOTES_FIXTURE/tmux.sessions.lab"
  mkdir -p "$HOME/.agent/parked"
  printf 'session_id=sid-old\nwhy=budget\nparked=%s\n' "$(date +%s)" > "$HOME/.agent/parked/game-agent-1:%1"   # another Claude's
  printf 'session_id=sid-2\nwhy=budget\nparked=%s\n' "$(date +%s)" > "$HOME/.agent/parked/game-agent-2:%2"
  printf 'session_id=sid-3\nwhy=budget\nparked=%s\n' "$(( $(date +%s) - (DISPATCH_ORPHAN_HOURS + 1) * 3600 ))" > "$HOME/.agent/parked/game-agent-3:%3"
  printf 'session_id=sid-4\nwhy=human\nparked=%s\n' "$(( $(date +%s) - (DISPATCH_ORPHAN_HOURS + 1) * 3600 ))" > "$HOME/.agent/parked/game-agent-4:%4"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-9:1\",\"status\":\"busy\",\"session_id\":\"s9\"}"'
  stub agent-ask 'exit 0'
  export DISPATCH_REAP_CONFIRM=0   # the second witness has its own test
  run cmd_reap
  run cmd_reap
  assert_success
  [ -z "$(qitem running p1)" ] || fail "another Claude's park ledger held p1"
  [ -z "$(qitem running p3)" ] || fail "a budget park past DISPATCH_ORPHAN_HOURS held p3"
  # NEGATIVE CONTROLS: a fresh budget park of the item's own Claude, and a human park of any age, still hold.
  [ -n "$(qitem running p2)" ] || fail "a fresh budget park did not hold p2"
  [ -n "$(qitem running p4)" ] || fail "a human park lapsed"
}


@test "reap: a Codex item whose tmux session a Claude item took over settles once its run is gone, on two reaps (ar-1087)" {
  project game beta "$SANDBOX/repos/game"
  started_item cxgone lab:game-agent-7 && started_item cxlive lab:game-agent-8 && started_item claudeitem lab:game-agent-7
  sed -i 's/^agent: claude/agent: codex/' "$AGENT_QUEUE_DIR"/running/*-cxgone.md "$AGENT_QUEUE_DIR"/running/*-cxlive.md
  printf 'game-agent-%s\n' 7 8 > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-7:1\",\"status\":\"busy\",\"session_id\":\"c7\"}"'
  stub agent-ask 'exit 0'
  codex_run cxlive claudeitem   # a process that is not the launcher's would not be listed; the slug decides
  run cmd_reap
  [ -n "$(qitem running cxgone)" ] || fail "one reap is one witness, and it settled"
  grep -q "queue item cxgone's Codex run is not live" "$FLEET_DISPATCH_JOURNAL" || fail "no miss logged: $(cat "$FLEET_DISPATCH_JOURNAL")"
  echo $(( $(date +%s) - DISPATCH_REAP_CONFIRM - 1 )) > "$FLEET_DISPATCH_DIR/reap-miss/cxgone"
  run cmd_reap
  assert_success
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-cxgone.md 2>/dev/null)" ] || fail "a Codex item whose run is gone stayed active"
  for k in cxlive claudeitem; do [ -n "$(qitem running "$k")" ] || fail "reaped $k"; done
  # pgrep failing cannot tell, and cannot-tell is live (negative control)
  started_item cxblind lab:game-agent-8
  sed -i 's/^agent: claude/agent: codex/' "$AGENT_QUEUE_DIR"/running/*-cxblind.md
  stub pgrep 'exit 3'
  export DISPATCH_REAP_CONFIRM=0
  cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -n "$(qitem running cxblind)" ] || fail "reaped a Codex item on a pgrep that could not read"
  # a listed run whose environment will not read cannot tell either; one that exited (no dir) is skipped
  mkdir -p "$DISPATCH_PROC/4999"; printf 'AGENT_QUEUE_ITEM=x\0' > "$DISPATCH_PROC/4999/environ"; chmod 000 "$DISPATCH_PROC/4999/environ"
  stub pgrep "[ \"\$*\" = \"-u $(id -u) -f agent-codex (run|resume)\" ] || exit 2; echo 4998; echo 4999"
  cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -n "$(qitem running cxblind)" ] || fail "reaped a Codex item on an environment that would not read"
  chmod 600 "$DISPATCH_PROC/4999/environ"
  stub pgrep "[ \"\$*\" = \"-u $(id -u) -f agent-codex (run|resume)\" ] || exit 2; echo 4998"
  cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -z "$(qitem running cxblind)" ] || fail "a run that exited after pgrep listed it kept its item live"
}
