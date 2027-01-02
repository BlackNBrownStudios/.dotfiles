#!/usr/bin/env bats
# A part of fleet_dispatch_reap_pr.bats (see its header), split off fleet_dispatch_reap_pr_part4.bats to keep each file under 220 s (ar-10489).

load 'fleet_dispatch_reap_pr'

# ar-9850 (2026-12-13): (both items carry one queued stamp, so the step's earlier slug ranks it first.) A land step ar-8863's first lander filed (for its PR #5557) ended in review with no pr:; queued before its
# parked item, it still outranked it and ar-8863 (#5557, land try 1 of 2) got no second lander.
@test "reap: a land step in review whose session stopped owns nothing; its parked item's second lander starts" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  started_item a-land-fix-crash lab:game-agent-9 "" "" item:fix-crash review
  agent-queue set a-land-fix-crash 'title=land o/game#12 (fix-crash) once the forge answers' >/dev/null
  agent-queue set fix-crash "land_tries=1 $h1" >/dev/null
  # NEGATIVE CONTROL: the step's session is live, so the step owns the PR and no lander starts
  echo game-agent-9 >> "$NOTES_FIXTURE/tmux.sessions.lab"
  fix_ended "$h1" PASS
  run cmd_reap
  refute_output --partial 'land queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .land_tries, .note] | join("|")')" "review|1 $h1|PR o/game#12 is worked by queue item a-land-fix-crash"
  # The session stopped: the step owns nothing, and the second lander starts
  : > "$NOTES_FIXTURE/tmux.sessions.lab"
  reap_to_lander
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h1:0:12}, try 2 of 2)"
}


@test "reap: a spent PR whose ask agent-ask refuses keeps its old stamp, so the next pass asks (ar-9811)" {
  local h1=1111111111111111111111111111111111111111 real id old
  pr_item OPEN
  run cmd_reap
  real="$SANDBOX/bin/agent-ask.real"; cp -P "$SANDBOX/bin/agent-ask" "$real"
  stub agent-ask "[ \"\$1\" != post ] || [ ! -e '$NOTES_FIXTURE/ask.refuse' ] || { echo 'asks dir not writable' >&2; exit 1; }; exec '$real' \"\$@\""
  touch "$NOTES_FIXTURE/ask.refuse"
  for _ in 1 2 3; do fix_ended "$h1" FAIL; run cmd_reap; done
  assert_output --partial 'fleet-dispatch: ask_stuck: agent-ask post took no ask about queue item fix-crash (exit 1: asks dir not writable)'
  refute_output --partial 'asked about queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_human // ""] | join("|")')" "review|"
  rm "$NOTES_FIXTURE/ask.refuse"
  fix_ended "$h1" FAIL; run cmd_reap
  id=$(agent-queue show fix-crash --json | jq -r .ask)
  assert_output --partial "asked about queue item fix-crash (PR o/game#12 is red at ${h1:0:12} after 2 fix-ci tries, ask $id, returned to its board row behind ask $id)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .fix_human] | join("|")')" "done|$h1 fix"
  run cmd_reap
  refute_output --partial 'fix-crash'
  assert_not_called 'ptask game --owner agent add'
}

