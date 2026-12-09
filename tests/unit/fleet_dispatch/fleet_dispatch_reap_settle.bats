#!/usr/bin/env bats
# fleet-dispatch, reap: settling an item by its session, its live panes, its misses and its closing.
# One of the tests/unit/fleet_dispatch/*.bats files, split so CI shards can spread them (ar-6688);
# the fixtures and setup they share are in common.bash beside it.
# shard-seconds: 440 (measured, PR run 47917843970; tests/shard.sh reads it until main's table lists this file)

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

@test "reap: a run type that exists only as a profile is watched by its liveness, with no code edit (ar-3937)" {
  project game beta "$SANDBOX/repos/game"
  started_item wgone lab:game-agent-7 && started_item wlive lab:game-agent-8
  sed -i 's/^agent: claude/agent: wombat/' "$AGENT_QUEUE_DIR"/running/*-wgone.md "$AGENT_QUEUE_DIR"/running/*-wlive.md
  printf 'game-agent-%s\n' 7 8 > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-7:1\",\"status\":\"busy\",\"session_id\":\"c7\"}"'
  stub agent-ask 'exit 0'
  jq '.run_types.wombat = {kind: "harness", harnesses: ["wombat"], default: false, item_match: "", liveness: "process", process_match: "agent-wombat go", ready_probe: null, judged_by: "none", end_classifier: "none", outside_ends: []}' \
    "$REPO_ROOT/.config/fleet-dispatch/run-types.json" > "$SANDBOX/run-types.json"
  export DISPATCH_RUN_TYPES="$SANDBOX/run-types.json" DISPATCH_PROC="$SANDBOX/proc" DISPATCH_REAP_CONFIRM=0
  mkdir -p "$DISPATCH_PROC/4001"; printf 'AGENT_QUEUE_ITEM=wlive\0' > "$DISPATCH_PROC/4001/environ"
  stub pgrep "[ \"\$*\" = \"-u $(id -u) -f agent-wombat go\" ] || exit 2; echo 4001"
  cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-wgone.md 2>/dev/null)" ] || fail "a wombat item whose run is gone stayed active"
  [ -n "$(qitem running wlive)" ] || fail "reaped a wombat item whose run is live"
  # a profile with liveness none gives reap no witness: the same item is never reaped (negative control)
  started_item wnone lab:game-agent-7
  sed -i 's/^agent: claude/agent: wombat/' "$AGENT_QUEUE_DIR"/running/*-wnone.md
  jq '.run_types.wombat.liveness = "none" | .run_types.wombat.process_match = ""' "$SANDBOX/run-types.json" > "$SANDBOX/rt2.json"
  export DISPATCH_RUN_TYPES="$SANDBOX/rt2.json"
  cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -n "$(qitem running wnone)" ] || fail "reaped an item whose run type has no liveness witness"
}

@test "reap settles a hub-window item once none of its Claude sessions is live, and keeps one whose session is" {
  project game beta "$SANDBOX/repos/game"
  started_item hubgone '' && started_item hublive ''
  sed -i '/^session: *$/d; s/^agent: claude/agent: claude\nsessions: h1 h2/' "$AGENT_QUEUE_DIR"/running/*-hubgone.md
  sed -i '/^session: *$/d; s/^agent: claude/agent: claude\nsessions: h3/' "$AGENT_QUEUE_DIR"/running/*-hublive.md
  stub agent-panel 'echo "{\"target\":\"hub/dotfiles:2\",\"status\":\"idle\",\"session_id\":\"h3\"}"'
  stub agent-ask 'exit 0'
  export DISPATCH_REAP_CONFIRM=0   # the second witness has its own test
  run cmd_reap
  run cmd_reap
  assert_success
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-hubgone.md 2>/dev/null)" ] || fail "a hub item with no live session stayed active"
  [ -n "$(qitem running hublive)" ] || fail "reaped a hub item whose session is live"
  grep -q 'reaped h2' "$FLEET_DISPATCH_JOURNAL" || fail "the log does not name the session: $(cat "$FLEET_DISPATCH_JOURNAL")"
  stub agent-panel 'exit 0'
  started_item hubblind ''
  sed -i '/^session: *$/d; s/^agent: claude/agent: claude\nsessions: h9/' "$AGENT_QUEUE_DIR"/running/*-hubblind.md
  run cmd_reap
  run cmd_reap
  [ -n "$(qitem running hubblind)" ] || fail "reaped on an empty panel"
}

# PRs #909 and #910: their items recorded no session, so reap never read them. NEGATIVE CONTROL: with
# item_sessions dropping such an item, the merged one stays waiting and nothing is flagged.
@test "reap: an item with no session settles by its PR, and is flagged once when it cannot" {
  pr_item MERGED
  agent-queue move fix-crash waiting >/dev/null
  sed -i '/^session: /d' "$AGENT_QUEUE_DIR"/waiting/*-fix-crash.md
  started_item nopr '' '' '' human waiting
  sed -i '/^session: *$/d' "$AGENT_QUEUE_DIR"/waiting/*-nopr.md
  run cmd_reap
  assert_success
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)
  assert_equal "$(qfield "$f" status) $(qfield "$f" merged)" "ok $OID"
  assert_output --partial 'closed game: fix crash (queue item fix-crash, PR o/game#12 merged)'
  # No PR: no witness says it ended, so it is never failed, and the flag says what to do.
  [ -n "$(qitem waiting nopr)" ] || fail "moved an item nothing says has ended"
  assert_output --partial 'flagged queue item nopr (no session recorded: nothing watches this item'
  assert_equal "$(qfield "$(qitem waiting nopr)" note)" 'no session recorded: nothing watches this item; agent-queue claim it from a session, or close it'
  run cmd_reap
  refute_output --partial 'flagged queue item nopr'
  run grep -c 'queue item nopr: no session recorded' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  run live_runs
  assert_output ''
  # A claim gives it a witness: from then on it is an ordinary item, flagged no more.
  agent-queue claim nopr --sid live-1 >/dev/null
  stub agent-panel 'echo "{\"target\":\"hub/d:1\",\"status\":\"busy\",\"session_id\":\"live-1\"}"'
  stub agent-ask 'exit 0'
  run cmd_reap
  [ -n "$(qitem running nopr)$(qitem waiting nopr)" ] || fail "a claimed live item closed"
}

@test "reap: an item with no session and an open or closed PR parks or fails on it, flagged while it is open" {
  pr_item OPEN
  sed -i '/^session: /d' "$AGENT_QUEUE_DIR"/running/*-fix-crash.md
  run cmd_reap
  assert_success
  [ -n "$(qitem review fix-crash)" ] || fail "an open PR did not park it in review"
  assert_output --partial 'flagged queue item fix-crash (no session recorded (PR o/game#12)'
  # Parked on its open PR, later passes neither flag it again nor record another reap.
  run cmd_reap
  refute_output --partial 'flagged queue item fix-crash'
  run grep -c 'action reaped --from game --item fix-crash' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  printf 'CLOSED \n' > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_success
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)" status)" failed
  grep -qF -- '- [ ] fix crash' "$NOTES_FIXTURE/rows.game.agent" || fail "the row was not handed back"
  refute_output --partial 'flagged queue item fix-crash'
}

# ar-4551: agent-land records open_pr: before its checks and pr: only on a merge, so a landing that ends unmerged
# leaves a sessionless item with open_pr: alone. NEGATIVE CONTROL: reading only pr:, it is flagged and stays running.
@test "reap: an item with no session and only open_pr: settles by that PR (ar-4551)" {
  pr_item OPEN
  sed -i '/^session: /d; s/^pr: /open_pr: /' "$AGENT_QUEUE_DIR"/running/*-fix-crash.md
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.pr // "", .open_pr // ""] | join("|")')" "|o/game#12"
  run cmd_reap
  assert_success
  [ -n "$(qitem review fix-crash)" ] || fail "an open_pr: alone did not park it in review"
  assert_equal "$(agent-queue show fix-crash --json | jq -r .pr)" "o/game#12"
  printf 'CLOSED \n' > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)" status)" failed
}

# 2026-12-01: let-do-a-pass-dapper-forest-p2's session ended with #4377 open and green in open_pr:, and it failed
# "no PR", stopping its chain. NEGATIVE CONTROL: with item_with_branch_pr reading only pr: and the branch, it fails.
@test "reap: an item whose session is gone with only open_pr: parks in review on that PR, not failed" {
  pr_item OPEN
  sed -i 's/^pr: /open_pr: /' "$AGENT_QUEUE_DIR"/running/*-fix-crash.md
  run cmd_reap
  assert_success
  refute_output --partial 'failed queue item fix-crash'
  [ -n "$(qitem review fix-crash)" ] || fail "a gone session's open_pr: did not park it in review"
  assert_equal "$(agent-queue show fix-crash --json | jq -r .pr)" "o/game#12"
  grep -qF "its open_pr: PR o/game#12 recorded" "$FLEET_DISPATCH_JOURNAL" || fail "recorded PR not logged"
}

@test "reap: an open_pr: never replaces the pr: an item already records (ar-4551)" {
  pr_item OPEN
  sed -i '/^session: /d' "$AGENT_QUEUE_DIR"/running/*-fix-crash.md
  agent-queue set fix-crash open_pr=o/game#99 >/dev/null
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .pr, .open_pr] | join("|")')" "review|o/game#12|o/game#99"
}

@test "reap: an item whose pr: names two PRs reads each one, parks while either is open and records both merges in step (ar-1431)" {
  pr_item OPEN
  sed -i '/^session: /d' "$AGENT_QUEUE_DIR"/running/*-fix-crash.md
  agent-queue set fix-crash 'pr=o/game#12 o/game-private#7' >/dev/null
  # One merged and one closed unmerged: the work did not land, so it fails.
  started_item split ''
  agent-queue set split 'pr=o/game#12 o/game-private#8' >/dev/null
  printf 'CLOSED -\n' > "$NOTES_FIXTURE/pr.8"
  # Each ref answers on its own repo: a -R holding the whole list (a space or a #) is a repo gh cannot read.
  printf 'MERGED %s\n' "$OID" > "$NOTES_FIXTURE/pr.12"; printf 'OPEN -\n' > "$NOTES_FIXTURE/pr.7"
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; case "$5" in *" "* | *"#"*) exit 1 ;; esac; cat "$NOTES_FIXTURE/pr.$3"'
  run cmd_reap
  assert_success
  [ -n "$(qitem review fix-crash)" ] || fail "an open second PR did not park it in review"
  refute_output --partial 'could not read PR'
  grep -qF -- '-R o/game-private --json' "$NOTES_FIXTURE/calls.log" || fail "the second PR was not read on its own repo"
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-split.md)" status)" failed
  printf 'MERGED %s\n' 0123abcd > "$NOTES_FIXTURE/pr.7"
  run cmd_reap
  assert_success
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-fix-crash.md)
  assert_equal "$(qfield "$f" status)|$(qfield "$f" merged)" "ok|$OID 0123abcd"
}

@test "reap: an item with no session and a report is done; a flag keeps the note it had" {
  started_item withreport '' && started_item noted ''
  agent-queue set withreport report=/tmp/r.md >/dev/null
  agent-queue set noted 'note=waiting on the vendor' >/dev/null
  run cmd_reap
  assert_success
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-withreport.md)" status)" ok
  assert_equal "$(qfield "$(qitem running noted)" note)" 'no session recorded: nothing watches this item; agent-queue claim it from a session, or close it; was: waiting on the vendor'
  run cmd_reap
  refute_output --partial 'flagged queue item noted'
}

# ar-7266: a phase another piece of work landed had no way to close, so its session cancelled the item and the cancel
# guard asked the human "drop the duplicate?". NEGATIVE CONTROLS: an open line, an unmerged PR, the item's own PR and no plan.
@test "reap: a plan item whose phase lines are ticked with merged PRs closes ok, landed_by_other; an open line, an unmerged PR, its own PR or no plan leaves it (ar-7266)" {
  pr_item OPEN
  rm "$(qitem running fix-crash)"
  plan="$SANDBOX/landed-plan.md"
  printf '# p\n\n## Phases\n\n- [x] P1 one (#12)\n- [ ] P2 two\n- [x] P3 three, by other work (o/game#12)\n- [x] P4 four, ticked with no PR\n- [x] P5 five (#12)\n' > "$plan"
  for s in lp-p13:"1 3" lp-p2:2 lp-p4:4 lp-own:5; do
    agent-queue add --project game --slug "${s%%:*}" "phase ${s#*:}" >/dev/null
    agent-queue set "${s%%:*}" plan="$plan" phases="${s#*:}" >/dev/null
  done
  agent-queue set lp-own open_pr=o/game#12 >/dev/null
  agent-queue add --project game --slug noplan "no plan" >/dev/null
  # Ticked, but #12 is open: nothing closes, and each waiting item is logged once, not on every pass.
  run cmd_reap
  assert_success
  for s in lp-p13 lp-p2 lp-p4 lp-own noplan; do [ -n "$(qitem queued "$s")" ] || fail "$s moved while #12 is open"; done
  run cmd_reap
  assert_equal "$(grep -c 'queue item lp-p13: its phases are ticked as landed by other work, but PR o/game#12 OPEN, not merged' "$FLEET_DISPATCH_JOURNAL")" 1
  grep -q 'queue item lp-p2:\|queue item lp-p4:\|queue item noplan:' "$FLEET_DISPATCH_JOURNAL" && fail "logged an item whose lines are not all ticked with a PR"
  printf 'MERGED %s\n' "$OID" > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_success
  assert_output --partial 'closed queue item lp-p13 (landed by o/game#12)'
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-lp-p13.md)
  assert_equal "$(qfield "$f" status)|$(qfield "$f" end_reason)|$(qfield "$f" outcome)|$(qfield "$f" pr)|$(qfield "$f" merged)" "ok|landed_by_other|unrated|o/game#12|$OID"
  [ ! -e "$FLEET_DISPATCH_DIR/landed-wait/lp-p13" ] || fail "the closed item's wait stamp was kept"
  for s in lp-p2 lp-p4 lp-own noplan; do [ -n "$(qitem queued "$s")" ] || fail "$s closed"; done
  assert_equal "$(agent-queue show lp-own --json | jq -r '.pr // ""')" ""
  run cmd_reap
  assert_equal "$(grep -c 'queue item lp-own: .*it records a PR of its own, o/game#12' "$FLEET_DISPATCH_JOURNAL")" 1
}

# ar-4554: a hand tick that lists more than one ref, `(#N, unity-core #M)`, read as no PR, so a done phase sat queued
# 8.5h and set the queued age p90. NEGATIVE CONTROLS: words first `(see #12)`, a ref with a caveat `(#12 reverted)`,
# a second bare ref not merged `(#12, #34)` and a caveat on a second ref `(#12, #13 reverted)` each close nothing.
@test "reap: a phase ticked with a list closes on its bare refs; words first, a caveat or an unmerged second ref does not (ar-4554)" {
  pr_item MERGED
  rm "$(qitem running fix-crash)"
  plan="$SANDBOX/list-plan.md"
  printf '# p\n\n## Phases\n\n- [x] P1 one (#12, unity-core #77; a note)\n- [x] P2 two (see #12)\n- [x] P3 three (#12 reverted)\n- [x] P4 four (#12, #34)\n- [x] P5 five (#12, #13 reverted)\n' > "$plan"
  for s in ll-p1:1 ll-p2:2 ll-p3:3 ll-p4:4 ll-p5:5; do
    agent-queue add --project game --slug "${s%%:*}" "phase ${s#*:}" >/dev/null
    agent-queue set "${s%%:*}" plan="$plan" phases="${s#*:}" >/dev/null
  done
  printf 'MERGED %s\n' "$OID" > "$NOTES_FIXTURE/pr.state"
  # #12 is merged and #34 is open: only P4 reads #34, and it must wait on it.
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"; case " $* " in *" view 34 "*) echo "OPEN -";; *) cat "$NOTES_FIXTURE/pr.state";; esac'
  run cmd_reap
  assert_success
  assert_output --partial 'closed queue item ll-p1 (landed by '
  f=$(ls "$AGENT_QUEUE_DIR"/done/*/*-ll-p1.md)
  assert_equal "$(qfield "$f" status)|$(qfield "$f" end_reason)" "ok|landed_by_other"
  [[ "$(qfield "$f" pr)" == *'#12' ]] || fail "pr is not #12: $(qfield "$f" pr)"
  grep -q 'view 77 ' "$NOTES_FIXTURE/calls.log" && fail "a ref after a name was read as a PR"
  for s in ll-p2 ll-p3 ll-p4 ll-p5; do [ -n "$(qitem queued "$s")" ] || fail "$s closed"; done
  grep -q 'queue item ll-p4: .*PR o/game#34 OPEN, not merged' "$FLEET_DISPATCH_JOURNAL" || fail "ll-p4 did not wait on #34"
}