# ar-9102 (2026-12-15): in 7 days 21 lander sessions on 15 items (47 USD) only ran agent-land on a PR already green.
# Reap starts it in a transient user unit and leaves the PR to it while the unit runs; a lander comes once it ended.
@test "reap: a green PR lands headless in a transient unit, left to it while it runs, and its lander starts once it ended" {
  local h1=1111111111111111111111111111111111111111 host
  host=$(hostname -s 2>/dev/null) || host=$(hostname)
  pr_item OPEN
  run cmd_reap
  stub systemctl 'echo "systemctl $*" >> "$NOTES_FIXTURE/calls.log"; [ -e "$NOTES_FIXTURE/land-unit.active" ]'
  # The newest entry about the unit names its invocation; that invocation's own last line is what agent-land said.
  stub journalctl 'case " $* " in *" -o json "*) echo "{\"USER_INVOCATION_ID\":\"i1\"}" ;; *" _SYSTEMD_INVOCATION_ID=i1 "*) echo "agent-land: checks failed on o/game#12" ;; esac'
  echo 0 > "$NOTES_FIXTURE/land-unit.rc"
  fix_ended "$h1" PASS
  run cmd_reap
  assert_success
  assert_output --partial "landing queue item fix-crash headless (PR o/game#12 green at ${h1:0:12}, unit fleet-land-fix-crash)"
  : > "$NOTES_FIXTURE/land-unit.active"
  refute_output --partial 'land queue item fix-crash'
  run grep -c -- "^systemd-run --user --unit fleet-land-fix-crash --collect --quiet -p WorkingDirectory=/ --setenv=PATH=.* -- agent-land 12 --repo o/game --item fix-crash$" "$NOTES_FIXTURE/calls.log"
  assert_output 1
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .headless_land, .land_tries // ""] | join("|")')" "review|$h1 $host|"
  # While the unit runs, the PR is its: no lander, no second unit.
  run cmd_reap
  refute_output --partial 'fix-crash'
  run grep -c -- '--unit fleet-land-fix-crash' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  # The unit, not the stamp, holds it: a stamp lost after the start still starts no lander and no second unit.
  agent-queue set fix-crash headless_land= >/dev/null
  run cmd_reap
  refute_output --partial 'fix-crash'
  agent-queue set fix-crash "headless_land=$h1 $host" >/dev/null
  # It ended without landing it, saying why: work to do, so the lander takes it, its land_stop carrying that line for its brief (ar-12394).
  rm "$NOTES_FIXTURE/land-unit.active"
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h1:0:12}, try 1 of 2)"
  run grep -c 'ended without landing it (agent-land: checks failed on o/game#12); a lander session takes it, briefed with that' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  assert_equal "$(agent-queue show fix-crash --json | jq -r .land_stop)" "ended ${h1:0:12} agent-land: checks failed on o/game#12"
  run grep -c -- '--unit fleet-land-fix-crash' "$NOTES_FIXTURE/calls.log"
  assert_output 1
}

@test "reap: a green PR whose headless unit does not start is started headless once more, then goes to its lander; a red PR never lands headless" {
  local h1=1111111111111111111111111111111111111111 h2=2222222222222222222222222222222222222222 host
  host=$(hostname -s 2>/dev/null) || host=$(hostname)
  pr_item OPEN
  run cmd_reap
  fix_ended "$h1" FAIL
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 red at ${h1:0:12}, try 1 of 2)"
  refute_output --partial 'headless'
  # The fix turns it green; no unit runs (the shared systemctl stub reads it inactive), and setup's stub fails the unit's start (no land-unit.rc).
  fix_ended "$h2" PASS
  run cmd_reap
  refute_output --partial "land queue item fix-crash"
  run grep -c "queue item fix-crash: headless agent-land of PR o/game#12 at ${h2:0:12} not started (systemd-run --user --unit fleet-land-fix-crash failed); the next pass starts it headless once more" "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.headless_land, .land_stop] | join("|")')" "$h2 $host|start ${h2:0:12}"
  # Its one start again fails too: spent, so the lander takes it, and the stamp names no run it could read as ended.
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h2:0:12}, try 1 of 2)"
  run grep -c -- '--unit fleet-land-fix-crash' "$NOTES_FIXTURE/calls.log"
  assert_output 2
  assert_equal "$(agent-queue show fix-crash --json | jq -r .land_stop)" "start ${h2:0:12} again"
  assert_not_called "journalctl --user -u fleet-land-fix-crash"
}