@test "reap leaves an item with no session alone inside its start grace" {
  started_item fresh '' '' '' human
  sed -i "/^session: *\$/d; s/^started: .*/started: $(date -u +%FT%TZ)/" "$AGENT_QUEUE_DIR"/running/*-fresh.md
  run cmd_reap
  assert_success
  refute_output --partial 'flagged'
  [ -n "$(qitem running fresh)" ] || fail "moved a fresh item"
}

# 2026-11-07 ar-900: one agent-panel read under load 33 left a live session out, and reap failed an
# urgent item whose re-read a minute later listed it. A miss is one witness; the gone verdict needs a
# second reap, DISPATCH_REAP_CONFIRM seconds or more later, that misses it too.
@test "reap fails a live-looking item only on two misses: one miss keeps it, a sighting between resets it, a quick re-run is no witness" {
  project game beta "$SANDBOX/repos/game"
  started_item flaky lab:game-agent-1 '' '' board:game:gm-7
  sed -i 's/^agent: claude/agent: claude\nsessions: s1\nrow: game:gm-7/' "$AGENT_QUEUE_DIR"/running/*-flaky.md
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-ask 'exit 0'
  miss() { stub agent-panel 'echo "{\"target\":\"lab/other-agent-9:1\",\"status\":\"busy\",\"session_id\":\"s9\"}"'; }
  seen() { stub agent-panel 'echo "{\"target\":\"lab/game-agent-1:1\",\"status\":\"busy\",\"session_id\":\"s1\"}"'; }
  mark="$FLEET_DISPATCH_DIR/reap-miss/flaky"
  # The 09:35 read: a non-empty panel that leaves the session out. One miss is not the verdict.
  miss; run cmd_reap; assert_success
  [ -n "$(qitem running flaky)" ] || fail "one agent-panel miss failed the item"
  [ -s "$mark" ] || fail "the miss was not recorded"
  # A re-run seconds later shares the same load, so it is no second witness.
  run cmd_reap
  [ -n "$(qitem running flaky)" ] || fail "a re-run inside DISPATCH_REAP_CONFIRM counted as a second witness"
  # The next read lists it: the miss is forgotten, and a later single miss starts over.
  seen; run cmd_reap
  [ -n "$(qitem running flaky)" ] && [ ! -e "$mark" ] || fail "a sighting did not clear the miss"
  miss; run cmd_reap
  [ -n "$(qitem running flaky)" ] || fail "a miss after a sighting failed the item"
  # A second miss a reap later (the mark aged past DISPATCH_REAP_CONFIRM) settles it, and its close
  # drops the mark at once, so an item agent-queue reopen puts back starts with no miss on record.
  echo $(( $(date +%s) - DISPATCH_REAP_CONFIRM - 1 )) > "$mark"
  run cmd_reap; assert_success
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-flaky.md 2>/dev/null)" ] || fail "two misses a reap apart did not settle the item"
  [ ! -e "$mark" ] || fail "the closed item's mark survived its close"
  # A mark whose slug is no longer active (an item closed some other way) is pruned on a pass that read
  # active items; a pass that read none (the queue may not have been readable) keeps them.
  echo 1 > "$mark"
  run cmd_reap
  [ -e "$mark" ] || fail "a pass that read no active item pruned the marks"
  started_item other lab:game-agent-1
  run cmd_reap
  [ ! -e "$mark" ] || fail "a stale mark survived a reap that read active items"
}

# steam-beta-cut-1106 was failed "session ended" while its Claude worked: agent-panel left it out.
@test "reap keeps an item whose recorded Claude process is running though agent-panel leaves it out, and settles it once the process is gone" {
  project game beta "$SANDBOX/repos/game"
  started_item busy lab:game-agent-1
  sed -i 's/^agent: claude/agent: claude\nsessions: s1 s2/' "$AGENT_QUEUE_DIR"/running/*-busy.md
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-ask 'exit 0'
  stub agent-panel 'echo "{\"target\":\"lab/other-agent-9:1\",\"status\":\"busy\",\"session_id\":\"s9\"}"'
  export DISPATCH_REAP_CONFIRM=0
  tail -f /dev/null >/dev/null 2>&1 3>&- & pid=$!   # sleep is a stub here
  mkdir -p "$HOME/.claude-bnb/sessions"
  jq -nc --argjson p "$pid" '{pid: $p, sessionId: "s2"}' > "$HOME/.claude-bnb/sessions/$pid.json"
  cmd_reap >/dev/null; cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -n "$(qitem running busy)" ] || { kill "$pid"; fail "reaped an item whose Claude process is running"; }
  # procStart is the pid's /proc start time: a match keeps the item, a different one is a reused pid.
  st=$(sed 's/.*) //' "/proc/$pid/stat" | cut -d' ' -f20)
  jq -nc --argjson p "$pid" --arg s "$st" '{pid: $p, sessionId: "s2", procStart: $s}' > "$HOME/.claude-bnb/sessions/$pid.json"
  echo '{"pid": 1' > "$HOME/.claude-bnb/sessions/0.json"   # a half-written file hides no other
  cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -n "$(qitem running busy)" ] || { kill "$pid"; fail "a matching procStart did not keep the item"; }
  jq -nc --argjson p "$pid" '{pid: $p, sessionId: "s2", procStart: "1"}' > "$HOME/.claude-bnb/sessions/$pid.json"
  cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-busy.md 2>/dev/null)" ] || { kill "$pid"; fail "a reused pid kept the item"; }
  rm -f "$FLEET_DISPATCH_DIR"/reap-miss/*
  agent-queue reopen busy --why test >/dev/null
  # A pid file for another session id, or a dead pid, is not this item's Claude.
  jq -nc --argjson p "$pid" '{pid: $p, sessionId: "other"}' > "$HOME/.claude-bnb/sessions/$pid.json"
  cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-busy.md 2>/dev/null)" ] || { kill "$pid"; fail "another session's process kept the item"; }
  kill "$pid"; wait "$pid" 2>/dev/null || true
  rm -f "$FLEET_DISPATCH_DIR"/reap-miss/*
  agent-queue reopen busy --why test >/dev/null
  jq -nc --argjson p "$pid" '{pid: $p, sessionId: "s2"}' > "$HOME/.claude-bnb/sessions/$pid.json"
  cmd_reap >/dev/null; cmd_reap >/dev/null
  [ -n "$(ls "$AGENT_QUEUE_DIR"/done/*/*-busy.md 2>/dev/null)" ] || fail "a dead pid kept the item"
}