# ar-11411: the queue merges a PR its session handed off, and reap closed the item with its After deploy: steps never added.
@test "reap: a handed-off item whose PR the queue merged is recorded by a headless agent-land, and is held, not closed, once that ended without recording it" {
  pr_item OPEN
  run cmd_reap
  agent-queue set fix-crash end_reason=handoff >/dev/null
  sed -i 's/^agent: claude$/agent: claude\nawaiting: o\/game#12/' "$AGENT_QUEUE_DIR"/review/*-fix-crash.md
  stub systemctl '[ -e "$NOTES_FIXTURE/land-unit.active" ]'
  stub journalctl 'echo "agent-land: could not record"'
  echo 0 > "$NOTES_FIXTURE/land-unit.rc"
  printf 'MERGED %s\n' "$OID" > "$NOTES_FIXTURE/pr.state"
  # The load holds it for a later pass: a lander on a worker is no way to record a merge.
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  run cmd_reap
  assert_not_called '--unit fleet-land-fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  run cmd_reap
  assert_success
  : > "$NOTES_FIXTURE/land-unit.active"
  run grep -c -- '--unit fleet-land-fix-crash .* -- agent-land 12 --repo o/game --item fix-crash$' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .merged] | join("|")')" "review|$OID"
  # It ended with the item still in review: one try per merge, then a hold on an ask, never a close without its steps (ar-11665).
  # Its `pr:` names a second PR: the hold's command names the one it awaits, not both, which no shell could run (ar-5591).
  agent-queue set fix-crash 'pr=o/game#11 o/game#12' >/dev/null
  rm "$NOTES_FIXTURE/land-unit.active"
  run cmd_reap
  assert_success
  run cat "$FLEET_DISPATCH_DIR/stuck/fix-crash"
  assert_output --partial 'run agent-land 12 --repo o/game --item fix-crash to record them'
  agent-queue set fix-crash pr=o/game#12 >/dev/null
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  run grep -c 'queue item fix-crash held, not closed: PR o/game#12 merged and agent-land never recorded its merge' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  run grep -c -- '--unit fleet-land-fix-crash' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  # What ended it may have passed: an hour on, the same merge is tried again, once (2026-12-31, #8265: its item stayed open 11 hours).
  local hour=$(( $(date +%s) - 3700 ))
  sed -i "1s/^[0-9]*/$hour/" "$FLEET_DISPATCH_DIR/stuck/fix-crash"
  run cmd_reap
  run grep -c -- '--unit fleet-land-fix-crash' "$NOTES_FIXTURE/calls.log"
  assert_output 1   # NEGATIVE CONTROL: stuck an hour, its last start is not an hour old
  agent-queue set fix-crash "headless_at=$hour" >/dev/null
  run cmd_reap
  assert_success
  run cmd_reap
  run grep -c -- '--unit fleet-land-fix-crash .* -- agent-land 12 --repo o/game --item fix-crash$' "$NOTES_FIXTURE/calls.log"
  assert_output 2
  run grep -c 'queue item fix-crash: headless agent-land of PR o/game#12 merged at .* started again, hourly until it does' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  # The hold keeps its clock through the try, so the human is still asked at DISPATCH_ORPHAN_HOURS.
  assert_equal "$(head -n1 "$FLEET_DISPATCH_DIR/stuck/fix-crash" | cut -d' ' -f1)" "$hour"
}

# ar-11665: a PR got its one headless agent-land at its head; that try failed,
# the queue merged the PR later, and reap closed the item with its After deploy: and after-merge steps never filed.
@test "reap: a queue-merged item whose headless agent-land failed is recorded at the merge, held if that fails too, and closes done once not handed off" {
  local h1=1111111111111111111111111111111111111111 host
  host=$(hostname -s 2>/dev/null) || host=$(hostname)
  pr_item OPEN
  run cmd_reap
  agent-queue set fix-crash "headless_land=$h1 $host" >/dev/null
  stub systemctl '[ -e "$NOTES_FIXTURE/land-unit.active" ]'
  stub journalctl 'echo "agent-land: the merge queue dropped o/game#12"'
  echo 0 > "$NOTES_FIXTURE/land-unit.rc"
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  printf 'MERGED %s\n' "$OID" > "$NOTES_FIXTURE/pr.state"
  # Its try at the PR head ended: a new one at the merge commit records the merge, and the item stays open meanwhile.
  run cmd_reap
  assert_success
  run grep -c -- '--unit fleet-land-fix-crash .* -- agent-land 12 --repo o/game --item fix-crash$' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .merged, .headless_land] | join("|")')" "review|$OID|$OID $host"
  # That one ended without recording it too: held in review on its ask, logged once, never closed done.
  run cmd_reap
  assert_success
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  run grep -c 'queue item fix-crash held, not closed: PR o/game#12 merged and agent-land never recorded its merge' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  run grep -c 'queue item fix-crash done, PR o/game#12 merged' "$FLEET_DISPATCH_JOURNAL"
  assert_output 0
  run grep -c -- '--unit fleet-land-fix-crash' "$NOTES_FIXTURE/calls.log"
  assert_output 1
  # An item no agent-land holds closes done on its merge, as before.
  agent-queue set fix-crash headless_land= >/dev/null
  run cmd_reap
  assert_success
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .status] | join("|")')" 'done|ok'
  run grep -c 'queue item fix-crash done, PR o/game#12 merged' "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
}

# The validation of #5882: a reap started a unit for every green PR, past the load pace, and agent-land's overlay_gate
# runs bats here, so a backlog of 11 green PRs ran 11 at once. A dispatch hold stops new sessions only: a green PR's
# land is finished work, so under one it lands; 36 green PRs sat with no lander under it (ar-13075).
@test "reap: a green PR's headless land waits, with no lander, while this machine goes down, under the load pace with no worker open, and the land units the load does not show yet, and lands under a dispatch hold" {
  local h1=1111111111111111111111111111111111111111 it host
  host=$(hostname -s 2>/dev/null) || host=$(hostname)
  pr_item OPEN
  run cmd_reap
  echo 0 > "$NOTES_FIXTURE/land-unit.rc"
  fix_ended "$h1" PASS
  stub agent-hold '[ "$2" = "runners.'"$host"'" ] && { echo "held: runners.'"$host"' since 2026-12-16T09:00 by human: reboot"; exit 1; }; exit 0'
  run cmd_reap
  refute_output --partial 'fix-crash'
  run grep -c "fix-crash: PR o/game#12 green at ${h1:0:12} waits for its headless agent-land, no lander: .*reboot" "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  stub agent-hold 'exit 0'
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  run cmd_reap
  refute_output --partial 'fix-crash'
  run grep -c "fix-crash: PR o/game#12 green at ${h1:0:12} waits for its headless agent-land, no lander: load .* over the .* pace" "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  echo '0.10 0.10 0.10 1/1 1' > "$DISPATCH_LOADAVG"
  # A land unit this reap started holds a core the load does not show yet: settle_tree.rs land_started and load.rs
  # (their unit tests), since that count lives inside one native reap (ar-11873).
  # NEGATIVE CONTROL: with this machine up and its load down the same reap starts it, the dispatch hold on.
  stub agent-hold '[ "$2" = dispatch ] && { echo "held: dispatch since 2026-12-16T09:00 by human: queue backed up"; exit 1; }; exit 0'
  run cmd_reap
  assert_output --partial "landing queue item fix-crash headless (PR o/game#12 green at ${h1:0:12}, unit fleet-land-fix-crash)"
}

# The validation of #5882 at cb6368d2: under this machine's load the PR waited with no lander, where a lander could
# start on an open worker; and the reap runs before pass_room's probe_hosts, so remote_open read no worker at all.
@test "reap: a green PR under this machine's load goes to a lander when a worker is open, probed by the reap itself" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  echo 0 > "$NOTES_FIXTURE/land-unit.rc"
  fix_ended "$h1" PASS
  echo "$(( $(nproc) * 2 )).00 1 1 1/1 1" > "$DISPATCH_LOADAVG"
  # One placed worker that takes a session, which the reap probes over ssh itself: its probe starts empty, as in a real pass.
  : > "$NOTES_FIXTURE/calls.log"
  worker '0.5 16 1 50'
  # Under the dispatch hold that lander is a start the hold refuses: the PR waits for the load, no fix try spent (ar-13075).
  stub agent-hold '[ "$2" = dispatch ] && { echo "held: dispatch since 2026-12-16T09:00 by human: load"; exit 1; }; exit 0'
  run cmd_reap
  refute_output --partial 'land queue item fix-crash'
  run grep -c "fix-crash: PR o/game#12 green at ${h1:0:12} waits for its headless agent-land, no lander: load" "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  stub agent-hold 'exit 0'
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h1:0:12}, try 1 of 2)"
  grep -q '^ssh .*kb@192.0.2.26 .*FLEET_PROBE_REPOS' "$NOTES_FIXTURE/calls.log" || fail "the reap did not probe the worker: $(cat "$NOTES_FIXTURE/calls.log")"
  run grep -c "fix-crash: PR o/game#12 green at ${h1:0:12} goes to a lander on an open worker, not headless here: load" "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  assert_not_called '--unit fleet-land-fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '.headless_land // ""')" ""
}