# Confirmed gone stays gone: settle_item leaves an item whose PR is open waiting, and it must not
# re-enter the mark-then-confirm cycle, logging a fresh miss and settling half as often.
@test "reap keeps a confirmed miss for an item it parks in review on its open PR" {
  pr_item OPEN
  agent-queue move fix-crash waiting >/dev/null
  sed -i 's/^agent: claude$/agent: claude\nsessions: old-1/' "$AGENT_QUEUE_DIR"/waiting/*-fix-crash.md
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-1:1\",\"status\":\"busy\",\"session_id\":\"new-1\"}"'
  stub agent-ask 'exit 0'
  export DISPATCH_REAP_CONFIRM=0
  for _ in 1 2 3 4; do cmd_reap >/dev/null; done
  [ -n "$(qitem review fix-crash)" ] || fail "the item did not park in review"
  [ -e "$FLEET_DISPATCH_DIR/reap-miss/fix-crash" ] || fail "the confirmed mark was dropped"
  run grep -c 'is not on agent-panel' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
}

@test "reap moves nothing when it cannot read the sessions or the asks" {
  project game beta "$SANDBOX/repos/game"
  started_item p lab:game-agent-1 '' '' human waiting
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  stub agent-panel 'exit 1'
  stub agent-ask 'exit 0'
  run cmd_reap
  [ -n "$(qitem waiting p)" ] || fail "moved an item on an unreadable agent-panel"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-1:1\",\"status\":\"busy\"}"'
  stub agent-ask 'exit 1'
  run cmd_reap
  [ -n "$(qitem waiting p)" ] || fail "moved an item on an unreadable agent-ask"
}

@test "reap reads the server from the item: a live session on default is kept, one gone from it is settled" {
  project game beta "$SANDBOX/repos/game"
  row game human 'fix crash' '- [/] fix crash'
  started_item fix-crash default:game-agent-1 run '' 'board:game:fix crash'
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.default"
  stub agent-panel 'exit 0'; stub agent-ask 'exit 0'
  run cmd_reap
  [ -n "$(qitem running fix-crash)" ] || fail "reaped a session live on the server its item names"
  assert_not_called 'start'

  # The same name live on lab only is not this session.
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  printf 'game-agent-1\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  run cmd_reap
  [ -z "$(qitem running fix-crash)" ] || fail "kept an item whose session is gone from its server"
  grep -qF -- '- [ ] fix crash' "$NOTES_FIXTURE/rows.game.human" || fail "row still started"
}

@test "reap: a recorded session restore has not reopened yet is not reaped, until restore consumes its record (ar-2140)" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_REAP_CONFIRM=0   # the second witness has its own test
  row game human 'fix crash' '- [/] fix crash'
  started_item fix-crash lab:game-agent-1 run '' 'board:game:fix crash'
  started_item other lab:game-agent-2 run
  # A hub item records no tmux session, only the Claude that works it.
  started_item hub-work '' run
  sed -i 's/^agent: claude$/agent: claude\nsessions: conv-hub/' "$AGENT_QUEUE_DIR"/running/*-hub-work.md
  mkdir -p "$FLEET_DISPATCH_DIR/panes"
  jq -n '{server: "lab", instance: "1 1", panes: [{session: "game-agent-1", window: "w", cwd: "/x", claude: "conv-1"}]}' \
    > "$FLEET_DISPATCH_DIR/panes/lab.lost.json"
  jq -n '{server: "hub", instance: "2 2", panes: [{session: "dotfiles", window: "h", cwd: "/x", claude: "conv-hub"}]}' \
    > "$FLEET_DISPATCH_DIR/panes/hub.lost.json"
  # A record that will not read holds every session of its server.
  started_item odd default:game-agent-5 run
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  echo '{"server": "default", "pan' > "$FLEET_DISPATCH_DIR/panes/default.lost.json"
  # A miss from before the death is no witness once the record holds the item.
  mkdir -p "$FLEET_DISPATCH_DIR/reap-miss" && date +%s > "$FLEET_DISPATCH_DIR/reap-miss/hub-work"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-9:1\",\"status\":\"busy\",\"session_id\":\"someone-else\"}"'
  stub agent-ask 'exit 0'
  run cmd_reap; run cmd_reap
  assert_success
  [ -n "$(qitem running fix-crash)" ] || fail "reaped a session its lost record still owes a reopen"
  grep -qF -- '- [/] fix crash' "$NOTES_FIXTURE/rows.game.human" || fail "un-started the row of a session owed a reopen"
  [ -n "$(qitem running hub-work)" ] || fail "reaped a hub conversation its lost record still owes a reopen"
  [ ! -e "$FLEET_DISPATCH_DIR/reap-miss/hub-work" ] || fail "kept a miss mark while the record held the item"
  [ -n "$(qitem running odd)" ] || fail "an unreadable lost record let reap settle its server's session"
  # Negative control: a session no record holds is gone as before.
  [ -z "$(qitem running other)" ] || fail "kept a gone session no lost record holds"

  # Restore consumed the records: a session still missing now is gone.
  mv "$FLEET_DISPATCH_DIR/panes/lab.lost.json" "$FLEET_DISPATCH_DIR/panes/lab.restored.json"
  mv "$FLEET_DISPATCH_DIR/panes/hub.lost.json" "$FLEET_DISPATCH_DIR/panes/hub.restored.json"
  run cmd_reap; run cmd_reap
  [ -z "$(qitem running fix-crash)" ] || fail "kept a gone session after restore finished"
  [ -z "$(qitem running hub-work)" ] || fail "kept a gone hub conversation after restore finished"
}

@test "reap: a lost record holds an item by its Claude, so a later item in a recycled lane is reaped (ar-7853)" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_REAP_CONFIRM=0
  # The record's conversation in lane game-agent-1 was conv-old.
  mkdir -p "$FLEET_DISPATCH_DIR/panes"
  jq -n '{server: "lab", instance: "1 1", panes: [{session: "game-agent-1", window: "w", cwd: "/x", claude: "conv-old"}]}' \
    > "$FLEET_DISPATCH_DIR/panes/lab.lost.json"
  # A later item wt started in the same lane name, with a Claude of its own.
  started_item later lab:game-agent-1 run
  sed -i 's/^agent: claude$/agent: claude\nsessions: conv-new/' "$AGENT_QUEUE_DIR"/running/*-later.md
  # Negative control: the item whose Claude the record holds stays owed its reopen.
  started_item owed lab:game-agent-1 run
  sed -i 's/^agent: claude$/agent: claude\nsessions: conv-old/' "$AGENT_QUEUE_DIR"/running/*-owed.md
  # A record that will not read still holds an item that records its Claude: cannot-tell is live.
  started_item blind default:game-agent-5 run
  sed -i 's/^agent: claude$/agent: claude\nsessions: conv-blind/' "$AGENT_QUEUE_DIR"/running/*-blind.md
  : > "$NOTES_FIXTURE/tmux.sessions.default"
  echo '{"server": "default", "pan' > "$FLEET_DISPATCH_DIR/panes/default.lost.json"
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-9:1\",\"status\":\"busy\",\"session_id\":\"someone-else\"}"'
  stub agent-ask 'exit 0'
  run cmd_reap; run cmd_reap
  assert_success
  [ -z "$(qitem running later)" ] || fail "a lost record held a later item by its recycled lane name"
  [ -n "$(qitem running owed)" ] || fail "reaped an item whose Claude the lost record still owes a reopen"
  [ -n "$(qitem running blind)" ] || fail "an unreadable lost record let reap settle an item that records its Claude"
}

@test "reap: a lost record holds an item by its newest Claude only, so one restarted after the death is reaped" {
  project game beta "$SANDBOX/repos/game"
  export DISPATCH_REAP_CONFIRM=0
  mkdir -p "$FLEET_DISPATCH_DIR/panes"
  jq -n '{server: "lab", instance: "1 1", panes: [{session: "game-agent-1", window: "w", cwd: "/x", claude: "conv-old"}]}' \
    > "$FLEET_DISPATCH_DIR/panes/lab.lost.json"
  # Dispatch restarted the item after the death: conv-old is on the record, its newer conv-new ended too.
  started_item moved lab:game-agent-2 run
  sed -i 's/^agent: claude$/agent: claude\nsessions: conv-old conv-new/' "$AGENT_QUEUE_DIR"/running/*-moved.md
  # Negative control: an item whose newest Claude is the one on the record stays owed its reopen.
  started_item owed lab:game-agent-1 run
  sed -i 's/^agent: claude$/agent: claude\nsessions: conv-older conv-old/' "$AGENT_QUEUE_DIR"/running/*-owed.md
  stub agent-panel 'echo "{\"target\":\"lab/game-agent-9:1\",\"status\":\"busy\",\"session_id\":\"someone-else\"}"'
  stub agent-ask 'exit 0'
  run cmd_reap; run cmd_reap
  assert_success
  [ -z "$(qitem running moved)" ] || fail "a lost record held an item by a Claude it had before its restart"
  [ -n "$(qitem running owed)" ] || fail "reaped an item whose newest Claude the lost record still owes a reopen"
}

@test "tier3 gate: a cleanup row ranks first and promotes high, a feat or a deps bump merges behind the same gate, an L row is left to route" {
  pr_lane_ready
  row agent-runtime agent 'drop the dead timer' '- [ ] chore(timer): drop the dead timer #tier/3 #low'
  row agent-runtime agent 'prune the hooks' '- [ ] refactor(hooks): prune the dead hooks #tier/3'
  row agent-runtime agent 'add a panel' '- [ ] feat(panel): add a timer panel #tier/3'
  # A chore that bumps a dependency is shared infrastructure (DISPATCH_CLEANUP_NOT), not cleanup.
  row agent-runtime agent 'bump jq' '- [ ] chore(deps): bump jq to 1.8 #tier/3'
  pr_lane_verdict 'drop the dead timer' timer; pr_lane_verdict 'prune the hooks' hooks false L; pr_lane_verdict 'add a panel' panel; pr_lane_verdict 'bump jq' jq

  fill --dry-run --json
  # Cleanup ranks first (its #low lifted to high); every S or M tier-3 row is the one gate's.
  assert_equal "$(jq -r 'select(.state == "ready" and .worker == "tier3") | .key' <<<"$output" | paste -sd, -)" 'drop the dead timer,bump jq,add a panel'
  DISPATCH_PER_PASS=5 fill
  assert_success
  f=$(agent-queue list --json --state queued | jq -r 'select(.title | test("drop the dead timer")) | .slug')
  [ -n "$f" ] || fail "the cleanup row was not queued"
  run agent-queue show "$f" --json
  assert_equal "$(jq -r '"\(.tags) | \(.priority) | \(.hold // "")"' <<<"$output")" 'cleanup tier3 | high | '
  run item_brief "$output"
  refute_output --partial -- '--pr-only'
  assert_output --partial 'agent-land refuses a tier-3 PR without that line'
  assert_output --partial 'Merge with agent-land'
  # The L row the judge skipped is neither started nor queued by fill: route gives it a shaping item (route_rows).
  [ "$(state_of 'prune the hooks')" = '- [ ]' ] || fail "an L cleanup row was started"
  assert_equal "$(pr_lane_keys)" 'add a panel,bump jq'
  g=$(agent-queue list --json --state queued | jq -r 'select(.title | test("add a timer panel")) | .slug')
  run item_brief "$(agent-queue show "$g" --json)"
  refute_output --partial -- '--pr-only'
  assert_output --partial 'agent-land refuses a tier-3 PR without that line'
}

@test "tier3 gate: a tier-3 cleanup pick ranks as a day pick does, and a focus project adds nothing" {
  pr_lane_ready
  focus_on agent-runtime
  row agent-runtime agent 'drop the dead timer' '- [ ] chore(timer): drop the dead timer #tier/3'
  pr_lane_verdict 'drop the dead timer' timer
  run t3_picks "$(t3_rows '')"
  assert_success
  assert_equal "$(jq -r .why <<<"$output")" 'cleanup, tier3, #normal, alpha'
}

@test "reap closes a queue item whose session ended: ok with a PR, failed without; a closed one is left alone" {
  project game beta "$SANDBOX/repos/game"
  agent-queue add --project game --slug a "do a"
  agent-queue add --project game --slug b "do b"
  agent-queue add --project game --slug c "do c"
  stub wt 'echo "game-$WT_N"'
  for s in a b c; do WT_N=$s cmd_start --item "$s" >/dev/null; done
  agent-queue set a pr=12 merged=0123abcd
  agent-queue move c done --status ok
  printf 'game-c\n' > "$NOTES_FIXTURE/tmux.sessions.lab"
  run cmd_reap
  assert_success
  assert_output --partial 'failed queue item b'
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-a.md)" status)" ok
  assert_equal "$(qfield "$(ls "$AGENT_QUEUE_DIR"/done/*/*-b.md)" status)" failed
}