# 2026-12-15: agent-ask post ran the judge inline, which answered retry seconds after each ask; the answer went to the
# asker's stderr only and no delivery ran, so ar-8863 sat in review, asked every pass, and was never requeued (ar-9893).
@test "reap: a spent PR whose ask the judge answers at post goes back queued with its answer, once (ar-9893)" {
  local h1=1111111111111111111111111111111111111111 real id old
  pr_item OPEN
  run cmd_reap
  real="$SANDBOX/bin/agent-ask.real"; cp -P "$SANDBOX/bin/agent-ask" "$real"
  # the judge as answer_live runs it: a gate gets its recommend at post, an approval waits for the human
  stub agent-ask "if [ \"\$1\" = post ] && [ -e '$NOTES_FIXTURE/ask.judge' ] && [[ \" \$* \" != *' --kind approval '* ]]; then id=\$('$real' \"\$@\" | tail -n 1) || exit; '$real' answer --by judge \"\$id\" retry >/dev/null 2>&1 || exit; echo \"\$id\"; exit 0; fi; exec '$real' \"\$@\""
  touch "$NOTES_FIXTURE/ask.judge"
  for _ in 1 2 3; do fix_ended "$h1" FAIL; run cmd_reap; done
  id=$(agent-queue show fix-crash --json | jq -r .ask)
  assert_output --partial "asked about queue item fix-crash (PR o/game#12 is red at ${h1:0:12} after 2 fix-ci tries, ask $id, requeued with ask $id's answer (retry))"
  refute_output --partial 'left in review'
  assert_equal "$(agent-queue show fix-crash --json | jq -r --arg t "ask/$id/retry/close" '[.state, .fix_human, (.tags | split(" ") | index($t) != null)] | join("|")')" "queued|$h1 fix|true"
  # its retry fails at the same head after the session rewrote its tags: the answer is not delivered again, and the
  # ask goes to the human as an approval the judge leaves alone, its row waiting on it with the item returned (ar-11992)
  old=$id
  agent-queue set fix-crash tags=cleanup >/dev/null
  fix_ended "$h1" FAIL; run cmd_reap
  id=$(agent-queue show fix-crash --json | jq -r .ask)
  refute_output --partial "requeued with ask $old"
  assert_output --partial "ask $id, returned to its board row behind ask $id)"
  assert_equal "$(agent-ask show "$id" | sed -n 's/^\(kind\|status\): //p' | paste -sd'|')|$(agent-queue show fix-crash --json | jq -r .state)" "approval|pending|done"
  # brought back by its row's promote, an answered ask the item was requeued after is delivered already: park_on_ask delivers it no second time
  promote_back
  # (answered long before its delivery: the test runs both within one second)
  sed -i 's/^answered_at: .*/answered_at: 2026-01-01T00:00:00Z/' "$HOME"/.agent/asks/*/"$old".md
  agent-queue set fix-crash "ask=$old" >/dev/null
  agent-ask drop "$id" "the test reads the answered ask alone" >/dev/null
  run dispatch_store park-on-ask --why probe --states queued -- fix-crash </dev/null
  assert_failure
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, (.tags | split(" ") | first)] | join("|")')" "queued|cleanup"
}



# login_clone -- pr_item's clone with PR 12 on branch work, changing a line of f; gh answers the PR's base too.
# login_push edit <text> | base -- a push to the PR, its new head in PR_HEAD: its own line of f edited, or main moved on in
# the same file and merged in.
login_clone() {
  local g=(git -C "$SANDBOX/repos/game" -c user.name=t -c user.email=t@t)
  printf '%s\n' one two three four five > "$SANDBOX/repos/game/f"
  "${g[@]}" add f; "${g[@]}" commit -q -m base
  "${g[@]}" push -q origin main
  "${g[@]}" checkout -q -b work
  login_push edit FIVE
  gh_script 'printf "gh %s\n" "$*" >> "$NOTES_FIXTURE/calls.log"
case "$*" in *"--json baseRefName "*) [ ! -e "$NOTES_FIXTURE/base.down" ] || exit 1; echo "{\"baseRefName\":\"main\"}" ;; *) cat "$NOTES_FIXTURE/pr.state" ;; esac'
}
login_push() {
  local g=(git -C "$SANDBOX/repos/game" -c user.name=t -c user.email=t@t)
  if [ "$1" = edit ]; then
    sed -i "\$s/.*/$2/" "$SANDBOX/repos/game/f"
    "${g[@]}" commit -q -a -m "$2"
  else
    "${g[@]}" checkout -q main
    sed -i '1i zero' "$SANDBOX/repos/game/f"
    "${g[@]}" commit -q -a -m zero
    "${g[@]}" push -q origin main
    "${g[@]}" checkout -q work
    "${g[@]}" merge -q --no-edit main
  fi
  PR_HEAD=$("${g[@]}" rev-parse HEAD)
  "${g[@]}" push -q origin work:refs/pull/12/head
}

# ar-10621: platform#1896, a legal-pr Terms fix, sat 28h green after the human approved its text in a question ask, since
# human_merges_pr barred a lander whatever the approval. ar-13521: each push then asked again, 21 of 73 PRs more than once.
@test "reap: a legal-pr item's green PR has one open merge ask, and its yes holds across a merge of the base until the PR's own lines change (ar-10621, ar-13521)" {
  local id id2 id3 at f
  pr_item OPEN
  login_clone
  run cmd_reap
  agent-queue set fix-crash tags=legal-pr pr_owner=human >/dev/null
  fix_ended "$PR_HEAD" PASS
  run cmd_reap
  assert_success
  assert_output --partial "merge ask "
  refute_output --partial 'land queue item fix-crash'
  read -r id at <<<"$(agent-queue show fix-crash --json | jq -r .merge_ask)"
  assert_equal "$at" "$PR_HEAD"
  f=$(ls "$HOME"/.agent/asks/*/"$id".md) || fail "no file for ask $id"
  grep -qx 'kind: approval' "$f" || fail 'the merge ask is no approval, so the judge could answer it'
  grep -q "Merge PR o/game#12?" "$f" || fail 'the ask lacks the PR'
  grep -q '^task: .' "$f" && fail 'a task: would park the review item on the ask (item_ask)'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" review
  # pending: no second ask at the same head, and no lander
  run cmd_reap
  refute_output --partial 'merge ask'
  refute_output --partial 'land queue item fix-crash'
  # cancelled (expire, or by hand), it asked nobody: the next pass asks again, still no lander
  agent-ask drop "$id" "idle" >/dev/null
  run cmd_reap
  assert_output --partial "merge ask "
  refute_output --partial 'land queue item fix-crash'
  read -r id2 at <<<"$(agent-queue show fix-crash --json | jq -r .merge_ask)"
  [ "$id2" != "$id" ] || fail 'the cancelled ask still stands'
  id=$id2
  # a push that only merges the base while it is pending: the same ask, now at the new head
  login_push base
  fix_ended "$PR_HEAD" PASS
  # NEGATIVE CONTROL: a pass the forge does not answer neither asks again nor moves the stamp
  touch "$NOTES_FIXTURE/base.down"
  at=$(agent-queue show fix-crash --json | jq -r .merge_ask)
  run cmd_reap
  refute_output --partial 'merge ask'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .merge_ask)" "$at"
  rm "$NOTES_FIXTURE/base.down"
  run cmd_reap
  refute_output --partial 'merge ask'
  refute_output --partial 'land queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r .merge_ask)" "$id $PR_HEAD"
  grep -qx 'status: pending' <<<"$(agent-ask show "$id")" || fail "ask $id did not stay open"
  # a push that edits the PR's own line: a new ask, and the old one is cancelled
  login_push edit SIX
  fix_ended "$PR_HEAD" PASS
  run cmd_reap
  assert_output --partial "merge ask "
  read -r id2 at <<<"$(agent-queue show fix-crash --json | jq -r .merge_ask)"
  assert_equal "$at" "$PR_HEAD"
  [ "$id2" != "$id" ] || fail 'the new lines joined the old ask'
  grep -qx 'status: cancelled' <<<"$(agent-ask show "$id")" || fail "ask $id still pending beside ask $id2"
  # the human answers approve, and the base is merged in after it: their yes holds, so a lander, told the approval
  f=$(ls "$HOME"/.agent/asks/*/"$id2".md)
  sed -i -e '/^status: /d' -e '/^answer: /d' -e '/^answered_by: /d' "$f"
  printf 'status: answered\nanswer: approve\nanswered_by: human\n' >> "$f"
  login_push base
  fix_ended "$PR_HEAD" PASS
  reap_to_lander
  refute_output --partial 'merge ask'
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${PR_HEAD:0:12}, try 1 of 2)"
  run item_brief "$(agent-queue show fix-crash --json)"
  assert_output --partial "they approved its merge at ${PR_HEAD:0:12} in ask $id2"
  assert_output --partial 'agent-land 12 --repo o/game --item fix-crash'
  # NEGATIVE CONTROL: that yes is for those lines alone, and so is one to a plan that named the PR (ar-13614); an edit
  # after them is asked about again, with no lander
  named() { printf '{"epoch":1767312000,"plan":"/p/terms.md","session":"s1","call":"c1","merges":["o/game#12@%s:main"]}\n' "$PR_HEAD" >>"$HOME/.agent/plans/approved.jsonl"; }
  mkdir -p "$HOME/.agent/plans" "$HOME/.claude/projects/p"; named
  printf '%s\n' '{"message":{"content":[{"type":"tool_use","id":"c1","name":"ExitPlanMode"}]}}' \
    '{"message":{"content":[{"type":"tool_result","tool_use_id":"c1"}]},"toolUseResult":{"plan":"merges: o/game#12"}}' >"$HOME/.claude/projects/p/s1.jsonl"
  login_push edit SEVEN
  fix_ended "$PR_HEAD" PASS
  run cmd_reap
  assert_output --partial "merge ask "
  refute_output --partial 'land queue item fix-crash'
  read -r id3 at <<<"$(agent-queue show fix-crash --json | jq -r .merge_ask)"
  assert_equal "$at" "$PR_HEAD"
  grep -qx 'status: answered' <<<"$(agent-ask show "$id2")" || fail "the answered ask $id2 was touched"
  # the plan approved again with the PR as it is now is their yes, though ask id3 is still open, and a base merge keeps it
  named
  login_push base
  fix_ended "$PR_HEAD" PASS
  reap_to_lander
  refute_output --partial 'merge ask'
  assert_output --partial 'land queue item fix-crash (PR o/game#12 green'
  run item_brief "$(agent-queue show fix-crash --json)"
  assert_output --partial "they approved its merge at ${PR_HEAD:0:12} in plan terms.md"
  fix_ended "$PR_HEAD" PASS
  # the human merges it by hand: the item closes and its pending merge ask goes with it
  printf 'MERGED %s %s PASS\n' "$OID" "$PR_HEAD" > "$NOTES_FIXTURE/pr.state"
  run cmd_reap
  assert_equal "$(agent-queue show fix-crash --json | jq -r .state)" done
  grep -qx 'status: cancelled' <<<"$(agent-ask show "$id3")" || fail "ask $id3 still asks about a merged PR"
}

# ar-12197: a land try on an item paused by a hold:<resource> tag (#7178, hold ar-8003-rewrites) spent its tries and
# moved it to queued/, and a green PR would land headless past the pause. Held, its PR stays parked whole.
@test "reap: a parked PR whose item a hold tag holds gets no lander, no headless land and no land try until the hold frees" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  agent-queue set fix-crash tags=hold:rewrites >/dev/null
  stub agent-hold 'printf "%s\n" "$*" >> "$NOTES_FIXTURE/hold.calls"; [ "$2" = rewrites ] && { echo "held: rewrites since 2026-12-28T15:54 by human: paused"; exit 1; }; exit 0'
  echo 0 > "$NOTES_FIXTURE/land-unit.rc"
  fix_ended "$h1" "NONE CONFLICTING"
  run cmd_reap
  assert_success
  refute_output --partial 'fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .land_tries // "", .pr_owner // ""] | join("|")')" "review||"
  run grep -c "queue item fix-crash: held on hold/rewrites (since 2026-12-28T15:54 by human: paused): its PR stays parked" "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  # The check passes the item's grant names, as a queued item's hold reads them.
  grep -q '^check rewrites --no-caller --for ' "$NOTES_FIXTURE/hold.calls" || fail "no grant names: $(cat "$NOTES_FIXTURE/hold.calls")"
  fix_ended "$h1" PASS
  run cmd_reap
  refute_output --partial 'fix-crash'
  assert_not_called '--unit fleet-land-fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .headless_land // "", .land_tries // ""] | join("|")')" "review||"
  # NEGATIVE CONTROL: the hold freed, the same conflict gets its lander.
  stub agent-hold 'exit 0'
  fix_ended "$h1" "NONE CONFLICTING"
  run cmd_reap
  assert_output --partial "land queue item fix-crash (PR o/game#12 in conflict with its base at ${h1:0:12}, try 1 of 2)"
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .land_tries] | join("|")')" "queued|1 $h1 conflict"
}

# ar-12812: a keeper adopt-prs filed for an item returned to its row lands nothing while that item waits on its row's gate.
# kept_returned_item -- back-1 returned to its open row game:kept-1, and fix-crash its keeper (keeps=back-1)
kept_returned_item() {
  row game agent kept-1 '- [ ] fix(game): kept work <!-- id:kept-1 -->'
  AGENT_QUEUE_START=0 agent-queue add --project game --slug back-1 "fix(game): kept work" >/dev/null
  agent-queue set back-1 row=game:kept-1 >/dev/null
  agent-queue return back-1 --class wait --why 'waits on its gate' >/dev/null
  agent-queue set fix-crash keeps=back-1 >/dev/null
}

@test "reap: a keeper's green PR stays parked for the item returned to its row, and its conflict goes to fix-ci, not a lander" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  kept_returned_item
  fix_ended "$h1" PASS
  run cmd_reap
  refute_output --partial 'land queue item fix-crash'
  assert_not_called '--unit fleet-land-fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .land_tries // ""] | join("|")')" "review|"
  run grep -c "queue item fix-crash: keeps PR o/game#12 green for back-1, returned to its row: it stays parked" "$FLEET_DISPATCH_JOURNAL"
  assert_output 1
  fix_ended "$h1" "NONE CONFLICTING"
  run cmd_reap
  assert_output --partial "fix-ci queue item fix-crash (PR o/game#12 in conflict with its base at ${h1:0:12}, try 1 of 2)"
  refute_output --partial 'land queue item fix-crash'
  assert_equal "$(agent-queue show fix-crash --json | jq -r '[.state, .pr_owner, .fix_tries] | join("|")')" "queued|fix|1 $h1 conflict"
}

@test "reap: a keeper whose kept item's row closed lands its green PR as any adopted one" {
  local h1=1111111111111111111111111111111111111111
  pr_item OPEN
  run cmd_reap
  kept_returned_item
  # the row closed, so back-1 can never reopen and land the PR: nobody would, and it would strand unseen
  sed -i 's/^kept-1\t- \[ \]/kept-1\t- [x]/' "$NOTES_FIXTURE/rows.game.agent"
  fix_ended "$h1" PASS
  reap_to_lander
  assert_output --partial "land queue item fix-crash (PR o/game#12 green at ${h1:0:12}, try 1 of 2)"
  run grep -c "keeps PR o/game#12 green for back-1" "$FLEET_DISPATCH_JOURNAL"
  assert_output 0
}
